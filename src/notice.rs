//! Paint transient feedback from the live button geometry. A card can swing,
//! resize or scroll while a large image is being written to the clipboard.
use super::*;
use egui::{Color32, Id, Rect, Response, Shape, Stroke, Vec2, pos2, vec2};

pub(super) struct Toast {
    text: String,
    started: f64,
    error: bool,
    pub button: Option<Id>,
    pub origin: Option<Rect>,
}

impl Toast {
    pub fn new(text: impl Into<String>, started: f64, error: bool) -> Self {
        Self {
            text: text.into(),
            started,
            error,
            button: None,
            origin: None,
        }
    }

    fn target(&self, ctx: &Context) -> Option<Rect> {
        self.button.and_then(|id| anchor(ctx, id)).or_else(|| {
            // Detail controls may be gone by the time a clipboard write
            // finishes. Point to the card's own action strip, leaving its
            // buttons and the desktop paging controls below it accessible.
            let card = self.origin?;
            let strip = Rect::from_min_max(
                pos2(card.left(), card.bottom() - card.height() * 0.25),
                card.max,
            );
            let screen = ctx.screen_rect();
            Some(Rect::from_min_max(
                screen.clamp(strip.min),
                screen.clamp(strip.max),
            ))
        })
    }
}

// Avoid showing “复制” over the confirmation while the mouse stays still.
fn active(ctx: &Context) -> Id {
    ctx.viewport_id().0.with("notice-button")
}

pub(super) fn describes(button: &Response) -> bool {
    let key = active(&button.ctx);
    let now = button.ctx.input(|i| i.time);
    button
        .ctx
        .data(|data| data.get_temp::<(Id, f64)>(key))
        .is_some_and(|(id, until)| id == button.id && now < until)
}

fn anchor(ctx: &Context, id: Id) -> Option<Rect> {
    let button = ctx.read_response(id)?;
    let transform = ctx
        .layer_transform_to_global(button.layer_id)
        .unwrap_or_default();
    let visible = (transform * button.interact_rect).intersect(ctx.screen_rect());
    (button.enabled() && visible.is_positive()).then_some(visible)
}

fn fit(screen: Rect, center: egui::Pos2, size: Vec2) -> Rect {
    let max = screen.min.max(screen.max - size);
    Rect::from_min_size((center - size * 0.5).clamp(screen.min, max), size)
}

fn placement(screen: Rect, button: Rect, size: Vec2, lift: f32, scale: f32) -> (Rect, f32) {
    let above = button.top() - screen.top();
    let below = screen.bottom() - button.bottom();
    let sign = if above >= size.y + 10. * scale || above >= below {
        -1.
    } else {
        1.
    };
    let c = button.center()
        + vec2(
            0.,
            sign * (button.height() * 0.5 + (9. + lift) * scale + size.y * 0.5),
        );
    (fit(screen, c, size), sign)
}

