//! Step aside for macOS's window picker. AppKit click-through masks alone
//! do not change the rectangular windows seen by the system screenshot UI.
use super::{MainThreadMarker, NSScreen, NSWindow, RcBlock, desktop_overlays};
use crate::platform::desktop::picker::{LIMIT, Picker, system_picker};
use objc2::{
    class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_foundation::{NSOperationQueue, NSRect, NSString, NSTimer};
use std::{
    cell::Cell,
    ffi::c_void,
    ptr::NonNull,
    sync::{Arc, Weak},
    thread,
    time::{Duration, Instant},
};

pub(super) struct Guard {
    observer: Arc<()>,
    picker: Cell<Picker>,
    hidden: Cell<Option<f64>>,
}

impl Guard {
    pub(super) fn attach() -> Self {
        // The companion can mount mid-selection. Share the observer and
        // inherit the line's current session, including a manual dismissal.
        let (observer, picker) = desktop_overlays()
            .iter()
            .find_map(|t| {
                let guard = t.screenshot.as_ref()?;
                Some((guard.observer.clone(), guard.picker.get()))
            })
            .unwrap_or_else(|| (start(), Picker::default()));
        Self {
            observer,
            picker: Cell::new(picker),
            hidden: Cell::new(None),
        }
    }

    pub(super) fn dismiss(&self) {
        let mut picker = self.picker.get();
        picker.dismiss();
        self.picker.set(picker);
    }

    pub(super) fn sync(&self, window: &NSWindow) -> bool {
        let active = self.picker.get().active();
        if !active {
            self.restore(window);
        } else if self.hidden.get().is_none() {
            let alpha = window.alphaValue();
            self.hidden.set(Some(if alpha > 0. { alpha } else { 1. }));
            // Keep the same Space and z-order. Never disable sharing for
            // the lifetime of the window or change the user's pin settings.
            window.setAlphaValue(0.);
        }
        active
    }

    pub(super) fn restore(&self, window: &NSWindow) {
        if let Some(alpha) = self.hidden.take() {
            window.setAlphaValue(alpha);
        }
    }
}

fn start() -> Arc<()> {
    let observer = Arc::new(());
    let weak = Arc::downgrade(&observer);
    let _ = thread::Builder::new()
        .name("clipline-screenshot".into())
        .spawn(move || observe(weak));
    observer
}

// Independent of the Quartz worker. A stuck window-server query must not
// leave the desktop transparent, even if egui is throttled while occluded.
fn schedule_recovery() {
    let tick = RcBlock::new(move |_: NonNull<NSTimer>| {
        for overlay in desktop_overlays() {
            let Some(guard) = &overlay.screenshot else {
                continue;
            };
            let mut picker = guard.picker.get();
            if picker.expire(Instant::now()) {
                guard.picker.set(picker);
                overlay.sync();
                overlay.ctx.request_repaint_of(overlay.id);
            }
        }
    });
    // SAFETY: the main run loop retains this one-shot timer. Its block
    // captures no window and checks the current session's own start time.
    unsafe {
        NSTimer::scheduledTimerWithTimeInterval_repeats_block(LIMIT.as_secs_f64(), false, &tick)
    };
}

fn observe(weak: Weak<()>) {
    let mut last = None;
    let mut settling = false;
    let mut watching = false;
    let mut previous = None;
    while weak.strong_count() != 0 {
        autoreleasepool(|_| {
            // Only inspect metadata when IDs change, during a possible
            // selection, or once after a change to allow bounds to settle.
            let current = List::onscreen();
            let changed = !matches!((&current, &last),
                (Some(now), Some(old)) if now.same_ids(old));
            if watching || changed || settling {
                let frames = current.as_ref().and_then(List::picker_frames);
                watching = frames.as_ref().is_some_and(|list| !list.is_empty());
                // No AppKit work on an unchanged desktop. We only need a
                // new sample when picker metadata or its availability changes.
                if previous.as_ref() != Some(&frames) {
                    previous = Some(frames.clone());
                    publish(weak.clone(), frames);
                }
            }
            settling = changed;
            last = current;
        });
        thread::sleep(Duration::from_millis(if watching { 110 } else { 180 }));
    }
}

fn publish(source: Weak<()>, frames: Option<Vec<NSRect>>) {
    let update = RcBlock::new(move || {
        let mut began = false;
        for overlay in desktop_overlays() {
            let Some(guard) = &overlay.screenshot else {
                continue;
            };
            // Ignore queued samples from a previous desktop session.
            if !source.ptr_eq(&Arc::downgrade(&guard.observer)) {
                continue;
            }
            let detected = frames.as_deref().and_then(|frames| {
                if frames.is_empty() {
                    return Some(false);
                }
                let screen = screen_bounds(&overlay.window)?;
                Some(frames.iter().any(|&frame| large_overlay(frame, screen)))
            });
            let mut picker = guard.picker.get();
            let before = picker.active();
            picker.sample(detected, Instant::now());
            guard.picker.set(picker);
            if picker.active() != before {
                began |= picker.active();
                overlay.sync();
                overlay.ctx.request_repaint_of(overlay.id);
            }
        }
        if began {
            schedule_recovery();
        }
    });
    // SAFETY: Only immutable screen coordinates and a weak token cross
    // threads. AppKit and the registry stay on the main queue.
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&update) };
}

// Translate AppKit's bottom-left coordinates to Quartz's top-left origin.
// A picker on another display must not hide this window.
fn screen_bounds(window: &NSWindow) -> Option<NSRect> {
    let mut frame = window.screen()?.frame();
    let primary = NSScreen::screens(MainThreadMarker::new()?)
        .firstObject()?
        .frame();
    frame.origin.y = primary.origin.y + primary.size.height - frame.origin.y - frame.size.height;
    Some(frame)
}

