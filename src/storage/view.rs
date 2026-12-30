use super::*;
use crate::{
    App,
    art::*,
    desk::rounded_hits,
    dialogs::setting_switch,
    motion::{hover, mix},
};
use egui::*;

const MINT: Color32 = rgb(0x12998C);
const AMBER: Color32 = rgb(0xD57B1D);

fn amount(bytes: u64, compact: bool) -> String {
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000. && unit < 6 {
        value /= 1000.;
        unit += 1;
    }
    let suffix = if compact {
        ["B", "K", "M", "G", "T", "P", "E"]
    } else {
        ["B", "KB", "MB", "GB", "TB", "PB", "EB"]
    };
    let gap = if compact { "" } else { " " };
    let n = if value.fract() > 0. && (value < 10. || !compact && value < 100.) {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    };
    format!("{n}{gap}{}", suffix[unit])
}

fn device(p: &Painter, c: Pos2, kind: Kind, s: f32) {
    let box_at = |y, w, h| Rect::from_center_size(c + vec2(0., y * s), vec2(w, h) * s);
    let point = |x, y| c + vec2(x, y) * s;
    match kind {
        Kind::Flash => {
            p.rect_filled(box_at(-6.6, 9., 7.), s, rgb(0x90ADC8));
            for x in [-2., 2.] {
                p.rect_filled(
                    Rect::from_center_size(point(x, -7.), vec2(1.7, 2.) * s),
                    0,
                    WHITE,
                );
            }
            p.rect_filled(box_at(2.9, 13., 14.), 3. * s, rgb(0x088B84));
            p.rect_filled(box_at(1.5, 13., 11.), 3. * s, rgb(0x27BBA4));
            p.line_segment(
                [point(-2., 3.5), point(2., 3.5)],
                Stroke::new(1.7 * s, WHITE),
            );
        }
        Kind::Drive => {
            p.rect_filled(box_at(0., 16., 19.), 4. * s, rgb(0x285ABB));
            p.rect_filled(box_at(-1., 16., 17.), 4. * s, rgb(0x548BF5));
            p.circle_stroke(point(0., -2.3), 4.25 * s, Stroke::new(1.45 * s, white(215)));
            p.circle_filled(point(0., -2.3), 1.4 * s, WHITE);
            p.line_segment(
                [point(5.4, 3.1), point(3., 0.7)],
                Stroke::new(1.55 * s, WHITE),
            );
            p.circle_filled(point(-4.2, 5.2), 0.94 * s, rgb(0x8CFFDB));
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
enum Access {
    Blocked(&'static str),
    Guide(&'static str, &'static str),
}

impl Volume {
    fn write_access(&self, driver: Driver) -> Access {
        if self.media_locked {
            return Access::Blocked("设备已写保护，请先解除硬件锁定");
        }
        if !self.ntfs() {
            return Access::Blocked("此卷只读，写入助手仅支持 NTFS 分区");
        }
        if driver == Driver::System {
            return Access::Blocked("NTFS 读写重挂仅支持 macOS 12 及以上版本");
        }
        if !self.can_remount() {
            return Access::Blocked("无法安全确认 NTFS 分区身份，已保留只读");
        }
        match driver {
            Driver::NoBrew => Access::Guide("启用写入需先安装 Homebrew", "查看安装指引"),
            Driver::Missing => Access::Guide("读写挂载需 macFUSE 和 NTFS-3G", "安装写入组件"),
            Driver::Installed => Access::Guide("已就绪 · 将重新挂载此分区", "挂载为可读写"),
            Driver::System => unreachable!(),
        }
    }

    fn fraction(&self) -> f32 {
        self.used() as f32 / self.total.max(1) as f32
    }
    fn tint(&self) -> Color32 {
        if self.fraction() >= 0.95 {
            AMBER
        } else if self.kind == Kind::Flash {
            MINT
        } else {
            BLUE
        }
    }
    fn mode(&self) -> (&'static str, Color32) {
        if self.media_locked {
            ("写保护", AMBER)
        } else if self.read_only {
            ("只读", AMBER)
        } else {
            ("可读写", MINT)
        }
    }
    fn badge(&self, p: &Painter, c: Pos2, s: f32) {
        p.circle_filled(c, 21. * s, WHITE);
        ring(
            p,
            c,
            16. * s,
            Stroke::new(2.8 * s, self.tint()),
            self.fraction(),
        );
        device(p, c, self.kind, s);
        let at = c + vec2(14., 13.) * s;
        p.circle_filled(at, 7.6 * s, WHITE);
        p.circle_filled(at, 6.35 * s, self.mode().1);
        icon(
            p,
            if self.read_only || self.media_locked {
                "lock-keyhole"
            } else {
                "check"
            },
            at,
            if self.read_only { 9. * s } else { 10. * s },
            WHITE,
        );
    }
    fn values(&self, p: &Painter, c: Pos2, hits: &mut Vec<Rect>) {
        let pixel = 1. / p.ctx().pixels_per_point();
        for (i, text) in [
            format!("余 {}", amount(self.free, true)),
            format!("共 {}", amount(self.total, true)),
        ]
        .into_iter()
        .enumerate()
        {
            let galley = p.layout_no_wrap(text, bold(11.5), WHITE);
            let pos = c + vec2(0., 33. + 17. * i as f32) - galley.size() * 0.5;
            if crate::platform::desktop::clips_drawing() {
                hits.push(galley.mesh_bounds.translate(pos.to_vec2()).expand(pixel));
            }
            p.galley_with_override_text_color(
                pos + Vec2::Y * pixel,
                galley.clone(),
                Color32::from_black_alpha(90),
            );
            p.galley(pos, galley, WHITE);
        }
    }
}
impl Storage {
    pub(crate) fn rings(
        &mut self,
        ui: &Ui,
        pet: Pos2,
        numbers: bool,
        hits: &mut Vec<Rect>,
    ) -> bool {
        let p = ui.painter();
        let mut open = false;
        let l = self.layout;
        for (i, v) in self.report.volumes.iter().take(l.count).enumerate() {
            let c = pet + vec2(l.first + l.step * i as f32, l.y);
            let hit = Rect::from_center_size(c, Vec2::splat(42.));
            let scale = ui.ctx().pixels_per_point();
            rounded_hits(hits, hit, 21., scale);
            let click = area(ui, ("usb-ring", i), hit, "");
            let hot = hover(ui.ctx(), click.id.with("hot"), click.hovered());
            let more = i == 3 && self.report.volumes.len() > 4;
            if more {
                p.circle_filled(c, 21., mix(WHITE, FAINT, hot));
                p.text(
                    c,
                    Align2::CENTER_CENTER,
                    format!("+{}", self.report.volumes.len() - i),
                    bold(15.),
                    BLUE,
                );
            } else {
                rounded_hits(
                    hits,
                    Rect::from_center_size(c + vec2(14., 13.), Vec2::splat(16.)),
                    8.,
                    scale,
                );
                v.badge(p, c, 0.97 + hot * 0.03);
                if numbers {
                    v.values(p, c, hits);
                }
            }
            if click.clicked() {
                self.selected = i;
                self.confirm = None;
                self.message = None;
                open = true;
            }
        }
        open
    }
    pub(crate) fn cancel(&mut self) -> bool {
        self.confirm.take().is_some()
    }
}

fn action_button(ui: &Ui, p: &Painter, hit: Rect, title: &str, primary: bool) -> bool {
    let button = area(ui, ("storage-action", title), hit, "");
    let over = hover(ui.ctx(), button.id.with("hot"), button.hovered());
    let (base, foreground) = if primary { (BLUE, WHITE) } else { (WHITE, SUB) };
    p.rect_filled(
        hit,
        10,
        mix(base, if primary { rgb(0x235FEB) } else { FAINT }, over),
    );
    centered(p, hit.center(), title, 14., foreground);
    button.clicked()
}

impl App {
    pub(crate) fn storage_preferences(&mut self, ui: &Ui, p: &Painter, r: Rect) {
        let compact = r.height() < 350.;
        let w = r.width();
        let at = |x, y| r.min + vec2(x, y);
        let pad = if compact { 14. } else { 0. };
        if self.storage.confirm.is_some() {
            self.storage.confirmation(ui, p, r);
            return;
        }
        let enabled = self.store.data.usb_enabled;
        let title = if compact {
            "USB 存储"
        } else {
            "桌宠容量环"
        };
        p.text(
            at(if compact { 49. } else { 2. }, 28.),
            Align2::LEFT_CENTER,
            title,
            bold(if compact { 17. } else { 18. }),
            INK,
        );
        if enabled && self.storage.task.is_none() {
            let refresh = area(
                ui,
                "storage-scan",
                Rect::from_center_size(at(w - pad - 47., 28.), vec2(94., 32.)),
                "",
            );
            icon(
                p,
                "rotate-ccw",
                refresh.rect.center() - vec2(33., 0.),
                16.,
                BLUE,
            );
            label(
                p,
                refresh.rect.center() - vec2(19., 0.),
                "重新检测",
                14.,
                if refresh.hovered() { BLUE } else { SUB },
            );
            if refresh.clicked() {
                self.storage.message = None;
                self.storage.refresh(ui.ctx());
            }
        }
        let cell = (w - pad * 2. - 10.) * 0.5;
        for (i, (name, symbol, active)) in [
            ("识别外接盘", "hard-drive", enabled),
            ("显示容量", "eye", self.store.data.usb_numbers),
        ]
        .into_iter()
        .enumerate()
        {
            let hit = Rect::from_min_size(
                at(pad + (cell + 10.) * i as f32, 53.),
                vec2(cell, if compact { 48. } else { 62. }),
            );
            let row = area(ui, ("storage-switch", i), hit, "");
            let over = hover(ui.ctx(), row.id.with("over"), row.hovered());
            p.rect_filled(hit, 13, mix(rgb(0xF3F7FC), FAINT, over));
            let c = hit.left_center();
            icon(
                p,
                symbol,
                c + vec2(23., 0.),
                19.,
                if i == 0 { BLUE } else { MINT },
            );
            label(p, c + vec2(41., 0.), name, 15., INK);
            setting_switch(p, &row, hit.right_center() - vec2(36., 0.), active, over);
            if row.clicked() {
                self.change(|s| {
                    if i == 0 {
                        s.usb_enabled = !active
                    } else {
                        s.usb_numbers = !active
                    }
                });
                if i == 0 {
                    self.storage.message = None;
                }
                ui.ctx().request_repaint_of(ViewportId::ROOT);
            }
        }
        let panel = Rect::from_min_max(
            at(pad, if compact { 111. } else { 131. }),
            r.max - vec2(pad, if compact { 14. } else { 41. }),
        );
        p.rect_filled(panel, 16, rgb(0xF3F7FC));
        if !compact {
            icon(
                p,
                "circle-help",
                panel.left_bottom() + vec2(10., 23.),
                16.,
                DIM,
            );
            label(
                p,
                panel.left_bottom() + vec2(25., 23.),
                "圆环表示已用空间。点按桌宠下方的设备可查看详情。",
                13.,
                SUB,
            );
        }
        if enabled && !self.storage.report.volumes.is_empty() {
            self.storage.volume_card(ui, p, panel);
        } else {
            self.storage.empty_card(p, panel, enabled);
        }
    }
}

impl Storage {
    fn empty_card(&self, p: &Painter, r: Rect, enabled: bool) {
        let s = if r.height() < 200. { 1. } else { 1.4 };
        let c = r.center() - vec2(0., 28. * s);
        for (x, kind, tint) in [(-22., Kind::Drive, BLUE), (22., Kind::Flash, MINT)] {
            let at = c + vec2(x, if x > 0. { 3. } else { -3. }) * s;
            p.circle_filled(at, 26. * s, WHITE);
            p.circle_stroke(at, 21. * s, Stroke::new(2. * s, mix(WHITE, tint, 0.4)));
            device(p, at, kind, 1.34 * s);
        }
        let (name, text) = if !enabled {
            ("识别已关闭", "开启后，连接 U 盘或移动硬盘即可查看容量")
        } else if self.task.is_some() {
            ("正在处理设备", "请保持连接，完成后会重新检测")
        } else if let Some(error) = &self.error {
            ("暂时无法检测", error.as_str())
        } else if self.watch.is_none() || !self.scanned {
            ("正在检测外接盘", "仅识别已挂载的 USB 存储卷")
        } else {
            ("未发现外接盘", "连接 U 盘或移动硬盘后会自动显示")
        };
        let title = r.center() + vec2(0., 20. * s);
        p.text(title, Align2::CENTER_CENTER, name, bold(16.), INK);
        centered(
            p,
            title + vec2(0., 25.),
            if enabled {
                self.message.as_deref().unwrap_or(text)
            } else {
                text
            },
            13.,
            SUB,
        );
    }

    fn volume_card(&mut self, ui: &Ui, p: &Painter, r: Rect) {
        let compact = r.height() < 200.;
        let pad = if compact { 16. } else { 23. };
        let x = r.left() + pad;
        let right = r.right() - pad;
        let top = r.top() + if compact { 36. } else { 55. };
        let n = self.report.volumes.len();
        if n > 1 {
            centered(
                p,
                pos2(right - 44., top),
                &format!("{} / {}", self.selected + 1, n),
                13.,
                SUB,
            );
            for (offset, glyph, next) in [(-82., "chevron-left", n - 1), (-6., "chevron-right", 1)]
            {
                let tap = area(
                    ui,
                    ("usb-scroll", glyph),
                    center(right + offset, top, 30., 34.),
                    "",
                );
                icon(
                    p,
                    glyph,
                    tap.rect.center(),
                    18.,
                    if tap.hovered() { BLUE } else { SUB },
                );
                if tap.clicked() {
                    self.selected = (self.selected + next) % n;
                    self.message = None;
                }
            }
        }
        let v = &self.report.volumes[self.selected];
        let size = if compact { 1.06 } else { 1.65 };
        v.badge(p, pos2(x + 22. * size, top), size);
        let name_x = x + 55. * size;
        let title = if v.name.is_empty() {
            v.device.as_str()
        } else {
            v.name.as_str()
        };
        let f = bold(if compact { 16. } else { 19. });
        let name = short(
            p,
            title,
            f.clone(),
            right - name_x - if n > 1 { 106. } else { 5. },
        );
        p.text(pos2(name_x, top - 10.), Align2::LEFT_CENTER, name, f, INK);
        let (mode, tint) = v.mode();
        let desc = match v.kind {
            Kind::Flash => "U 盘",
            Kind::Drive => "移动硬盘",
        };
        let info = short(p, &format!("{desc}  ·  {}", v.filesystem), font(13.), 145.);
        label(p, pos2(name_x, top + 13.), &info, 13., SUB);
        let end = name_x + p.layout_no_wrap(info, font(13.), SUB).size().x;
        label(p, pos2(end + 12., top + 13.), mode, 13., tint);
        let bar_y = r.top() + if compact { 76. } else { 151. };
        let capacity = Rect::from_min_max(
            pos2(x, bar_y),
            pos2(right, bar_y + if compact { 7. } else { 10. }),
        );
        p.rect_filled(capacity, 5, rgb(0xDEE6F0));
        let fill = capacity.width() * v.fraction();
        if fill > 0. {
            p.rect_filled(
                Rect::from_min_size(capacity.min, vec2(fill, capacity.height())),
                5,
                v.tint(),
            );
        }
        let f = if compact { 13. } else { 14. };
        if !compact {
            let y = bar_y - 23.;
            label(
                p,
                pos2(x, y),
                &format!("已用 {:.0}%", 100. * v.fraction()),
                15.,
                INK,
            );
            p.text(
                pos2(right, y),
                Align2::RIGHT_CENTER,
                format!("共 {}", amount(v.total, false)),
                font(15.),
                SUB,
            );
        }
        let y = capacity.bottom() + if compact { 17. } else { 21. };
        label(
            p,
            pos2(x, y),
            &format!("已用 {}", amount(v.used(), false)),
            f,
            SUB,
        );
        p.text(
            pos2(right, y),
            Align2::RIGHT_CENTER,
            format!("可用 {}", amount(v.free, false)),
            font(f),
            INK,
        );
        let y = r.bottom() - if compact { 26. } else { 39. };
        if self.task.is_some() {
            label(
                p,
                pos2(x, y),
                "正在处理，请保持连接并留意系统授权窗口",
                13.,
                SUB,
            );
        } else if let Some(msg) = &self.message {
            label(
                p,
                pos2(x, y),
                &short(p, msg, font(13.), right - x - 28.),
                13.,
                SUB,
            );
            if tool(ui, center(right - 8., y, 30., 30.), "x", "关闭提示", false) {
                self.message = None;
            }
        } else if v.read_only || v.media_locked {
            match v.write_access(self.report.driver) {
                Access::Blocked(text) => {
                    icon(p, "lock-keyhole", pos2(x + 9., y), 16., AMBER);
                    label(p, pos2(x + 25., y), text, 13., SUB);
                }
                Access::Guide(text, button) => {
                    icon(p, "shield-check", pos2(x + 9., y), 18., BLUE);
                    label(p, pos2(x + 24., y), text, 13., SUB);
                    if action_button(ui, p, center(right - 61., y, 122., 35.), button, true) {
                        self.confirm = match self.report.driver {
                            Driver::NoBrew => {
                                ui.ctx()
                                    .open_url(OpenUrl::new_tab("https://brew.sh/zh-cn/"));
                                None
                            }
                            Driver::Missing => Some(Action::Install),
                            Driver::Installed => Some(Action::Mount(v.clone())),
                            Driver::System => None,
                        };
                    }
                }
            }
        } else {
            icon(p, "hard-drive", pos2(x + 9., y), 17., DIM);
            let path = short(p, &v.mount, font(13.), right - x - 125.);
            label(p, pos2(x + 25., y), &path, 13., SUB);
            if compact {
                p.text(
                    pos2(right, y),
                    Align2::RIGHT_CENTER,
                    format!("共 {}", amount(v.total, false)),
                    font(13.),
                    SUB,
                );
            }
        }
    }

    fn confirmation(&mut self, ui: &Ui, p: &Painter, r: Rect) {
        let compact = r.height() < 350.;
        let pad = if compact { 17. } else { 0. };
        let x = r.left() + pad;
        let right = r.right() - pad;
        let gap = if compact { 27. } else { 34. };
        let Some(action) = self.confirm.as_ref() else {
            return;
        };
        let (title, button, subject, description, lines) = match action {
            Action::Install => (
                "安装 NTFS 写入组件",
                "开始安装",
                "通过 Homebrew 安装".into(),
                "macFUSE  +  gromgit/fuse/ntfs-3g-mac".into(),
                [
                    "将在终端中执行安装命令，可能需要管理员授权。",
                    "请按 macOS 提示允许扩展，如有需要请重启。",
                    "安装完成后重新检测，再单独确认挂载。",
                ],
            ),
            Action::Mount(v) => (
                "重新挂载为可读写",
                "确认重挂",
                format!(
                    "{}  ·  /dev/{}",
                    short(p, &v.name, bold(15.), 195.),
                    v.device
                ),
                format!("UUID  {}", v.id),
                [
                    "请先备份重要文件，关闭使用此盘的应用。",
                    "授权后将卸载此分区，用 NTFS-3G 重新挂载。",
                    "写入有数据损坏风险。失败时将尝试恢复只读。",
                ],
            ),
        };
        p.text(
            pos2(if compact { x + 34. } else { x }, r.top() + 29.),
            Align2::LEFT_CENTER,
            title,
            bold(18.),
            INK,
        );
        let details = Rect::from_min_max(pos2(x, r.top() + 55.), pos2(right, r.bottom() - 63.));
        p.rect_filled(details, 14, rgb(0xF5F8FC));
        let c = details.left_center() + vec2(14., -gap * 2.);
        p.text(c, Align2::LEFT_CENTER, subject, bold(15.), INK);
        label(p, c + vec2(0., gap), &description, 13., SUB);
        for (i, line) in lines.into_iter().enumerate() {
            label(p, c + vec2(0., gap * (2.1 + i as f32)), line, 13., SUB);
        }
        let y = r.bottom() - 33.;
        if action_button(ui, p, center(right - 162., y, 88., 36.), "取消", false) {
            self.confirm = None;
        } else if action_button(ui, p, center(right - 54., y, 108., 36.), button, true)
            && let Some(action) = self.confirm.take()
        {
            self.task = Some(process::perform(ui.ctx(), action));
            self.message = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readonly_ntfs_guides_users_through_each_step_without_silent_fallback() {
        let mut v = Volume {
            name: "外接盘".into(),
            device: "disk4s2".into(),
            mount: "/Volumes/外接盘".into(),
            id: "F72532B7-2044-4F04-9531-80216248EBCA".into(),
            filesystem: "NTFS".into(),
            read_only: true,
            media_locked: false,
            kind: Kind::Drive,
            total: 100,
            free: 30,
        };
        for (driver, title) in [
            (Driver::NoBrew, "查看安装指引"),
            (Driver::Missing, "安装写入组件"),
            (Driver::Installed, "挂载为可读写"),
        ] {
            assert!(matches!(v.write_access(driver),Access::Guide(_,button) if button==title));
        }
        assert!(matches!(v.write_access(Driver::System), Access::Blocked(_)));
        v.media_locked = true;
        assert!(matches!(
            v.write_access(Driver::Installed),
            Access::Blocked(_)
        ));
        v.media_locked = false;
        v.id.clear();
        assert!(matches!(
            v.write_access(Driver::Installed),
            Access::Blocked(_)
        ));
    }
}
