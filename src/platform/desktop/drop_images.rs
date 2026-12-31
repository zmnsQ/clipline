//! winit registers the NSWindow for legacy filenames. Register its content
//! view for modern drops while it is a desktop surface. AppKit chooses one
//! destination per drop (view before window), so a screenshot advertised as a
//! file URL, PNG and TIFF still creates just one card.
use super::{OVERLAYS, Tracking};
use block2::RcBlock;
use egui::{Context, DroppedFile, ViewportId};
use objc2::{
    ClassType, Message, ffi,
    rc::Retained,
    runtime::{AnyProtocol, Bool, Imp, ProtocolObject, Sel},
    sel,
};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSDragOperation, NSDraggingInfo,
    NSFilePromiseReceiver, NSPasteboard, NSPasteboardItem, NSView,
};
use objc2_foundation::{
    NSArray, NSData, NSDictionary, NSError, NSOperationQueue, NSString, NSURL, ns_string,
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    ptr::NonNull,
    rc::{Rc, Weak},
    sync::{Arc, Mutex},
};

const MAX_BYTES: usize = 128 * 1024 * 1024;
const MAX_FILES: usize = 200;

fn images() -> [&'static NSString; 4] {
    [
        ns_string!("public.png"),
        ns_string!("public.jpeg"),
        ns_string!("public.tiff"),
        ns_string!("public.heic"),
    ]
}

fn drop_types() -> Retained<NSArray<NSString>> {
    let mut types = NSFilePromiseReceiver::readableDraggedTypes().to_vec();
    types.push(ns_string!("public.file-url").retain());
    types.extend(images().map(Message::retain));
    NSArray::from_retained_slice(&types)
}

/// Only inspect advertised types until the user actually releases the drag.
pub(crate) fn offered(board: &NSPasteboard) -> bool {
    // SAFETY: the legacy type used by winit is an immutable AppKit constant.
    #[allow(deprecated)]
    let legacy = unsafe { objc2_app_kit::NSFilenamesPboardType };
    board.availableTypeFromArray(&drop_types()).is_some()
        || board
            .availableTypeFromArray(&NSArray::from_slice(&[legacy]))
            .is_some()
}

#[derive(Clone)]
struct Inbox {
    ctx: Context,
    pending: Arc<Mutex<Vec<DroppedFile>>>,
}

impl Inbox {
    fn send(&self, mut items: Vec<DroppedFile>) -> bool {
        if items.is_empty() {
            return false;
        }
        let Ok(mut pending) = self.pending.lock() else {
            return false;
        };
        if pending.len() + items.len() > MAX_FILES
            || pending
                .iter()
                .chain(&items)
                .filter_map(|f| f.bytes.as_ref())
                .map(|b| b.len())
                .sum::<usize>()
                > MAX_BYTES
        {
            return false;
        }
        pending.append(&mut items);
        drop(pending);
        self.ctx.request_repaint_of(ViewportId::ROOT);
        true
    }
}

pub(super) struct Target {
    id: ViewportId,
    inbox: Inbox,
    // A synchronous Finder drop belongs to THIS viewport, not whichever
    // viewport happens to drain the shared promise queue first.
    direct: RefCell<Option<(egui::Pos2, Vec<DroppedFile>)>>,
    attached: Cell<bool>,
    hovering: Cell<bool>,
}

