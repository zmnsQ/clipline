//! Fade only what is drawn on the rail. The companion can share this viewport.
use super::*;

const WAIT: f64 = 3.;

#[derive(Default)]
pub(super) struct Idle {
    deadline: Option<f64>,
    newest: Option<(u64, u64)>,
    page: usize,
}

impl Idle {
    pub(super) fn wake(&mut self) {
        self.deadline = None;
    }

    fn dimmed(&self, now: f64) -> bool {
        self.deadline.is_some_and(|t| now >= t)
    }

    pub(super) fn opacity(&self, ctx: &Context, pinned: bool) -> f32 {
        let dim = pinned && self.dimmed(ctx.input(|i| i.time));
        let duration = if !pinned {
            0.
        } else if dim {
            0.42
        } else {
            0.13
        };
        let amount = motion::fade(ctx, Id::new("desktop-rail-dim"), dim, duration);
        if pinned { lerp(1.0..=0.30, amount) } else { 1. }
    }

    /// Use the final hit geometry and interaction state from this frame.
    /// A parked pointer needs no alarm: the shared sampler wakes us on exit.
    pub(super) fn update(
        &mut self,
        ctx: &Context,
        pinned: bool,
        busy: bool,
        newest: Option<(u64, u64)>,
        page: usize,
    ) {
        if !pinned {
            *self = Self::default();
            return;
        }
        let now = ctx.input(|i| i.time);
        let changed = self.newest != newest || self.page != page;
        self.newest = newest;
        self.page = page;
        if busy || changed {
            if self.dimmed(now) {
                ctx.request_repaint();
            }
            self.wake();
        }
        if !busy {
            let deadline = *self.deadline.get_or_insert(now + WAIT);
            if deadline > now {
                ctx.request_repaint_after(Duration::from_secs_f64(deadline - now));
            }
        }
    }
}

impl Desk {
    pub(super) fn using_line(&self, ctx: &Context) -> bool {
        self.editing
            || self.picker
            || self.toolbar.is_open()
            || self.tug.held()
            || self.grab.is_some()
            || self.aim
            || self.pet_press.is_some()
            || self.parcel.is_some()
            || self.incoming.busy()
            || self.life.pose.expecting
            || Popup::is_any_open(ctx)
            || ctx.input(|i| i.pointer.any_down() || i.raw_scroll_delta != Vec2::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(
        ctx: &Context,
        idle: &mut Idle,
        now: f64,
        pinned: bool,
        busy: bool,
        id: u64,
    ) -> (f32, Duration) {
        let mut opacity = 0.;
        let output = ctx.run(
            RawInput {
                time: Some(now),
                ..Default::default()
            },
            |ctx| {
                opacity = idle.opacity(ctx, pinned);
                idle.update(ctx, pinned, busy, Some((id, 123)), 0);
            },
        );
        (
            opacity,
            output.viewport_output[&ViewportId::ROOT].repaint_delay,
        )
    }

    #[test]
    fn pinned_rail_dims_after_three_seconds_and_settles_without_polling() {
        let ctx = Context::default();
        let mut idle = Idle::default();
        assert_eq!(frame(&ctx, &mut idle, 0., true, false, 1).0, 1.);
        assert_eq!(frame(&ctx, &mut idle, 2.98, true, false, 1).0, 1.);
        let mut prev = 1.;
        for i in 0..35 {
            let alpha = frame(&ctx, &mut idle, 3. + i as f64 / 60., true, false, 1).0;
            assert!(alpha <= prev);
            if i == 10 {
                assert!(alpha > 0.3 && alpha < 1.);
            }
            prev = alpha;
        }
        let (faded, next) = frame(&ctx, &mut idle, 12., true, false, 1);
        assert!((faded - 0.3).abs() < 0.001);
        assert_eq!(next, Duration::MAX);
        // A crossing wakes the next paint without waiting for the full timer.
        assert_eq!(frame(&ctx, &mut idle, 14., true, true, 1).1, Duration::ZERO);
        for i in 1..12 {
            let alpha = frame(&ctx, &mut idle, 14. + i as f64 / 60., true, true, 1).0;
            assert!(alpha >= prev);
            prev = alpha;
        }
        assert_eq!(
            frame(&ctx, &mut idle, 32., true, true, 1),
            (1., Duration::MAX)
        );
        assert_eq!(idle.deadline, None);
        frame(&ctx, &mut idle, 40., true, false, 1);
        assert_eq!(idle.deadline, Some(43.));
    }

    #[test]
    fn reduced_motion_changes_opacity_once_and_new_content_or_unpin_resets_it() {
        let ctx = Context::default();
        motion::set_enabled(&ctx, false);
        let mut idle = Idle::default();
        frame(&ctx, &mut idle, 1., true, false, 1);
        assert_eq!(frame(&ctx, &mut idle, 3.9, true, false, 1).0, 1.);
        assert!((frame(&ctx, &mut idle, 4., true, false, 1).0 - 0.3).abs() < 0.001);
        frame(&ctx, &mut idle, 8., true, false, 2);
        assert_eq!(frame(&ctx, &mut idle, 8.01, true, false, 2).0, 1.);
        assert_eq!(idle.deadline, Some(11.));
        assert_eq!(frame(&ctx, &mut idle, 12., false, false, 2).0, 1.);
        assert_eq!(idle.deadline, None);
        assert_eq!(frame(&ctx, &mut idle, 100., false, false, 2).0, 1.);
        assert_eq!(frame(&ctx, &mut idle, 101., true, false, 2).0, 1.);
        assert_eq!(idle.deadline, Some(104.));
    }

    #[test]
    fn editing_dragging_and_accepting_a_parcel_keep_the_rail_visible() {
        let ctx = Context::default();
        let mut desk = Desk::default();
        assert!(!desk.using_line(&ctx));
        desk.editing = true;
        assert!(desk.using_line(&ctx));
        desk.editing = false;
        desk.aim = true;
        assert!(desk.using_line(&ctx));
        desk.aim = false;
        desk.picker = true;
        assert!(desk.using_line(&ctx));
        desk.picker = false;
        desk.parcel = Some(Parcel {
            ids: vec![1],
            origin: Pos2::ZERO,
            start: 0.,
            skipped: 0,
        });
        assert!(desk.using_line(&ctx));
    }
}
