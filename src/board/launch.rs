//! A small, interactive companion in the board footer. Only the illustration
//! rises into unused space. A full board always keeps every paper draggable.
use super::*;
use std::{f32::consts::PI, time::Duration};

const WIDTH: f32 = 245.;

pub(super) fn height(short: bool, list: bool) -> f32 {
    match (short, list) {
        (true, true) => 39.,
        (false, true) => 48.,
        (true, false) => 60.,
        (false, false) => 70.,
    }
}

pub(super) fn reserve(list: bool) -> f32 {
    if list { 0. } else { WIDTH + 24. }
}

pub(super) fn id(ctx: &Context) -> Id {
    ctx.viewport_id().0.with("board-desktop-corner")
}

fn plaque(screen: Rect, side: f32, top: f32) -> Rect {
    let h = screen.bottom() - top;
    rect(
        screen.right() - side.min(64.) - WIDTH,
        top + 5.,
        WIDTH,
        h - 14.,
    )
}

// A brief greeting on entry, then one blink every 15 seconds. In between,
// don't keep painting the whole library just to animate one companion.
fn greeting(ctx: &Context, key: Id, awake: bool) -> (f32, f32) {
    if !awake || !motion::enabled(ctx) || !ctx.input(|i| i.focused) {
        return (0., 0.);
    }
    let now = ctx.input(|i| i.time);
    let age = ctx.data_mut(|d| now - *d.get_temp_mut_or_insert_with(key, || now));
    let phase = age.rem_euclid(15.);
    if phase < 0.78 {
        ctx.request_repaint_after(Duration::from_millis(32));
        let leap = (PI * motion::smooth((phase as f32 - 0.09) / 0.62)).sin();
        let blink = (1. - ((phase as f32 - 0.24) / 0.095).abs()).max(0.);
        if age < 1. { (leap, 0.) } else { (0., blink) }
    } else {
        ctx.request_repaint_after(Duration::from_secs_f64(15. - phase));
        (0., 0.)
    }
}

// Two tiny, separately hinged snapshots give the companion a little
// clothesline to perch behind. The pegs use the board's own texture.
fn line(p: &Painter, art: &Art, foot: Pos2, swing: f32, sag: f32) {
    let point = |t: f32| foot + vec2(43. * t, -7. + (6. + sag) * (1. - t * t));
    let path = (-10..=10).map(|i| point(i as f32 / 10.)).collect();
    p.add(Shape::line(path, Stroke::new(1.5_f32, rgb(0xc48a53))));
    for (side, color) in [(-1., rgb(0x52bfbd)), (1., rgb(0x7591fb))] {
        let hook = point(side * 0.73);
        let rot = Rotation {
            origin: hook,
            angle: side * 0.15 + swing * (0.42 + side * 0.12),
        };
        let note = Rect::from_min_size(hook - vec2(7., 1.), vec2(14., 15.));
        rot.paper(p, note, 2., WHITE, Stroke::new(0.75_f32, rgb(0xc7d4eb)));
        rot.paper(
            p,
            note.shrink(1.6).translate(vec2(0., -0.7)),
            1.,
            color,
            Stroke::NONE,
        );
        p.circle_filled(rot.at(hook + vec2(2., 3.)), 1.6, white(238));
        rot.quad(
            p,
            &art.peg,
            Rect::from_center_size(hook - vec2(0., 2.), vec2(5.5, 13.)),
            rect(0., 0., 1., 1.),
            WHITE,
        );
    }
}

