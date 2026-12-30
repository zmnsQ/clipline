use super::*;
use crate::{
    card::{file_icon, kind_icon, paper_color, sticky_color, sticky_preview},
    motion::{ease_out, enabled, fade, glide, hover, mix, smooth},
};
use egui::*;

mod attachment;
mod bindings;
mod card_menu;
mod rendering;
pub(super) use attachment::Placement;
pub(crate) use bindings::BindingsPanel;

// Keep the dialog in place during its short exit, with input already disabled.
// A replacement dialog shares the dim backdrop with its predecessor.
#[derive(Clone, Copy)]
struct Transition {
    panel: Id,
    start: f64,
    closing_from: Option<f32>,
    replacing: bool,
}

impl Transition {
    fn opacity(self, now: f64) -> f32 {
        let age = (now - self.start) as f32;
        if let Some(from) = self.closing_from {
            from * (1. - smooth(age / 0.12))
        } else {
            ease_out(age / 0.19)
        }
    }
}

impl App {
    pub fn write(&mut self, id: Option<u64>) {
        if let Some(id) = id
            && self
                .store
                .data
                .find(id)
                .is_some_and(|i| i.kind == Kind::Sticky)
        {
            self.operate(Operation::Pin(id));
            return;
        }
        if id.is_none() {
            self.tools.card = None;
        }
        let (text, color) = id
            .and_then(|v| self.store.data.find(v))
            .map(|c| (c.text.clone(), c.color))
            .unwrap_or((String::new(), 1));
        self.tools.dialog = Some(Dialog::Write {
            edit: id,
            text,
            color,
            focus: true,
        })
    }
    pub fn dialogs(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.tools.dialog.take() else {
            return;
        };
        let tag = match &dialog {
            Dialog::Settings => "settings",
            Dialog::Rendering => "rendering",
            Dialog::Shortcuts(_) => "shortcuts",
            Dialog::Write { .. } => "write",
            Dialog::Remove(_) => "delete",
            Dialog::CardMenu(_) => "card-menu",
            Dialog::Detail(id)
                if self
                    .store
                    .data
                    .find(*id)
                    .is_some_and(|item| item.kind.image()) =>
            {
                "image"
            }
            Dialog::Detail(_) => "detail",
        };
        let card = self.tools.card.filter(|(key, _)| match &dialog {
            Dialog::CardMenu(id)
            | Dialog::Detail(id)
            | Dialog::Write { edit: Some(id), .. }
            | Dialog::Remove(Remove::One(id)) => id == key,
            _ => false,
        });
        self.tools.card = card;
        // A quick menu must always have a live paper on this surface.
        if let Dialog::CardMenu(id) = &dialog
            && (card.is_none() || self.store.data.find(*id).is_none())
        {
            return;
        }
        let panel = Id::new(("dialog", ctx.viewport_id(), tag, card.map(|(key, _)| key)));
        let state = Id::new(("dialog-transition", ctx.viewport_id()));
        let now = ctx.input(|i| i.time);
        let animate = enabled(ctx);
        let previous = ctx.data(|d| d.get_temp::<Transition>(state));
        let mut transition = previous.filter(|v| v.panel == panel).unwrap_or(Transition {
            panel,
            start: now,
            closing_from: None,
            replacing: previous.is_some(),
        });
        let closing = transition.closing_from.is_some();
        let alpha = if animate { transition.opacity(now) } else { 1. };
        if closing && (!animate || alpha <= 0.) {
            ctx.data_mut(|d| d.remove::<Transition>(state));
            ctx.request_repaint();
            return;
        }
        if alpha < 1. || closing {
            ctx.request_repaint();
        }
        let (close, dismissed) = if let Some((key, origin)) = card {
            let kind = self
                .store
                .data
                .find(key)
                .map_or(Kind::Text, |item| item.kind);
            let placement = Placement::for_dialog(
                ctx.screen_rect(),
                origin,
                &dialog,
                kind,
                self.card_panel_scale(),
            );
            let preview = matches!(dialog, Dialog::Detail(_) | Dialog::CardMenu(_));
            let (close, bounds) =
                placement.show(ctx, panel, alpha, !preview, closing, |ui, size| {
                    self.dialog_content(ctx, ui, &mut dialog, Some(size))
                });
            self.tools.bounds = Some(bounds);
            let established = previous.is_some_and(|v| v.panel == panel);
            let outside = established
                && ctx.input(|input| {
                    (input.pointer.any_pressed()
                        && input
                            .pointer
                            .interact_pos()
                            .is_some_and(|p| !bounds.contains(p)))
                        || (preview
                            && input
                                .events
                                .iter()
                                .any(|ev| matches!(ev, Event::WindowFocused(false))))
                });
            let dismissed = ctx.input(|i| i.key_pressed(Key::Escape))
                || (outside && !matches!(dialog, Dialog::Write { .. }));
            (close, dismissed)
        } else {
            let dim = if transition.replacing && !closing {
                1.
            } else {
                alpha
            };
            let slide = (1. - alpha) * if closing { 7. } else { 11. };
            let popup = Modal::new(panel)
                .area(
                    Modal::default_area(panel)
                        .fade_in(false)
                        .anchor(Align2::CENTER_CENTER, vec2(0., slide)),
                )
                .backdrop_color(if self.tools.desktop {
                    Color32::TRANSPARENT
                } else {
                    Color32::from_rgba_unmultiplied(20, 39, 65, 86).gamma_multiply(dim)
                })
                .frame(
                    Frame::new()
                        .fill(WHITE.gamma_multiply(alpha))
                        .corner_radius(22)
                        .inner_margin(26)
                        .shadow(Shadow {
                            offset: [0, 15],
                            blur: 48,
                            spread: 0,
                            color: Color32::from_rgba_unmultiplied(19, 40, 72, 59)
                                .gamma_multiply(alpha),
                        }),
                );
            let modal = popup.show(ctx, |ui| {
                if ui.is_sizing_pass() {
                    ctx.request_discard("measure dialog");
                }
                if closing {
                    ui.disable();
                }
                ui.set_opacity(alpha);
                self.dialog_content(ctx, ui, &mut dialog, None)
            });
            if self.tools.desktop {
                self.tools.bounds = Some(modal.response.rect);
            }
            let dismissed = if matches!(&dialog, Dialog::Write { .. }) {
                ctx.input(|i| i.key_pressed(Key::Escape))
            } else {
                modal.should_close()
            };
            (modal.inner, dismissed)
        };
        if self.tools.editor.is_some() {
            ctx.data_mut(|d| d.remove::<Transition>(state));
            ctx.request_repaint();
            return;
        }
        if self.tools.dialog.is_some() {
            ctx.request_repaint();
        } else if !closing && (close || dismissed) {
            ctx.request_repaint();
            if !animate || alpha <= 0. {
                ctx.data_mut(|d| d.remove::<Transition>(state));
                return;
            }
            transition.start = now;
            transition.closing_from = Some(alpha);
        }
        if self.tools.dialog.is_none() {
            self.tools.dialog = Some(dialog);
        }
        ctx.data_mut(|d| d.insert_temp(state, transition));
    }

