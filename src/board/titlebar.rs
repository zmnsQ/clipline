//! The library controls share a single toolbar with search and capture. The
//! root and independent library have separate drag state, keyed by viewport.
use super::*;

const EDGE_HIT: f32 = 5.;
const MIN_WINDOW: Vec2 = vec2(850., 600.);

pub(super) fn content(width: f32, mac: bool) -> (f32, f32) {
    if mac {
        (94., width - 22.)
    } else {
        (22., width - 148.)
    }
}

/// A semitransparent highlight picks up the sky below. There is no second
/// band of chrome between the window controls and the library tools.
pub(crate) fn glass(p: &Painter, r: Rect) {
    let mut mesh = Mesh::default();
    for (x, top, bottom) in [
        (
            r.left(),
            white(246),
            Color32::from_rgba_unmultiplied(251, 247, 240, 225),
        ),
        (r.left() + r.width() * 0.39, WHITE, white(236)),
        (
            r.right(),
            white(248),
            Color32::from_rgba_unmultiplied(239, 246, 255, 223),
        ),
    ] {
        mesh.colored_vertex(pos2(x, r.top()), top);
        mesh.colored_vertex(pos2(x, r.bottom()), bottom);
    }
    for i in [0, 2] {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 2, i + 3);
    }
    p.add(Shape::mesh(mesh));
    p.hline(
        r.x_range(),
        r.bottom(),
        Stroke::new(1_f32, rgb(0x5485ac).gamma_multiply(0.18)),
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Minimize,
    Maximize,
    Close,
}

fn glyph(p: &Painter, c: Pos2, kind: Control, maximized: bool, size: f32, ink: Color32) {
    let stroke = Stroke::new(if size < 4. { 1.2 } else { 1.45_f32 }, ink);
    let point = |x, y| c + vec2(x, y) * size;
    match kind {
        Control::Minimize => {
            p.line_segment([point(-1., 0.), point(1., 0.)], stroke);
        }
        Control::Maximize if size < 4. => {
            for k in [1., -1.] {
                let d = if maximized { 1. } else { 0. };
                p.add(Shape::convex_polygon(
                    vec![
                        point(k * (0.95 - d), k * (-0.95 + d)),
                        point(k * (0.95 - d), k * (0.47 + d)),
                        point(k * (-0.47 - d), k * (-0.95 + d)),
                    ],
                    ink,
                    Stroke::NONE,
                ));
            }
        }
        Control::Maximize => {
            let mut r = Rect::from_center_size(c, Vec2::splat(size * 2.));
            if maximized {
                let off = vec2(-1.5, 1.5);
                r = r.shrink(1.).translate(off);
                let back = r.translate(-2. * off);
                p.add(Shape::line(
                    vec![
                        back.left_top() + vec2(0., 1.),
                        back.left_top(),
                        back.right_top(),
                        back.right_bottom(),
                        back.right_bottom() - vec2(1., 0.),
                    ],
                    stroke,
                ));
            }
            p.rect_stroke(r, 2, stroke, StrokeKind::Middle);
        }
        Control::Close => {
            for y in [-1., 1.] {
                p.line_segment([point(-1., y), point(1., -y)], stroke);
            }
        }
    }
}

fn toggle(ctx: &Context, maximized: bool, fullscreen: bool) {
    ctx.send_viewport_cmd(if fullscreen {
        View::Fullscreen(false)
    } else {
        View::Maximized(!maximized)
    });
}

