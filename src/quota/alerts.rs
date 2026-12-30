//! Transient reminders. The first sample establishes a baseline, so neither
//! startup nor enabling a provider can replay earlier alerts.
use super::*;

const SOON: u64 = 600;
const COOLDOWN: u64 = 45;
const MAX_AGE: u64 = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AlertKind {
    Low,
    Soon,
    Refilled,
    Scheduled,
    Completed,
}

#[derive(Clone, Debug)]
pub(crate) struct Alert {
    pub title: String,
    pub text: String,
    pub kind: AlertKind,
    pub provider: usize,
}

fn level(remaining: f32) -> u8 {
    if remaining <= 5. {
        2
    } else if remaining <= 20. {
        1
    } else {
        0
    }
}

struct Window {
    last: Reading,
    seen: u64,
    warned: u8,
    nearing: bool,
    raised: bool,
    pending: Option<(AlertKind, u64)>,
}

impl Window {
    fn new(reading: &Reading, now: u64) -> Self {
        Self {
            last: reading.clone(),
            seen: now,
            warned: level(reading.remaining),
            nearing: reading.reset.is_some_and(|t| t <= now.saturating_add(SOON)),
            raised: false,
            pending: None,
        }
    }

    fn observe(&mut self, reading: &Reading, now: u64) {
        // A delayed response, clock jump or long sleep isn't a usage event.
        if now < self.seen
            || now - self.seen > 1800
            || matches!((self.last.updated, reading.updated), (Some(a), Some(b)) if b < a)
        {
            *self = Self::new(reading, now);
            return;
        }
        let gain = reading.remaining - self.last.remaining;
        if self.last.reset.is_some_and(|t| t <= now) {
            *self = Self::new(reading, now);
            // A deadline alone never announces a refill. Wait for a real
            // increase in a fresh, usable reading from the same account.
            if gain >= 1. {
                self.pending = Some((AlertKind::Refilled, now));
            }
            return;
        }
        if self.last.reset != reading.reset
            && reading.reset.is_some_and(|t| t <= now.saturating_add(SOON))
        {
            self.nearing = true;
        }
        let severity = level(reading.remaining);
        if severity > self.warned {
            self.warned = severity;
            self.pending = Some((AlertKind::Low, now));
        } else if gain >= 25. && !self.raised && self.last.reset == reading.reset {
            self.raised = true;
            self.pending = Some((AlertKind::Refilled, now));
        } else if self.last.reset != reading.reset || gain > 0. {
            self.pending = None;
        }
        self.seen = now;
        self.last.clone_from(reading);
    }

    fn due(&mut self, now: u64) -> Option<u64> {
        let reset = self.last.reset?;
        if self.nearing || reset <= now || self.last.remaining > 30. {
            return None;
        }
        let seconds = reset - now;
        if seconds > SOON {
            return Some(seconds - SOON);
        }
        self.nearing = true;
        self.pending.get_or_insert((AlertKind::Soon, now));
        None
    }

    fn priority(&self, now: u64) -> Option<u8> {
        let (kind, at) = self.pending?;
        if now < at || now - at >= MAX_AGE || !self.last.usable(now) {
            return None;
        }
        Some(match kind {
            AlertKind::Low => 2 + level(self.last.remaining),
            AlertKind::Refilled => 2,
            AlertKind::Soon => 1,
            AlertKind::Scheduled | AlertKind::Completed => return None,
        })
    }

    fn message(&self, provider: usize, now: u64, limits: &Limits) -> Option<Alert> {
        let (kind, _) = self.pending?;
        let r = &self.last;
        let other = std::iter::once(&limits.outer)
            .chain(limits.inner.iter())
            .find(|item| item.label != r.label && item.usable(now) && item.remaining <= 20.);
        let close = r.reset.is_some_and(|t| t.saturating_sub(now) <= SOON);
        let advice = if r.remaining == 0. {
            "这份额度用完啦，先歇一会儿吧。".to_owned()
        } else if let Some(other) = other.filter(|o| o.remaining < r.remaining) {
            let name = if other.label == "每周" {
                "本周"
            } else {
                other.label.as_str()
            };
            if other.remaining == 0. {
                format!("{name}额度已用完，等重置后再试吧。")
            } else if other.remaining < 1. {
                format!("{name}额度不足 1%，先留给要紧的事吧。")
            } else {
                format!("{name}额度只剩 {}，记得省着用。", other.percent())
            }
        } else if close && r.remaining > 5. {
            "快重置啦，有需要就用吧！".to_owned()
        } else if r.remaining <= 5. {
            "先留给要紧的事吧。".to_owned()
        } else if r.remaining <= 20. {
            "省着点用，我会帮你留意。".to_owned()
        } else if kind == AlertKind::Refilled {
            "额度补上啦，放心使用！".to_owned()
        } else {
            "额度还够，放心使用！".to_owned()
        };
        let text = format!("{}。\n{advice}", r.description(now));
        Some(Alert {
            title: format!("{} · {}", ALL[provider].name(), self.last.label),
            text,
            kind,
            provider,
        })
    }
}

