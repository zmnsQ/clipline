//! One monotonic deadline for the entire app. No timer thread, polling loop
//! or per-second writes to the clipboard database.
use super::*;
mod view;
pub(crate) use view::tomato;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Focus,
    Short,
    Long,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Focus => "专注",
            Self::Short => "短休息",
            Self::Long => "长休息",
        }
    }
    fn minutes(self, settings: &[u8; 3]) -> u8 {
        settings[self as usize].clamp(1, self.max())
    }
    fn max(self) -> u8 {
        match self {
            Self::Focus => 90,
            Self::Short => 30,
            Self::Long => 60,
        }
    }
    fn following(self, completed: u32) -> Self {
        match self {
            Self::Focus if completed % 4 == 3 => Self::Long,
            Self::Focus => Self::Short,
            Self::Short | Self::Long => Self::Focus,
        }
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
enum State {
    #[default]
    Ready,
    Running(Instant),
    Paused(Duration),
}

#[derive(Default)]
pub(super) struct Timer {
    phase: Phase,
    state: State,
    completed: u32,
    // The next phase waits for an explicit start. Only a completed focus
    // increments the counter, even if the app was suspended for hours.
    finished: bool,
    pending: Option<Instant>,
}

pub(crate) struct PomodoroNotice {
    pub title: String,
    pub text: String,
}

fn clock(left: Duration) -> String {
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() != 0);
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

impl Timer {
    pub(super) fn active(&self) -> bool {
        self.state != State::Ready
    }
    fn remaining(&self, now: Instant, settings: &[u8; 3]) -> Duration {
        match self.state {
            State::Ready => Duration::from_secs(u64::from(self.phase.minutes(settings)) * 60),
            State::Running(end) => end.saturating_duration_since(now),
            State::Paused(left) => left,
        }
    }
    fn reset(&mut self) {
        self.state = State::Ready;
        self.finished = false;
        self.pending = None;
    }
    fn toggle(&mut self, now: Instant, settings: &[u8; 3]) {
        let left = self.remaining(now, settings);
        if left.is_zero() {
            self.advance(now);
            return;
        }
        self.pending = None;
        self.finished = false;
        self.state = if matches!(self.state, State::Running(_)) {
            State::Paused(left)
        } else {
            State::Running(now + left)
        };
    }
    fn advance(&mut self, now: Instant) {
        if let State::Running(end) = self.state
            && now >= end
        {
            let next = self.phase.following(self.completed);
            if self.phase == Phase::Focus {
                self.completed = self.completed.saturating_add(1);
            }
            self.phase = next;
            self.state = State::Ready;
            self.finished = true;
            self.pending = Some(now);
        }
    }
    // The panel displays whole seconds. With the panel closed, only the
    // completion needs a wake-up, even when the pet is in its own viewport.
    fn wake_in(&self, now: Instant, visible: bool) -> Option<Duration> {
        let State::Running(end) = self.state else {
            return None;
        };
        let left = end.saturating_duration_since(now);
        if !visible || left.is_zero() {
            return Some(left);
        }
        Some(match left.subsec_nanos() {
            0 => Duration::from_secs(1),
            n => Duration::from_nanos(n as u64),
        })
    }
}

impl Toolbox {
    pub(crate) fn open_pomodoro(&mut self) {
        self.panel = true;
        self.confirm_lid = false;
        self.error = None;
        self.pomodoro_page = true;
        self.wellness_page = false;
    }
    pub(crate) fn toggle_library_timer(&mut self, minutes: &[u8; 3]) {
        self.timer.toggle(Instant::now(), minutes);
    }
    pub(crate) fn tick_pomodoro(&mut self, root: &Context, visible: bool) {
        let now = Instant::now();
        self.timer.advance(now);
        if let Some(delay) = self.timer.wake_in(now, visible) {
            root.request_repaint_after(delay);
        }
    }
    pub(crate) fn take_pomodoro_notice(&mut self) -> Option<PomodoroNotice> {
        if self.overlay.is_some() || self.timer.pending.take()?.elapsed() > Duration::from_secs(300)
        {
            return None;
        }
        Some(if self.timer.phase == Phase::Focus {
            PomodoroNotice {
                title: "番茄钟 · 休息结束".into(),
                text: "准备好了就开始下一轮吧。".into(),
            }
        } else {
            PomodoroNotice {
                title: format!("番茄钟 · 已完成 {} 轮", self.timer.completed),
                text: if self.timer.phase == Phase::Long {
                    "四轮啦！起来走走，放松一下吧。"
                } else {
                    "专注完成，喝口水，看看远处吧。"
                }
                .into(),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTES: [u8; 3] = [25, 5, 15];

    #[test]
    fn a_clock_tick_rounds_up_and_only_wakes_visible_seconds() {
        let start = Instant::now();
        let mut timer = Timer::default();
        assert_eq!(timer.wake_in(start, true), None);
        timer.toggle(start, &MINUTES);
        assert_eq!(timer.wake_in(start, true), Some(Duration::from_secs(1)));
        let now = start + Duration::from_millis(1_125);
        let left = timer.remaining(now, &MINUTES);
        assert_eq!(clock(left), "24:59");
        assert_eq!(timer.wake_in(now, false), Some(left));
        assert_eq!(timer.wake_in(now, true), Some(Duration::from_millis(875)));
        assert_eq!(clock(Duration::from_nanos(1)), "00:01");
        assert_eq!(clock(Duration::ZERO), "00:00");
    }

    #[test]
    fn closing_the_picker_and_switching_modes_preserve_running_and_paused_time() {
        let mut tools = Toolbox::default();
        tools.open_pomodoro();
        let start = Instant::now();
        tools.timer.toggle(start, &MINUTES);
        assert!(tools.back_to_tools());
        assert!(tools.panel && !tools.pomodoro_page);
        tools.close_panel();
        assert!(tools.active());
        let paused = start + Duration::from_millis(6250);
        tools.timer.toggle(paused, &MINUTES);
        tools.open_pomodoro();
        tools.leave_desktop();
        assert!(!tools.panel && !tools.pomodoro_page);
        let later = paused + Duration::from_secs(3500);
        tools.timer.advance(later);
        assert_eq!(
            tools.timer.remaining(later, &MINUTES),
            Duration::from_millis(1_493_750)
        );
        assert_eq!(tools.timer.wake_in(later, true), None);
        tools.timer.toggle(later, &MINUTES);
        tools.leave_desktop();
        tools
            .timer
            .advance(later + Duration::from_millis(1_493_749));
        assert_eq!(tools.timer.completed, 0);
        tools
            .timer
            .advance(later + Duration::from_millis(1_493_750));
        assert_eq!(tools.timer.completed, 1);
    }

    #[test]
    fn each_fourth_completed_focus_suggests_a_long_break_and_waits_for_start() {
        let mut timer = Timer::default();
        let mut now = Instant::now();
        for n in 1..=9 {
            assert_eq!(timer.phase, Phase::Focus);
            timer.toggle(now, &MINUTES);
            now += Duration::from_secs(1500);
            timer.advance(now);
            assert_eq!(timer.completed, n);
            assert!(!timer.active());
            assert_eq!(
                timer.phase,
                if n % 4 == 0 {
                    Phase::Long
                } else {
                    Phase::Short
                }
            );
            now += Duration::from_secs(7200);
            timer.advance(now);
            assert_eq!(timer.completed, n);
            assert_eq!(
                clock(timer.remaining(now, &MINUTES)),
                if n % 4 == 0 { "15:00" } else { "05:00" }
            );
            timer.toggle(now, &MINUTES);
            now += timer.remaining(now, &MINUTES);
            timer.advance(now);
            assert!(!timer.active());
            assert_eq!(timer.completed, n);
        }
    }

    #[test]
    fn reset_discards_only_the_current_attempt_and_never_counts_it() {
        let mut timer = Timer {
            completed: 3,
            ..Default::default()
        };
        let mut now = Instant::now();
        for paused in [false, true] {
            timer.toggle(now, &MINUTES);
            if paused {
                timer.toggle(now + Duration::from_secs(1), &MINUTES);
            }
            timer.reset();
            now += Duration::from_secs(2000);
            timer.advance(now);
            assert_eq!(timer.completed, 3);
            assert!(!timer.active());
            assert!(timer.pending.is_none());
            assert_eq!(clock(timer.remaining(now, &MINUTES)), "25:00");
        }
    }

    #[test]
    fn notices_wait_for_fullscreen_tools_and_are_taken_only_once() {
        let mut tools = Toolbox::default();
        let now = Instant::now();
        tools.timer.state = State::Running(now);
        tools.timer.advance(now);
        tools.overlay = Some(Overlay::Update {
            started: now,
            apple: false,
            focused: false,
            requested: false,
        });
        assert!(tools.take_pomodoro_notice().is_none());
        tools.dismiss();
        assert!(tools.take_pomodoro_notice().unwrap().title.contains("1 轮"));
        assert!(tools.take_pomodoro_notice().is_none());
        tools.timer.state = State::Running(now);
        tools.timer.advance(now);
        assert!(
            tools
                .take_pomodoro_notice()
                .unwrap()
                .title
                .contains("休息结束")
        );
        tools.timer.pending = now.checked_sub(Duration::from_secs(301));
        assert!(tools.take_pomodoro_notice().is_none());
    }

    #[test]
    fn invalid_saved_durations_cannot_make_an_empty_or_oversized_session() {
        for (phase, limit) in [(Phase::Focus, 90), (Phase::Short, 30), (Phase::Long, 60)] {
            assert_eq!(phase.minutes(&[0; 3]), 1);
            assert_eq!(phase.minutes(&[255; 3]), limit);
        }
    }
}
