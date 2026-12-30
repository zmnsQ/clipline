//! Rope physics stays separate from the board's layout animation. Only the
//! final visible poses move; scroll extents and keyboard targets never do.
use super::*;
use crate::desk::{string::Line, tug::Tug};
use egui::scroll_area::ScrollSource;
use motion::{Pose, Visual};

#[derive(Default)]
pub(crate) struct Ropes {
    rows: HashMap<SlotKey, Row>,
    window: Vec2,
    pub(super) papers: Vec<crate::card::Paper>,
}

struct Row {
    rect: Rect,
    line: Line,
    tug: Tug,
    moving: bool,
    pegs: Vec<(u64, f32)>,
}

fn cord(key: SlotKey, bounds: Rect, scale: f32) -> Rect {
    if key == SlotKey::Empty {
        rect(
            -3.,
            bounds.top() + 16. * scale,
            bounds.width() + 6.,
            46. * scale,
        )
    } else {
        bounds
    }
}

fn spare_peg(bounds: Rect, shift: Vec2, scale: f32) -> Rect {
    center(
        bounds.center().x,
        bounds.top() + 55. * scale,
        22. * scale,
        55. * scale,
    )
    .translate(shift)
}

impl Ropes {
    pub(super) fn held(&self) -> bool {
        self.rows.values().any(|row| row.tug.held())
    }

    pub(super) fn scroll_source(&self) -> ScrollSource {
        // A grip is established on press, before ScrollArea sees a drag.
        // Wheel, scrollbar and every drag starting elsewhere work as usual.
        ScrollSource {
            drag: !self.held(),
            ..ScrollSource::ALL
        }
    }

    fn pose(&self, v: Visual, offset: Vec2) -> Pose {
        let mut pose = v.pose;
        if let SlotKey::Card(id, index) = v.slot.key
            && let Some(row) = self.rows.get(&SlotKey::Rope(index))
        {
            let x = pose.rect.center().x + offset.x - row.rect.left();
            let swing = row.line.angle(id);
            pose.rect = pose.rect.translate(row.line.shift(x));
            pose.angle += swing;
            pose.peg_angle += swing * 0.45;
        }
        pose
    }

    pub(super) fn update(
        &mut self,
        ui: &Ui,
        visuals: &mut [Visual],
        offset: Vec2,
        allowed: bool,
        scale: f32,
    ) {
        // Keep only visible rows whose screen-space anchors survived the
        // latest scroll/resize. A held grip can never jump to another row.
        let window = ui.ctx().screen_rect().size();
        if self.window != window {
            self.rows.clear();
            self.window = window;
        }
        self.rows.retain(|&key, row| {
            visuals.iter().any(|v| {
                !v.leaving
                    && v.slot.key == key
                    && cord(key, v.pose.rect.translate(offset), scale) == row.rect
            })
        });
        // Card bounds come from the last paint, before scrolling or advancing
        // the physics. This also protects the lifted edge of a hovered card.
        let spare = visuals
            .iter()
            .find(|v| v.slot.key == SlotKey::Empty)
            .map(|v| {
                spare_peg(v.pose.rect.translate(offset), self.middle_shift(), scale).expand(5.)
            });
        let right_limit = ui.clip_rect().right() - 16.;
        let blocked = |p: Pos2| {
            p.x >= right_limit
                || spare.is_some_and(|peg| peg.contains(p))
                || self.papers.iter().any(|face| face.covers(p))
        };
        let now = ui.input(|i| i.time);
        let mut owner = self
            .rows
            .iter()
            .find(|(_, r)| r.tug.held())
            .map(|(&k, _)| k);
        for v in visuals
            .iter()
            .filter(|v| !v.leaving && matches!(v.slot.key, SlotKey::Rope(_) | SlotKey::Empty))
        {
            let key = v.slot.key;
            let r = cord(key, v.pose.rect.translate(offset), scale);
            let row = self.rows.entry(key).or_insert_with(|| Row {
                rect: r,
                line: Line::default(),
                tug: Tug::default(),
                moving: false,
                pegs: Vec::with_capacity(4),
            });
            row.pegs.clear();
            for item in visuals.iter() {
                if let SlotKey::Card(id, index) = item.slot.key
                    && !item.leaving
                    && key == SlotKey::Rope(index)
                {
                    row.pegs
                        .push((id, item.pose.rect.center().x + offset.x - r.left()));
                }
            }
            let available = allowed && v.pose.rect == v.slot.rect && owner.is_none_or(|k| k == key);
            row.tug.input(ui, r, &mut row.line, available, 72., blocked);
            if row.tug.held() {
                owner = Some(key);
            }
            row.moving = row.line.update(now, r.width(), &row.pegs, None);
            if row.moving {
                ui.ctx().request_repaint();
            }
        }
        self.papers.clear();
        for v in visuals {
            v.pose = self.pose(*v, offset);
        }
    }

    fn middle_shift(&self) -> Vec2 {
        self.rows
            .get(&SlotKey::Empty)
            .map_or(Vec2::ZERO, |row| row.line.shift(row.rect.width() * 0.5))
    }

