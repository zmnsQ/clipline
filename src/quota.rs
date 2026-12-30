//! Opt-in desktop meters. Store only provider switches with the library.
//! All lookups run outside the renderer and are scoped to enabled providers.
use crate::history::now;
use egui::{Context, ViewportId};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

mod account;
mod agy;
mod alerts;
pub(crate) use alerts::{Alert, AlertKind};
mod cli;
mod codex;
mod grok;
mod public;
pub(crate) mod statusline;
mod view;
use cli::{run_cli, run_codex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Provider {
    Codex,
    Antigravity,
    Claude,
    Grok,
}
const ALL: [Provider; 4] = [
    Provider::Codex,
    Provider::Antigravity,
    Provider::Claude,
    Provider::Grok,
];
const INTERVALS: [u8; 4] = [5, 10, 15, 30];
fn minutes(value: u8) -> u8 {
    if INTERVALS.contains(&value) {
        value
    } else {
        INTERVALS[0]
    }
}
#[cfg(test)]
const REFRESH: Duration = Duration::from_secs(300);

#[derive(Clone, Debug)]
struct Reading {
    remaining: f32,
    reset: Option<u64>,
    updated: Option<u64>,
    label: String,
}

fn parse_time(s: &str) -> Option<u64> {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339)
        .ok()?
        .unix_timestamp()
        .try_into()
        .ok()
}

impl Reading {
    fn countdown(&self, stamp: u64) -> String {
        let Some(reset) = self.reset else {
            return "暂时查不到重置时间".into();
        };
        let seconds = reset.saturating_sub(stamp);
        let minutes = seconds.div_ceil(60);
        let time = match seconds {
            0 => return "正在等待新的额度数据".into(),
            1..60 => return "距离重置不到 1 分钟".into(),
            60..3600 if minutes < 60 => format!("{minutes} 分钟"),
            _ if minutes < 1440 => {
                let hours = minutes / 60;
                match minutes % 60 {
                    0 => format!("{hours} 小时"),
                    rest => format!("{hours} 小时 {rest} 分钟"),
                }
            }
            _ => {
                let days = minutes / 1440;
                match minutes / 60 % 24 {
                    0 => format!("{days} 天"),
                    rest => format!("{days} 天 {rest} 小时"),
                }
            }
        };
        format!("距离重置还有 {time}")
    }

    fn percent(&self) -> String {
        if self.remaining > 0. && self.remaining < 1. {
            "不足 1%".to_owned()
        } else {
            format!("{:.0}%", self.remaining)
        }
    }

    fn description(&self, stamp: u64) -> String {
        let gap = if self.remaining > 0. && self.remaining < 1. {
            ""
        } else {
            " "
        };
        format!("还剩{gap}{}，{}", self.percent(), self.countdown(stamp))
    }

    fn usable(&self, now: u64) -> bool {
        (0.0..=100.).contains(&self.remaining)
            && self.reset.is_none_or(|t| t > now)
            && self
                .updated
                .is_none_or(|t| t <= now.saturating_add(300) && now.saturating_sub(t) < 1800)
    }
}

/// A provider may send either limit in the primary slot. Keep both periods
/// from one account snapshot. A missing or expired period is never a zero.
#[derive(Debug)]
struct Limits {
    source: Option<u64>,
    // Metadata belongs to this snapshot. A quota reset is not a plan expiry.
    plan: Option<&'static str>,
    expires: Option<u64>,
    account_hint: Option<String>,
    outer: Reading,
    inner: Option<Reading>,
}

impl Limits {
    fn single(outer: Reading) -> Self {
        Self {
            source: None,
            plan: None,
            expires: None,
            account_hint: None,
            outer,
            inner: None,
        }
    }

    fn pair(first: Option<Reading>, second: Option<Reading>) -> Option<Self> {
        match (first, second) {
            (Some(a), Some(b)) if a.label != b.label => {
                let (outer, inner) = if b.label == "5 小时" || a.label == "每周" {
                    (b, a)
                } else {
                    (a, b)
                };
                Some(Self {
                    source: None,
                    plan: None,
                    expires: None,
                    account_hint: None,
                    outer,
                    inner: Some(inner),
                })
            }
            (a, b) => a.or(b).map(Self::single),
        }
    }

