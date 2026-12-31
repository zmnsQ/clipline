//! Screenshot and image editor. All drawing uses source-image coordinates.
mod layers;
mod lettering;
mod objects;
pub(crate) mod quick;
mod raster;
use layers::Layers;
pub(crate) use objects::Gesture;
use objects::View;
mod transitions;

use crate::{
    board::titlebar,
    icon,
    motion::{hover, mix},
};
use egui::{
    Align2, Color32 as Color, Context, FontId, Key, Painter, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, TextureHandle, Ui, Vec2, pos2, vec2,
};
use image::RgbaImage;
pub use transitions::ReturnFlight;
use transitions::{Frame, Opening, Transitions, feedback};
const CANVAS: Color = Color::from_rgb(241, 246, 252);
const SHEET_RADIUS: u8 = 19;

// Preserve drawing space when an editor is tucked under a card. The same
// inset determines the initial fit and the limit for panning a zoomed image.
fn canvas_margin(view: Rect) -> f32 {
    (view.height() * 0.07).clamp(12., 24.)
}

const BLUE: Color = Color::from_rgb(57, 120, 246);
const INK: Color = Color::from_rgb(34, 48, 71);
const GRAY: Color = Color::from_rgb(89, 106, 129);
const EDGE: Color = Color::from_rgb(222, 230, 241);
const ICE: Color = Color::from_rgb(233, 241, 255);
const COLORS: [Color; 7] = [
    Color::from_rgb(240, 68, 62),
    Color::from_rgb(255, 137, 37),
    Color::from_rgb(255, 206, 38),
    Color::from_rgb(39, 184, 117),
    Color::from_rgb(52, 129, 255),
    INK,
    Color::WHITE,
];

