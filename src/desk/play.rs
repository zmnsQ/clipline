//! Short, event-driven play sequences. No background animation timer.
use super::*;
use crate::motion::{hover, mix, smooth};

pub const DURATION: f32 = 2.25;

#[derive(Default)]
pub struct Fetch {
    pub run: Vec2,
    pub ball: Option<Pos2>,
    pub size: f32,
    pub tilt: f32,
    pub floor: f32,
}

fn arc(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    4. * t * (1. - t)
}

// Throw towards the roomier side of the work area, bounce twice, pick
// the toy up, then return with shorter strides.
pub fn fetch(at: Pos2, width: f32, t: f32, target: Option<Pos2>) -> Fetch {
    if !(0.0..DURATION).contains(&t) {
        return Fetch::default();
    }
    let sign = if at.x > width * 0.5 { -1. } else { 1. };
    let distance = (width * 0.225).min(304.);
    let delta = target.map_or(vec2(sign * distance, 0.), |pos| pos - at - vec2(0., 43.));
    let dir = delta.x.signum();
    let out = smooth(
        (t - if target.is_some() { 0.06 } else { 0.28 })
            / if target.is_some() { 0.97 } else { 0.75 },
    );
    let back = smooth((t - 1.24) / 0.80);
    let progress = out - back;
    let run = delta * progress;
    let strides = (delta.length() / 66.).clamp(2., 6.);
    let stride = (progress * strides * std::f32::consts::PI).sin().abs() * arc(progress).sqrt();
    let dip = arc((t - 0.96) / 0.28);
    let offset = run + vec2(0., -stride * 21. + dip * 6.);
    let floor = at.y + 51.;
    let grasp = at + delta + vec2(dir * 16., 51.);
    let ball = if t >= 0.99 {
        let collect = smooth((t - 0.99) / 0.21);
        target
            .unwrap_or(grasp)
            .lerp(at + offset + vec2(0., 31.), collect)
    } else if let Some(place) = target {
        place - vec2(0., 14. * arc(t / 0.25) + 5. * arc((t - 0.25) / 0.16))
    } else {
        let y = if t < 0.52 {
            floor - 99. * arc(t / 0.52) - 20. * (1. - t / 0.52)
        } else if t < 0.81 {
            floor - 32. * arc((t - 0.52) / 0.29)
        } else {
            floor - 11. * arc((t - 0.81) / 0.18)
        };
        pos2(
            at.x + dir * (distance + 16.) * (1. - (1. - t / 0.99).powi(2)),
            y,
        )
    };
    Fetch {
        run: offset,
        floor: run.y,
        ball: Some(ball),
        size: 15.
            * (if target.is_none() {
                smooth(t / 0.1)
            } else {
                1.
            })
            * (1. - smooth((t - 1.98) / 0.25)),
        tilt: dir * stride * if t < 1.1 { 1. } else { -1. },
    }
}

pub fn toy(p: &Painter, at: Pos2, r: f32, angle: f32) {
    if r < 0.5 {
        return;
    }
    p.circle_filled(at, r, rgb(0xfd8757));
    p.circle_filled(at - vec2(0.10, 0.13) * r, r * 0.84, rgb(0xffad64));
    for side in [-1., 1.] {
        let pts = (0..=14)
            .map(|i| {
                let h = (i as f32 / 7. - 1.) * 0.83;
                at + emath::Rot2::from_angle(angle) * vec2(side * (0.30 + h * h * 0.34), h) * r
            })
            .collect();
        p.add(Shape::line(pts, Stroke::new(r * 0.134, WHITE)));
    }
    p.circle_filled(at - vec2(0.38, 0.49) * r, r * 0.11, white(190));
}

pub fn hearts(p: &Painter, at: Pos2, t: f32, hits: &mut Vec<Rect>) {
    for (i, (x, y)) in [(-49., -40.), (49., -37.), (-24., -50.), (24., -50.)]
        .into_iter()
        .enumerate()
    {
        let u = (t - 0.091 * i as f32) / 0.86;
        let r = arc(u) * if i < 2 { 10. } else { 6. };
        if r < 0.3 {
            continue;
        }
        let c = at + vec2(x * (0.96 + u * 0.6), y - 55. * u);
        if desktop::clips_drawing() {
            hits.push(Rect::from_center_size(c, Vec2::splat(2. * r)));
        }
        let color = mix(rgb(0xff5079), rgb(0xff91ac), u);
        for sign in [-1., 1.] {
            p.circle_filled(c + vec2(sign * 0.42, -0.2) * r, r * 0.56, color);
        }
        p.add(Shape::convex_polygon(
            vec![
                c + vec2(-0.91, 0.06) * r,
                c - vec2(0., 0.38) * r,
                c + vec2(0.91, 0.06) * r,
                c + vec2(0., 0.97) * r,
            ],
            color,
            Stroke::NONE,
        ));
    }
}

pub(super) fn paw(p: &Painter, c: Pos2, scale: f32, color: Color32) {
    for (x, y) in [(-7., -1.), (-2.8, -6.), (2.8, -6.), (7., -1.)] {
        p.circle_filled(c + vec2(x, y) * scale, 2.35 * scale, color);
    }
    for x in [-2.65, 2.65] {
        p.circle_filled(c + vec2(x, 4.6) * scale, 3.46 * scale, color);
    }
    p.circle_filled(c + vec2(0., 2.) * scale, 4. * scale, color);
}

pub fn control(ui: &Ui, r: Rect, is_ball: bool, active: bool) -> Response {
    let res = if is_ball {
        ui.interact(r, ui.id().with("toy"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Grab)
            .on_hover_text("点击抛球，或拖到想让它去的地方")
    } else {
        area(ui, "switch-pet", r, "更换伙伴 · 右键桌宠")
    };
    let p = ui.painter();
    let t = hover(ui.ctx(), res.id.with("hot"), active || res.hovered());
    p.rect_filled(r, 10, FAINT.gamma_multiply(t));
    let c = r.center();
    if is_ball {
        toy(p, c, 9.3 + t * 0.7, 0.53 + t * 0.71);
    } else {
        paw(p, c, 1., mix(SUB, BLUE, t));
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placed_ball_stays_put_until_the_pet_reaches_it() {
        let home = pos2(1332., 122.);
        let placed = pos2(205., 760.);
        let path = |t| fetch(home, 1440., t, Some(placed));
        assert_eq!(path(0.84).ball, Some(placed));
        let met = home + path(1.08).run;
        assert!(met.distance(placed) < 45.);
        assert_eq!(path(DURATION).run, Vec2::ZERO);
        assert!(path(DURATION).ball.is_none());
    }
    #[test]
    fn fetch_returns_home_and_respects_desktop_edges() {
        for x in [108., 548., 1332.] {
            let home = pos2(x, 122.);
            let mut last = home;
            for n in 0..=225 {
                let f = fetch(home, 1440., n as f32 / 100., None);
                let pet = home + f.run;
                assert!(pet.distance(last) < 12.);
                assert!((88.0..=1352.).contains(&pet.x));
                if let Some(ball) = f.ball {
                    assert!(ball.y > 20. && ball.x > 20. && ball.x < 1420.)
                }
                last = pet;
            }
            assert_eq!(last, home);
        }
    }
}
