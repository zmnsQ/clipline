//! Leave Finder running and its CreateDesktop preference entirely untouched.
//! A static, nonactivating wallpaper panel on each screen covers the icon
//! layer. Removing the panels (including on process exit) reveals it again.
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSImage, NSImageScaling, NSImageView, NSPanel, NSScreen,
    NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace,
    NSWorkspaceDesktopImageAllowClippingKey, NSWorkspaceDesktopImageFillColorKey,
    NSWorkspaceDesktopImageScalingKey,
};
use objc2_foundation::{NSNumber, NSPoint, NSRect, NSSize};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowLevelForKey(key: i32) -> i32;
}

pub(super) struct Desktop(Vec<Retained<NSPanel>>);

impl Desktop {
    pub(super) fn hide() -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("请在主窗口或桌宠中操作")?;
        let screens = NSScreen::screens(mtm);
        if screens.is_empty() {
            return Err("未找到可用的显示器".into());
        }
        // SAFETY: public CGWindowLevelKey kCGDesktopIconWindowLevelKey.
        let level = unsafe { CGWindowLevelForKey(18) } as isize + 1;
        if level >= 0 {
            return Err("无法确定桌面图标层级".into());
        }
        let workspace = NSWorkspace::sharedWorkspace();
        let mut panels = Vec::with_capacity(screens.len());
        for screen in screens.iter() {
            // The initializer without a screen parameter takes global AppKit
            // coordinates, including negative origins on secondary monitors.
            let frame = screen.frame();
            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                NSBackingStoreType::Buffered,
                false,
            );
            panel.setBecomesKeyOnlyIfNeeded(true);
            panel.setFloatingPanel(false);
            panel.setHidesOnDeactivate(false);
            panel.setCanHide(false);
            panel.setMovable(false);
            panel.setExcludedFromWindowsMenu(true);
            panel.setHasShadow(false);
            // Keep normal sharing so a screen capture also sees the
            // wallpaper covering Finder's icons.
            panel.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::IgnoresCycle,
            );
            panel.setLevel(level);
            panel.setFrame_display(frame, false);
            panel.setOpaque(true);
            // Consume background clicks here instead of activating invisible
            // Finder items. The borderless panel has no key-accepting views.
            panel.setIgnoresMouseEvents(false);
            wallpaper(&panel, &workspace, &screen, mtm);
            panels.push(panel);
        }
        for panel in &panels {
            panel.orderFrontRegardless();
        }
        Ok(Self(panels))
    }

    pub(super) fn restore(&mut self) -> Result<(), String> {
        for panel in self.0.drain(..) {
            panel.orderOut(None);
        }
        Ok(())
    }
}

fn wallpaper(panel: &NSPanel, workspace: &NSWorkspace, screen: &NSScreen, mtm: MainThreadMarker) {
    let options = workspace.desktopImageOptionsForScreen(screen);
    let option = |key| options.as_ref()?.objectForKey(key);
    // SAFETY: AppKit's three public desktop option keys are NSString constants.
    let (fill, scale, clip) = unsafe {
        (
            option(NSWorkspaceDesktopImageFillColorKey),
            option(NSWorkspaceDesktopImageScalingKey),
            option(NSWorkspaceDesktopImageAllowClippingKey),
        )
    };
    let fill = fill
        .and_then(|value| value.downcast::<NSColor>().ok())
        .unwrap_or_else(NSColor::windowBackgroundColor);
    panel.setBackgroundColor(Some(&fill.colorWithAlphaComponent(1.0)));
    // Some system wallpapers are movies or inaccessible packages. In this
    // case keep the opaque desktop fill without requesting screen recording.
    let Some(image) = workspace
        .desktopImageURLForScreen(screen)
        .filter(|url| url.isFileURL())
        .and_then(|url| NSImage::initWithContentsOfURL(NSImage::alloc(), &url))
        .filter(|image| image.isValid())
    else {
        return;
    };
    let scaling = scale
        .and_then(|value| value.downcast::<NSNumber>().ok())
        .map(|number| NSImageScaling(number.unsignedIntegerValue()))
        .unwrap_or(NSImageScaling::ScaleProportionallyUpOrDown);
    let clip = clip
        .and_then(|value| value.downcast::<NSNumber>().ok())
        .is_none_or(|number| number.boolValue());
    let bounds = screen.frame().size;
    let source = image.size();
    if ![source.width, source.height]
        .iter()
        .all(|x| x.is_finite() && *x > 0.)
    {
        return;
    }
    let size = match scaling {
        NSImageScaling::ScaleNone => source,
        NSImageScaling::ScaleAxesIndependently => bounds,
        _ => {
            let (w, h) = super::proportional_size(
                (source.width, source.height),
                (bounds.width, bounds.height),
                clip,
                scaling == NSImageScaling::ScaleProportionallyDown,
            );
            NSSize::new(w, h)
        }
    };
    let origin = NSPoint::new(
        (bounds.width - size.width) / 2.,
        (bounds.height - size.height) / 2.,
    );
    let view = NSImageView::initWithFrame(NSImageView::alloc(mtm), NSRect::new(origin, size));
    view.setImageScaling(NSImageScaling::ScaleAxesIndependently);
    view.setImage(Some(&image));
    if let Some(content) = panel.contentView() {
        content.addSubview(&view);
    }
}
