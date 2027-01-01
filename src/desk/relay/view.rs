//! The satchel and its drop target share one cached sprite. The fan and
//! file list use separate input regions so the desktop stays clickable.
use super::*;

fn leather(p: &Painter, at: Pos2, edge: f32, tilt: f32) {
    let ctx = p.ctx();
    let id = Id::new("clipline-relay-art");
    let art = ctx
        .data(|d| d.get_temp::<TextureHandle>(id))
        .unwrap_or_else(|| {
            let tex = crate::art::embedded(
                ctx,
                "satchel",
                include_bytes!("../../../assets/satchel.png"),
            );
            ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
            tex
        });
    let mut mesh = Mesh::with_texture(art.id());
    mesh.add_rect_with_uv(
        Rect::from_center_size(at, Vec2::splat(edge)),
        rect(0., 0., 1., 1.),
        WHITE,
    );
    mesh.rotate(emath::Rot2::from_angle(tilt), at - vec2(0., edge * 0.37));
    p.add(mesh);
}

fn transition(ctx: &Context, age: f32, duration: f32) -> f32 {
    if !motion::enabled(ctx) || age >= duration {
        return 1.;
    }
    ctx.request_repaint_after(Duration::from_millis(16));
    (age / duration).max(0.)
}

#[derive(Clone, Copy)]
pub(super) struct Satchel {
    body: Rect,
    papers: Rect,
    badge: Rect,
    side: f32,
}

impl Satchel {
    pub(super) fn at(pet: Pos2, screen: Rect, count: usize) -> Self {
        let side = if screen.right() - pet.x < 94. {
            -1.
        } else {
            1.
        };
        let c = pet + vec2(54. * side, 36.);
        let w = match count {
            0..=9 => 20.,
            10..=99 => 24.,
            _ => 30.,
        };
        Self {
            body: center(c.x, c.y + 6., 54., 42.),
            papers: center(c.x, c.y - 15., 43., 22.),
            badge: center(c.x + side * (24. - w * 0.5), c.y - 12., w, 20.),
            side,
        }
    }

    fn regions(self) -> [(Rect, f32); 3] {
        [(self.body, 10.), (self.papers, 9.), (self.badge, 10.)]
    }

    pub(super) fn register(self, hits: &mut Vec<Rect>, density: f32) {
        for (r, radius) in self.regions() {
            rounded_hits(hits, r, radius, density);
        }
    }

    pub(super) fn contains(self, pt: Pos2) -> bool {
        self.regions().into_iter().any(|(r, radius)| {
            let inner = r.shrink(radius);
            pt.distance_sq(pt.clamp(inner.min, inner.max.max(inner.min))) <= radius * radius
        })
    }

    pub(super) fn bounds(self) -> Rect {
        self.body.union(self.papers).union(self.badge)
    }

    pub(super) fn draw(self, p: &Painter, count: usize, over: bool, age: f32) {
        let hot = motion::hover(p.ctx(), Id::new("bag-lift"), over);
        let t = transition(p.ctx(), age, 0.58);
        let swing = (t * std::f32::consts::TAU * 1.6).sin() * (1. - t).powi(2);
        let lift = hot * 2. + swing * 5.;
        let c = self.body.center() - vec2(0., 6. + lift);
        let tilt = (0.045 - hot * 0.105 + swing * 0.24) * self.side;
        leather(p, c, 60. + hot * 2. + swing * 5., tilt);
        let r = self.badge.translate(vec2(0., -lift));
        let text = if count > 99 {
            "99+".to_owned()
        } else {
            count.to_string()
        };
        p.rect_filled(r, 10, WHITE);
        p.rect_filled(r.shrink(1.5), 9, rgb(0x316af4));
        p.text(r.center(), Align2::CENTER_CENTER, text, bold(11.5), WHITE);
    }
}

// Two sheets pass in opposite directions as the cursor enters.
fn exchange(p: &Painter, c: Pos2, scale: f32, hot: f32) {
    for (dir, tint, depth) in [(1., 0x5184ff, 0x2954d9), (-1., 0x26c8b1, 0x06977e)] {
        let mid = c + vec2((4.5 + hot * 1.8) * dir, -4.6 * dir) * scale;
        let at = |x, y| mid + vec2(x, y) * dir * scale;
        let r = Rect::from_center_size(mid, vec2(19., 19.) * scale);
        p.rect_filled(r.translate(vec2(0., 1.)), 4, rgb(depth));
        p.rect_filled(r, 4, rgb(tint));
        let stem = Stroke::new(2.3 * scale, WHITE);
        p.line_segment([at(-4.6, -2.8), at(4.7, -2.8)], stem);
        p.add(Shape::line(
            vec![at(1.5, -6.), at(4.7, -2.8), at(1.5, 0.4)],
            stem,
        ));
    }
}