#[derive(Default)]
pub(super) struct Monitor {
    source: Option<u64>,
    windows: Vec<Window>,
}

impl Monitor {
    pub(super) fn observe(&mut self, reading: Option<&Limits>, now: u64) {
        let Some(limits) = reading else {
            for window in &mut self.windows {
                window.pending = None;
            }
            return;
        };
        if self.source != limits.source {
            self.windows.clear();
            self.source = limits.source;
        }
        self.windows.retain(|w| now.saturating_sub(w.seen) < 1800);
        for item in std::iter::once(&limits.outer).chain(limits.inner.iter()) {
            if !item.usable(now) {
                continue;
            }
            if let Some(window) = self.windows.iter_mut().find(|w| w.last.label == item.label) {
                window.observe(item, now);
            } else {
                self.windows.push(Window::new(item, now));
            }
        }
    }

    pub(super) fn schedule(&mut self, ctx: &Context, reading: Option<&Limits>, now: u64) {
        for window in &mut self.windows {
            if window
                .pending
                .is_some_and(|(_, at)| now.saturating_sub(at) >= MAX_AGE)
            {
                window.pending = None;
            }
            if !reading.is_some_and(|limits| {
                limits.outer.label == window.last.label
                    || limits
                        .inner
                        .as_ref()
                        .is_some_and(|r| r.label == window.last.label)
            }) || now < window.seen
                || !window.last.usable(now)
            {
                window.pending = None;
                continue;
            }
            if let Some(seconds) = window.due(now) {
                ctx.request_repaint_after(Duration::from_secs(seconds));
            }
        }
    }
}

impl Quotas {
    pub(super) fn schedule_alerts(&mut self, ctx: &Context, now: u64) {
        if self.last_alert.is_some_and(|at| now < at) {
            self.last_alert = None;
            self.clear_alerts();
        }
        if let Some(at) = self.last_alert
            && now - at < COOLDOWN
            && self.meters.iter().any(|m| {
                m.feed.as_ref().is_some_and(|f| f.pending(now))
                    || m.alerts.windows.iter().any(|w| w.pending.is_some())
            })
        {
            ctx.request_repaint_after(Duration::from_secs(COOLDOWN - (now - at)));
        }
    }

    pub(crate) fn clear_alerts(&mut self) {
        for meter in &mut self.meters {
            if let Some(feed) = &mut meter.feed {
                feed.clear_alert();
            }
            for window in &mut meter.alerts.windows {
                window.pending = None;
            }
        }
    }

