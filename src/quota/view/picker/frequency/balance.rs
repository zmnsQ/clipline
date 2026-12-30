//! Only draw periods present in the same provider snapshot. A subscription
//! expiry and an allowance reset are distinct, including for monthly plans.
use super::*;

fn expiry(stamp: Option<u64>) -> Option<String> {
    let date = time::OffsetDateTime::from_unix_timestamp(stamp?.try_into().ok()?).ok()?;
    Some(format!(
        "{}-{:02}-{:02} {:02}:{:02} UTC",
        date.year(),
        u8::from(date.month()),
        date.day(),
        date.hour(),
        date.minute()
    ))
}

fn plan_color(provider: Provider, known: bool) -> (Color32, Color32) {
    if !known {
        return (rgb(0xe7edf5), SUB);
    }
    match provider {
        Provider::Codex => (rgb(0x25282f), WHITE),
        Provider::Antigravity => (rgb(0xe9e4ff), rgb(0x5c43bd)),
        Provider::Claude => (rgb(0xffe6d9), rgb(0xb34821)),
        Provider::Grok => (rgb(0xdde9ff), rgb(0x244c9e)),
    }
}

fn subscription(
    p: &Painter,
    at: Pos2,
    width: f32,
    provider: Provider,
    plan: Option<&str>,
    until: &str,
) {
    let date = until.split_whitespace().next().unwrap_or("未提供");
    let expiry = if date == "未提供" {
        "到期日未提供".into()
    } else {
        format!("到期 {date}")
    };
    let text = if width < 200. { 11. } else { 12. };
    let date_width = p.layout_no_wrap(expiry.clone(), font(text), SUB).size().x;
    let maximum = width - date_width - 7.;
    let name = plan.unwrap_or("套餐未知");
    let shortened = if width < 200. {
        name.strip_prefix("Google ")
            .or_else(|| name.strip_prefix("SuperGrok "))
            .unwrap_or(name)
    } else {
        name
    };
    let title = short(p, shortened, bold(text), maximum - 12.);
    let size = p.layout_no_wrap(title.clone(), bold(text), INK).size().x + 12.;
    let capsule = Rect::from_center_size(at + vec2(size * 0.5, 0.), vec2(size, 19.));
    let (bg, fg) = plan_color(provider, plan.is_some());
    p.rect_filled(capsule, 10, bg);
    p.text(
        capsule.center(),
        Align2::CENTER_CENTER,
        title,
        bold(text),
        fg,
    );
    label(p, capsule.right_center() + vec2(7., 0.), &expiry, text, SUB);
}

fn progress(p: &Painter, at: Pos2, width: f32, id: Id, slot: usize, reading: &Reading) {
    let period = number_label(reading);
    let percent = if reading.remaining > 0. && reading.remaining < 1. {
        "<1%".into()
    } else {
        reading.percent()
    };
    let ink = match reading.remaining {
        value if value <= 5. => RED,
        value if value <= 20. => rgb(0xd88012),
        _ if slot == 0 => BLUE,
        _ => rgb(0x8163e4),
    };
    let title_width = p.layout_no_wrap(period.clone(), bold(12.), SUB).size().x;
    let start = at.x + (title_width + 6.).clamp(24., 45.);
    p.text(
        at,
        Align2::LEFT_CENTER,
        short(p, &period, bold(12.), start - at.x - 5.),
        bold(12.),
        SUB,
    );
    let bar = rect(start, at.y - 2.75, at.x + width - start - 42., 5.5);
    p.rect_filled(bar, 3, rgb(0xdfe6f1));
    let value = motion::glide(
        p.ctx(),
        id.with(("allowance", slot)),
        reading.remaining / 100.,
        0.26,
    )
    .clamp(0., 1.);
    if value > 0. {
        let fill = Rect::from_min_size(bar.min, vec2((bar.width() * value).max(1.), bar.height()));
        p.rect_filled(fill, 3, ink);
    }
    p.text(
        at + vec2(width, 0.),
        Align2::RIGHT_CENTER,
        percent,
        bold(12.),
        if reading.remaining <= 20. { ink } else { INK },
    );
}

pub(super) fn paint(
    p: &Painter,
    r: Rect,
    provider: Provider,
    meter: &Meter,
    enabled: bool,
    account: Option<(String, String)>,
    id: Id,
) -> String {
    let detail = meter.account_detail(provider, enabled);
    let Some(limits) = meter.reading.as_ref().filter(|_| enabled) else {
        let truncated = short(p, &detail, font(13.), r.width());
        label(
            p,
            r.left_center(),
            &truncated,
            13.,
            if enabled { SUB } else { DIM },
        );
        return detail;
    };
    let until = account
        .as_ref()
        .map(|(date, _)| date.clone())
        .or_else(|| expiry(limits.expires))
        .unwrap_or_else(|| "未提供".into());
    let double = limits.inner.is_some();
    let dy = if r.width() < 200. { 17. } else { 19. };
    let top = r.left_center() - vec2(0., if double { dy + 1. } else { 11. });
    subscription(p, top, r.width(), provider, limits.plan, &until);
    let mut tip = format!("{detail}\n订阅到期  {until}");
    if let Some((_, cards)) = account {
        tip.push_str(&format!("   ·   重置卡 {cards}"));
    }
    for (i, (slot, reading)) in limits.number_rows().enumerate() {
        progress(
            p,
            top + vec2(0., dy + 3. + i as f32 * dy),
            r.width(),
            id,
            slot,
            reading,
        );
        tip.push_str(&format!(
            "\n{}  {}",
            number_label(reading),
            reading.description(now())
        ));
    }
    tip
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expiry_is_the_subscription_timestamp_only() {
        assert_eq!(expiry(None), None);
        assert_eq!(expiry(Some(u64::MAX)), None);
        assert_eq!(
            expiry(Some(1_900_000_000)).as_deref(),
            Some("2030-03-17 17:46 UTC")
        );
    }
    #[test]
    fn short_periods_and_weekly_have_stable_colors_even_if_one_is_missing() {
        let make = |label: &str| Reading {
            remaining: 55.,
            reset: None,
            updated: None,
            label: label.into(),
        };
        let pair = Limits::pair(Some(make("每周")), Some(make("5 小时"))).unwrap();
        let slots = |v: &Limits| {
            v.number_rows()
                .map(|(i, r)| (i, number_label(r)))
                .collect::<Vec<_>>()
        };
        assert_eq!(slots(&pair), [(0, "5h".into()), (1, "1w".into())]);
        assert_eq!(slots(&Limits::single(make("每周"))), [(1, "1w".into())]);
    }
}
