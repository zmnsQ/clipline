//! Keep menu state in the library. Native callbacks enqueue actions only,
//! so opening a system menu never borrows the UI during a nested event loop.
#[cfg(any(windows, target_os = "macos"))]
use super::{Event, Output};
use crate::history::Library;

#[cfg(windows)]
#[path = "status/windows.rs"]
mod native;
#[cfg(target_os = "macos")]
#[path = "status/macos.rs"]
mod native;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Show,
    Capture,
    Monitor,
    Desktop,
    PinPet,
    PinLine,
    PinLibrary,
    Quit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct State {
    monitoring: bool,
    desktop: bool,
    pet: bool,
    line: bool,
    library: bool,
}

impl From<&Library> for State {
    fn from(data: &Library) -> Self {
        Self {
            monitoring: data.monitoring,
            desktop: data.immersive,
            pet: data.pet_on_top,
            line: data.desktop_on_top,
            library: data.on_top,
        }
    }
}

impl Action {
    const ALL: [Self; 8] = [
        Self::Show,
        Self::Capture,
        Self::Monitor,
        Self::Desktop,
        Self::PinPet,
        Self::PinLine,
        Self::PinLibrary,
        Self::Quit,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Show => "打开主窗口",
            Self::Capture => "截图",
            Self::Monitor => "监听剪贴板",
            Self::Desktop => "桌面模式",
            Self::PinPet => "桌宠置顶",
            Self::PinLine => "晾衣绳置顶",
            Self::PinLibrary => "主窗口置顶",
            Self::Quit => "退出晾剪",
        }
    }

    fn separator_before(self) -> bool {
        matches!(self, Self::Monitor | Self::PinPet | Self::Quit)
    }

    fn checked(self, state: State) -> Option<bool> {
        match self {
            Self::Monitor => Some(state.monitoring),
            Self::Desktop => Some(state.desktop),
            Self::PinPet => Some(state.pet),
            Self::PinLine => Some(state.line),
            Self::PinLibrary => Some(state.library),
            _ => None,
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) struct Menu {
    native: Option<native::Status>,
    previous: Option<State>,
}

#[cfg(any(windows, target_os = "macos"))]
impl Menu {
    pub(super) fn new(output: &Output) -> Self {
        let native = native::Status::new(output.clone());
        if native.is_none() {
            output.send(Event::Error("无法创建系统菜单，可使用唤起快捷键".into()));
        }
        Self {
            native,
            previous: None,
        }
    }

    pub(super) fn sync(&mut self, data: &Library) {
        let state = State::from(data);
        if self.previous != Some(state)
            && let Some(menu) = &mut self.native
        {
            menu.sync(state);
            self.previous = Some(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_menu_has_three_independent_pin_states() {
        let mut data = Library::default();
        for flags in 0..8 {
            data.pet_on_top = flags & 1 != 0;
            data.desktop_on_top = flags & 2 != 0;
            data.on_top = flags & 4 != 0;
            let state = State::from(&data);
            assert_eq!(Action::PinPet.checked(state), Some(flags & 1 != 0));
            assert_eq!(Action::PinLine.checked(state), Some(flags & 2 != 0));
            assert_eq!(Action::PinLibrary.checked(state), Some(flags & 4 != 0));
            assert_eq!(Action::Show.checked(state), None);
            assert_eq!(
                Action::ALL
                    .iter()
                    .filter(|a| a.checked(state).is_some())
                    .count(),
                5
            );
            assert_eq!(
                Action::ALL.iter().filter(|a| a.separator_before()).count(),
                3
            );
            assert!(Action::ALL.iter().all(|a| !a.label().is_empty()));
        }
    }
}
