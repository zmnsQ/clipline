//! An AppKit child of the clip's own winit window. Keep the full layout
//! viewport behind a clipping view, so cropping never reflows the page.
use block2::DynBlock;
use egui::Rect;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, Message, available, define_class, msg_send,
    rc::Retained, runtime::ProtocolObject,
};
use objc2_app_kit::NSView;
use objc2_foundation::{
    NSError, NSHTTPURLResponse, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
    NSURL, NSURLRequest,
};
use objc2_web_kit::{
    WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationResponse, WKNavigationResponsePolicy, WKWebView, WKWebViewConfiguration,
    WKWebsiteDataStore,
};
use raw_window_handle::RawWindowHandle;
use std::cell::{Cell, RefCell};

fn web_url(url: &NSURL) -> bool {
    url.scheme().is_some_and(|value| {
        let scheme = value.to_string();
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
    }) && url.host().is_some_and(|host| !host.is_empty())
        && url.user().is_none()
        && url.password().is_none()
}

fn allowed(url: Option<Retained<NSURL>>, main: bool) -> bool {
    url.is_some_and(|url| {
        web_url(&url)
            || (!main
                && url.absoluteString().is_some_and(|s| {
                    matches!(s.to_string().as_str(), "about:blank" | "about:srcdoc")
                }))
    })
}

#[derive(Default)]
struct State {
    error: Cell<Option<&'static str>>,
    committed: RefCell<Option<String>>,
}

