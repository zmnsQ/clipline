//! Read the current Google sign-in's quota through Antigravity's own CLI.
//! https://antigravity.google/docs/cli/commands/usage/
use super::{Limits, Reading, cli, parse_time, run_cli};
use serde::Deserialize;
use serde_json::Value;

pub(super) const INSTALL_URL: &str = "https://antigravity.google/docs/getting-started/";
const UPGRADE: &str = "请升级 agy 至 1.5.22 以上";
const LOGIN: &str = "请确认已登录 Antigravity";
const UNAVAILABLE: &str = "暂时无法获取，请稍后刷新";
const NO_WINDOWS: &str = "当前账号未提供分时额度";

pub(super) fn read(now: u64) -> Result<Limits, &'static str> {
    // Pin the executable for both calls, even if PATH changes mid-query.
    let path = cli::binary("agy").ok_or("请安装官方 agy")?;
    query(now, |args| run_cli(&path, args))
}

fn query(
    now: u64,
    mut run: impl FnMut(&[&str]) -> Option<Vec<u8>>,
) -> Result<Limits, &'static str> {
    // Older CLIs could treat an unknown command as a prompt. Never fall
    // back to prompt mode, even when the dedicated subcommand fails.
    let version = version(&run(&["--version"]).ok_or(UNAVAILABLE)?).ok_or(UPGRADE)?;
    if version < [1, 5, 22] {
        return Err(UPGRADE);
    }
    let Some(raw) = run(&["usage", "--output-format", "json"]) else {
        // This non-interactive status check was introduced in 1.5.28.
        // Run it only after failure. Do not log or display CLI output.
        if version >= [1, 5, 28] && run(&["login", "--status"]).is_none() {
            return Err(LOGIN);
        }
        return Err(UNAVAILABLE);
    };
    parse(&raw, now)
}

