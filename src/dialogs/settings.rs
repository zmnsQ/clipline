//! One persistent navigation surface for both library and desktop settings.
use super::*;

const LINKS: [(&str, &str, f32); 12] = [
    ("通用", "settings-2", 76.),
    ("晾衣绳", "panel-top", 108.),
    ("快捷键", "keyboard", 140.),
    ("我的桌宠", "house", 225.),
    ("自动上绳", "move-up-right", 258.),
    ("AI 额度", "circle", 291.),
    ("系统状态", "panels-top-left", 324.),
    ("媒体播放", "play", 357.),
    ("生活提醒", "clock-3", 390.),
    ("番茄钟", "history", 423.),
    ("USB 存储", "hard-drive", 456.),
    ("多显示器", "", 172.),
];

fn navigation(
    ui: &Ui,
    r: Rect,
    active: usize,
    art: &Art,
    acceleration: crate::graphics::Acceleration,
) -> Option<usize> {
    let at = |x, y| r.min + vec2(x, y);
    let p = ui.painter();
    let side = Rect::from_min_max(at(-26., -26.), at(184., r.height() + 26.));
    p.rect_filled(
        side,
        CornerRadius {
            nw: 22,
            sw: 22,
            ..Default::default()
        },
        rgb(0xf4f7fc),
    );
    p.vline(
        side.right(),
        side.y_range(),
        Stroke::new(1_f32, rgb(0xe7edf6)),
    );
    image(p, &art.logo, center(at(15., 0.).x, at(0., 17.).y, 34., 34.));
    p.text(
        at(43., 16.),
        Align2::LEFT_CENTER,
        "Clipline",
        bold(20.),
        INK,
    );
    label(p, at(128., 18.), "设置", 14., SUB);
    for (title, y) in [("工作区", 49.), ("桌宠", 200.)] {
        label(p, at(6., y), title, 12.5, DIM);
    }
    let mut result = None;
    for (i, (title, glyph, y)) in LINKS.into_iter().enumerate() {
        let c = at(79., y);
        let hit = Rect::from_center_size(c, vec2(177., 31.));
        let row = area(ui, ("prefs", i), hit, "");
        let hot = hover(ui.ctx(), row.id.with("hot"), row.hovered());
        let selected = fade(ui.ctx(), row.id.with("select"), i == active, 0.13);
        if hot > 0. || selected > 0. {
            p.rect_filled(
                hit,
                10,
                mix(rgb(0xe5ecf8), rgb(0x336ef0), selected).gamma_multiply(hot.max(selected)),
            );
        }
        let ink = mix(mix(rgb(0x3d506e), BLUE, hot), WHITE, selected);
        if i == 11 {
            screens::monitors(p, c - vec2(65., 0.), ink);
        } else {
            icon(p, glyph, c - vec2(65., 0.), 17., ink);
        }
        label(p, c - vec2(43., 0.), title, 15., ink);
        if i == active {
            p.circle_filled(c + vec2(69., 0.), 2.6, WHITE);
        }
        if row.clicked() && active != i {
            result = Some(i);
        }
    }
    if rendering::link(
        ui,
        Rect::from_center_size(at(79., 501.), vec2(172., 36.)),
        acceleration,
    ) {
        result = Some(12);
    }
    result
}

