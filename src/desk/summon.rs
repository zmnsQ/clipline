//! Bring the line to the front once, without touching any saved pin.
//! Focus can take a frame to travel from a separately pinned pet to the line.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Summon {
    #[default]
    Idle,
    Requested,
    Opening,
    Focused,
}

impl Summon {
    // A newly mapped surface can initially report its old, unfocused state.
    // The window stays at normal z-order until a genuine focus transfer.
    pub(super) fn sync(&mut self, desktop: bool, pinned: bool, focused: bool) -> bool {
        let raise = desktop && *self == Self::Requested;
        *self = if !desktop || pinned {
            Self::Idle
        } else {
            match *self {
                Self::Requested => Self::Opening,
                Self::Opening if focused => Self::Focused,
                Self::Focused if !focused => Self::Idle,
                _ => *self,
            }
        };
        raise
    }

    pub(super) fn active(self) -> bool {
        self != Self::Idle
    }
}

impl App {
    pub(crate) fn summon_line(&mut self, ctx: &Context) {
        if self.selection.is_some() || self.editing_desktop() {
            return;
        }
        if !self.store.data.immersive {
            if self.tools.busy() {
                self.error("请先完成当前编辑");
                return;
            }
            self.switch_mode(ctx, true);
        }
        if self.store.data.immersive {
            self.desk.summon_line(ctx);
        }
    }
}

impl Desk {
    pub(super) fn summon_line(&mut self, ctx: &Context) {
        self.folded = false;
        self.picker = false;
        self.summon = Summon::Requested;
        if motion::enabled(ctx)
            && let Some(work) = self.area
        {
            self.line.land(work.width() * 0.54, 118.);
        }
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

pub(super) fn button(ui: &Ui, r: Rect, active: bool, hint: &str) -> bool {
    let res = area(ui, "summon-line", r, hint);
    let ctx = ui.ctx();
    let hot = motion::hover(ctx, res.id.with("hot"), res.hovered() || active);
    let pressed = motion::fade(
        ctx,
        res.id.with("down"),
        res.is_pointer_button_down_on(),
        0.08,
    );
    let p = ui.painter();
    let c = r.center() + vec2(0., pressed - hot * 0.6);
    p.rect_filled(r.shrink(pressed), 10, FAINT.gamma_multiply(hot));
    let ink = motion::mix(SUB, BLUE, hot);
    // Two little clipped notes, echoing the line above the desktop.
    let rope = (-5..=5)
        .map(|i| {
            let t = i as f32 / 5.;
            c + vec2(9. * t, -3. + (1. + pressed) * (1. - t * t) * 1.6)
        })
        .collect();
    p.add(Shape::line(rope, Stroke::new(1.55_f32, ink)));
    for side in [-1., 1.] {
        let peg = c + vec2(4.35 * side, -1.8 + pressed);
        p.rect_stroke(
            Rect::from_center_size(peg + vec2(0., 4.1), vec2(6., 7.)),
            1,
            Stroke::new(1.45_f32, ink),
            StrokeKind::Middle,
        );
        p.line_segment(
            [peg - vec2(0., 3.1), peg + vec2(0., 1.6)],
            Stroke::new(1.9_f32, ink),
        );
    }
    res.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summon_waits_for_focus_and_ends_on_switch_without_changing_pins() {
        let mut state = Summon::Requested;
        assert!(state.sync(true, false, false));
        for _ in 0..3 {
            assert!(!state.sync(true, false, false));
            assert!(state.active());
        }
        for _ in 0..10 {
            assert!(!state.sync(true, false, true));
            assert_eq!(state, Summon::Focused);
        }
        assert!(!state.sync(true, false, false));
        assert!(!state.active());
        assert!(!state.sync(true, false, true));
        assert!(!state.active());
    }

    #[test]
    fn summoning_unfolds_without_resetting_page_and_never_unpins() {
        let mut desk = Desk {
            page: 2,
            folded: true,
            picker: true,
            ..Default::default()
        };
        desk.summon_line(&Context::default());
        assert!(!desk.folded && !desk.picker);
        assert_eq!(desk.page, 2);
        assert!(desk.summon.sync(true, true, true));
        assert!(!desk.summon.active());
        desk.summon = Summon::Requested;
        assert!(!desk.summon.sync(false, false, true));
        assert!(!desk.summon.active());
    }
}
