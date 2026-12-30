//! Read only the selected account's quota from Quosparr's metadata indexes.
//! Never build paths from an account id or copy free-form text into a label.
use super::{Limits, Provider, Reading, parse_time};
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs,
    hash::{Hash, Hasher},
    io::{BufReader, Read},
    path::Path,
};

#[derive(Deserialize)]
struct Index {
    #[serde(rename = "activeAccountId")]
    active: Option<String>,
    #[serde(rename = "currentAccountID")]
    current: Option<String>,
    accounts: Vec<Account>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    id: String,
    last_quota_at: Option<String>,
    #[serde(default)]
    cached_quota: Value,
}

fn index(home: &Path, file: &str) -> Option<Index> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    let root = home.join(".quosparr");
    let dir = root.join("accounts");
    // Avoid following links into a different store, including a linked index.
    if !root.symlink_metadata().ok()?.is_dir() || !dir.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let path = dir.join(file);
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    serde_json::from_reader(BufReader::new(file.take(LIMIT))).ok()
}

pub(super) fn read(home: &Path, provider: Provider, now: u64) -> Option<Limits> {
    let file = match provider {
        Provider::Codex => "index.json",
        Provider::Claude => "claude-index.json",
        Provider::Antigravity => "gemini-index.json",
        Provider::Grok => "grok-index.json",
    };
    let index = index(home, file)?;
    let id = match provider {
        Provider::Codex => index.active?,
        _ => index.current?,
    };
    if id.trim().is_empty() {
        return None;
    }
    let mut selected = index.accounts.iter().filter(|a| a.id == id);
    let account = selected.next()?;
    if selected.next().is_some() {
        return None;
    }
    let q = &account.cached_quota;
    let mut reading = match provider {
        Provider::Codex => codex(q, now),
        Provider::Claude => claude(q, now),
        Provider::Antigravity => gemini(q, now),
        Provider::Grok => {
            let period = &q["period"];
            let label = match period["kind"].as_str() {
                Some("weekly") => "每周",
                Some("monthly") => "每月",
                _ => "本周期",
            };
            used(&q["includedUsagePercent"], &period["resetsAt"], label).map(Limits::single)
        }
    }?;
    reading.outer.updated = q["updatedAt"]
        .as_str()
        .and_then(parse_time)
        .or_else(|| account.last_quota_at.as_deref().and_then(parse_time));
    if let Some(inner) = &mut reading.inner {
        inner.updated = reading.outer.updated;
    }
    // Compare snapshots only within the same account. Nothing is persisted.
    let mut source = std::hash::DefaultHasher::new();
    id.hash(&mut source);
    reading.source = Some(source.finish());
    reading.current(now)
}

fn reading(remaining: f64, reset: &Value, label: &str) -> Option<Reading> {
    (0.0..=100.0).contains(&remaining).then(|| Reading {
        remaining: remaining as f32,
        reset: reset.as_str().and_then(parse_time),
        updated: None,
        label: label.into(),
    })
}

fn used(percent: &Value, reset: &Value, label: &str) -> Option<Reading> {
    reading(100. - percent.as_f64()?, reset, label)
}

fn codex(q: &Value, now: u64) -> Option<Limits> {
    let window = |minutes: &Value, fallback| match minutes.as_u64() {
        Some(300) => "5 小时",
        Some(1440) => "每日",
        Some(10080) => "每周",
        Some(43200) => "每月",
        _ => fallback,
    };
    Limits::pair(
        used(
            &q["primaryUsedPercent"],
            &q["primaryResetsAt"],
            window(&q["primaryWindowMinutes"], "主窗口"),
        )
        .filter(|r| r.usable(now)),
        used(
            &q["secondaryUsedPercent"],
            &q["secondaryResetsAt"],
            window(&q["secondaryWindowMinutes"], "每周"),
        )
        .filter(|r| r.usable(now)),
    )
}