impl Target {
    pub(super) fn new(ctx: &Context) -> Self {
        // A promised screenshot can finish after the pet has changed layers.
        // Both surfaces share the same delivery queue, drained exactly once.
        let pending = ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Arc<Mutex<Vec<DroppedFile>>>>(egui::Id::new(
                "mac-desktop-drops",
            ))
            .clone()
        });
        Self {
            id: ctx.viewport_id(),
            inbox: Inbox {
                ctx: ctx.clone(),
                pending,
            },
            direct: RefCell::new(None),
            attached: Cell::new(false),
            hovering: Cell::new(false),
        }
    }

    pub(super) fn attach(&self, view: &NSView) {
        if view.registeredDraggedTypes().is_empty() && install(view) {
            view.registerForDraggedTypes(&drop_types());
            self.attached.set(true);
        }
    }

    pub(super) fn detach(&self, view: &NSView) {
        if self.attached.replace(false) {
            view.unregisterDraggedTypes();
        }
    }

    fn hover(&self, over: bool) {
        if self.hovering.replace(over) != over {
            self.inbox.ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
}

fn tracking(find: impl Fn(&Tracking) -> bool) -> Option<Rc<Tracking>> {
    OVERLAYS.with_borrow(|all| {
        all.iter()
            .filter_map(Weak::upgrade)
            .find(|t| t.drops.attached.get() && find(t))
    })
}

pub(super) fn incoming(ctx: &Context) -> Option<(bool, Vec<DroppedFile>)> {
    let id = ctx.viewport_id();
    let target = tracking(|t| t.drops.id == id)?;
    let hover = target.drops.hovering.get();
    if let Some((point, files)) = target.drops.direct.borrow_mut().take() {
        let at = point / ctx.zoom_factor();
        ctx.data_mut(|d| d.insert_temp(super::super::release_id(id), at));
        return Some((hover, files));
    }
    let files = std::mem::take(&mut *target.drops.inbox.pending.lock().ok()?);
    (hover || !files.is_empty()).then_some((hover, files))
}

type Info = ProtocolObject<dyn NSDraggingInfo>;

extern "C-unwind" fn enter(view: &NSView, _: Sel, sender: &Info) -> NSDragOperation {
    if let Some(target) = tracking(|t| std::ptr::eq(&*t.view, view)) {
        let accept = !target.outgoing.get()
            && !target.window.ignoresMouseEvents()
            && sender
                .draggingSourceOperationMask()
                .contains(NSDragOperation::Copy);
        target.drops.hover(accept);
        if accept {
            return NSDragOperation::Copy;
        }
    }
    NSDragOperation::None
}

extern "C-unwind" fn exit(view: &NSView, _: Sel, _: Option<&Info>) {
    if let Some(target) = tracking(|t| std::ptr::eq(&*t.view, view)) {
        target.drops.hover(false);
    }
}

extern "C-unwind" fn prepare(view: &NSView, _: Sel, _: &Info) -> Bool {
    Bool::new(
        tracking(|t| std::ptr::eq(&*t.view, view))
            .is_some_and(|target| !target.outgoing.get() && target.drops.hovering.get()),
    )
}

extern "C-unwind" fn perform(view: &NSView, _: Sel, sender: &Info) -> Bool {
    let Some(target) = tracking(|t| std::ptr::eq(&*t.view, view)) else {
        return Bool::NO;
    };
    target.drops.hover(false);
    // Snapshot the release before image decoding: after a large HEIC
    // conversion the pointer may have moved onto another action already.
    let point = super::mouse(view, &target.window);
    Bool::new(!target.outgoing.get() && receive(&sender.draggingPasteboard(), &target.drops, point))
}

fn install(view: &NSView) -> bool {
    let class = view.class();
    if class.name() != c"WinitView" {
        return false;
    }
    let Some(protocol) = AnyProtocol::get(c"NSDraggingDestination") else {
        return false;
    };
    type Enter = extern "C-unwind" fn(&NSView, Sel, &Info) -> NSDragOperation;
    type Exit = extern "C-unwind" fn(&NSView, Sel, Option<&Info>);
    type Perform = extern "C-unwind" fn(&NSView, Sel, &Info) -> Bool;
    // SAFETY: NSView conforms to NSDraggingDestination. Copy AppKit's method
    // encodings and provide the exact protocol ABI on both Mac architectures.
    // Only *add* selectors on the winit class, never replace existing methods,
    // change the class of an instance or replace a window's delegate.
    unsafe {
        let entered = std::mem::transmute::<Enter, Imp>(enter);
        let exited = std::mem::transmute::<Exit, Imp>(exit);
        let prepared = std::mem::transmute::<Perform, Imp>(prepare);
        let performed = std::mem::transmute::<Perform, Imp>(perform);
        for (sel, imp) in [
            (sel!(draggingEntered:), entered),
            (sel!(draggingUpdated:), entered),
            (sel!(draggingExited:), exited),
            (sel!(draggingEnded:), exited),
            (sel!(prepareForDragOperation:), prepared),
            (sel!(performDragOperation:), performed),
        ] {
            if class
                .instance_method(sel)
                .is_some_and(|m| std::ptr::fn_addr_eq(m.implementation(), imp))
            {
                continue;
            }
            let desc = ffi::protocol_getMethodDescription(protocol, sel, Bool::NO, Bool::YES);
            if desc.types.is_null()
                || !ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), sel, imp, desc.types)
                    .as_bool()
            {
                return false;
            }
        }
    }
    true
}