impl App {
    pub(super) fn preferences(&mut self, ui: &mut Ui, r: Rect, dialog: &mut Dialog) -> bool {
        let ctx = &ui.ctx().clone();
        let mut index = match dialog {
            Dialog::Settings => 0,
            Dialog::PetSettings(7) => 1,
            Dialog::Shortcuts(_) => 2,
            Dialog::PetSettings(8) => 10,
            Dialog::PetSettings(9) => 11,
            Dialog::PetSettings(i) => 3 + *i,
            Dialog::Rendering => 12,
            _ => unreachable!(),
        };
        if let Some(next) = navigation(ui, r, index, &self.art, self.graphics.acceleration) {
            self.platform.recording(false);
            self.desk.wellness.back();
            *dialog = match next {
                0 => Dialog::Settings,
                1 => Dialog::PetSettings(7),
                2 => Dialog::Shortcuts(BindingsPanel::default()),
                10 => Dialog::PetSettings(8),
                11 => Dialog::PetSettings(9),
                12 => Dialog::Rendering,
                _ => Dialog::PetSettings(next - 3),
            };
            index = next;
            ctx.request_repaint();
        }
        let body = Rect::from_min_max(r.min + vec2(218., 0.), r.max);
        let p = ui.painter().clone();
        let name = LINKS.get(index).map_or("图形渲染", |i| i.0);
        let top = body.min + vec2(0., 18.);
        p.text(top, Align2::LEFT_CENTER, name, bold(23.), INK);
        if index == 0 {
            label(
                &p,
                top + vec2(63., 2.),
                concat!("Clipline  ", env!("CARGO_PKG_VERSION")),
                13.,
                DIM,
            );
            let check = area(
                ui,
                "check-updates",
                Rect::from_center_size(top + vec2(260., 2.), vec2(159., 32.)),
                "检查 GitHub 正式版；点击新版本会下载、替换并重启",
            );
            let title = self.updates.label();
            centered(
                &p,
                check.rect.center(),
                &title,
                if title.chars().count() > 13 {
                    11.5
                } else {
                    13.
                },
                BLUE,
            );
            if check.clicked() {
                self.updates.click(ctx);
            }
        }
        let close = tool(
            ui,
            center(r.right() - 14., top.y, 32., 32.),
            "x",
            "关闭",
            false,
        );
        if matches!(dialog, Dialog::Settings | Dialog::PetSettings(_)) {
            if bindings::link(
                ui,
                "guide",
                center(r.right() - 112., top.y, 111., 34.),
                "circle-help",
                "使用引导",
            ) {
                welcome::reset_welcome(ctx);
                self.tools.dialog = Some(Dialog::Welcome);
                return false;
            }
            p.hline(body.x_range(), body.top() + 51., Stroke::new(1_f32, EDGE));
        }
        match dialog {
            Dialog::Settings => self.general_page(ui, body),
            Dialog::PetSettings(7) => self.rail_page(ui, body),
            Dialog::PetSettings(8) => self.storage_preferences(
                ui,
                &p,
                Rect::from_min_max(body.min + vec2(0., 60.), body.max),
            ),
            Dialog::PetSettings(9) => self.display_settings(ui, body, dialog),
            Dialog::PetSettings(page) => self.library_pet_settings(ui, body, page),
            Dialog::Shortcuts(panel) => self.shortcut_settings(ui, body, panel),
            Dialog::Rendering => self.rendering_settings(ui, body),
            _ => unreachable!(),
        }
        close
    }

