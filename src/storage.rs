//! Opt-in USB reporting. Native device APIs are used only in child processes
//! that exit before loading the clipboard, window system or application store.
use crate::history::Library;
use egui::{Context, ViewportId};
use serde::{Deserialize, Serialize};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod macos;
#[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod ntfs;
mod process;
mod view;
#[cfg(windows)]
mod windows;
pub(crate) use process::helper;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Kind {
    Flash,
    Drive,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Volume {
    id: String,
    device: String,
    name: String,
    mount: String,
    filesystem: String,
    kind: Kind,
    total: u64,
    free: u64,
    read_only: bool,
    media_locked: bool,
}
impl Volume {
    fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
    fn ntfs(&self) -> bool {
        self.filesystem.eq_ignore_ascii_case("ntfs")
    }
    fn can_remount(&self) -> bool {
        self.read_only
            && self.ntfs()
            && !self.media_locked
            && !self.id.is_empty()
            && !self.mount.starts_with("/Volumes/Clipline-")
            && self
                .device
                .strip_prefix("disk")
                .is_some_and(|s| s.contains('s'))
    }
    fn same_device(&self, other: &Self) -> bool {
        self.name == other.name
            && self.device == other.device
            && self.id == other.id
            && self.mount == other.mount
            && self.filesystem == other.filesystem
            && self.read_only == other.read_only
            && self.media_locked == other.media_locked
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Driver {
    #[default]
    System,
    NoBrew,
    Missing,
    Installed,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Report {
    volumes: Vec<Volume>,
    driver: Driver,
}
impl Report {
    fn scan() -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        let (mut volumes, driver) = (macos::scan()?, ntfs::driver());
        #[cfg(windows)]
        let (mut volumes, driver) = (windows::scan()?, Driver::System);
        #[cfg(target_os = "linux")]
        let (mut volumes, driver) = (linux::scan()?, Driver::System);
        volumes.retain(|v| {
            !v.device.is_empty() && !v.mount.is_empty() && v.total > 0 && v.free <= v.total
        });
        volumes.sort_by(|a, b| a.device.cmp(&b.device).then(a.mount.cmp(&b.mount)));
        volumes.dedup_by(|a, b| a.same_device(b));
        volumes.truncate(64);
        for v in &mut volumes {
            v.name = v
                .name
                .chars()
                .filter(|c| {
                    !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
                .take(128)
                .collect();
        }
        Ok(Self { volumes, driver })
    }
}

#[derive(Clone, Serialize, Deserialize)]
enum Action {
    Install,
    Mount(Volume),
}

#[derive(Default)]
pub(crate) struct Storage {
    watch: Option<process::Watch>,
    retry: Option<Instant>,
    report: Report,
    pub(crate) layout: Layout,
    selected: usize,
    scanned: bool,
    error: Option<String>,
    confirm: Option<Action>,
    task: Option<mpsc::Receiver<String>>,
    message: Option<String>,
}

impl Storage {
    fn replace(&mut self, report: Report) {
        let prev = self.report.volumes.get(self.selected);
        let target = prev.and_then(|p| report.volumes.iter().position(|v| v.same_device(p)));
        if self.confirm.is_some() && (target.is_none() || self.report.driver != report.driver) {
            self.confirm = None;
            self.message = Some("设备或组件状态已变化，请重新确认".into());
        }
        self.selected = target.unwrap_or(0);
        self.scanned = true;
        self.report = report;
    }

    pub(crate) fn sync(&mut self, ctx: &Context, data: &Library, show_page: bool) {
        if !show_page {
            self.confirm = None;
        }
        let active = data.usb_enabled && (data.immersive || show_page);
        if !active {
            self.watch = None;
            self.retry = None;
            self.error = None;
            self.confirm = None;
            self.report = Report::default();
            self.scanned = false;
            self.selected = 0;
        } else {
            if self.watch.is_none() && self.retry.is_none_or(|at| at <= Instant::now()) {
                self.watch = process::Watch::start(ctx);
                self.retry = Some(Instant::now() + Duration::from_secs(15));
                if self.watch.is_none() {
                    self.error = Some("无法启动检测，稍后重试".into());
                    ctx.request_repaint_after(Duration::from_secs(15));
                }
            }
            if let Some(worker) = &self.watch {
                match worker.results.try_recv() {
                    Ok(Ok(report)) => {
                        self.error = None;
                        self.replace(report);
                    }
                    Ok(Err(reason)) => {
                        self.replace(Report::default());
                        self.error = Some(reason);
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.watch = None;
                        self.retry = Some(Instant::now() + Duration::from_secs(10));
                        self.replace(Report::default());
                        self.error = Some("检测进程已停止，稍后重试".into());
                        ctx.request_repaint_after(Duration::from_secs(10));
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
        }
        if let Some(rx) = &self.task {
            let result = match rx.try_recv() {
                Ok(text) => Some(text),
                Err(mpsc::TryRecvError::Disconnected) => Some("操作已结束，请核对卷状态".into()),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(text) = result {
                self.task = None;
                self.message = Some(text);
                self.refresh(ctx);
            }
        }
        self.layout = Layout::new(data, self.report.volumes.len());
    }
    fn refresh(&mut self, ctx: &Context) {
        self.watch = None;
        self.retry = None;
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub(crate) quota_shift: f32,
    first: f32,
    y: f32,
    step: f32,
    pub(crate) extra: f32,
    pub(crate) edge: f32,
    pub(crate) count: usize,
}
impl Layout {
    fn new(data: &Library, available: usize) -> Self {
        if !data.usb_enabled || available == 0 {
            return Self::default();
        }
        let count = available.min(4);
        let quota = data.pet_quotas.iter().filter(|b| **b).count();
        let numbers = data.quota_numbers
            && data
                .pet_quotas
                .iter()
                .zip(data.quota_visible)
                .any(|(on, rows)| *on && rows.contains(&true));
        let step = if data.usb_numbers { 62. } else { 50. };
        let q_step = if data.quota_numbers { 57. } else { 48. };
        let q_width = quota as f32 * q_step;
        let usb_width = count as f32 * step;
        let together = quota + count <= 4;
        let dy = if together {
            0.
        } else if numbers {
            91.
        } else {
            51.
        };
        let depth = dy + if data.usb_numbers { 172. } else { 126. };
        Self {
            quota_shift: if together { -usb_width * 0.5 } else { 0. },
            first: ((if together { q_width } else { 0. }) - usb_width + step) * 0.5,
            y: 94. + dy,
            step,
            extra: (depth - if numbers { 172_f32 } else { 126. }).max(0.),
            edge: if together {
                (q_width + usb_width) * 0.5 + 4.
            } else {
                usb_width * 0.5 + 4.
            },
            count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(device: &str) -> Volume {
        Volume {
            id: "DBE9ABDA-BDDC-44AB-98C0-1437E17A8BDE".to_owned(),
            device: device.into(),
            name: "资料".into(),
            mount: "/Volumes/资料".into(),
            filesystem: "NTFS".into(),
            kind: Kind::Drive,
            total: 100,
            free: 61,
            read_only: true,
            media_locked: false,
        }
    }
    #[test]
    fn selection_follows_the_volume_but_approval_cannot_move_to_a_different_device() {
        let a = sample("disk7s1");
        let b = sample("disk8s2");
        let mut storage = Storage::default();
        let report = |volumes| Report {
            volumes,
            driver: Driver::Installed,
        };
        storage.replace(report(vec![b.clone()]));
        storage.confirm = Some(Action::Mount(b.clone()));
        let mut updated = b.clone();
        updated.free -= 12;
        storage.replace(report(vec![a.clone(), updated.clone()]));
        assert_eq!(storage.selected, 1);
        assert!(storage.confirm.is_some());
        updated.id = "18C968F0-45A1-4871-AFE5-993C7C796C00".into();
        storage.replace(report(vec![a, updated]));
        assert!(storage.confirm.is_none());
        assert_eq!(storage.selected, 0);
        assert!(storage.message.is_some());
    }
    #[test]
    fn remount_action_requires_a_read_only_partition_without_hardware_protection() {
        let mut v = sample("disk5s1");
        assert!(v.can_remount());
        assert!(!sample("disk7").can_remount());
        v.media_locked = true;
        assert!(!v.can_remount());
        v.media_locked = false;
        v.read_only = false;
        assert!(!v.can_remount());
        v.read_only = true;
        v.mount = format!("/Volumes/Clipline-{}", v.id);
        assert!(!v.can_remount());
    }
    #[test]
    fn disk_and_quota_badges_have_room_for_both_rows_and_optional_numbers() {
        let mut data = Library::default();
        assert_eq!(Layout::new(&data, 5).count, 0);
        data.usb_enabled = true;
        assert_eq!(Layout::new(&data, 0).extra, 0.);
        for quota in 0..=4 {
            data.pet_quotas = std::array::from_fn(|i| i < quota);
            data.quota_visible = [[true; 2]; 4];
            for q in [false, true] {
                data.quota_numbers = q;
                for u in [false, true] {
                    data.usb_numbers = u;
                    for devices in 1..=7 {
                        let layout = Layout::new(&data, devices);
                        assert_eq!(layout.count, devices.min(4));
                        let floor = if q && quota > 0 { 172. } else { 126. };
                        assert!(layout.y + if u { 58. } else { 22. } < floor + layout.extra);
                        let last = layout.first + (layout.count - 1) as f32 * layout.step;
                        assert!(last + 22. < layout.edge);
                        if quota + layout.count <= 4 {
                            assert_eq!(layout.y, 94.);
                            let q_right =
                                layout.quota_shift + quota as f32 * if q { 28.5 } else { 24. };
                            assert_eq!(layout.first - layout.step * 0.5, q_right);
                        } else {
                            assert_eq!(layout.quota_shift, 0.);
                            assert!(layout.y >= 94. + if q { 84. } else { 44. });
                        }
                    }
                }
            }
        }
    }
}
