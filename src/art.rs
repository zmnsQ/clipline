use crate::motion::{self, hover, mix};
use egui::{emath::Rot2, epaint::TextShape, *};

pub const WHITE: Color32 = Color32::WHITE;
pub const BLUE: Color32 = rgb(0x3978f6);
pub const INK: Color32 = rgb(0x223047);
pub const SUB: Color32 = rgb(0x54657b);
pub const DIM: Color32 = rgb(0x718297);
pub const FAINT: Color32 = rgb(0xeaf2ff);
pub const GOLD: Color32 = rgb(0xf9ab24);
pub const EDGE: Color32 = rgb(0xe0e8f0);
pub const RED: Color32 = rgb(0xdb4a46);
// Give the font one address across codegen units. Embedding the byte slice
// as a constant copied it into the UI and both annotation paths separately.
static SC_FONT: [u8; include_bytes!("../assets/clipline-sc.otf").len()] =
    *include_bytes!("../assets/clipline-sc.otf");
pub const CJK: &[u8] = &SC_FONT;

pub const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
pub fn white(a: u8) -> Color32 {
    Color32::from_white_alpha(a)
}
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
pub fn center(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_center_size(pos2(x, y), vec2(w, h))
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Heavy".into()))
}
pub fn font(s: f32) -> FontId {
    FontId::proportional(s)
}
pub fn init(ctx: &Context) {
    ctx.set_visuals(Visuals::light());
    ctx.style_mut(|s| {
        s.visuals.override_text_color = Some(INK);
        s.visuals.selection.bg_fill = rgb(0xbfd7ff);
        s.visuals.selection.stroke = Stroke::new(1_f32, INK);
        s.text_styles.insert(TextStyle::Body, font(15.));
        s.text_styles.insert(TextStyle::Button, font(15.));
        s.spacing.interact_size = vec2(32., 32.);
        s.spacing.item_spacing = vec2(8., 8.);
        s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, EDGE);
        s.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1_f32, DIM);
        s.visuals.window_corner_radius = 14.into();
        s.visuals.popup_shadow = Shadow {
            offset: [0, 4],
            blur: 22,
            spread: 0,
            color: Color32::from_black_alpha(35),
        };
        s.visuals.popup_shadow.color = Color32::from_rgba_unmultiplied(38, 61, 91, 38);
    });
    let mut def = FontDefinitions::default();
    for (name, bytes) in [
        (
            "main",
            include_bytes!("../assets/jakarta-520.ttf").as_slice(),
        ),
        (
            "heavy",
            include_bytes!("../assets/jakarta-800.ttf").as_slice(),
        ),
        ("SC", CJK),
    ] {
        def.font_data
            .insert(name.to_owned(), FontData::from_static(bytes).into());
    }
    let family = def.families.get_mut(&FontFamily::Proportional).unwrap();
    family.insert(0, "main".into());
    family.insert(1, "SC".into());
    let mut heavy = family.clone();
    heavy[0] = "heavy".into();
    def.families.insert(FontFamily::Name("Heavy".into()), heavy);
    def.families
        .get_mut(&FontFamily::Monospace)
        .unwrap()
        .push("SC".into());
    ctx.set_fonts(def);
}