    fn dialog_content(
        &mut self,
        ctx: &Context,
        ui: &mut Ui,
        dialog: &mut Dialog,
        attached: Option<Vec2>,
    ) -> bool {
        let mut close = false;
        let img = matches!(&*dialog,Dialog::Detail(id) if self.store.data.find(*id).is_some_and(|i|i.kind.image()));
        let w = match dialog {
            Dialog::Remove(_) => 386.,
            Dialog::Detail(_) if img => (ctx.screen_rect().width() - 146.).min(940.),
            _ => 510.,
        };
        let h = match dialog {
            Dialog::Remove(_) => 164.,
            Dialog::Settings | Dialog::Rendering | Dialog::Shortcuts(_) => 516.,
            Dialog::Write { .. } => 366.,
            Dialog::Detail(_) if img => (ctx.screen_rect().height() - 140.).min(704.),
            Dialog::Detail(_) | Dialog::CardMenu(_) => 358.,
        };
        let size = attached.unwrap_or(vec2(w, h));
        let w = size.x;
        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
        let x = r.left();
        let y = r.top();
        let p = ui.painter().clone();
        let heading = match &*dialog {
            Dialog::CardMenu(id) => return self.card_menu(ui, r, *id),
            Dialog::Settings => "设置",
            Dialog::Rendering => "渲染信息",
            Dialog::Shortcuts(_) => "快捷键",
            Dialog::Write { edit, .. } => {
                if edit.is_some() {
                    "编辑内容"
                } else {
                    "添加内容"
                }
            }
            Dialog::Remove(mode) => match mode {
                Remove::Samples => "移除示例内容？",
                Remove::One(id)
                    if self
                        .store
                        .data
                        .find(*id)
                        .is_some_and(|i| i.kind == Kind::Sticky) =>
                {
                    "删除这张便利贴？"
                }
                Remove::One(id)
                    if self
                        .store
                        .data
                        .find(*id)
                        .is_some_and(|i| i.kind == Kind::File) =>
                {
                    "移除文件记录？"
                }
                Remove::One(_) => "删除这条记录？",
                Remove::All => "清空全部记录？",
            },
            Dialog::Detail(id) => match self.store.data.find(*id).map(|i| i.kind) {
                Some(Kind::File) => "文件详情",
                Some(Kind::Text) => "文本详情",
                Some(Kind::Sticky) => "便利贴预览",
                Some(Kind::Link) => "链接详情",
                Some(Kind::Shot) => "截图预览",
                _ => "图片预览",
            },
        };
        let (glyph, tint) = match &*dialog {
            Dialog::Settings => ("settings-2", BLUE),
            Dialog::Rendering | Dialog::Shortcuts(_) => ("chevron-left", BLUE),
            Dialog::Write { .. } => ("square-pen", BLUE),
            Dialog::Remove(_) => ("trash-2", RED),
            Dialog::Detail(id) | Dialog::CardMenu(id) => self
                .store
                .data
                .find(*id)
                .map(kind_icon)
                .unwrap_or(("image", BLUE)),
        };
        let badge = rect(x, y, 36., 36.);
        p.rect_filled(badge, 11, mix(WHITE, tint, 0.11));
        icon(&p, glyph, badge.center(), 20., tint);
        for dx in [0., 0.5] {
            label(&p, pos2(x + 48. + dx, y + 18.), heading, 20., INK);
        }
        if tool(
            ui,
            center(r.right() - 14., y + 18., 32., 32.),
            "x",
            "关闭",
            false,
        ) {
            close = true;
        }
        match dialog {
            Dialog::Settings => self.settings(ui, r),
            Dialog::Rendering => {
                if area(ui, "back-to-settings", badge, "返回设置").clicked() {
                    self.tools.dialog = Some(Dialog::Settings);
                } else {
                    self.rendering_settings(ui, r);
                }
            }
            Dialog::Shortcuts(panel) => {
                if area(ui, "back-to-settings", badge, "返回设置").clicked() {
                    self.platform.recording(false);
                    self.tools.dialog = Some(Dialog::Settings);
                } else {
                    self.shortcut_settings(ui, r, panel);
                }
            }
            Dialog::Write {
                edit,
                text,
                color,
                focus,
            } => {
                if edit.is_some_and(|id| {
                    self.store
                        .data
                        .find(id)
                        .is_some_and(|i| i.kind == Kind::Sticky)
                }) {
                    return true;
                }
                let save_key = ui.is_enabled()
                    && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
                let box_r = rect(x, y + 56., w, 200.);
                let edit_id = ui.id().with(("draft_edit", *edit));
                let focused = hover(
                    ctx,
                    edit_id.with("focus"),
                    ctx.memory(|m| m.has_focus(edit_id)),
                );
                let paper = mix(rgb(0xf8fafc), paper_color(*color), 0.4);
                let [red, green, blue] = std::array::from_fn(|channel| {
                    glide(
                        ctx,
                        edit_id.with(("paper", channel)),
                        paper[channel] as f32,
                        0.16,
                    )
                    .round() as u8
                });
                p.rect_filled(box_r, 13, Color32::from_rgb(red, green, blue));
                p.rect_stroke(
                    box_r,
                    13,
                    Stroke::new(1. + focused * 0.5, mix(EDGE, BLUE, focused * 0.70)),
                    StrokeKind::Inside,
                );
                let mut field = box_r.shrink(15.);
                field.max.y -= 23.;
                ui.scope_builder(UiBuilder::new().max_rect(field), |ui| {
                    ScrollArea::vertical()
                        .id_salt(("draft", *edit))
                        .show(ui, |ui| {
                            let res = ui.add(
                                TextEdit::multiline(text)
                                    .id(edit_id)
                                    .hint_text(RichText::new("输入文字或粘贴链接…").color(DIM))
                                    .desired_width(field.width())
                                    .frame(false)
                                    .font(font(16.))
                                    .desired_rows(7),
                            );
                            if *focus && !ui.is_sizing_pass() {
                                res.request_focus();
                                *focus = false;
                            }
                        });
                });
                let length = if text.len() > 2_000_000 {
                    "内容超出 2 MB".to_owned()
                } else {
                    format!("{} 字", text.chars().count())
                };
                p.text(
                    box_r.right_bottom() - vec2(15., 19.),
                    Align2::RIGHT_CENTER,
                    length,
                    font(12.5),
                    if text.len() > 2_000_000 { RED } else { DIM },
                );
                let cy = y + 289.;
                label(&p, pos2(x, cy), "便签颜色", 14., SUB);
                for idx in 0..=4 {
                    let c = pos2(x + 90. + idx as f32 * 39., cy);
                    let res = area(
                        ui,
                        ("color", idx),
                        Rect::from_center_size(c, Vec2::splat(36.)),
                        "",
                    );
                    if res.clicked() {
                        *color = idx;
                    }
                    let over = hover(ctx, res.id.with("hover"), res.hovered());
                    let selected = fade(ctx, res.id.with("selected"), *color == idx, 0.15);
                    let radius = 12.5 + over - selected;
                    p.circle_filled(c, radius, paper_color(idx));
                    p.circle_stroke(
                        c,
                        radius,
                        Stroke::new(1_f32, mix(rgb(0xc9d6e4), BLUE, over * 0.7)),
                    );
                    if selected > 0. {
                        p.circle_stroke(
                            c,
                            radius + 3.5,
                            Stroke::new(1.6_f32, BLUE.gamma_multiply(selected)),
                        );
                        icon(
                            &p,
                            "check",
                            c,
                            12. + selected * 3.,
                            INK.gamma_multiply(selected),
                        );
                    }
                }
                p.text(
                    pos2(r.right(), cy),
                    Align2::RIGHT_CENTER,
                    format!("{MOD} + Enter 保存"),
                    font(13.),
                    DIM,
                );
                if edit.is_none() {
                    #[cfg(any(windows, target_os = "macos"))]
                    if button(
                        ui,
                        rect(x, r.bottom() - 39., 132., 39.),
                        "image-plus",
                        "导入文件",
                        WHITE,
                    ) && let Some(path) =
                        rfd::FileDialog::new().set_title("导入文件").pick_file()
                    {
                        self.import(&path);
                        // Importing a separate file must not discard a draft.
                        close = text.is_empty();
                    }
                    #[cfg(target_os = "linux")]
                    label(
                        &p,
                        pos2(x, r.bottom() - 19.),
                        "也可以直接拖入文件",
                        13.,
                        DIM,
                    );
                }
                if button(
                    ui,
                    rect(r.right() - 180., r.bottom() - 39., 78., 39.),
                    "",
                    "取消",
                    WHITE,
                ) {
                    close = true;
                }
                if button(
                    ui,
                    rect(r.right() - 92., r.bottom() - 39., 92., 39.),
                    "check",
                    "保存",
                    BLUE,
                ) || save_key
                {
                    if text.trim().is_empty() {
                        self.error("内容不能为空")
                    } else if text.len() > 2_000_000 {
                        self.error("单条文本不能超过 2 MB")
                    } else {
                        let saved = if let Some(id) = *edit
                            && self.store.data.find(id).is_some()
                        {
                            self.change(|s| {
                                if let Some(i) = s.get_mut(id) {
                                    if i.text != *text {
                                        i.name.clear();
                                    }
                                    i.text = text.clone();
                                    i.kind = Kind::of(text);
                                    i.sample = false;
                                    i.color = *color;
                                }
                            })
                        } else {
                            self.add_text(text.clone(), *color)
                        };
                        if saved {
                            close = true;
                            self.show_latest();
                            self.message("已保存到晾衣绳")
                        }
                    }
                }
            }
            Dialog::Detail(id) | Dialog::CardMenu(id) => {
                let Some(item) = self.store.data.find(*id).cloned() else {
                    return true;
                };
                close |= self.detail(ui, r, &item);
            }
            Dialog::Remove(mode) => {
                let (msg, confirm) = match mode {
                    Remove::One(id)
                        if self
                            .store
                            .data
                            .find(*id)
                            .is_some_and(|i| i.kind == Kind::Sticky) =>
                    {
                        ("便利贴里的待办和图片也会删除，无法恢复。", "删除")
                    }
                    Remove::One(id)
                        if self
                            .store
                            .data
                            .find(*id)
                            .is_some_and(|i| i.kind == Kind::File) =>
                    {
                        ("只从晾剪移除这条记录，原文件仍保留在电脑上。", "移除")
                    }
                    Remove::One(_) => ("删除后无法恢复。", "删除"),
                    Remove::All => (
                        "便利贴、收藏和图片也会删除，原文件会保留。此操作无法撤销。",
                        "清空",
                    ),
                    Remove::Samples => {
                        ("只会移除初次打开时的示例，保留你添加和编辑的记录。", "移除")
                    }
                };
                let desc = p.layout(msg.into(), font(15.), SUB, w - 4.);
                p.galley(pos2(x, y + 54.), desc, SUB);
                if button(
                    ui,
                    rect(r.right() - 173., r.bottom() - 38., 80., 38.),
                    "",
                    "取消",
                    WHITE,
                ) {
                    close = true;
                }
                if button(
                    ui,
                    rect(r.right() - 83., r.bottom() - 38., 83., 38.),
                    "",
                    confirm,
                    RED,
                ) && (!matches!(mode, Remove::All) || self.finish_sweep())
                    && self.change(|data| {
                        data.items.retain(|c| match *mode {
                            Remove::One(id) => c.id != id,
                            Remove::Samples => !c.sample,
                            Remove::All => false,
                        })
                    })
                {
                    self.message("已移除");
                    self.reset();
                    close = true;
                }
            }
        }
        close
    }