    fn current(self, stamp: u64) -> Option<Self> {
        let mut limits = Self::pair(
            Some(self.outer).filter(|r| r.usable(stamp)),
            self.inner.filter(|r| r.usable(stamp)),
        )?;
        limits.source = self.source;
        limits.plan = self.plan;
        limits.expires = self.expires;
        limits.account_hint = self.account_hint;
        Some(limits)
    }

    fn next_reset(&self) -> Option<u64> {
        self.outer
            .reset
            .into_iter()
            .chain(self.inner.as_ref().and_then(|r| r.reset))
            .min()
    }
}

#[derive(Default)]
struct Snapshot {
    reading: Option<Limits>,
    account: codex::Account,
    issue: Option<&'static str>,
}

fn read(home: &Path, provider: Provider, stamp: u64) -> Snapshot {
    let mut result = Snapshot::default();
    let reading = match provider {
        Provider::Codex => {
            let (reading, account) = codex::read(home, stamp);
            result.account = account;
            reading
        }
        Provider::Antigravity => match agy::read(stamp) {
            Ok(value) => Some(value),
            Err(hint) => {
                result.issue = Some(hint);
                None
            }
        },
        Provider::Claude => statusline::read(home, stamp),
        Provider::Grok => grok::read(home, stamp),
    };
    result.reading = reading.and_then(|r| r.current(stamp));
    result
}

#[derive(Default)]
struct Meter {
    alerts: alerts::Monitor,
    feed: Option<public::Feed>,
    reading: Option<Limits>,
    pending: Option<mpsc::Receiver<Snapshot>>,
    account: codex::Account,
    issue: Option<&'static str>,
    next: Option<Instant>,
    interval: u8,
}

impl Meter {
    fn period(&self) -> Duration {
        Duration::from_secs(60 * u64::from(minutes(self.interval)))
    }

    fn set_interval(&mut self, chosen: u8) {
        let before = self.period();
        self.interval = minutes(chosen);
        let after = self.period();
        if before != after {
            self.next = self
                .next
                .and_then(|next| next.checked_sub(before))
                .map(|last| last + after);
        }
    }

    // The first tick at an expiry immediately retires just that window
    // and reserves a fresh query. Further ticks follow the normal interval.
    fn defer_refresh(&mut self, instant: Instant, stamp: u64) -> Option<Duration> {
        if self.reading.as_ref().is_some_and(|r| {
            !r.outer.usable(stamp) || r.inner.as_ref().is_some_and(|i| !i.usable(stamp))
        }) {
            self.reading = self.reading.take().and_then(|r| r.current(stamp));
            self.next = None;
        }
        if let Some(next) = self.next.filter(|t| *t > instant) {
            let reset = self
                .reading
                .as_ref()
                .and_then(Limits::next_reset)
                .map_or(self.period(), |t| {
                    Duration::from_secs(t.saturating_sub(stamp))
                });
            return Some((next - instant).min(reset));
        }
        self.next = Some(instant + self.period());
        None
    }

    fn update(&mut self, ctx: &Context, provider: Provider, instant: Instant, stamp: u64) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(value) => {
                    self.reading = value.reading;
                    self.account = value.account;
                    self.issue = value.issue;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.reading = None;
                    self.account = Default::default();
                    self.issue = None;
                }
                Err(mpsc::TryRecvError::Empty) => return,
            }
            self.pending = None;
            self.alerts.observe(self.reading.as_ref(), stamp);
        }
        if let Some(delay) = self.defer_refresh(instant, stamp) {
            ctx.request_repaint_after(delay);
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        if std::thread::Builder::new()
            .name("clipline-quota".into())
            .spawn(move || {
                let result = directories::BaseDirs::new()
                    .map(|dirs| read(dirs.home_dir(), provider, stamp))
                    .unwrap_or_default();
                if tx.send(result).is_ok() {
                    wake.request_repaint_of(ViewportId::ROOT);
                }
            })
            .is_ok()
        {
            self.pending = Some(rx);
        }
        ctx.request_repaint_after(self.period());
    }
}

#[derive(Default)]
pub(crate) struct Quotas {
    meters: [Meter; 4],
    last_alert: Option<u64>,
    pub(crate) panel: bool,
    details: codex::Details,
}

