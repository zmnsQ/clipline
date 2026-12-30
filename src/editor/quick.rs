//! Lightweight overlay for annotating a frozen display in place. Keep only
//! source-space strokes while selecting; don't allocate an editor or upload a
//! new screen texture on each pointer move.
use super::*;
use crate::art;
mod bar;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Finish {
    Edit,
    Save,
    Pin,
    Copy,
    Export,
    Cancel,
}

pub(crate) struct Quick {
    tool: Option<Tool>,
    width: usize,
    color: Color,
    marks: Vec<Mark>,
    cursor: usize,
    draft: Option<Mark>,
    focus: bool,
}

impl Default for Quick {
    fn default() -> Self {
        Self {
            tool: None,
            width: 1,
            color: COLORS[0],
            marks: vec![],
            cursor: 0,
            draft: None,
            focus: false,
        }
    }
}

impl Quick {
    pub fn moving(&self) -> bool {
        self.tool.is_none()
    }
    pub fn drawing(&self) -> bool {
        self.draft.is_some()
    }
    fn editing_text(&self) -> bool {
        self.draft.as_ref().is_some_and(|m| m.tool == Text)
    }
    pub fn escape(&mut self) -> bool {
        self.draft.take().is_some()
    }
    fn commit(&mut self) {
        if let Some(mark) = self.draft.take().filter(Mark::valid) {
            self.marks.truncate(self.cursor);
            self.marks.push(mark);
            self.cursor += 1;
        }
    }
    fn select(&mut self, tool: Option<Tool>) {
        self.commit();
        self.tool = tool;
    }
    fn undo(&mut self) {
        if !self.escape() {
            self.cursor = self.cursor.saturating_sub(1);
        }
    }
    fn begin(&mut self, tool: Tool, at: Pos2, scale: f32) {
        let weight = match tool {
            Text => [16., 22., 32.],
            Mosaic => [7., 12., 21.],
            Badge => [20., 28., 38.],
            _ => [1.8, 3.5, 6.],
        }[self.width]
            / scale;
        let text = if tool == Badge {
            (1 + self.marks[..self.cursor]
                .iter()
                .filter(|m| m.tool == Badge)
                .count())
            .to_string()
        } else {
            String::new()
        };
        self.focus = tool == Text;
        self.draft = Some(Mark {
            tool,
            weight,
            color: self.color,
            points: vec![at],
            text,
        });
        if tool == Badge {
            self.commit();
        }
    }

    pub fn keyboard(&mut self, ctx: &Context) -> Option<Finish> {
        ctx.input(|i| {
            let pressed = |k| i.key_pressed(k);
            if self.editing_text() {
                if pressed(Key::Enter) {
                    self.commit();
                }
                return None;
            }
            if pressed(Key::Enter) {
                return Some(Finish::Save);
            }
            if i.modifiers.command {
                if pressed(Key::S) {
                    return Some(Finish::Export);
                }
                if pressed(Key::Z) && !i.modifiers.shift {
                    self.undo();
                } else if pressed(Key::Y) || pressed(Key::Z) {
                    self.cursor = (self.cursor + 1).min(self.marks.len());
                }
            } else if !i.modifiers.alt && !i.modifiers.ctrl {
                for (tool, _, _, key, _) in TOOLS {
                    if pressed(key) {
                        self.select((tool != Crop).then_some(tool));
                    }
                }
                if pressed(Key::N) {
                    self.select(Some(Badge))
                }
                if pressed(Key::V) {
                    self.select(None)
                }
            }
            if i.events.contains(&egui::Event::Copy) || (i.modifiers.command && pressed(Key::C)) {
                return Some(Finish::Copy);
            }
            None
        })
    }

    pub fn draw(&mut self, ui: &mut Ui, image: &RgbaImage, screen: Rect, area: Rect) {
        let scale = screen.width() / image.width() as f32;
        let size = vec2(image.width() as f32, image.height() as f32);
        let source = |pt: Pos2| {
            ((area.clamp(pt) - screen.min) / scale)
                .clamp(Vec2::ZERO, size)
                .to_pos2()
        };
        let ctx = ui.ctx().clone();
        let (pointer, shift) = ctx.input(|i| (i.pointer.clone(), i.modifiers.shift));
        if let Some(at) = pointer.interact_pos()
            && let Some(tool) = self.tool
        {
            if area.contains(at) && !self.on_bar(ctx.screen_rect(), area, at) {
                ctx.set_cursor_icon(if tool == Text {
                    egui::CursorIcon::Text
                } else {
                    egui::CursorIcon::Crosshair
                });
                if pointer.primary_pressed() {
                    if self.editing_text() {
                        self.commit();
                    } else {
                        self.begin(tool, source(at), scale);
                    }
                }
            }
            if let Some(mark) = &mut self.draft
                && mark.tool != Text
            {
                mark.drag(source(at), shift, size);
                if !pointer.primary_down() {
                    self.commit();
                }
            }
        }
        let p = ui.painter().with_clip_rect(area);
        for m in self.marks[..self.cursor]
            .iter()
            .chain(self.draft.iter().filter(|m| m.tool != Text))
        {
            if m.tool == Text {
                p.text(
                    screen.min + m.points[0].to_vec2() * scale,
                    Align2::LEFT_TOP,
                    &m.text,
                    FontId::proportional(m.weight * scale),
                    m.color,
                );
            } else {
                preview(&p, image, m, screen, scale);
            }
        }
        if let Some(m) = self.draft.as_mut().filter(|m| m.tool == Text) {
            m.color = self.color;
            let h = m.weight * scale;
            let field_size = vec2(
                (h * (m.text.chars().count() as f32 + 2.)).max(150.),
                h * 1.55,
            )
            .min(area.size());
            let at = screen.min + m.points[0].to_vec2() * scale;
            let field = Rect::from_min_size(
                at.clamp(area.min, (area.max - field_size).max(area.min)),
                field_size,
            );
            m.points[0] = source(field.min);
            p.rect_filled(
                field,
                4,
                if self.color == Color::WHITE {
                    INK
                } else {
                    Color::WHITE
                },
            );
            let input = ui.put(
                field,
                egui::TextEdit::singleline(&mut m.text)
                    .hint_text("输入文字")
                    .id_salt("quick-text")
                    .char_limit(500)
                    .frame(false)
                    .text_color(self.color)
                    .font(FontId::proportional(h)),
            );
            if std::mem::take(&mut self.focus) {
                input.request_focus();
            }
        }
    }

    pub fn apply(&mut self, pixels: &mut RgbaImage) {
        self.commit();
        for mark in &self.marks[..self.cursor] {
            raster::apply(pixels, mark, art::CJK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_marks_follow_undo_and_export_without_modifying_outside_pixels() {
        let mut tools = Quick::default();
        tools.begin(Badge, pos2(28., 30.), 0.5);
        tools.begin(Badge, pos2(90., 30.), 0.5);
        tools.undo();
        tools.begin(Badge, pos2(151., 30.), 0.5);
        assert_eq!(tools.marks[1].text, "2");
        let mut image = RgbaImage::new(200, 100);
        tools.apply(&mut image);
        assert_eq!(image.get_pixel(90, 30)[3], 0);
        assert_eq!(image.get_pixel(151, 30)[3], 255);
        assert!(image.pixels().any(|p| p[1] > 200));
    }
}
