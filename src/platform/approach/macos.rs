use super::Sample;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSPasteboard, NSPasteboardNameDrag, NSPasteboardTypeFileURL};
use objc2_foundation::{NSArray, NSPoint};
use std::{ffi::c_void, ptr::null};

type Object = *const c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreate(source: Object) -> Object;
    fn CGEventGetLocation(event: Object) -> NSPoint;
    fn CGEventSourceButtonState(state: i32, button: u32) -> bool;
    fn CGEventSourceCounterForEventType(state: i32, kind: u32) -> u32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: Object);
}

fn cursor() -> Option<egui::Pos2> {
    // Quartz global points have their origin at the primary display's top
    // left. No NSScreen lookup or Retina scale conversion is needed.
    // SAFETY: a null source selects the default session. Release the single
    // Create reference after reading it, without ever posting an event.
    unsafe {
        let event = CGEventCreate(null());
        if event.is_null() {
            return None;
        }
        let point = CGEventGetLocation(event);
        CFRelease(event);
        Some(egui::pos2(point.x as f32, point.y as f32))
    }
}

fn primary_press() -> Option<u32> {
    const SESSION: i32 = 0; // kCGEventSourceStateCombinedSessionState
    const LEFT: u32 = 0; // kCGMouseButtonLeft
    const DOWN: u32 = 1; // kCGEventLeftMouseDown
    // SAFETY: these scalar queries neither install monitors nor read events.
    // A new press also ends the previous gesture if we slept through mouse-up.
    unsafe {
        CGEventSourceButtonState(SESSION, LEFT)
            .then(|| CGEventSourceCounterForEventType(SESSION, DOWN))
    }
}

#[derive(Default)]
pub(super) struct Sensor {
    revision: Option<isize>,
    press: Option<u32>,
    file_drag: bool,
}

impl Sensor {
    pub(super) fn sample(&mut self) -> Option<Sample> {
        let pos = cursor()?;
        let press = primary_press();
        if press != self.press {
            self.file_drag = false;
        }
        // Establish a baseline at startup and on release. While idle the
        // worker does not contact the pasteboard server again.
        if press.is_some() || self.press.is_some() || self.revision.is_none() {
            autoreleasepool(|_| {
                // SAFETY: these are immutable AppKit string constants.
                let board = NSPasteboard::pasteboardWithName(unsafe { NSPasteboardNameDrag });
                let revision = board.changeCount();
                if press.is_some() && self.revision.is_some_and(|prev| prev != revision) {
                    // Query advertised formats only, never URLs or file data.
                    // Include the legacy type used by winit's drop receiver.
                    #[allow(deprecated)]
                    let files = unsafe {
                        NSArray::from_slice(&[
                            NSPasteboardTypeFileURL,
                            objc2_app_kit::NSFilenamesPboardType,
                        ])
                    };
                    self.file_drag = board.availableTypeFromArray(&files).is_some();
                }
                self.revision = Some(revision);
            });
        }
        self.press = press;
        Some(Sample {
            pos,
            down: press.is_some(),
            drag: self.file_drag,
        })
    }
}
