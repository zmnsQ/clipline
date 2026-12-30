//! Card controls stay in the same viewport as their paper. Coordinates
//! include the actual rope scale, viewport scroll and current swing.
use super::*;

const GAP: f32 = 13.;
const PADDING: f32 = 18.;

#[derive(Clone, Copy)]
pub(crate) struct Placement {
    pub bounds: Rect,
    normal: Vec2,
    card: Rect,
    padding: f32,
    to_screen: emath::TSTransform,
}

impl Placement {
    fn new(screen: Rect, card: Rect, desired: Vec2, minimum: Vec2) -> Self {
        let safe = screen.shrink(14.);
        let size = desired.min(safe.size());
        let below = safe.bottom() - card.bottom() - GAP;
        let above = card.top() - safe.top() - GAP;
        let right = safe.right() - card.right() - GAP;
        let left = card.left() - safe.left() - GAP;
        let vertical = below.max(above);
        let horizontal = right.max(left);
        // On the desktop keep the other cards available. On a short row
        // prefer the free side to covering the paper with a large preview.
        let (normal, size) = if vertical >= minimum.y
            || (horizontal < minimum.x && vertical / size.y >= horizontal / size.x)
        {
            let dir = if below >= size.y || below >= above {
                Vec2::Y
            } else {
                -Vec2::Y
            };
            (dir, vec2(size.x, size.y.min(vertical.max(minimum.y))))
        } else {
            let dir = if right >= left { Vec2::X } else { -Vec2::X };
            (dir, vec2(size.x.min(horizontal.max(minimum.x)), size.y))
        };
        let size = size.min(safe.size()).round();
        let mut center = card.center() + normal * ((card.size() + size) * 0.5 + Vec2::splat(GAP));
        // Keep a shoulder of the panel aligned with the paper. Bias it
        // outwards, so neighbouring cards don't all open in the middle.
        if normal.y != 0. {
            let room = (size.x - card.width()).max(0.) * 0.5;
            let left = card.center().x <= screen.center().x + 24.;
            center.x += if left { -1. } else { 1. } * room.min(104.);
        } else {
            let room = (size.y - card.height() * 0.5).max(0.) * 0.5;
            let above = card.center().y <= screen.center().y + 24.;
            center.y += if above { -1. } else { 1. } * room.min(96.);
        }
        let min = (center - size * 0.5).clamp(safe.min, (safe.max - size).max(safe.min));
        Self {
            bounds: Rect::from_min_size(min.round(), size),
            normal,
            card,
            padding: PADDING,
            to_screen: emath::TSTransform::IDENTITY,
        }
    }

    pub fn editor(screen: Rect, card: Rect, scale: f32) -> Rect {
        // Reduce the canvas footprint with the line. Keep full size drawing
        // tools and native image coordinates even on a compact desktop.
        let desired = (screen.size() * vec2(0.55, 0.59)).min(vec2(810., 590.)) * scale;
        let desired = desired.max(vec2(550., 400.));
        Self::new(screen, card, desired, vec2(550., 400.)).bounds
    }

    pub fn for_dialog(screen: Rect, card: Rect, dialog: &Dialog, kind: Kind, scale: f32) -> Self {
        let (size, min) = match dialog {
            Dialog::CardMenu(_) => {
                let size = card_menu::size(kind);
                (size, size)
            }
            Dialog::Remove(_) => (vec2(384., 194.), vec2(384., 194.)),
            Dialog::Write { .. } => (vec2(464., 402.), vec2(444., 402.)),
            _ if kind.image() => (vec2(502., 356.), vec2(448., 296.)),
            _ if kind == Kind::File => (vec2(534., 354.), vec2(532., 354.)),
            _ => (vec2(450., 276.), vec2(450., 248.)),
        };
        // Fit and paint in one local coordinate system, just like the
        // paper itself. Keep only the native hit mask and outside clicks
        // in viewport points.
        let to_screen = emath::TSTransform::from_scaling(scale);
        let local = to_screen.inverse();
        let mut popup = Self::new(local * screen, local * card, size, min);
        if matches!(dialog, Dialog::CardMenu(_)) {
            popup.padding = card_menu::PADDING;
        }
        popup.to_screen = to_screen;
        popup
    }

