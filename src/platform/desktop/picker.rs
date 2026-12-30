//! A persistent or uncertain screenshot window must never hide the desktop
//! indefinitely. Only a new session following a clear observation can do so.
use std::time::{Duration, Instant};

pub(super) const LIMIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, Default)]
pub(super) enum Picker {
    #[default]
    WaitForClear,
    Ready,
    Selecting(Instant),
}

impl Picker {
    pub(super) fn active(self) -> bool {
        matches!(self, Self::Selecting(_))
    }

    pub(super) fn sample(&mut self, detected: Option<bool>, now: Instant) {
        match (detected, *self) {
            (Some(false), _) => *self = Self::Ready,
            (Some(true), Self::Ready) => *self = Self::Selecting(now),
            (Some(true), Self::Selecting(_)) => {
                self.expire(now);
            }
            _ => *self = Self::WaitForClear,
        }
    }

    pub(super) fn expire(&mut self, now: Instant) -> bool {
        if let Self::Selecting(start) = *self
            && now.duration_since(start) >= LIMIT
        {
            *self = Self::WaitForClear;
            return true;
        }
        false
    }

    pub(super) fn dismiss(&mut self) {
        if self.active() {
            *self = Self::WaitForClear;
        }
    }
}

pub(super) fn system_picker(bundle: &str, layer: i32, alpha: f64) -> bool {
    layer > 0
        && (0.01..=1.).contains(&alpha)
        && matches!(
            bundle.to_ascii_lowercase().as_str(),
            "com.apple.screencaptureui"
                | "com.apple.screenshotui"
                | "com.apple.screencapture"
                | "com.apple.screenshot"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_picker_at_launch_does_not_hide_the_desktop() {
        let mut picker = Picker::default();
        let now = Instant::now();
        for sample in [Some(true), Some(true), None, Some(true)] {
            picker.sample(sample, now);
            assert!(!picker.active());
        }
        picker.sample(Some(false), now);
        picker.sample(Some(true), now);
        assert!(picker.active());
        picker.sample(Some(false), now);
        assert!(!picker.active());
    }

    #[test]
    fn a_persistent_picker_cannot_extend_or_restart_its_timeout() {
        let mut picker = Picker::Ready;
        let now = Instant::now();
        picker.sample(Some(true), now);
        picker.sample(Some(true), now + LIMIT / 2);
        assert!(picker.active());
        picker.sample(Some(true), now + LIMIT);
        assert!(!picker.active());
        picker.sample(Some(true), now + LIMIT * 3);
        assert!(!picker.active());
    }

    #[test]
    fn stalled_observer_recovers_and_an_old_alarm_cannot_end_a_new_session() {
        let now = Instant::now();
        let mut picker = Picker::Selecting(now);
        assert!(picker.expire(now + LIMIT));
        assert!(!picker.active());
        picker.sample(Some(true), now + LIMIT);
        assert!(!picker.active());
        picker.sample(Some(false), now + LIMIT);
        picker.sample(Some(true), now + LIMIT);
        assert!(!picker.expire(now + LIMIT + Duration::from_secs(1)));
        assert!(picker.active());
    }

    #[test]
    fn summon_and_missing_metadata_restore_until_the_next_session() {
        let now = Instant::now();
        for manual in [false, true] {
            let mut picker = Picker::Ready;
            picker.dismiss();
            picker.sample(Some(true), now);
            assert!(picker.active());
            if manual {
                picker.dismiss();
            } else {
                picker.sample(None, now);
            }
            assert!(!picker.active());
            picker.sample(Some(true), now);
            assert!(!picker.active());
            picker.sample(Some(false), now);
            picker.sample(Some(true), now);
            assert!(picker.active());
        }
    }

    #[test]
    fn only_visible_elevated_apple_helpers_qualify() {
        let id = "com.apple.ScreenCaptureUI";
        assert!(system_picker(id, 101, 1.));
        for name in [
            "Screenshot",
            "screencaptureui",
            "com.example.Screenshot",
            "Clipline",
        ] {
            assert!(!system_picker(name, 101, 1.));
        }
        assert!(!system_picker(id, 0, 1.));
        assert!(!system_picker(id, 101, 0.));
        assert!(!system_picker(id, 101, f64::NAN));
    }
}