    fn detail(&mut self, ui: &mut Ui, r: Rect, item: &Item) -> bool {
        let p = ui.painter().clone();
        let id = item.id;
        let x = r.left();
        let y = r.top();
        let right = r.right();
        let bottom = r.bottom();
        let image_area = rect(x, y + 56., r.width(), r.height() - 116.);
        let age = if item.sample {
            format!("示例  ·  {}", item.age())
        } else {
            item.age()
        };
        let sticky = item.kind == Kind::Sticky;
        if !item.kind.image() || r.width() > 476. {
            let offset = if sticky { 165. } else { 145. };
            label(&p, pos2(x + offset, y + 19.), &age, 13.5, DIM);
        }
        let surface = if sticky {
            sticky_color(item.color)
        } else if item.kind.image() {
            rgb(0xf5f8fc)
        } else {
            mix(rgb(0xf5f8fc), paper_color(item.color), 0.45)
        };
        p.rect_filled(image_area, 13, surface);
        p.rect_stroke(image_area, 13, Stroke::new(1_f32, EDGE), StrokeKind::Inside);
        let file = item.kind == Kind::File;
        if sticky {
            if let Some(task) =
                sticky_preview(ui, image_area, item, &self.store, &mut self.tools.preview)
            {
                self.operate(Operation::Check(id, task));
            }
            if button(
                ui,
                rect(right - 249., bottom - 40., 111., 40.),
                "copy",
                "复制内容",
                WHITE,
            ) {
                self.operate(Operation::Copy(id, None));
                return true;
            }
            if button(
                ui,
                rect(right - 128., bottom - 40., 128., 40.),
                "move-up-right",
                "移到桌面",
                BLUE,
            ) {
                self.operate(Operation::Pin(id));
                return true;
            }
        } else if file {
            file_details(ui, image_area, item);
            if button(
                ui,
                rect(right - 408., bottom - 40., 107., 40.),
                "link",
                "复制路径",
                WHITE,
            ) {
                self.platform
                    .copy_text(&item.text, self.tools.copy_source(Some(id), None));
                return true;
            }
            if button(
                ui,
                rect(right - 291., bottom - 40., 155., 40.),
                "folder-open",
                "打开所在文件夹",
                WHITE,
            ) && let Err(message) = reveal_file(&item.text)
            {
                self.error(message);
            }
        } else if item.kind.image() {
            // Reuse the board texture during entry. Decoding a full screenshot
            // in the first pass would skip the transition on slower machines.
            let entering = ui.opacity() < 1. && self.thumbs.contains_key(&id);
            if !entering
                && !self
                    .tools
                    .preview
                    .as_ref()
                    .is_some_and(|(key, _)| *key == id)
            {
                if let Ok(img) = self.store.image(id, false) {
                    let texture = if img.width().max(img.height()) > 1920 {
                        let thumb = image::DynamicImage::ImageRgba8(img)
                            .thumbnail(1920, 1920)
                            .into_rgba8();
                        texture(ui.ctx(), "preview", &thumb)
                    } else {
                        texture(ui.ctx(), "preview", &img)
                    };
                    self.tools.preview = Some((id, texture));
                } else {
                    self.error("找不到原始图片");
                    return true;
                }
            }
            let pin = button(
                ui,
                rect(right - 183., y, 132., 36.),
                "pin",
                "置顶参考图",
                WHITE,
            );
            let mut double_clicked = false;
            if let Some(t) = self
                .tools
                .preview
                .as_ref()
                .filter(|(key, _)| *key == id)
                .map(|(_, texture)| texture)
                .or_else(|| self.thumbs.get(&id))
            {
                let photo = contain(t, image_area.shrink(6.));
                image(&p, t, photo);
                double_clicked =
                    area(ui, ("pin-preview", id), photo, "双击置顶参考图").double_clicked();
            }
            if pin || double_clicked {
                self.operate(Operation::Pin(id));
                return true;
            }
            if button(
                ui,
                rect(right - 310., bottom - 40., 107., 40.),
                "download",
                "另存为",
                WHITE,
            ) && let Ok(img) = self.store.image(id, false)
            {
                self.save_file(&img)
            }
            if button(
                ui,
                rect(right - 193., bottom - 40., 91., 40.),
                "pencil",
                "标注",
                WHITE,
            ) {
                self.operate(Operation::Mark(id, None));
                return true;
            }
        } else {
            ui.scope_builder(UiBuilder::new().max_rect(image_area.shrink(17.)), |ui| {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .id_salt(("full_text", id))
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(RichText::new(&item.text).font(if item.is_code() {
                                FontId::monospace(16.)
                            } else {
                                font(17.)
                            }))
                            .wrap()
                            .selectable(true),
                        );
                    });
            });
            if item.kind == Kind::Link
                && button(
                    ui,
                    rect(right - 319., bottom - 40., 116., 40.),
                    "external-link",
                    "打开链接",
                    WHITE,
                )
                && Kind::of(&item.text) == Kind::Link
                && open::that_detached(item.text.trim()).is_err()
            {
                self.error("无法打开链接")
            }
            if button(
                ui,
                rect(right - 193., bottom - 40., 91., 40.),
                "pencil",
                "编辑",
                WHITE,
            ) {
                self.write(Some(id));
                return true;
            }
        }
        let copy_width = if file { 126. } else { 92. };
        if !sticky
            && button(
                ui,
                rect(right - copy_width, bottom - 40., copy_width, 40.),
                "copy",
                if file { "复制文件" } else { "复制" },
                BLUE,
            )
        {
            self.operate(Operation::Copy(id, None));
            return true;
        }
        if tool(
            ui,
            center(x + 18., bottom - 20., 36., 36.),
            "trash-2",
            if file { "移除记录" } else { "删除" },
            false,
        ) {
            self.operate(Operation::Delete(id));
            return true;
        }
        let c = pos2(x + 62., bottom - 20.);
        let star = area(
            ui,
            "detail-star",
            Rect::from_center_size(c, Vec2::splat(36.)),
            if item.star { "取消收藏" } else { "收藏" },
        );
        let over = hover(ui.ctx(), star.id.with("over"), star.hovered());
        let marked = fade(ui.ctx(), star.id.with("selected"), item.star, 0.18);
        let tint = mix(SUB, GOLD, over.max(marked));
        p.rect_filled(
            Rect::from_center_size(c, Vec2::splat(36.)),
            10,
            rgb(0xfff3d9).gamma_multiply(over),
        );
        icon(&p, "star", c, 20. + over, tint);
        if marked > 0. {
            icon(
                &p,
                "star-filled",
                c,
                20. + over + 3. * (marked * std::f32::consts::PI).sin(),
                GOLD.gamma_multiply(marked),
            );
        }
        if star.clicked() {
            self.operate(Operation::Star(id, Some(star.id)))
        }
        false
    }

    fn settings(&mut self, ui: &Ui, r: Rect) {
        let ctx = ui.ctx();
        let p = ui.painter();
        let x = r.left();
        let y = r.top();
        let right = r.right();
        label(
            p,
            pos2(x + 101., y + 19.),
            concat!("Clipline  ·  ", env!("CARGO_PKG_VERSION")),
            13.,
            DIM,
        );
        if bindings::link(
            ui,
            "to-shortcuts",
            center(right - 112., y + 18., 108., 34.),
            "keyboard",
            "快捷键",
        ) {
            self.tools.dialog = Some(Dialog::Shortcuts(BindingsPanel::default()));
        }
        p.hline(x..=right, y + 51., Stroke::new(1_f32, EDGE));
        let entries = [
            (
                80.,
                "clipboard",
                "监听剪贴板",
                "自动保存之后复制的文字、链接和图片",
                self.store.data.monitoring,
            ),
            (
                144.,
                "pin",
                "主窗口置顶",
                "桌宠和晾衣绳可在桌宠右键菜单中分别置顶",
                self.store.data.on_top,
            ),
            (
                208.,
                "mouse-pointer-click",
                "减少动态效果",
                "关闭桌宠互动动画、悬停和切换动画",
                self.store.data.reduce_motion,
            ),
            (
                272.,
                "mouse-pointer-2",
                "桌宠互动动画",
                if self.store.data.reduce_motion {
                    "已暂停 · 关闭减少动态效果后生效"
                } else {
                    "原地伸懒腰、打盹，迎接拖入的文件"
                },
                !self.store.data.pet_still,
            ),
        ];
        for (i, (offset, glyph, title, desc, active)) in entries.into_iter().enumerate() {
            let cy = y + offset;
            let hit = center(r.center().x, cy, r.width() + 16., 47.);
            let row = area(ui, ("toggle", glyph), hit, "");
            if row.clicked() {
                match i {
                    0 => self.monitor(),
                    1 => self.on_top(ctx),
                    2 => {
                        self.change(|s| s.reduce_motion = !active);
                    }
                    _ => {
                        self.change(|s| s.pet_still = active);
                    }
                }
                ctx.request_repaint();
            }
            let over = hover(ctx, row.id.with("over"), row.hovered());
            p.rect_filled(hit, 12, rgb(0xf5f8fd).gamma_multiply(over));
            icon(p, glyph, pos2(x + 17., cy), 20., mix(SUB, BLUE, over));
            label(p, pos2(x + 46., cy - 10.), title, 16., INK);
            label(p, pos2(x + 46., cy + 11.), desc, 13.5, DIM);
            setting_switch(p, &row, pos2(right - 24., cy), active, over);
        }

        if let Some(percent) = rope_slider(ui, pos2(x, y + 324.), self.store.data.rope_percent)
            && self.change(|s| s.rope_percent = percent)
        {
            ctx.request_repaint_of(ViewportId::ROOT);
        }

        let info = rect(x, y + 356., r.width(), 106.);
        p.rect_filled(info, 15, rgb(0xf5f8fc));
        icon(p, "hard-drive", pos2(x + 26., info.top() + 20.), 18., SUB);
        label(p, pos2(x + 44., info.top() + 20.), "本地存储", 15., INK);
        let items = &self.store.data.items;
        let stars = items.iter().filter(|item| item.star).count();
        p.text(
            pos2(right - 17., info.top() + 20.),
            Align2::RIGHT_CENTER,
            format!("共 {} 条  ·  收藏 {} 条", items.len(), stars),
            font(13.),
            DIM,
        );
        label(
            p,
            pos2(x + 17., info.top() + 45.),
            "本机保留最近 200 条记录，收藏和便利贴不受限制。",
            13.5,
            SUB,
        );
        label(
            p,
            pos2(x + 17., info.top() + 66.),
            "桌面模式开启时，关闭主窗口后仍会继续运行。",
            13.5,
            SUB,
        );
        icon(
            p,
            "circle-alert",
            pos2(x + 25., info.top() + 87.),
            15.,
            rgb(0xc4872c),
        );
        label(
            p,
            pos2(x + 39., info.top() + 87.),
            "记录未加密，复制密码等敏感信息前请暂停监听。",
            13.5,
            SUB,
        );

        let samples = items.iter().any(|item| item.sample);
        let status_x = if samples { x + 140. } else { x };
        if rendering::link(
            ui,
            rect(status_x, r.bottom() - 39., 140., 39.),
            self.graphics.acceleration,
        ) {
            self.tools.dialog = Some(Dialog::Rendering);
        }
        if samples
            && button(
                ui,
                rect(x, r.bottom() - 39., 128., 39.),
                "",
                "移除示例内容",
                WHITE,
            )
        {
            self.tools.dialog = Some(Dialog::Remove(Remove::Samples));
        }
        if !items.is_empty() {
            let clear = rect(right - 144., r.bottom() - 39., 144., 39.);
            let response = area(ui, "clear-history", clear, "");
            let over = hover(ctx, response.id, response.hovered());
            let tint = mix(SUB, RED, over);
            p.rect_filled(clear, 10, mix(WHITE, rgb(0xffefee), over));
            p.rect_stroke(
                clear,
                10,
                Stroke::new(1_f32, mix(EDGE, rgb(0xffc8c6), over)),
                StrokeKind::Inside,
            );
            icon(p, "trash-2", clear.center() - vec2(46., 0.), 17., tint);
            label(p, clear.center() - vec2(29., 0.), "清空全部记录", 15., tint);
            if response.clicked() {
                self.tools.dialog = Some(Dialog::Remove(Remove::All));
            }
        }
    }
}

