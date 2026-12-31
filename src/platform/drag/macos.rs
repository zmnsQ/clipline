use super::{Finish, Payload};
use crate::platform::desktop::HitTest;
use block2::RcBlock;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
};
use objc2_app_kit::{
    NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession, NSDraggingSource,
    NSEvent, NSEventMask, NSEventType, NSImage, NSPasteboard, NSPasteboardWriting, NSView,
    NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, ns_string,
};
use raw_window_handle::RawWindowHandle;
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
};

fn operations(context: NSDraggingContext) -> NSDragOperation {
    if context == NSDraggingContext::OutsideApplication {
        // Some chat clients negotiate Generic even for file attachments.
        NSDragOperation::Copy | NSDragOperation::Generic
    } else {
        NSDragOperation::None
    }
}

// NSURL is still the sole item writer, preserving the system file URL and
// Finder's native handling. Legacy names are a property list on the same
// drag pasteboard, never a second item or a plain-text path. AppKit accepts
// legacy type names on NSPasteboard, while NSPasteboardItem requires UTIs.
fn add_file_list(board: &NSPasteboard, paths: &[Retained<NSString>]) {
    let legacy = ns_string!("NSFilenamesPboardType");
    let names = NSArray::from_retained_slice(paths);
    // SAFETY: supply the promised property list immediately (no owner),
    // and every member is an NSString.
    unsafe {
        board.addTypes_owner(&NSArray::from_slice(&[legacy]), None);
        board.setPropertyList_forType(&names, legacy);
    }
}

fn text_writer(text: &str) -> Retained<ProtocolObject<dyn NSPasteboardWriting>> {
    ProtocolObject::from_retained(NSString::from_str(text))
}

struct Session {
    finish: RefCell<Option<Finish>>,
    filenames: Vec<Retained<NSString>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. AppKit dispatches
    // the NSDraggingSource callbacks on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "CliplineFileDragSource"]
    #[ivars = Session]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSDraggingSource for Delegate {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn source_operation(
            &self,
            _session: &NSDraggingSession,
            context: NSDraggingContext,
        ) -> NSDragOperation {
            operations(context)
        }

        #[unsafe(method(draggingSession:willBeginAtPoint:))]
        fn will_begin(&self, session: &NSDraggingSession, _point: NSPoint) {
            if !self.ivars().filenames.is_empty() {
                add_file_list(&session.draggingPasteboard(), &self.ivars().filenames);
            }
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _session: &NSDraggingSession, _point: NSPoint, operation: NSDragOperation) {
            self.complete(operation.intersects(operations(NSDraggingContext::OutsideApplication)));
        }
    }
);

