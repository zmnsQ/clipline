use super::*;
use egui::pos2;
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        ClientToScreen, CombineRgn, CreateRectRgn, DeleteObject, GetMonitorInfoW,
        MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, RGN_OR, ScreenToClient,
        SetWindowRgn,
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetCursorPos, GetWindowRect, HWND_BOTTOM, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WINDOWPOS, WM_NCDESTROY, WM_WINDOWPOSCHANGING,
        },
    },
};

fn hwnd(handle: RawWindowHandle) -> Option<HWND> {
    let RawWindowHandle::Win32(handle) = handle else {
        return None;
    };
    Some(handle.hwnd.get() as HWND)
}

// winit applies HWND_BOTTOM only once. Keep subsequent activations from
// raising the entire strip when a visible card or the pet is clicked.
// Allow normal focus and mouse capture so keyboard and drag gestures work.
unsafe extern "system" fn keep_below(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_WINDOWPOSCHANGING if lparam != 0 => {
            // SAFETY: this message supplies a writable WINDOWPOS until return.
            // Change the proposed order in place to avoid recursive SetWindowPos.
            let pos = unsafe { &mut *(lparam as *mut WINDOWPOS) };
            if pos.flags & SWP_NOZORDER == 0 {
                pos.hwndInsertAfter = HWND_BOTTOM;
            }
        }
        WM_NCDESTROY => {
            // SAFETY: detach this exact callback on the window's owning thread.
            unsafe { RemoveWindowSubclass(window, Some(keep_below), id) };
        }
        _ => {}
    }
    // SAFETY: forward the original arguments once to the next window procedure.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

pub(super) fn background(handle: RawWindowHandle, active: bool) {
    const ID: usize = 1;
    let Some(window) = hwnd(handle) else { return };
    // SAFETY: only called from eframe on the owning thread at mode changes.
    // The static callback retains no references to application data.
    unsafe {
        if active {
            SetWindowSubclass(window, Some(keep_below), ID, 0);
        } else {
            RemoveWindowSubclass(window, Some(keep_below), ID);
        }
        // Restoring Normal alone can leave an already focused window at the
        // bottom. Raise it once on exit without making it permanently topmost.
        SetWindowPos(
            window,
            if active { HWND_BOTTOM } else { HWND_TOP },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn work_area(handle: RawWindowHandle) -> Option<Rect> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: eframe owns a live window and info is fully allocated.
    unsafe {
        let monitor = MonitorFromWindow(hwnd(handle)?, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
    }
    let r = info.rcWork;
    Some(Rect::from_min_max(
        pos2(r.left as f32, r.top as f32),
        pos2(r.right as f32, r.bottom as f32),
    ))
}

pub fn pointer(handle: RawWindowHandle) -> Option<Pos2> {
    let mut p = POINT::default();
    // SAFETY: the location is written to caller-owned storage.
    unsafe {
        if GetCursorPos(&mut p) == 0 || ScreenToClient(hwnd(handle)?, &mut p) == 0 {
            return None;
        }
    }
    Some(pos2(p.x as f32, p.y as f32))
}

#[derive(Default)]
pub struct Region {
    applied: Option<Vec<[i32; 4]>>,
}

impl Region {
    pub fn update(&mut self, handle: RawWindowHandle, scale: f32, rects: &[Rect]) {
        let Some(window) = hwnd(handle) else { return };
        // SetWindowRgn uses the outer window origin, while egui uses the
        // client origin. They can differ while decorations are being removed.
        let mut client = POINT::default();
        let mut outer = RECT::default();
        // SAFETY: both output structs live through the synchronous Win32 calls.
        unsafe {
            if ClientToScreen(window, &mut client) == 0 || GetWindowRect(window, &mut outer) == 0 {
                return;
            }
        }
        let (dx, dy) = (client.x - outer.left, client.y - outer.top);
        let areas: Vec<_> = pixels(rects, scale)
            .map(|[l, t, r, b]| [l + dx, t + dy, r + dx, b + dy])
            .collect();
        if self.applied.as_ref() == Some(&areas) {
            return;
        }
        // SAFETY: all regions are owned here until SetWindowRgn succeeds.
        // On success Windows owns the combined region and will free it.
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            if region.is_null() {
                return;
            }
            for &[l, t, r, b] in &areas {
                let part = CreateRectRgn(l, t, r, b);
                if part.is_null() {
                    DeleteObject(region);
                    return;
                }
                let ok = CombineRgn(region, region, part, RGN_OR);
                DeleteObject(part);
                if ok == 0 {
                    DeleteObject(region);
                    return;
                }
            }
            if SetWindowRgn(window, region, 1) != 0 {
                self.applied = Some(areas);
            } else {
                DeleteObject(region);
            }
        }
    }

    pub fn reset(&mut self, handle: RawWindowHandle) {
        if self.applied.is_some()
            && let Some(window) = hwnd(handle)
        {
            // SAFETY: null removes the existing mask, restoring normal hit tests.
            if unsafe { SetWindowRgn(window, null_mut(), 1) } != 0 {
                self.applied = None;
            }
        }
    }
}

pub(super) fn companion() -> Option<RawWindowHandle> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};
    let title: Vec<_> = PET_TITLE.encode_utf16().chain([0]).collect();
    let mut owner = 0;
    // SAFETY: the UTF-16 buffer is NUL-terminated. Only use a window that
    // belongs to our own process and is owned by the UI thread.
    let handle = unsafe {
        let h = FindWindowW(std::ptr::null(), title.as_ptr());
        if h.is_null()
            || GetWindowThreadProcessId(h, &mut owner) == 0
            || owner != std::process::id()
        {
            return None;
        }
        h
    };
    Some(
        raw_window_handle::Win32WindowHandle::new(std::num::NonZeroIsize::new(handle as isize)?)
            .into(),
    )
}