define_class!(
    // SAFETY: WebKit invokes this NSObject delegate on AppKit's main thread.
    // Neither decision block escapes its callback. Each is called exactly once.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "CliplineClipNavigation"]
    #[ivars = State]
    struct Navigation;

    unsafe impl NSObjectProtocol for Navigation {}

    unsafe impl WKNavigationDelegate for Navigation {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn action(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            // SAFETY: these objects belong to the current WKWebView callback.
            // A missing target denotes a new window. Never pass custom URL
            // schemes to external handlers or grant file-system access.
            let allow = unsafe {
                action
                    .targetFrame()
                    .is_some_and(|frame| allowed(action.request().URL(), frame.isMainFrame()))
                    && !(available!(macos = 11.3) && action.shouldPerformDownload())
            };
            decide.call((if allow {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn response(
            &self,
            _view: &WKWebView,
            navigation: &WKNavigationResponse,
            decide: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            // SAFETY: read the actual destination after any redirects.
            let (response, main, displayable) = unsafe {
                (
                    navigation.response(),
                    navigation.isForMainFrame(),
                    navigation.canShowMIMEType(),
                )
            };
            let attachment = response
                .downcast_ref::<NSHTTPURLResponse>()
                .and_then(|http| {
                    http.valueForHTTPHeaderField(&NSString::from_str("Content-Disposition"))
                })
                .is_some_and(|value| {
                    value
                        .to_string()
                        .split(';')
                        .next()
                        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("attachment"))
                });
            let allow = displayable && !attachment && allowed(response.URL(), main);
            if main && !allow {
                self.ivars().error.set(Some("此内容无法在网页贴中打开"));
            }
            decide.call((if allow {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Cancel
            },));
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn started(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.ivars().error.set(None);
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn committed(&self, view: &WKWebView, _navigation: Option<&WKNavigation>) {
            // SAFETY: read the final top-level URL only when it replaces
            // the visible document. A provisional request may be cancelled.
            let url = unsafe { view.URL() }
                .filter(|url| web_url(url))
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string());
            self.ivars().committed.replace(url);
            self.ivars().error.set(None);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed_before_commit(
            &self,
            _view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.fail(error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn failed(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            self.fail(error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn terminated(&self, _view: &WKWebView) {
            self.ivars().error.set(Some("网页进程已结束，请刷新"));
        }
    }
);

impl Navigation {
    fn fail(&self, error: &NSError) {
        // Ignore superseded requests and deliberate policy cancellations.
        match (error.domain().to_string().as_str(), error.code()) {
            ("NSURLErrorDomain", -999) | ("WebKitErrorDomain", 102) => {}
            ("NSURLErrorDomain", -1022) => self.ivars().error.set(Some("请使用 HTTPS 网址")),
            _ => self.ivars().error.set(Some("网页加载失败，请刷新重试")),
        }
    }
}

fn host(title: &str) -> Option<Retained<NSView>> {
    let RawWindowHandle::AppKit(handle) = crate::platform::desktop::owned_window(title)? else {
        return None;
    };
    // SAFETY: the current AppKit viewport owns the NSView. Retain it on
    // the main thread, only while attaching or measuring our child.
    Some(unsafe { handle.ns_view.cast::<NSView>().as_ref() }.retain())
}

pub(super) struct Browser {
    title: String,
    clip: Retained<NSView>,
    page: Retained<WKWebView>,
    navigation: Retained<Navigation>,
    initial: Retained<NSURLRequest>,
}

impl Browser {
    pub(super) fn open(title: &str, url: &str) -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("请在桌面窗口打开网页")?;
        let host = host(title).ok_or("网页窗口尚未就绪")?;
        if url.chars().any(char::is_control) {
            return Err("请输入有效的 HTTP 或 HTTPS 网址".into());
        }
        let url = NSURL::URLWithString(&NSString::from_str(url))
            .filter(|url| web_url(url))
            .ok_or("请输入有效的 HTTP 或 HTTPS 网址")?;
        let initial = NSURLRequest::requestWithURL(&url);
        let clip = NSView::initWithFrame(NSView::alloc(mtm), NSRect::default());
        clip.setWantsLayer(true);
        clip.setClipsToBounds(true);
        let this = Navigation::alloc(mtm).set_ivars(State::default());
        // SAFETY: all configuration, loading and policy callbacks run on
        // the main thread. WebKit holds its navigation delegate weakly.
        // No UI delegate, injected scripts, message handlers or file grants.
        let (navigation, page) = unsafe {
            let navigation: Retained<Navigation> = msg_send![super(this), init];
            let config = WKWebViewConfiguration::new(mtm);
            // WebKit copies its configuration on creation. Set the product
            // before even the first request so headers and navigator agree.
            if let Some(name) = super::safari::application_name() {
                config.setApplicationNameForUserAgent(Some(&NSString::from_str(&name)));
            }
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            config
                .preferences()
                .setJavaScriptCanOpenWindowsAutomatically(false);
            let page = WKWebView::initWithFrame_configuration(
                WKWebView::alloc(mtm),
                host.bounds(),
                &config,
            );
            page.setNavigationDelegate(Some(ProtocolObject::from_ref(&*navigation)));
            page.setAllowsLinkPreview(false);
            page.loadRequest(&initial).ok_or("无法开始加载网页")?;
            (navigation, page)
        };
        clip.addSubview(&page);
        host.addSubview(&clip);
        Ok(Self {
            title: title.to_owned(),
            clip,
            page,
            navigation,
            initial,
        })
    }

    pub(super) fn layout(&mut self, clip: Rect, page: Rect, zoom: f32, opacity: f32, scale: f32) {
        // A temporarily unmounted native viewport may have been recreated
        // after a capture. Reparent the live page instead of reloading it.
        let host = self
            .clip
            .window()
            .and_then(|w| w.contentView())
            .or_else(|| {
                let view = host(&self.title)?;
                view.addSubview(&self.clip);
                Some(view)
            });
        let Some(host) = host else { return };
        let Some(window) = host.window() else { return };
        let points = f64::from(scale) / window.backingScaleFactor();
        if !clip.is_finite()
            || !page.is_finite()
            || !clip.is_positive()
            || !page.is_positive()
            || !points.is_finite()
            || points <= 0.
            || !zoom.is_finite()
            || !opacity.is_finite()
        {
            self.clip.setFrame(NSRect::default());
            return;
        }
        let outer = frame(clip, host.bounds(), host.isFlipped(), points);
        if self.clip.frame() != outer {
            self.clip.setFrame(outer);
        }
        let local = page.translate(-clip.min.to_vec2());
        let inner = frame(local, self.clip.bounds(), self.clip.isFlipped(), points);
        if self.page.frame() != inner {
            self.page.setFrame(inner);
        }
        let alpha = f64::from(opacity.clamp(0., 1.));
        if self.clip.alphaValue() != alpha {
            self.clip.setAlphaValue(alpha);
        }
        let zoom = f64::from(zoom.clamp(0.5, 2.));
        // SAFETY: WKWebView.pageZoom is available since macOS 11.0.
        unsafe {
            if (self.page.pageZoom() - zoom).abs() > 0.0001 {
                self.page.setPageZoom(zoom);
            }
        }
    }

    pub(super) fn visible(&self, show: bool) {
        if self.clip.isHidden() != show {
            return;
        }
        if !show
            && let Some(window) = self.clip.window()
            && window.firstResponder().is_some_and(|first| {
                first
                    .downcast_ref::<NSView>()
                    .is_some_and(|view| view.isDescendantOf(&self.clip))
            })
        {
            // Avoid routing keyboard input into a now-hidden form field.
            window.makeFirstResponder(None);
        }
        self.clip.setHidden(!show);
    }

    pub(super) fn reload(&self) {
        self.navigation.ivars().error.set(None);
        // SAFETY: before the first successful load WKWebView can have no
        // current request. Retry the original validated URL in that case.
        unsafe {
            if self.page.reload().is_none() {
                let _ = self.page.loadRequest(&self.initial);
            }
        }
    }

    pub(super) fn back(&self) {
        // SAFETY: this is the browser's own history and policy still applies.
        unsafe {
            if self.page.canGoBack() {
                let _ = self.page.goBack();
            }
        }
    }

    pub(super) fn error(&self) -> Option<&'static str> {
        self.navigation.ivars().error.get()
    }

    pub(super) fn address(&self) -> Option<String> {
        self.navigation.ivars().committed.borrow().clone()
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.visible(false);
        // SAFETY: Browser is main-thread-only and the delegate is still live.
        unsafe {
            self.page.stopLoading();
            self.page.setNavigationDelegate(None);
        }
        self.page.removeFromSuperview();
        self.clip.removeFromSuperview();
    }
}

fn frame(rect: Rect, parent: NSRect, flipped: bool, points: f64) -> NSRect {
    let x = parent.origin.x + f64::from(rect.left()) * points;
    let y = parent.origin.y
        + if flipped {
            f64::from(rect.top()) * points
        } else {
            parent.size.height - f64::from(rect.bottom()) * points
        };
    NSRect::new(
        NSPoint::new(x, y),
        NSSize::new(
            f64::from(rect.width()) * points,
            f64::from(rect.height()) * points,
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    #[test]
    fn clip_coordinates_handle_winit_and_appkit_origins() {
        let bounds = NSRect::new(NSPoint::new(0., 0.), NSSize::new(500., 300.));
        let clip = Rect::from_min_size(pos2(10., 40.), vec2(200., 80.));
        assert_eq!(frame(clip, bounds, true, 1.).origin, NSPoint::new(10., 40.));
        assert_eq!(
            frame(clip, bounds, false, 1.).origin,
            NSPoint::new(10., 180.)
        );
        let local = Rect::from_min_size(pos2(-30., -50.), vec2(900., 600.));
        let screen = NSRect::new(NSPoint::default(), NSSize::new(250., 100.));
        let page = frame(local, screen, false, 1.25);
        assert_eq!(page.origin, NSPoint::new(-37.5, -587.5));
        assert_eq!(page.size, NSSize::new(1125., 750.));
    }

    #[test]
    fn main_frame_and_redirects_accept_only_web_destinations() {
        let url = |value| NSURL::URLWithString(&NSString::from_str(value));
        assert!(allowed(url("https://example.org/"), true));
        assert!(allowed(url("http://example.org/"), true));
        for denied in [
            "file:///tmp/index.html",
            "javascript:void(0)",
            "mailto:example@example.org",
            "data:text/plain,hello",
            "https://user:password@example.org/",
            "about:blank",
        ] {
            assert!(!allowed(url(denied), true));
        }
        assert!(allowed(url("about:blank"), false));
        assert!(!allowed(url("file:///tmp/index.html"), false));
        assert!(!allowed(None, true));
    }
}