pub fn texture(ctx: &Context, name: &str, img: &image::RgbaImage) -> TextureHandle {
    let max = ctx.input(|i| i.max_texture_side) as u32;
    let scaled;
    let img = if img.width().max(img.height()) > max {
        let f = max as f64 / img.width().max(img.height()) as f64;
        scaled = image::imageops::thumbnail(
            img,
            (img.width() as f64 * f).max(1.) as u32,
            (img.height() as f64 * f).max(1.) as u32,
        );
        &scaled
    } else {
        img
    };
    let source = ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    );
    ctx.load_texture(name, source, TextureOptions::LINEAR)
}
pub fn embedded(ctx: &Context, name: &str, bytes: &[u8]) -> TextureHandle {
    texture(
        ctx,
        name,
        &image::load_from_memory(bytes)
            .expect("bundled image")
            .into_rgba8(),
    )
}
/// Signed distance to rounded paper. Bake the soft edge once instead of
/// compositing layers of translucent polygons for every frame of a swing.
fn paper_shadow(ctx: &Context) -> TextureHandle {
    let mut mask = image::RgbaImage::new(256, 256);
    for (x, y, pixel) in mask.enumerate_pixels_mut() {
        let dx = (x as f32 - 127.5).abs() - 104.;
        let dy = (y as f32 - 127.5).abs() - 104.;
        let distance = vec2(dx.max(0.), dy.max(0.)).length() + dx.max(dy).min(0.) - 8.;
        let falloff = (1. - crate::motion::smooth((distance + 15.) / 30.)).powf(1.25);
        *pixel = image::Rgba([255, 255, 255, (255. * falloff) as u8]);
    }
    texture(ctx, "paper-shadow", &mask)
}
pub struct Art {
    pub penumbra: TextureHandle,
    pub sky: TextureHandle,
    pub logo: TextureHandle,
    pub peg: TextureHandle,
    pub rope: TextureHandle,
    pub figma: TextureHandle,
}
impl Art {
    pub fn new(ctx: &Context) -> Self {
        crate::pet::load_atlas(ctx);
        let icons = embedded(ctx, "icons", include_bytes!("../assets/icons.png"));
        ctx.data_mut(|d| d.insert_temp(Id::new("icon-atlas"), icons));
        Self {
            penumbra: paper_shadow(ctx),
            sky: embedded(ctx, "sky", include_bytes!("../assets/sky.jpg")),
            logo: embedded(ctx, "logo", include_bytes!("../assets/logo.png")),
            rope: embedded(ctx, "rope", include_bytes!("../assets/rope.png")),
            peg: embedded(ctx, "peg", include_bytes!("../assets/peg.png")),
            figma: embedded(ctx, "design", include_bytes!("../assets/samples/figma.png")),
        }
    }
}
pub fn icon(p: &Painter, name: &str, c: Pos2, size: f32, color: Color32) {
    if let Some((texture, uv)) = glyph(p, name) {
        p.image(
            texture.id(),
            Rect::from_center_size(c, Vec2::splat(size)),
            uv,
            color,
        );
    }
}

