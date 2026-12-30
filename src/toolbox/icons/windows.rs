use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            FindWindowExW, GetShellWindow, GetWindowThreadProcessId, IsWindowVisible, SW_HIDE,
            SW_SHOWNOACTIVATE, ShowWindowAsync,
        },
    },
    core::w,
};

#[derive(PartialEq, Eq)]
pub(super) struct Desktop {
    icons: HWND,
    shell_pid: u32,
}

fn process(window: HWND) -> Option<u32> {
    let mut pid = 0;
    // SAFETY: pid is writable and HWND validity is checked by User32.
    let thread = unsafe { GetWindowThreadProcessId(window, &mut pid) };
    (thread != 0 && pid != 0).then_some(pid)
}

impl Desktop {
    fn current() -> Option<Self> {
        // Explorer can move SHELLDLL_DefView between Progman and a WorkerW
        // when the wallpaper changes. Never target a folder window's list.
        // SAFETY: all class names are static, NUL-terminated strings. Find
        // direct children only, and check ownership against the system shell.
        unsafe {
            let shell_pid = process(GetShellWindow())?;
            for class in [w!("Progman"), w!("WorkerW")] {
                let mut host = null_mut();
                loop {
                    host = FindWindowExW(null_mut(), host, class, null());
                    if host.is_null() {
                        break;
                    }
                    if process(host) != Some(shell_pid) {
                        continue;
                    }
                    let view = FindWindowExW(host, null_mut(), w!("SHELLDLL_DefView"), null());
                    if view.is_null() {
                        continue;
                    }
                    let icons = FindWindowExW(view, null_mut(), w!("SysListView32"), null());
                    if !icons.is_null() && process(icons) == Some(shell_pid) {
                        return Some(Self { icons, shell_pid });
                    }
                }
            }
        }
        None
    }

    pub(super) fn hide() -> Result<Self, String> {
        let desktop = Self::current().ok_or("未找到 Windows 桌面图标，稍后再试")?;
        // SAFETY: only change the transient visibility of this shell list,
        // leaving Explorer's persistent "Show desktop icons" option alone.
        unsafe {
            if IsWindowVisible(desktop.icons) == 0 {
                return Err("Windows 已隐藏桌面图标".into());
            }
            if ShowWindowAsync(desktop.icons, SW_HIDE) == 0 {
                return Err("未能隐藏桌面图标，请重试".into());
            }
        }
        Ok(desktop)
    }

    pub(super) fn restore(&mut self) -> Result<(), String> {
        // Explorer may have restarted. A replacement list already reflects
        // system preferences and is never ours to show. If discovery fails
        // while the original list still exists, keep the guard for a retry.
        if process(self.icons) != Some(self.shell_pid) {
            return Ok(());
        }
        let desktop = Self::current().ok_or("桌面正在刷新，请稍后重试")?;
        // SAFETY: same Explorer process and desktop list. Posting the show
        // even on immediate cancellation orders it after the pending hide.
        if desktop == *self && unsafe { ShowWindowAsync(self.icons, SW_SHOWNOACTIVATE) } == 0 {
            return Err("未能恢复桌面图标，请重试".into());
        }
        Ok(())
    }
}
