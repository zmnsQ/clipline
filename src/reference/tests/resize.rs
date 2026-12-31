use super::*;

fn world(photo: &Photo) -> Rect {
    photo
        .picture(Rect::from_min_size(Pos2::ZERO, photo.surface.size()))
        .translate(photo.surface.min.to_vec2())
}

fn step(ctx: &Context, pin: &mut Photo, events: Vec<Event>) {
    let origin = pin.surface.min;
    let next = drag_frame(ctx, pin, origin, events).unwrap_or(origin);
    assert_eq!(next, pin.surface.min);
}

fn pin(ctx: &Context, dims: [usize; 2]) -> Photo {
    let image = ctx.load_texture(
        "test",
        ColorImage::filled(dims, WHITE),
        TextureOptions::LINEAR,
    );
    let mut p = Photo::new(image, rect(-1600., -850., 1600., 900.), 0., &[]);
    step(ctx, &mut p, vec![]);
    p
}

fn close(a: Pos2, b: Pos2) {
    assert!(a.distance(b) < 0.05, "expected {b:?}, got {a:?}");
}

fn check(direction: Vec2, dims: [usize; 2]) {
    let ctx = Context::default();
    let mut p = pin(&ctx, dims);
    let before = world(&p);
    let half = before.size() * direction * 0.5;
    let fixed = before.center() - half;
    let start = before.center() + half - direction * 3.;
    let local = start - p.surface.min.to_vec2();
    step(&ctx, &mut p, vec![Event::PointerMoved(local)]);
    step(&ctx, &mut p, vec![press(local, true)]);
    for factor in [1.25, 0.8, 1.4, 1., 1.1] {
        let cursor = start + direction * before.size() * (factor - 1.);
        let here = cursor - p.surface.min.to_vec2();
        step(&ctx, &mut p, vec![Event::PointerMoved(here)]);
        let after = world(&p);
        let now = after.size() * direction * 0.5;
        close(after.center() - now, fixed);
        close(after.center() + now - direction * 3., cursor);
        assert!((after.size() - before.size() * factor).length() < 0.05);
        assert!(p.surface.expand(0.05).contains_rect(after));
        step(&ctx, &mut p, vec![]);
        close(world(&p).min, after.min);
    }
    let end = world(&p);
    let last = start + direction * before.size() * 0.1 - p.surface.min.to_vec2();
    step(
        &ctx,
        &mut p,
        vec![
            press(last, false),
            Event::PointerMoved(last + vec2(100., 100.)),
        ],
    );
    step(&ctx, &mut p, vec![]);
    close(world(&p).min, end.min);
    close(world(&p).max, end.max);
}

#[test]
fn all_four_corners_follow_with_a_stationary_opposite_corner() {
    for dir in [vec2(1., 1.), vec2(-1., 1.), vec2(-1., -1.), vec2(1., -1.)] {
        check(dir, [320, 200]);
        check(dir, [200, 320]);
    }
}

#[test]
fn dragging_each_edge_resizes_instead_of_moving_the_whole_pin() {
    for dir in [vec2(1., 0.), vec2(-1., 0.), vec2(0., -1.), vec2(0., 1.)] {
        check(dir, [320, 200]);
    }
}

#[test]
fn vertical_pull_on_bottom_corner_uses_y_and_stops_on_focus_loss() {
    let ctx = Context::default();
    let mut p = pin(&ctx, [300, 200]);
    let before = world(&p);
    let grab = before.right_bottom() - vec2(8., 6.) - p.surface.min.to_vec2();
    step(
        &ctx,
        &mut p,
        vec![press(grab, true), Event::PointerMoved(grab + vec2(0., 65.))],
    );
    let after = world(&p);
    close(after.min, before.min);
    close(after.max, before.min + vec2(330., 220.));
    step(
        &ctx,
        &mut p,
        vec![
            Event::WindowFocused(false),
            Event::PointerMoved(grab + vec2(150., 200.)),
        ],
    );
    assert!(p.resize.is_none() && p.grab.is_none());
    close(world(&p).max, after.max);
}

#[test]
fn resize_starts_at_visible_scale_and_recovers_from_both_limits() {
    let ctx = Context::default();
    let mut p = pin(&ctx, [320, 200]);
    p.zoom = 1.3;
    let before = world(&p);
    let grab = before.left_bottom() + vec2(5., -4.);
    let local = grab - p.surface.min.to_vec2();
    step(&ctx, &mut p, vec![press(local, true)]);
    close(world(&p).max, before.max);
    for (factor, expected) in [(20., p.limits[1]), (-1., p.limits[0]), (1., 1.)] {
        let cursor = grab + vec2(-320., 200.) * (factor - 1.) - p.surface.min.to_vec2();
        step(&ctx, &mut p, vec![Event::PointerMoved(cursor)]);
        let after = world(&p);
        close(after.right_top(), before.right_top());
        assert!((p.shown_zoom - expected).abs() < 0.001);
        assert!(
            p.surface
                .expand(0.05)
                .contains_rect(after.intersect(p.work))
        );
    }
    let end = grab - p.surface.min.to_vec2() + vec2(-16., 10.);
    step(
        &ctx,
        &mut p,
        vec![press(end, false), Event::PointerMoved(end + vec2(60., 0.))],
    );
    close(
        world(&p).left_bottom(),
        before.left_bottom() + vec2(-16., 10.),
    );
    close(world(&p).right_top(), before.right_top());
}