fn glyph(p: &Painter, name: &str) -> Option<(TextureHandle, Rect)> {
    let idx = include_str!("../assets/icons.txt")
        .lines()
        .position(|s| s == name)?;
    let t = p
        .ctx()
        .data(|d| d.get_temp::<TextureHandle>(Id::new("icon-atlas")))?;
    let step = vec2(64., 64.) / t.size_vec2();
    let uv = rect(
        (idx % 10) as f32 * step.x,
        (idx / 10) as f32 * step.y,
        step.x,
        step.y,
    );
    Some((t, uv))
}
pub fn image(p: &Painter, t: &TextureHandle, r: Rect) {
    p.image(t.id(), r, rect(0., 0., 1., 1.), WHITE);
}
pub fn contain(t: &TextureHandle, r: Rect) -> Rect {
    let v = t.size_vec2();
    Rect::from_center_size(r.center(), v * (r.width() / v.x).min(r.height() / v.y))
}
pub fn label(p: &Painter, pos: Pos2, text: &str, size: f32, color: Color32) {
    p.text(pos, Align2::LEFT_CENTER, text, font(size), color);
}
pub fn centered(p: &Painter, pos: Pos2, text: &str, size: f32, color: Color32) {
    p.text(pos, Align2::CENTER_CENTER, text, font(size), color);
}
pub fn short(p: &Painter, value: &str, font: FontId, w: f32) -> String {
    let mut s: String = value.chars().take(180).collect();
    if p.layout_no_wrap(s.clone(), font.clone(), INK).size().x <= w && s.len() == value.len() {
        return s;
    }
    // Search on valid character boundaries. Avoid laying out every prefix.
    let boundaries: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    let fit = boundaries.partition_point(|&i| {
        p.layout_no_wrap(format!("{}…", &s[..i]), font.clone(), INK)
            .size()
            .x
            <= w
    });
    s.truncate(boundaries.get(fit.saturating_sub(1)).copied().unwrap_or(0));
    s.push('…');
    s
}
pub fn shadow(p: &Painter, r: Rect, radius: u8) {
    p.add(
        Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(47, 80, 134, 24),
        }
        .as_shape(r, radius),
    );
}
pub fn area(ui: &Ui, id: impl std::hash::Hash, r: Rect, tip: &str) -> Response {
    let response = ui
        .interact(r, ui.id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if tip.is_empty() {
        response
    } else {
        response.on_hover_text(tip)
    }
}
pub fn tool(ui: &Ui, r: Rect, name: &str, tip: &str, active: bool) -> bool {
    let res = area(ui, (name, tip), r, tip);
    let p = ui.painter();
    let t = hover(ui.ctx(), res.id.with("hot"), active || res.hovered());
    let press = motion::fade(
        ui.ctx(),
        res.id.with("pressed"),
        res.is_pointer_button_down_on(),
        0.076,
    );
    p.rect_filled(r.shrink(press), 10, FAINT.gamma_multiply(t));
    let size = if motion::enabled(ui.ctx()) {
        19. + t - press * 2.
    } else {
        19.
    };
    icon(p, name, r.center(), size, mix(SUB, BLUE, t));
    res.clicked()
}
pub fn button(ui: &Ui, r: Rect, name: &str, text: &str, bg: Color32) -> bool {
    button_with_hint(ui, r, name, text, bg, "")
}
pub fn button_with_hint(ui: &Ui, r: Rect, name: &str, text: &str, bg: Color32, hint: &str) -> bool {
    let res = area(ui, ("button", name, text), r, hint);
    let p = ui.painter();
    let light = bg == WHITE;
    let hot = hover(
        ui.ctx(),
        res.id.with("hot"),
        res.hovered() || res.has_focus(),
    );
    let press = motion::fade(
        ui.ctx(),
        res.id.with("down"),
        res.is_pointer_button_down_on(),
        0.075,
    );
    let fg = if light { mix(INK, BLUE, hot) } else { WHITE };
    let fill = if light {
        mix(WHITE, FAINT, hot)
    } else if bg == BLUE {
        mix(BLUE, rgb(0x2161e1), hot)
    } else {
        mix(bg, rgb(0xbf3d39), hot)
    };
    let r = if motion::enabled(ui.ctx()) {
        r.shrink2(vec2(press * 1.7, press * 0.75))
            .translate(vec2(0., press - hot * 0.6))
    } else {
        r
    };
    if !light {
        p.add(
            Shadow {
                offset: [0, 3],
                blur: 10,
                spread: 0,
                color: bg.gamma_multiply((0.17 + hot * 0.10) * (1. - press)),
            }
            .as_shape(r, 11),
        );
    }
    p.rect_filled(r, 11, fill);
    if light {
        p.rect_stroke(
            r,
            11,
            Stroke::new(1_f32, mix(EDGE, rgb(0xa7c8fe), hot)),
            StrokeKind::Inside,
        );
    } else {
        p.rect_stroke(
            r.shrink(0.5),
            11,
            Stroke::new(1_f32, white(40)),
            StrokeKind::Inside,
        );
    }
    let c = r.center();
    let g = p.layout_no_wrap(text.into(), font(15.), fg);
    let start = if name.is_empty() {
        c.x - g.size().x * 0.5
    } else {
        let left = c.x - (g.size().x + 26.) * 0.5;
        icon(p, name, pos2(left + 9., c.y), 18., fg);
        left + 26.
    };
    p.galley(pos2(start, c.y - g.size().y / 2.), g, fg);
    res.clicked()
}

#[derive(Clone, Copy)]
pub struct Rotation {
    pub origin: Pos2,
    pub angle: f32,
}
impl Rotation {
    pub fn icon(self, p: &Painter, name: &str, size: f32, ink: Color32) {
        if let Some((texture, uv)) = glyph(p, name) {
            let rect = Rect::from_center_size(self.origin, Vec2::splat(size));
            self.quad(p, &texture, rect, uv, ink);
        }
    }
    pub fn at(self, point: Pos2) -> Pos2 {
        self.origin + Rot2::from_angle(self.angle) * (point - self.origin)
    }
    pub fn text(self, p: &Painter, pos: Pos2, s: &str, font: FontId, color: Color32) {
        let text = p.layout_no_wrap(s.into(), font, color);
        let shape = TextShape::new(self.at(pos - vec2(0., text.size().y * 0.5)), text, color);
        p.add(shape.with_angle(self.angle));
    }
    pub fn quad(self, p: &Painter, t: &TextureHandle, r: Rect, uv: Rect, color: Color32) {
        let mut mesh = Mesh::with_texture(t.id());
        mesh.add_rect_with_uv(r, uv, color);
        mesh.rotate(Rot2::from_angle(self.angle), self.origin);
        p.add(mesh);
    }
    pub fn polygon(self, r: Rect, radius: f32) -> Vec<Pos2> {
        let radius = radius.min(r.width().min(r.height()) * 0.5);
        let inner = r.shrink(radius);
        let centers = [
            inner.right_bottom(),
            inner.left_bottom(),
            inner.left_top(),
            inner.right_top(),
        ];
        let mut pts = Vec::with_capacity(24);
        for (i, c) in centers.into_iter().enumerate() {
            for j in 0..=5 {
                let d = Vec2::angled((i * 5 + j) as f32 * std::f32::consts::PI / 10.);
                pts.push(self.at(c + d * radius));
            }
        }
        pts
    }
    pub fn paper(self, p: &Painter, r: Rect, radius: f32, color: Color32, stroke: Stroke) {
        p.add(Shape::convex_polygon(
            self.polygon(r, radius),
            color,
            stroke,
        ));
    }
    pub fn photo(self, p: &Painter, t: &TextureHandle, r: Rect, radius: f32) {
        let s = t.size_vec2();
        let scale = (r.width() / s.x).max(r.height() / s.y);
        let mut mesh = Mesh::with_texture(t.id());
        for (i, pos) in self.polygon(r, radius).into_iter().enumerate() {
            let offset = Rot2::from_angle(-self.angle) * (pos - self.at(r.center()));
            let uv = pos2(0.5, 0.5) + offset / (s * scale);
            mesh.vertices.push(epaint::Vertex {
                pos,
                uv,
                color: WHITE,
            });
            if i >= 2 {
                mesh.add_triangle(0, i as u32 - 1, i as u32);
            }
        }
        p.add(mesh);
    }
}

/// Use the same sky coordinates at the scroll boundary as on the board.
/// Four vertices suffice to feather a clipped row into the background.
pub fn scroll_fade(p: &Painter, sky: &TextureHandle, screen: Rect, edge: f32, depth: f32) {
    let mut mesh = Mesh::with_texture(sky.id());
    for (y, tint) in [(edge, WHITE), (edge + depth, Color32::TRANSPARENT)] {
        for x in [screen.left(), screen.right()] {
            let pos = pos2(x, y);
            let uv = ((pos - screen.min) / screen.size()).to_pos2();
            mesh.vertices.push(epaint::Vertex {
                pos,
                uv,
                color: tint,
            });
        }
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 1, 3, 2]);
    p.add(mesh);
}