impl App {
    pub(super) fn notify(&mut self, ctx: &Context, immersive: bool) -> Option<Rect> {
        let toast = self.tools.toast.as_ref()?;
        let key = active(ctx);
        let duration = Duration::from_millis(if toast.error { 4200 } else { 1600 });
        let age = Duration::from_secs_f64((self.clock - toast.started).max(0.));
        let target = toast.target(ctx);
        let left = duration.saturating_sub(age);
        // When the user pages away, never show success on the replacement card.
        if left.is_zero() || (toast.button.is_some() && target.is_none() && !toast.error) {
            ctx.data_mut(|data| data.remove::<(Id, f64)>(key));
            self.tools.toast = None;
            return None;
        }
        ctx.data_mut(|data| {
            if let Some(id) = toast.button {
                data.insert_temp(key, (id, toast.started + duration.as_secs_f64()));
            } else {
                data.remove::<(Id, f64)>(key);
            }
        });
        let animated = motion::enabled(ctx);
        let (enter, exit) = if animated {
            (
                motion::ease_out(age.as_secs_f32() / 0.18),
                1. - motion::smooth(left.as_secs_f32() / 0.18),
            )
        } else {
            (1., 0.)
        };
        let mut p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, "toast".into()));
        p.set_opacity(enter * (1. - exit));
        let screen = ctx.screen_rect().shrink(8.);
        let local = target.is_some();
        // Anchors are already in screen coordinates. Scale only the bubble
        // and lay out glyphs at their final size to keep small text sharp.
        let scale = if local { self.card_panel_scale() } else { 1. };
        let (pad, font_size, width) = if local {
            (
                vec2(45., 15.) * scale,
                (13.5 * scale).max(11.),
                320. * scale,
            )
        } else if immersive {
            let room = (screen.width() - desk::GUTTER) * 0.5 - 166.;
            (vec2(66., 24.), 15., room.clamp(96., 650.))
        } else {
            (vec2(66., 24.), 15., 650.)
        };
        let text = p.layout(
            toast.text.clone(),
            font(font_size),
            WHITE,
            (screen.width() - pad.x).clamp(1., width),
        );
        let size = text.size() + pad;
        let bg = if toast.error { RED } else { rgb(0x21344c) };
        let lift = exit - (1. - enter);
        let mut tail = None;
        let bounds = if let Some(target) = target {
            let (area, sign) = placement(screen, target, size, lift * 4., scale);
            let inset = 14. * scale;
            let tip = 6. * scale;
            let x = target
                .center()
                .x
                .clamp(area.left() + inset, area.right() - inset);
            let y = area.center().y - sign * (0.5 * size.y - 1.);
            tail = Some(Shape::convex_polygon(
                vec![pos2(x - tip, y), pos2(x, y - sign * tip), pos2(x + tip, y)],
                bg,
                Stroke::NONE,
            ));
            area
        } else {
            let center = if immersive {
                // Keep the paging controls in the middle of the strip clear.
                pos2(
                    screen.left() + size.x * 0.5 + 10.,
                    desk::HEIGHT * self.store.data.rope_scale() - 34.,
                )
            } else {
                screen.center_bottom() - vec2(0., 74.)
            };
            fit(screen, center - vec2(0., lift * 9.), size)
        };
        let radius = if local {
            (11. * scale).round() as u8
        } else {
            21
        };
        p.add(
            egui::Shadow {
                offset: [0, 4],
                blur: 12,
                spread: 0,
                color: Color32::from_black_alpha(40),
            }
            .as_shape(bounds, radius),
        );
        if let Some(tail) = tail {
            p.add(tail);
        }
        p.rect_filled(bounds, radius, bg);
        icon(
            &p,
            if toast.error {
                "circle-alert"
            } else {
                "circle-check"
            },
            bounds.left_center() + vec2(if local { 18. * scale } else { 23. }, 0.),
            if local { 16. * scale } else { 19. },
            if toast.error { WHITE } else { rgb(0x74eaba) },
        );
        p.galley(
            bounds.center() - text.size() / 2. + vec2(10. * scale, 0.),
            text,
            WHITE,
        );
        if animated && (enter < 1. || left.as_secs_f32() <= 0.18) {
            ctx.request_repaint()
        } else {
            ctx.request_repaint_after(left.saturating_sub(if animated {
                Duration::from_millis(180)
            } else {
                Duration::ZERO
            }));
        }
        // Only Windows uses the input region to clip pixels. On macOS and
        // Linux even the painted bubble can pass clicks through to the desktop.
        cfg!(windows).then(|| bounds.expand(10.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{CentralPanel, Frame, LayerId, Pos2, RawInput, Sense, UiBuilder, ViewportId};

    #[test]
    fn notices_flip_at_the_top_and_clear_the_button_at_both_edges() {
        let area = Rect::from_min_size(pos2(8., 8.), vec2(832., 196.));
        for x in [22., 510., 824.] {
            for (y, side) in [(28., 1.), (178., -1.)] {
                let button = Rect::from_center_size(pos2(x, y), Vec2::splat(30.));
                for lift in [-4., 0., 4.] {
                    let (bounds, sign) = placement(area, button, vec2(184., 42.), lift, 1.);
                    assert_eq!(sign, side);
                    assert!(area.contains_rect(bounds));
                    assert!(!button.intersects(bounds));
                    assert!(bounds.x_range().contains(x));
                }
            }
        }
    }

    #[test]
    fn closing_detail_keeps_feedback_near_the_card_while_the_strip_shrinks() {
        let ctx = Context::default();
        for scale in [0.7, 1., 1.4] {
            for x in [144., 1110.] {
                let card = Rect::from_min_size(
                    pos2(x - 93. * scale, 55. * scale),
                    vec2(186., 184.) * scale,
                );
                let mut toast = Toast::new("已复制到剪贴板", 0., false);
                toast.origin = Some(card);
                toast.button = Some(Id::new("dismissed-detail"));
                let mut previous = None;
                for height in [900., desk::HEIGHT * scale] {
                    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1440., height));
                    let input = RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    };
                    let _ = ctx.run(input, |ctx| {
                        let strip = toast.target(ctx).unwrap();
                        let factor = scale.min(1.);
                        let (area, sign) = placement(
                            screen.shrink(8.),
                            strip,
                            vec2(174., 36.) * factor,
                            0.,
                            factor,
                        );
                        assert!((strip.top() - area.bottom() - 9. * factor).abs() < 0.001);
                        assert!((area.center().x - x).abs() < 0.001);
                        assert_eq!(sign, -1.);
                        assert!(screen.contains_rect(area));
                        assert!(card.contains(area.center()));
                        assert!(!area.intersects(strip));
                        if let Some(before) = previous {
                            assert_eq!(area, before);
                        }
                        previous = Some(area);
                    });
                }
            }
        }
    }

    #[test]
    fn delayed_copy_tracks_the_live_scaled_button_only_in_its_own_window() {
        let ctx = Context::default();
        let id = Id::new("copy");
        let button = Rect::from_center_size(pos2(300., 150.), Vec2::splat(30.));
        let repaint = |viewport_id, scale, y| {
            let mut input = RawInput {
                viewport_id,
                ..Default::default()
            };
            input.viewports.entry(viewport_id).or_default();
            let transform = egui::emath::TSTransform::new(vec2(10., y), scale);
            let mut found = None;
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    if viewport_id == ViewportId::ROOT {
                        let layer = LayerId::new(ui.layer_id().order, Id::new("scaled-layer"));
                        ctx.set_sublayer(ui.layer_id(), layer);
                        ctx.set_transform_layer(layer, transform);
                        let tile = ui.new_child(
                            UiBuilder::new()
                                .layer_id(layer)
                                .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(700., 300.))),
                        );
                        tile.interact(button, id, Sense::click());
                    }
                    let mut toast = Toast::new("已复制到剪贴板", 0., false);
                    toast.button = Some(id);
                    found = toast.target(ctx);
                    if viewport_id == ViewportId::ROOT {
                        toast.origin = Some(Rect::from_min_size(Pos2::ZERO, vec2(90., 80.)));
                        assert_eq!(toast.target(ctx), found);
                    }
                });
            });
            found
        };
        assert_eq!(
            repaint(ViewportId::ROOT, 0.7, 5.).unwrap().center(),
            pos2(220., 110.)
        );
        assert_eq!(
            repaint(ViewportId::ROOT, 1.4, 14.).unwrap().center(),
            pos2(430., 224.)
        );
        assert_eq!(repaint(ViewportId::from_hash_of("library"), 1., 0.), None);
    }
}
