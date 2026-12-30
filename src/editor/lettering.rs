//! Transparent, source-anchored input. egui handles IME, selection and caret.
//! The glyphs themselves use the same CJK rasterizer as a saved screenshot.
use super::*;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Label {
    cached: Option<(egui::Id, TextureHandle, Vec2, f32)>,
}

impl Label {
    pub fn paint(&mut self, p: &Painter, m: &Mark, view: View) {
        if m.text.is_empty() {
            return;
        }
        let key = egui::Id::new((&m.text, m.weight.to_bits(), m.color));
        if self.cached.as_ref().is_none_or(|(id, ..)| *id != key) {
            let pad = (m.weight * 0.26).ceil() + 2.;
            let size = raster::text_size(&m.text, m.weight).min(view.size) + Vec2::splat(pad * 2.);
            let size = vec2(size.x.ceil(), size.y.ceil());
            // Avoid a huge intermediate texture when zoomed far out on a panorama.
            let ratio = (2_000_000. / (size.x * size.y)).sqrt().min(1.);
            let mut local = m.clone();
            local.points[0] = pos2(pad * ratio, pad * ratio);
            local.weight *= ratio;
            let mut pixels = RgbaImage::new(
                (size.x * ratio).ceil() as u32,
                (size.y * ratio).ceil() as u32,
            );
            raster::apply(&mut pixels, &local, crate::art::CJK);
            self.cached = Some((
                key,
                crate::art::texture(p.ctx(), "annotation-text", &pixels),
                size,
                pad,
            ));
        }
        let (_, texture, size, pad) = self.cached.as_ref().unwrap();
        let at = pos2(m.points[0].x.round(), m.points[0].y.round()) - Vec2::splat(*pad);
        p.image(
            texture.id(),
            view.project(Rect::from_min_size(at, *size)),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color::WHITE,
        );
    }
}

pub(super) fn input(ui: &mut Ui, view: View, m: &mut Mark, focus: &mut bool) -> Rect {
    let scale = view.scale();
    let origin = view.point(m.points[0]);
    let size = (m.weight * scale).clamp(1., 256.);
    let width = (raster::text_size(&m.text, m.weight).x * scale + size).max(36.);
    let field = Rect::from_min_size(origin, vec2(width, size * 1.45));
    let id = ui.id().with("annotation-input");
    if std::mem::take(focus) {
        egui::TextEdit::store_state(ui.ctx(), id, Default::default());
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(field)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.shrink_clip_rect(view.clip);
    let weight = m.weight;
    let mut layout = |ui: &Ui, text: &dyn egui::TextBuffer, _: f32| {
        let text = text.as_str();
        let mut galley = ui.painter().layout_no_wrap(
            text.to_owned(),
            FontId::proportional(size),
            Color::TRANSPARENT,
        );
        let galley_mut = Arc::make_mut(&mut galley);
        if let Some(row) = galley_mut.rows.first_mut() {
            let row = Arc::make_mut(&mut row.row);
            let mut x = 0.;
            for (glyph, advance) in row.glyphs.iter_mut().zip(raster::advances(text, weight)) {
                glyph.pos.x = x;
                glyph.advance_width = advance * scale;
                x += glyph.advance_width;
            }
            row.size.x = x;
            galley_mut.rect.set_width(x);
        }
        galley
    };
    let out = egui::TextEdit::singleline(&mut m.text)
        .id(id)
        .char_limit(500)
        .margin(egui::Margin::ZERO)
        .vertical_align(egui::Align::Min)
        .font(FontId::proportional(size))
        .frame(false)
        .clip_text(false)
        .layouter(&mut layout)
        .text_color(Color::TRANSPARENT)
        .desired_width(width)
        .show(&mut child);
    if !out.response.has_focus() && !ui.input(|i| i.key_pressed(Key::Enter)) {
        out.response.request_focus();
    }
    out.response.rect.intersect(view.clip)
}
