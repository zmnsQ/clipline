//! A native clipping child keeps the WebView2 surface and its hit testing
//! out of the controls. All COM work stays on the viewport's UI thread.
use egui::Rect;
use raw_window_handle::RawWindowHandle;
use std::{
    cell::{Cell, OnceCell, RefCell},
    ptr::{null, null_mut},
    rc::Rc,
};
use webview2_com::{
    CoTaskMemPWSTR, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DownloadStartingEventHandler,
    LaunchingExternalUriSchemeEventHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, SourceChangedEventHandler,
};
use windows::{
    Win32::{
        Foundation::{E_POINTER, HWND as ComWindow, RECT},
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    },
    core::{Error, HSTRING, Interface, PWSTR, Result as ComResult},
};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::InvalidateRect,
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GWL_STYLE, GetParent, GetWindowLongW,
        GetWindowRect, GetWindowThreadProcessId, LWA_ALPHA, SW_HIDE, SW_SHOWNOACTIVATE,
        SWP_NOACTIVATE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos,
        ShowWindow, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_LAYERED,
    },
};

#[cfg(clipline_portable)]
mod loader;

const RUNTIME: &str = "请安装或更新 Microsoft Edge WebView2 运行时";

pub(super) struct Browser(Rc<View>);

struct View {
    host: HWND,
    clip: HWND,
    added_clip: bool,
    added_layer: Cell<bool>,
    controller: OnceCell<ICoreWebView2Controller>,
    placement: Cell<Option<Placement>>,
    host_origin: Cell<(i32, i32)>,
    visible: Cell<bool>,
    shown: Cell<bool>,
    address: RefCell<Option<String>>,
    error: Cell<Option<&'static str>>,
    _com: Apartment,
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances this view's successful CoInitializeEx, including
        // S_FALSE. Rc pins the view and its callbacks to the same thread.
        unsafe { CoUninitialize() };
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Placement {
    clip: RECT,
    page: RECT,
    zoom: f64,
    alpha: u8,
}

impl Browser {
    pub(super) fn open(title: &str, url: &str) -> Result<Self, String> {
        if !allowed(url) {
            return Err("仅支持 HTTP 和 HTTPS 网页".into());
        }
        let Some(RawWindowHandle::Win32(handle)) = crate::platform::desktop::owned_window(title)
        else {
            return Err("未找到网页窗口".into());
        };
        let host = handle.hwnd.get() as HWND;
        let directory = directories::BaseDirs::new()
            .ok_or("未找到本机数据目录")?
            .data_local_dir()
            .join("Clipline")
            .join("WebView2");
        std::fs::create_dir_all(&directory).map_err(|_| "无法创建网页缓存目录")?;
        // SAFETY: the parent is an app-owned HWND. Only construct windows
        // from its thread. STATIC is a system class, with no stored Rust data.
        let view = unsafe {
            if GetWindowThreadProcessId(host, null_mut()) != GetCurrentThreadId() {
                return Err("请在窗口线程中打开网页".into());
            }
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .map_err(|_| "无法初始化网页组件")?;
            let com = Apartment;
            let clip = CreateWindowExW(
                0,
                windows_sys::core::w!("STATIC"),
                null(),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                host,
                null_mut(),
                null_mut(),
                null(),
            );
            if clip.is_null() {
                return Err("无法创建网页区域".into());
            }
            let style = GetWindowLongW(host, GWL_STYLE) as u32;
            let added_clip = style & WS_CLIPCHILDREN == 0;
            if added_clip {
                SetWindowLongW(host, GWL_STYLE, (style | WS_CLIPCHILDREN) as i32);
            }
            Rc::new(View {
                host,
                clip,
                added_clip,
                added_layer: Cell::new(false),
                controller: OnceCell::new(),
                placement: Cell::new(None),
                host_origin: Cell::new((0, 0)),
                visible: Cell::new(true),
                shown: Cell::new(false),
                address: RefCell::default(),
                error: Cell::new(None),
                _com: com,
            })
        };
        // Never pump a nested Win32 event loop inside an egui frame. Either
        // callback can arrive after the user has closed this preview.
        let weak = Rc::downgrade(&view);
        let address = HSTRING::from(url);
        let handler =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
                if let Some(view) = weak.upgrade()
                    && result
                        .and_then(|_| {
                            let env = env.ok_or_else(|| Error::from(E_POINTER))?;
                            view.create_controller(&env, address)
                        })
                        .is_err()
                {
                    view.fail();
                }
                Ok(())
            }));
        #[cfg(clipline_portable)]
        loader::create(&directory, &handler)?;
        #[cfg(not(clipline_portable))]
        // SAFETY: WebView2 retains its callback and copies the folder string.
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                windows::core::PCWSTR::null(),
                &HSTRING::from(directory.as_os_str()),
                None,
                &handler,
            )
        }
        .map_err(|_| RUNTIME)?;
        Ok(Self(view))
    }

    pub(super) fn error(&self) -> Option<&'static str> {
        self.0.error.get()
    }

    pub(super) fn address(&self) -> Option<String> {
        self.0.address.borrow().clone()
    }

    pub(super) fn layout(&mut self, clip: Rect, page: Rect, zoom: f32, opacity: f32, scale: f32) {
        if !clip.is_finite()
            || !page.is_finite()
            || !clip.is_positive()
            || !page.is_positive()
            || !zoom.is_finite()
            || !opacity.is_finite()
            || !scale.is_finite()
            || scale <= 0.
        {
            self.0.placement.set(None);
            self.0.show();
            return;
        }
        let physical = |rect: Rect| RECT {
            left: (rect.left() * scale).round() as i32,
            top: (rect.top() * scale).round() as i32,
            right: (rect.right() * scale).round() as i32,
            bottom: (rect.bottom() * scale).round() as i32,
        };
        let clip = physical(clip);
        let mut page = physical(page);
        // Round edges first, then subtract the origin. This keeps the crop
        // aligned at fractional Windows scaling and preserves negative offsets.
        page.left = page.left.saturating_sub(clip.left);
        page.right = page.right.saturating_sub(clip.left);
        page.top = page.top.saturating_sub(clip.top);
        page.bottom = page.bottom.saturating_sub(clip.top);
        let placement = Placement {
            clip,
            page,
            zoom: zoom.clamp(0.5, 2.) as f64,
            alpha: (opacity.clamp(0., 1.) * 255.).round() as u8,
        };
        if self.0.placement.replace(Some(placement)) != Some(placement) {
            self.0.place();
        } else if placement.alpha < 255 && self.0.controller.get().is_some()
            // winit rewrites extended styles when the host is re-shown.
            // SAFETY: this is our live viewport's top-level window.
            && unsafe { GetWindowLongW(self.0.host, GWL_EXSTYLE) as u32 } & WS_EX_LAYERED == 0
        {
            self.0.opacity(placement.alpha);
        }
        // Moving the entire preview leaves both local rectangles unchanged.
        // WebView2 needs the new top-level origin for popups and IME.
        if let Some(c) = self.0.controller.get() {
            let mut rect = windows_sys::Win32::Foundation::RECT::default();
            // SAFETY: output storage is live for the duration of GetWindowRect.
            unsafe {
                if GetWindowRect(self.0.host, &mut rect) != 0 {
                    let origin = (rect.left, rect.top);
                    if self.0.host_origin.replace(origin) != origin {
                        let _ = c.NotifyParentWindowPositionChanged();
                    }
                }
            }
        }
    }

    pub(super) fn visible(&self, show: bool) {
        if self.0.visible.replace(show) != show {
            self.0.show();
        }
    }

    pub(super) fn reload(&self) {
        // SAFETY: the controller is live and never leaves its STA.
        unsafe {
            if let Some(c) = self.0.controller.get()
                && let Ok(web) = c.CoreWebView2()
            {
                let _ = web.Reload();
            }
        }
    }

    pub(super) fn back(&self) {
        // SAFETY: as above. GoBack fails harmlessly on the first entry.
        unsafe {
            if let Some(c) = self.0.controller.get()
                && let Ok(web) = c.CoreWebView2()
            {
                let _ = web.GoBack();
            }
        }
    }
}

