use super::Finish;
use crate::platform::desktop::HitTest;
use block2::RcBlock;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
};
use objc2_app_kit::{
    NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession, NSDraggingSource,
    NSEvent, NSEventMask, NSEventType, NSView, NSWorkspace,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize};
use raw_window_handle::RawWindowHandle;
use std::{
    cell::{Cell, RefCell},
    path::Path,
    ptr::NonNull,
    rc::Rc,
};

define_class!(
    // SAFETY: NSObject has no subclassing requirements. AppKit dispatches
    // the NSDraggingSource callbacks on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "CliplineFileDragSource"]
    #[ivars = RefCell<Option<Finish>>]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSDraggingSource for Delegate {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn source_operation(
            &self, _session: &NSDraggingSession, context: NSDraggingContext,
        ) -> NSDragOperation {
            if context == NSDraggingContext::OutsideApplication {
                NSDragOperation::Copy
            } else {
                NSDragOperation::None
            }
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(
            &self, _session: &NSDraggingSession, _point: NSPoint, operation: NSDragOperation,
        ) {
            self.complete(operation.contains(NSDragOperation::Copy));
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, done: Finish) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(Some(done)));
        // SAFETY: NSObject's designated initializer, called once after allocation.
        unsafe { msg_send![super(this), init] }
    }

    fn complete(&self, copied: bool) {
        if let Some(done) = self.ivars().take() {
            HitTest::outgoing_drag(false);
            done.finish(copied);
        }
    }
}

#[derive(Default)]
pub struct Source {
    monitor: Option<Retained<AnyObject>>,
    event: Rc<Cell<Option<Retained<NSEvent>>>>,
    active: Option<Retained<Delegate>>,
}

impl Source {
    pub fn prepare(&mut self, _handle: RawWindowHandle) {
        if self
            .active
            .as_ref()
            .is_some_and(|source| source.ivars().borrow().is_none())
        {
            self.active = None;
        }
        if self.monitor.is_some() || MainThreadMarker::new().is_none() {
            return;
        }

        // By the time egui crosses the drag threshold, NSApp.currentEvent
        // may be a redraw. Keep the real pointer event until mouse-up.
        let last = self.event.clone();
        let block = RcBlock::new(move |ptr: NonNull<NSEvent>| {
            // SAFETY: AppKit passes a live event for the duration of this call.
            let event = unsafe { ptr.as_ref() };
            last.set((event.r#type() != NSEventType::LeftMouseUp).then(|| event.retain()));
            ptr.as_ptr()
        });
        let mask =
            NSEventMask::LeftMouseDown | NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp;
        // SAFETY: the main-thread local monitor returns the original event unchanged.
        self.monitor =
            unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) };
    }

    pub fn pressed(&self) -> bool {
        NSEvent::pressedMouseButtons() & 1 != 0
    }

    pub fn start(
        &mut self,
        handle: RawWindowHandle,
        secondary: bool,
        path: &Path,
        done: Finish,
    ) -> Result<(), String> {
        let mtm = MainThreadMarker::new().ok_or("请在主窗口拖出文件")?;
        let RawWindowHandle::AppKit(handle) = handle else {
            return Err("找不到拖放窗口".into());
        };
        if self.active.is_some() {
            return Err("上一次拖放尚未结束".into());
        }
        // SAFETY: eframe supplies a live AppKit NSView on the main thread.
        let root = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let root_window = root.window().ok_or("找不到拖放窗口")?;
        let event = self.event.take().ok_or("请按住鼠标左键拖出文件")?;
        let window = event.window(mtm).ok_or("找不到拖放窗口")?;
        let from_root = window.windowNumber() == root_window.windowNumber();
        if from_root == secondary || !self.pressed() {
            return Err("拖放已取消".into());
        }
        // The recorded local mouse event identifies the actual sender even
        // when the pointer has already crossed into another application.
        let view = if secondary {
            window.contentView().ok_or("找不到拖放窗口")?
        } else {
            root.retain()
        };
        let url = crate::platform::clipboard::macos::file_url(path).ok_or("无法创建文件链接")?;
        let filename = url.path().ok_or("文件路径无效")?;
        let icon = NSWorkspace::sharedWorkspace().iconForFile(&filename);
        let item = NSDraggingItem::initWithPasteboardWriter(
            NSDraggingItem::alloc(),
            ProtocolObject::from_ref(&*url),
        );
        let point = view.convertPoint_fromView(event.locationInWindow(), None);
        let frame = NSRect::new(
            NSPoint::new(point.x - 24., point.y - 24.),
            NSSize::new(48., 48.),
        );
        // SAFETY: contents is an NSImage and the frame uses view coordinates.
        unsafe { item.setDraggingFrame_contents(frame, Some(&icon)) };
        let delegate = Delegate::new(mtm, done);
        // Let the real destination below the desktop overlay receive the
        // very first drag update, even inside AppKit's nested tracking loop.
        HitTest::outgoing_drag(true);
        let _session = view.beginDraggingSessionWithItems_event_source(
            &NSArray::from_slice(&[&*item]),
            &event,
            ProtocolObject::from_ref(&*delegate),
        );
        self.active = Some(delegate);
        Ok(())
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if let Some(token) = self.monitor.take() {
            // SAFETY: this is the monitor registered above, removed only once.
            unsafe { NSEvent::removeMonitor(&token) };
        }
        if let Some(source) = self.active.take() {
            source.complete(false);
        }
    }
}
