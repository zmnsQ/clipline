use super::desktop::Display;
use image::RgbaImage;
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    System::DataExchange::{
        GetClipboardSequenceNumber, IsClipboardFormatAvailable, RegisterClipboardFormatW,
    },
    UI::WindowsAndMessaging::{GetWindowRect, HWND_TOPMOST, SWP_NOACTIVATE, SetWindowPos},
};

pub struct Watch;
impl Watch {
    pub fn new() -> Self {
        Self
    }
    pub fn revision(&mut self) -> u64 {
        // SAFETY: no arguments, returns a system-maintained counter.
        unsafe { GetClipboardSequenceNumber().into() }
    }
}

pub fn private_entry() -> bool {
    [
        "ExcludeClipboardContentFromMonitorProcessing",
        "CanIncludeInClipboardHistory",
        "Clipboard Viewer Ignore",
    ]
    .iter()
    .any(|name| {
        let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
        // SAFETY: the NUL-terminated buffer lives through registration.
        unsafe {
            let format = RegisterClipboardFormatW(wide.as_ptr());
            format != 0 && IsClipboardFormatAvailable(format) != 0
        }
    })
}

fn physical_rect(full: egui::Rect) -> RECT {
    RECT {
        left: full.left().round() as i32,
        top: full.top().round() as i32,
        right: full.right().round() as i32,
        bottom: full.bottom().round() as i32,
    }
}

fn same(a: RECT, b: RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

pub(super) fn read_screen(display: &Display) -> Result<RgbaImage, String> {
    let rect = physical_rect(display.full);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // Do not inadvertently read the old coordinates from a different
    // screen if a monitor was removed or moved while annotating.
    let point = POINT {
        x: rect.left,
        y: rect.top,
    };
    // SAFETY: the signed desktop point is passed by value and the output
    // buffer has the size specified in its header.
    let valid = unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONULL);
        !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0
    };
    if !valid || !same(rect, info.rcMonitor) {
        return Err("显示器布局已变化，请重新截图".into());
    }
    read_display(rect).ok_or_else(|| "无法截取屏幕".into())
}

/// Winit's initial logical origin is interpreted at the creation monitor's
/// DPI. Bind the actual HWND to this monitor's signed physical rectangle.
pub(super) fn place_selection(title: &str, full: egui::Rect) -> bool {
    let Some(raw_window_handle::RawWindowHandle::Win32(handle)) =
        super::desktop::owned_window(title)
    else {
        return false;
    };
    let window = handle.hwnd.get() as _;
    let rect = physical_rect(full);
    let mut actual = RECT::default();
    // SAFETY: this is the selection viewport owned by the calling UI thread.
    // After WM_DPICHANGED the system may apply a suggested size. Recheck it
    // in the same coordinate space before drawing selection handles.
    let mut moved = false;
    unsafe {
        for _ in 0..2 {
            if GetWindowRect(window, &mut actual) != 0 && same(rect, actual) {
                break;
            }
            moved |= SetWindowPos(
                window,
                HWND_TOPMOST,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOACTIVATE,
            ) != 0;
        }
    }
    moved
}

fn read_display(rect: RECT) -> Option<RgbaImage> {
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut image = RgbaImage::new(w as u32, h as u32);
    let mut format = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down output
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: GetDIBits writes exactly h rows of w four-byte pixels. The
    // selected bitmap is detached before GetDIBits and before being deleted.
    let copied = unsafe {
        let dc = GetDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let buffer = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, w, h);
        let ok = if !buffer.is_null() && !bitmap.is_null() {
            let previous = SelectObject(buffer, bitmap);
            let read = BitBlt(
                buffer,
                0,
                0,
                w,
                h,
                dc,
                rect.left,
                rect.top,
                SRCCOPY | CAPTUREBLT,
            );
            SelectObject(buffer, previous);
            read != 0
                && GetDIBits(
                    dc,
                    bitmap,
                    0,
                    h as u32,
                    image.as_mut_ptr().cast(),
                    &mut format,
                    DIB_RGB_COLORS,
                ) == h
        } else {
            false
        };
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !buffer.is_null() {
            DeleteDC(buffer);
        }
        ReleaseDC(null_mut(), dc);
        ok
    };
    if !copied {
        return None;
    }
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2); // BGRX to RGBA
        pixel[3] = 255;
    }
    Some(image)
}
