use super::*;
use block2::RcBlock;
use egui::{pos2, vec2};
use objc2::{MainThreadMarker, Message, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{
    NSApplication, NSColor, NSEvent, NSEventMask, NSEventType, NSScreen, NSView, NSWindow,
    NSWindowCollectionBehavior as Behavior,
};
use objc2_foundation::NSTimer;
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::{Rc, Weak},
};

#[path = "drop_images.rs"]
mod drops;
#[path = "macos/reference.rs"]
mod reference;
#[path = "macos/screenshot.rs"]
mod screenshot;
pub(crate) use drops::offered as offered_drop;

pub(super) fn incoming(ctx: &Context) -> Option<(bool, Vec<egui::DroppedFile>)> {
    drops::incoming(ctx)
}

fn view(handle: RawWindowHandle) -> Option<Retained<NSView>> {
    let RawWindowHandle::AppKit(handle) = handle else {
        return None;
    };
    MainThreadMarker::new()?;
    // SAFETY: eframe supplies the live NSView on AppKit's main thread.
    Some(unsafe { handle.ns_view.cast::<NSView>().as_ref() }.retain())
}

pub fn work_area(handle: RawWindowHandle) -> Option<Rect> {
    let screen = view(handle)?.window()?.screen()?;
    // Cocoa has a bottom-left origin. winit's origin is the top-left of
    // the primary screen, even when the current screen has another scale.
    let primary = NSScreen::screens(MainThreadMarker::new()?)
        .firstObject()?
        .frame();
    Some(visible_work(
        &screen,
        primary.origin.y + primary.size.height,
    ))
}

pub(super) fn dock_height(handle: RawWindowHandle) -> Option<f32> {
    let screen = view(handle)?.window()?.screen()?;
    Some((screen.visibleFrame().origin.y - screen.frame().origin.y).max(0.) as f32)
}

fn visible_work(screen: &NSScreen, ceiling: f64) -> Rect {
    let visible = screen.visibleFrame();
    let top = ceiling - visible.origin.y - visible.size.height;
    Rect::from_min_size(
        pos2(visible.origin.x as f32, top as f32),
        vec2(visible.size.width as f32, visible.size.height as f32),
    )
}

// The window can still be mostly on the previous screen while the user
// drags a picture across displays. Use the cursor's screen in Quartz points
// (including negative origins), independent of either display's Retina scale.
pub(super) fn reference_work(cursor: Pos2) -> Option<Rect> {
    let screens = NSScreen::screens(MainThreadMarker::new()?);
    let primary = screens.firstObject()?.frame();
    let ceiling = primary.origin.y + primary.size.height;
    for screen in screens.iter() {
        let f = screen.frame();
        let x = cursor.x as f64 - f.origin.x;
        let y = cursor.y as f64 - (ceiling - f.origin.y - f.size.height);
        if (0.0..f.size.width).contains(&x) && (0.0..f.size.height).contains(&y) {
            return Some(visible_work(&screen, ceiling));
        }
    }
    None
}

fn mouse(view: &NSView, window: &NSWindow) -> Pos2 {
    let location = view.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
    let bounds = view.bounds();
    let y = location.y - bounds.origin.y;
    pos2(
        (location.x - bounds.origin.x) as f32,
        if view.isFlipped() {
            y
        } else {
            bounds.size.height - y
        } as f32,
    )
}

pub fn pointer(handle: RawWindowHandle) -> Option<Pos2> {
    let view = view(handle)?;
    let window = view.window()?;
    Some(mouse(&view, &window))
}

struct Tracking {
    ctx: Context,
    id: egui::ViewportId,
    reference: bool,
    view: Retained<NSView>,
    window: Retained<NSWindow>,
    areas: RefCell<Vec<Rect>>,
    local_grab: Cell<bool>,
    outgoing: Cell<bool>,
    screenshot: Option<screenshot::Guard>,
    drops: drops::Target,
}

thread_local! {
    // Suppress both desktop surfaces during a drag out to another app.
    static OVERLAYS: RefCell<Vec<Weak<Tracking>>> = const { RefCell::new(Vec::new()) };
}

// Release the registry borrow before calling AppKit. Ordering a window
// can synchronously run event callbacks or recreate a viewport.
fn desktop_overlays() -> Vec<Rc<Tracking>> {
    OVERLAYS.with_borrow(|all| {
        all.iter()
            .filter_map(Weak::upgrade)
            .filter(|t| !t.reference)
            .collect()
    })
}

pub(crate) fn wake_desktop() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    if app.isHidden() {
        app.unhideWithoutActivation();
    }
    for overlay in desktop_overlays() {
        if let Some(guard) = &overlay.screenshot {
            guard.dismiss();
            guard.restore(&overlay.window);
        }
        let window = &overlay.window;
        if window.isMiniaturized() {
            window.deminiaturize(None);
        }
        if !window.isVisible() || !window.isOnActiveSpace() {
            window.orderFront(None);
        }
        overlay.restore_surface();
        overlay.sync();
    }
}

