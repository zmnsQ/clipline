//! AppKit owns both the Dock reopen event and the status item. Keep winit's
//! application delegate intact: its event loop checks the delegate's identity.
use super::{Action, Event, Output, State};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, ffi, msg_send,
    rc::Retained,
    runtime::{AnyObject, AnyProtocol, Bool, Imp, Sel},
    sel,
};
use objc2_app_kit::{
    NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSImage, NSMenu, NSMenuItem,
    NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString, ns_string};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

thread_local! {
    // The Objective-C method stays registered for the process lifetime, while
    // the event sink must expire with the application's actual menu target.
    static REOPEN: RefCell<Weak<Output>> = const { RefCell::new(Weak::new()) };
}

fn dispatch(app: &NSApplication, output: &Output, action: Action) {
    if matches!(
        action,
        Action::Show | Action::Capture | Action::Summon | Action::Desktop | Action::Recover
    ) && app.isHidden()
    {
        app.unhide(None);
    }
    if matches!(action, Action::Summon | Action::Recover) {
        // A fully transparent or minimized root may receive no egui frames.
        // Restore it here, before asking the event loop to process the menu.
        crate::platform::desktop::wake_desktop();
    }
    output.send(Event::Menu(action));
}

type Reopen = extern "C-unwind" fn(&AnyObject, Sel, &NSApplication, Bool) -> Bool;

extern "C-unwind" fn reopen(_: &AnyObject, _: Sel, app: &NSApplication, _: Bool) -> Bool {
    let Some(output) = REOPEN.with_borrow(Weak::upgrade) else {
        return Bool::YES;
    };
    // A transparent strip or reference image counts as a visible window, so
    // always request the library. Suppress AppKit's default window choice.
    dispatch(app, &output, Action::Show);
    Bool::NO
}

fn install_reopen(app: &NSApplication) -> bool {
    let Some(delegate) = app.delegate() else {
        return false;
    };
    let object: &AnyObject = (*delegate).as_ref();
    let class = object.class();
    let selector = sel!(applicationShouldHandleReopen:hasVisibleWindows:);
    // SAFETY: The erased method pointer has the exact NSApplicationDelegate
    // signature. objc2's Bool handles the distinct Intel and ARM BOOL ABIs.
    let imp = unsafe { std::mem::transmute::<Reopen, Imp>(reopen) };
    if let Some(method) = class.instance_method(selector) {
        return std::ptr::fn_addr_eq(method.implementation(), imp);
    }
    let Some(protocol) = AnyProtocol::get(c"NSApplicationDelegate") else {
        return false;
    };
    // SAFETY: Read the optional instance method encoding directly from AppKit.
    // Only add this missing selector on the live winit delegate class.
    let added = unsafe {
        let desc = ffi::protocol_getMethodDescription(protocol, selector, Bool::NO, Bool::YES);
        class.name() == c"WinitApplicationDelegate"
            && !desc.types.is_null()
            && ffi::class_addMethod(
                std::ptr::from_ref(class).cast_mut(),
                selector,
                imp,
                desc.types,
            )
            .as_bool()
    };
    if added {
        // Invalidate any cached respondsToSelector: results. The same retained
        // delegate handles launch, termination and every subsequent event.
        app.setDelegate(None);
        app.setDelegate(Some(&delegate));
    }
    added
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. AppKit invokes menu
    // actions on the main thread and passes the originating NSMenuItem.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "CliplineStatusTarget"]
    #[ivars = Rc<Output>]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(cliplineMenuAction:))]
        fn activate(&self, item: &NSMenuItem) {
            if let Some(&action) = Action::ALL.get(item.tag() as usize) {
                let app = NSApplication::sharedApplication(MainThreadMarker::from(self));
                dispatch(&app, self.ivars(), action);
            }
        }
    }
);

pub(super) struct Status {
    item: Retained<NSStatusItem>,
    entries: Vec<(Action, Retained<NSMenuItem>)>,
    // NSMenuItem.target is a weak property.
    target: Retained<Target>,
    started: bool,
}

impl Status {
    pub(super) fn new(output: Output) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let target = Target::alloc(mtm).set_ivars(Rc::new(output));
        // SAFETY: Initialize our allocated NSObject subclass exactly once.
        let target: Retained<Target> = unsafe { msg_send![super(target), init] };
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let mut entries = Vec::with_capacity(Action::ALL.len());
        for (index, action) in Action::ALL.into_iter().enumerate() {
            if action.separator_before() {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            // SAFETY: Each action targets the selector implemented above.
            // The retained target outlives all the item's menu interactions.
            let entry = unsafe {
                let entry = NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(action.label()),
                    Some(sel!(cliplineMenuAction:)),
                    ns_string!(""),
                );
                entry.setTarget(Some(&target));
                entry
            };
            entry.setTag(index as isize);
            menu.addItem(&entry);
            entries.push((action, entry));
        }
        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(NSVariableStatusItemLength);
        let Some(button) = item.button(mtm) else {
            bar.removeStatusItem(&item);
            return None;
        };
        let name = ns_string!("Clipline 晾剪");
        // Match the paperclip in the Dock logo and let AppKit adapt its ink
        // to light, dark and highlighted menu bars.
        if let Some(icon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("paperclip"),
            Some(name),
        ) {
            icon.setTemplate(true);
            button.setImage(Some(&icon));
        } else {
            button.setTitle(ns_string!("晾剪"));
        }
        button.setToolTip(Some(name));
        item.setMenu(Some(&menu));
        Some(Self {
            item,
            entries,
            target,
            started: false,
        })
    }

    pub(super) fn sync(&mut self, state: State) {
        if !self.started {
            // eframe invokes the app constructor inside winit's
            // applicationDidFinishLaunching:. Wait until the first UI update
            // so refreshing NSApp's delegate cache cannot affect that callback.
            self.started = true;
            let app = NSApplication::sharedApplication(MainThreadMarker::from(&*self.target));
            let output = self.target.ivars();
            REOPEN.set(Rc::downgrade(output));
            if !install_reopen(&app) {
                output.send(Event::Error(
                    "Dock 唤起不可用，请使用菜单栏打开主窗口".into(),
                ));
            }
        }
        for (action, entry) in &self.entries {
            entry.setTitle(&NSString::from_str(&action.title(state)));
            if let Some(checked) = action.checked(state) {
                entry.setState(if checked {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
            }
        }
    }
}

impl Drop for Status {
    fn drop(&mut self) {
        self.item.setMenu(None);
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}