pub(crate) fn setting_switch(p: &Painter, row: &Response, c: Pos2, active: bool, over: f32) {
    let pressed = hover(
        &row.ctx,
        row.id.with("press"),
        row.is_pointer_button_down_on(),
    );
    let on = fade(&row.ctx, row.id.with("value"), active, 0.17);
    let track = Rect::from_center_size(c, vec2(44., 25.));
    let off = mix(rgb(0xc9d4e2), rgb(0xa7b9d1), over);
    p.rect_filled(track, 13, mix(off, BLUE, on));
    let knob = c + vec2((on - 0.5) * 19., 0.);
    let size = 9.5 + over * 0.4 - pressed;
    p.circle_filled(
        knob + vec2(0., 1.5),
        size + 0.5,
        Color32::from_black_alpha(23),
    );
    p.circle_filled(knob, size, WHITE);
}

/// The knob previews the gesture locally. Commit once on release so dragging
/// never rewrites the clipboard history or reflows both windows per frame.
fn rope_slider(ui: &Ui, origin: Pos2, saved: u16) -> Option<u16> {
    const STEP: u16 = 5;
    let ctx = ui.ctx();
    let p = ui.painter();
    let x = origin.x;
    let y = origin.y;
    let rail = rect(x + 186., y - 3., 216., 6.);
    let slider = ui
        .interact(
            rail.expand2(vec2(12., 16.)),
            ui.id().with("rope-size"),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    let reset_box = center(x + 464., y, 84., 34.);
    let reset = area(ui, "reset-rope-size", reset_box, "恢复为 100%");
    let mut value = saved.clamp(Library::ROPE_MIN, Library::ROPE_MAX);
    let release =
        slider.clicked_by(PointerButton::Primary) || slider.drag_stopped_by(PointerButton::Primary);
    if release {
        slider.request_focus();
    }
    if slider.has_focus() {
        ctx.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                slider.id,
                EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
    let held = slider.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_down());
    let mut commit = release;
    if reset.clicked() {
        value = 100;
        commit = true;
    } else if held || release {
        if let Some(pos) = slider
            .interact_pointer_pos()
            .or_else(|| ctx.input(|i| i.pointer.latest_pos()))
        {
            let fraction = remap_clamp(pos.x, rail.x_range(), 0.0..=1.0);
            let steps = (Library::ROPE_MAX - Library::ROPE_MIN) / STEP;
            value = Library::ROPE_MIN + STEP * (fraction * f32::from(steps)).round() as u16;
        }
    } else if slider.has_focus() {
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowLeft)) {
            value = (value - STEP).max(Library::ROPE_MIN);
            commit = true;
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowRight)) {
            value = (value + STEP).min(Library::ROPE_MAX);
            commit = true;
        }
    }
    let hot = hover(
        ctx,
        slider.id.with("over"),
        held || slider.hovered() || slider.has_focus(),
    );
    icon(p, "maximize", pos2(x + 17., y), 19., mix(SUB, BLUE, hot));
    label(p, pos2(x + 46., y - 10.), "晾衣绳大小", 16., INK);
    label(p, pos2(x + 46., y + 11.), "桌面与主窗口同步", 13.5, DIM);
    let point = |n: u16| {
        let t = f32::from(n - Library::ROPE_MIN) / f32::from(Library::ROPE_MAX - Library::ROPE_MIN);
        pos2(lerp(rail.x_range(), t), y)
    };
    let thumb = point(value);
    p.rect_filled(rail, 3, rgb(0xe3ebf7));
    if value > Library::ROPE_MIN {
        p.rect_filled(
            Rect::from_min_max(rail.min, pos2(thumb.x, rail.bottom())),
            3,
            BLUE,
        );
    }
    p.circle_filled(
        point(100),
        2.,
        if value > 100 { WHITE } else { rgb(0x92a6c2) },
    );
    p.circle_filled(thumb, 15., BLUE.gamma_multiply(0.12 * hot));
    p.circle_filled(thumb + vec2(0., 1.5), 10., Color32::from_black_alpha(21));
    p.circle_filled(thumb, 9. + hot, BLUE);
    p.circle_filled(thumb, 6. + hot, WHITE);
    let over = hover(
        ctx,
        reset.id.with("over"),
        reset.hovered() || reset.has_focus(),
    );
    p.rect_filled(reset_box, 10, mix(FAINT, rgb(0xd5e6ff), over));
    centered(
        p,
        reset_box.center() - vec2(10., 0.),
        &format!("{value}%"),
        14.,
        BLUE,
    );
    icon(
        p,
        "rotate-ccw",
        reset_box.center() + vec2(26., 0.),
        15. + over,
        BLUE,
    );
    (commit && saved != value).then_some(value)
}