impl Delegate {
    fn new(
        mtm: MainThreadMarker,
        done: Finish,
        filenames: Vec<Retained<NSString>>,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Session {
            finish: RefCell::new(Some(done)),
            filenames,
        });
        // SAFETY: NSObject's designated initializer, called once after allocation.
        unsafe { msg_send![super(this), init] }
    }

    fn complete(&self, accepted: bool) {
        if let Some(done) = self.ivars().finish.take() {
            HitTest::outgoing_drag(false);
            done.finish(accepted);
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
            .is_some_and(|source| source.ivars().finish.borrow().is_none())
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

    pub(super) fn start_payload(
        &mut self,
        handle: RawWindowHandle,
        secondary: bool,
        payload: Payload<'_>,
        done: Finish,
    ) -> Result<(), String> {
        let mtm = MainThreadMarker::new().ok_or("请在主线程启动拖放")?;
        let RawWindowHandle::AppKit(handle) = handle else {
            return Err("找不到拖放窗口".into());
        };
        if self.active.is_some() {
            return Err("上一次拖放尚未结束".into());
        }
        // SAFETY: eframe supplies a live AppKit NSView on the main thread.
        let root = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let root_window = root.window().ok_or("找不到拖放窗口")?;
        let event = self.event.take().ok_or("请按住鼠标左键拖出")?;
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
        let point = view.convertPoint_fromView(event.locationInWindow(), None);
        let mut items = Vec::new();
        let mut filenames = Vec::new();
        let mut add = |writer: Retained<ProtocolObject<dyn NSPasteboardWriting>>,
                       icon: Retained<NSImage>| {
            let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), &writer);
            let offset = items.len().min(4) as f64 * 3.;
            let frame = NSRect::new(
                NSPoint::new(point.x - 24. + offset, point.y - 24. + offset),
                NSSize::new(48., 48.),
            );
            // SAFETY: NSImage contents; coordinates are in the source view.
            unsafe { item.setDraggingFrame_contents(frame, Some(&icon)) };
            items.push(item);
        };
        let mut file = |path: &std::path::Path| -> Result<(), String> {
            let url =
                crate::platform::clipboard::macos::file_url(path).ok_or("无法创建文件链接")?;
            let filename = url.path().ok_or("文件路径无效")?;
            let icon = NSWorkspace::sharedWorkspace().iconForFile(&filename);
            filenames.push(filename);
            add(
                ProtocolObject::<dyn NSPasteboardWriting>::from_retained(url),
                icon,
            );
            Ok(())
        };
        match payload {
            Payload::File(path) => file(path)?,
            Payload::Files(paths) => {
                for path in paths {
                    file(path)?;
                }
            }
            Payload::Text(text) => {
                let icon = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    ns_string!("doc.text"),
                    Some(ns_string!("文本")),
                )
                .ok_or("无法创建文本拖放图标")?;
                add(text_writer(text), icon);
            }
        }
        let delegate = Delegate::new(mtm, done, filenames);
        // Let the real destination below the desktop overlay receive the
        // very first drag update, even inside AppKit's nested tracking loop.
        HitTest::outgoing_drag(true);
        let _session = view.beginDraggingSessionWithItems_event_source(
            &NSArray::from_retained_slice(&items),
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

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::rc::autoreleasepool;
    use objc2_foundation::NSURL;

    #[test]
    fn chat_clients_can_negotiate_generic_without_offering_move_or_delete() {
        let mask = operations(NSDraggingContext::OutsideApplication);
        assert!(mask.contains(NSDragOperation::Copy | NSDragOperation::Generic));
        assert!(!mask.intersects(NSDragOperation::Move | NSDragOperation::Delete));
        assert_eq!(
            operations(NSDraggingContext::WithinApplication),
            NSDragOperation::None
        );
    }

    #[test]
    fn even_url_like_text_is_inserted_as_a_string() {
        autoreleasepool(|_| {
            let text = "  https://example.com/文章?q=20%25\n🌈  ";
            let board = NSPasteboard::pasteboardWithUniqueName();
            board.clearContents();
            assert!(board.writeObjects(&NSArray::from_retained_slice(&[text_writer(text)])));
            assert_eq!(
                board
                    .stringForType(ns_string!("public.utf8-plain-text"))
                    .unwrap()
                    .to_string(),
                text
            );
            let types = board.types().unwrap();
            assert!(!types.containsObject(ns_string!("public.file-url")));
            assert!(!types.containsObject(ns_string!("NSFilenamesPboardType")));
            board.clearContents();
        });
    }

    #[test]
    fn one_file_supports_both_finder_and_legacy_chat_clients() {
        autoreleasepool(|_| {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("项目 进度 #1%.pdf");
            std::fs::write(&path, b"%PDF").unwrap();
            let url = crate::platform::clipboard::macos::file_url(&path).unwrap();
            let filename = url.path().unwrap();
            let writer = ProtocolObject::<dyn NSPasteboardWriting>::from_retained(url);
            // Never touch NSPasteboard.generalPasteboard in a drag or a test.
            let board = NSPasteboard::pasteboardWithUniqueName();
            board.clearContents();
            assert!(board.writeObjects(&NSArray::from_retained_slice(&[writer])));
            add_file_list(&board, std::slice::from_ref(&filename));

            let items = board.pasteboardItems().unwrap();
            assert_eq!(items.count(), 1);
            let raw = items
                .firstObject()
                .unwrap()
                .stringForType(ns_string!("public.file-url"))
                .unwrap();
            assert_eq!(
                NSURL::URLWithString(&raw).unwrap().to_file_path(),
                Some(path)
            );
            let legacy = board
                .propertyListForType(ns_string!("NSFilenamesPboardType"))
                .unwrap();
            let files = legacy.downcast_ref::<NSArray>().unwrap();
            assert_eq!(files.count(), 1);
            let name = files.firstObject().unwrap();
            assert_eq!(name.downcast_ref::<NSString>(), Some(&*filename));
            board.clearContents();
        })
    }
}