impl App {
    pub(super) fn launch_corner(&mut self, ui: &Ui, side: f32, top: f32, room: bool) {
        let ctx = ui.ctx();
        let key = id(ctx);
        let active = self.store.data.immersive;
        let blocked = self.tools.busy()
            || self.outgoing.active()
            || self.ropes.held()
            || Popup::is_any_open(ctx)
            || self.selection.is_some();
        let plate = plaque(ui.max_rect(), side, top);
        // Keep a fixed target throughout hover and press. Only the left
        // part above the plate belongs to the pet when it pops up.
        let rise = glide(ctx, key.with("room"), if room { 55. } else { 0. }, 0.26);
        let head = rect(plate.left(), plate.top() - rise - 8., 94., rise + 8.);
        let action = if active {
            "从桌面收起"
        } else {
            "带到桌面"
        };
        let mut tap = ui.interact(
            plate,
            key,
            if blocked {
                Sense::hover()
            } else {
                Sense::click()
            },
        );
        if room && !blocked {
            // Keep a single tab stop even though the pointer target is L-shaped.
            tap |= ui.interact(head, key.with("head"), Sense::CLICK);
        }
        if !blocked {
            tap = tap.on_hover_cursor(CursorIcon::PointingHand);
        }
        tap.widget_info(|| {
            WidgetInfo::labeled(
                WidgetType::Button,
                !blocked,
                format!("桌宠与晾衣绳，{action}"),
            )
        });
        let over = !blocked && (tap.hovered() || tap.has_focus());
        let hot = hover(ctx, key.with("hot"), over);
        let down = motion::fade(
            ctx,
            key.with("press"),
            tap.is_pointer_button_down_on(),
            0.085,
        );
        let animated = motion::enabled(ctx);
        let lift = if animated { hot * 2. - down * 3. } else { 0. };
        let lag = hot - motion::fade(ctx, key.with("sway"), over, 0.42);
        let (wave, blink) = greeting(ctx, key.with("greet"), !blocked && !over);
        let bounce = (wave + lag).clamp(-0.5, 1.);
        let accent = if active { rgb(0x138279) } else { rgb(0x4559dc) };
        let face = plate.translate(vec2(0., -lift));
        let p = ui.painter();
        p.add(
            Shadow {
                offset: [0, 3],
                blur: 13,
                spread: 0,
                color: accent.gamma_multiply((0.13 + 0.08 * hot) * (1. - down)),
            }
            .as_shape(face, 16),
        );
        let tint = mix(WHITE, accent, 0.13 + hot * 0.05);
        entry_background(p, face, tint, WHITE);
        p.rect_stroke(
            face,
            16,
            Stroke::new(1_f32, mix(WHITE, accent, 0.42 * hot)),
            StrokeKind::Inside,
        );

        let foot = pos2(face.left() + 47., face.bottom() - 13.);
        let size = face.height() - 14. + rise;
        let jump = if animated {
            bounce * (2. + rise * 0.12) + hot * 1.5 - down * 2.
        } else {
            0.
        };
        let c = foot - vec2(0., size * 0.45 + jump);
        let look = if animated {
            ctx.pointer_hover_pos().map_or(Vec2::ZERO, |point| {
                ((point - c) / 52.).clamp(Vec2::splat(-1.), Vec2::splat(1.)) * hot
            })
        } else {
            Vec2::ZERO
        };
        pet::paint(
            p,
            self.store.data.pet,
            c,
            size,
            pet::Pose {
                look,
                blink,
                welcome: hot.max(wave),
                cheer: down,
                wag: 2.6 * bounce,
                ..Default::default()
            },
        );
        line(p, &self.art, foot, bounce, down * 2. - bounce);
        glint(p, c + vec2(-35., -size * 0.22), 4.3 + bounce, rgb(0xffaf30));
        glint(p, c + vec2(35., -size * 0.26), 3. + hot * 1.3, accent);
        let text = face.left_center() + vec2(96., 0.);
        p.text(
            text - vec2(0., 9.),
            Align2::LEFT_CENTER,
            "桌宠与晾衣绳",
            bold(15.5),
            INK,
        );
        label(p, text + vec2(0., 10.), action, 12.5, accent);
        let arrow = face.right_center() - vec2(27., 0.);
        p.circle_filled(arrow, 16. + hot - down, mix(accent, INK, down * 0.15));
        let sign = if active { -1. } else { 1. };
        let dir = vec2(sign, -sign);
        let origin = arrow + dir * lift * 0.55;
        let stroke = Stroke::new(1.85_f32, WHITE);
        p.line_segment([origin - dir * 5., origin + dir * 5.], stroke);
        p.add(Shape::line(
            vec![
                origin - Vec2::splat(sign * 5.),
                origin + dir * 5.,
                origin + Vec2::splat(sign * 5.),
            ],
            stroke,
        ));

        if !blocked && tap.clicked() {
            self.switch_mode(ctx, !active);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_rows_and_footer_keys_stay_clear_of_the_launch_control() {
        for (w, h) in [(850., 600.), (1340., 860.), (3840., 2160.)] {
            let screen = rect(0., 0., w, h);
            let side = ((w - 1500.) / 2.).max(0.044 * w);
            let top = h - height(h < 765., false);
            let face = plaque(screen, side, top);
            assert!(screen.contains_rect(face.expand(4.)));
            assert!(face.top() - 4. >= top);
            assert!(w - side - reserve(false) + 20. < face.left());
            assert!(face.left() > side + 260.);
            assert_eq!(reserve(true), 0.);
        }
    }
}
