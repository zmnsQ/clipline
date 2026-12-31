//! Resolve browser / Electron helpers to an application for the media card.
use super::{Track, core_audio, with_app};
use crate::media::output::{Source, player};
use objc2::rc::Retained;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use std::ffi::CStr;

type App = Retained<NSRunningApplication>;

fn executable(pid: i32) -> String {
    let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: proc_pidpath writes at most the supplied capacity. No command
    // lines, browser history, window names or tab titles are inspected.
    if unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) } <= 0 {
        return String::new();
    }
    CStr::from_bytes_until_nul(&buffer)
        .ok()
        .and_then(|p| p.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

fn app_name(app: &NSRunningApplication) -> Option<&'static str> {
    let id = app.bundleIdentifier()?;
    player(&id.to_string(), "")
}

fn regular(app: &NSRunningApplication) -> bool {
    !app.isTerminated() && app.activationPolicy() == NSApplicationActivationPolicy::Regular
}

fn resolve(pid: i32, bundle: &str) -> Option<(Source, Option<App>)> {
    let direct = NSRunningApplication::runningApplicationWithProcessIdentifier(pid);
    let path = executable(pid);
    let label = direct
        .as_deref()
        .and_then(app_name)
        .or_else(|| player(bundle, &path))?;
    let app = direct.filter(|a| regular(a)).or_else(|| {
        // The audio process may be a helper with no dock icon or localized
        // name. Match its enclosing app, then its recognized bundle family.
        let apps = NSWorkspace::sharedWorkspace().runningApplications();
        let mut matched = None;
        for i in 0..apps.count() {
            let app = apps.objectAtIndex(i);
            if !regular(&app) {
                continue;
            }
            if !path.is_empty()
                && let Some(root) = app.bundleURL().and_then(|url| url.path())
                && path.starts_with(&format!("{root}/Contents/"))
            {
                return Some(app);
            }
            if app_name(&app) == Some(label) && (matched.is_none() || app.isActive()) {
                matched = Some(app);
            }
        }
        matched
    });
    let source = Source {
        label,
        pid: app.as_ref().map_or(pid, |a| a.processIdentifier()),
        foreground: app.as_ref().is_some_and(|a| a.isActive()),
    };
    Some((source, app))
}

fn card(source: &Source, app: Option<&NSRunningApplication>, previous: Option<&str>) -> Track {
    if let Some(app) = app
        && let Some(track) = with_app(source.track(), app, previous)
    {
        return track;
    }
    source.track()
}

pub(super) fn current(previous: Option<&str>) -> Option<Track> {
    let (source, app) = core_audio::outputs()
        .filter_map(|(pid, bundle)| resolve(pid, &bundle))
        .max_by_key(|(source, _)| source.priority(previous))?;
    Some(card(&source, app.as_deref(), previous))
}

// A confirmed system Now Playing session can also have a missing title
// (including muted video). Resolve known clients even without an output stream.
pub(super) fn reported(pid: i32, previous: Option<&str>) -> Option<Track> {
    let (source, app) = resolve(pid, "")?;
    Some(card(&source, app.as_deref(), previous))
}
