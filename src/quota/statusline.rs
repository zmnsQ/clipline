//! Optional Claude Code statusLine sink. Accept only the official usage
//! fields from stdin and persist only a small, derived numeric snapshot.
use super::{Limits, Reading};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::Path,
};

#[derive(Deserialize, Serialize)]
struct Window {
    used_percentage: f64,
    resets_at: u64,
}
#[derive(Deserialize, Serialize)]
struct Windows {
    five_hour: Option<Window>,
    seven_day: Option<Window>,
}
#[derive(Deserialize)]
struct Status {
    rate_limits: Windows,
}
#[derive(Deserialize, Serialize)]
struct Snapshot {
    recorded: u64,
    limits: Windows,
}

impl Snapshot {
    fn reading(&self, now: u64) -> Option<Limits> {
        let read = |w: &Window, label: &str| {
            (w.resets_at > now && (0.0..=100.).contains(&w.used_percentage)).then(|| Reading {
                remaining: (100. - w.used_percentage) as f32,
                reset: Some(w.resets_at),
                updated: Some(self.recorded),
                label: label.into(),
            })
        };
        Limits::pair(
            self.limits
                .five_hour
                .as_ref()
                .and_then(|w| read(w, "5 小时")),
            self.limits.seven_day.as_ref().and_then(|w| read(w, "每周")),
        )
    }
}
fn path(home: &Path) -> std::path::PathBuf {
    home.join(".clipline/claude-usage.json")
}

pub(super) fn read(home: &Path, now: u64) -> Option<Limits> {
    let input = std::fs::File::open(path(home)).ok()?.take(4096);
    serde_json::from_reader::<_, Snapshot>(input)
        .ok()?
        .reading(now)
}

fn save(home: &Path, input: impl Read, now: u64) -> Option<Limits> {
    let status: Status = serde_json::from_reader(input.take(1024 * 1024)).ok()?;
    let snapshot = Snapshot {
        limits: status.rate_limits,
        recorded: now,
    };
    let reading = snapshot.reading(now)?;
    let file = path(home);
    let dir = file.parent()?;
    std::fs::create_dir_all(dir).ok()?;
    let mut out = tempfile::NamedTempFile::new_in(dir).ok()?;
    serde_json::to_writer(&mut out, &snapshot).ok()?;
    out.flush().ok()?;
    out.persist(file).ok()?;
    Some(reading)
}

pub(crate) fn receive() {
    if let Some(dirs) = directories::BaseDirs::new()
        && let Some(r) = save(dirs.home_dir(), std::io::stdin().lock(), super::now())
    {
        print!("Claude {} {:.0}%", r.outer.label, r.outer.remaining);
        if let Some(w) = r.inner {
            print!(" · {} {:.0}%", w.label, w.remaining);
        }
        println!();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_status_windows_survive_persistence() {
        let tmp = tempfile::tempdir().unwrap();
        let payload = br#"{"rate_limits":{"five_hour":{"used_percentage":100,"resets_at":110},"seven_day":{"used_percentage":1,"resets_at":200}}}"#;
        let pair = save(tmp.path(), payload.as_slice(), 100).unwrap();
        // Claude's statusLine windows describe usage only, not a membership.
        assert_eq!(pair.plan, None);
        assert_eq!(pair.expires, None);
        assert_eq!(pair.outer.remaining, 0.);
        assert_eq!(pair.inner.unwrap().remaining, 99.);
        let week = read(tmp.path(), 111).unwrap();
        assert_eq!(week.outer.label, "每周");
        assert!(week.inner.is_none());
    }

    #[test]
    fn statusline_never_persists_a_workspace_or_an_account() {
        let tmp = tempfile::tempdir().unwrap();
        let payload=br#"{"transcript_path":"PRIVATE","rate_limits":{"five_hour":{"used_percentage":17.5,"resets_at":300,"unrelated":"PRIVATE"}}}"#;
        save(tmp.path(), payload.as_slice(), 100).unwrap();
        let value = read(tmp.path(), 120).unwrap();
        assert_eq!(value.outer.remaining, 82.5);
        assert!(
            !std::fs::read_to_string(path(tmp.path()))
                .unwrap()
                .contains("PRIVATE")
        );
        assert!(read(tmp.path(), 300).is_none());
    }
}