pub(super) fn choice(p: &Painter, area: Rect, title: &str, action: Drop, selected: bool, age: f32) {
    let bag = action == Drop::Bag;
    let accent = if bag { rgb(0xf68a1e) } else { rgb(0x427dff) };
    let t = transition(p.ctx(), age - if bag { 0. } else { 0.035 }, 0.235);
    let hot = motion::fade(p.ctx(), Id::new(("relay-choice", bag)), selected, 0.115);
    let spring = (std::f32::consts::PI * t).sin() * (1. - t);
    let scale = 0.76 + 0.24 * motion::ease_out(t) + 0.12 * spring + hot * 0.06;
    let c = area.center()
        + vec2(
            0.,
            (1. - motion::ease_out(t)) * 14. - spring * 7. - 2. * hot,
        );
    let radius = area.height() * 0.5 * scale;
    let mut p = p.clone();
    p.multiply_opacity(motion::smooth(t * 2.5));
    let r = Rect::from_center_size(c, Vec2::splat(2. * radius));
    shadow(&p, r, radius.round() as u8);
    p.circle_filled(c, radius, WHITE);
    p.circle_filled(
        c,
        radius - 1.5,
        motion::mix(WHITE, accent, 0.065 + hot * 0.095),
    );
    p.circle_stroke(
        c,
        radius - 2.,
        Stroke::new(
            1. + 1.6 * hot,
            motion::mix(WHITE, accent, 0.22 + hot * 0.78),
        ),
    );
    let art = c - vec2(0., 9. * scale);
    if bag {
        leather(&p, art, 32. * scale, -0.10 + hot * 0.18 + spring * 0.3);
    } else {
        exchange(&p, art, scale, hot);
    }
    centered(&p, c + vec2(0., 15.5 * scale), title, 12.5 * scale, INK);
}

fn file_icon(p: &Painter, c: Pos2, path: &std::path::Path, folder: bool) {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let (glyph, tint) = if folder {
        ("folder-open", 0xd98c14)
    } else {
        match ext.as_str() {
            "png" | "heic" | "jpeg" | "jpg" | "webp" | "avif" | "gif" | "tiff" => {
                ("image", 0x109f84)
            }
            "pdf" => ("file-text", 0xe35952),
            "wav" | "mp3" | "aac" | "m4a" | "ogg" | "mp4" | "mov" | "mkv" => ("play", 0x9063eb),
            _ => ("file-text", 0x437dec),
        }
    };
    let color = rgb(tint);
    p.rect_filled(
        Rect::from_center_size(c, Vec2::splat(25.)),
        7,
        motion::mix(WHITE, color, 0.13),
    );
    icon(p, glyph, c, 16., color);
}

