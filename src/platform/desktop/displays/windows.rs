use super::Display;
use egui::{Rect, pos2};
use std::{
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{LPARAM, RECT},
    Graphics::Gdi::{
        DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
        MONITORINFOEXW,
    },
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::{EDD_GET_DEVICE_INTERFACE_NAME, MONITORINFOF_PRIMARY},
    },
};

fn rect(r: RECT) -> Rect {
    Rect::from_min_max(
        pos2(r.left as f32, r.top as f32),
        pos2(r.right as f32, r.bottom as f32),
    )
}

fn wide(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

fn describe(monitor: HMONITOR) -> Option<Display> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: MONITORINFOEXW starts with MONITORINFO and reports its full size.
    if unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) } == 0 {
        return None;
    }
    let mut device = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    // Prefer the persistent monitor interface over the adapter's DISPLAYn,
    // which Windows can renumber after undocking.
    // SAFETY: szDevice is NUL-terminated and device is fully allocated.
    unsafe {
        EnumDisplayDevicesW(
            info.szDevice.as_ptr(),
            0,
            &mut device,
            EDD_GET_DEVICE_INTERFACE_NAME,
        )
    };
    let mut key = wide(&device.DeviceID);
    if key.is_empty() {
        key = wide(&info.szDevice);
    }
    let (mut x, mut y) = (0, 0);
    // SAFETY: monitor is a system handle and both outputs are writable.
    let dpi = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
    Some(Display {
        id: format!("win:{key}"),
        name: wide(&device.DeviceString),
        full: rect(info.monitorInfo.rcMonitor),
        work: rect(info.monitorInfo.rcWork),
        scale: if dpi == 0 { x as f32 / 96. } else { 1. },
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

pub(super) fn enumerate() -> Vec<Display> {
    unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        // SAFETY: EnumDisplayMonitors invokes the callback synchronously.
        unsafe { &mut *(data as *mut Vec<HMONITOR>) }.push(h);
        1
    }
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: handles lives for the duration of this synchronous enumeration.
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            (&raw mut handles) as LPARAM,
        )
    };
    handles.into_iter().filter_map(describe).collect()
}
