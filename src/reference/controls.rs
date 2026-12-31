//! A single anchored control strip on the visible side of the image. Slider gestures belong
//! to this viewport, including when the pointer leaves the visible strip.
use super::*;

impl Photo {
    pub(super) fn controls(&mut self, ui: &Ui, bar: Rect, alpha: f32, input: &mut Input) -> bool {
        let id = ui.ctx().viewport_id().0;
        // At the top edge the image may grow under the stationary controls.
        let mut p = ui
            .painter()
            .clone()
            .with_layer_id(LayerId::new(Order::Foreground, id.with("pin-controls")));
        p.set_opacity(alpha);
        let at = |x| pos2(bar.left() + x, bar.center().y);
        if !platform::desktop::clips_drawing() {
            p.add(
                Shadow {
                    offset: [0, 3],
                    blur: 10,
                    spread: 0,
                    color: Color32::from_black_alpha(46),
                }
                .as_shape(bar, 22),
            );
        }
        p.rect_filled(bar, 22, white(249));
        p.rect_stroke(bar, 22, Stroke::new(1_f32, WHITE), StrokeKind::Inside);
        for x in [251., 397.] {
            let c = at(x);
            p.line_segment(
                [c - vec2(0., 9.), c + vec2(0., 9.)],
                Stroke::new(1_f32, EDGE),
            );
        }
        for (name, x, w) in [
            ("minus", 21., 28.),
            ("plus", 144., 28.),
            ("reset", 225., 28.),
            ("x", 418., 28.),
        ] {
            let hit = Rect::from_center_size(at(x), vec2(w, 28.));
            let res = area(
                ui,
                (id, name),
                hit,
                if name == "reset" {
                    "恢复到 100% (0)"
                } else {
                    ""
                },
            );
            let hot = motion::hover(ui.ctx(), res.id.with("hot"), res.hovered());
            let down = motion::fade(
                ui.ctx(),
                res.id.with("down"),
                res.is_pointer_button_down_on(),
                0.07,
            );
            let tint = if name == "x" { RED } else { BLUE };
            let bg = if name == "reset" {
                FAINT
            } else {
                Color32::TRANSPARENT
            };
            p.rect_filled(
                hit.shrink(down),
                14,
                motion::mix(bg, tint.gamma_multiply(0.19), hot),
            );
            if name == "reset" {
                icon(&p, "rotate-ccw", hit.center(), 16.5 + hot - down, BLUE);
            } else {
                icon(
                    &p,
                    name,
                    hit.center(),
                    17. + hot - 2. * down,
                    motion::mix(INK, tint, hot),
                );
            }
            if res.clicked() {
                match name {
                    "minus" => input.steps -= 1.,
                    "plus" => input.steps += 1.,
                    "reset" => input.reset = true,
                    _ => input.close = true,
                }
            }
        }
        let zoom = slider(
            ui,
            &p,
            id.with("scale-track"),
            at(43.),
            80.,
            &mut self.zoom,
            self.limits,
        );
        ui.interact(
            Rect::from_center_size(at(184.), vec2(49., 36.)),
            id.with("move-reference"),
            Sense::drag(),
        )
        .on_hover_cursor(CursorIcon::Grab);
        centered(
            &p,
            at(184.),
            &format!("{:.0}%", self.shown_zoom * 100.),
            12.5,
            INK,
        );
        icon(&p, "eye", at(268.), 16., SUB);
        let opacity = slider(
            ui,
            &p,
            id.with("opacity"),
            at(286.),
            61.,
            &mut self.opacity,
            [MIN_OPACITY, 100.],
        );
        let reset = area(
            ui,
            (id, "opacity-reset"),
            Rect::from_center_size(at(372.), vec2(34., 30.)),
            "",
        );
        if reset.clicked() {
            self.opacity = 100.;
        }
        centered(
            &p,
            at(372.),
            &format!("{:.0}%", self.shown_opacity),
            11.5,
            BLUE,
        );
        zoom || opacity
    }
}

pub(crate) fn slider(
    ui: &Ui,
    p: &Painter,
    id: Id,
    start: Pos2,
    width: f32,
    value: &mut f32,
    limits: [f32; 2],
) -> bool {
    let end = start + vec2(width, 0.);
    let hit = Rect::from_two_pos(start, end).expand2(vec2(7., 15.));
    let slider = ui
        .interact(hit, id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    let active = slider.is_pointer_button_down_on() || slider.dragged();
    let [min, max] = limits;
    if max > min {
        if (active || slider.clicked() || slider.drag_stopped())
            && let Some(pos) = slider.interact_pointer_pos()
        {
            *value = remap_clamp(pos.x, start.x..=end.x, min..=max);
            slider.request_focus();
        }
        if slider.has_focus() {
            let change = ui.input_mut(|i| {
                i32::from(i.consume_key(Modifiers::NONE, Key::ArrowRight))
                    - i32::from(i.consume_key(Modifiers::NONE, Key::ArrowLeft))
            });
            let step = if max > 10. { 1. } else { 0.01 };
            *value = (*value + change as f32 * step).clamp(min, max);
        }
    }
    let x = if max > min {
        remap_clamp(*value, min..=max, start.x..=end.x)
    } else {
        end.x
    };
    let knob = pos2(x, start.y);
    let t = motion::hover(ui.ctx(), id.with("hover"), slider.hovered() || active);
    p.line_segment([start, end], Stroke::new(4_f32, EDGE));
    p.line_segment([start, knob], Stroke::new(4_f32, BLUE));
    p.circle_filled(knob, 10., BLUE.gamma_multiply(0.14 * t));
    p.circle_filled(knob, 6.3 + t, BLUE);
    p.circle_filled(knob, 4.2 + t, WHITE);
    active
}