fn buttons(ui: &Ui, r: Rect, maximized: bool, fullscreen: bool) -> bool {
    use Control::*;
    let mac = cfg!(target_os = "macos");
    let p = ui.painter();
    let cy = r.center().y;
    let ctx = ui.ctx();
    let line = if mac { 80. } else { r.right() - 130. };
    p.vline(
        line,
        cy - 11. ..=cy + 11.,
        Stroke::new(1_f32, rgb(0xd9e4f0)),
    );
    let on_group = mac && ui.rect_contains_pointer(center(43., cy, 64., 29.));
    let reveal = hover(ctx, ui.id().with("lights"), on_group);
    let restore = maximized || fullscreen;
    let order = if mac {
        [Close, Minimize, Maximize]
    } else {
        [Minimize, Maximize, Close]
    };
    for (n, kind) in order.into_iter().enumerate() {
        let (hint, tint) = match kind {
            Close => ("关闭", rgb(0xff6059)),
            Minimize => ("最小化", rgb(0xffbd44)),
            Maximize => (if restore { "还原" } else { "最大化" }, rgb(0x32c653)),
        };
        let hit = if mac {
            center(22. + 21. * n as f32, cy, 20., 27.)
        } else {
            center(r.right() - 106. + 38. * n as f32, cy, 35., 34.)
        };
        let res = area(ui, ("window-action", n), hit, hint);
        let hot = hover(ctx, res.id.with("hover"), res.hovered() || res.has_focus());
        let down = motion::fade(
            ctx,
            res.id.with("press"),
            res.is_pointer_button_down_on(),
            0.075,
        );
        let c = hit.center();
        if mac {
            let rad = 6.5 + hot * 0.6 - down;
            p.circle_filled(c, rad, mix(tint, INK, down * 0.12));
            p.circle_stroke(c, rad, Stroke::new(0.7_f32, INK.gamma_multiply(0.14)));
            glyph(
                p,
                c,
                kind,
                restore,
                3.,
                INK.gamma_multiply(reveal.max(hot) * 0.8),
            );
        } else {
            let color = if kind == Close { RED } else { BLUE };
            p.rect_filled(
                hit.shrink(1. + down),
                10,
                color.gamma_multiply(0.11 * hot + 0.08 * down),
            );
            glyph(p, c, kind, restore, 5.6 - down * 0.6, mix(SUB, color, hot));
        }
        if res.clicked() {
            match kind {
                Minimize => ctx.send_viewport_cmd(View::Minimized(true)),
                Maximize => toggle(ctx, maximized, fullscreen),
                Close => return true,
            }
        }
    }
    false
}

#[derive(Clone, Copy)]
struct Grab {
    original: Rect,
    press: Pos2,
    // -1 is the near edge, 1 the far edge. A zero vector moves the window.
    edge: Vec2,
}

impl Grab {
    fn target(self, pointer: Pos2) -> Rect {
        let mut r = self.original;
        let delta = pointer - self.press;
        if self.edge == Vec2::ZERO {
            return r.translate(delta);
        }
        for axis in [0, 1] {
            if self.edge[axis] < 0. {
                r.min[axis] = (r.min[axis] + delta[axis]).min(r.max[axis] - MIN_WINDOW[axis]);
            } else if self.edge[axis] > 0. {
                r.max[axis] = (r.max[axis] + delta[axis]).max(r.min[axis] + MIN_WINDOW[axis]);
            }
        }
        r
    }
}

fn edge_regions(screen: Rect) -> [(Rect, Vec2, CursorIcon); 8] {
    let (w, h) = (screen.width(), screen.height());
    let m = EDGE_HIT;
    let c = 10.;
    [
        (
            rect(c, 0., w - 2. * c, m),
            vec2(0., -1.),
            CursorIcon::ResizeVertical,
        ),
        (
            rect(c, h - m, w - 2. * c, m),
            vec2(0., 1.),
            CursorIcon::ResizeVertical,
        ),
        (
            rect(0., c, m, h - 2. * c),
            vec2(-1., 0.),
            CursorIcon::ResizeHorizontal,
        ),
        (
            rect(w - m, c, m, h - 2. * c),
            vec2(1., 0.),
            CursorIcon::ResizeHorizontal,
        ),
        (rect(0., 0., c, c), vec2(-1., -1.), CursorIcon::ResizeNwSe),
        (rect(w - c, 0., c, c), vec2(1., -1.), CursorIcon::ResizeNeSw),
        (rect(0., h - c, c, c), vec2(-1., 1.), CursorIcon::ResizeNeSw),
        (
            rect(w - c, h - c, c, c),
            vec2(1., 1.),
            CursorIcon::ResizeNwSe,
        ),
    ]
}

