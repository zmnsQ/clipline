//! A hidden top-level window receives both notification callbacks and the
//! TaskbarCreated broadcast. It never changes the application's window styles.
use super::{Action, Event, Output, State};
use std::{
    cell::Cell,
    mem::size_of,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        UI::{
            Shell::{
                DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
                NIM_MODIFY, NIM_SETFOCUS, NIM_SETVERSION, NIN_SELECT, NINF_KEY,
                NOTIFYICON_VERSION_4, NOTIFYICONDATAW, RemoveWindowSubclass, SetWindowSubclass,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const NOTIFY: u32 = WM_APP + 1;
const KEY_SELECT: u32 = NIN_SELECT | NINF_KEY;
const RETRY: usize = 1;
const ID: u32 = 1;

pub(super) struct Status(Rc<Tray>);

struct Tray {
    hwnd: Cell<HWND>,
    icon: HICON,
    taskbar_created: u32,
    retries: Cell<u8>,
    state: Cell<State>,
    output: Output,
}

impl Status {
    pub(super) fn new(output: Output) -> Option<Self> {
        // PNG icon resources are supported since Vista. Keep the resource
        // DWORD-aligned and available even for ordinary cargo run builds.
        #[repr(align(4))]
        struct Aligned<T>(T);
        let png = Aligned(*include_bytes!("../../../assets/logo.png"));
        // SAFETY: the static control uses terminated class and title strings;
        // it is created on the UI thread and is never shown or made a child.
        unsafe {
            let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
            let icon = CreateIconFromResourceEx(
                png.0.as_ptr(),
                png.0.len() as u32,
                1,
                0x0003_0000,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            );
            if icon.is_null() {
                return None;
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Clipline"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            let status = Self(Rc::new(Tray {
                hwnd: Cell::new(hwnd),
                icon,
                taskbar_created,
                retries: Cell::new(0),
                state: Cell::default(),
                output,
            }));
            if hwnd.is_null() || taskbar_created == 0 {
                return None;
            }
            // The subclass owns one strong reference until WM_NCDESTROY.
            let raw = Rc::into_raw(status.0.clone());
            if SetWindowSubclass(hwnd, Some(callback), 1, raw as usize) == 0 {
                drop(Rc::from_raw(raw));
                return None;
            }
            status.0.install();
            Some(status)
        }
    }

    pub(super) fn sync(&mut self, state: State) {
        self.0.state.set(state);
    }
}

impl Tray {
    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd.get(),
            uID: ID,
            ..Default::default()
        }
    }

    fn install(&self) {
        let mut data = self.data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = NOTIFY;
        data.hIcon = self.icon;
        for (i, c) in "Clipline 晾剪".encode_utf16().enumerate() {
            data.szTip[i] = c;
        }
        // SAFETY: the shell copies this initialized record. Both handles
        // remain valid until the window receives WM_NCDESTROY.
        unsafe {
            KillTimer(data.hWnd, RETRY);
            if Shell_NotifyIconW(NIM_ADD, &data) != 0 || Shell_NotifyIconW(NIM_MODIFY, &data) != 0 {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &data);
                self.retries.set(0);
            } else if self.retries.get() < 5 && SetTimer(data.hWnd, RETRY, 1000, None) != 0 {
                // Explorer may not have finished initialising the tray yet.
                self.retries.set(self.retries.get() + 1);
            } else {
                self.output.send(Event::Error(
                    "暂时无法显示托盘图标，可使用唤起快捷键".into(),
                ));
            }
        }
    }

    fn popup(&self, mut pos: POINT) -> Option<Action> {
        let hwnd = self.hwnd.get();
        let state = self.state.get();
        // SAFETY: the menu belongs to this thread, labels are copied during
        // append, and TrackPopupMenuEx returns synchronously before destruction.
        unsafe {
            if pos.x == -1 && pos.y == -1 {
                GetCursorPos(&mut pos);
            }
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return None;
            }
            for (i, action) in Action::ALL.into_iter().enumerate() {
                if action.separator_before() {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                }
                let label: Vec<u16> = action.title(state).encode_utf16().chain([0]).collect();
                let checked = if action.checked(state) == Some(true) {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                AppendMenuW(menu, MF_STRING | checked, i + 1, label.as_ptr());
                if action == Action::Show {
                    SetMenuDefaultItem(menu, (i + 1) as u32, 0);
                }
            }
            // The foreground owner and trailing WM_NULL let clicks outside
            // the menu dismiss it correctly on subsequent invocations.
            SetForegroundWindow(hwnd);
            let command = TrackPopupMenuEx(
                menu,
                TPM_RETURNCMD
                    | TPM_NONOTIFY
                    | TPM_RIGHTBUTTON
                    | TPM_RIGHTALIGN
                    | TPM_BOTTOMALIGN
                    | TPM_WORKAREA,
                pos.x,
                pos.y,
                hwnd,
                null(),
            );
            DestroyMenu(menu);
            if self.hwnd.get().is_null() {
                return None;
            }
            PostMessageW(hwnd, WM_NULL, 0, 0);
            if command <= 0 {
                Shell_NotifyIconW(NIM_SETFOCUS, &self.data());
                return None;
            }
            Action::ALL.get(command as usize - 1).copied()
        }
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    subclass: usize,
    raw: usize,
) -> LRESULT {
    let ptr = raw as *const Tray;
    // SAFETY: take a temporary reference across nested message loops, except
    // for the final callback which consumes the subclass's own reference.
    let tray = unsafe {
        if message != WM_NCDESTROY {
            Rc::increment_strong_count(ptr);
        }
        Rc::from_raw(ptr)
    };
    match message {
        WM_NCDESTROY => {
            // SAFETY: only our own hidden window and callback are removed.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(callback), subclass);
                Shell_NotifyIconW(NIM_DELETE, &tray.data());
            }
            tray.hwnd.set(null_mut());
        }
        WM_CLOSE => return 0,
        m if m == tray.taskbar_created => {
            tray.retries.set(0);
            tray.install();
            return 0;
        }
        WM_TIMER if w == RETRY => {
            tray.install();
            return 0;
        }
        NOTIFY => {
            // Version 4 packs the icon id and event into LPARAM, and signed
            // screen coordinates into WPARAM. Support legacy callbacks too.
            let version4 = (l as u32 >> 16) == ID;
            let action = match l as u32 & 0xffff {
                WM_LBUTTONDBLCLK | KEY_SELECT => Some(Action::Show),
                WM_CONTEXTMENU if version4 => tray.popup(POINT {
                    x: w as i16 as i32,
                    y: (w >> 16) as i16 as i32,
                }),
                WM_RBUTTONUP if !version4 => tray.popup(POINT { x: -1, y: -1 }),
                _ => None,
            };
            if let Some(action) = action {
                tray.output.send(Event::Menu(action));
            }
            return 0;
        }
        _ => {}
    }
    // SAFETY: forward unhandled messages unchanged to the static control.
    unsafe { DefSubclassProc(hwnd, message, w, l) }
}

impl Drop for Status {
    fn drop(&mut self) {
        let hwnd = self.0.hwnd.get();
        if !hwnd.is_null() {
            // SAFETY: this Rc-bound owner stays on the creating thread.
            // DestroyWindow releases timers and sends WM_NCDESTROY.
            unsafe { DestroyWindow(hwnd) };
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: this is the unique icon returned by CreateIconFromResourceEx.
        unsafe { DestroyIcon(self.icon) };
    }
}
