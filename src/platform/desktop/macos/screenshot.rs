//! Step aside for macOS's window picker. AppKit click-through masks alone
//! do not change the rectangular windows seen by the system screenshot UI.
use super::{NSWindow, OVERLAYS, RcBlock};
use objc2::{
    class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_app_kit::NSWindowSharingType;
use objc2_foundation::{NSOperationQueue, NSPoint, NSRect, NSSize, NSString};
use std::{
    cell::Cell,
    ffi::c_void,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

pub(super) struct Guard {
    selecting: Arc<AtomicBool>,
    sharing: NSWindowSharingType,
    hidden: Cell<Option<f64>>,
}

impl Guard {
    pub(super) fn attach(window: &NSWindow) -> Self {
        // One observer for both the line and the detached pet. Neither a
        // reference photo nor the independent main window participates.
        let selecting = OVERLAYS
            .with_borrow(|all| {
                all.iter().find_map(|weak| {
                    let overlay = weak.upgrade()?;
                    Some(overlay.screenshot.as_ref()?.selecting.clone())
                })
            })
            .unwrap_or_else(start);
        let sharing = window.sharingType();
        // Helpful on older releases. Modern screenshot tools can ignore it;
        // sharingType is not a privacy or screen-recording guarantee.
        window.setSharingType(NSWindowSharingType::None);
        Self {
            selecting,
            sharing,
            hidden: Cell::new(None),
        }
    }

    pub(super) fn sync(&self, window: &NSWindow) -> bool {
        let active = self.selecting.load(Ordering::Acquire);
        if active {
            if self.hidden.get().is_none() {
                self.hidden.set(Some(window.alphaValue()));
                // Stay ordered so neither capture nor Escape can change the
                // foreground app, focus, Space, or relative stacking order.
                window.setAlphaValue(0.);
            }
        } else {
            self.reveal(window);
        }
        active
    }

    fn reveal(&self, window: &NSWindow) {
        if let Some(alpha) = self.hidden.take() {
            window.setAlphaValue(alpha);
        }
    }

    pub(super) fn restore(&self, window: &NSWindow) {
        self.reveal(window);
        window.setSharingType(self.sharing);
    }
}

fn start() -> Arc<AtomicBool> {
    let selecting = Arc::new(AtomicBool::new(false));
    let weak = Arc::downgrade(&selecting);
    let _ = thread::Builder::new()
        .name("clipline-screenshot".into())
        .spawn(move || observe(weak));
    selecting
}

fn observe(weak: Weak<AtomicBool>) {
    let mut last = None;
    let mut settling = false;
    while let Some(signal) = weak.upgrade() {
        let active = signal.load(Ordering::Acquire);
        autoreleasepool(|_| {
            // Compare inexpensive on-screen ID lists first. Never request
            // window pixels, titles, a keyboard monitor, or TCC access.
            let current = List::onscreen();
            let changed = !matches!((&current, &last),
                (Some(now), Some(old)) if now.same_ids(old));
            // A just-created picker can get its final screen bounds one
            // transaction later without changing its ID. Recheck it once.
            if active || changed || settling {
                let next = current.as_ref().is_some_and(List::picker);
                if next != active {
                    signal.store(next, Ordering::Release);
                    let update = RcBlock::new(|| {
                        let overlays = OVERLAYS.with_borrow(|all| {
                            all.iter()
                                .filter_map(|w| w.upgrade())
                                .filter(|w| w.screenshot.is_some())
                                .collect::<Vec<_>>()
                        });
                        for overlay in overlays {
                            overlay.sync();
                        }
                    });
                    // SAFETY: the block captures nothing. Only the main queue
                    // touches the current window registry and AppKit windows.
                    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&update) };
                }
            }
            settling = changed;
            last = current;
        });
        drop(signal);
        thread::sleep(Duration::from_millis(if active { 110 } else { 180 }));
    }
}

// Match the C layout used by the shared display query in platform/macos.rs.
#[repr(C)]
struct DisplayRect {
    origin: NSPoint,
    width: f64,
    height: f64,
}

