//! Optional fallback for drivers that present transparent pixels as black.
//! GPU rendering stays enabled. Reuse one bottom-up DIB per affected window
//! so the default framebuffer can be transferred with no CPU pixel conversion.
use eframe::glow::{self, HasContext as _};
use std::{
    mem::size_of,
    ptr::{NonNull, null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
        HGDIOBJ, SelectObject,
    },
    UI::WindowsAndMessaging::{GetWindowRect, ULW_ALPHA, UpdateLayeredWindow},
};

fn uses_wine() -> bool {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    static WINE: OnceLock<bool> = OnceLock::new();
    // SAFETY: ntdll is loaded for the process lifetime. Only test the
    // presence of the export, never call it or take a reference to it.
    *WINE.get_or_init(|| unsafe {
        let module = GetModuleHandleW(windows_sys::w!("ntdll.dll"));
        !module.is_null() && GetProcAddress(module, windows_sys::s!("wine_get_version")).is_some()
    })
}

pub(super) fn matches_window(hwnd: HWND, size: [u32; 2]) -> bool {
    let mut rect = RECT::default();
    // SAFETY: valid WGL target window, writable output rectangle.
    (unsafe { GetWindowRect(hwnd, &mut rect) != 0 })
        && size
            == [
                (rect.right - rect.left) as u32,
                (rect.bottom - rect.top) as u32,
            ]
}

pub(super) struct Buffer {
    pub size: [u32; 2],
    dc: HDC,
    dib: HBITMAP,
    previous: HGDIOBJ,
    pixels: NonNull<u8>,
    len: usize,
}

impl Buffer {
    pub(super) fn new(size: [u32; 2]) -> Option<Self> {
        let [w, h] = size;
        // Keep the DIB allocation within signed Win32 scanline/byte limits.
        let len = w.checked_mul(h)?.checked_mul(4)?;
        if len == 0 || len > i32::MAX as u32 {
            return None;
        }
        let format = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: h as i32,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: a screen-compatible memory DC and an OS-allocated DIB.
        // All handles are owned by this thread and cleaned up on failure.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut ptr = null_mut();
            let dib = CreateDIBSection(dc, &format, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
            let Some(pixels) = NonNull::new(ptr.cast::<u8>()).filter(|_| !dib.is_null()) else {
                if !dib.is_null() {
                    DeleteObject(dib);
                }
                DeleteDC(dc);
                return None;
            };
            let previous = SelectObject(dc, dib);
            if previous.is_null() {
                DeleteObject(dib);
                DeleteDC(dc);
                return None;
            }
            Some(Self {
                size,
                dc,
                dib,
                previous,
                pixels,
                len: len as usize,
            })
        }
    }

    pub(super) fn present(&mut self, hwnd: HWND, gl: &glow::Context) -> bool {
        let [w, h] = self.size;
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: the DIB is live, tightly packed at 4 bytes per pixel,
        // selected only into our memory DC. Glow is painting this viewport's
        // back buffer; the app never binds a pixel-pack buffer. egui blends
        // premultiplied colors, as required by UpdateLayeredWindow.
        unsafe {
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.pixel_store_i32(glow::PACK_ROW_LENGTH, 0);
            gl.pixel_store_i32(glow::PACK_SKIP_ROWS, 0);
            gl.pixel_store_i32(glow::PACK_SKIP_PIXELS, 0);
            let bytes = std::slice::from_raw_parts_mut(self.pixels.as_ptr(), self.len);
            gl.read_pixels(
                0,
                0,
                w as i32,
                h as i32,
                glow::BGRA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(bytes)),
            );
            // Wine 10 updates the X11 bounding mask after uploading the
            // image. A changing mask can erase whole bands of an animation.
            // Keep the pass-through popup's mask stable on Wine only. The
            // independent input host still uses its exact interactive region.
            if uses_wine() {
                for pixel in bytes.as_chunks_mut::<4>().0 {
                    pixel[3] = pixel[3].max(1);
                }
            }
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                null(),
                &windows_sys::Win32::Foundation::SIZE {
                    cx: w as i32,
                    cy: h as i32,
                },
                self.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: unselect the bitmap before deleting its backing storage.
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.dib);
            DeleteDC(self.dc);
        }
    }
}

// A WGL driver can put its own opaque client surface on top of an HWND
// after UpdateLayeredWindow succeeds. Keep the RGBA image in an owned,
// nonactivating, input-transparent popup. The original HWND remains the
// input/drag target with its exact native region and Z order.
pub(super) struct Overlay {
    pub(super) window: HWND,
    owner: HWND,
}

impl Overlay {
    pub(super) fn new(owner: HWND) -> Option<Self> {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        // SAFETY: the OS STATIC class requires no application window proc.
        // An owned popup follows its owner's visibility and lifetime.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows_sys::w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                owner,
                null_mut(),
                null_mut(),
                null(),
            )
        };
        (!window.is_null()).then_some(Self { window, owner })
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyWindow, GW_OWNER, GetWindow};
        // SAFETY: the owner may have already destroyed its popups.
        unsafe {
            if GetWindow(self.window, GW_OWNER) == self.owner {
                DestroyWindow(self.window);
            }
        }
    }
}

pub(super) fn follow(owner: HWND, overlay: HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    // SAFETY: these are a same-thread pair. Follow movement and hiding
    // even when winit is in a modal native drag or hiding for a screenshot.
    unsafe {
        let mut current = RECT::default();
        if IsWindowVisible(owner) == 0
            || IsIconic(owner) != 0
            || GetWindowRect(owner, &mut current) == 0
        {
            if IsWindowVisible(overlay) != 0 {
                ShowWindow(overlay, SW_HIDE);
            }
            return;
        }
        let above = GetWindow(owner, GW_HWNDPREV);
        let mut flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        if above == overlay {
            flags |= SWP_NOZORDER;
        }
        if IsWindowVisible(overlay) == 0 {
            flags |= SWP_SHOWWINDOW;
        }
        let mut old = RECT::default();
        if GetWindowRect(overlay, &mut old) != 0
            && old.left == current.left
            && old.top == current.top
        {
            flags |= SWP_NOMOVE;
        }
        if flags & (SWP_NOZORDER | SWP_NOMOVE | SWP_SHOWWINDOW) != (SWP_NOZORDER | SWP_NOMOVE) {
            SetWindowPos(overlay, above, current.left, current.top, 0, 0, flags);
        }
    }
}