fn receive(board: &NSPasteboard, target: &Target, point: egui::Pos2) -> bool {
    let inbox = &target.inbox;
    // A provider may offer both a promised original and a low-resolution
    // raster. Prefer the promised image when there is no actual URL.
    let promised = board
        .availableTypeFromArray(&NSFilePromiseReceiver::readableDraggedTypes())
        .is_some();
    let has_url = board
        .availableTypeFromArray(&NSArray::from_slice(&[ns_string!("public.file-url")]))
        .is_some();
    if promised && !has_url && receive_promise(board, inbox) {
        return true;
    }
    let mut files = Vec::new();
    let mut remaining = MAX_BYTES;
    if let Some(items) = board.pasteboardItems() {
        if items.count() > MAX_FILES {
            return false;
        }
        for item in items.iter() {
            if let Some(file) = read_item(&item, remaining) {
                remaining -= file.bytes.as_ref().map_or(0, |b| b.len());
                files.push(file);
            }
        }
    }
    if files.is_empty() {
        promised && has_url && receive_promise(board, inbox)
    } else {
        let mut direct = target.direct.borrow_mut();
        if direct.is_some() {
            return false;
        }
        *direct = Some((point, files));
        inbox.ctx.request_repaint_of(ViewportId::ROOT);
        true
    }
}

fn read_item(item: &NSPasteboardItem, remaining: usize) -> Option<DroppedFile> {
    // Read an actual file before an alternate image representation (e.g.
    // Finder's thumbnail). Never use NSDraggingInfo.draggedImage, which is
    // only the graphic following the cursor.
    let path = item
        .stringForType(ns_string!("public.file-url"))
        .and_then(|s| NSURL::URLWithString(&s))
        .filter(|url| url.isFileURL())
        .and_then(|url| url.to_file_path());
    if remaining > 0 && path.as_deref().is_none_or(image_path) {
        if let Some(mut file) = path.as_deref().and_then(|path| read_image(path, remaining)) {
            // Retain the original URL for explicit path-based actions. The
            // native screenshot URL may vanish; keep its byte snapshot too.
            file.path = path.clone();
            return Some(file);
        }
        for kind in images() {
            if let Some(data) = item.dataForType(kind)
                && let Some(file) = image_data(&data, remaining, None)
            {
                return Some(file);
            }
        }
    }
    path.filter(|path| path.exists()).map(|path| DroppedFile {
        path: Some(path),
        ..Default::default()
    })
}

fn image_path(path: &Path) -> bool {
    // Some screenshot providers omit the suffix from their staging URL.
    // Extensionless documents still have to pass the image signature check.
    path.extension().is_none_or(|ext| {
        ["png", "jpg", "jpeg", "jfif", "tif", "tiff", "heic"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
    })
}

fn read_image(path: &Path, budget: usize) -> Option<DroppedFile> {
    let info = path.metadata().ok()?;
    if !info.is_file() || info.len() > budget as u64 {
        return None;
    }
    // A screenshot URL may stop existing as soon as performDragOperation:
    // returns. Own its bytes now, while the source is granting access.
    let data = NSData::dataWithContentsOfURL(&*NSURL::from_file_path(path)?)?;
    image_data(&data, budget, path.file_name()?.to_str())
}

fn image_data(data: &NSData, budget: usize, name: Option<&str>) -> Option<DroppedFile> {
    if data.is_empty() || data.len() > budget {
        return None;
    }
    // SAFETY: only read this immutable pasteboard/file data while retained.
    let bytes = unsafe { data.as_bytes_unchecked() };
    let encoded;
    let (bytes, mime, suffix) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        (bytes, "image/png", "png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        (bytes, "image/jpeg", "jpg")
    } else {
        let tiff = bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*");
        let heic = bytes.get(4..8) == Some(b"ftyp");
        if !tiff && !heic {
            return None;
        }
        let bitmap = NSBitmapImageRep::imageRepWithData(data)?;
        let pixels = bitmap.pixelsWide().checked_mul(bitmap.pixelsHigh())?;
        if !(1..=50_000_000).contains(&pixels) {
            return None;
        }
        // SAFETY: an empty dictionary has no ill-typed image properties.
        encoded = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &NSDictionary::new(),
            )
        }?;
        if encoded.len() > budget {
            return None;
        }
        // SAFETY: hold the immutable PNG representation through the copy.
        (unsafe { encoded.as_bytes_unchecked() }, "image/png", "png")
    };
    let mut name = PathBuf::from(name.unwrap_or("Screenshot"));
    name.set_extension(suffix);
    Some(DroppedFile {
        bytes: Some(Arc::from(bytes)),
        mime: mime.into(),
        name: name.to_string_lossy().into_owned(),
        ..Default::default()
    })
}

