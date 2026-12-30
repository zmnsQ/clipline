//! WGL draws premultiplied RGBA. DWM normally presents it directly. Only
//! machines with broken desktop alpha need the layered presentation path.
mod layered;

use eframe::egui_glow;
use egui::{Context, PaintCallback};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::Arc,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::{
        Dwm::{DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DwmEnableBlurBehindWindow},
        Gdi::{CreateRectRgn, DeleteObject, InvalidateRect, WindowFromDC},
        OpenGL::wglGetCurrentDC,
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongW, LWA_ALPHA, SetLayeredWindowAttributes, SetWindowLongW,
            WM_DISPLAYCHANGE, WM_DWMCOMPOSITIONCHANGED, WM_NCDESTROY, WM_STYLECHANGED,
            WM_WINDOWPOSCHANGED, WS_EX_LAYERED, WS_EX_TRANSPARENT,
        },
    },
};

thread_local! {
    static COMPAT: Cell<bool> = const { Cell::new(false) };
    static WINDOWS: RefCell<HashMap<HWND, Surface>> = RefCell::default();
}

#[derive(Default)]
struct Surface {
    dirty: bool,
    dwm: bool,
    requested: bool,
    own_layer: bool,
    failed: bool,
    buffer: Option<layered::Buffer>,
    overlay: Option<layered::Overlay>,
}

pub(crate) fn composition_label() -> &'static str {
    WINDOWS.with_borrow(|windows| {
        if windows.values().any(|w| w.failed) {
            "兼容合成不可用 · 已恢复系统合成"
        } else if windows.values().any(|w| w.buffer.is_some()) {
            if COMPAT.get() {
                "逐像素合成 · 兼容模式"
            } else {
                "逐像素合成 · 自动回退"
            }
        } else if windows.is_empty() {
            if COMPAT.get() {
                "兼容模式 · 等待透明窗口"
            } else {
                "自动 · 等待透明窗口"
            }
        } else {
            "Windows 桌面合成 · DWM"
        }
    })
}

pub(crate) fn sync(ctx: &Context, compat: bool) {
    if COMPAT.replace(compat) != compat {
        // References are independent deferred viewports and may be asleep.
        let ids = ctx.input(|i| i.raw.viewports.keys().copied().collect::<Vec<_>>());
        for id in ids {
            ctx.request_repaint_of(id);
        }
    }
}

