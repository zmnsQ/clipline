//! Read the selected Codex workspace only. Identity and authorization never
//! leave the short-lived worker. The renderer sees a workspace hash, counts,
//! and at most a plan name and the last four characters of the workspace ID.
use super::super::{Limits, Reading, parse_time};
use egui::{Context, ViewportId};
use serde::Deserialize;
use serde_json::Value;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

fn workspace(id: &str) -> Option<u64> {
    if id.is_empty()
        || id.len() > 256
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    let mut hash = DefaultHasher::new();
    id.hash(&mut hash);
    Some(hash.finish())
}

#[derive(Default, Clone, Copy)]
pub(in crate::quota) struct Account {
    pub(in crate::quota) source: Option<u64>,
    pub(in crate::quota) cards: Option<u64>,
}
impl Account {
    pub(super) fn from_result(v: &Value) -> Self {
        Self {
            source: v["accountId"].as_str().and_then(workspace),
            cards: v["rateLimitResetCredits"]["availableCount"].as_u64(),
        }
    }
}

#[derive(Deserialize)]
struct Auth {
    auth_mode: Option<String>,
    tokens: Tokens,
}
#[derive(Deserialize)]
struct Tokens {
    account_id: String,
    access_token: String,
}
impl Tokens {
    fn current(home: &Path) -> Option<Self> {
        let dir = std::env::var_os("CODEX_HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".codex"));
        let file = dir.join("auth.json");
        let meta = file.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > 256 * 1024 {
            return None;
        }
        let auth: Auth =
            serde_json::from_reader(std::fs::File::open(file).ok()?.take(256 * 1024)).ok()?;
        if auth.auth_mode.as_deref().is_some_and(|m| m != "chatgpt")
            || auth.tokens.access_token.trim().is_empty()
        {
            return None;
        }
        workspace(&auth.tokens.account_id)?;
        Some(auth.tokens)
    }

    fn fetch(&self, query: Query) -> Option<Value> {
        let endpoint = match query {
            Query::Usage => "https://chatgpt.com/backend-api/wham/usage",
            Query::Subscription => "https://chatgpt.com/backend-api/accounts/check/v4-2023-04-27",
            Query::Cards => "https://chatgpt.com/backend-api/wham/rate-limit-reset-credits",
        };
        #[allow(
            deprecated,
            reason = "Use the same ring TLS provider as the public reset feed"
        )]
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into())
            .build();
        let client = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(7)))
            .build()
            .new_agent();
        let mut response = client
            .get(endpoint)
            .header("Accept", "application/json")
            .header("ChatGPT-Account-Id", &self.account_id)
            .header("Authorization", format!("Bearer {}", self.access_token))
            .call()
            .ok()?;
        if response.status().as_u16() != 200 {
            return None;
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_vec()
            .ok()?;
        serde_json::from_slice(&bytes).ok()
    }
}
enum Query {
    Usage,
    Subscription,
    Cards,
}

fn expiration(v: &Value, selected: &str) -> Option<u64> {
    let entry = v.get("accounts")?.get(selected)?;
    if let Some(id) = entry.pointer("/account/account_id")
        && id.as_str() != Some(selected)
    {
        return None;
    }
    let value = entry.pointer("/entitlement/expires_at")?;
    let seconds = value
        .as_str()
        .and_then(parse_time)
        .or_else(|| value.as_f64().map(|n| n as u64))?;
    (seconds > 0 && seconds < 253402300800).then_some(seconds)
}

fn limits(v: &Value, now: u64) -> Option<Limits> {
    let window = |w: &Value| {
        let used = w["used_percent"].as_f64()?;
        if !(0.0..=100.).contains(&used) {
            return None;
        }
        let reset = match &w["reset_at"] {
            Value::Null => None,
            value => Some(value.as_u64().filter(|r| *r > now)?),
        };
        let label = match w["limit_window_seconds"].as_u64()? {
            18000 => "5 小时",
            604800 => "每周",
            _ => return None,
        };
        Some(Reading {
            remaining: (100. - used) as f32,
            reset,
            updated: Some(now),
            label: label.to_owned(),
        })
    };
    Limits::pair(
        window(&v["rate_limit"]["primary_window"]),
        window(&v["rate_limit"]["secondary_window"]),
    )
}

fn selected_limits(v: &Value, selected: &str, now: u64) -> Option<Limits> {
    let source = workspace(selected)?;
    if let Some(id) = v.get("account_id")
        && id.as_str() != Some(selected)
    {
        return None;
    }
    let mut pair = limits(v, now)?;
    pair.source = Some(source);
    pair.plan = super::super::account::plan(v["plan_type"].as_str());
    pair.account_hint = super::super::account::codex(pair.plan, Some(selected));
    Some(pair)
}

pub(super) fn usage(home: &Path, now: u64) -> Option<(Option<Limits>, Account)> {
    let session = Tokens::current(home)?;
    let profile = Account {
        source: workspace(&session.account_id),
        cards: None,
    };
    let reading = session
        .fetch(Query::Usage)
        .and_then(|v| selected_limits(&v, &session.account_id, now));
    Some((reading, profile))
}

#[derive(Default, Clone, Copy)]
struct Extra {
    expires: Option<u64>,
    cards: Option<u64>,
}

fn fetch(account: Account) -> Option<Extra> {
    let home = directories::BaseDirs::new()?;
    let session = Tokens::current(home.home_dir())?;
    if workspace(&session.account_id)? != account.source? {
        return None;
    }
    let expires = session
        .fetch(Query::Subscription)
        .and_then(|v| expiration(&v, &session.account_id));
    let cards = if account.cards.is_none() {
        session
            .fetch(Query::Cards)
            .and_then(|v| v["available_count"].as_u64())
    } else {
        None
    };
    Some(Extra { expires, cards })
}

