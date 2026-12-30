use super::*;
use block2::RcBlock;
use egui::{pos2, vec2};
use objc2::{MainThreadMarker, Message, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventType, NSScreen, NSView, NSWindow};
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::{Rc, Weak},
};

#[path = "drop_images.rs"]
mod drops;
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
    let visible = screen.visibleFrame();
    // Cocoa has a bottom-left origin. winit's origin is the top-left of
    // the primary screen, even when the current screen has another scale.
    let primary = NSScreen::screens(MainThreadMarker::new()?)
        .firstObject()?
        .frame();
    let top = primary.origin.y + primary.size.height - visible.origin.y - visible.size.height;
    Some(Rect::from_min_size(
        pos2(visible.origin.x as f32, top as f32),
        vec2(visible.size.width as f32, visible.size.height as f32),
    ))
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
    view: Retained<NSView>,
    window: Retained<NSWindow>,
    areas: RefCell<Vec<Rect>>,
    local_grab: Cell<bool>,
    outgoing: Cell<bool>,
    monitored: Cell<bool>,
    drops: drops::Target,
}

thread_local! {
    // Suppress both desktop surfaces during a drag out to another app.
    static OVERLAYS: RefCell<Vec<Weak<Tracking>>> = const { RefCell::new(Vec::new()) };
}

impl HitTest {
    pub(crate) fn outgoing_drag(active: bool) {
        for tracking in
            OVERLAYS.with_borrow(|all| all.iter().filter_map(Weak::upgrade).collect::<Vec<_>>())
        {
            tracking.local_grab.set(false);
            tracking.outgoing.set(active);
            tracking.sync();
        }
    }
}

impl Tracking {
    fn sync(&self) {
        // Only a press that began here (e.g. repositioning the pet) owns
        // the pointer. Finder drags use the same hit areas as ordinary clicks.
        if self.local_grab.get() && NSEvent::pressedMouseButtons() & 1 == 0 {
            self.local_grab.set(false);
        }
        let ignore = if self.outgoing.get() {
            true
        } else if self.local_grab.get() || !self.monitored.get() {
            false
        } else {
            let p = mouse(&self.view, &self.window);
            let bounds = self.view.bounds();
            let inside = p.x >= 0.
                && p.y >= 0.
                && p.x < bounds.size.width as f32
                && p.y < bounds.size.height as f32;
            inside && !self.areas.borrow().iter().any(|area| area.contains(p))
        };
        if self.window.ignoresMouseEvents() != ignore {
            self.window.setIgnoresMouseEvents(ignore);
        }
    }
}

// Both monitors run on the main thread. Neither schedules a GUI repaint.
// The global monitor re-enables event dispatch on crossing into a card.
struct Monitors {
    tracking: Rc<Tracking>,
    tokens: Vec<Retained<AnyObject>>,
    shadow: bool,
}

impl Monitors {
    fn new(handle: RawWindowHandle, ctx: &Context) -> Option<Self> {
        let view = view(handle)?;
        let window = view.window()?;
        let shadow = window.hasShadow();
        window.setHasShadow(false);
        let tracking = Rc::new(Tracking {
            view,
            window,
            areas: RefCell::default(),
            local_grab: Cell::new(false),
            outgoing: Cell::new(false),
            monitored: Cell::new(false),
            drops: drops::Target::new(ctx),
        });
        let mask = NSEventMask::MouseMoved
            | NSEventMask::LeftMouseDown
            | NSEventMask::LeftMouseDragged
            | NSEventMask::LeftMouseUp;
        let state = tracking.clone();
        let outside = RcBlock::new(move |_: NonNull<NSEvent>| {
            state.local_grab.set(false);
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
        // If either monitor was unavailable, do not leave the window in a
        // state where it can ignore events but never receive re-entry.
        let tokens = match (global, local) {
            (Some(global), Some(local)) => {
                tracking.monitored.set(true);
                vec![global, local]
            }
            (global, local) => {
                for token in global.into_iter().chain(local) {
                    // SAFETY: the sole token came from NSEvent above.
                    unsafe { NSEvent::removeMonitor(&token) };
                }
                Vec::new()
            }
        };
        // Receiving a drop does not require global mouse monitoring.
        tracking.drops.attach(&tracking.view);
        OVERLAYS.with_borrow_mut(|all| all.push(Rc::downgrade(&tracking)));
        Some(Self {
            tracking,
            tokens,
            shadow,
        })
    }
}

impl Drop for Monitors {
    fn drop(&mut self) {
        OVERLAYS.with_borrow_mut(|all| {
            all.retain(|v| !std::ptr::eq(v.as_ptr(), Rc::as_ptr(&self.tracking)))
        });
        for token in self.tokens.drain(..) {
            // SAFETY: both tokens come exclusively from NSEvent above and
            // are removed exactly once, on the thread that registered them.
            unsafe { NSEvent::removeMonitor(&token) };
        }
        self.tracking.drops.detach(&self.tracking.view);
        self.tracking.window.setIgnoresMouseEvents(false);
        self.tracking.window.setHasShadow(self.shadow);
    }
}

#[derive(Default)]
pub struct Region(Option<Monitors>);

impl Region {
    pub fn update(&mut self, handle: RawWindowHandle, scale: f32, rects: &[Rect], ctx: &Context) {
        if self.0.is_none() {
            self.0 = Monitors::new(handle, ctx);
        }
        let Some(state) = &self.0 else { return };
        // Never disable all mouse events without a working re-entry monitor.
        if state.tokens.len() != 2 {
            return;
        }
        let model = &state.tracking;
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
    }

    pub fn reset(&mut self, _: RawWindowHandle) {
        self.0 = None;
    }
}

pub(super) fn companion() -> Option<RawWindowHandle> {
    let app = objc2_app_kit::NSApplication::sharedApplication(MainThreadMarker::new()?);
    let window = app
        .windows()
        .iter()
        .find(|window| window.title().to_string() == PET_TITLE)?;
    let content = window.contentView()?;
    // The viewport owns its NSView. Region::update immediately retains the
    // view and window for the monitors, both released on unmount.
    let ptr = NonNull::from(&*content).cast();
    Some(raw_window_handle::AppKitWindowHandle::new(ptr).into())
}