impl View {
    fn fail(&self) {
        self.error.set(Some(RUNTIME));
        self.show();
        // SAFETY: trigger a repaint to replace the spinner with the error.
        unsafe { InvalidateRect(self.host, null(), 0) };
    }

    fn create_controller(
        self: &Rc<Self>,
        env: &ICoreWebView2Environment,
        url: HSTRING,
    ) -> ComResult<()> {
        let weak = Rc::downgrade(self);
        let callback = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, controller| {
                let Some(view) = weak.upgrade() else {
                    if let Some(c) = controller {
                        // SAFETY: closed before initialization finished.
                        unsafe { c.Close()? };
                    }
                    return Ok(());
                };
                let ready = result.and_then(|_| {
                    let c = controller.ok_or_else(|| Error::from(E_POINTER))?;
                    let c = view.controller.get_or_init(|| c);
                    // SAFETY: no page is loaded until all policies are set.
                    unsafe {
                        c.cast::<ICoreWebView2Controller4>()?
                            .SetAllowExternalDrop(false)?;
                        let web = c.CoreWebView2()?;
                        configure(&web, &view)?;
                        web.Navigate(&url)
                    }
                });
                if ready.is_ok() {
                    view.place();
                } else {
                    view.fail();
                }
                Ok(())
            },
        ));
        // SAFETY: use a distinct InPrivate profile per open clip. A shared
        // data directory allows WebView2 to share its browser process.
        unsafe {
            let env = env.cast::<ICoreWebView2Environment10>()?;
            let options = env.CreateCoreWebView2ControllerOptions()?;
            options.SetProfileName(&HSTRING::from(format!("clip-{:016x}", fastrand::u64(..))))?;
            options.SetIsInPrivateModeEnabled(true)?;
            env.CreateCoreWebView2ControllerWithOptions(ComWindow(self.clip), &options, &callback)
        }
    }

    fn place(&self) {
        let (Some(c), Some(pos)) = (self.controller.get(), self.placement.get()) else {
            return;
        };
        let r = pos.clip;
        // SAFETY: both rectangles are in physical client pixels. The system
        // clips all WebView2 child HWNDs to the intermediate STATIC window.
        unsafe {
            SetWindowPos(
                self.clip,
                null_mut(),
                r.left,
                r.top,
                r.right.saturating_sub(r.left),
                r.bottom.saturating_sub(r.top),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = c.SetBoundsAndZoomFactor(pos.page, pos.zoom);
            let _ = c.NotifyParentWindowPositionChanged();
        }
        self.opacity(pos.alpha);
        self.show();
    }

    fn show(&self) {
        if let Some(c) = self.controller.get() {
            let show =
                self.visible.get() && self.placement.get().is_some() && self.error.get().is_none();
            if self.shown.replace(show) == show {
                return;
            }
            // SAFETY: neither hiding nor revealing the child takes focus.
            unsafe {
                let _ = c.SetIsVisible(show);
                ShowWindow(self.clip, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
    }

    fn opacity(&self, alpha: u8) {
        // The app has a separate, opaque top-level viewport per preview.
        // Layer that viewport as a whole; a layered child can lose its
        // WebView2 composition surface on Windows without a v8 manifest.
        // SAFETY: restore only the style bit this preview added.
        unsafe {
            let style = GetWindowLongW(self.host, GWL_EXSTYLE) as u32;
            if alpha < 255 && style & WS_EX_LAYERED == 0 {
                SetWindowLongW(self.host, GWL_EXSTYLE, (style | WS_EX_LAYERED) as i32);
                self.added_layer.set(true);
            }
            if self.added_layer.get() {
                SetLayeredWindowAttributes(self.host, 0, alpha, LWA_ALPHA);
                if alpha == 255 {
                    SetWindowLongW(self.host, GWL_EXSTYLE, (style & !WS_EX_LAYERED) as i32);
                    self.added_layer.set(false);
                }
            }
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: close COM first. The viewport manager may already have
        // destroyed the native parent, which destroys its child tree too.
        unsafe {
            if let Some(controller) = self.controller.take() {
                let _ = controller.Close();
            }
            if GetParent(self.clip) == self.host {
                self.opacity(255);
                if self.added_clip {
                    let style = GetWindowLongW(self.host, GWL_STYLE) as u32;
                    SetWindowLongW(self.host, GWL_STYLE, (style & !WS_CLIPCHILDREN) as i32);
                }
                DestroyWindow(self.clip);
            }
        }
    }
}

fn allowed(url: &str) -> bool {
    !url.contains('\0')
        && url::Url::parse(url).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
        })
}

fn configure(web: &ICoreWebView2, view: &Rc<View>) -> ComResult<()> {
    // SAFETY: these registrations belong to this controller's lifetime.
    // No callback retains the controller, host objects, or Rust app data.
    unsafe {
        let settings = web.Settings()?.cast::<ICoreWebView2Settings5>()?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetAreBrowserAcceleratorKeysEnabled(false)?;
        settings.SetIsGeneralAutofillEnabled(false)?;
        settings.SetIsPasswordAutosaveEnabled(false)?;
        settings.SetIsZoomControlEnabled(false)?;
        settings.SetIsPinchZoomEnabled(false)?;
        let web = web.cast::<ICoreWebView2_18>()?;
        let mut token = 0;
        let weak = Rc::downgrade(view);
        web.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                if let (Some(view), Some(web)) = (weak.upgrade(), sender) {
                    let mut raw = PWSTR::null();
                    web.Source(&mut raw)?;
                    let url = CoTaskMemPWSTR::from(raw).to_string();
                    view.address.replace(allowed(&url).then_some(url));
                    InvalidateRect(view.host, null(), 0);
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, args| {
                let args = args.ok_or_else(|| Error::from(E_POINTER))?;
                let mut uri = PWSTR::null();
                let read = args.Uri(&mut uri);
                let uri = CoTaskMemPWSTR::from(uri);
                args.SetCancel(read.is_err() || !allowed(&uri.to_string()))
            })),
            &mut token,
        )?;
        web.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                args.ok_or_else(|| Error::from(E_POINTER))?.SetHandled(true)
            })),
            &mut token,
        )?;
        web.add_LaunchingExternalUriScheme(
            &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                args.ok_or_else(|| Error::from(E_POINTER))?.SetCancel(true)
            })),
            &mut token,
        )?;
        web.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, args| {
                let args = args.ok_or_else(|| Error::from(E_POINTER))?;
                args.SetCancel(true)?;
                args.SetHandled(true)
            })),
            &mut token,
        )?;
        web.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                args.ok_or_else(|| Error::from(E_POINTER))?
                    .SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)
            })),
            &mut token,
        )?;
        Ok(())
    }
}