fn claude(q: &Value, now: u64) -> Option<Limits> {
    // Quosparr preserves the raw response, including both limits encodings.
    let limits = q
        .get("limits")
        .filter(|v| v.is_array() || v.is_object())
        .unwrap_or(q);
    let window = |name: &str, row: &Value| {
        let (rank, label) = match name.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "five_hour" | "fivehour" | "5_hour" | "session" => (0, "5 小时"),
            "seven_day" | "sevenday" | "7_day" | "weekly_all" => (1, "每周"),
            "seven_day_opus" => (2, "Opus 每周"),
            "seven_day_sonnet" => (2, "Sonnet 每周"),
            _ => return None,
        };
        let percent = ["utilization", "used_percent", "usedPercent", "percent"]
            .iter()
            .find_map(|key| row.get(key))?;
        let reset = row.get("resets_at").unwrap_or(&row["resetsAt"]);
        Some((rank, used(percent, reset, label)?))
    };
    let mut five = None;
    let mut week = None;
    let mut model = None;
    let mut add = |name: &str, row: &Value| {
        if let Some((rank, r)) = window(name, row)
            && r.usable(now)
        {
            let dest = match rank {
                0 => &mut five,
                1 => &mut week,
                _ => &mut model,
            };
            dest.get_or_insert(r);
        }
    };
    if let Some(rows) = limits.as_array() {
        for row in rows {
            if let Some(name) = ["key", "name", "id", "window", "type", "kind"]
                .iter()
                .find_map(|key| row[key].as_str().filter(|s| !s.is_empty()))
            {
                add(name, row);
            }
        }
    } else {
        for (key, row) in limits.as_object()? {
            add(key, row);
        }
    }
    Limits::pair(five, week).or_else(|| model.map(Limits::single))
}

