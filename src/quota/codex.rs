//! Codex app-server's stdio protocol uses one JSON message per line.
//! No thread, login, or account mutation is needed for this read.
use super::{Limits, Reading};
use serde_json::{Value, json};

mod subscription;
pub(super) use subscription::{Account, Details};

pub(super) fn read(home: &std::path::Path, now: u64) -> (Option<Limits>, Account) {
    let output = super::run_codex(requests().as_bytes());
    if let Some(result) = output.as_deref().and_then(reply) {
        return from_result(&result, now);
    }
    subscription::usage(home, now).unwrap_or_default()
}

fn requests() -> String {
    let init = json!({
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {
                "name": "clipline",
                "title": "Clipline",
                "version": env!("CARGO_PKG_VERSION")
            },
            "capabilities": null
        }
    });
    let ready = json!({"method": "initialized"});
    let read = json!({"id": 2, "method": "account/rateLimits/read"});
    format!("{init}\n{ready}\n{read}\n")
}

#[cfg(test)]
fn parse(output: &[u8], now: u64) -> Option<Limits> {
    from_result(&reply(output)?, now).0
}

fn reply(output: &[u8]) -> Option<Value> {
    for line in output.split(|b| *b == b'\n') {
        let Ok(reply) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        // Notifications and server-initiated requests aren't our response.
        if reply.get("method").is_some() {
            continue;
        }
        let id = reply["id"].as_u64();
        if matches!(id, Some(1 | 2)) && !reply["error"].is_null() {
            return None;
        }
        if id != Some(2) {
            continue;
        }
        return reply.get("result").filter(|v| v.is_object()).cloned();
    }
    None
}

fn from_result(result: &Value, now: u64) -> (Option<Limits>, Account) {
    let account = Account::from_result(result);
    // Never pick an arbitrary model-specific bucket from the map.
    let limits = result["rateLimitsByLimitId"]
        .get("codex")
        .filter(|v| v.is_object())
        .unwrap_or(&result["rateLimits"]);
    let mut pair = Limits::pair(
        window(&limits["primary"], now, "主额度"),
        window(&limits["secondary"], now, "次额度"),
    );
    if let Some(value) = &mut pair {
        value.source = account.source;
        let plan = limits["planType"]
            .as_str()
            .or_else(|| result["rateLimits"]["planType"].as_str());
        value.plan = super::account::plan(plan);
        value.account_hint = super::account::codex(
            value.plan,
            result["accountId"]
                .as_str()
                .filter(|_| account.source.is_some()),
        );
    }
    (pair, account)
}

fn window(value: &Value, now: u64, fallback: &str) -> Option<Reading> {
    let used = value["usedPercent"].as_f64()?;
    if !(0.0..=100.0).contains(&used) {
        return None;
    }
    let reset = match &value["resetsAt"] {
        Value::Null => None,
        t => Some(t.as_u64().filter(|t| *t > now)?),
    };
    let label = match value["windowDurationMins"].as_u64() {
        None | Some(0) => fallback.to_owned(),
        Some(10080) => "每周".to_owned(),
        Some(m) if m % 1440 == 0 => format!("{} 天", m / 1440),
        Some(m) if m % 60 == 0 => format!("{} 小时", m / 60),
        Some(m) => format!("{m} 分钟"),
    };
    Some(Reading {
        remaining: (100. - used) as f32,
        reset,
        updated: Some(now),
        label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_initializes_and_reads_usage() {
        let input = requests();
        assert!(input.ends_with('\n'));
        let calls: Vec<Value> = input
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0]["id"], 1);
        assert_eq!(calls[0]["method"], "initialize");
        assert_eq!(calls[0]["params"]["clientInfo"]["name"], "clipline");
        assert_eq!(calls[1], json!({"method":"initialized"}));
        assert_eq!(calls[2], json!({"id":2,"method":"account/rateLimits/read"}));
    }

    #[test]
    fn keeps_both_codex_windows_even_when_the_week_is_lower() {
        let output = br#"{"id":1,"result":{}}
{"method":"account/rateLimits/updated","params":{"rateLimits":{"primary":{"usedPercent":17}}}}
{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":55}},"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":22.5,"windowDurationMins":300,"resetsAt":999},"secondary":{"usedPercent":90,"windowDurationMins":10080}}}}}
"#;
        let reading = parse(output, 100).unwrap();
        assert_eq!(reading.outer.remaining, 77.5);
        assert_eq!(reading.inner.as_ref().unwrap().remaining, 10.);
        assert_eq!(reading.outer.label, "5 小时");
        assert_eq!(reading.outer.reset, Some(999));
        assert_eq!(reading.outer.updated, Some(100));
    }

    #[test]
    fn account_hint_uses_only_current_plan_and_validated_workspace_suffix() {
        let mut response = json!({
            "accountId":"selected-1234",
            "rateLimits":{"planType":"plus"},
            "rateLimitsByLimitId":{
                "other":{"planType":"enterprise"},
                "codex":{"primary":{"usedPercent":3}}
            }
        });
        let hint = |v: &Value| from_result(v, 0).0.unwrap().account_hint;
        assert_eq!(hint(&response).as_deref(), Some("Plus · 账号 …1234"));
        let pair = from_result(&response, 0).0.unwrap();
        assert_eq!(pair.plan, Some("Plus"));
        assert_eq!(pair.expires, None);
        response["accountId"] = json!("name@example.invalid");
        assert_eq!(hint(&response).as_deref(), Some("Plus"));
        response["rateLimitsByLimitId"]["codex"]["planType"] = json!("team");
        assert_eq!(hint(&response).as_deref(), Some("Team"));
    }

    #[test]
    fn falls_back_to_an_unexpired_secondary_in_the_legacy_response() {
        let output = br#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":99,"resetsAt":100},"secondary":{"usedPercent":15,"windowDurationMins":10080,"resetsAt":200}}}}"#;
        let reading = parse(output, 100).unwrap();
        assert_eq!(reading.outer.remaining, 85.);
        assert_eq!(reading.outer.label, "每周");
        assert!(reading.inner.is_none());
        assert_eq!(reading.outer.reset, Some(200));
        assert!(parse(output, 200).is_none());
    }

    #[test]
    fn bad_or_unrelated_responses_are_not_zero_usage() {
        for output in [
            r#"{"id":2,"error":{"code":-32603}}"#,
            r#"{"id":3,"result":{"rateLimits":{"primary":{"usedPercent":1}}}}"#,
            r#"{"id":2,"result":{"rateLimitsByLimitId":{"other":{"primary":{"usedPercent":1}}}}}"#,
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":-9}}}}"#,
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":115}}}}"#,
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":10,"resetsAt":"later"}}}}"#,
            "not json",
        ] {
            assert!(parse(output.as_bytes(), 100).is_none());
        }
    }
}
