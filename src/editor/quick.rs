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
    layers: Layers,
    scale: f32,
}
impl Default for Quick {
    fn default() -> Self {
        Self {
            tool: None,
            width: 1,
            color: COLORS[0],
            layers: Layers::default(),
            scale: 1.,
        }
    }
}

impl Quick {
    pub fn moving(&self) -> bool {
        self.tool.is_none()
    }
    pub fn drawing(&self) -> bool {
        self.layers.drawing() || self.layers.typing()
    }
    pub fn editing_text(&self) -> bool {
        self.layers.typing()
    }
    pub fn escape(&mut self) -> bool {
        self.layers.escape()
    }
    pub fn commit(&mut self) {
        self.layers.commit();
    }
    fn select(&mut self, tool: Option<Tool>) {
        self.commit();
        self.layers.escape();
        self.tool = tool;
    }
    fn undo(&mut self) {
        self.layers.travel(false);
    }
    #[cfg(test)]
    fn begin(&mut self, tool: Tool, at: Pos2, scale: f32) {
        self.layers
            .start(tool, at, self.color, widths(tool, true)[self.width] / scale);
    }

    pub fn keyboard(&mut self, ctx: &Context) -> Option<Finish> {
        ctx.input(|i| {
            let pressed = |k| i.key_pressed(k);
            if self.editing_text() {
                return None;
            }
            if pressed(Key::Delete) || pressed(Key::Backspace) {
                self.layers.delete();
                return None;
            }
            if i.modifiers.command {
                if pressed(Key::S) {
                    return Some(Finish::Export);
                }
                if pressed(Key::Z) && !i.modifiers.shift {
                    self.undo();
                } else if pressed(Key::Y) || pressed(Key::Z) {
                    self.layers.travel(true);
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

    fn view(screen: Rect, area: Rect, image: &RgbaImage) -> View {
        View {
            rect: screen,
            clip: area,
            size: vec2(image.width() as f32, image.height() as f32),
        }
    }
    pub fn claims(&self, screen: Rect, area: Rect, image: &RgbaImage, at: Pos2) -> bool {
        area.contains(at)
            && self
                .layers
                .claims(at, Self::view(screen, area, image), self.tool)
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        image: &RgbaImage,
        screen: Rect,
        area: Rect,
        gesture: Gesture,
    ) {
        let view = Self::view(screen, area, image);
        self.scale = view.scale();
        let ctx = ui.ctx();
        let allowed = gesture
            .target()
            .is_some_and(|at| area.contains(at) && !self.on_bar(ctx.screen_rect(), area, at));
        if allowed && let Some(tool) = self.tool {
            ctx.set_cursor_icon(if tool == Text {
                egui::CursorIcon::Text
            } else {
                egui::CursorIcon::Crosshair
            });
        }
        let weight = widths(self.tool.unwrap_or(Pen), true)[self.width] / self.scale;
        if self
            .layers
            .input(ctx, view, gesture, allowed, self.tool, (self.color, weight))
            && let Some(m) = self.layers.current()
        {
            self.tool = Some(m.tool);
            self.color = m.color;
            self.width = m.nearest_width(self.scale, true);
        }
        self.layers.paint(ui, image, view, true);
    }

    pub fn rebase(&mut self, origin: Vec2) {
        self.layers.rebase(origin);
    }

    pub fn into_editor(self, pixels: RgbaImage) -> Editor {
        let mut editor = Editor::new(pixels, art::CJK);
        editor.layers = self.layers;
        editor.color = self.color;
        editor.width = self.width;
        editor.tool = if editor.layers.dirty() { Pointer } else { Pen };
        editor.sync_image();
        editor
    }

    pub fn apply(&mut self, pixels: &mut RgbaImage) {
        self.commit();
        self.layers.apply(pixels, art::CJK);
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
        assert_eq!(tools.layers.marks[1].text, "2");
        let mut image = RgbaImage::new(200, 100);
        tools.apply(&mut image);
        assert_eq!(image.get_pixel(90, 30)[3], 0);
        assert_eq!(image.get_pixel(151, 30)[3], 255);
        assert!(image.pixels().any(|p| p[1] > 200));
    }

    #[test]
    fn cropped_handoff_keeps_the_source_undo_stack_and_native_text_anchor() {
        let mut quick = Quick::default();
        quick.begin(Text, pos2(172., 114.), 0.5);
        quick.layers.draft.as_mut().unwrap().text = "截图 2×".into();
        quick.commit();
        quick.begin(Badge, pos2(166., 185.), 0.5);
        quick.undo();
        quick.rebase(vec2(64., 36.));
        let clean = RgbaImage::new(610, 368);
        let mut exported = clean.clone();
        quick.apply(&mut exported);
        let mut editor = quick.into_editor(clean.clone());
        assert_eq!(editor.layers.marks[0].points[0], pos2(108., 78.));
        assert_eq!(editor.original, clean);
        assert_eq!(editor.image, exported);
        editor.travel(true);
        assert_eq!(editor.layers.marks[1].points[0], pos2(102., 149.));
        editor.travel(false);
        assert_eq!(editor.image, exported);
        editor.travel(false);
        assert_eq!(editor.image, clean);
    }
}