    pub fn show(
        &self,
        ctx: &Context,
        id: Id,
        alpha: f32,
        lock: bool,
        closing: bool,
        content: impl FnOnce(&mut Ui, Vec2) -> bool,
    ) -> (bool, Rect) {
        let shift = -self.normal * (7. * (1. - alpha));
        let area = Area::new(id)
            .order(Order::Foreground)
            .fixed_pos(self.bounds.min + shift)
            .default_size(self.bounds.size())
            .movable(false)
            .constrain_to(self.to_screen.inverse() * ctx.screen_rect())
            .constrain(false)
            .fade_in(false)
            .sense(Sense::click());
        ctx.set_transform_layer(area.layer(), self.to_screen);
        if lock {
            ctx.memory_mut(|m| m.set_modal_layer(area.layer()));
        }
        let shown = area.show(ctx, |ui| {
            if ui.is_sizing_pass() {
                ctx.request_discard("measure attached card");
            }
            if closing {
                ui.disable();
            }
            ui.set_opacity(alpha);
            let bounds = Rect::from_min_size(ui.min_rect().min, self.bounds.size());
            ui.set_min_size(bounds.size());
            let p = ui.painter();
            let shadow = Shadow {
                offset: [0, 6],
                blur: 22,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(15, 33, 65, 52),
            };
            p.add(shadow.as_shape(bounds, 18));
            p.rect_filled(bounds, 18, WHITE);
            p.rect_stroke(
                bounds,
                18,
                Stroke::new(1_f32, rgb(0xe0e8f1)),
                StrokeKind::Inside,
            );
            let inset = bounds.shrink(26.);
            let target = inset.clamp(self.card.center());
            let edge = if self.normal.y != 0. {
                pos2(
                    target.x,
                    bounds.center().y - self.normal.y * bounds.height() * 0.5,
                )
            } else {
                pos2(
                    bounds.center().x - self.normal.x * bounds.width() * 0.5,
                    target.y,
                )
            };
            let tangent = self.normal.rot90() * 10.;
            let foot = edge + self.normal;
            let tip = edge - self.normal * 8.;
            let points = vec![foot - tangent, tip, foot + tangent];
            p.add(Shape::convex_polygon(points.clone(), WHITE, Stroke::NONE));
            p.add(Shape::line(points, Stroke::new(1_f32, rgb(0xe0e8f1))));
            let r = bounds.shrink(self.padding);
            ui.scope_builder(UiBuilder::new().max_rect(r), |ui| content(ui, r.size()))
                .inner
        });
        (shown.inner, self.to_screen * shown.response.rect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neighbouring_cards_open_on_their_own_side_even_on_short_screens() {
        let screen = rect(0., 0., 1440., 620.);
        for x in [610., 830.] {
            let card = Rect::from_center_size(pos2(x, 133.), vec2(210., 184.));
            let panel = Placement::for_dialog(screen, card, &Dialog::Detail(1), Kind::Image, 1.);
            assert!(panel.bounds.top() > card.bottom());
            assert!(panel.bounds.x_range().contains(x));
            assert!((panel.bounds.center().x - screen.center().x).abs() >= 200.);
        }
    }

    #[test]
    fn popup_paint_and_hit_bounds_shrink_together_on_a_compact_line() {
        let screen = rect(0., 0., 1600., 960.);
        let card = rect(1210., 46., 180., 166.);
        for (dialog, kind, width) in [
            (Dialog::CardMenu(1), Kind::Image, 190.),
            (Dialog::CardMenu(1), Kind::Text, 190.),
            (Dialog::Detail(1), Kind::Image, 502.),
            (Dialog::Detail(1), Kind::Text, 450.),
            (Dialog::Remove(Remove::One(1)), Kind::Text, 384.),
            (
                Dialog::Write {
                    edit: Some(1),
                    text: String::new(),
                    color: 0,
                    focus: true,
                },
                Kind::Text,
                464.,
            ),
        ] {
            for scale in [0.7, 0.85, 1.] {
                let panel = Placement::for_dialog(screen, card, &dialog, kind, scale);
                let global = panel.to_screen * panel.bounds;
                assert!((global.width() - width * scale).abs() < 0.01);
                assert!(screen.contains_rect(global));
                let control = panel.bounds.right_top() + vec2(-24., 24.);
                let point = panel.to_screen * control;
                assert!(global.contains(point));
                assert!((panel.to_screen.inverse() * point).distance(control) < 0.01);
            }
        }
    }

    #[test]
    fn anchored_at_each_card_and_inside_both_viewports() {
        for size in [
            vec2(850., 600.),
            vec2(1280., 720.),
            vec2(1440., 900.),
            vec2(1920., 1080.),
        ] {
            let screen = Rect::from_min_size(Pos2::ZERO, size);
            for scale in [0.7, 1., 1.4] {
                let w = 210. * scale;
                for x in [14., size.x * 0.5 - w / 2., size.x - w - 14.] {
                    for y in [32. * scale, size.y - 184. * scale - 52.] {
                        let card = rect(x, y, w, 184. * scale);
                        for kind in [Kind::Image, Kind::Text, Kind::File, Kind::Link] {
                            let popup = Placement::for_dialog(
                                screen,
                                card,
                                &Dialog::Detail(1),
                                kind,
                                scale.min(1.),
                            );
                            let bounds = popup.to_screen * popup.bounds;
                            assert!(screen.contains_rect(bounds));
                            assert!(
                                bounds.distance_to_pos(card.center())
                                    <= card.size().max_elem() * 0.5 + GAP + 1.
                            );
                            if size.x >= 1280. {
                                assert!(!bounds.intersects(card));
                            }
                        }
                        let ed = Placement::editor(screen, card, scale.min(1.));
                        assert!(
                            screen.contains_rect(ed) && ed.width() >= 550. && ed.height() >= 400.
                        );
                    }
                }
            }
        }
    }
}