fn gemini(q: &Value, now: u64) -> Option<Limits> {
    let bucket = |row: &Value| match (
        row["family"].as_str(),
        row["window"].as_str(),
        row["id"].as_str(),
    ) {
        (Some("gemini"), Some("5h"), _) | (_, _, Some("gemini:5h" | "gemini-5h")) => (0, "5 小时"),
        (Some("gemini"), Some("weekly"), _) | (_, _, Some("gemini:weekly" | "gemini-weekly")) => {
            (1, "每周")
        }
        (Some("gemini"), _, _) => (2, "模型额度"),
        _ => (3, ""),
    };
    let model = |row: &Value| {
        let rank = if row["recommended"] == true { 0 } else { 1 };
        let name = ["model", "displayName", "id"]
            .iter()
            .find_map(|key| row[key].as_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let label = if name.contains("flash") {
            "Flash"
        } else if name.contains("pro") {
            "Pro"
        } else {
            "模型额度"
        };
        (rank, label)
    };
    let read = |row: &Value, label| {
        if row["disabled"] == true {
            return None;
        }
        reading(
            row["remainingFraction"].as_f64()? * 100.,
            &row["resetAt"],
            label,
        )
        .filter(|r| r.usable(now))
    };
    let mut slots: [Option<Reading>; 3] = [None, None, None];
    for row in q["buckets"].as_array().into_iter().flatten() {
        let (rank, label) = bucket(row);
        if let Some(slot) = slots.get_mut(rank)
            && let Some(r) = read(row, label)
            && slot.as_ref().is_none_or(|old| r.remaining < old.remaining)
        {
            *slot = Some(r);
        }
    }
    let [five, week, other] = slots;
    Limits::pair(five, week)
        .or_else(|| other.map(Limits::single))
        .or_else(|| {
            let (_, reading) = q["models"]
                .as_array()?
                .iter()
                .filter_map(|row| {
                    let (rank, label) = model(row);
                    Some((rank, read(row, label)?))
                })
                .min_by_key(|v| v.0)?;
            Some(Limits::single(reading))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: u64 = 1_767_225_600;

    fn fixture(provider: Provider, file: &str, data: Value) -> Option<Limits> {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".quosparr/accounts");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(file), data.to_string()).unwrap();
        read(home.path(), provider, NOW)
    }

    #[test]
    fn codex_uses_only_the_selected_primary_and_its_own_timestamp() {
        let mut doc = json!({
            "activeAccountId":"second", "currentAccountID":"first",
            "accounts":[{"id":"first","cachedQuota":{"primaryUsedPercent":99}},
               {"id":"second","cachedQuota":{
                   "primaryUsedPercent":12,"primaryWindowMinutes":300,
                   "primaryResetsAt":"2026-01-01T05:00:00Z",
                   "secondaryUsedPercent":93,"updatedAt":"2026-01-01T00:00:00.123Z"}}]
        });
        let r = fixture(Provider::Codex, "index.json", doc.clone()).unwrap();
        assert_eq!(
            (
                r.outer.remaining,
                r.outer.label.as_str(),
                r.outer.updated,
                r.outer.reset
            ),
            (88., "5 小时", Some(NOW), Some(NOW + 18000))
        );
        assert_eq!(r.inner.unwrap().remaining, 7.);
        let same = fixture(Provider::Codex, "index.json", doc.clone()).unwrap();
        doc["activeAccountId"] = json!("first");
        let other = fixture(Provider::Codex, "index.json", doc.clone()).unwrap();
        assert_eq!(r.source, same.source);
        assert_ne!(r.source, other.source);
        for id in [Value::Null, json!(""), json!("missing")] {
            doc["activeAccountId"] = id;
            assert!(fixture(Provider::Codex, "index.json", doc.clone()).is_none());
        }
    }

    fn current(provider: Provider, file: &str, quota: Value) -> Option<Limits> {
        fixture(
            provider,
            file,
            json!({"currentAccountID":"selected","accounts":[{
                "id":"selected","lastQuotaAt":"2026-01-01T00:00:00Z","cachedQuota":quota
            }]}),
        )
    }

    #[test]
    fn claude_reads_flat_and_nested_limits_without_treating_null_as_zero() {
        let read = |q| current(Provider::Claude, "claude-index.json", q);
        let r = read(json!({"five_hour":null,"seven_day":{"utilization":46.5}})).unwrap();
        assert_eq!(
            (r.outer.remaining, r.outer.label.as_str(), r.outer.updated),
            (53.5, "每周", Some(NOW))
        );
        let r = read(json!({"limits":[{"key":"seven_day","utilization":21},
            {"key":"five_hour","utilization":100,"resets_at":"2026-01-01T05:00:00Z"}]}))
        .unwrap();
        assert_eq!(
            (r.outer.remaining, r.outer.label.as_str(), r.outer.reset),
            (0., "5 小时", Some(NOW + 18000))
        );
        assert_eq!(r.inner.unwrap().remaining, 79.);
        assert_eq!(
            read(json!({"limits":{"session":{"usedPercent":10}}}))
                .unwrap()
                .outer
                .remaining,
            90.
        );
        assert!(read(json!({"limits":[],"five_hour":{"utilization":0}})).is_none());
    }

    #[test]
    fn gemini_prefers_standard_buckets_then_recommended_models_and_never_echoes_names() {
        let read = |q| current(Provider::Antigravity, "gemini-index.json", q);
        let r = read(json!({"buckets":[
            {"family":"claude","window":"5h","remainingFraction":0.12},
            {"family":"gemini","window":"weekly","remainingFraction":0.6},
            {"family":"gemini","window":"5h","remainingFraction":0.825}]}))
        .unwrap();
        assert_eq!(
            (r.outer.remaining, r.outer.label.as_str()),
            (82.5, "5 小时")
        );
        assert_eq!(r.inner.unwrap().remaining, 60.);
        let r = read(json!({"models":[{"remainingFraction":1},
            {"recommended":true,"displayName":"Private Gemini Pro test",
             "remainingFraction":0.4,"resetAt":"2026-01-01T05:00:00Z"}]}))
        .unwrap();
        assert_eq!(
            (r.outer.remaining, r.outer.label.as_str(), r.outer.reset),
            (40., "Pro", Some(NOW + 18000))
        );
        assert!(read(json!({"models":[{},{"remainingFraction":1.8}]})).is_none());
    }

    #[test]
    fn weekly_only_plans_never_gain_a_phantom_five_hour_ring() {
        for r in [
            codex(
                &json!({"primaryWindowMinutes":10080,"primaryUsedPercent":22}),
                NOW,
            ),
            codex(
                &json!({"secondaryWindowMinutes":10080,"secondaryUsedPercent":22}),
                NOW,
            ),
            claude(
                &json!({"five_hour":null,"seven_day":{"utilization":22}}),
                NOW,
            ),
            gemini(
                &json!({"buckets":[{"id":"gemini-weekly","remainingFraction":0.78},
                {"id":"gemini-5h","disabled":true,"remainingFraction":0.}] }),
                NOW,
            ),
        ] {
            let r = r.unwrap();
            assert_eq!((r.outer.label.as_str(), r.outer.remaining), ("每周", 78.));
            assert!(r.inner.is_none());
        }
    }

    #[test]
    fn grok_uses_included_usage_only() {
        let read = |q| current(Provider::Grok, "grok-index.json", q);
        let r = read(json!({"includedUsagePercent":0,"period":{
            "kind":"monthly","resetsAt":"2026-01-01T05:00:00Z"}}))
        .unwrap();
        assert_eq!(
            (r.outer.remaining, r.outer.label.as_str(), r.outer.reset),
            (100., "每月", Some(NOW + 18000))
        );
        assert!(read(json!({"usagePercent":60})).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlinks_even_when_the_target_looks_like_a_valid_index() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".quosparr/accounts");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("other.json"),
            json!({"currentAccountID":"a","accounts":[{
                "id":"a","cachedQuota":{"includedUsagePercent":50}
            }]})
            .to_string(),
        )
        .unwrap();
        std::os::unix::fs::symlink("other.json", dir.join("grok-index.json")).unwrap();
        assert!(read(home.path(), Provider::Grok, NOW).is_none());
    }
}