    fn general_page(&mut self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        let ctx = ui.ctx();
        let at = |x, y| r.min + vec2(x, y);
        let hero = Rect::from_min_size(at(0., 69.), vec2(r.width(), 111.));
        rail_scene(p, &self.art, hero, 0.68, 1., true);
        if self.desktop_entry(ui, Rect::from_center_size(at(124., 116.), vec2(205., 48.))) {
            self.switch_mode(ctx, !self.store.data.immersive);
        }
        label(p, at(24., 158.), "关闭主窗口后仍可在桌面使用", 13., SUB);
        let panel = Rect::from_min_size(at(0., 195.), vec2(r.width(), 189.));
        p.rect_stroke(panel, 16, Stroke::new(1_f32, EDGE), StrokeKind::Inside);
        for (i, (glyph, title, desc, active)) in [
            (
                "clipboard",
                "监听剪贴板",
                "自动收集复制的文字、链接和图片",
                self.store.data.monitoring,
            ),
            ("house", "开机自启", "登录系统时启动晾剪", self.autostart),
            (
                "pin",
                "主窗口置顶",
                "保持在其他窗口上方",
                self.store.data.on_top,
            ),
            (
                "mouse-pointer-click",
                "减少动态效果",
                "暂停桌宠互动与过渡动画",
                self.store.data.reduce_motion,
            ),
            (
                "download",
                "自动检查更新",
                "定时查询 GitHub，点击后才下载",
                self.store.data.auto_update,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let c = at(255., 214. + 37.5 * i as f32);
            let hit = Rect::from_center_size(c, vec2(504., 37.));
            let row = area(ui, ("general", i), hit, "");
            let hot = hover(ctx, row.id.with("hot"), row.hovered());
            p.rect_filled(hit, 12, FAINT.gamma_multiply(0.8 * hot));
            let tint = rgb([0x3978db, 0x0c998b, 0x7861cc, 0xc46b25, 0x3978db][i]);
            icon(p, glyph, c - vec2(227., 0.), 18., tint);
            label(p, c - vec2(205., 0.), title, 15., INK);
            label(p, c - vec2(94., 0.), desc, 13., DIM);
            if i > 0 {
                p.hline(
                    r.left() + 48. ..=r.right() - 16.,
                    c.y - 18.75,
                    Stroke::new(1_f32, rgb(0xeef2f8)),
                );
            }
            setting_switch(p, &row, c + vec2(214., 0.), active, hot);
            if row.clicked() {
                match i {
                    0 => self.monitor(),
                    1 => self.toggle_autostart(),
                    2 => self.on_top(ctx),
                    4 => {
                        self.change(|s| s.auto_update = !active);
                    }
                    _ => {
                        self.change(|s| s.reduce_motion = !active);
                    }
                }
                ctx.request_repaint();
            }
        }
        let items = &self.store.data.items;
        let stars = items.iter().filter(|c| c.star).count();
        let storage = Rect::from_min_max(at(0., 400.), r.max);
        p.rect_filled(storage, 16, rgb(0xf5f8fc));
        icon(p, "hard-drive", at(26., 425.), 18., SUB);
        label(p, at(44., 425.), "本地记录", 15., INK);
        label(
            p,
            at(125., 425.),
            &format!("共 {} 条  ·  收藏 {stars} 条", items.len()),
            13.,
            SUB,
        );
        if !items.is_empty() {
            let clear = area(
                ui,
                "clear-history",
                Rect::from_center_size(at(457., 425.), vec2(88., 32.)),
                "清空全部记录",
            );
            let tone = if clear.hovered() { RED } else { rgb(0xba5550) };
            icon(p, "trash-2", at(432., 425.), 16., tone);
            label(p, at(447., 425.), "清空", 14., tone);
            if clear.clicked() {
                self.tools.dialog = Some(Dialog::Remove(Remove::All));
            }
        }
        if items.iter().any(|c| c.sample)
            && bindings::link(
                ui,
                "remove-samples",
                Rect::from_center_size(at(350., 425.), vec2(120., 31.)),
                "trash-2",
                "移除示例",
            )
        {
            self.tools.dialog = Some(Dialog::Remove(Remove::Samples));
        }
        label(
            p,
            at(18., 455.),
            "保留最近 200 条记录，收藏和便利贴不受限制。",
            13.5,
            SUB,
        );
        icon(p, "circle-alert", at(26., 487.), 16., rgb(0xc9822b));
        label(
            p,
            at(42., 487.),
            "记录未加密，复制密码等敏感内容前请暂停监听。",
            13.5,
            SUB,
        );
    }

    fn rail_page(&mut self, ui: &Ui, r: Rect) {
        let at = |x, y| r.min + vec2(x, y);
        let p = ui.painter();
        let ctx = ui.ctx();
        let pinned = self.store.data.desktop_on_top;
        let toggle = area(
            ui,
            "line-top",
            Rect::from_min_size(at(0., 396.), vec2(r.width(), 52.)),
            "",
        );
        let hot = hover(ctx, toggle.id.with("hot"), toggle.hovered());
        p.rect_filled(toggle.rect, 12, mix(rgb(0xf5f8fc), FAINT, hot));
        icon(p, "pin", at(22., 422.), 18., BLUE);
        label(p, at(48., 422.), "晾衣绳置顶", 15., INK);
        label(p, at(164., 422.), "闲置 3 秒后自动淡化", 13., SUB);
        setting_switch(p, &toggle, at(466., 422.), pinned, hot);
        if toggle.clicked() {
            self.toggle_line_pin(ctx);
        }
        self.rope_size(ui, at(0., 293.), r.width());
        p.hline(r.x_range(), at(0., 324.).y, Stroke::new(1_f32, EDGE));
        self.rail_opacity_slider(ui, at(0., 354.), r.width());
        let preview = Rect::from_min_size(at(0., 69.), vec2(r.width(), 187.));
        let data = &self.store.data;
        let idle = self.preview_idle(ui, at(0., 488.)) || data.rail_opacity_preview.is_some();
        rail_scene(
            p,
            &self.art,
            preview,
            data.rope_scale(),
            if idle { data.rail_opacity() } else { 1. },
            false,
        );
        if self.desktop_entry(ui, Rect::from_center_size(at(405., 490.), vec2(205., 48.))) {
            self.switch_mode(ctx, !data.immersive);
        }
    }

    fn preview_idle(&self, ui: &Ui, origin: Pos2) -> bool {
        let id = ui.id().with("see-idle");
        let mut on = ui.ctx().data(|d| d.get_temp::<bool>(id).unwrap_or(false));
        for (i, title) in ["使用中", "闲置预览"].into_iter().enumerate() {
            let r =
                Rect::from_center_size(origin + vec2(49. + 100. * i as f32, 0.), vec2(98., 36.));
            let hit = area(ui, ("rail-preview", i), r, "");
            if hit.clicked() {
                on = i == 1;
                ui.ctx().data_mut(|d| d.insert_temp(id, on));
            }
            let selected = on == (i == 1);
            ui.painter()
                .rect_filled(r, 10, if selected { FAINT } else { rgb(0xf6f8fc) });
            centered(
                ui.painter(),
                r.center(),
                title,
                14.,
                if selected { BLUE } else { SUB },
            );
        }
        on
    }
}

// Render a miniature line with the same textures as the desktop. No example
// entries are created in the user's clipboard or read from their history.
fn rail_scene(p: &Painter, art: &Art, r: Rect, scale: f32, opacity: f32, hero: bool) {
    Rotation {
        origin: r.center(),
        angle: 0.,
    }
    .photo(p, &art.sky, r, 16.);
    let mut layer = p.with_clip_rect(r);
    layer.multiply_opacity(opacity);
    let p = &layer;
    let h = if hero { 20. } else { 30. };
    let y = r.top() + if hero { 0. } else { 9. };
    let rope = rect(r.left(), y, r.width(), h);
    p.image(art.rope.id(), rope, rect(0.1, 0., 0.8, 1.), WHITE);
    let n = if hero {
        3
    } else {
        (r.width() / (100. * scale)).floor() as i32
    };
    let left = if hero { r.left() + 249. } else { r.left() };
    for i in 0..n {
        let x = left + (i as f32 + 0.5) * (r.right() - left) / n as f32;
        let u = 0.1 + 0.8 * (x - r.left()) / r.width();
        let hook = pos2(x, y + h * (0.07 + 3.31 * u * (1. - u)));
        let rot = Rotation {
            origin: hook,
            angle: [-0.055, 0.062, -0.041, 0.046][i as usize % 4],
        };
        let pos = |x, y| hook + vec2(x, y) * scale;
        let card = Rect::from_center_size(pos(0., 48.), vec2(86., 89.) * scale);
        rot.paper(
            p,
            card.translate(vec2(0., 3.)).expand(2.),
            8.,
            Color32::from_black_alpha(12),
            Stroke::NONE,
        );
        let v = i as usize % 3;
        rot.paper(
            p,
            card,
            7.,
            [WHITE, rgb(0xffe8a1), rgb(0xe9defd)][v],
            Stroke::NONE,
        );
        if v == 0 {
            rot.paper(
                p,
                Rect::from_center_size(pos(0., 42.), vec2(74., 64.) * scale),
                4.,
                rgb(0x8ac9f7),
                Stroke::NONE,
            );
            p.circle_filled(rot.at(pos(17., 26.)), 8. * scale, rgb(0xffefba));
            for (x, hue, height) in [(-11., 0x518ccf, 31.), (12., 0x36a9ae, 41.)] {
                p.add(Shape::convex_polygon(
                    vec![
                        rot.at(pos(x - 25., 73.)),
                        rot.at(pos(x, height)),
                        rot.at(pos(x + 25., 73.)),
                    ],
                    rgb(hue),
                    Stroke::NONE,
                ));
            }
        } else {
            let tint = [0x3978db, 0xbc7929, 0x8763ba][v];
            icon(
                p,
                if v == 1 { "check-square" } else { "link" },
                rot.at(pos(-19., 26.)),
                17. * scale,
                rgb(tint),
            );
            for (j, w) in [53., 60., 36.].into_iter().enumerate() {
                rot.paper(
                    p,
                    Rect::from_min_size(pos(-29., 43. + 12. * j as f32), vec2(w, 4.) * scale),
                    2.,
                    rgb(tint).gamma_multiply(0.45),
                    Stroke::NONE,
                );
            }
        }
        rot.quad(
            p,
            &art.peg,
            Rect::from_center_size(hook, vec2(13., 33.) * scale),
            rect(0., 0., 1., 1.),
            WHITE,
        );
    }
}
