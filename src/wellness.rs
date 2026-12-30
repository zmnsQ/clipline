//! Opt-in reminders. Only explicit city searches and enabled forecast
//! reminders use the network. Session timers never persist usage data.
mod activity;
mod icons;
mod view;
mod weather;

use crate::history::now;
use egui::{Context, ViewportId};
pub(crate) use icons::{bell, glyph};
use serde::{Deserialize, Serialize};
use std::{sync::mpsc, time::Duration};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct City {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Clone, Debug)]
struct Forecast {
    temp: f32,
    drop_c: f32,
    rain: u8,
    severe: Option<String>,
    sunset: u64,
    day: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub enabled: [bool; 6],
    intervals: [u16; 2],
    city: Option<City>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: [false; 6],
            intervals: [60, 45],
            city: None,
        }
    }
}

pub(crate) struct Notice {
    pub index: usize,
    pub title: String,
    pub text: String,
}

type Reply<T> = mpsc::Receiver<Result<T, String>>;
fn request<T: Send + 'static>(
    ctx: &Context,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Reply<T> {
    let (tx, rx) = mpsc::channel();
    let context = ctx.clone();
    let _ = std::thread::Builder::new()
        .name("clipline-weather".into())
        .spawn(move || {
            if tx.send(work()).is_ok() {
                context.request_repaint_of(ViewportId::ROOT);
            }
        });
    rx
}
fn poll<T>(request: &mut Option<Reply<T>>) -> Option<Result<T, String>> {
    let reply = match request.as_ref()?.try_recv() {
        Ok(result) => result,
        Err(mpsc::TryRecvError::Disconnected) => Err("暂时无法连接天气服务".into()),
        Err(mpsc::TryRecvError::Empty) => return None,
    };
    *request = None;
    Some(reply)
}

#[derive(Default)]
pub(crate) struct Wellness {
    settings: Preferences,
    deadlines: [u64; 2],
    check_at: u64,
    forecast: Option<Forecast>,
    fetch: Option<Reply<Forecast>>,
    next_fetch: u64,
    error: Option<String>,
    last_weather: [Option<u64>; 4],
    pending: [Option<(u64, Notice)>; 6],
    next_notice: u64,
    editor: view::Editor,
}
impl Wellness {
    pub(crate) fn sync(&mut self, ctx: &Context, settings: &Preferences) {
        if !settings.enabled.contains(&true)
            && !self.settings.enabled.contains(&true)
            && settings == &self.settings
        {
            return;
        }
        let stamp = now();
        if settings != &self.settings {
            self.reconfigure(settings, stamp);
        }
        if !self.settings.enabled.contains(&true) {
            return;
        }
        if self.settings.enabled[2..].contains(&true)
            && let Some(city) = &self.settings.city
        {
            if stamp >= self.next_fetch && self.fetch.is_none() {
                let city = city.clone();
                self.fetch = Some(request(ctx, move || weather::forecast(&city)));
            }
            if let Some(result) = poll(&mut self.fetch) {
                self.next_fetch = stamp + if result.is_ok() { 1800 } else { 600 };
                self.check_at = 0;
                self.error = result.as_ref().err().cloned();
                self.forecast = result.ok();
            }
        }
        if stamp >= self.check_at {
            let idle = if self.settings.enabled[1] {
                activity::idle_seconds().unwrap_or_default()
            } else {
                0
            };
            self.schedule(stamp, idle);
        }
        ctx.request_repaint_after(Duration::from_secs(
            self.check_at.saturating_sub(stamp).max(1),
        ));
    }
    fn reconfigure(&mut self, next: &Preferences, stamp: u64) {
        for (i, slot) in self.pending.iter_mut().enumerate() {
            if !next.enabled[i] {
                *slot = None;
            }
        }
        for i in 0..2 {
            if !self.settings.enabled[i] || next.intervals[i] != self.settings.intervals[i] {
                self.deadlines[i] = stamp + u64::from(next.intervals[i].clamp(1, 180)) * 60;
                self.pending[i] = None;
            }
        }
        if self.settings.city != next.city || !next.enabled[2..].contains(&true) {
            self.forecast = None;
            self.fetch = None;
            self.error = None;
            self.next_fetch = 0;
            self.last_weather = [None; 4];
            for slot in &mut self.pending[2..] {
                *slot = None;
            }
        }
        self.settings = next.clone();
        self.check_at = 0;
    }