fn version(raw: &[u8]) -> Option<[u32; 3]> {
    let s = std::str::from_utf8(raw).ok()?.trim();
    let mut parts = s.strip_prefix('v').unwrap_or(s).split('.');
    let mut version = [0u32; 3];
    for number in &mut version {
        let part = parts.next()?;
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(version)
}

#[derive(Deserialize)]
struct Usage {
    status: String,
    num_turns: u32,
    command: Command,
    #[serde(flatten)]
    identity: Value,
}

#[derive(Deserialize)]
struct Command {
    name: String,
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    groups: Vec<Group>,
    #[serde(flatten)]
    identity: Value,
}

#[derive(Deserialize)]
struct Group {
    #[serde(default)]
    buckets: Vec<Bucket>,
}

#[derive(Deserialize)]
struct Bucket {
    id: String,
    #[serde(default)]
    disabled: bool,
    // Count-only and informational buckets carry no percentage.
    remaining_fraction: Option<f64>,
    reset_time: Option<String>,
}

fn parse(raw: &[u8], now: u64) -> Result<Limits, &'static str> {
    let result: Usage = serde_json::from_slice(raw).map_err(|_| UNAVAILABLE)?;
    if result.status != "SUCCESS" || result.num_turns != 0 || result.command.name != "usage" {
        return Err(UNAVAILABLE);
    }

    // Never mix in the separate third-party or model-specific pools.
    let mut five_hours: Option<Reading> = None;
    let mut weekly: Option<Reading> = None;
    for group in result.command.data.groups {
        for bucket in group.buckets {
            if bucket.disabled {
                continue;
            }
            let (window, label) = match bucket.id.trim() {
                "gemini-5h" | "gemini:5h" => (&mut five_hours, "5 小时"),
                "gemini-weekly" | "gemini:weekly" => (&mut weekly, "每周"),
                _ => continue,
            };
            let Some(fraction) = bucket
                .remaining_fraction
                .filter(|v| (0.0..=1.0).contains(v))
            else {
                continue;
            };
            let reset = match bucket.reset_time.as_deref().unwrap_or_default().trim() {
                "" => None,
                time => {
                    let Some(reset) = parse_time(time) else {
                        continue;
                    };
                    (reset != 0).then_some(reset)
                }
            };
            if reset.is_some_and(|t| t <= now) {
                continue;
            }
            let remaining = (fraction * 100.) as f32;
            if window.as_ref().is_none_or(|r| remaining < r.remaining) {
                *window = Some(Reading {
                    remaining,
                    reset,
                    updated: Some(now),
                    label: label.to_owned(),
                });
            }
        }
    }
    let mut limits = Limits::pair(five_hours, weekly).ok_or(NO_WINDOWS)?;
    // Only the command and account metadata are eligible, never a bucket's
    // name or its reset_time. Older CLI versions omit these fields entirely.
    let data = &result.command.data.identity;
    let root = &result.identity;
    let nodes = [data, &data["account"], root, &root["account"]];
    limits.plan = nodes
        .into_iter()
        .find_map(super::account::subscription_plan);
    limits.expires = nodes
        .into_iter()
        .find_map(super::account::subscription_expiry);
    limits.account_hint = super::account::antigravity(
        limits.plan,
        nodes.into_iter().find_map(|v| v["email"].as_str()),
    );
    Ok(limits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(buckets: Value) -> Value {
        json!({
            "status": "SUCCESS", "num_turns": 0,
            "command": {"name":"usage", "data":{"groups":[{"buckets": buckets}]}}
        })
    }

    fn reading(report: Value) -> Option<Limits> {
        parse(&serde_json::to_vec(&report).unwrap(), 71).ok()
    }

    #[test]
    fn requires_the_dedicated_subcommand() {
        for version in ["1.5.22", "v1.6.0\r\n", "2.0.0"] {
            let got = query(50, |args| match args {
                ["--version"] => Some(version.as_bytes().to_vec()),
                ["usage", "--output-format", "json"] => Some(
                    report(json!([{"id":"gemini-weekly","remaining_fraction":0.45}]))
                        .to_string()
                        .into_bytes(),
                ),
                _ => panic!("unexpected CLI command"),
            })
            .unwrap();
            assert_eq!(got.outer.remaining, 45.);
            assert!(got.inner.is_none());
        }
        for version in ["1.5.21", "1.4.999", "2", "v2..2", "2.0.0.1", "2.0.0-beta"] {
            let result = query(50, |args| {
                assert_eq!(args, ["--version"]);
                Some(version.as_bytes().to_vec())
            });
            assert_eq!(result.unwrap_err(), UPGRADE);
        }
    }

    #[test]
    fn checks_sign_in_only_after_failure_and_only_when_supported() {
        for (version, error) in [("1.5.27", UNAVAILABLE), ("1.5.28", LOGIN)] {
            let result = query(50, |args| match args {
                ["--version"] => Some(version.as_bytes().to_vec()),
                ["usage", "--output-format", "json"] => None,
                ["login", "--status"] if version == "1.5.28" => None,
                _ => panic!("unexpected CLI command"),
            });
            assert_eq!(result.unwrap_err(), error);
        }
    }

    #[test]
    fn prefers_active_five_hour_window_and_its_timestamp() {
        let r = reading(report(json!([
            {"id":"gemini-weekly","remaining_fraction":0.03},
            {"id":"gemini-5h","remaining_fraction":0.02,"reset_time":"1970-01-01T00:01:00Z"},
            {"id":"3p-5h","remaining_fraction":0.01},
            {"id":"gemini-5h","disabled":true},
            {"id":"gemini-5h","name":"untrusted","remaining_fraction":0.125,
             "reset_time":"2030-01-01T00:00:00Z"}
        ])))
        .unwrap();
        assert_eq!(r.outer.remaining, 12.5);
        assert_eq!(r.inner.unwrap().remaining, 3.);
        assert_eq!(r.outer.reset, Some(1_893_456_000));
        assert_eq!(r.expires, None);
        assert_eq!(r.plan, None);
        assert_eq!(r.outer.updated, Some(71));
        assert_eq!(r.outer.label, "5 小时");
    }

    #[test]
    fn exhausted_is_distinct_from_unavailable() {
        let r = reading(report(json!([
            {"id":"gemini:weekly","remaining_fraction":0,"reset_time":"1970-01-01T00:00:00Z"}
        ])))
        .unwrap();
        assert_eq!(r.outer.remaining, 0.);
        assert!(r.inner.is_none());
        assert_eq!(r.outer.reset, None);
        assert_eq!(r.outer.label, "每周");
        assert!(reading(report(json!([{"id":"gemini-5h","disabled":true}]))).is_none());
        assert!(reading(report(json!([{"id":"3p-5h"}]))).is_none());
        assert!(reading(report(json!([{"id":"gemini-5h","remaining_amount":42}]))).is_none());
        assert!(reading(report(json!([{"id":"gemini-5h"}]))).is_none());
    }

    #[test]
    fn usage_metadata_is_optional_and_masked_before_returning_to_ui() {
        let mut v = report(json!([{"id":"gemini:weekly","remaining_fraction":1.0}]));
        v["command"]["data"]["account"] =
            json!({"plan":"Google AI Ultra","email":"example@example.invalid"});
        v["command"]["data"]["account"]["subscription_expires_at"] = json!("2030-01-01T00:00:00Z");
        let pair = reading(v.clone()).unwrap().current(72).unwrap();
        assert_eq!(pair.plan, Some("Google AI Ultra"));
        assert_eq!(pair.expires, Some(1_893_456_000));
        assert_eq!(
            pair.account_hint.as_deref(),
            Some("Google AI Ultra · e…@e…")
        );
        v["command"]["data"]["account"] = json!({"plan":42,"email":[]});
        assert!(reading(v).unwrap().account_hint.is_none());
    }

    #[test]
    fn informational_groups_coexist_with_metered_plans() {
        let mut data = report(json!([{"id":"gemini:weekly","remaining_fraction":1.0}]));
        data["command"]["data"]["groups"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"Enterprise"}));
        let got = reading(data).unwrap();
        assert_eq!(got.outer.label, "每周");
        assert_eq!(got.outer.remaining, 100.);
        assert!(got.inner.is_none());
    }

    #[test]
    fn rejects_error_and_model_responses() {
        let base = report(json!([{"id":"gemini-5h","remaining_fraction":1}]));
        assert_eq!(reading(base.clone()).unwrap().outer.remaining, 100.);
        for (path, value) in [
            ("/status", json!("ERROR")),
            ("/num_turns", json!(1)),
            ("/command/name", json!("other")),
        ] {
            let mut response = base.clone();
            *response.pointer_mut(path).unwrap() = value;
            assert!(reading(response).is_none());
        }
        for fraction in [json!(-0.01), json!(1.001), json!(null), json!("25%")] {
            assert!(
                reading(report(
                    json!([{"id":"gemini-5h","remaining_fraction":fraction}])
                ))
                .is_none()
            );
        }
        assert!(reading(report(json!([{"id":"gemini-5h","reset_time":"invalid"}]))).is_none());
    }
}
