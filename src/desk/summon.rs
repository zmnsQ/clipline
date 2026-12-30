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
    pub(crate) fn toggle_line_pin(&mut self, ctx: &Context) {
        if self.change(|s| s.desktop_on_top = !s.desktop_on_top) {
            self.desk.summon = Summon::Idle;
            if self.store.data.desktop_on_top {
                self.desk.folded = false;
            }
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    pub(crate) fn toggle_pet_pin(&mut self, ctx: &Context) {
        if self.change(|s| s.pet_on_top = !s.pet_on_top) {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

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

pub(super) fn glyph(p: &Painter, c: Pos2, scale: f32, lift: f32) {
    let at = |x, y| c + vec2(x, y) * scale;
    let rope = (-5..=5)
        .map(|i| {
            let t = i as f32 / 5.;
            at(9.75 * t, -5. + (1. - t * t) * (2. - lift))
        })
        .collect();
    p.add(Shape::line(rope, Stroke::new(1.65 * scale, rgb(0x607d84))));
    for (side, color) in [(-1., rgb(0x28b9a3)), (1., rgb(0xffac56))] {
        let x = side * 4.45;
        let y = -3.5 - lift * 0.8;
        let note = Rect::from_center_size(at(x, y + 5.8), vec2(7.5, 9.7) * scale);
        p.rect_filled(note, 1, color);
        p.line_segment(
            [at(x - 1.5, y + 7.65), at(x + 1.5, y + 7.65)],
            Stroke::new(1.2 * scale, white(204)),
        );
        p.rect_filled(
            Rect::from_center_size(at(x, y), vec2(2.2, 5.6) * scale),
            1,
            rgb(0x946649),
        );
    }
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