type Object = *const c_void;
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCreate(options: u32, relative: u32) -> Object;
    fn CGWindowListCreateDescriptionFromArray(ids: Object) -> Object;
    static kCGWindowBounds: Object;
    static kCGWindowOwnerName: Object;
    static kCGWindowOwnerPID: Object;
    fn CGRectMakeWithDictionaryRepresentation(dict: Object, rect: *mut NSRect) -> bool;
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(display: u32) -> DisplayRect;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: Object);
    fn CFEqual(first: Object, second: Object) -> u8;
    fn CFArrayGetCount(array: Object) -> isize;
    fn CFArrayGetValueAtIndex(array: Object, index: isize) -> Object;
    fn CFDictionaryGetValue(dictionary: Object, key: Object) -> Object;
    fn CFNumberGetValue(number: Object, kind: isize, result: *mut i32) -> u8;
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

    fn picker(&self) -> bool {
        // SAFETY: these IDs came directly from CGWindowListCreate.
        let info = unsafe { CGWindowListCreateDescriptionFromArray(self.0) };
        if info.is_null() {
            return false;
        }
        let info = List(info);
        let displays = screens();
        // SAFETY: each entry is a window dictionary retained by info.
        unsafe {
            (0..CFArrayGetCount(info.0)).any(|i| {
                let dict = CFArrayGetValueAtIndex(info.0, i);
                let bounds = CFDictionaryGetValue(dict, kCGWindowBounds);
                let mut frame = NSRect::default();
                !bounds.is_null()
                    && CGRectMakeWithDictionaryRepresentation(bounds, &mut frame)
                    && displays.iter().any(|&screen| large_overlay(frame, screen))
                    && screenshot_owner(dict)
            })
        }
    }
}

// SAFETY: caller supplies a live CGWindow dictionary. The owner name is
// an optional CFString (toll-free bridged to NSString) and the PID a CFNumber.
unsafe fn screenshot_owner(dict: Object) -> bool {
    unsafe {
        let name = CFDictionaryGetValue(dict, kCGWindowOwnerName).cast::<NSString>();
        if name
            .as_ref()
            .is_some_and(|s| screenshot_name(&s.to_string()))
        {
            return true;
        }
        // Localized names vary. NSRunningApplication may be absent for a
        // command-line helper, but identifies the system app by bundle ID.
        let pid = CFDictionaryGetValue(dict, kCGWindowOwnerPID);
        let mut value = 0_i32;
        const SINT32: isize = 3;
        if pid.is_null() || CFNumberGetValue(pid, SINT32, &mut value) == 0 || value <= 0 {
            return false;
        }
        let app: Option<Retained<AnyObject>> = msg_send![
            class!(NSRunningApplication), runningApplicationWithProcessIdentifier: value
        ];
        app.and_then(|app| {
            let id: Option<Retained<NSString>> = msg_send![&*app, bundleIdentifier];
            id
        })
        .is_some_and(|id| screenshot_name(&id.to_string()))
    }
}

fn screenshot_name(value: &str) -> bool {
    let name = value.to_ascii_lowercase();
    matches!(
        name.strip_prefix("com.apple.").unwrap_or(&name),
        "screencaptureui" | "screenshotui" | "screencapture" | "screenshot"
    )
}

fn screens() -> Vec<NSRect> {
    let mut displays = [0_u32; 16];
    let mut count = 0;
    // SAFETY: the buffer has exactly the indicated capacity and returned
    // display IDs are used only for the public geometry query.
    unsafe {
        if CGGetActiveDisplayList(displays.len() as u32, displays.as_mut_ptr(), &mut count) != 0 {
            return Vec::new();
        }
        displays
            .iter()
            .take(count as usize)
            .map(|&id| {
                let frame = CGDisplayBounds(id);
                NSRect::new(frame.origin, NSSize::new(frame.width, frame.height))
            })
            .collect()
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

    #[test]
    fn recognizes_system_helpers_without_matching_unrelated_recorders() {
        for name in [
            "screencaptureui",
            "ScreenshotUI",
            "com.apple.screencaptureui",
            "Screenshot",
        ] {
            assert!(screenshot_name(name));
        }
        for name in [
            "Clipline",
            "com.example.Screenshot",
            "Window Server",
            "Screenshot Editor",
        ] {
            assert!(!screenshot_name(name));
        }
    }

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