impl Relay {
    pub(super) fn contents(&mut self, ui: &mut Ui, pet: Pos2, bounds: Rect, hits: &mut Vec<Rect>) {
        const ROW: f32 = 37.;
        let ctx = &ui.ctx().clone();
        let count = self.files.len();
        let t = transition(ctx, ctx.input(|i| i.time - self.opened) as f32, 0.18);
        let sheet = panel(pet, bounds, vec2(252., 87. + ROW * count.min(4) as f32));
        let sheet =
            sheet.translate((pet - sheet.center()).normalized() * 6. * (1. - motion::ease_out(t)));
        let ui = &mut ui.new_child(UiBuilder::new().id_salt("relay-popover").max_rect(sheet));
        ui.multiply_opacity(motion::smooth(t * 1.7));
        let p = &ui.painter().clone();
        let head = sheet.min;
        let right = sheet.right();
        let foot = sheet.bottom() - 22.;
        self.bubble = Some(sheet);
        rounded_hits(hits, sheet, 18., ctx.pixels_per_point());
        shadow(p, sheet, 18);
        p.rect_filled(sheet, 18, WHITE);
        leather(p, head + vec2(25., 22.), 25., -0.08);
        label(p, head + vec2(44., 22.), "接力袋", 15., INK);
        label(p, head + vec2(96., 22.), &format!("{count} 项"), 12., SUB);
        let close = center(right - 22., head.y + 22., 26., 26.);
        let x = area(ui, "close-bag", close, "");
        if x.hovered() {
            p.circle_filled(close.center(), 12., rgb(0xeff3fb));
        }
        icon(p, "x", close.center(), 16., SUB);
        if x.clicked() {
            self.inspecting = false;
            ctx.request_repaint();
        }
        let list = Rect::from_min_max(head + vec2(8., 43.), pos2(right - 8., foot - 22.));
        let mut child = ui.new_child(UiBuilder::new().id_salt("relay-items").max_rect(list));
        child.spacing_mut().item_spacing.y = 0.;
        let mut remove = None;
        let mut scroll = ScrollArea::vertical()
            .id_salt("originals")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.scroll_stale)
            && let Some(i) = self.stale
        {
            scroll = scroll.vertical_scroll_offset(i.saturating_sub(1) as f32 * ROW);
        }
        scroll.show_rows(&mut child, ROW, count, |ui, rows| {
            for i in rows {
                let path = self.files.path(i);
                let (r, _) = ui.allocate_exact_size(vec2(list.width(), ROW), Sense::hover());
                let p = ui.painter();
                let y = r.center().y;
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .replace(['\r', '\n'], " ");
                let pill = r.shrink2(vec2(0., 1.));
                let hot = ui.rect_contains_pointer(pill);
                let stale = self.stale == Some(i);
                p.rect_filled(
                    pill,
                    10,
                    if stale {
                        rgb(0xffeeeb)
                    } else if hot {
                        rgb(0xeaf2ff)
                    } else {
                        rgb(0xf5f7fc)
                    },
                );
                let at = pos2(r.left() + 18., y);
                if stale {
                    icon(p, "circle-alert", at, 18., RED);
                } else {
                    file_icon(p, at, path, self.files.is_folder(i));
                }
                let text = short(p, &name, font(13.), r.width() - 72.);
                label(
                    p,
                    pos2(r.left() + 37., y),
                    &text,
                    13.,
                    if stale { RED } else { INK },
                );
                let minus = center(r.right() - 18., y, 24., 24.);
                let res = area(ui, ("remove-relay", i), minus, "");
                let tint = if res.hovered() { RED } else { SUB };
                p.circle_stroke(minus.center(), 7., Stroke::new(1.3_f32, tint));
                icon(p, "minus", minus.center(), 10., tint);
                if res.clicked() {
                    remove = Some(i);
                }
            }
        });
        let confirm = self.confirm_clear;
        let button = center(right - 43., foot, 66., 28.);
        let clear = area(ui, "clear-relay", button, "");
        let t = motion::hover(ctx, clear.id.with("over"), clear.hovered());
        p.rect_filled(
            button,
            9,
            if confirm {
                RED
            } else {
                motion::mix(rgb(0xfff2f1), rgb(0xffdfdc), t)
            },
        );
        if confirm {
            centered(p, button.center(), "确认清空", 12., WHITE);
            let cancel = center(head.x + 32., foot, 48., 27.);
            let keep = area(ui, "keep-relay", cancel, "");
            centered(p, cancel.center(), "取消", 12., BLUE);
            label(p, pos2(head.x + 57., foot), "保留磁盘原件", 12., SUB);
            if keep.clicked() {
                self.confirm_clear = false;
            }
        } else {
            icon(p, "trash-2", button.center() - vec2(16., 0.), 14., RED);
            centered(p, button.center() + vec2(9., 0.), "清空", 12., RED);
            if self.stale.is_some() {
                label(
                    p,
                    pos2(head.x + 14., foot),
                    "原件有变，请移除后重加",
                    12.,
                    RED,
                );
            } else {
                icon(p, "mouse-pointer-2", pos2(head.x + 20., foot), 15., BLUE);
                label(p, pos2(head.x + 33., foot), "拖动挎包一起发送", 12., SUB);
            }
        }
        if let Some(i) = remove {
            self.files.remove(i);
            self.stale = self
                .stale
                .filter(|bad| *bad != i)
                .map(|bad| bad - usize::from(i < bad));
            self.confirm_clear = false;
        } else if clear.clicked() && !confirm {
            self.confirm_clear = true;
        }
        if self.files.is_empty() || (clear.clicked() && confirm) {
            self.clear();
        }
        if remove.is_some() || clear.clicked() || self.confirm_clear != confirm {
            ctx.request_repaint();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_satchel_does_not_intercept_the_space_above_or_the_new_controls() {
        for count in [1, 12, 103] {
            for x in [60.2, 400.3, 747.8] {
                let pet = pos2(x, 224.6);
                let screen = rect(0., 0., 800., 480.);
                let b = Satchel::at(pet, screen, count);
                assert!(screen.contains_rect(b.bounds()));
                for density in [1., 1.25, 1.5, 2.] {
                    let mut hits = vec![];
                    b.register(&mut hits, density);
                    for pt in [b.badge.center(), b.body.center(), b.papers.center()] {
                        assert!(b.contains(pt));
                        assert!(hits.iter().any(|r| r.contains(pt)));
                    }
                    for pt in [
                        pet + vec2(65., -9.),
                        pet + vec2(-65., -9.),
                        pet + vec2(89., 4.),
                        pet + vec2(-89., 4.),
                    ] {
                        assert!(!b.contains(pt));
                        assert!(!hits.iter().any(|r| r.contains(pt)));
                    }
                }
            }
        }
    }
}
