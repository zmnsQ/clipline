//! Reversible source-space changes shared by quick and full annotation.
//! Undo retains mark geometry only. A gesture records a single change on release.
use super::*;
use std::sync::Arc;

#[derive(Clone)]
enum Edit {
    Add(Arc<Mark>),
    Replace(usize, Arc<Mark>),
    Delete(usize),
    Crop(Rect),
    Reset,
}

#[derive(Default)]
pub(super) struct Layers {
    pub marks: Vec<Arc<Mark>>,
    pub cursor: usize,
    edits: Vec<Edit>,
    crop: Option<Rect>,
    pub selected: Option<usize>,
    pub draft: Option<Mark>,
    pub drag: Option<objects::Grab>,
    pub focus: bool,
    pub creating: bool,
    pub field: Option<Rect>,
    pub labels: Vec<lettering::Label>,
    revision: usize,
    appended: bool,
}

impl Layers {
    pub fn dirty(&self) -> bool {
        !self.marks.is_empty() || self.crop.is_some()
    }

    pub fn redo(&self) -> bool {
        self.cursor < self.edits.len()
    }

    pub fn typing(&self) -> bool {
        self.draft.as_ref().is_some_and(|m| m.tool == Text)
    }

    pub fn drawing(&self) -> bool {
        self.drag.is_some() || self.creating
    }

    pub fn current(&self) -> Option<&Mark> {
        self.selected
            .and_then(|i| self.marks.get(i).map(Arc::as_ref))
    }

    pub fn hidden(&self) -> Option<usize> {
        self.selected.filter(|_| self.draft.is_some())
    }

    pub fn version(&self) -> (usize, Option<usize>) {
        (self.revision, self.hidden())
    }

    pub fn escape(&mut self) -> bool {
        self.focus = false;
        self.creating = false;
        self.field = None;
        let draft = self.draft.take();
        let drag = self.drag.take();
        let selection = self.selected.take();
        draft.is_some() || drag.is_some() || selection.is_some()
    }

    pub fn style(&mut self, color: Option<Color>, weight: Option<f32>) {
        let change = |m: &mut Mark| {
            if let Some(c) = color
                && m.tool != Mosaic
            {
                m.color = c;
            }
            if let Some(w) = weight {
                m.weight = w;
            }
        };
        if let Some(m) = &mut self.draft {
            change(m);
        } else if let Some(i) = self.selected {
            let mut m = (*self.marks[i]).clone();
            change(&mut m);
            self.replace(i, m);
        }
    }

    fn replace(&mut self, i: usize, m: Mark) {
        if m.valid() && m != *self.marks[i] {
            self.record(Edit::Replace(i, Arc::new(m)));
        }
    }

    pub fn delete(&mut self) {
        let index = self.selected;
        self.escape();
        if let Some(i) = index {
            self.record(Edit::Delete(i));
        }
    }

    pub fn start(&mut self, tool: Tool, at: Pos2, color: Color, weight: f32) {
        self.escape();
        let mut m = Mark {
            tool,
            color,
            weight,
            points: vec![at],
            text: String::new(),
        };
        if tool == Badge {
            let n = self
                .marks
                .iter()
                .filter(|m| m.tool == Badge)
                .filter_map(|m| m.text.parse::<usize>().ok())
                .max()
                .unwrap_or_default();
            m.text = (n + 1).to_string();
        }
        self.focus = tool == Text;
        self.creating = tool != Text;
        self.draft = Some(m);
        if tool == Badge {
            self.commit();
        }
    }

    pub fn commit(&mut self) {
        self.drag = None;
        self.focus = false;
        self.creating = false;
        self.field = None;
        let Some(m) = self.draft.take() else {
            return;
        };
        if let Some(i) = self.selected {
            if m.tool == Text && !m.valid() {
                self.delete();
            } else {
                self.replace(i, m);
            }
        } else if m.valid() {
            if m.tool == Crop {
                let (x, y, w, h) = raster::bounds(m.rect());
                self.record(Edit::Crop(Rect::from_min_size(
                    pos2(x as f32, y as f32),
                    vec2(w as f32, h as f32),
                )));
            } else {
                self.record(Edit::Add(Arc::new(m)));
            }
        }
    }

    pub fn reset(&mut self) {
        self.escape();
        if self.dirty() {
            self.record(Edit::Reset);
        }
    }

    fn record(&mut self, edit: Edit) {
        self.appended = matches!(edit, Edit::Add(_));
        self.edits.truncate(self.cursor);
        self.edits.push(edit);
        self.replay(self.cursor);
        self.cursor += 1;
        self.revision += 1;
    }

    fn replay(&mut self, index: usize) {
        match &self.edits[index] {
            Edit::Add(m) => self.marks.push(m.clone()),
            Edit::Replace(i, m) => self.marks[*i] = m.clone(),
            Edit::Delete(i) => {
                self.marks.remove(*i);
            }
            Edit::Reset => {
                self.marks.clear();
                self.crop = None;
            }
            Edit::Crop(r) => {
                let origin = self.crop.map_or(Vec2::ZERO, |r| r.min.to_vec2());
                self.crop = Some(r.translate(origin));
                for m in &mut self.marks {
                    Arc::make_mut(m).translate(-r.min.to_vec2());
                }
            }
        }
    }

    fn restore(&mut self) {
        self.appended = false;
        self.crop = None;
        self.marks.clear();
        for i in 0..self.cursor {
            self.replay(i);
        }
        self.revision += 1;
    }

    pub fn travel(&mut self, forward: bool) {
        let interrupted = self.draft.is_some();
        self.escape();
        if interrupted {
            return;
        }
        if forward && self.redo() {
            self.cursor += 1;
        } else if !forward && self.cursor > 0 {
            self.cursor -= 1;
        } else {
            return;
        }
        self.restore();
    }

    // The capture selection becomes the full editor's untouched source.
    // Move both active and undone objects by the same integer crop origin.
    pub fn rebase(&mut self, origin: Vec2) {
        self.commit();
        self.escape();
        self.labels.clear();
        self.marks.clear();
        for edit in &mut self.edits {
            if let Edit::Add(m) | Edit::Replace(_, m) = edit {
                Arc::make_mut(m).translate(-origin);
            }
        }
        self.restore();
    }

    pub fn apply(&self, image: &mut RgbaImage, font: &[u8]) {
        for (i, m) in self.marks.iter().enumerate() {
            if Some(i) != self.hidden() {
                raster::apply(image, m, font);
            }
        }
    }

    // A new stroke can be drawn straight onto last frame's complete bitmap.
    // Edits, undo and hidden drag originals require a clean reconstruction.
    pub fn appended_since(&self, applied: (usize, Option<usize>)) -> Option<&Mark> {
        if self.appended && self.hidden().is_none() && applied == (self.revision - 1, None) {
            return self.marks.last().map(Arc::as_ref);
        }
        None
    }

    pub fn render(&self, original: &RgbaImage, font: &[u8]) -> RgbaImage {
        let mut image = if let Some(r) = self.crop {
            let (x, y, w, h) = raster::bounds(r);
            image::imageops::crop_imm(original, x, y, w, h).to_image()
        } else {
            original.clone()
        };
        self.apply(&mut image, font);
        image
    }
}