    pub(crate) fn take_alert(&mut self, now: u64) -> Option<Alert> {
        if self
            .last_alert
            .is_some_and(|t| now.saturating_sub(t) < COOLDOWN)
        {
            return None;
        }
        // One message across all enabled meters, with critical lows first.
        let personal = self
            .meters
            .iter()
            .enumerate()
            .flat_map(|(i, m)| m.alerts.windows.iter().map(move |w| (i, w)))
            .filter_map(|(i, w)| Some((w.priority(now)?, i, w)))
            .max_by_key(|(priority, _, _)| *priority)
            .and_then(|(_, provider, window)| {
                window.message(provider, now, self.meters[provider].reading.as_ref()?)
            });
        let message = if let Some(personal) = personal {
            // Coalesce simultaneous personal readings. A confirmed personal
            // refill supersedes a general announcement for the same service.
            for meter in &mut self.meters {
                for window in &mut meter.alerts.windows {
                    window.pending = None;
                }
            }
            if personal.kind == AlertKind::Refilled
                && let Some(feed) = &mut self.meters[personal.provider].feed
            {
                feed.clear_completed();
            }
            personal
        } else {
            self.meters
                .iter_mut()
                .enumerate()
                .find_map(|(i, m)| m.feed.as_mut()?.take_alert(i, now))?
        };
        self.last_alert = Some(now);
        Some(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(label: &str, percent: f32, reset: u64) -> Reading {
        Reading {
            label: label.into(),
            remaining: percent,
            reset: Some(reset),
            updated: None,
        }
    }

    fn feed(quotas: &mut Quotas, provider: usize, now: u64, limits: Limits) {
        let meter = &mut quotas.meters[provider];
        meter.reading = Some(limits);
        meter.alerts.observe(meter.reading.as_ref(), now);
        meter
            .alerts
            .schedule(&Context::default(), meter.reading.as_ref(), now);
    }

    #[test]
    fn first_read_is_quiet_and_a_plunge_only_announces_the_most_urgent_level() {
        let mut q = Quotas::default();
        let val = |n| Limits::single(sample("每周", n, 10000));
        feed(&mut q, 0, 10, val(73.));
        assert!(q.take_alert(10).is_none());
        feed(&mut q, 0, 60, val(4.));
        let low = q.take_alert(60).unwrap();
        assert_eq!(low.kind, AlertKind::Low);
        assert_eq!(low.title, "ChatGPT · 每周");
        assert!(low.text.contains("4%"));
        for (t, n) in [(120, 7.), (180, 5.), (240, 2.)] {
            feed(&mut q, 0, t, val(n));
            assert!(q.take_alert(t).is_none());
        }
        q.tick(&Context::default(), [false; 4], [5; 4], true, true);
        feed(&mut q, 0, 300, val(1.));
        assert!(q.take_alert(300).is_none());
    }

    #[test]
    fn labels_survive_ring_reordering_and_alerts_are_coalesced() {
        let mut q = Quotas::default();
        let pair = |n| {
            Limits::pair(
                Some(sample("5 小时", n, 10000)),
                Some(sample("每周", 62., 100000)),
            )
            .unwrap()
        };
        feed(&mut q, 0, 100, pair(71.));
        feed(&mut q, 2, 100, pair(62.));
        feed(&mut q, 0, 130, pair(20.));
        let low = q.take_alert(130).unwrap();
        assert_eq!(low.kind, AlertKind::Low);
        assert_eq!(low.title, "ChatGPT · 5 小时");
        feed(&mut q, 0, 155, Limits::single(sample("每周", 18., 100000)));
        feed(&mut q, 2, 155, pair(5.));
        assert!(q.take_alert(174).is_none());
        let critical = q.take_alert(175).unwrap();
        assert_eq!(critical.provider, 2);
        assert!(critical.text.contains("5%"));
        assert!(q.take_alert(225).is_none());
        feed(&mut q, 0, 250, Limits::single(sample("每周", 5., 100000)));
        assert_eq!(q.take_alert(250).unwrap().title, "ChatGPT · 每周");
    }

    #[test]
    fn nearing_wakes_once_and_a_deadline_needs_confirmed_new_data() {
        let mut q = Quotas::default();
        feed(&mut q, 1, 300, Limits::single(sample("5 小时", 17., 1000)));
        let meter = &mut q.meters[1];
        assert_eq!(meter.alerts.windows[0].due(301), Some(99));
        meter
            .alerts
            .schedule(&Context::default(), meter.reading.as_ref(), 400);
        let soon = q.take_alert(400).unwrap();
        assert_eq!(soon.kind, AlertKind::Soon);
        assert!(soon.text.contains("10 分钟"));
        let meter = &mut q.meters[1];
        let instant = Instant::now();
        meter.next = Some(instant + REFRESH);
        assert_eq!(
            meter.defer_refresh(instant, 990),
            Some(Duration::from_secs(10))
        );
        assert!(meter.defer_refresh(instant, 1000).is_none());
        assert!(meter.reading.is_none());
        assert_eq!(meter.defer_refresh(instant, 1000), Some(REFRESH));
        meter.alerts.observe(None, 1000);
        assert!(q.take_alert(1000).is_none());
        feed(
            &mut q,
            1,
            1005,
            Limits::single(sample("5 小时", 96., 19000)),
        );
        let refilled = q.take_alert(1005).unwrap();
        assert_eq!(refilled.kind, AlertKind::Refilled);
        assert!(refilled.text.contains("96%"));
        feed(
            &mut q,
            1,
            1100,
            Limits::single(sample("5 小时", 96., 19000)),
        );
        assert!(q.take_alert(1100).is_none());
    }

    #[test]
    fn baseline_is_reset_after_account_change_expiry_or_a_clock_jump() {
        let mut q = Quotas::default();
        let val = |owner, n, reset| {
            let mut l = Limits::single(sample("每周", n, reset));
            l.source = Some(owner);
            l
        };
        for (t, l) in [
            (100, val(1, 81., 2000)),
            (150, val(2, 8., 2000)),
            (250, val(2, 8., 500)),
            (200, val(2, 2., 500)),
            (3400, val(2, 93., 5000)),
        ] {
            feed(&mut q, 0, t, l);
            assert!(q.take_alert(t).is_none());
        }
        feed(&mut q, 0, 3600, val(2, 13., 5000));
        assert!(q.take_alert(3700).is_none());
        feed(&mut q, 0, 3800, val(2, 2., 5000));
        q.clear_alerts();
        assert!(q.take_alert(3800).is_none());
    }

    #[test]
    fn advice_considers_both_windows_and_never_invents_a_deadline() {
        let mut q = Quotas::default();
        let pair = |n| {
            Limits::pair(
                Some(sample("5 小时", n, 10000)),
                Some(sample("每周", 5., 180100)),
            )
            .unwrap()
        };
        feed(&mut q, 0, 100, pair(2.));
        feed(&mut q, 0, 200, pair(86.));
        let text = q.take_alert(200).unwrap().text;
        assert!(text.contains("还剩 86%，距离重置还有 2 小时 44 分钟"));
        assert!(text.contains("本周额度只剩 5%") && !text.contains("放心使用"));
        feed(&mut q, 1, 200, Limits::single(sample("每周", 10., 180100)));
        feed(&mut q, 1, 300, Limits::single(sample("每周", 94., 180100)));
        let week = q.take_alert(300).unwrap();
        assert_eq!(week.title, "Antigravity · 每周");
        assert!(
            week.text.contains("还剩 94%，距离重置还有 2 天 1 小时")
                && week.text.contains("放心使用")
        );
        let mut reading = sample("每周", 0.4, 3600);
        assert_eq!(reading.countdown(3580), "距离重置不到 1 分钟");
        reading.reset = None;
        assert_eq!(reading.description(1), "还剩不足 1%，暂时查不到重置时间");
    }

    #[test]
    fn personal_refill_does_not_swallow_a_future_announcement() {
        let start = parse_time("2026-01-01T00:00:00Z").unwrap();
        let mut q = Quotas::default();
        let window = |n| Limits::single(sample("5 小时", n, start + 18000));
        feed(&mut q, 0, start - 60, window(5.));
        feed(&mut q, 0, start, window(100.));
        q.meters[0].feed=Some(public::Feed::simulated(Provider::Codex, br#"{
            "ok":true,"data":{
                "latestGlobal":{"id":"a","kind":"reset_completed","resetType":"global","completedAt":"2026-01-01T00:00:00Z"},
                "nextScheduled":{"id":"b","kind":"reset_scheduled","resetType":"global","scheduleState":"pending",
                "schedulePrecision":"datetime","scheduleBasis":"explicit","effectiveAt":"2026-01-04T00:00:00Z"}
            }}"#,start));
        assert_eq!(q.take_alert(start).unwrap().kind, AlertKind::Refilled);
        assert!(q.take_alert(start + 44).is_none());
        assert_eq!(q.take_alert(start + 45).unwrap().kind, AlertKind::Scheduled);
        assert!(q.take_alert(start + 90).is_none());
        assert_eq!(q.meters[0].reading.as_ref().unwrap().outer.remaining, 100.);
    }

    #[test]
    fn a_large_increase_in_one_cycle_is_reported_only_once() {
        let mut q = Quotas::default();
        let val = |n| Limits::single(sample("5 小时", n, 5000));
        feed(&mut q, 3, 100, val(20.));
        feed(&mut q, 3, 200, val(48.));
        assert_eq!(q.take_alert(200).unwrap().kind, AlertKind::Refilled);
        feed(&mut q, 3, 300, val(80.));
        assert!(q.take_alert(300).is_none());
    }
}