fn file_details(ui: &mut Ui, bounds: Rect, item: &Item) {
    let p = ui.painter();
    let left = bounds.left() + 20.;
    let top = bounds.top();
    file_icon(p, pos2(left + 31., top + 53.), 64., &item.name);
    let name = item.name.replace(char::is_control, " ");
    let title = short(p, &name, bold(17.), bounds.width() - 122.);
    p.text(
        pos2(left + 82., top + 40.),
        Align2::LEFT_CENTER,
        title,
        bold(17.),
        INK,
    );
    label(
        p,
        pos2(left + 82., top + 67.),
        "仅记录文件位置，移动后请重新拖入。",
        13.,
        SUB,
    );
    p.hline(
        left..=bounds.right() - 20.,
        top + 104.,
        Stroke::new(1_f32, EDGE),
    );
    icon(p, "folder-open", pos2(left + 8., top + 129.), 16., DIM);
    label(p, pos2(left + 24., top + 129.), "文件路径", 13., DIM);
    let path = Rect::from_min_max(pos2(left, top + 148.), bounds.max - vec2(20., 16.));
    ui.scope_builder(UiBuilder::new().max_rect(path), |ui| {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(("file-path", item.id))
            .show(ui, |ui| {
                ui.add(
                    Label::new(RichText::new(&item.text).font(font(15.)).color(INK))
                        .wrap()
                        .selectable(true),
                );
            });
    });
}