/// Window controls are deliberately separate from the close action. The
/// editor must offer to discard an unsaved draft before leaving.
pub(crate) fn window(ui: &Ui, header: Rect, tools: &[Rect]) -> bool {
    let ctx = ui.ctx();
    let id = ctx.viewport_id().0.with("library-frame");
    let (max, full, actual, down) = ctx.input(|i| {
        let v = i.viewport();
        (
            v.maximized == Some(true),
            v.fullscreen == Some(true),
            v.inner_rect,
            i.pointer.primary_down(),
        )
    });
    let mut grab = ctx.data(|d| d.get_temp::<Grab>(id));
    let mut start = |edge| {
        if let Some(original) = actual
            && let Some(local) = ctx.input(|i| i.pointer.press_origin())
        {
            grab = Some(Grab {
                original,
                press: original.min + local.to_vec2(),
                edge,
            });
        }
    };
    // Register draggable gaps separately. A press on search, a tool or the
    // pet must never become a window drag after leaving its original bounds.
    let (left, right) = content(header.width(), cfg!(target_os = "macos"));
    let a = if cfg!(target_os = "macos") {
        left - 10.
    } else {
        EDGE_HIT
    };
    let b = if cfg!(target_os = "macos") {
        header.right() - EDGE_HIT
    } else {
        right + 17.
    };
    let mut x = a;
    let cy = header.center().y;
    let mut region = |idx: usize, r: Rect| {
        if r.width() < 3. || r.height() < 3. {
            return;
        }
        let res = ui.interact(r, id.with(("move", idx)), Sense::click_and_drag());
        if res.double_clicked() {
            toggle(ctx, max, full);
        } else if !max && !full && res.drag_started_by(PointerButton::Primary) {
            start(Vec2::ZERO);
        }
    };
    for (i, tool) in tools.iter().enumerate() {
        region(i, rect(x, cy - 23., tool.left() - x, 46.));
        x = tool.right();
    }
    region(tools.len(), rect(x, cy - 23., b - x, 46.));
    region(10, rect(a, EDGE_HIT, b - a, cy - 23. - EDGE_HIT));
    region(11, rect(a, cy + 23., b - a, header.bottom() - cy - 23.));
    if !max && !full {
        for (n, (r, edge, cursor)) in edge_regions(ctx.screen_rect()).into_iter().enumerate() {
            let res = ui
                .interact(r, id.with(("resize", n)), Sense::drag())
                .on_hover_cursor(cursor);
            if res.drag_started_by(PointerButton::Primary) {
                start(edge);
            }
        }
    }
    if !down || max || full || !ui.is_enabled() || ctx.input(|i| !i.focused) {
        grab = None;
    } else if let (Some(g), Some(actual)) = (grab, actual) {
        let live = platform::desktop::window_drag(ctx);
        if live.is_some_and(|(_, held)| !held) {
            grab = None;
        } else if let Some(p) = live.map(|(p, _)| p).or_else(|| {
            ctx.input(|i| i.pointer.interact_pos())
                .map(|p| actual.min + p.to_vec2())
        }) {
            let target = g.target(p);
            let px = ctx.pixels_per_point();
            if (target.size() - actual.size()).abs().max_elem() * px > 0.5 {
                ctx.send_viewport_cmd(View::InnerSize(target.size()));
            }
            if (target.min - actual.min).abs().max_elem() * px > 0.5 {
                ctx.send_viewport_cmd(View::OuterPosition(target.min));
            }
        }
    }
    ctx.data_mut(|d| {
        if let Some(g) = grab {
            d.insert_temp(id, g);
        } else {
            d.remove::<Grab>(id);
        }
    });
    buttons(ui, header, max, full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_keeps_opposite_edge_fixed_and_respects_library_minimum() {
        let original = rect(-1200., 30., 1000., 780.);
        let press = original.left_top();
        let g = Grab {
            original,
            press,
            edge: vec2(-1., -1.),
        };
        assert_eq!(
            g.target(press + vec2(300., 450.)),
            rect(-1050., 210., 850., 600.)
        );
        assert_eq!(
            g.target(press - vec2(50., 20.)),
            rect(-1250., 10., 1050., 800.)
        );
        let moving = Grab {
            edge: Vec2::ZERO,
            ..g
        };
        assert_eq!(
            moving.target(press - vec2(50., 20.)),
            rect(-1250., 10., 1000., 780.)
        );
    }
}
