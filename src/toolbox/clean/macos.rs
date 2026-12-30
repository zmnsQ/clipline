//! An active session-level keyboard tap requires Accessibility permission.
//! Never re-enable a tap disabled by the user or by a system timeout.
use super::{Session, TICK};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
};

type Object = *mut c_void;
type Callback = unsafe extern "C" fn(Object, u32, Object, Object) -> Object;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapCreate(
        location: u32,
        placement: u32,
        options: u32,
        mask: u64,
        callback: Callback,
        context: Object,
    ) -> Object;
    fn CGEventTapIsEnabled(tap: Object) -> bool;
    fn CGEventGetFlags(event: Object) -> u64;
    fn CGEventGetIntegerValueField(event: Object, field: u32) -> i64;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: Object;
    fn CFMachPortCreateRunLoopSource(
        allocator: *const c_void,
        port: Object,
        order: isize,
    ) -> Object;
    fn CFMachPortInvalidate(port: Object);
    fn CFRunLoopGetCurrent() -> Object;
    fn CFRunLoopAddSource(loop_: Object, source: Object, mode: Object);
    fn CFRunLoopRemoveSource(loop_: Object, source: Object, mode: Object);
    fn CFRunLoopRunInMode(mode: Object, seconds: f64, return_after_event: u8) -> i32;
    fn CFRelease(object: *const c_void);
}

const KEY_DOWN: u32 = 10;
const KEY_UP: u32 = 11;
const FLAGS_CHANGED: u32 = 12;
const CONTROL_OPTION: u64 = (1 << 18) | (1 << 19);
const KEYCODE: u32 = 9;
const ANSI_K: i64 = 0x28;

unsafe extern "C" fn filter(_: Object, kind: u32, event: Object, context: Object) -> Object {
    // SAFETY: The worker holds the Arc until its run loop source has been
    // removed and the tap invalidated. Disabled notifications may lack an event.
    let stop = unsafe { &*context.cast::<AtomicBool>() };
    if event.is_null() || !matches!(kind, KEY_DOWN | KEY_UP | FLAGS_CHANGED) {
        stop.store(true, Ordering::Release);
        return event;
    }
    // SAFETY: The non-null event is only borrowed inside the tap callback.
    if kind == KEY_DOWN
        && unsafe { CGEventGetFlags(event) } & CONTROL_OPTION == CONTROL_OPTION
        && unsafe { CGEventGetIntegerValueField(event, KEYCODE) } == ANSI_K
    {
        stop.store(true, Ordering::Release);
    }
    null_mut()
}

pub(super) fn run(session: &Session) -> Result<(), String> {
    // SAFETY: This worker owns both Create results and releases them before
    // returning. Its own run loop is borrowed, never the UI thread's loop.
    unsafe {
        if AXIsProcessTrusted() == 0 {
            return Err("请在「隐私与安全性 → 辅助功能」允许晾剪后重试".into());
        }
        let mask = (1 << KEY_DOWN) | (1 << KEY_UP) | (1 << FLAGS_CHANGED);
        // kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault
        let tap = CGEventTapCreate(
            1,
            0,
            0,
            mask,
            filter,
            std::sync::Arc::as_ptr(&session.stop).cast_mut().cast(),
        );
        if tap.is_null() {
            return Err("无法进入清洁模式，请检查辅助功能权限".into());
        }
        let source = CFMachPortCreateRunLoopSource(null(), tap, 0);
        if source.is_null() || !CGEventTapIsEnabled(tap) {
            CFMachPortInvalidate(tap);
            if !source.is_null() {
                CFRelease(source);
            }
            CFRelease(tap);
            return Err("清洁模式未能启动，请重试".into());
        }

        let worker = CFRunLoopGetCurrent();
        let mode = kCFRunLoopDefaultMode;
        CFRunLoopAddSource(worker, source, mode);
        if session.activate() {
            while session.running() && CGEventTapIsEnabled(tap) {
                // A stopped or empty loop signals a lost tap. Fail open.
                if matches!(CFRunLoopRunInMode(mode, TICK.as_secs_f64(), 1), 1 | 2) {
                    break;
                }
            }
        }
        CFMachPortInvalidate(tap);
        CFRunLoopRemoveSource(worker, source, mode);
        CFRelease(source);
        CFRelease(tap);
    }
    Ok(())
}
