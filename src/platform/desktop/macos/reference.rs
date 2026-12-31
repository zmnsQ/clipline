//! Let an individual borderless reference straddle the menu bar, a display
//! boundary or an offscreen edge. Other winit windows keep AppKit's policy.
use objc2::{
    runtime::{AnyClass, AnyObject, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::{NSScreen, NSWindow};
use objc2_foundation::NSRect;
use std::sync::OnceLock;

extern "C-unwind" fn requested_frame(
    _: *mut AnyObject,
    _: Sel,
    frame: NSRect,
    _: *mut NSScreen,
) -> NSRect {
    frame
}

pub(super) fn allow_free_placement(window: &NSWindow) {
    // Only the dedicated reference viewport lives in this subclass for its
    // entire lifetime. Do not modify NSWindow or winit's shared class.
    static CLASS: OnceLock<Option<&'static AnyClass>> = OnceLock::new();
    let object: &AnyObject = window.as_ref();
    let base = object.class();
    if base.name() != c"WinitWindow" {
        return;
    }
    let Some(class) = CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"CliplineReferenceWindow", base)?;
        // SAFETY: NSWindow's constrainFrameRect:toScreen: accepts the proposed
        // NSRect and a nullable NSScreen and returns an NSRect by value.
        unsafe {
            builder.add_method(
                sel!(constrainFrameRect:toScreen:),
                requested_frame
                    as extern "C-unwind" fn(*mut AnyObject, Sel, NSRect, *mut NSScreen) -> NSRect,
            );
        }
        Some(builder.register())
    }) else {
        return;
    };
    if class.superclass() == Some(base) && class.instance_size() == base.instance_size() {
        // SAFETY: the reference is owned by the main thread, the class is
        // an ivar-free direct subclass with a single ABI-compatible override.
        // Keep winit's delegate, focus handling, z-order and input masks.
        unsafe { AnyObject::set_class(object, class) };
    }
}
