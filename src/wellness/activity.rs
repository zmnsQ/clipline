//! Seconds since the last user input. Only query aggregate session counters;
//! do not install listeners or read any key, pointer or window contents.

#[cfg(windows)]
pub(super) fn idle_seconds() -> Option<u64> {
    use windows_sys::Win32::{
        System::SystemInformation::GetTickCount,
        UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    };
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: last is initialized and writable. Read the same 32-bit tick
    // clock as LASTINPUTINFO after the query, so a fresh event cannot race it.
    unsafe {
        if GetLastInputInfo(&mut last) == 0 {
            return None;
        }
        Some(elapsed(GetTickCount(), last.dwTime))
    }
}

#[cfg(any(windows, test))]
fn elapsed(now: u32, then: u32) -> u64 {
    // The Windows tick count wraps every 49.7 days.
    u64::from(now.wrapping_sub(then)) / 1000
}

#[cfg(target_os = "macos")]
pub(super) fn idle_seconds() -> Option<u64> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
    }
    // SAFETY: kCGEventSourceStateCombinedSessionState and kCGAnyInputEventType
    // are scalar constants. Quartz returns a duration, with no event data.
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
    (seconds.is_finite() && seconds >= 0.).then_some(seconds as u64)
}

#[cfg(target_os = "linux")]
pub(super) fn idle_seconds() -> Option<u64> {
    use x11rb::{connection::Connection, protocol::screensaver};
    let (conn, index) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(index)?.root;
    let info = screensaver::query_info(&conn, root).ok()?.reply().ok()?;
    Some(u64::from(info.ms_since_user_input) / 1000)
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub(super) fn idle_seconds() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn idle_time_uses_complete_seconds_even_across_tick_rollover() {
        assert_eq!(super::elapsed(2999, 2000), 0);
        assert_eq!(super::elapsed(3000, 2000), 1);
        assert_eq!(super::elapsed(500, u32::MAX - 1499), 2);
    }
}