#[derive(Default)]
pub(in crate::quota) struct Details {
    source: Option<u64>,
    last: Extra,
    next: Option<Instant>,
    pending: Option<mpsc::Receiver<Extra>>,
}

impl Details {
    // Only query subscription metadata while a quota menu is visible.
    pub(in crate::quota) fn display(
        &mut self,
        ctx: &Context,
        account: Account,
        refreshing: bool,
    ) -> (String, String) {
        if account.source != self.source {
            *self = Self {
                source: account.source,
                ..Default::default()
            };
        }
        let now = Instant::now();
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(extra) => {
                    self.pending = None;
                    self.last = extra;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.source.is_some()
            && !refreshing
            && self.pending.is_none()
            && self.next.is_none_or(|t| t <= now)
        {
            let (tx, rx) = mpsc::channel();
            let wake = ctx.clone();
            self.next = Some(now + Duration::from_secs(1800));
            if std::thread::Builder::new()
                .name("clipline-subscription".into())
                .spawn(move || {
                    if tx.send(fetch(account).unwrap_or_default()).is_ok() {
                        wake.request_repaint_of(ViewportId::ROOT);
                    }
                })
                .is_ok()
            {
                self.pending = Some(rx);
            }
        }
        let missing = if self.pending.is_some() || refreshing {
            "读取中"
        } else {
            "未提供"
        };
        let expires = self
            .last
            .expires
            .and_then(|t| time::OffsetDateTime::from_unix_timestamp(t as i64).ok())
            .map(|t| {
                format!(
                    "{}-{:02}-{:02} {:02}:{:02} UTC",
                    t.year(),
                    u8::from(t.month()),
                    t.day(),
                    t.hour(),
                    t.minute()
                )
            })
            .unwrap_or_else(|| missing.into());
        let cards = account
            .cards
            .or(self.last.cards)
            .map(|n| format!("{n} 张"))
            .unwrap_or_else(|| missing.into());
        (expires, cards)
    }
    pub(in crate::quota) fn refresh(&mut self) {
        if self.pending.is_none() {
            self.next = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn selected_workspace_only_and_never_uses_billing_date() {
        let mut data = json!({"accounts":{
            "work":{"account":{"account_id":"work"},"entitlement":{"expires_at":"2030-01-01T08:00:00.123+08:00","renews_at":"2028-01-01T00:00:00Z"}},
            "other":{"entitlement":{"expires_at":1700000000.25}}
        }});
        assert_eq!(expiration(&data, "work"), Some(1893456000));
        assert_eq!(expiration(&data, "other"), Some(1700000000));
        assert_eq!(expiration(&data, "personal"), None);
        data["accounts"]["work"]["account"]["account_id"] = json!("other");
        assert_eq!(expiration(&data, "work"), None);
        data["accounts"]["work"]["account"]["account_id"] = json!("work");
        for invalid in [Value::Null, json!(1730000000000_u64), json!("invalid")] {
            data["accounts"]["work"]["entitlement"]["expires_at"] = invalid;
            assert_eq!(expiration(&data, "work"), None);
        }
    }
    #[test]
    fn credit_total_is_never_inferred_from_a_truncated_list() {
        for count in [None, Some(0), Some(3)] {
            let data = json!({"accountId":"work","rateLimitResetCredits":{"availableCount":count,"credits":[{}]}});
            let account = Account::from_result(&data);
            assert_eq!(account.cards, count);
            assert_eq!(account.source, workspace("work"));
        }
        let mut state = Details {
            source: workspace("work"),
            last: Extra {
                expires: Some(1893456000),
                cards: Some(7),
            },
            ..Default::default()
        };
        let ctx = Context::default();
        assert_eq!(
            state.display(
                &ctx,
                Account {
                    source: workspace("work"),
                    cards: Some(0)
                },
                true
            ),
            ("2030-01-01 00:00 UTC".into(), "0 张".into())
        );
        assert_eq!(
            state.display(&ctx, Account::default(), false),
            ("未提供".into(), "未提供".into())
        );
    }
    #[test]
    fn web_usage_requires_a_matching_workspace_and_displays_only_its_suffix() {
        let v = json!({"account_id":"selected-1234", "plan_type":"plus",
            "rate_limit":{"primary_window":{"used_percent":20,"limit_window_seconds":18000}}});
        assert!(selected_limits(&v, "other-5678", 0).is_none());
        let pair = selected_limits(&v, "selected-1234", 0).unwrap();
        assert_eq!(pair.account_hint.as_deref(), Some("Plus · 账号 …1234"));
        assert_eq!(pair.plan, Some("Plus"));
        assert_eq!(pair.expires, None);
        assert_eq!(pair.source, workspace("selected-1234"));
    }

    #[test]
    fn web_usage_accepts_weekly_only_and_does_not_guess_a_missing_value() {
        let usage = json!({"rate_limit":{"primary_window":{"used_percent":3,"limit_window_seconds":604800,"reset_at":202},"secondary_window":{"limit_window_seconds":18000}}});
        let result = limits(&usage, 100).unwrap();
        assert_eq!(result.outer.label, "每周");
        assert_eq!(result.outer.remaining, 97.);
        assert!(result.inner.is_none());
        assert!(limits(&usage, 202).is_none());
    }
}
