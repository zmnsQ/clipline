use super::Display;
use egui::{Rect, pos2, vec2};
use objc2::MainThreadMarker;
use objc2_app_kit::NSScreen;
use objc2_foundation::{NSNumber, NSRect, ns_string};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayVendorNumber(display: u32) -> u32;
    fn CGDisplayModelNumber(display: u32) -> u32;
    fn CGDisplaySerialNumber(display: u32) -> u32;
    fn CGDisplayUnitNumber(display: u32) -> u32;
}

fn identity(display: u32) -> String {
    // SAFETY: public CoreGraphics queries take a display ID by value.
    unsafe {
        let vendor = CGDisplayVendorNumber(display);
        let model = CGDisplayModelNumber(display);
        let serial = CGDisplaySerialNumber(display);
        if serial != 0 {
            format!("mac:{vendor:x}:{model:x}:s{serial:x}")
        } else {
            format!(
                "mac:{vendor:x}:{model:x}:u{:x}",
                CGDisplayUnitNumber(display)
            )
        }
    }
}

fn quartz(frame: NSRect, ceiling: f64) -> Rect {
    let top = ceiling - frame.origin.y - frame.size.height;
    Rect::from_min_size(
        pos2(frame.origin.x as f32, top as f32),
        vec2(frame.size.width as f32, frame.size.height as f32),
    )
}

pub(super) fn enumerate() -> Vec<Display> {
    let Some(mtm) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let screens = NSScreen::screens(mtm);
    let Some(primary) = screens.firstObject() else {
        return Vec::new();
    };
    let frame = primary.frame();
    let ceiling = frame.origin.y + frame.size.height;
    screens
        .iter()
        .enumerate()
        .filter_map(|(index, screen)| {
            let native_id = screen
                .deviceDescription()
                .objectForKey(ns_string!("NSScreenNumber"))?
                .downcast_ref::<NSNumber>()?
                .unsignedIntValue();
            Some(Display {
                native_id,
                id: identity(native_id),
                name: screen.localizedName().to_string(),
                full: quartz(screen.frame(), ceiling),
                work: quartz(screen.visibleFrame(), ceiling),
                scale: screen.backingScaleFactor() as f32,
                primary: index == 0,
            })
        })
        .collect()
}
