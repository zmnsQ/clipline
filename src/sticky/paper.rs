use super::*;
use image::{ImageDecoder, ImageReader, RgbaImage};
use std::io::{BufRead, Seek};

fn decode(source: impl BufRead + Seek) -> Option<RgbaImage> {
    let mut decoder = ImageReader::new(source)
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 50_000_000 {
        return None;
    }
    let direction = decoder.orientation().ok();
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(direction) = direction {
        picture.apply_orientation(direction);
    }
    Some(picture.into_rgba8())
}
fn dropped(file: &DroppedFile) -> Option<RgbaImage> {
    if let Some(bytes) = &file.bytes
        && let Some(img) = decode(io::Cursor::new(bytes.as_ref()))
    {
        return Some(img);
    }
    let path = file.path.as_ref()?;
    let path = crate::history::local_file(path.to_str()?).filter(|p| p.is_file())?;
    decode(io::BufReader::new(std::fs::File::open(path).ok()?))
}

fn window_grip(ui: &Ui, id: &str, r: Rect, cursor: CursorIcon, action: View) {
    let id = ui.id().with(id);
    ui.interact(r, id, Sense::hover()).on_hover_cursor(cursor);
    // winit 0.30 reports NotSupported for drag_resize_window on AppKit.
    if cfg!(target_os = "macos") && matches!(action, View::BeginResize(_)) {
        resize_corner(ui, id.with(ui.ctx().viewport_id()), r);
        return;
    }
    // The window manager owns the gesture and may consume its release.
    // Start from each fresh press, even if egui still considers the last
    // drag active. Never grab a click already released in the same frame.
    let pressed = ui.input(|input| {
        input.events.iter().rev().find_map(|event| match event {
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                ..
            } => Some(*pressed && r.contains(*pos)),
            _ => None,
        })
    });
    if pressed == Some(true) {
        ui.ctx().send_viewport_cmd(action);
    }
}

fn resize_corner(ui: &Ui, id: Id, grip: Rect) {
    let frame = ui.max_rect();
    let mut inset = ui.data(|d| d.get_temp::<Vec2>(id));
    let mut size = None;
    ui.input(|input| {
        for event in &input.events {
            match *event {
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    ..
                } => {
                    inset = (pressed && grip.contains(pos)).then(|| frame.max - pos);
                }
                Event::WindowFocused(false) => inset = None,
                Event::PointerMoved(pos) => {
                    // Measure from the fixed top left. An earlier size request
                    // may still be in flight when the next pointer event arrives.
                    if let Some(offset) = inset {
                        size = Some((pos - frame.min + offset).max(MIN));
                    }
                }
                _ => {}
            }
        }
    });
    if let Some(offset) = inset {
        ui.data_mut(|d| d.insert_temp(id, offset));
        ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
    } else {
        ui.data_mut(|d| d.remove::<Vec2>(id));
    }
    if let Some(size) = size.filter(|s| (*s - frame.size()).length_sq() > 0.1) {
        ui.ctx().send_viewport_cmd(View::InnerSize(size));
    }
}

fn chip(ui: &Ui, r: Rect, glyph: &str, name: &str, hint: &str, ink: Color32) -> bool {
    let hit = area(ui, glyph, r, hint);
    let hot = motion::hover(ui.ctx(), hit.id, hit.hovered());
    let t = motion::fade(
        ui.ctx(),
        hit.id.with("press"),
        hit.is_pointer_button_down_on(),
        0.08,
    );
    let r = r.shrink(1.5 * t);
    let p = ui.painter();
    p.rect_filled(r, 10, white((85. + 110. * hot) as u8));
    let c = if name.is_empty() {
        r.center()
    } else {
        r.left_center() + vec2(16., 0.)
    };
    icon(p, glyph, c, 16., ink);
    if !name.is_empty() {
        centered(p, r.center() + vec2(10., 0.), name, 13., ink);
    }
    hit.clicked()
}
impl Paper {
    fn attach(&mut self, store: &mut Store, image: &RgbaImage) {
        if image.is_empty() || image.len() > 200_000_000 {
            self.warn("图片尺寸太大，请缩小后再试");
            return;
        }
        // Commit removals before checking the attachment limit.
        if self.modified.is_some()
            && let Err(e) = self.save(store, false)
        {
            self.warn(e);
            return;
        }
        match store.attach_sticky(self.id, image) {
            Ok(id) => {
                self.data.images.push(id);
            }
            Err(err) => self.warn(err),
        }
    }