pub enum Action {
    Close,
    Save(RgbaImage),
    Copy(RgbaImage),
    Download(RgbaImage),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tool {
    Pointer,
    Pen,
    Rectangle,
    Ellipse,
    Arrow,
    Text,
    Mosaic,
    Badge,
    Crop,
}

use Tool::*;
const TOOLS: [(Tool, &str, &str, Key, &str); 7] = [
    (Pen, "pencil", "画笔 (P)", Key::P, "画笔  ·  按住并拖动绘制"),
    (
        Rectangle,
        "square",
        "矩形 (R)",
        Key::R,
        "矩形  ·  按住 Shift 绘制正方形",
    ),
    (
        Ellipse,
        "circle",
        "椭圆 (O)",
        Key::O,
        "椭圆  ·  按住 Shift 绘制正圆",
    ),
    (
        Arrow,
        "move-up-right",
        "箭头 (A)",
        Key::A,
        "箭头  ·  按住 Shift 锁定方向",
    ),
    (
        Text,
        "type",
        "文字 (T)",
        Key::T,
        "文字  ·  点击添加文字，回车确认",
    ),
    (
        Mosaic,
        "grid-3x3",
        "马赛克 (M)",
        Key::M,
        "马赛克  ·  拖动框选区域，敏感信息建议直接裁掉",
    ),
    (
        Crop,
        "crop",
        "裁剪 (C)",
        Key::C,
        "裁剪  ·  拖动框选保留区域，回车确认",
    ),
];

fn widths(tool: Tool, quick: bool) -> [f32; 3] {
    match (tool, quick) {
        (Badge, _) => [20., 28., 38.],
        (Text, true) => [16., 22., 32.],
        (Mosaic, true) => [7., 12., 21.],
        (Text, false) => [18., 26., 38.],
        (Mosaic, false) => [9., 15., 24.],
        (_, true) => [1.8, 3.5, 6.],
        (_, false) => [2., 4., 7.],
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Mark {
    tool: Tool,
    color: Color,
    weight: f32,
    points: Vec<Pos2>,
    text: String,
}

impl Mark {
    fn nearest_width(&self, scale: f32, quick: bool) -> usize {
        let w = widths(self.tool, quick);
        let d = |i: usize| (w[i] - self.weight * scale).abs();
        (0..3).min_by(|&a, &b| d(a).total_cmp(&d(b))).unwrap()
    }
    fn end(&self) -> Pos2 {
        *self.points.last().unwrap()
    }

    fn rect(&self) -> egui::Rect {
        egui::Rect::from_two_pos(self.points[0], self.end())
    }

    fn valid(&self) -> bool {
        let (_, _, w, h) = raster::bounds(self.rect());
        match self.tool {
            Pen | Badge => true,
            Arrow => w > 0 || h > 0,
            Text => !self.text.trim().is_empty(),
            _ => w > 0 && h > 0,
        }
    }

    fn drag(&mut self, mut to: Pos2, shift: bool, size: Vec2) {
        if to == self.end() {
            return;
        }
        if self.tool == Pen {
            self.points.push(to);
            return;
        }
        let from = self.points[0];
        if shift {
            let d = to - from;
            if self.tool == Arrow && d.y.abs() < d.x.abs() * 0.414 {
                to.y = from.y;
            } else if self.tool == Arrow && d.x.abs() < d.y.abs() * 0.414 {
                to.x = from.x;
            } else {
                let dir = vec2(d.x.signum(), d.y.signum());
                let dx = if dir.x >= 0. { size.x - from.x } else { from.x };
                let dy = if dir.y >= 0. { size.y - from.y } else { from.y };
                to = from + dir * d.abs().max_elem().min(dx).min(dy);
            }
        }
        self.points.truncate(1);
        self.points.push(to);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Request {
    None,
    Escape,
    Close,
    Save,
    Copy,
    Download,
    Undo,
    Redo,
    Delete,
    Reset,
    Select(Tool),
    Apply,
    Zoom(i32),
}

pub struct Editor {
    original: RgbaImage,
    image: RgbaImage,
    texture: Option<TextureHandle>,
    font: &'static [u8],
    layers: Layers,
    applied: (usize, Option<usize>),
    tool: Tool,
    color: Color,
    width: usize,

    zoom: Option<f32>,
    pan: Vec2,
    confirm: bool,
    transitions: Transitions,
    opening: Option<Opening>,
    last_rect: Rect,
}

impl Editor {
    pub fn new(image: RgbaImage, font: &'static [u8]) -> Self {
        Self {
            original: image.clone(),
            image,
            font,
            texture: None,
            layers: Layers::default(),
            applied: (0, None),
            tool: Pen,
            color: COLORS[0],
            width: 1,

            zoom: None,
            pan: Vec2::ZERO,
            confirm: false,
            transitions: Transitions::default(),
            opening: None,
            last_rect: Rect::NOTHING,
        }
    }

    pub fn open_from_card(&mut self, ctx: &Context, rect: Rect) {
        self.opening = Opening::from_card(ctx, rect);
    }

    pub fn saved(&self, id: u64) -> Option<ReturnFlight> {
        self.texture
            .as_ref()
            .map(|t| ReturnFlight::new(id, t.clone(), self.last_rect))
    }

    fn size(&self) -> Vec2 {
        vec2(self.image.width() as f32, self.image.height() as f32)
    }

    fn weight(&self, fit: f32) -> f32 {
        (widths(self.tool, false)[self.width] / fit).max(1.)
    }

    fn dirty(&self) -> bool {
        self.layers.dirty()
    }

    fn changed(&mut self, before: Vec2) {
        self.texture = None;
        if self.size() != before {
            self.transitions.clear_zoom();
            self.zoom = None;
            self.pan = Vec2::ZERO;
        }
    }

    fn sync_image(&mut self) {
        let version = self.layers.version();
        if self.applied == version {
            return;
        }
        let before = self.size();
        if let Some(m) = self.layers.appended_since(self.applied) {
            raster::apply(&mut self.image, m, self.font);
        } else {
            self.image = self.layers.render(&self.original, self.font);
        }
        self.applied = version;
        self.changed(before);
    }

    #[cfg(test)]
    fn push(&mut self, edit: Option<Mark>) {
        self.layers.draft = edit;
        self.finish();
    }

    fn finish(&mut self) {
        if self
            .layers
            .draft
            .as_ref()
            .is_some_and(|m| m.tool == Crop && m.valid())
        {
            self.tool = Pen;
        }
        self.layers.commit();
        self.sync_image();
    }

    fn travel(&mut self, forward: bool) {
        self.layers.travel(forward);
        self.sync_image();
    }

    fn dispatch(&mut self, request: Request, fit: f32) -> Option<Action> {
        use Request as R;
        match request {
            R::None => {}
            R::Save | R::Copy | R::Download => {
                self.finish();
                let image = self.image.clone();
                return Some(match request {
                    R::Save => Action::Save(image),
                    R::Copy => Action::Copy(image),
                    _ => Action::Download(image),
                });
            }
            R::Escape if self.layers.escape() => {}
            R::Close | R::Escape => {
                if self.dirty() || self.layers.draft.as_ref().is_some_and(Mark::valid) {
                    self.confirm = true;
                } else {
                    return Some(Action::Close);
                }
            }
            R::Undo => self.travel(false),
            R::Redo => self.travel(true),
            R::Reset => self.layers.reset(),
            R::Delete => self.layers.delete(),
            R::Select(tool) => {
                if self.tool == Text {
                    self.finish();
                }
                self.layers.escape();
                self.tool = tool;
            }
            R::Apply => self.finish(),
            R::Zoom(0) => {
                self.zoom = None;
            }
            R::Zoom(step) => {
                let old = self.zoom.unwrap_or(fit);
                let next = (old * 1.25_f32.powi(step)).clamp(fit.min(0.1), (fit * 2.).max(8.));
                self.zoom = Some(next);
            }
        }
        self.sync_image();
        None
    }

    fn keyboard(&self, ctx: &Context) -> Request {
        use Request as R;
        ctx.input(|i| {
            let key = |key| i.key_pressed(key);
            let cmd = i.modifiers.command;
            if key(Key::Escape) {
                return R::Escape;
            }
            if cmd && key(Key::S) {
                return R::Save;
            }
            if key(Key::Enter) {
                return if cmd { R::Save } else { R::Apply };
            }
            if self.tool == Text && self.layers.draft.is_some() {
                return R::None;
            }
            if key(Key::Delete) || key(Key::Backspace) {
                return R::Delete;
            }
            if cmd && (key(Key::Y) || (key(Key::Z) && i.modifiers.shift)) {
                return R::Redo;
            }
            if cmd && key(Key::Z) {
                return R::Undo;
            }
            if (cmd && key(Key::C)) || i.events.iter().any(|e| matches!(e, egui::Event::Copy)) {
                return R::Copy;
            }
            if key(Key::Num0) {
                return R::Zoom(0);
            }
            if key(Key::Plus) || key(Key::Equals) {
                return R::Zoom(1);
            }
            if key(Key::Minus) {
                return R::Zoom(-1);
            }
            if !cmd && !i.modifiers.alt {
                if key(Key::N) {
                    return R::Select(Badge);
                }
                if key(Key::V) {
                    return R::Select(Pointer);
                }
                for (tool, _, _, shortcut, _) in TOOLS {
                    if key(shortcut) {
                        return R::Select(tool);
                    }
                }
            }
            R::None
        })
    }

    pub fn show(&mut self, ctx: &Context) -> Option<Action> {
        self.show_in(ctx, None)
    }

    /// Paint over the desktop in the root viewport. The board's transfer
    /// animation would otherwise replay a frame across the transparent area.
    pub fn show_desktop(&mut self, ctx: &Context, bounds: Rect) -> Option<Action> {
        self.opening = None;
        let result = self.show_in(ctx, Some(bounds));
        // Esc belongs to the current draft, confirmation or editor only.
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        result
    }

    fn show_in(&mut self, ctx: &Context, desktop: Option<Rect>) -> Option<Action> {
        let was_confirming = self.confirm;
        let mut action = if let Some(bounds) = desktop {
            let sheet = egui::Area::new(egui::Id::new("desktop-annotation"))
                .order(egui::Order::Middle)
                .fixed_pos(bounds.min)
                .default_size(bounds.size())
                // The card placement already accounts for screen edges. An
                // old area size must not move this sheet on its first frame.
                .constrain(false)
                .fade_in(false);
            ctx.memory_mut(|memory| memory.set_modal_layer(sheet.layer()));
            sheet
                .show(ctx, |ui| {
                    ui.set_min_size(bounds.size());
                    self.panel(ui, bounds, true)
                })
                .inner
        } else {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| self.panel(ui, ui.max_rect(), false))
                .inner
        };
        let reveal = self.transitions.dialog(ctx, self.confirm);
        if self.confirm {
            match confirm_dialog(ctx, reveal, desktop) {
                Request::Close => action = Some(Action::Close),
                Request::Escape => self.confirm = false,
                _ if was_confirming && ctx.input(|i| i.key_pressed(Key::Escape)) => {
                    self.confirm = false
                }
                _ => {}
            }
        }
        action
    }

    fn panel(&mut self, ui: &mut Ui, full: Rect, floating: bool) -> Option<Action> {
        let ctx = &ui.ctx().clone();
        let view = egui::Rect::from_min_max(full.min + vec2(0., 64.), full.max - vec2(0., 121.));
        let limits = view.shrink(canvas_margin(view)).size().max(Vec2::splat(1.));
        let fit = (limits / self.size())
            .min_elem()
            .min((680. / self.size().max_elem()).clamp(1., 48.))
            .max(0.001);
        if self.confirm {
            ui.disable();
            ui.set_opacity(1.);
        }
        let mut request = if self.confirm {
            Request::None
        } else {
            self.keyboard(ctx)
        };
        let index = TOOLS
            .iter()
            .position(|tool| tool.0 == self.tool)
            .unwrap_or(0);
        let frame = self.transitions.frame(
            ctx,
            self.zoom.unwrap_or(fit),
            index as f32,
            self.layers.drawing(),
        );
        if frame.entrance >= 1. || ctx.input(|i| i.pointer.any_down()) {
            self.opening = None;
        }
        if floating {
            // Fade the shell without moving the input transform under the pen.
            ui.multiply_opacity(frame.entrance);
            ui.shrink_clip_rect(full.expand(20.));
            shadow(ui.painter(), full, SHEET_RADIUS, [0, 5], 25, 56);
            shadow(ui.painter(), full, SHEET_RADIUS, [0, 1], 5, 32);
            ui.shrink_clip_rect(full);
            ui.painter().rect_filled(full, SHEET_RADIUS, Color::WHITE);
            ui.painter().rect_filled(
                Rect::from_min_max(view.min, full.max - vec2(0., 44.)),
                0.,
                CANVAS,
            );
        } else {
            let radius = titlebar::radius(ctx);
            if let Some(opening) = &self.opening {
                opening.paint(ctx);
                ui.painter()
                    .rect_filled(full, radius, CANVAS.gamma_multiply(frame.entrance));
                ui.set_opacity(frame.entrance);
            } else {
                ui.painter().rect_filled(full, radius, CANVAS);
            }
            for (y, h) in [(full.top() + 32., 64.), (full.bottom() - 22., 44.)] {
                ui.painter().rect_filled(
                    Rect::from_center_size(pos2(full.center().x, y), vec2(full.width(), h)),
                    titlebar::band(radius, y < full.center().y),
                    Color::WHITE,
                );
            }
        }
        self.controls(ui, full, fit, frame, &mut request, floating);
        if !floating {
            ui.set_opacity(1.);
        }
        self.canvas(ui, view, fit, frame);
        if request == Request::None {
            return None;
        }
        ctx.request_repaint();
        self.dispatch(request, fit)
    }

    fn controls(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        fit: f32,
        frame: Frame,
        req: &mut Request,
        floating: bool,
    ) {
        use Request as R;
        let p = ui.painter().clone();
        let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
        let top = t + 32. - 4. * (1. - frame.entrance);
        let bottom = b - 22.;
        let center = rect.center().x;
        for y in [t + 64., b - 44.] {
            p.hline(l..=r, y, Stroke::new(1_f32, EDGE));
        }
        let (left, right) = if floating {
            (l, r)
        } else {
            let (left, right) = if cfg!(target_os = "macos") {
                (l + 72., r)
            } else {
                (l, r - 132.)
            };
            let header = Rect::from_min_size(rect.min, vec2(rect.width(), 64.));
            let tools = [
                Rect::from_center_size(pos2(left + 36., top), Vec2::splat(36.)),
                Rect::from_center_size(pos2(right - 156., top), vec2(276., 42.)),
            ];
            crate::board::titlebar::glass(&p, header);
            if crate::board::titlebar::window(ui, header, &tools) {
                *req = R::Close;
            }
            (left, right)
        };
        let button = |pos| Rect::from_center_size(pos, Vec2::splat(36.));
        if icon_button(
            ui,
            button(pos2(left + 36., top)),
            "x",
            "关闭 (Esc)",
            false,
            true,
        ) {
            *req = R::Close;
        }
        text(&p, pos2(left + 98., top), "图片标注", 17., INK);
        if rect.width() > 560. {
            let size = format!("{} × {}", self.image.width(), self.image.height());
            let label = p.layout_no_wrap(size, FontId::proportional(12.), GRAY);
            let at = pos2(left + 158., top - label.size().y / 2.);
            let badge = Rect::from_min_size(at, label.size()).expand2(vec2(10., 5.));
            if badge.right() < right - 300. {
                p.rect_filled(badge, 8., Color::from_rgb(243, 247, 252));
                p.galley(at, label, GRAY);
            }
        }
        if action_button(ui, pos2(right - 64., top), "check", "保存", true) {
            *req = R::Save;
        }
        if action_button(ui, pos2(right - 156., top), "copy", "复制", false) {
            *req = R::Copy;
        }
        if action_button(ui, pos2(right - 248., top), "download", "导出", false) {
            *req = R::Download;
        }

        let y = b - 93. + 10. * (1. - frame.entrance);
        let anchor = pos2(center, y);
        // Keep the tools in a single row on compact card editors. Tighten
        // spacing and hit regions together, keeping the icons at full size.
        let width = (rect.width() - 24.).clamp(1., 648.);
        let tray = Rect::from_center_size(anchor, vec2(width, 56.));
        shadow(&p, tray, 16, [0, 5], 20, 23);
        p.rect_filled(tray, 16., Color::WHITE);
        p.rect_stroke(tray, 16., Stroke::new(1_f32, EDGE), StrokeKind::Inside);
        let spacing = width / 648.;
        let x = |offset| tray.left() + offset * spacing;
        let tool_at = |i: f32| pos2(x(28. + i * 42.), y);
        let tool_size = (42. * spacing - 1.).min(36.);
        let active = Rect::from_center_size(tool_at(frame.tool_index), Vec2::splat(tool_size + 1.));
        if !matches!(self.tool, Badge | Pointer) {
            p.rect_filled(active, 10., ICE);
            p.rect_stroke(
                active,
                10.,
                Stroke::new(1_f32, Color::from_rgb(218, 232, 255)),
                StrokeKind::Inside,
            );
        }
        for (index, (tool, name, tip, _, _)) in TOOLS.iter().enumerate() {
            let hit = Rect::from_center_size(tool_at(index as f32), Vec2::splat(tool_size));
            if icon_button(ui, hit, name, tip, self.tool == *tool, true) {
                *req = R::Select(*tool);
            }
        }
        p.vline(x(312.), (y - 11.)..=(y + 11.), Stroke::new(1_f32, EDGE));
        let crop = hover(
            ui.ctx(),
            egui::Id::new("editor-crop-mode"),
            self.tool == Crop,
        );
        if self.tool == Crop {
            let y = y + 5. * (1. - crop);
            let ready =
                !self.layers.drawing() && self.layers.draft.as_ref().is_some_and(Mark::valid);
            let dimensions = self.layers.draft.as_ref().map_or_else(
                || "框选裁剪区域".into(),
                |m| {
                    let (_, _, w, h) = raster::bounds(m.rect());
                    format!("{w} × {h}")
                },
            );
            let apply = x(583.);
            let cancel = apply - (96. * spacing).max(88.);
            let label_width = cancel - 41. - x(312.);
            let size = if label_width < 105. { 12. } else { 13. };
            let label = crate::art::short(
                &p,
                &dimensions,
                FontId::proportional(size),
                label_width - 8.,
            );
            text(&p, pos2(x(312.) + label_width * 0.5, y), &label, size, GRAY);
            if action_button(ui, pos2(cancel, y), "x", "取消", false) {
                *req = R::Select(Pen);
            }
            ui.add_enabled_ui(ready, |ui| {
                if action_button(ui, pos2(apply, y), "check", "裁剪", true) {
                    *req = R::Apply;
                }
            });
        } else {
            let y = y + 5. * crop;
            let enabled = self.tool != Mosaic;
            let saturation = hover(ui.ctx(), egui::Id::new("editor-palette"), enabled);
            for (i, color) in COLORS.iter().copied().enumerate() {
                let pos = pos2(x(338. + i as f32 * 28.), y);
                let hit = Rect::from_center_size(pos, vec2(28. * spacing - 1., 29.));
                let response = ui.interact(hit, egui::Id::new(("editor-color", i)), Sense::click());
                if enabled && response.clicked() {
                    self.color = color;
                    self.layers.style(Some(color), None);
                }
                let (over, press) = feedback(&response, enabled);
                let selected = hover(
                    ui.ctx(),
                    response.id.with("chosen"),
                    enabled && self.color == color,
                );
                if enabled && response.hovered() {
                    response.on_hover_cursor(egui::CursorIcon::PointingHand);
                }
                let pos = pos + vec2(0., -1.8 * over + 1.5 * press);
                let radius = 9. * spacing + 0.9 * over - 1.5 * press;
                p.circle_filled(pos, radius, color.gamma_multiply(0.38 + 0.62 * saturation));
                p.circle_stroke(pos, radius, Stroke::new(1_f32, Color::from_black_alpha(26)));
                if selected > 0. {
                    p.circle_stroke(
                        pos,
                        radius + 1. + 2. * selected,
                        Stroke::new(1.5_f32, INK.gamma_multiply(selected)),
                    );
                }
            }
            p.vline(x(532.), (y - 11.)..=(y + 11.), Stroke::new(1_f32, EDGE));
            for i in 0..3 {
                let pos = pos2(x(560. + i as f32 * 31.), y);
                let bg = Rect::from_center_size(pos, vec2((31. * spacing - 1.).min(28.), 30.));
                let response = ui
                    .interact(bg, egui::Id::new(("editor-weight", i)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(["细", "中", "粗"][i]);
                if response.clicked() {
                    self.width = i;
                    self.layers.style(None, Some(self.weight(fit)));
                }
                let (over, press) = feedback(&response, true);
                let selected = hover(ui.ctx(), response.id.with("chosen"), self.width == i);
                p.rect_filled(
                    bg.shrink(1.4 * press),
                    7.,
                    ICE.gamma_multiply(selected.max(over * 0.7)),
                );
                let radius = (2. + 2. * i as f32) * (1. + 0.14 * over - 0.25 * press);
                p.circle_filled(pos, radius, mix(INK, BLUE, selected));
            }
        }

        let undo = self.layers.cursor > 0 || self.layers.draft.is_some();
        let redo = self.layers.redo();
        for (x, name, tip, request, enabled) in [
            (l + 34., "undo-2", "撤销", R::Undo, undo),
            (l + 72., "redo-2", "重做", R::Redo, redo),
            (l + 116., "rotate-ccw", "还原原图", R::Reset, self.dirty()),
            (
                l + 158.,
                "mouse-pointer-2",
                "选取或移动标注 (V)",
                R::Select(Pointer),
                true,
            ),
            (l + 196., "number", "连续编号 (N)", R::Select(Badge), true),
            (
                l + 234.,
                "trash-2",
                "删除选中标注 (Delete)",
                R::Delete,
                self.layers.selected.is_some(),
            ),
            (r - 153., "minus", "缩小 (-)", R::Zoom(-1), true),
            (r - 78., "plus", "放大 (+)", R::Zoom(1), true),
            (r - 34., "maximize", "适应窗口 (0)", R::Zoom(0), true),
        ] {
            if icon_button(
                ui,
                button(pos2(x, bottom)),
                name,
                tip,
                request == Request::Select(self.tool),
                enabled,
            ) {
                *req = request;
            }
        }
        let shown_zoom = if frame.entrance < 1. && self.zoom.is_none() {
            fit
        } else {
            frame.scale
        };
        let zoom = format!("{:.0}%", shown_zoom * 100.);
        text(&p, pos2(r - 116., bottom), &zoom, 12., GRAY);
        if rect.width() >= 795. {
            let (shortcut, hint) = if self.layers.selected.is_some() {
                ("拖动", "移动标注 · 双击可修改文字")
            } else if self.tool == Pointer {
                ("V", "点击选择标注 · 拖动控点缩放")
            } else if self.tool == Badge {
                ("N", "点击添加编号 · 拖动可移动")
            } else if self.zoom.is_some_and(|s| s > fit) {
                ("空格", "按住并拖动图片")
            } else {
                let (_, _, _, key, hint) = *TOOLS.iter().find(|t| t.0 == self.tool).unwrap();
                (key.name(), hint)
            };
            let hint = p.layout_no_wrap(hint.to_owned(), FontId::proportional(12.), GRAY);
            let w = if shortcut.chars().count() > 1 {
                38.
            } else {
                22.
            };
            let badge = Rect::from_center_size(
                pos2(center - hint.size().x / 2. - 4., bottom),
                vec2(w, 21.),
            );
            p.rect_filled(badge, 5., Color::from_rgb(246, 249, 253));
            p.rect_stroke(badge, 5., Stroke::new(1_f32, EDGE), StrokeKind::Inside);
            text(&p, badge.center(), shortcut, 11., GRAY);
            p.galley(
                pos2(badge.right() + 8., bottom - hint.size().y / 2.),
                hint,
                GRAY,
            );
        }
    }

    fn canvas(&mut self, ui: &mut Ui, view: Rect, fit: f32, frame: Frame) {
        let ctx = ui.ctx().clone();
        let scale = frame.scale;
        let size = self.size();
        // Keep pan in source coordinates while the zoom factor is changing.
        let max_pan = ((size * scale - view.size()) * 0.5 + Vec2::splat(canvas_margin(view)))
            .max(Vec2::ZERO)
            / scale;
        self.pan = self.pan.clamp(-max_pan, max_pan);
        let rect = Rect::from_center_size(view.center() + self.pan * scale, size * scale);
        let (rect, clip) = if let Some(opening) = &self.opening {
            let src = opening.source;
            let from = Rect::from_center_size(src.center(), size * (src.size() / size).min_elem());
            let rect = from.lerp_towards(&rect, frame.entrance);
            (rect, ui.max_rect().lerp_towards(&view, frame.entrance))
        } else {
            (rect, view)
        };
        self.last_rect = rect;
        let painter = ui.painter().with_clip_rect(clip);
        let clip = rect.intersect(view);
        shadow(&painter, rect, 2, [0, 5], 22, (44. * frame.entrance) as u8);
        painter.rect_stroke(rect, 1., Stroke::new(1_f32, EDGE), StrokeKind::Outside);
        painter.rect_filled(rect, 0., Color::WHITE);
        let response = ui.interact(
            clip,
            egui::Id::new("editor-canvas"),
            Sense::click_and_drag(),
        );
        let (hand, movement, wheel) = ctx.input(|i| {
            (
                i.key_down(Key::Space) || i.pointer.middle_down(),
                i.pointer.delta(),
                i.smooth_scroll_delta,
            )
        });
        let projection = View { rect, clip, size };
        if !self.confirm {
            let editing = self.tool == Text && self.layers.draft.is_some();
            if response.hovered() {
                ctx.set_cursor_icon(if hand && !editing {
                    egui::CursorIcon::Grab
                } else if self.tool == Text {
                    egui::CursorIcon::Text
                } else {
                    egui::CursorIcon::Crosshair
                });
                if wheel != Vec2::ZERO {
                    self.pan = (self.pan + wheel / scale).clamp(-max_pan, max_pan);
                    ctx.request_repaint();
                }
            }
            if hand && !editing && !self.layers.drawing() && response.dragged() {
                self.pan = (self.pan + movement / scale).clamp(-max_pan, max_pan);
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                ctx.request_repaint();
            } else {
                let gesture = ctx.input(Gesture::read);
                let allowed = gesture
                    .press
                    .map_or_else(|| response.hovered(), |p| clip.contains(p))
                    && (!hand || editing);
                let tool = (self.tool != Pointer).then_some(self.tool);
                let weight = self.weight(fit);
                if self.layers.input(
                    &ctx,
                    projection,
                    gesture,
                    allowed,
                    tool,
                    (self.color, weight),
                ) && let Some(m) = self.layers.current()
                {
                    self.tool = m.tool;
                    self.color = m.color;
                    self.width = m.nearest_width(fit, false);
                }
            }
        }
        self.sync_image();
        let texture = self.texture.get_or_insert_with(|| {
            let max = ctx.input(|i| i.max_texture_side as u32);
            let small;
            let longest = self.image.width().max(self.image.height());
            let upload = if longest > max {
                let scaled = |n| ((n as f32 * (max as f32 / longest as f32)).round() as u32).max(1);
                small = image::imageops::thumbnail(
                    &self.image,
                    scaled(self.image.width()),
                    scaled(self.image.height()),
                );
                &small
            } else {
                &self.image
            };
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [upload.width() as usize, upload.height() as usize],
                upload.as_raw(),
            );
            ctx.load_texture("editor-image", img, egui::TextureOptions::LINEAR)
        });
        painter.image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            if self.opening.is_some() {
                Color::WHITE
            } else {
                Color::from_white_alpha((255. * (0.38 + 0.62 * frame.entrance)) as u8)
            },
        );

        self.layers.paint(ui, &self.image, projection, false);
    }
}

fn preview(p: &Painter, image: &RgbaImage, mark: &Mark, view: View) {
    let scale = view.scale();
    let rect = view.rect;
    let project = |at: Pos2| view.point(at);
    let a = project(mark.points[0]);
    let b = project(mark.end());
    let r = Rect::from_two_pos(a, b);
    let stroke = Stroke::new(mark.weight * scale, mark.color);
    match mark.tool {
        Pen if mark.points.len() == 1 => {
            p.circle_filled(a, stroke.width * 0.5, mark.color);
        }
        Pen => {
            p.add(Shape::line(
                mark.points.iter().copied().map(project).collect(),
                stroke,
            ));
        }
        Rectangle => {
            p.rect_stroke(r, 0., stroke, StrokeKind::Middle);
        }
        Ellipse => {
            p.add(Shape::ellipse_stroke(r.center(), r.size() * 0.5, stroke));
        }
        Arrow => {
            p.line_segment([a, b], stroke);
            p.add(Shape::line(
                raster::arrow_head(a, b, stroke.width).to_vec(),
                stroke,
            ));
        }
        Crop => {
            let dark = Color::from_black_alpha(145);
            for mask in [
                Rect::from_min_max(rect.min, pos2(rect.right(), r.top())),
                Rect::from_min_max(pos2(rect.left(), r.bottom()), rect.max),
                Rect::from_min_max(pos2(rect.left(), r.top()), r.left_bottom()),
                Rect::from_min_max(r.right_top(), pos2(rect.right(), r.bottom())),
            ] {
                p.rect_filled(mask, 0., dark);
            }
            for n in [1. / 3., 2. / 3.] {
                let line = Stroke::new(1_f32, Color::from_white_alpha(155));
                p.vline(r.left() + r.width() * n, r.y_range(), line);
                p.hline(r.x_range(), r.top() + r.height() * n, line);
            }
            p.rect_stroke(
                r,
                0.,
                Stroke::new(1.5_f32, Color::WHITE),
                StrokeKind::Inside,
            );
        }
        Mosaic => {
            let (x, y, w, h) = raster::bounds(
                mark.rect()
                    .intersect(Rect::from_min_size(Pos2::ZERO, view.size)),
            );
            let step = mark.weight.max(3.).round() as u32;
            for top in (y..y + h).step_by(step as usize) {
                for left in (x..x + w).step_by(step as usize) {
                    let bottom = (top + step).min(y + h);
                    let right = (left + step).min(x + w);
                    let pixel = image.get_pixel((left + right) / 2, (top + bottom) / 2).0;
                    let area = Rect::from_min_max(
                        project(pos2(left as f32, top as f32)),
                        project(pos2(right as f32, bottom as f32)),
                    );
                    p.rect_filled(area, 0., Color::from_rgb(pixel[0], pixel[1], pixel[2]));
                }
            }
            p.rect_stroke(r, 0., Stroke::new(1_f32, Color::WHITE), StrokeKind::Inside);
        }
        Badge => {
            let diameter = mark.weight * scale;
            p.circle_filled(a, diameter * 0.5, mark.color);
            p.circle_stroke(
                a,
                diameter * 0.5,
                Stroke::new(1_f32, Color::from_white_alpha(155)),
            );
            p.text(
                a,
                Align2::CENTER_CENTER,
                &mark.text,
                FontId::proportional(diameter * raster::digit_size(mark)),
                raster::contrast(mark),
            );
        }
        Text | Pointer => {}
    }
}

fn text(p: &Painter, at: Pos2, s: &str, size: f32, color: Color) {
    p.text(
        at,
        Align2::CENTER_CENTER,
        s,
        FontId::proportional(size),
        color,
    );
}

fn icon_button(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    tip: &str,
    selected: bool,
    enabled: bool,
) -> bool {
    let at = rect.center();
    let resp = ui.interact(
        rect,
        egui::Id::new(("editor", name)),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let p = ui.painter();
    let (over, press) = feedback(&resp, enabled);
    let chosen = hover(ui.ctx(), resp.id.with("chosen"), selected);
    let visible = hover(ui.ctx(), resp.id.with("available"), enabled);
    let button = rect.shrink(1.8 * press);
    let offset = vec2(0., -0.8 * over + 1.4 * press);
    let tint = ICE.gamma_multiply((0.72 * over + 0.25 * press) * (1. - chosen));
    p.rect_filled(button, 9., tint);
    let idle = mix(Color::from_gray(190), INK, visible);
    let color = mix(idle, BLUE, chosen.max(over * 0.82));
    if name == "number" {
        p.circle_stroke(at + offset, 8. + over, Stroke::new(1.5_f32, color));
        text(p, at + offset, "1", 12., color);
    } else {
        icon(
            p,
            name,
            at + offset,
            18. + 1.4 * over + chosen - 2.8 * press,
            color,
        );
    }
    let clicked = enabled && resp.clicked();
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip);
    }
    clicked
}

fn shadow(p: &Painter, rect: Rect, radius: u8, offset: [i8; 2], blur: u8, opacity: u8) {
    let shade = egui::epaint::Shadow {
        offset,
        blur,
        spread: 0,
        color: Color::from_rgba_unmultiplied(41, 68, 110, opacity),
    };
    p.add(shade.as_shape(rect, radius));
}

fn action_button(ui: &mut Ui, at: Pos2, name: &str, title: &str, primary: bool) -> bool {
    let extra = title.chars().count().saturating_sub(2) as f32 * 14.;
    let bounds = Rect::from_center_size(at, vec2(82. + extra, 36.));
    let resp = ui
        .interact(
            bounds,
            egui::Id::new(("editor-action", title)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let (over, press) = feedback(&resp, ui.is_enabled());
    let p = ui.painter();
    let at = at + vec2(0., -over + 2. * press);
    let rect = Rect::from_center_size(at, bounds.size() - vec2(3., 2.) * press);
    let fg = if primary {
        let base = mix(BLUE, Color::from_rgb(39, 104, 240), over);
        let fill = mix(base, Color::from_rgb(30, 88, 200), press);
        let opacity = (32. + over * 22. - press * 24.) as u8;
        shadow(p, rect, 10, [0, 2], 8, opacity);
        p.rect_filled(rect, 10., fill);
        p.rect_stroke(
            rect.shrink(0.5),
            10.,
            Stroke::new(1_f32, Color::from_white_alpha(32)),
            StrokeKind::Inside,
        );
        Color::WHITE
    } else if name == "trash-2" {
        let red = Color::from_rgb(205, 63, 56);
        p.rect_filled(
            rect,
            10.,
            red.gamma_multiply(0.05 + over * 0.055 + press * 0.06),
        );
        red
    } else {
        p.rect_filled(rect, 10., ICE.gamma_multiply(0.84 * over + 0.16 * press));
        if name == "copy" {
            p.rect_stroke(
                rect,
                10.,
                Stroke::new(1_f32, mix(EDGE, BLUE, 0.4 * over)),
                StrokeKind::Inside,
            );
        }
        mix(INK, BLUE, over)
    };
    icon(
        p,
        name,
        at - vec2(18. + extra / 2., 0.),
        17. + over - 2. * press,
        fg,
    );
    text(p, at + vec2(12., 0.), title, 14., fg);
    resp.clicked()
}

fn confirm_dialog(ctx: &Context, reveal: f32, desktop: Option<Rect>) -> Request {
    let id = egui::Id::new("editor-discard");
    let area = egui::Modal::default_area(id)
        .constrain_to(desktop.unwrap_or_else(|| ctx.screen_rect()))
        .anchor(Align2::CENTER_CENTER, vec2(0., 10. * (1. - reveal)))
        .fade_in(false);
    let shade = Color::from_rgba_unmultiplied(18, 37, 65, (88. * reveal) as u8);
    if desktop.is_none() {
        titlebar::backdrop(ctx, area.layer(), shade);
    }
    let modal = egui::Modal::new(id)
        .area(area)
        .frame(egui::Frame::NONE)
        .backdrop_color(Color::TRANSPARENT)
        .show(ctx, |ui| {
            if let Some(bounds) = desktop {
                ui.shrink_clip_rect(bounds);
                ui.painter().rect_filled(bounds, SHEET_RADIUS, shade);
            }
            ui.multiply_opacity(reveal);
            let (rect, _) = ui.allocate_exact_size(vec2(340., 160.), Sense::hover());
            let p = ui.painter();
            shadow(p, rect, 18, [0, 9], 30, 50);
            p.rect_filled(rect, 18., Color::WHITE);
            let spot = rect.min + vec2(40., 40.);
            p.circle_filled(spot, 18., Color::from_rgb(255, 242, 224));
            icon(p, "circle-alert", spot, 20., Color::from_rgb(215, 126, 18));
            p.text(
                rect.min + vec2(70., 39.),
                Align2::LEFT_CENTER,
                "放弃本次修改？",
                FontId::proportional(18.),
                INK,
            );
            p.text(
                rect.min + vec2(24., 76.),
                Align2::LEFT_CENTER,
                "当前图片上的修改还没有保存。",
                FontId::proportional(14.),
                GRAY,
            );
            if action_button(
                ui,
                rect.min + vec2(142., 122.),
                "trash-2",
                "放弃修改",
                false,
            ) {
                Request::Close
            } else if action_button(ui, rect.min + vec2(262., 122.), "pencil", "继续标注", true)
            {
                Request::Escape
            } else {
                Request::None
            }
        });
    if modal.backdrop_response.clicked() {
        Request::Escape
    } else {
        modal.inner
    }
}

#[cfg(test)]
mod tests;
