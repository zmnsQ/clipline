//! The graphics page reports the live context, independently of what the
//! platform was asked to create. Long driver strings remain available in full.
use super::*;
use crate::graphics::Acceleration;

fn status(mode: Acceleration) -> (&'static str, Color32) {
    match mode {
        Acceleration::Hardware => ("GPU 加速", rgb(0x087863)),
        Acceleration::Software => ("软件渲染", rgb(0xa55b09)),
        Acceleration::Unknown => ("渲染信息", SUB),
    }
}

fn chip(p: &Painter, c: Pos2, s: f32, tone: Color32) {
    let stroke = Stroke::new(1.55 * s, tone);
    for i in [-4., 0., 4.] {
        for dir in [-1., 1.] {
            let a = vec2(i, dir * 7.) * s;
            let b = vec2(i, dir * 9.) * s;
            p.line_segment([c + a, c + b], stroke);
            p.line_segment([c + vec2(a.y, a.x), c + vec2(b.y, b.x)], stroke);
        }
    }
    let shell = Rect::from_center_size(c, Vec2::splat(13. * s));
    p.rect_stroke(shell, (3. * s) as u8, stroke, StrokeKind::Middle);
    p.rect_filled(shell.shrink(3.5 * s), s.round() as u8, tone);
}

pub(super) fn link(ui: &Ui, bounds: Rect, mode: Acceleration) -> bool {
    let (name, tone) = status(mode);
    let res = area(ui, "rendering-status", bounds, "查看渲染信息");
    let hot = hover(
        ui.ctx(),
        res.id.with("hot"),
        res.hovered() || res.has_focus(),
    );
    let down = fade(
        ui.ctx(),
        res.id.with("press"),
        res.is_pointer_button_down_on(),
        0.08,
    );
    let p = ui.painter();
    let c = bounds.center();
    p.rect_filled(
        bounds.shrink(down),
        11,
        mix(WHITE, tone, 0.075 + 0.055 * hot),
    );
    chip(p, c - vec2(47., 0.), 1., tone);
    centered(p, c, name, 14.5, tone);
    icon(p, "chevron-right", c + vec2(46. + 2. * hot, 0.), 15., tone);
    res.clicked()
}

fn field(ui: &Ui, row: Rect, name: &str, value: &str) {
    let p = ui.painter();
    let text = short(p, value, font(14.5), row.width() - 116.);
    label(p, row.left_center(), name, 14.5, SUB);
    p.text(
        row.right_center(),
        Align2::RIGHT_CENTER,
        &text,
        font(14.5),
        INK,
    );
    if text != value {
        ui.interact(row, ui.id().with(name), Sense::hover())
            .on_hover_text(value);
    }
}

impl App {
    pub(super) fn rendering_settings(&mut self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        let x = r.left();
        let y = r.top();
        let info = &self.graphics;
        let (_, tone) = status(info.acceleration);
        let (title, description) = match info.acceleration {
            Acceleration::Hardware => ("已启用 GPU 加速", "窗口、卡片与桌宠动画由图形处理器绘制。"),
            Acceleration::Software => (
                "正在使用软件渲染",
                "如需 GPU 加速，请检查显卡驱动或远程桌面设置。",
            ),
            Acceleration::Unknown => (
                "无法确认加速状态",
                "当前驱动未提供足够的信息来判断是否使用 GPU。",
            ),
        };
        let alpha = info
            .alpha_bits
            .map_or_else(|| "未知".to_owned(), |bits| format!("{bits} 位"));
        let fields = [
            ("渲染设备", info.device.as_str()),
            ("设备厂商", info.vendor.as_str()),
            ("OpenGL 版本", info.version.as_str()),
            ("Alpha 通道", alpha.as_str()),
            #[cfg(windows)]
            ("透明合成", crate::graphics::composition_label()),
        ];
        if bindings::link(
            ui,
            "copy-rendering",
            center(r.right() - 112., y + 18., 108., 34.),
            "copy",
            "复制信息",
        ) {
            let mut report = format!(
                "Clipline {} · {}\n{title}",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS
            );
            for (name, value) in fields {
                report.push_str(&format!("\n{name}  {value}"));
            }
            self.platform.copy_text(
                &report,
                self.tools
                    .copy_source(None, Some(ui.id().with("copy-rendering"))),
            );
        }
        p.hline(x..=r.right(), y + 51., Stroke::new(1_f32, EDGE));
        let banner = rect(x, y + 70., r.width(), 92.);
        p.rect_filled(banner, 16, mix(WHITE, tone, 0.075));
        let c = banner.left_center() + vec2(46., 0.);
        p.rect_filled(Rect::from_center_size(c, Vec2::splat(52.)), 15, WHITE);
        chip(p, c, 1.45, tone);
        p.text(
            c + vec2(42., -12.),
            Align2::LEFT_CENTER,
            title,
            bold(17.),
            tone,
        );
        label(p, c + vec2(42., 14.), description, 14., SUB);

        let end = if cfg!(windows) {
            r.bottom() - 94.
        } else {
            r.bottom()
        };
        let table = Rect::from_min_max(pos2(x, banner.bottom() + 18.), pos2(r.right(), end));
        p.rect_filled(table, 15, rgb(0xf5f8fc));
        let h = table.height() / fields.len() as f32;
        for (i, (name, value)) in fields.into_iter().enumerate() {
            let row = rect(x + 18., table.top() + i as f32 * h, r.width() - 36., h);
            if i > 0 {
                p.hline(row.x_range(), row.top(), Stroke::new(1_f32, EDGE));
            }
            field(ui, row, name, value);
        }
        #[cfg(windows)]
        {
            let bounds = rect(x, end + 15., r.width(), 79.);
            let row = area(ui, "transparent-compat", bounds, "");
            let over = hover(ui.ctx(), row.id.with("hover"), row.hovered());
            let compat = self.store.data.transparent_compat;
            if row.clicked() && self.change(|s| s.transparent_compat = !compat) {
                ui.ctx().request_repaint_of(ViewportId::ROOT);
            }
            p.rect_filled(bounds, 13, mix(WHITE, FAINT, over));
            let c = pos2(x + 18., bounds.center().y);
            label(p, c - vec2(0., 13.), "透明兼容模式", 16., INK);
            label(
                p,
                c + vec2(0., 12.),
                "透明区域发黑时可开启，会增加像素传输开销。",
                13.5,
                SUB,
            );
            setting_switch(
                p,
                &row,
                bounds.right_center() - vec2(24., 0.),
                self.store.data.transparent_compat,
                over,
            );
        }
    }
}