/// Leave page controls, scrolling, pet physics and hit regions in screen
/// coordinates. Only the paper, clip and contents use local drawing units.
pub fn scaled_layer(ui: &mut Ui, name: &'static str, scale: f32) -> Ui {
    let layer = LayerId::new(ui.layer_id().order, ui.ctx().viewport_id().0.with(name));
    let transform = emath::TSTransform::from_scaling(scale);
    ui.ctx().set_sublayer(ui.layer_id(), layer);
    ui.ctx().set_transform_layer(layer, transform);
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(name)
            .layer_id(layer)
            .max_rect(transform.inverse() * ui.max_rect()),
    );
    child.set_clip_rect(transform.inverse() * ui.clip_rect());
    child
}

pub fn ring(p: &Painter, c: Pos2, radius: f32, stroke: Stroke, fraction: f32) {
    use std::f32::consts::{FRAC_PI_2, TAU};
    p.circle_stroke(c, radius, Stroke::new(stroke.width, EDGE));
    if fraction >= 1. {
        p.circle_stroke(c, radius, stroke);
    } else if fraction > 0. {
        let steps = (fraction * 56.).ceil() as usize;
        let point =
            |i| c + Vec2::angled(TAU * fraction * i as f32 / steps as f32 - FRAC_PI_2) * radius;
        p.add(Shape::line((0..=steps).map(point).collect(), stroke));
        for end in [point(0), point(steps)] {
            p.circle_filled(end, stroke.width * 0.5, stroke.color);
        }
    }
}
