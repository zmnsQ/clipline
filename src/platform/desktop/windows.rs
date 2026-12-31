use super::*;
use egui::pos2;
use std::{
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        ClientToScreen, CreateRectRgn, CreateRoundRectRgn, DeleteObject, ExtCreateRegion,
        GetMonitorInfoW, HMONITOR, HRGN, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
        MonitorFromWindow, RDH_RECTANGLES, RGNDATAHEADER, ScreenToClient, SetWindowRgn,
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
    // SAFETY: eframe owns this window.
    monitor_work(unsafe { MonitorFromWindow(hwnd(handle)?, MONITOR_DEFAULTTONEAREST) })
}

pub(super) fn reference_work(cursor: Pos2) -> Option<Rect> {
    let point = POINT {
        x: cursor.x.round() as i32,
        y: cursor.y.round() as i32,
    };
    // SAFETY: the signed point is passed by value in virtual-screen pixels.
    monitor_work(unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) })
}

fn monitor_work(monitor: HMONITOR) -> Option<Rect> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: info is fully allocated and carries its size.
    unsafe {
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

type PixelRect = [i32; 4];

// GDI expects non-overlapping rectangles in top-to-bottom, left-to-right
// order. Sweep the edges of the (possibly overlapping) card, rope and
// sprite rectangles. Duplicate spans can come from cross-fading two poses.
fn append_bands(rects: &[PixelRect], out: &mut Vec<PixelRect>) {
    let mut edges = Vec::with_capacity(rects.len() * 2);
    for &[l, t, r, b] in rects {
        if l < r && t < b {
            edges.push((t, true, [l, r]));
            edges.push((b, false, [l, r]));
        }
    }
    edges.sort_unstable();
    let mut active: Vec<[i32; 2]> = Vec::new();
    let mut top = 0;
    for (y, entering, span) in edges {
        if top < y
            && let Some((&[mut left, mut right], rest)) = active.split_first()
        {
            for &[l, r] in rest {
                if l > right {
                    out.push([left, top, right, y]);
                    left = l;
                }
                right = right.max(r);
            }
            out.push([left, top, right, y]);
        }
        top = y;
        let index = active.partition_point(|s| *s < span);
        if entering {
            active.insert(index, span);
        } else {
            active.remove(index);
        }
    }
}

// Submit one RGNDATA buffer per changed silhouette instead of creating,
// combining and destroying a GDI object per scanline on every animation tick.
fn window_region(areas: &[PixelRect]) -> HRGN {
    const HEADER: usize = size_of::<RGNDATAHEADER>() / size_of::<PixelRect>();
    const {
        assert!(size_of::<RGNDATAHEADER>() == HEADER * size_of::<PixelRect>());
        assert!(size_of::<PixelRect>() == size_of::<RECT>());
        assert!(align_of::<PixelRect>() == align_of::<RGNDATAHEADER>());
    }
    let mut data = Vec::with_capacity(HEADER + areas.len());
    data.resize(HEADER, [0; 4]);
    append_bands(areas, &mut data);
    let bands = &data[HEADER..];
    let Some(&[l, t, r, b]) = bands.first() else {
        // SAFETY: a valid empty region, distinct from clearing the mask.
        return unsafe { CreateRectRgn(0, 0, 0, 0) };
    };
    let mut bounds = RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    for &[l, _, r, b] in bands {
        bounds.left = bounds.left.min(l);
        bounds.right = bounds.right.max(r);
        bounds.bottom = b;
    }
    let header = RGNDATAHEADER {
        dwSize: size_of::<RGNDATAHEADER>() as u32,
        iType: RDH_RECTANGLES,
        nCount: bands.len() as u32,
        nRgnSize: size_of_val(bands) as u32,
        rcBound: bounds,
    };
    // SAFETY: the buffer starts with reserved, aligned header storage
    // followed by contiguous [left, top, right, bottom] i32 RECTs. GDI
    // copies this data synchronously. Null selects the identity transform.
    unsafe {
        data.as_mut_ptr().cast::<RGNDATAHEADER>().write(header);
        ExtCreateRegion(
            null(),
            header.dwSize + header.nRgnSize,
            data.as_ptr().cast(),
        )
    }
}

// A driver may present a borderless WGL library with an opaque background.
// Clip its real HWND on geometry changes, without reading back full frames.
// Desktop input regions take over the root as soon as it becomes the line.
#[derive(Default)]
pub(crate) struct LibraryCorners {
    applied: Option<(bool, [i32; 2], i32)>,
}

impl LibraryCorners {
    pub(crate) fn update(&mut self, ctx: &Context, frame: &eframe::Frame, radius: u8) {
        let root = ctx.viewport_id() == egui::ViewportId::ROOT;
        let px = ctx.pixels_per_point();
        let size = ctx.screen_rect().size() * px;
        let diameter = (2. * f32::from(radius) * px).round() as i32;
        let shape = (
            root,
            [size.x.round() as i32, size.y.round() as i32],
            diameter,
        );
        if self.applied == Some(shape) {
            return;
        }
        let handle = if root {
            super::handle(frame)
        } else {
            owned_window(crate::workspace::LIBRARY_TITLE)
        };
        let Some(window) = handle.and_then(hwnd) else {
            return;
        };
        let mut outer = RECT::default();
        // SAFETY: HWND belongs to this process. SetWindowRgn takes ownership
        // only when successful. Zero radius removes the region on maximize.
        unsafe {
            if GetWindowRect(window, &mut outer) == 0 {
                return;
            }
            let width = outer.right - outer.left;
            let height = outer.bottom - outer.top;
            if width <= 0 || height <= 0 {
                return;
            }
            let region = if diameter > 0 {
                let r = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
                if r.is_null() {
                    return;
                }
                r
            } else {
                null_mut()
            };
            if SetWindowRgn(window, region, 1) != 0 {
                self.applied = Some(shape);
            } else if !region.is_null() {
                DeleteObject(region);
            }
        }
    }
}

#[derive(Default)]
pub struct Region {
    applied: Option<Vec<PixelRect>>,
}

impl Region {
    pub fn update(&mut self, handle: RawWindowHandle, scale: f32, rects: &[Rect]) -> bool {
        let Some(window) = hwnd(handle) else {
            return false;
        };
        // SetWindowRgn uses the outer window origin, while egui uses the
        // client origin. They can differ while decorations are being removed.
        let mut client = POINT::default();
        let mut outer = RECT::default();
        // SAFETY: both output structs live through the synchronous Win32 calls.
        unsafe {
            if ClientToScreen(window, &mut client) == 0 || GetWindowRect(window, &mut outer) == 0 {
                return false;
            }
        }
        let (dx, dy) = (client.x - outer.left, client.y - outer.top);
        let areas: Vec<_> = pixels(rects, scale)
            .map(|[l, t, r, b]| [l + dx, t + dy, r + dx, b + dy])
            .collect();
        if self.applied.as_ref() == Some(&areas) {
            return true;
        }
        let region = window_region(&areas);
        if region.is_null() {
            return false;
        }
        // SAFETY: Windows takes ownership of the region only on success.
        unsafe {
            if SetWindowRgn(window, region, 1) == 0 {
                DeleteObject(region);
                return false;
            }
        }
        self.applied = Some(areas);
        true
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

pub(super) fn owned_window(expected: &str) -> Option<RawWindowHandle> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};
    let title: Vec<_> = expected.encode_utf16().chain([0]).collect();
    let mut handle = null_mut();
    // SAFETY: the UTF-16 buffer is NUL-terminated. Skip matching titles
    // owned by other processes, even if they are above our own window.
    unsafe {
        loop {
            handle = FindWindowExW(null_mut(), handle, null(), title.as_ptr());
            if handle.is_null() {
                return None;
            }
            let mut owner = 0;
            if GetWindowThreadProcessId(handle, &mut owner) != 0 && owner == std::process::id() {
                break;
            }
        }
    }
    Some(
        raw_window_handle::Win32WindowHandle::new(std::num::NonZeroIsize::new(handle as isize)?)
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silhouette_bands_keep_holes_and_merge_only_overlapping_pixels() {
        use windows_sys::Win32::Graphics::Gdi::PtInRegion;

        let rects = [
            [4, 0, 7, 3],
            [-2, -1, 2, 4],
            [4, 1, 7, 5],
            [0, 2, 4, 3],
            [4, 1, 7, 5],
            [3, 2, 3, 4],
        ];
        let mut bands = Vec::new();
        append_bands(&rects, &mut bands);
        for pair in bands.windows(2) {
            let [_, t, r, b] = pair[0];
            let [left, top, _, bottom] = pair[1];
            assert!(b <= top || (t == top && b == bottom && r < left));
        }
        let region = window_region(&rects);
        assert!(!region.is_null());
        for x in -3..=7 {
            for y in -2..=5 {
                let hit = |&[l, t, r, b]: &PixelRect| l <= x && x < r && t <= y && y < b;
                // SAFETY: this test owns the newly allocated region.
                let native = unsafe { PtInRegion(region, x, y) != 0 };
                assert_eq!(rects.iter().any(hit), native, "{x},{y}");
            }
        }
        // SAFETY: ownership was never transferred to a window.
        unsafe { DeleteObject(region) };
    }
}