impl HitTest {
    pub(crate) fn outgoing_drag(active: bool) {
        for tracking in desktop_overlays() {
            tracking.local_grab.set(false);
            tracking.outgoing.set(active);
            tracking.sync();
        }
    }
}

// Each opaque scanline owns its left and top edges. Rect::contains includes
// both far edges too, which steals the next transparent pixel on integer input.
fn hit(areas: &[Rect], p: Pos2) -> bool {
    areas
        .iter()
        .any(|r| p.y >= r.min.y && p.y < r.max.y && p.x >= r.min.x && p.x < r.max.x)
}

impl Tracking {
    fn restore_surface(&self) {
        // Only the background is transparent. Idle fading is drawn directly
        // into the rope, never applied to its NSWindow or OpenGL content view.
        self.window.setOpaque(false);
        self.window.setBackgroundColor(Some(&NSColor::clearColor()));
        self.window.setAlphaValue(1.);
        self.view.setHidden(false);
        self.view.setAlphaValue(1.);
        self.view.setNeedsDisplay(true);
        self.ctx.request_repaint_of(self.id);
    }

    fn sync(&self) {
        // Only a press that began here (e.g. repositioning the pet) owns
        // the pointer. Finder drags use the same hit areas as ordinary clicks.
        if self.local_grab.get() && NSEvent::pressedMouseButtons() & 1 == 0 {
            self.local_grab.set(false);
        }
        let selecting = self
            .screenshot
            .as_ref()
            .is_some_and(|guard| guard.sync(&self.window));
        // A valid hit mask can outlive the presented surface, including
        // during AppKit hide/show transitions. Never let that mask capture
        // input while the window or its content view is invisible.
        let invisible = !self.reference
            && !accepts_pointer(
                self.window.isVisible(),
                self.window.alphaValue(),
                self.view.isHiddenOrHasHiddenAncestor(),
                self.view.alphaValue(),
            );
        let ignore = if selecting || invisible || self.outgoing.get() {
            self.local_grab.set(false);
            true
        } else if self.local_grab.get() {
            false
        } else {
            let p = mouse(&self.view, &self.window);
            let bounds = self.view.bounds();
            let inside = p.x >= 0.
                && p.y >= 0.
                && p.x < bounds.size.width as f32
                && p.y < bounds.size.height as f32;
            !inside || !hit(&self.areas.borrow(), p)
        };
        if self.window.ignoresMouseEvents() != ignore {
            self.window.setIgnoresMouseEvents(ignore);
            // AppKit need not send mouseExited or replay the last global move
            // after switching dispatch. Let even a motionless pet update once.
            self.ctx.request_repaint_of(if self.reference {
                self.id
            } else {
                egui::ViewportId::ROOT
            });
        }
    }
}

// Both monitors run on the main thread. Only crossing the mask wakes egui.
// The global monitor re-enables event dispatch on crossing into a card.
struct Monitors {
    tracking: Rc<Tracking>,
    tokens: Vec<Retained<AnyObject>>,
    fallback: Option<Retained<NSTimer>>,
    shadow: bool,
    behavior: Option<Behavior>,
}

impl Monitors {
    fn new(handle: RawWindowHandle, ctx: &Context, reference: bool) -> Option<Self> {
        let view = view(handle)?;
        let window = view.window()?;
        let shadow = window.hasShadow();
        if reference {
            reference::allow_free_placement(&window);
        }
        window.setHasShadow(false);
        // Keep desktop surfaces in place during Show Desktop. Bringing them
        // forward explicitly should work in the user's current Space.
        let behavior = (!reference).then(|| {
            let previous = window.collectionBehavior();
            window.setCollectionBehavior(
                Behavior::MoveToActiveSpace | Behavior::Stationary | Behavior::IgnoresCycle,
            );
            previous
        });
        let tracking = Rc::new(Tracking {
            ctx: ctx.clone(),
            id: ctx.viewport_id(),
            reference,
            screenshot: (!reference).then(screenshot::Guard::attach),
            view,
            window,
            areas: RefCell::default(),
            local_grab: Cell::new(false),
            outgoing: Cell::new(false),
            drops: drops::Target::new(ctx),
        });
        let mask = NSEventMask::MouseMoved
            | NSEventMask::LeftMouseDown
            | NSEventMask::LeftMouseDragged
            | NSEventMask::RightMouseDragged
            | NSEventMask::OtherMouseDragged
            | NSEventMask::LeftMouseUp;
        let state = tracking.clone();
        let outside = RcBlock::new(move |event: NonNull<NSEvent>| {
            // An unrelated movement need not end a local grab. A new press
            // in another app does, even if its preceding release was missed.
            // SAFETY: AppKit keeps the event alive throughout this callback.
            if matches!(
                unsafe { event.as_ref() }.r#type(),
                NSEventType::LeftMouseDown | NSEventType::LeftMouseUp
            ) {
                state.local_grab.set(false);
            }
            state.sync();
        });
        let global = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &outside);
        let state = tracking.clone();
        let inside = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: the event is live throughout the local callback.
            let input = unsafe { event.as_ref() };
            match input.r#type() {
                NSEventType::LeftMouseDown => state
                    .local_grab
                    .set(input.windowNumber() == state.window.windowNumber()),
                NSEventType::LeftMouseUp => state.local_grab.set(false),
                _ => {}
            }
            state.sync();
            event.as_ptr()
        });
        // SAFETY: the local handler returns its argument unchanged.
        let local = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &inside) };
        let tokens: Vec<_> = global.into_iter().chain(local).collect();
        // Keep any available monitor. If either failed, check for re-entry
        // on the main run loop without repainting a desktop-sized framebuffer
        // on every tick or turning the whole transparent window interactive.
        let fallback = (tokens.len() != 2).then(|| {
            let id = tracking.id;
            let tick = RcBlock::new(move |_: NonNull<NSTimer>| {
                let target = OVERLAYS
                    .with_borrow(|all| all.iter().filter_map(Weak::upgrade).find(|t| t.id == id));
                if let Some(target) = target {
                    target.sync();
                }
            });
            // SAFETY: the block captures only a Send viewport ID. Scheduling
            // and invalidating occur on AppKit's main thread.
            unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1. / 30., true, &tick) }
        });
        // Only the line and companion accept files. A reference owns its
        // mouse mask but must not register a pasteboard destination.
        if !reference {
            tracking.restore_surface();
            tracking.drops.attach(&tracking.view);
        }
        OVERLAYS.with_borrow_mut(|all| all.push(Rc::downgrade(&tracking)));
        Some(Self {
            tracking,
            tokens,
            fallback,
            shadow,
            behavior,
        })
    }
}