fn reveal_file(path: &str) -> Result<(), &'static str> {
    let file = history::local_file(path).ok_or("找不到原文件，请重新拖入。")?;
    // Reveal the item without asking the shell to launch the file itself.
    #[cfg(target_os = "macos")]
    let opened = std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(file)
        .status()
        .is_ok_and(|s| s.success());
    #[cfg(not(target_os = "macos"))]
    let opened = file
        .parent()
        .is_some_and(|parent| parent.is_dir() && open::that_detached(parent).is_ok());
    opened.then_some(()).ok_or("无法打开所在文件夹。")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rope_size_drags_commit_once_and_the_percent_resets() {
        let ctx = Context::default();
        let mut saved = 100;
        let mut frame = |event| {
            let mut change = None;
            let _ = ctx.run(
                RawInput {
                    events: vec![event],
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        change = rope_slider(ui, pos2(0., 40.), saved);
                    });
                },
            );
            if let Some(value) = change {
                saved = value;
            }
            change
        };
        let pointer = |x| Event::PointerMoved(pos2(x, 40.));
        let button = |x, pressed| Event::PointerButton {
            pos: pos2(x, 40.),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(frame(pointer(279.)), None);
        assert_eq!(frame(button(279., true)), None);
        assert_eq!(frame(pointer(390.)), None);
        assert_eq!(frame(pointer(525.)), None);
        assert_eq!(frame(button(525., false)), Some(140));
        assert_eq!(frame(pointer(231.)), None);
        assert_eq!(frame(button(231., true)), None);
        assert_eq!(frame(button(231., false)), Some(85));
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(frame(key(Key::ArrowRight)), Some(90));
        assert_eq!(frame(key(Key::ArrowLeft)), Some(85));
        assert_eq!(frame(pointer(464.)), None);
        assert_eq!(frame(button(464., true)), None);
        assert_eq!(frame(button(464., false)), Some(100));
    }

    #[test]
    fn dismissing_during_entry_keeps_current_opacity() {
        let entry = Transition {
            panel: Id::new("test-dialog"),
            start: 0.,
            closing_from: None,
            replacing: false,
        };
        assert_eq!(entry.opacity(0.), 0.);
        assert_eq!(entry.opacity(0.2), 1.);
        let interrupted = entry.opacity(0.07);
        assert!(interrupted > 0. && interrupted < 1.);
        let exit = Transition {
            start: 0.07,
            closing_from: Some(interrupted),
            ..entry
        };
        assert_eq!(exit.opacity(0.07), interrupted);
        assert!(exit.opacity(0.13) < interrupted);
        assert_eq!(exit.opacity(0.2), 0.);
    }
}
