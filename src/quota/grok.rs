//! Ask the installed Grok Build agent for its current included credits.
//! The CLI owns authentication. No session, prompt or tool call is needed.
use super::{Limits, Reading, cli::invoke, parse_time};
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn read(_home: &Path, now: u64) -> Option<Limits> {
    // Other binaries also use this name. Verify the dedicated agent command
    // before passing anything that an interactive CLI could treat as a prompt.
    let help = invoke("grok", &["--help"], None)?;
    let help = std::str::from_utf8(&help).ok()?;
    if !help.contains("Grok Build")
        || !help
            .lines()
            .any(|line| line.split_whitespace().next() == Some("agent"))
    {
        return None;
    }
    let reply = invoke(
        "grok",
        &["agent", "--no-leader", "stdio"],
        Some(requests().as_bytes()),
    )?;
    parse(&reply, now)
}

fn requests() -> String {
    let init = json!({
        "jsonrpc":"2.0", "id":1, "method":"initialize",
        "params":{
            "protocolVersion":1, "clientCapabilities":{},
            "clientInfo":{"name":"clipline","version":env!("CARGO_PKG_VERSION")}
        }
    });
    // ACP encodes extension methods with a leading underscore on the wire.
    let billing = json!({"jsonrpc":"2.0","id":2,"method":"_x.ai/billing","params":{}});
    format!("{init}\n{billing}\n")
}

fn parse(bytes: &[u8], now: u64) -> Option<Limits> {
    for line in bytes.split(|c| *c == b'\n') {
        let Ok(reply) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if reply.get("method").is_some() || reply["id"] != 2 {
            continue;
        }
        if !reply["error"].is_null() {
            return None;
        }
        // Some agent versions wrap the extension response once more.
        let result = &reply["result"];
        return included(&result.get("result").unwrap_or(result)["config"], now);
    }
    None
}

fn included(config: &Value, now: u64) -> Option<Limits> {
    let period = &config["currentPeriod"];
    let (label, end) = match period["type"].as_str() {
        Some("USAGE_PERIOD_TYPE_WEEKLY") => ("每周", &period["end"]),
        Some("USAGE_PERIOD_TYPE_MONTHLY") => ("每月", &period["end"]),
        _ if !period.is_null() => ("本周期", &period["end"]),
        _ if !config["monthlyLimit"].is_null() => ("每月", &config["billingPeriodEnd"]),
        _ => ("本周期", &config["billingPeriodEnd"]),
    };
    let reset = if end.is_null() {
        None
    } else {
        Some(parse_time(end.as_str()?).filter(|t| *t > now)?)
    };
    if !period["start"].is_null() && parse_time(period["start"].as_str()?)? > now {
        return None;
    }
    let used = match config.get("creditUsagePercent") {
        // The credits endpoint can omit a zero just after a reset. Require
        // an actual current window before interpreting a missing value as zero.
        None if !period.is_null() && label != "本周期" && reset.is_some() => 0.,
        None if period.is_null() => {
            // Older Build clients expose the included monthly allowance in
            // cents. Never combine it with purchased or on-demand credits.
            let limit = config["monthlyLimit"]["val"].as_u64().filter(|n| *n > 0)?;
            let used = config["used"].as_object()?;
            let cents = match used.get("val") {
                Some(n) => n.as_u64()?,
                None if used.is_empty() => 0,
                None => return None,
            };
            (100. * cents as f64 / limit as f64).min(100.)
        }
        value => value?.as_f64()?,
    };
    if !(0.0..=100.0).contains(&used) {
        return None;
    }
    let mut limits = Limits::single(Reading {
        remaining: (100. - used) as f32,
        reset,
        updated: Some(now),
        label: label.into(),
    });
    limits.plan = super::account::subscription_plan(config);
    limits.expires = super::account::subscription_expiry(config);
    Some(limits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscription_metadata_is_distinct_from_billing_period() {
        let mut config =
            json!({"creditUsagePercent":15, "billingPeriodEnd":"2030-01-01T00:00:00Z"});
        let plain = included(&config, 100).unwrap();
        assert_eq!(plain.expires, None);
        assert_eq!(plain.plan, None);
        config["subscription"] = json!({"plan":"SuperGrok", "expiresAt":"2031-01-01T00:00:00Z"});
        let data = included(&config, 100).unwrap();
        assert_eq!(data.plan, Some("SuperGrok"));
        assert_eq!(data.expires, Some(1_924_992_000));
        assert_ne!(data.expires, data.outer.reset);
    }

    #[test]
    fn only_initializes_and_reads_the_acp_billing_extension() {
        let calls = requests()
            .lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["method"], "initialize");
        assert_eq!(calls[0]["params"]["clientCapabilities"], json!({}));
        assert_eq!(
            calls[1],
            json!({"jsonrpc":"2.0","id":2,"method":"_x.ai/billing","params":{}})
        );
    }

    #[test]
    fn reads_only_the_subscription_window_in_the_requested_response() {
        let bytes = br#"{"jsonrpc":"2.0","id":1,"result":{}}
{"jsonrpc":"2.0","id":2,"method":"notice","result":{"config":{"creditUsagePercent":1}}}
{"jsonrpc":"2.0","id":2,"result":{"result":{"config":{"creditUsagePercent":17.5,"currentPeriod":{"type":"USAGE_PERIOD_TYPE_WEEKLY","end":"2030-01-01T00:00:00Z"},"prepaidBalance":{"val":999},"onDemandUsed":{"val":70}}}}}"#;
        let limits = parse(bytes, 110).unwrap();
        assert_eq!(limits.outer.remaining, 82.5);
        assert_eq!(limits.outer.label, "每周");
        assert_eq!(limits.outer.reset, Some(1_893_456_000));
        assert!(limits.inner.is_none());
        assert!(parse(bytes, 1_893_456_000).is_none());
    }

    #[test]
    fn reads_active_monthly_windows_and_legacy_build_allowances() {
        let bytes = br#"{"jsonrpc":"2.0","id":2,"result":{"config":{"currentPeriod":{"type":"USAGE_PERIOD_TYPE_MONTHLY","start":"2029-12-01T00:00:00Z","end":"2030-01-01T00:00:00Z"}}}}"#;
        assert!(parse(bytes, 100).is_none());
        let current = parse(bytes, 1_893_400_000).unwrap();
        assert_eq!(current.outer.remaining, 100.);
        assert_eq!(current.outer.label, "每月");
        let legacy = json!({"monthlyLimit":{"val":2000},"used":{"val":500}});
        assert_eq!(included(&legacy, 100).unwrap().outer.remaining, 75.);
    }

    #[test]
    fn errors_and_unrelated_balances_are_not_a_quota() {
        for value in [
            json!({"id":2,"error":{"code":-32601}}),
            json!({"id":2,"result":{"config":null}}),
            json!({"id":2,"result":{"config":{"prepaidBalance":{"val":2000}}}}),
            json!({"id":2,"result":{"config":{"creditUsagePercent":-1}}}),
            json!({"id":2,"result":{"config":{"creditUsagePercent":null,"currentPeriod":{"type":"USAGE_PERIOD_TYPE_WEEKLY","end":"2030-01-01T00:00:00Z"}}}}),
            json!({"id":2,"result":{"config":{"creditUsagePercent":25,"currentPeriod":{"end":"bad"}}}}),
        ] {
            assert!(parse(value.to_string().as_bytes(), 100).is_none());
        }
    }
}