impl Drop for Monitors {
    fn drop(&mut self) {
        if let Some(timer) = &self.fallback {
            timer.invalidate();
        }
        // The registry can already be gone at thread shutdown if a photo
        // remained open when the application quit.
        let _ = OVERLAYS.try_with(|all| {
            all.borrow_mut()
                .retain(|v| !std::ptr::eq(v.as_ptr(), Rc::as_ptr(&self.tracking)))
        });
        for token in self.tokens.drain(..) {
            // SAFETY: both tokens come exclusively from NSEvent above and
            // are removed exactly once, on the thread that registered them.
            unsafe { NSEvent::removeMonitor(&token) };
        }
        if let Some(guard) = &self.tracking.screenshot {
            guard.restore(&self.tracking.window);
            self.tracking.drops.detach(&self.tracking.view);
        }
        // Only the root becomes an ordinary application window. The detached
        // pet viewport can still be on screen until winit processes its close.
        self.tracking
            .window
            .setIgnoresMouseEvents(self.tracking.id != egui::ViewportId::ROOT);
        if let Some(behavior) = self.behavior {
            self.tracking.window.setCollectionBehavior(behavior);
        }
        self.tracking.window.setHasShadow(self.shadow);
    }
}

#[derive(Default)]
pub struct Region(Option<Monitors>);

impl Region {
    pub fn update(
        &mut self,
        handle: RawWindowHandle,
        scale: f32,
        rects: &[Rect],
        ctx: &Context,
        reference: bool,
    ) -> bool {
        if self.0.is_none() {
            self.0 = Monitors::new(handle, ctx, reference);
        }
        let Some(state) = &self.0 else { return false };
        let model = &state.tracking;
        if state.fallback.is_some() {
            // The local monitor may be unavailable. Input in this viewport
            // still tells us whether the drag started here or in Finder.
            model
                .local_grab
                .set(ctx.input(|i| i.pointer.primary_down()));
        }
        {
            let mut areas = model.areas.borrow_mut();
            areas.clear();
            areas.extend(
                rects
                    .iter()
                    .map(|r| Rect::from_min_max(r.min * scale, r.max * scale)),
            );
        }
        model.sync();
        true
    }

    pub fn reset(&mut self, _: RawWindowHandle) {
        self.0 = None;
    }
}

pub(super) fn owned_window(expected: &str) -> Option<RawWindowHandle> {
    let app = objc2_app_kit::NSApplication::sharedApplication(MainThreadMarker::new()?);
    let window = app
        .windows()
        .iter()
        .find(|window| window.title().to_string() == expected)?;
    let content = window.contentView()?;
    // The viewport owns its NSView. Region::update immediately retains the
    // view and window for the monitors, both released on unmount.
    let ptr = NonNull::from(&*content).cast();
    Some(raw_window_handle::AppKitWindowHandle::new(ptr).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_hit_keeps_transparent_gaps_and_far_edges_click_through() {
        let areas = [
            Rect::from_min_max(pos2(6., 9.), pos2(17., 9.5)),
            Rect::from_min_max(pos2(18., 9.), pos2(21., 9.5)),
            Rect::from_min_max(pos2(7., 9.5), pos2(14., 10.)),
        ];
        assert!(hit(&areas, pos2(6., 9.)));
        assert!(hit(&areas, pos2(18., 9.)));
        assert!(!hit(&areas, pos2(17., 9.)));
        assert!(!hit(&areas, pos2(17.5, 9.)));
        assert!(!hit(&areas, pos2(16., 9.5)));
        assert!(!hit(&areas, pos2(8., 10.)));
        assert!(!hit(&[], pos2(8., 9.)));
    }
}