impl Quotas {
    pub(crate) fn tick(
        &mut self,
        ctx: &Context,
        enabled: [bool; 4],
        intervals: [u8; 4],
        public_resets: bool,
        reminders: bool,
    ) {
        if !enabled[0] {
            self.details = Default::default();
        }
        if !enabled.contains(&true) {
            self.meters = Default::default();
            self.last_alert = None;
            return;
        }
        let instant = Instant::now();
        let stamp = now();
        for (index, meter) in self.meters.iter_mut().enumerate() {
            if enabled[index] {
                meter.set_interval(intervals[index]);
                let provider = ALL[index];
                if public_resets && matches!(provider, Provider::Codex | Provider::Antigravity) {
                    if meter
                        .feed
                        .get_or_insert_with(Default::default)
                        .tick(ctx, provider, instant, stamp)
                    {
                        // A platform reset is a reason to recheck, never to top up a ring.
                        meter.next = None;
                    }
                } else {
                    meter.feed = None;
                }
                meter.update(ctx, provider, instant, stamp);
                meter.alerts.schedule(ctx, meter.reading.as_ref(), stamp);
            } else {
                *meter = Meter::default();
            }
        }
        if reminders {
            self.schedule_alerts(ctx, stamp);
        } else {
            self.clear_alerts();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_meters_never_launch_work_or_keep_previous_values() {
        let mut quotas = Quotas::default();
        quotas.meters[1].reading = Some(Limits::single(Reading {
            remaining: 25.,
            reset: None,
            updated: None,
            label: String::new(),
        }));
        quotas.tick(&Context::default(), [false; 4], [5; 4], true, true);
        assert!(
            quotas
                .meters
                .iter()
                .all(|m| m.reading.is_none() && m.pending.is_none() && m.next.is_none())
        );
    }

    #[test]
    fn refresh_periods_are_independent_and_relative_to_the_last_read() {
        let now = Instant::now();
        let mut meters: [Meter; 4] = Default::default();
        for (meter, mins) in meters.iter_mut().zip(INTERVALS) {
            meter.set_interval(mins);
            assert!(meter.defer_refresh(now, 100).is_none());
            assert_eq!(
                meter.next,
                Some(now + Duration::from_secs(60 * u64::from(mins)))
            );
        }
        meters[1].set_interval(30);
        assert_eq!(
            meters[1].defer_refresh(now + REFRESH, 400),
            Some(REFRESH * 5)
        );
        assert!(meters[0].defer_refresh(now + REFRESH, 400).is_none());
        meters[3].set_interval(0);
        assert!(meters[3].defer_refresh(now + REFRESH, 400).is_none());
        assert_eq!(meters[2].next, Some(now + REFRESH * 3));
    }

    #[test]
    fn weekly_window_becomes_the_only_ring_when_five_hours_reset() {
        let sample = |label: &str, reset| Reading {
            label: label.into(),
            remaining: 0.,
            reset: Some(reset),
            updated: None,
        };
        let mut pair =
            Limits::pair(Some(sample("每周", 200)), Some(sample("5 小时", 100))).unwrap();
        pair.plan = Some("Plus");
        pair.expires = Some(1_900_000_000);
        assert_eq!(pair.outer.label, "5 小时");
        assert_eq!(pair.next_reset(), Some(100));
        let single = pair.current(100).unwrap();
        assert_eq!(single.outer.label, "每周");
        assert_eq!(single.plan, Some("Plus"));
        assert_eq!(single.expires, Some(1_900_000_000));
        assert!(single.inner.is_none());
        assert!(single.current(200).is_none());
    }

    #[test]
    fn expired_or_invalid_quota_is_not_zero() {
        let mut value = Reading {
            remaining: 0.,
            reset: Some(16000),
            updated: Some(15000),
            label: String::new(),
        };
        assert!(value.usable(15000));
        assert!(!value.usable(16000));
        value.reset = None;
        assert!(!value.usable(17000));
        value.remaining = f32::NAN;
        assert!(!value.usable(15000));
        assert_eq!(
            parse_time("2026-01-01T08:00:00.213+08:00"),
            parse_time("2026-01-01T00:00:00Z")
        );
    }
}
