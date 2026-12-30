use super::selection::Snapshot;
use image::RgbaImage;
use raw_window_handle::RawWindowHandle;
use std::{mem::size_of, ptr::null_mut, thread::sleep, time::Duration};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    System::DataExchange::{
        GetClipboardSequenceNumber, IsClipboardFormatAvailable, RegisterClipboardFormatW,
    },
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::{GetCursorPos, IsWindowVisible, SW_HIDE, SW_SHOW, ShowWindow},
    },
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

pub fn snapshot(handle: RawWindowHandle) -> Result<Snapshot, String> {
    let RawWindowHandle::Win32(handle) = handle else {
        return Err("找不到应用窗口".into());
    };
    let hwnd = handle.hwnd.get() as *mut _;
    // SAFETY: called on the window's thread during eframe::App::update. Its
    // backing window lives throughout this function, including restoration.
    unsafe {
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err("无法读取当前显示器".into());
        }
        let mut dpi_x = 96;
        let mut dpi_y = 96;
        let scale = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) == 0 {
            dpi_x as f32 / 96.0
        } else {
            1.0
        };
        let visible = IsWindowVisible(hwnd) != 0;
        if visible {
            ShowWindow(hwnd, SW_HIDE);
            sleep(Duration::from_millis(140));
        }
        let rect = info.rcMonitor;
        let pixels = read_display(rect);
        if visible {
            ShowWindow(hwnd, SW_SHOW);
        }
        let image = pixels.ok_or("无法截取屏幕")?;
        Ok(Snapshot {
            position: egui::pos2(rect.left as f32 / scale, rect.top as f32 / scale),
            size: egui::vec2(image.width() as f32, image.height() as f32) / scale,
            image,
        })
    }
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
