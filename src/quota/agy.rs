//! Antigravity's dedicated usage subcommand. No prompt, login or token lookup.
use super::{Limits, Reading, parse_time, run_cli};
use serde::Deserialize;

pub(super) fn read(now: u64) -> Option<Limits> {
    // Older versions can interpret a command as a model prompt. Never fall
    // back to print mode, even when a previous request failed.
    let args = usage_args(&run_cli("agy", &["--version"])?)?;
    let raw = run_cli("agy", &args)?;
    parse(&raw, now)
}

fn usage_args(raw: &[u8]) -> Option<[&'static str; 3]> {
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
    (parts.next().is_none() && version >= [1, 5, 22]).then_some([
        "usage",
        "--output-format",
        "json",
    ])
}

#[derive(Deserialize)]
struct Usage {
    status: String,
    num_turns: u32,
    command: Command,
}

#[derive(Deserialize)]
struct Command {
    name: String,
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    groups: Vec<Group>,
}

#[derive(Deserialize)]
struct Group {
    buckets: Vec<Bucket>,
}

#[derive(Deserialize)]
struct Bucket {
    id: String,
    #[serde(default)]
    disabled: bool,
    // The CLI omits numeric zero for an exhausted bucket.
    #[serde(default)]
    remaining_fraction: f64,
    #[serde(default)]
    reset_time: String,
}

fn parse(raw: &[u8], now: u64) -> Option<Limits> {
    let result: Usage = serde_json::from_slice(raw).ok()?;
    if result.status != "SUCCESS" || result.num_turns != 0 || result.command.name != "usage" {
        return None;
    }

    // Keep the same window priority and fixed labels as the cached source.
    let mut five_hours: Option<Reading> = None;
    let mut weekly: Option<Reading> = None;
    for group in result.command.data.groups {
        for bucket in group.buckets {
            if bucket.disabled {
                continue;
            }
            let (window, label) = match bucket.id.as_str() {
                "gemini-5h" | "gemini:5h" => (&mut five_hours, "5 小时"),
                "gemini-weekly" | "gemini:weekly" => (&mut weekly, "每周"),
                _ => continue,
            };
            if !(0.0..=1.0).contains(&bucket.remaining_fraction) {
                continue;
            }
            let reset = match bucket.reset_time.as_str() {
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
            let remaining = (bucket.remaining_fraction * 100.) as f32;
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
    Limits::pair(five_hours, weekly)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn report(buckets: Value) -> Value {
        json!({
            "status": "SUCCESS", "num_turns": 0,
            "command": {"name":"usage", "data":{"groups":[{"buckets": buckets}]}}
        })
    }

    fn reading(report: Value) -> Option<Limits> {
        parse(&serde_json::to_vec(&report).unwrap(), 71)
    }

    #[test]
    fn requires_the_dedicated_subcommand() {
        for version in ["1.5.22", "v1.6.0\r\n", "2.0.0"] {
            assert_eq!(
                usage_args(version.as_bytes()),
                Some(["usage", "--output-format", "json"])
            );
        }
        for version in ["1.5.21", "1.4.999", "2", "v2..2", "2.0.0.1", "2.0.0-beta"] {
            assert!(usage_args(version.as_bytes()).is_none());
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
        assert_eq!(r.outer.updated, Some(71));
        assert_eq!(r.outer.label, "5 小时");
    }

    #[test]
    fn exhausted_is_distinct_from_unavailable() {
        let r = reading(report(json!([
            {"id":"gemini:weekly","reset_time":"1970-01-01T00:00:00Z"}
        ])))
        .unwrap();
        assert_eq!(r.outer.remaining, 0.);
        assert!(r.inner.is_none());
        assert_eq!(r.outer.reset, None);
        assert_eq!(r.outer.label, "每周");
        assert!(reading(report(json!([{"id":"gemini-5h","disabled":true}]))).is_none());
        assert!(reading(report(json!([{"id":"3p-5h"}]))).is_none());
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