type Object = *const c_void;
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCreate(options: u32, relative: u32) -> Object;
    fn CGWindowListCreateDescriptionFromArray(ids: Object) -> Object;
    static kCGWindowBounds: Object;
    static kCGWindowAlpha: Object;
    static kCGWindowLayer: Object;
    static kCGWindowOwnerPID: Object;
    fn CGRectMakeWithDictionaryRepresentation(dict: Object, rect: *mut NSRect) -> bool;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: Object);
    fn CFEqual(first: Object, second: Object) -> u8;
    fn CFArrayGetCount(array: Object) -> isize;
    fn CFArrayGetValueAtIndex(array: Object, index: isize) -> Object;
    fn CFDictionaryGetValue(dictionary: Object, key: Object) -> Object;
    fn CFNumberGetValue(number: Object, kind: isize, result: *mut c_void) -> u8;
}

struct List(Object);
impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: List owns a single non-null Core Foundation Create result.
        unsafe { CFRelease(self.0) }
    }
}
impl List {
    fn onscreen() -> Option<Self> {
        const ON_SCREEN_EXCLUDING_DESKTOP: u32 = 1 | 1 << 4;
        // SAFETY: a null relative window is required for on-screen queries.
        let ids = unsafe { CGWindowListCreate(ON_SCREEN_EXCLUDING_DESKTOP, 0) };
        (!ids.is_null()).then(|| Self(ids))
    }

    fn same_ids(&self, other: &Self) -> bool {
        // SAFETY: both arrays are live, immutable Create results.
        unsafe { CFEqual(self.0, other.0) != 0 }
    }

    fn picker_frames(&self) -> Option<Vec<NSRect>> {
        // SAFETY: these IDs came directly from CGWindowListCreate.
        let info = unsafe { CGWindowListCreateDescriptionFromArray(self.0) };
        if info.is_null() {
            return None;
        }
        let info = List(info);
        let mut frames = Vec::new();
        // SAFETY: each entry is a window dictionary retained by info.
        unsafe {
            for i in 0..CFArrayGetCount(info.0) {
                let dict = CFArrayGetValueAtIndex(info.0, i);
                let bounds = CFDictionaryGetValue(dict, kCGWindowBounds);
                let mut frame = NSRect::default();
                if !bounds.is_null()
                    && CGRectMakeWithDictionaryRepresentation(bounds, &mut frame)
                    // Skip menu extras, the floating thumbnail and toolbar
                    // before looking up the owning process.
                    && frame.size.width >= 320.
                    && frame.size.height >= 240.
                    && screenshot_owner(dict)
                {
                    frames.push(frame);
                }
            }
        }
        Some(frames)
    }
}

// SAFETY: caller supplies a live CGWindow dictionary. The documented
// owner PID, window layer and alpha fields are CFNumbers.
unsafe fn screenshot_owner(dict: Object) -> bool {
    unsafe {
        const SINT32: isize = 3;
        const FLOAT64: isize = 6;
        let integer = |key| {
            let number = CFDictionaryGetValue(dict, key);
            let mut value = 0_i32;
            (!number.is_null()
                && CFNumberGetValue(number, SINT32, std::ptr::from_mut(&mut value).cast()) != 0)
                .then_some(value)
        };
        let Some(layer) = integer(kCGWindowLayer).filter(|n| *n > 0) else {
            return false;
        };
        let Some(pid) = integer(kCGWindowOwnerPID).filter(|n| *n > 0) else {
            return false;
        };
        let opacity = CFDictionaryGetValue(dict, kCGWindowAlpha);
        let mut alpha = 0_f64;
        if opacity.is_null()
            || CFNumberGetValue(opacity, FLOAT64, std::ptr::from_mut(&mut alpha).cast()) == 0
            || alpha < 0.01
        {
            return false;
        }
        // A generic or localized process name such as "Screenshot" is
        // insufficient evidence to make both desktop windows disappear.
        let app: Option<Retained<AnyObject>> = msg_send![
            class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid
        ];
        app.and_then(|app| {
            let id: Option<Retained<NSString>> = msg_send![&*app, bundleIdentifier];
            id
        })
        .is_some_and(|id| system_picker(&id.to_string(), layer, alpha))
    }
}

// The screenshot application can stay running after capture. In particular,
// the floating thumbnail and toolbar must not keep the pet hidden.
fn large_overlay(frame: NSRect, screen: NSRect) -> bool {
    let span = |a: f64, w: f64, b: f64, size: f64| {
        size > 0. && (a + w).min(b + size) - a.max(b) >= size * 0.85
    };
    span(
        frame.origin.x,
        frame.size.width,
        screen.origin.x,
        screen.size.width,
    ) && span(
        frame.origin.y,
        frame.size.height,
        screen.origin.y,
        screen.size.height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    use objc2_foundation::{NSPoint, NSSize};

    #[test]
    fn picker_can_cover_an_external_screen_but_thumbnail_and_toolbar_do_not_count() {
        let rect = |x, y, w, h| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let screen = rect(-1440., 180., 1440., 900.);
        assert!(large_overlay(screen, screen));
        assert!(large_overlay(rect(-1440., 204., 1440., 800.), screen));
        assert!(!large_overlay(rect(-250., 825., 236., 163.), screen));
        assert!(!large_overlay(rect(-980., 945., 520., 88.), screen));
        assert!(!large_overlay(rect(0., 0., 1600., 1080.), screen));
    }
}
