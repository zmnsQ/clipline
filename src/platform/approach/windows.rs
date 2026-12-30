//! Windows does not expose the format of an external drag before DragEnter.
//! This is only a gesture hint for the pet; the drop target still checks OLE.
use super::Sample;
use egui::{Pos2, pos2};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON},
    WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, GUI_INMENUMODE, GUI_INMOVESIZE, GUI_POPUPMENUMODE,
        GUI_SYSTEMMENUMODE, GUITHREADINFO, GetCursorInfo, GetGUIThreadInfo, GetSystemMetrics,
        GetWindowThreadProcessId, IDC_CROSS, IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENESW,
        IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IsWindowVisible, LoadCursorW, SM_CXDRAG, SM_CYDRAG,
        SM_SWAPBUTTON,
    },
};

#[derive(Default)]
pub(super) struct Sensor {
    press: Option<Press>,
    cursors: Option<Cursors>,
}

struct Press {
    origin: Pos2,
    threshold: f32,
    moved: bool,
    excluded: bool,
}

enum Hint {
    Exclude,
    Ordinary,
    Drag,
}

impl Press {
    fn update(&mut self, pos: Pos2, hint: Hint) -> bool {
        self.excluded |= matches!(hint, Hint::Exclude);
        self.moved |= (pos - self.origin).abs().max_elem() >= self.threshold;
        !self.excluded && self.moved && matches!(hint, Hint::Drag)
    }
}

fn primary_down() -> bool {
    // SAFETY: these read-only queries take only predefined constants.
    // GetAsyncKeyState reports the physical button, irrespective of swaps.
    unsafe {
        let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        GetAsyncKeyState(i32::from(key)) < 0
    }
}

pub(in crate::platform) fn drag_pointer() -> Option<(Pos2, bool)> {
    let mut point = windows_sys::Win32::Foundation::POINT::default();
    // SAFETY: User32 writes into the caller-owned POINT.
    (unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point) } != 0)
        .then(|| (pos2(point.x as f32, point.y as f32), primary_down()))
}

impl Sensor {
    pub(super) fn sample(&mut self) -> Option<Sample> {
        let mut cursor = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: User32 fills our initialized structure. The global screen
        // coordinates include negative origins on a multi-monitor desktop.
        if unsafe { GetCursorInfo(&mut cursor) } == 0 {
            self.press = None;
            return None;
        }
        let point = cursor.ptScreenPos;
        let pos = pos2(point.x as f32, point.y as f32);
        let down = primary_down();
        if !down {
            self.press = None;
            return Some(Sample {
                pos,
                down,
                drag: false,
            });
        }

        let press = self.press.get_or_insert_with(|| {
            // Check the user's drag tolerance once per press. A small floor
            // rejects ordinary pointer jitter even on sensitive settings.
            let threshold = unsafe { GetSystemMetrics(SM_CXDRAG).max(GetSystemMetrics(SM_CYDRAG)) };
            Press {
                origin: pos,
                threshold: threshold.max(8) as f32,
                moved: false,
                excluded: false,
            }
        });
        let drag = !press.excluded
            && press.update(
                pos,
                self.cursors.get_or_insert_with(Cursors::load).hint(&cursor),
            );
        Some(Sample { pos, down, drag })
    }
}

// System cursor handles are shared and owned by User32. Cache their identities
// only; no custom cursor bitmaps, window contents or application data are read.
struct Cursors {
    excluded: [usize; 7],
    no_drop: usize,
}

impl Cursors {
    fn load() -> Self {
        // SAFETY: Each ID is a predefined system cursor resource.
        let stock = |id| unsafe { LoadCursorW(null_mut(), id) as usize };
        Self {
            excluded: [
                IDC_IBEAM,
                IDC_CROSS,
                IDC_SIZEALL,
                IDC_SIZEWE,
                IDC_SIZENS,
                IDC_SIZENWSE,
                IDC_SIZENESW,
            ]
            .map(stock),
            no_drop: stock(IDC_NO),
        }
    }

    fn hint(&self, cursor: &CURSORINFO) -> Hint {
        let shape = cursor.hCursor as usize;
        let visible = shape != 0 && cursor.flags & CURSOR_SHOWING != 0;
        if visible && self.excluded.contains(&shape) {
            return Hint::Exclude;
        }

        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: Thread 0 queries foreground input state. No hooks, input
        // queue attachment, or handles to other processes are needed.
        if unsafe { GetGUIThreadInfo(0, &mut gui) } == 0 {
            return Hint::Ordinary;
        }
        if gui.flags & (GUI_INMOVESIZE | GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE)
            != 0
            || !gui.hwndMoveSize.is_null()
            || !gui.hwndMenuOwner.is_null()
        {
            return Hint::Exclude;
        }

        // OLE commonly transfers capture to a hidden tracking window. Plain
        // selections and scrollbar drags generally retain a visible control.
        // Some drag visuals hide the system cursor altogether. A visible
        // no-drop cursor is an alternate hint where capture is unavailable.
        let capture = gui.hwndCapture;
        let hidden_capture = !capture.is_null() && unsafe { IsWindowVisible(capture) } == 0;
        if !(hidden_capture || visible && shape == self.no_drop) {
            return Hint::Ordinary;
        }
        let owner = if capture.is_null() {
            gui.hwndActive
        } else {
            capture
        };
        let mut pid = 0;
        // SAFETY: User32 checks the transient HWND and writes the owner ID.
        if owner.is_null() || unsafe { GetWindowThreadProcessId(owner, &mut pid) } == 0 {
            return Hint::Ordinary;
        }
        if pid == std::process::id() {
            return Hint::Exclude;
        }
        Hint::Drag
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_and_a_current_drag_hint_are_both_required() {
        let mut press = Press {
            origin: pos2(-400., 0.),
            threshold: 8.,
            moved: false,
            excluded: false,
        };
        assert!(!press.update(pos2(-395., 3.), Hint::Drag));
        assert!(!press.update(pos2(-370., 0.), Hint::Ordinary));
        assert!(press.update(pos2(-350., 0.), Hint::Drag));
        assert!(!press.update(pos2(-350., 0.), Hint::Ordinary));
        assert!(!press.update(pos2(-350., 0.), Hint::Exclude));
        assert!(!press.update(pos2(-200., 0.), Hint::Drag));
    }
}