    fn paste(&mut self, store: &mut Store) {
        let clip = arboard::Clipboard::new()
            .and_then(|mut c| c.get_image())
            .ok()
            .and_then(|img| {
                RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())
            });
        if let Some(img) = clip {
            self.attach(store, &img);
        } else {
            self.warn("剪贴板里没有可用的图片");
        }
    }

    fn new_task(&mut self) {
        self.focus_task = Some(self.data.tasks.len());
        self.data.tasks.push(Task::default());
        self.changed();
    }

    fn header(&mut self, ui: &Ui, r: Rect, ink: Color32) -> bool {
        let cy = r.top() + 24.;
        let p = ui.painter();
        window_grip(
            ui,
            "move",
            rect(r.left() + 4., r.top() + 3., r.width() - 129., 40.),
            CursorIcon::Grab,
            View::StartDrag,
        );
        let count = self.data.tasks.len();
        let done = self.data.tasks.iter().filter(|t| t.done).count();
        let c = pos2(r.left() + 25., cy);
        if count == 0 {
            icon(p, "notebook-pen", c, 19., ink);
        } else {
            p.circle_stroke(c, 8., Stroke::new(2.2_f32, ink.gamma_multiply(0.17)));
            let amount = motion::glide(
                ui.ctx(),
                ui.id().with("done"),
                done as f32 / count as f32,
                0.23,
            );
            if amount > 0. {
                let arc = (0..=36)
                    .map(|k| {
                        c + Vec2::angled(std::f32::consts::TAU * (k as f32 / 36. * amount - 0.25))
                            * 8.
                    })
                    .collect();
                p.add(Shape::line(arc, Stroke::new(2.3_f32, ink)));
            }
            if count == done {
                icon(p, "check", c, 11., ink);
            }
        }
        label(p, pos2(r.left() + 42., cy), "便利贴", 15., ink);
        if count > 0 {
            label(
                p,
                pos2(r.left() + 96., cy),
                &format!("{done}/{count}"),
                12.,
                ink,
            );
        }
        if r.width() > 338. {
            for i in -1..=1 {
                for j in [-1, 1] {
                    p.circle_filled(
                        pos2(r.center().x + 5. * i as f32, cy + 2.5 * j as f32),
                        1.25,
                        ink.gamma_multiply(0.38),
                    );
                }
            }
        }
        let pin = center(r.right() - 108., cy, 30., 30.);
        let active = self.data.pinned;
        if active {
            p.rect_filled(pin, 10, white(155));
        }
        if chip(
            ui,
            pin,
            if active { "pin-off" } else { "pin" },
            "",
            if active {
                "取消置顶"
            } else {
                "置顶这张便利贴"
            },
            if active { BLUE } else { ink },
        ) {
            self.data.pinned = !active;
            self.changed();
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        chip(
            ui,
            center(r.right() - 49., cy, 76., 30.),
            "panel-top",
            "挂回",
            "挂回晾衣绳",
            ink,
        )
    }

    fn toolbar(&mut self, ui: &Ui, r: Rect, ink: Color32, store: &mut Store) {
        let cy = r.bottom() - 25.;
        let x = r.left();
        if chip(
            ui,
            center(x + 46., cy, 68., 31.),
            "check-square",
            "待办",
            "添加待办",
            ink,
        ) {
            self.new_task();
        }
        if chip(
            ui,
            center(x + 107., cy, 36., 31.),
            "image-plus",
            "",
            if cfg!(target_os = "linux") {
                "粘贴图片或直接拖入"
            } else {
                "添加图片"
            },
            ink,
        ) {
            #[cfg(any(windows, target_os = "macos"))]
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("图片", &["png", "jpg", "jpeg"])
                .pick_file()
            {
                if let Some(img) = dropped(&DroppedFile {
                    path: Some(path),
                    ..Default::default()
                }) {
                    self.attach(store, &img);
                } else {
                    self.warn("无法读取图片，请选择 PNG 或 JPEG");
                }
            }
            #[cfg(target_os = "linux")]
            self.paste(store);
        }
        if chip(
            ui,
            center(x + 150., cy, 36., 31.),
            "clipboard-paste",
            "",
            "粘贴剪贴板图片",
            ink,
        ) {
            self.paste(store);
        }
        for i in 0..5 {
            let x = r.right() - 33. - (4 - i) as f32 * if r.width() > 332. { 25. } else { 21. };
            let c = pos2(x, cy);
            let hit = area(
                ui,
                ("tint", i),
                Rect::from_center_size(c, Vec2::splat(21.)),
                ["奶油黄", "薄荷绿", "晴空蓝", "桃花粉", "薰衣草紫"][i],
            );
            let radius = 8. + motion::hover(ui.ctx(), hit.id, hit.hovered());
            let p = ui.painter();
            p.circle_filled(c, radius + 1., WHITE);
            p.circle_filled(
                c,
                radius,
                motion::mix(
                    sticky_color(i as u8),
                    rgb([0xffbc26, 0x2cc48e, 0x429df5, 0xf47f95, 0xa479f9][i]),
                    0.47,
                ),
            );
            if i as u8 == self.color {
                icon(p, "check", c, 13., ink);
            }
            if hit.clicked() {
                self.color = i as u8;
                self.changed();
            }
        }
        let grip = r.right_bottom() - vec2(3., 3.);
        for n in [5., 9., 13.] {
            ui.painter().line_segment(
                [grip - vec2(n, 2.), grip - vec2(2., n)],
                Stroke::new(1.3_f32, ink.gamma_multiply(0.50)),
            );
        }
        window_grip(
            ui,
            "resize",
            Rect::from_min_size(grip - vec2(17., 17.), Vec2::splat(18.)),
            CursorIcon::ResizeNwSe,
            View::BeginResize(ResizeDirection::SouthEast),
        );
    }

    fn tasks(&mut self, ui: &mut Ui, ink: Color32) {
        let mut remove = None;
        let mut add = false;
        let mut changed = false;
        let width = ui.available_width();
        for (index, t) in self.data.tasks.iter_mut().enumerate() {
            let (r, _) = ui.allocate_exact_size(vec2(width, 32.), Sense::hover());
            let pt = r.left_center() + vec2(12., 0.);
            let hit = area(
                ui,
                ("task", index),
                Rect::from_center_size(pt, Vec2::splat(24.)),
                "",
            );
            if hit.clicked() {
                t.done = !t.done;
                changed = true;
            }
            let progress = motion::fade(ui.ctx(), hit.id.with("complete"), t.done, 0.16);
            let p = ui.painter();
            p.circle_filled(pt, 8.5, motion::mix(white(155), ink, progress));
            p.circle_stroke(pt, 8.5, Stroke::new(1.4_f32, ink.gamma_multiply(0.64)));
            if progress > 0. {
                icon(p, "check", pt, 14. * progress, WHITE);
            }
            let body = rect(r.left() + 29., r.top() + 1., r.width() - 54., 30.);
            let id = ui.id().with(("todo-edit", index));
            let edit = TextEdit::singleline(&mut t.text)
                .id(id)
                .font(font(15.5))
                .text_color(motion::mix(INK, ink, progress * 0.71))
                .desired_width(body.width())
                .char_limit(4096)
                .frame(false)
                .hint_text("新待办");
            let res = ui.put(body, edit);
            if self.focus_task == Some(index) {
                res.request_focus();
                res.scroll_to_me(Some(Align::Center));
                self.focus_task = None;
            }
            changed |= res.changed();
            if res.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                if t.text.trim().is_empty() {
                    remove = Some(index);
                } else {
                    add = true;
                }
            }
            if progress > 0. && !res.has_focus() {
                let length = ui
                    .painter()
                    .layout_no_wrap(t.text.clone(), font(15.5), ink)
                    .size()
                    .x
                    .min(body.width());
                ui.painter().line_segment(
                    [
                        body.left_center(),
                        body.left_center() + vec2(length * progress, 0.),
                    ],
                    Stroke::new(1.25_f32, ink),
                );
            }
            let close = area(
                ui,
                ("del-task", index),
                center(r.right() - 11., pt.y, 22., 24.),
                "移除待办",
            );
            if close.clicked() {
                remove = Some(index);
            }
            if ui.rect_contains_pointer(r) || res.has_focus() {
                icon(
                    ui.painter(),
                    "x",
                    close.rect.center(),
                    15.,
                    if close.hovered() { RED } else { ink },
                );
            }
        }
        if let Some(index) = remove {
            self.data.tasks.remove(index);
            self.focus_task = None;
            changed = true;
        }
        if add {
            self.new_task();
        }
        if changed {
            self.changed();
        }
    }

    fn images(&mut self, ui: &mut Ui, store: &Store) {
        let width = ui.available_width();
        let mut remove = None;
        for &id in &self.data.images {
            if let std::collections::hash_map::Entry::Vacant(entry) = self.thumbs.entry(id)
                && let Ok(image) = store.sticky_image(self.id, id, true)
            {
                entry.insert(texture(ui.ctx(), "sticky-photo", &image));
            }
            let image = self.thumbs.get(&id);
            let height = image.map_or(52., |tex| {
                (width * tex.size_vec2().y / tex.size_vec2().x).clamp(60., 224.)
            });
            let (r, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            if let Some(tex) = image {
                let uv = rect(0., 0., 1., 1.);
                ui.painter().add(
                    egui::epaint::RectShape::filled(contain(tex, r), 10, WHITE)
                        .with_texture(tex.id(), uv),
                );
            } else {
                centered(ui.painter(), r.center(), "图片无法读取", 14., SUB);
            }
            if ui.rect_contains_pointer(r) {
                let close = area(
                    ui,
                    ("del-image", id),
                    center(r.right() - 17., r.top() + 17., 26., 26.),
                    "移除图片",
                );
                ui.painter()
                    .circle_filled(close.rect.center(), 12., white(230));
                icon(
                    ui.painter(),
                    "x",
                    close.rect.center(),
                    15.,
                    if close.hovered() { RED } else { INK },
                );
                if close.clicked() {
                    remove = Some(id);
                }
            }
        }
        if let Some(id) = remove {
            self.data.images.retain(|&k| k != id);
            self.thumbs.remove(&id);
            self.changed();
        }
    }
    pub(super) fn sheet(&mut self, ui: &mut Ui, store: &mut Store) -> bool {
        let r = ui.max_rect();
        let ctx = ui.ctx().clone();
        let bg = sticky_color(self.color);
        let tween = |index: usize| {
            motion::glide(
                &ctx,
                ui.id().with(("paper", index)),
                f32::from(bg[index]),
                0.19,
            )
            .round() as u8
        };
        let bg = Color32::from_rgb(tween(0), tween(1), tween(2));
        let ink = crate::card::sticky_accent(self.color);
        let p = ui.painter().clone();
        p.rect_filled(r, 15, bg);
        let content = rect(
            r.left() + 6.,
            r.top() + 47.,
            r.width() - 12.,
            (r.height() - 96.).max(40.),
        );
        p.rect_filled(content, 11, white(117));
        p.rect_stroke(r, 15, Stroke::new(1_f32, white(196)), StrokeKind::Inside);
        let hang = self.header(ui, r, ink);
        let (hover, files) = platform::desktop::incoming(&ctx);
        // egui-winit emits Paste for text but only a V release for a bitmap.
        // Don't intercept a normal text paste or a global shortcut.
        let paste = ctx.input(|i| {
            for event in &i.events {
                match event {
                    Event::Paste(_) => self.pasting_text = true,
                    Event::WindowFocused(false) => self.pasting_text = false,
                    Event::Key {
                        key: Key::V,
                        pressed: false,
                        modifiers,
                        ..
                    } => {
                        if !std::mem::take(&mut self.pasting_text)
                            && modifiers.command
                            && !modifiers.shift
                            && !modifiers.alt
                        {
                            return true;
                        }
                    }
                    _ => {}
                }
            }
            false
        });
        if paste {
            self.paste(store);
        }
        for file in files.iter().take(StickyData::MAX_IMAGES) {
            if self.data.images.len() >= StickyData::MAX_IMAGES {
                self.warn("每张便利贴最多添加 6 张图片");
                break;
            }
            match dropped(file) {
                Some(img) => self.attach(store, &img),
                None => self.warn("请拖入 PNG 或 JPEG 图片"),
            }
        }
        self.toolbar(ui, r, ink, store);
        let space = content.shrink2(vec2(11., 9.));
        ui.scope_builder(UiBuilder::new().max_rect(space), |ui| {
            ui.set_clip_rect(space);
            ui.spacing_mut().item_spacing.y = 5.;
            ScrollArea::vertical()
                .id_salt("note-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let empty = self.data.images.is_empty() && self.data.tasks.is_empty();
                    let row_count = if empty {
                        ((space.height() - 10.) / 22.).floor() as usize
                    } else {
                        1
                    };
                    let editor = TextEdit::multiline(&mut self.text)
                        .id(ui.id().with("body"))
                        .desired_width(ui.available_width())
                        .desired_rows(row_count.max(1))
                        .char_limit(500_000)
                        .hint_text(RichText::new("写点什么…").color(ink.gamma_multiply(0.62)))
                        .font(font(17.))
                        .frame(false);
                    let response = ui.add(editor);
                    if self.focus && self.focus_task.is_none() {
                        response.request_focus();
                    }
                    if response.changed() {
                        self.changed();
                    }
                    self.tasks(ui, ink);
                    self.images(ui, store);
                });
        });
        if hover {
            p.rect_filled(content, 11, white(215));
            p.rect_stroke(content, 11, Stroke::new(1.6_f32, ink), StrokeKind::Inside);
            centered(&p, content.center(), "松开添加图片", 16., ink);
        }
        if let Some((err, until)) = &self.error {
            let remaining = until.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                let r = center(
                    content.center().x,
                    content.bottom() - 22.,
                    content.width() - 18.,
                    32.,
                );
                p.rect_filled(r, 12, white(250));
                centered(
                    &p,
                    r.center(),
                    &short(&p, err, font(13.), r.width() - 16.),
                    13.,
                    RED,
                );
                ctx.request_repaint_after(remaining);
            } else {
                self.error = None;
            }
        }
        hang
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn a_native_move_can_consume_its_release_without_blocking_the_next_press() {
        let ctx = Context::default();
        let starts = |events| {
            let out = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        window_grip(
                            ui,
                            "move",
                            rect(4., 3., 239., 40.),
                            CursorIcon::Grab,
                            View::StartDrag,
                        );
                    });
                },
            );
            out.viewport_output
                .values()
                .flat_map(|v| &v.commands)
                .filter(|cmd| matches!(cmd, View::StartDrag))
                .count()
        };
        let at = pos2(42., 24.);
        assert_eq!(starts(vec![button(at, true)]), 1);
        assert_eq!(starts(vec![Event::PointerMoved(at)]), 0);
        assert_eq!(starts(vec![button(at, true)]), 1);
        assert_eq!(starts(vec![button(at, true), button(at, false)]), 0);
        assert_eq!(starts(vec![button(pos2(260., 24.), true)]), 0);
    }

    #[test]
    fn appkit_corner_uses_the_grab_inset_even_before_the_last_resize_is_applied() {
        let ctx = Context::default();
        let step = |events| {
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(rect(0., 0., 368., 382.)),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        resize_corner(ui, Id::new("corner"), rect(348., 362., 18., 18.));
                    });
                },
            );
            out.viewport_output
                .values()
                .flat_map(|v| &v.commands)
                .find_map(|cmd| match cmd {
                    View::InnerSize(size) => Some(*size),
                    _ => None,
                })
        };
        let at = pos2(359., 373.);
        assert_eq!(step(vec![button(at, true)]), None);
        assert_eq!(
            step(vec![Event::PointerMoved(at + vec2(6., 68.))]),
            Some(vec2(374., 450.))
        );
        assert_eq!(
            step(vec![Event::PointerMoved(at + vec2(24., 76.))]),
            Some(vec2(392., 458.))
        );
        assert_eq!(step(vec![Event::PointerMoved(pos2(27., 90.))]), Some(MIN));
        assert_eq!(
            step(vec![
                button(at, false),
                Event::PointerMoved(at + vec2(9., 9.))
            ]),
            None
        );
    }
}
