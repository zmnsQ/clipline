//! Opt-in desktop meters. Store only provider switches with the library.
//! All lookups run outside the renderer and are scoped to enabled providers.
use crate::history::now;
use egui::{Context, ViewportId};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

mod agy;
mod cli;
mod codex;
mod quosparr;
pub(crate) mod statusline;
mod view;
use cli::{run_cli, run_codex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Provider {
    Codex,
    Gemini,
    Claude,
    Grok,
}
const ALL: [Provider; 4] = [
    Provider::Codex,
    Provider::Gemini,
    Provider::Claude,
    Provider::Grok,
];
const REFRESH: Duration = Duration::from_secs(300);

#[derive(Debug)]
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
    outer: Reading,
    inner: Option<Reading>,
}

impl Limits {
    fn single(outer: Reading) -> Self {
        Self { outer, inner: None }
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
                    outer,
                    inner: Some(inner),
                })
            }
            (a, b) => a.or(b).map(Self::single),
        }
    }

    fn current(self, stamp: u64) -> Option<Self> {
        Self::pair(
            Some(self.outer).filter(|r| r.usable(stamp)),
            self.inner.filter(|r| r.usable(stamp)),
        )
    }

    fn next_reset(&self) -> Option<u64> {
        self.outer
            .reset
            .into_iter()
            .chain(self.inner.as_ref().and_then(|r| r.reset))
            .min()
    }
}

fn read(home: &Path, provider: Provider, stamp: u64) -> Option<Limits> {
    if let Some(cached) = quosparr::read(home, provider, stamp).and_then(|r| r.current(stamp)) {
        return Some(cached);
    }
    match provider {
        Provider::Codex => codex::read(stamp),
        Provider::Gemini => agy::read(stamp),
        Provider::Claude => statusline::read(home, stamp),
        Provider::Grok => None,
    }
    .and_then(|r| r.current(stamp))
}

#[derive(Default)]
struct Meter {
    reading: Option<Limits>,
    pending: Option<mpsc::Receiver<Option<Limits>>>,
    next: Option<Instant>,
}

impl Meter {
    fn update(&mut self, ctx: &Context, provider: Provider, instant: Instant, stamp: u64) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(value) => self.reading = value,
                Err(mpsc::TryRecvError::Disconnected) => self.reading = None,
                Err(mpsc::TryRecvError::Empty) => return,
            }
            self.pending = None;
        }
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
                .map_or(REFRESH, |t| Duration::from_secs(t.saturating_sub(stamp)));
            ctx.request_repaint_after((next - instant).min(reset));
            return;
        }
        self.next = Some(instant + REFRESH);
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        if std::thread::Builder::new()
            .name("clipline-quota".into())
            .spawn(move || {
                let result = directories::BaseDirs::new()
                    .and_then(|dirs| read(dirs.home_dir(), provider, stamp));
                if tx.send(result).is_ok() {
                    wake.request_repaint_of(ViewportId::ROOT);
                }
            })
            .is_ok()
        {
            self.pending = Some(rx);
        }
        ctx.request_repaint_after(REFRESH);
    }
}

#[derive(Default)]
pub(crate) struct Quotas {
    meters: [Meter; 4],
    pub(crate) panel: bool,
}

impl Quotas {
    pub(crate) fn tick(&mut self, ctx: &Context, enabled: [bool; 4]) {
        if !enabled.contains(&true) {
            self.meters = Default::default();
            return;
        }
        let instant = Instant::now();
        let stamp = now();
        for (index, meter) in self.meters.iter_mut().enumerate() {
            if enabled[index] {
                meter.update(ctx, ALL[index], instant, stamp);
            } else {
                *meter = Meter::default();
            }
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
        quotas.tick(&Context::default(), [false; 4]);
        assert!(
            quotas
                .meters
                .iter()
                .all(|m| m.reading.is_none() && m.pending.is_none() && m.next.is_none())
        );
    }

    #[test]
    fn weekly_window_becomes_the_only_ring_when_five_hours_reset() {
        let sample = |label: &str, reset| Reading {
            label: label.into(),
            remaining: 0.,
            reset: Some(reset),
            updated: None,
        };
        let pair = Limits::pair(Some(sample("每周", 200)), Some(sample("5 小时", 100))).unwrap();
        assert_eq!(pair.outer.label, "5 小时");
        assert_eq!(pair.next_reset(), Some(100));
        let single = pair.current(100).unwrap();
        assert_eq!(single.outer.label, "每周");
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