const SUBCLASS: usize = 0x434c;
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    // Never retain a mutable map borrow while making a reentrant Win32 call.
    match msg {
        WM_NCDESTROY => {
            let _ = WINDOWS.try_with(|all| all.borrow_mut().remove(&hwnd));
            // SAFETY: remove only this subclass on its owning thread.
            unsafe { RemoveWindowSubclass(hwnd, Some(window_proc), id) };
        }
        WM_WINDOWPOSCHANGED => {
            let target = WINDOWS.try_with(|all| {
                all.borrow()
                    .get(&hwnd)
                    .and_then(|s| s.overlay.as_ref())
                    .map(|popup| popup.window)
            });
            if let Ok(Some(overlay)) = target {
                layered::follow(hwnd, overlay);
            }
        }
        WM_DISPLAYCHANGE | WM_DWMCOMPOSITIONCHANGED | WM_STYLECHANGED => {
            let repaint = WINDOWS
                .try_with(|all| {
                    if let Some(surface) = all.borrow_mut().get_mut(&hwnd) {
                        surface.dirty = true;
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if repaint {
                // SAFETY: invalidate the live window; refresh after the new
                // style/monitor has taken effect, outside the message handler.
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
            }
        }
        _ => {}
    }
    // SAFETY: preserve winit's input, drag-and-drop and window ordering.
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

fn enable_dwm(hwnd: HWND) -> bool {
    // An empty blur region lets DWM use the alpha channel without applying
    // a blur effect. Reapply to each actual HWND, including child surfaces
    // where glutin can disable the original transparent window attribute.
    unsafe {
        let region = CreateRectRgn(0, 0, -1, -1);
        if region.is_null() {
            return false;
        }
        let flags = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: 1,
            hRgnBlur: region,
            fTransitionOnMaximized: 0,
        };
        let result = DwmEnableBlurBehindWindow(hwnd, &flags);
        DeleteObject(region);
        result >= 0
    }
}

impl Surface {
    fn release(&mut self, hwnd: HWND) {
        self.overlay = None;
        self.buffer = None;
        if std::mem::take(&mut self.own_layer) {
            // SAFETY: keep any unrelated winit flags, in particular native
            // mouse pass-through (which itself needs WS_EX_LAYERED).
            unsafe {
                let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                if style & WS_EX_LAYERED != 0 {
                    SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                }
                if style & WS_EX_TRANSPARENT == 0 && style & WS_EX_LAYERED != 0 {
                    SetWindowLongW(hwnd, GWL_EXSTYLE, (style & !WS_EX_LAYERED) as i32);
                }
            }
        }
    }

    fn present(&mut self, hwnd: HWND, gl: &eframe::glow::Context, size: [u32; 2]) {
        if self.dirty || self.requested != COMPAT.get() {
            self.dirty = false;
            self.failed = false;
            self.requested = COMPAT.get();
            if !self.requested {
                self.release(hwnd);
                self.dwm = enable_dwm(hwnd);
            }
        }
        if self.failed || (self.dwm && !self.requested) {
            return;
        }
        // Before the first borderless frame, client and outer sizes may
        // briefly disagree. Never resize a moving window to stale GL bounds.
        if !layered::matches_window(hwnd, size) {
            return;
        }
        if self
            .buffer
            .as_ref()
            .is_none_or(|buffer| buffer.size != size)
        {
            self.buffer = layered::Buffer::new(size);
        }
        if self.overlay.is_none() {
            self.overlay = layered::Overlay::new(hwnd);
        }
        if let (Some(buffer), Some(popup)) = (&mut self.buffer, &self.overlay)
            && buffer.present(popup.window, gl)
        {
            // A wholly invisible layered window would also lose input.
            // Opacity 1/255 keeps the existing WGL host hit-testable, while
            // all visible colors come from the independent overlay.
            let masked = unsafe {
                let flags = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                if flags & WS_EX_LAYERED == 0 || !self.own_layer {
                    SetWindowLongW(hwnd, GWL_EXSTYLE, (flags | WS_EX_LAYERED) as i32);
                    self.own_layer = true;
                    SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA) != 0
                } else {
                    true
                }
            };
            if masked {
                layered::follow(hwnd, popup.window);
                return;
            }
        }
        self.release(hwnd);
        self.dwm = enable_dwm(hwnd);
        self.failed = true;
    }
}

// Run after the last widget but before swap_buffers. eframe's Frame handle
// always points at the root, even when drawing a different native window.
pub(crate) fn present(ctx: &Context, transparent: bool) {
    if !transparent && WINDOWS.with_borrow(HashMap::is_empty) {
        return;
    }
    let callback = egui_glow::CallbackFn::new(move |info, painter| {
        // SAFETY: egui_glow has made this viewport current for painting.
        let hwnd = unsafe { WindowFromDC(wglGetCurrentDC()) };
        if hwnd.is_null() {
            return;
        }
        let existing = WINDOWS.with_borrow_mut(|all| all.remove(&hwnd));
        if !transparent {
            if let Some(mut old) = existing {
                old.release(hwnd);
                // SAFETY: we attached the same subclass to this HWND.
                unsafe { RemoveWindowSubclass(hwnd, Some(window_proc), SUBCLASS) };
            }
            return;
        }
        let mut surface = if let Some(surface) = existing {
            surface
        } else {
            // SAFETY: the callback is static, with no borrowed app data.
            if unsafe { SetWindowSubclass(hwnd, Some(window_proc), SUBCLASS, 0) } == 0 {
                enable_dwm(hwnd);
                return;
            }
            Surface {
                dirty: true,
                ..Default::default()
            }
        };
        surface.present(hwnd, painter.gl(), info.screen_size_px);
        WINDOWS.with_borrow_mut(|all| all.insert(hwnd, surface));
    });
    ctx.debug_painter().add(PaintCallback {
        rect: ctx.screen_rect(),
        callback: Arc::new(callback),
    });
}