fn receive_promise(board: &NSPasteboard, inbox: &Inbox) -> bool {
    // SAFETY: NSFilePromiseReceiver implements NSPasteboardReading.
    let classes = NSArray::from_slice(&[NSFilePromiseReceiver::class()]);
    let Some(objects) = (unsafe { board.readObjectsForClasses_options(&classes, None) }) else {
        return false;
    };
    let Ok(dir) = tempfile::tempdir().map(Arc::new) else {
        return false;
    };
    let Some(url) = NSURL::from_directory_path(dir.path()) else {
        return false;
    };
    let queue = NSOperationQueue::new();
    queue.setMaxConcurrentOperationCount(1);
    let mut accepted = false;
    for obj in objects.iter().take(MAX_FILES) {
        let Ok(receiver) = obj.downcast::<NSFilePromiseReceiver>() else {
            continue;
        };
        if !receiver
            .fileTypes()
            .iter()
            .any(|s| images().contains(&&*s) || &*s == ns_string!("public.image"))
        {
            continue;
        }
        let dir = dir.clone();
        let inbox = inbox.clone();
        let block = RcBlock::new(move |url: NonNull<NSURL>, error: *mut NSError| {
            if !error.is_null() {
                return;
            }
            // SAFETY: the URL is live and coordinated during this callback.
            let url = unsafe { url.as_ref() };
            if url.isFileURL()
                && let Some(path) = url.to_file_path().and_then(|p| p.canonicalize().ok())
                && path
                    .parent()
                    .is_some_and(|p| dir.path().canonicalize().is_ok_and(|d| p == d))
                && let Some(image) = read_image(&path, MAX_BYTES)
            {
                inbox.send(vec![image]);
            }
        });
        // SAFETY: the reader captures only thread-safe data, the private
        // temporary directory outlives every invocation, and options is empty.
        unsafe {
            receiver.receivePromisedFilesAtDestination_options_operationQueue_reader(
                &url,
                &NSDictionary::new(),
                &queue,
                &block,
            )
        };
        accepted = true;
    }
    accepted
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = include_bytes!("../../../assets/logo.png");

    fn url_item(path: &Path) -> Retained<NSPasteboardItem> {
        let item = NSPasteboardItem::new();
        let url = url::Url::from_file_path(path).unwrap().to_string();
        assert!(item.setString_forType(&NSString::from_str(&url), ns_string!("public.file-url")));
        item
    }

    #[test]
    fn image_url_survives_disappearing_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("截屏 12.58.png");
        std::fs::write(&path, PNG).unwrap();
        let file = read_item(&url_item(&path), MAX_BYTES).unwrap();
        assert_eq!(file.path.as_ref(), Some(&path));
        std::fs::remove_file(&path).unwrap();
        assert!(!file.path.as_deref().unwrap().exists());
        assert_eq!(file.name, "截屏 12.58.png");
        assert_eq!(file.bytes.as_deref(), Some(PNG));
    }

    #[test]
    fn file_with_an_icon_remains_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("文档.pdf");
        std::fs::write(&path, b"%PDF-").unwrap();
        let item = url_item(&path);
        assert!(item.setData_forType(&NSData::with_bytes(PNG), ns_string!("public.png")));
        let file = read_item(&item, MAX_BYTES).unwrap();
        assert_eq!(file.path.as_ref(), Some(&path));
        assert!(file.bytes.is_none());
    }

    #[test]
    fn pathless_tiff_is_a_full_resolution_png_and_obeys_the_budget() {
        let bitmap = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(PNG)).unwrap();
        // SAFETY: no custom image properties.
        let tiff = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::TIFF,
                &NSDictionary::new(),
            )
        }
        .unwrap();
        let item = NSPasteboardItem::new();
        assert!(item.setData_forType(&tiff, ns_string!("public.tiff")));
        assert!(read_item(&item, 100).is_none());
        let file = read_item(&item, MAX_BYTES).unwrap();
        assert_eq!(file.name, "Screenshot.png");
        let image = image::load_from_memory(file.bytes.as_deref().unwrap()).unwrap();
        assert_eq!(image.width(), bitmap.pixelsWide() as u32);
        assert_eq!(image.height(), bitmap.pixelsHigh() as u32);
    }
}