    fn schedule(&mut self, stamp: u64, idle: u64) {
        self.check_at = stamp + 20;
        for i in 0..2 {
            if !self.settings.enabled[i] {
                continue;
            }
            let minutes = self.settings.intervals[i].clamp(1, 180);
            let interval = 60 * u64::from(minutes);
            if i == 1 && idle >= 180 {
                self.deadlines[i] = stamp + interval;
                self.pending[i] = None;
            } else if stamp >= self.deadlines[i] {
                let (title, text) = if i == 0 {
                    ("喝水时间", "喝口水，给自己一点小休息吧。".into())
                } else {
                    (
                        "起来活动一下",
                        format!("已连续使用电脑 {minutes} 分钟，伸个懒腰吧。"),
                    )
                };
                self.pending[i] = Some((
                    stamp,
                    Notice {
                        index: i,
                        title: title.into(),
                        text,
                    },
                ));
                self.deadlines[i] = stamp + interval;
            }
            self.check_at = self.check_at.min(self.deadlines[i]);
        }
        let Some(data) = self.forecast.as_ref() else {
            return;
        };
        let sunset = data.sunset.saturating_sub(stamp);
        let risks = [
            data.drop_c >= 5.,
            data.rain >= 60,
            data.severe.is_some(),
            (1..=1800).contains(&sunset),
        ];
        for (slot, risk) in risks.into_iter().enumerate() {
            let index = slot + 2;
            let id = if index == 5 { data.sunset } else { data.day };
            if !risk || !self.settings.enabled[index] || self.last_weather[slot] == Some(id) {
                continue;
            }
            let city = self
                .settings
                .city
                .as_ref()
                .map_or("", |c| c.name.split(" · ").next().unwrap_or_default());
            let (title, text) = match index {
                2 => (
                    "降温提醒",
                    format!("未来 6 小时预计降温 {:.0}°C，记得添衣。", data.drop_c),
                ),
                3 => (
                    "降雨提醒",
                    format!("未来 3 小时降水概率最高 {}%，出门带伞。", data.rain),
                ),
                4 => (
                    "天气风险",
                    format!(
                        "未来 3 小时可能有{}，请留意当地预警。",
                        data.severe.as_deref().unwrap_or_default()
                    ),
                ),
                _ => (
                    "日落提醒",
                    format!("距离日落还有约 {} 分钟。", sunset.div_ceil(60)),
                ),
            };
            self.pending[index] = Some((
                stamp,
                Notice {
                    index,
                    title: format!("{title} · {city}"),
                    text,
                },
            ));
            self.last_weather[slot] = Some(id);
        }
    }
    pub(crate) fn take_notice(&mut self) -> Option<Notice> {
        self.pop(now())
    }
    fn pop(&mut self, stamp: u64) -> Option<Notice> {
        if stamp < self.next_notice {
            return None;
        }
        for i in [4, 5, 3, 2, 0, 1] {
            if let Some((time, notice)) = self.pending[i].take()
                && stamp.saturating_sub(time) < 600
                && self.settings.enabled[i]
            {
                self.next_notice = stamp + 60;
                return Some(notice);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn away_time_resets_the_sitting_clock_and_disabled_types_do_not_fire() {
        let mut w = Wellness::default();
        let mut s = Preferences::default();
        s.enabled[1] = true;
        w.reconfigure(&s, 0);
        w.schedule(2700, 195);
        assert!(w.pop(2700).is_none());
        w.schedule(5400, 0);
        assert_eq!(w.pop(5400).unwrap().index, 1);
        s.enabled[0] = true;
        s.enabled[1] = false;
        w.reconfigure(&s, 5400);
        w.schedule(9000, 0);
        assert_eq!(w.pop(9000).unwrap().index, 0);
        assert!(w.pop(9061).is_none());
    }
    #[test]
    fn risks_are_deduplicated_and_spaced_with_severe_first() {
        let mut w = Wellness::default();
        w.settings.enabled[2..].fill(true);
        w.forecast = Some(Forecast {
            temp: 22.,
            drop_c: 6.,
            rain: 62,
            severe: Some("雷暴".into()),
            sunset: 2700,
            day: 1,
        });
        w.schedule(900, 0);
        assert_eq!(w.pop(900).unwrap().index, 4);
        assert!(w.pop(950).is_none());
        for (at, index) in [(960, 5), (1020, 3), (1080, 2)] {
            w.schedule(at, 0);
            assert_eq!(w.pop(at).unwrap().index, index);
        }
        w.schedule(1140, 0);
        assert!(w.pop(1140).is_none());
    }
}