    pub(super) fn paint(&self, p: &Painter, art: &Art, key: SlotKey, bounds: Rect, scale: f32) {
        let r = cord(key, bounds, scale);
        if let Some(row) = self.rows.get(&key) {
            if row.moving || row.tug.held() {
                row.line.paint(p, &art.rope, r, &mut vec![]);
            } else {
                image(p, &art.rope, r);
            }
            row.tug.paint(p, r, &row.line);
        } else {
            image(p, &art.rope, r);
        }
        if key == SlotKey::Empty {
            image(p, &art.peg, spare_peg(bounds, self.middle_shift(), scale));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn frame(ctx: &Context, ropes: &mut Ropes, event: Option<Event>, dy: f32) -> (Vec2, bool) {
        let mut visuals = [
            (SlotKey::Rope(0), rect(-4., 21., 1008., 38.)),
            (SlotKey::Rope(1), rect(-4., 301., 1008., 38.)),
            (SlotKey::Card(5, 0), rect(98., 53., 264., 198.)),
        ]
        .map(|(key, r)| Visual {
            slot: Slot {
                key,
                rect: r,
                index: 0,
            },
            pose: Pose {
                rect: r,
                angle: 0.,
                peg_lift: 0.,
                peg_angle: 0.,
                opacity: 1.,
            },
            leaving: false,
        });
        let mut dragged = false;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(rect(0., 0., 1000., 580.)),
                events: event.into_iter().collect(),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let area = ScrollArea::vertical()
                        .scroll_source(ropes.scroll_source())
                        .show(ui, |ui| {
                            let offset = vec2(0., ui.max_rect().top() - dy);
                            ropes.update(ui, &mut visuals, offset, true, 1.);
                            let card = visuals[2].pose.rect.translate(offset);
                            ropes
                                .papers
                                .push(crate::card::Paper::new(card, visuals[2].pose.angle));
                            dragged = ui
                                .interact(card, Id::new("card"), Sense::click_and_drag())
                                .dragged();
                            ui.set_min_height(1210.);
                        });
                    assert_eq!(area.state.offset, Vec2::ZERO);
                });
            },
        );
        (visuals[2].pose.rect.min - visuals[2].slot.rect.min, dragged)
    }

    #[test]
    fn release_rebounds_then_restores_idle_positions_and_scroll() {
        let ctx = Context::default();
        let mut ropes = Ropes::default();
        frame(&ctx, &mut ropes, None, 0.);
        frame(&ctx, &mut ropes, Some(button(pos2(500., 55.), true)), 0.);
        let end = pos2(475., 113.);
        frame(&ctx, &mut ropes, Some(Event::PointerMoved(end)), 0.);
        for _ in 0..12 {
            frame(&ctx, &mut ropes, None, 0.);
        }
        let (delta, _) = frame(&ctx, &mut ropes, Some(button(end, false)), 0.);
        assert!(delta.y > 1.);
        assert!(ropes.scroll_source().drag);
        for _ in 0..360 {
            if !ropes.rows[&SlotKey::Rope(0)].moving {
                break;
            }
            frame(&ctx, &mut ropes, None, 0.);
        }
        assert!(!ropes.rows[&SlotKey::Rope(0)].moving);
        assert_eq!(frame(&ctx, &mut ropes, None, 0.).0, Vec2::ZERO);
    }

    #[test]
    fn pull_moves_only_its_row_and_loses_grip_on_scroll() {
        let ctx = Context::default();
        let mut ropes = Ropes::default();
        frame(&ctx, &mut ropes, None, 0.);
        frame(&ctx, &mut ropes, Some(button(pos2(500., 55.), true)), 0.);
        assert!(ropes.held());
        let drag = Event::PointerMoved(pos2(570., 125.));
        for _ in 0..15 {
            frame(&ctx, &mut ropes, Some(drag.clone()), 0.);
        }
        let (delta, _) = frame(&ctx, &mut ropes, None, 0.);
        assert!(delta.x > 1. && delta.y > 1.);
        assert!(!ropes.rows[&SlotKey::Rope(1)].moving);
        assert!(ropes.held());
        assert_eq!(frame(&ctx, &mut ropes, None, 10.).0, Vec2::ZERO);
        assert!(!ropes.held());
    }

    #[test]
    fn exposed_twine_does_not_steal_a_press_on_a_peg_or_card_edge() {
        let ctx = Context::default();
        let mut ropes = Ropes::default();
        frame(&ctx, &mut ropes, None, 0.);
        let peg = pos2(230., 46.);
        frame(&ctx, &mut ropes, Some(button(peg, true)), 0.);
        assert!(!ropes.held());
        frame(&ctx, &mut ropes, Some(button(peg, false)), 0.);
        frame(&ctx, &mut ropes, Some(button(pos2(330., 55.), true)), 0.);
        assert!(!ropes.held());
        let (delta, dragged) = frame(
            &ctx,
            &mut ropes,
            Some(Event::PointerMoved(pos2(500., 55.))),
            0.,
        );
        assert!(dragged);
        assert!(!ropes.held());
        assert_eq!(delta, Vec2::ZERO);
    }
}
