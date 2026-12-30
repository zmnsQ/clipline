//! Build a short, non-persistent account hint from the same response as the
//! quota. Never render unrecognized plan values or unmasked identifiers.

use serde_json::Value;

pub(super) fn plan(value: Option<&str>) -> Option<&'static str> {
    let value = value?.trim();
    if value.len() > 48 {
        return None;
    }
    Some(match value.to_ascii_lowercase().as_str() {
        "free" => "Free",
        "go" => "Go",
        "plus" => "Plus",
        "pro" => "Pro",
        "pro_lite" | "prolite" | "pro lite" => "Pro Lite",
        "pro_5x" | "pro 5x" => "Pro 5x",
        "pro_20x" | "pro 20x" => "Pro 20x",
        "team" => "Team",
        "business" => "Business",
        "enterprise" => "Enterprise",
        "edu" => "Edu",
        "ultra" => "Ultra",
        "max" => "Max",
        "supergrok" | "super_grok" => "SuperGrok",
        "supergrok heavy" | "supergrok_heavy" | "super_grok_heavy" => "SuperGrok Heavy",
        "premium" => "Premium",
        "premium+" | "premium_plus" => "Premium+",
        "google ai plus" | "google_ai_plus" => "Google AI Plus",
        "google ai pro" | "google_ai_pro" => "Google AI Pro",
        "google ai ultra" | "google_ai_ultra" => "Google AI Ultra",
        _ => return None,
    })
}

// Look only at subscription fields on the provider's selected account.
// In particular, never use a model, quota bucket, renewal or billing period.
pub(super) fn subscription_plan(data: &Value) -> Option<&'static str> {
    [
        "/subscription/plan",
        "/subscription/planType",
        "/subscription/plan_type",
        "/plan",
        "/planType",
        "/plan_type",
    ]
    .into_iter()
    .find_map(|path| {
        let value = data.pointer(path)?;
        plan(value.as_str().or_else(|| value["name"].as_str()))
    })
}

pub(super) fn subscription_expiry(data: &Value) -> Option<u64> {
    [
        "/subscription/expiresAt",
        "/subscription/expires_at",
        "/subscriptionExpiresAt",
        "/subscription_expires_at",
    ]
    .into_iter()
    .find_map(|path| {
        let value = data.pointer(path)?;
        let stamp = if let Some(s) = value.as_str() {
            super::parse_time(s).or_else(|| s.parse::<u64>().ok())?
        } else {
            value.as_u64()?
        };
        // Accept only unambiguous contemporary Unix seconds or milliseconds.
        match stamp {
            946_684_800..4_102_444_800 => Some(stamp),
            946_684_800_000..4_102_444_800_000 => Some(stamp / 1000),
            _ => None,
        }
    })
}

fn summary(tier: Option<&str>, masked: Option<String>) -> Option<String> {
    match (plan(tier), masked) {
        (Some(name), Some(hint)) => Some(format!("{name} · {hint}")),
        (Some(name), None) => Some(name.into()),
        (None, hint) => hint,
    }
}

pub(super) fn codex(tier: Option<&str>, workspace: Option<&str>) -> Option<String> {
    let masked = workspace
        .filter(|id| id.len() >= 6 && id.is_ascii())
        .map(|id| format!("账号 …{}", &id[id.len() - 4..]));
    summary(tier, masked)
}

pub(super) fn antigravity(tier: Option<&str>, email: Option<&str>) -> Option<String> {
    let masked = email.and_then(|address| {
        let (local, host) = address.trim().split_once('@')?;
        let (domain, suffix) = host.split_once('.')?;
        if host.contains('@') || suffix.is_empty() || local.is_empty() || domain.is_empty() {
            return None;
        }
        let initial = |part: &str| {
            part.chars()
                .next()
                .filter(|c| c.is_ascii_alphanumeric() && part.len() > 1)
                .unwrap_or('*')
        };
        Some(format!("{}…@{}…", initial(local), initial(domain)))
    });
    summary(tier, masked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_subscription_expiry_is_a_plan_date() {
        use serde_json::json;
        for v in [
            json!({"subscription":{"expiresAt":"2030-01-01T00:00:00Z"}}),
            json!({"subscription_expires_at":1_893_456_000}),
            json!({"subscriptionExpiresAt":"1893456000000"}),
        ] {
            assert_eq!(subscription_expiry(&v), Some(1_893_456_000));
        }
        let unrelated = json!({"expiresAt":1_893_456_000, "resets_at":1_893_456_000,
            "billingPeriodEnd":1_893_456_000, "subscription":{"renewsAt":1_893_456_000,"expires_at":0}});
        assert_eq!(subscription_expiry(&unrelated), None);
    }

    #[test]
    fn labels_never_reveal_raw_ids_emails_or_unknown_plan_strings() {
        assert_eq!(
            codex(Some("plus"), Some("qa-demo")).as_deref(),
            Some("Plus · 账号 …demo")
        );
        assert_eq!(
            codex(Some("business"), Some("abcd")).as_deref(),
            Some("Business")
        );
        assert_eq!(codex(Some("private-plan-string"), None), None);
        assert_eq!(
            antigravity(Some("google_ai_pro"), Some("example@example.invalid")).as_deref(),
            Some("Google AI Pro · e…@e…")
        );
        assert_eq!(
            antigravity(None, Some("x@y.invalid")).as_deref(),
            Some("*…@*…")
        );
        assert_eq!(antigravity(None, Some("not-an-email")), None);
    }
}
