//! WH_KEYBOARD_LL executes on our worker's message queue. No injection,
//! mouse hook, BlockInput, or polling of other applications is needed.
use super::{Session, TICK};
use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, WAIT_FAILED, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{
            VK_CONTROL, VK_K, VK_LCONTROL, VK_LMENU, VK_MENU, VK_RCONTROL, VK_RMENU,
        },
        WindowsAndMessaging::{
            CallNextHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_UP, MSG, MWMO_INPUTAVAILABLE,
            MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, SetWindowsHookExW,
            UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_QUIT,
        },
    },
};

#[derive(Clone, Copy, Default)]
struct Chord {
    modifiers: u8,
    done: bool,
}

impl Chord {
    fn update(&mut self, key: u16, down: bool) {
        let mask = match key {
            VK_CONTROL | VK_LCONTROL => 1,
            VK_RCONTROL => 2,
            VK_MENU | VK_LMENU => 4,
            VK_RMENU => 8,
            VK_K if down && self.modifiers & 3 != 0 && self.modifiers & 12 != 0 => {
                self.done = true;
                return;
            }
            _ => return,
        };
        if down {
            self.modifiers |= mask;
        } else {
            self.modifiers &= !mask;
        }
    }
}

thread_local! {
    static CHORD: Cell<Chord> = const { Cell::new(Chord { modifiers: 0, done: false }) };
}

unsafe extern "system" fn filter(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 || data == 0 {
        // SAFETY: Forward non-action notifications without touching their data.
        return unsafe { CallNextHookEx(null_mut(), code, message, data) };
    }
    // SAFETY: User32 supplies a KBDLLHOOKSTRUCT for the duration of HC_ACTION.
    let event = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
    let mut chord = CHORD.get();
    chord.update(event.vkCode as u16, event.flags & LLKHF_UP == 0);
    CHORD.set(chord);
    1
}

pub(super) fn run(session: &Session) -> Result<(), String> {
    // SAFETY: The procedure is in the current executable; the native hook
    // stays on this thread until it is removed below or the thread exits.
    unsafe {
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(filter), GetModuleHandleW(null()), 0);
        if hook.is_null() {
            return Err("系统未允许清洁模式，请稍后重试".into());
        }
        if session.activate() {
            let mut message = MSG::default();
            while session.running() {
                // PeekMessage dispatches the hook's sent messages. There are
                // no windows on this worker and no keyboard text translation.
                let received = PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE);
                if CHORD.get().done || (received != 0 && message.message == WM_QUIT) {
                    break;
                }
                if MsgWaitForMultipleObjectsEx(
                    0,
                    null(),
                    TICK.as_millis() as u32,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                ) == WAIT_FAILED
                {
                    break;
                }
            }
        }
        UnhookWindowsHookEx(hook);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_work_and_released_modifiers_do_not_linger() {
        let mut chord = Chord::default();
        chord.update(VK_LCONTROL, true);
        chord.update(VK_K, true);
        chord.update(VK_LCONTROL, false);
        chord.update(VK_RMENU, true);
        chord.update(VK_K, true);
        assert!(!chord.done);
        chord.update(VK_LCONTROL, true);
        chord.update(VK_RCONTROL, true);
        chord.update(VK_LCONTROL, false);
        chord.update(VK_K, false);
        assert!(!chord.done);
        chord.update(VK_K, true);
        assert!(chord.done);
    }
}
