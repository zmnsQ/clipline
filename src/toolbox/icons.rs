//! Hide desktop icons for the lifetime of the tool. No desktop files,
//! Explorer preferences or Finder defaults are changed.
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use macos::Desktop;
#[cfg(windows)]
use windows::Desktop;

pub(super) struct Guard(Option<Desktop>);

impl Guard {
    pub(super) fn hide() -> Result<Self, String> {
        Desktop::hide().map(|desktop| Self(Some(desktop)))
    }

    pub(super) fn restore(&mut self) -> Result<(), String> {
        if let Some(desktop) = self.0.as_mut() {
            // Keep our handle if the shell is busy so the user can retry.
            desktop.restore()?;
            self.0 = None;
        }
        Ok(())
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

#[cfg(any(test, target_os = "macos"))]
fn proportional_size(
    image: (f64, f64),
    screen: (f64, f64),
    clip: bool,
    down_only: bool,
) -> (f64, f64) {
    let x = screen.0 / image.0;
    let y = screen.1 / image.1;
    let scale = if clip { x.max(y) } else { x.min(y) };
    let scale = if down_only { scale.min(1.) } else { scale };
    (image.0 * scale, image.1 * scale)
}

// X11 has no shared icon layer. Unmapping a _NET_WM_WINDOW_TYPE_DESKTOP
// window can also remove the wallpaper, desktop widgets and shell controls.
#[cfg(not(any(windows, target_os = "macos")))]
struct Desktop;

#[cfg(not(any(windows, target_os = "macos")))]
impl Desktop {
    fn hide() -> Result<Self, String> {
        Err("隐藏桌面图标目前支持 macOS 和 Windows".into())
    }

    fn restore(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpaper_respects_fill_fit_and_original_size_per_monitor() {
        let image = (1600., 900.);
        let portrait = (900., 1800.);
        assert_eq!(
            proportional_size(image, portrait, true, false),
            (3200., 1800.)
        );
        assert_eq!(
            proportional_size(image, portrait, false, false),
            (900., 506.25)
        );
        assert_eq!(proportional_size(image, (3200., 1800.), true, true), image);
    }

    #[test]
    fn restoring_twice_leaves_the_shell_untouched() {
        let mut guard = Guard(None);
        guard.restore().unwrap();
        guard.restore().unwrap();
    }
}
