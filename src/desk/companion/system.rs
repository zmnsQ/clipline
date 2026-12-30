//! Text and meters share one polar coordinate system. There is no
//! background panel, and only the ink band enters the Windows paint mask.
use super::*;
use crate::desk::metrics::{Sample, speed};

const CPU: u32 = 0x316ceb;
const RAM: u32 = 0x8153d6;
const UP: u32 = 0xcd5813;
const DOWN: u32 = 0x008473;
const BASE: f32 = 105.;
const BAR: f32 = 92.;
fn percent(value: Option<f32>) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{v:.0}%"))
}
fn radial(a: f32) -> Vec2 {
    vec2(a.sin(), -a.cos())
}
fn segments([cpu, ram, net]: [bool; 3], numbers: [bool; 4]) -> [f32; 4] {
    [
        if cpu { 0.76 } else { 0. },
        if net && numbers[2] { 0.61 } else { 0. },
        if net && numbers[3] { 0.61 } else { 0. },
        if ram { 0.76 } else { 0. },
    ]
}
// Each glyph follows the tangent. Position by measured advances so that
// 9%, 80% and 100% stay centred over the same fixed length of track.
fn lettering(p: &Painter, c: Pos2, angle: f32, value: &str, width: f32, size: f32) {
    let font = bold(size);
    let layout = p.layout_no_wrap(value.to_owned(), font.clone(), WHITE);
    let advance = (layout.size().x / BASE).min(width);
    let scale = advance * BASE / layout.size().x.max(1.);
    let Some(row) = layout.rows.first() else {
        return;
    };
    for glyph in &row.glyphs {
        if glyph.chr == ' ' {
            continue;
        }
        let a = angle - advance * 0.5 + (glyph.pos.x + glyph.advance_width * 0.5) * scale / BASE;
        let g = p.layout_no_wrap(glyph.chr.to_string(), bold(size * scale), WHITE);
        let at = c + radial(a) * BASE - g.size() * 0.5;
        let ink =
            epaint::TextShape::new(at, g, WHITE).with_angle_and_anchor(a, Align2::CENTER_CENTER);
        let mut shade = ink.clone();
        shade.pos.y += 1.1;
        shade.override_text_color = Some(Color32::from_black_alpha(95));
        p.add(shade);
        p.add(ink);
    }
}
fn stroke_arc(p: &Painter, c: Pos2, from: f32, to: f32, stroke: Stroke) {
    if to <= from {
        return;
    }
    let dir = |i| c + radial(egui::lerp(from..=to, i as f32 / 22.)) * BAR;
    p.add(Shape::line((0..=22).map(dir).collect(), stroke));
    for cap in [dir(0), dir(22)] {
        p.circle_filled(cap, stroke.width * 0.5, stroke.color);
    }
}
fn gauge(p: &Painter, c: Pos2, i: usize, angle: f32, value: Option<f32>, show: bool) {
    let (title, color) = if i == 0 {
        ("CPU", rgb(0x72ddff))
    } else {
        ("RAM", rgb(0xd3baff))
    };
    let label = if show {
        format!("{title}  {}", percent(value))
    } else {
        title.to_owned()
    };
    lettering(p, c, angle, &label, 0.66, 13.5);
    let start = angle - 0.315;
    let end = angle + 0.315;
    stroke_arc(
        p,
        c + vec2(0., 1.),
        start,
        end,
        Stroke::new(4.5_f32, Color32::from_black_alpha(86)),
    );
    stroke_arc(p, c, start, end, Stroke::new(3.6_f32, white(160)));
    if let Some(rate) = value {
        let level = motion::glide(
            p.ctx(),
            Id::new(("system-arc", i)),
            rate.round() / 100.,
            0.18,
        );
        stroke_arc(
            p,
            c,
            start,
            egui::lerp(start..=end, level),
            Stroke::new(3.6_f32, color),
        );
    }
}
fn traffic(p: &Painter, c: Pos2, angle: f32, up: bool, rate: Option<f64>) {
    let label = speed(rate);
    let span = (p.layout_no_wrap(label.clone(), bold(12.5), WHITE).size().x / BASE).min(0.46);
    let a = angle - span / 2. - 0.022;
    let center = c + radial(a) * BASE;
    let dir = radial(a) * if up { 1. } else { -1. };
    let offset = vec2(dir.y, -dir.x) * 3.3;
    let tip = center + dir * 4.8;
    for (shift, color) in [
        (Vec2::Y, Color32::from_black_alpha(85)),
        (Vec2::ZERO, if up { rgb(0xffdb94) } else { rgb(0x85ffdf) }),
    ] {
        let stroke = Stroke::new(1.9_f32, color);
        p.line_segment([center - dir * 4.8 + shift, tip + shift], stroke);
        p.add(Shape::line(
            vec![
                tip - 3.5 * dir - offset + shift,
                tip + shift,
                tip - 3.5 * dir + offset + shift,
            ],
            stroke,
        ));
    }
    lettering(p, c, angle + 0.055, &label, 0.46, 12.5);
}
pub(super) fn arc(
    p: &Painter,
    c: Pos2,
    enabled: [bool; 3],
    numbers: [bool; 4],
    sample: Sample,
    opacity: f32,
    hits: &mut Vec<Rect>,
) {
    let mut layer = p.clone();
    layer.multiply_opacity(opacity);
    let widths = segments(enabled, numbers);
    let mut start = -widths.iter().sum::<f32>() / 2.;
    for (i, width) in widths.into_iter().enumerate() {
        if width <= 0. {
            continue;
        }
        let a = start + width / 2.;
        if desktop::clips_drawing() {
            for k in 0..=10 {
                let theta = start + width * k as f32 / 10.;
                let pos = c + radial(theta) * if i == 0 || i == 3 { 100. } else { BASE };
                hits.push(Rect::from_center_size(
                    pos,
                    Vec2::splat(if i == 0 || i == 3 { 29. } else { 21. }),
                ));
            }
        }
        match i {
            0 => gauge(&layer, c, i, a, sample.cpu, numbers[0]),
            3 => gauge(&layer, c, i, a, sample.ram, numbers[1]),
            1 => traffic(&layer, c, a, true, sample.up),
            _ => traffic(&layer, c, a, false, sample.down),
        }
        start += width;
    }
}
fn glyph(p: &Painter, c: Pos2, i: usize) {
    let color = rgb([CPU, RAM, DOWN][i]);
    p.circle_filled(c, 19., mix(WHITE, color, 0.115));
    let stroke = Stroke::new(1.8_f32, color);
    match i {
        0 => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::splat(14.)),
                3,
                stroke,
                StrokeKind::Middle,
            );
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(7.)), 2, color);
            for d in [Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y] {
                for k in [-3.5, 0., 3.5] {
                    let a = c + d * 7. + d.rot90() * k;
                    p.line_segment([a, a + d * 3.], stroke);
                }
            }
        }
        1 => {
            p.rect_stroke(
                Rect::from_center_size(c, vec2(22., 13.)),
                2,
                stroke,
                StrokeKind::Middle,
            );
            for x in [-6., 0., 6.] {
                p.rect_filled(
                    Rect::from_center_size(c + vec2(x, -1.), vec2(3.75, 6.)),
                    1,
                    color,
                );
                p.line_segment([c + vec2(x, 6.), c + vec2(x, 9.)], stroke);
            }
        }
        _ => {
            for (x, y, ink) in [(-4.7, -1., UP), (4.7, 1., DOWN)] {
                let a = c + vec2(x, y * 8.);
                let strk = Stroke::new(2.3_f32, rgb(ink));
                p.line_segment([c + vec2(x, -y * 7.), a], strk);
                p.add(Shape::line(
                    vec![a + vec2(-4., -4. * y), a, a + vec2(4., -4. * y)],
                    strk,
                ));
            }
        }
    }
}

impl App {
    pub(super) fn media_picker(&mut self, ui: &Ui, p: &Painter, r: Rect, enabled: bool) {
        let data = &self.store.data;
        let (show, choice, light) = self.desk.playback.settings(
            ui,
            p,
            r,
            data.media_enabled,
            data.media_style,
            data.media_light,
        );
        if enabled
            && (show != data.media_enabled
                || choice != data.media_style
                || light != data.media_light)
        {
            self.change(|s| {
                s.media_enabled = show;
                s.media_style = choice;
                s.media_light = light;
            });
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
    }
    pub(super) fn system_picker(&mut self, ui: &Ui, p: &Painter, r: Rect, editable: bool) -> bool {
        // The compact pet menu has no sidebar, so it owns the media shortcut.
        let on = self.store.data.media_enabled;
        let style = self.store.data.media_style;
        let (toggle, open) = crate::media::Playback::header(ui, p, r, on, style);
        if editable && (toggle || open) {
            if toggle {
                self.change(|s| s.media_enabled = !on);
            }
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        label(p, r.left_top() + vec2(49., 29.), "系统状态", 17., INK);
        self.metric_controls(ui, p, r, editable);
        open && editable
    }

    pub(super) fn metric_controls(&mut self, ui: &Ui, p: &Painter, r: Rect, editable: bool) {
        let sample = self.desk.usage;
        for (i, (title, desc, value)) in [
            ("CPU 占用", "处理器总使用率", percent(sample.cpu)),
            ("RAM 占用", "物理内存使用率", percent(sample.ram)),
            (
                "实时网速",
                "上传和下载速度",
                format!("上行 {}   下行 {}", speed(sample.up), speed(sample.down)),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let hit = center(
                r.center().x,
                r.top() + 80. + i as f32 * 62.,
                r.width() - 32.,
                56.,
            );
            let on = self.store.data.pet_metrics[i];
            let mut switch = hit;
            if on {
                switch.min.x = hit.right() - 73.;
            }
            let row = area(ui, ("system-metric", i), switch, "");
            let mut label_rect = hit;
            label_rect.max.x = hit.right() - 192.;
            let tapped = on && area(ui, ("system-title", i), label_rect, "").clicked();
            let hot = hover(ui.ctx(), row.id.with("over"), row.hovered());
            p.rect_filled(hit, 13, mix(rgb(0xf4f7fb), FAINT, hot));
            let a = hit.left_center();

            glyph(p, a + vec2(30., 0.), i);
            label(p, a + vec2(61., -10.), title, 15., INK);
            label(
                p,
                a + vec2(61., 12.),
                if on { &value } else { desc },
                12.5,
                if on { SUB } else { DIM },
            );
            if on {
                let fields: &[(usize, &str)] = match i {
                    0 => &[(0, "百分比")],
                    1 => &[(1, "百分比")],
                    _ => &[(2, "上行"), (3, "下行")],
                };
                for (index, &(field, name)) in fields.iter().enumerate() {
                    let enabled = self.store.data.metric_numbers[field];
                    let w = if i == 2 { 52. } else { 79. };
                    let x =
                        hit.right() - 78. - w / 2. - (fields.len() - 1 - index) as f32 * (w + 5.);
                    let rect = center(x, a.y, w, 28.);
                    let res = area(
                        ui,
                        ("metric-label", field),
                        rect,
                        "在桌宠上显示或隐藏这项数字",
                    );
                    let fade = motion::fade(ui.ctx(), res.id.with("show"), enabled, 0.16);
                    let col = mix(SUB, BLUE, fade);
                    let col = if res.hovered() { BLUE } else { col };
                    p.rect_filled(rect, 8, mix(rgb(0xe9edf3), rgb(0xe0ebff), fade));
                    if i != 2 {
                        icon(p, "eye", pos2(x - 22., a.y), 14., col);
                    }
                    centered(
                        p,
                        pos2(x + if i == 2 { 0. } else { 9. }, a.y),
                        name,
                        12.5,
                        col,
                    );
                    if res.clicked()
                        && editable
                        && self.change(|d| d.metric_numbers[field] = !enabled)
                    {
                        ui.ctx().request_repaint_of(ViewportId::ROOT);
                    }
                }
            }
            crate::dialogs::setting_switch(p, &row, hit.right_center() - vec2(39., 0.), on, hot);
            if (row.clicked() || tapped)
                && editable
                && self.change(|d| {
                    d.pet_metrics[i] = !on;
                    if i == 2 && !on && !d.metric_numbers[2] && !d.metric_numbers[3] {
                        d.metric_numbers[2..].fill(true);
                    }
                })
            {
                ui.ctx().request_repaint_of(ViewportId::ROOT);
            }
        }

        let at = r.left_top() + vec2(30., 259.);
        label(p, at, "不透明度", 14., INK);
        let track = rect(at.x + 81., at.y - 2., 225., 4.);
        let slider = ui
            .interact(
                track.expand(12.),
                ui.id().with("metrics-opacity"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        if editable
            && let Some(value) = self.desk.slide_opacity(&slider, track, self.tools.desktop)
            && value != self.store.data.metric_opacity
        {
            self.change(|s| s.metric_opacity = value);
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        let opacity = self.desk.metric_opacity(&self.store.data);
        let x = track.left() + track.width() * (opacity - 15) as f32 / 85.;
        p.rect_filled(track, 2, EDGE);
        p.rect_filled(
            Rect::from_min_max(track.min, pos2(x, track.bottom())),
            2,
            BLUE,
        );
        p.circle_filled(pos2(x, at.y), 7., BLUE);
        p.circle_filled(pos2(x, at.y), 4.5, WHITE);
        p.text(
            pos2(r.right() - 28., at.y),
            Align2::RIGHT_CENTER,
            format!("{opacity}%"),
            bold(13.),
            BLUE,
        );
    }
}

impl Desk {
    fn slide_opacity(&mut self, slider: &Response, track: Rect, desktop: bool) -> Option<u8> {
        let ctx = &slider.ctx;
        let held = slider.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_down());
        let released = slider.clicked_by(PointerButton::Primary)
            || slider.drag_stopped_by(PointerButton::Primary);
        let value = slider
            .interact_pointer_pos()
            .or_else(|| ctx.input(|i| i.pointer.latest_pos()))
            .map(|pos| remap_clamp(pos.x, track.x_range(), 15.0..=100.0).round() as u8);
        let previous = self.metric_preview;
        if held && !released {
            self.metric_preview = value.map(|v| (desktop, v));
        } else if matches!(previous, Some((owner, _)) if owner == desktop) {
            self.metric_preview = None;
        }
        if previous != self.metric_preview {
            ctx.request_repaint();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        if released { value } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn library_opacity_previews_live_until_its_own_release() {
        let ctx = Context::default();
        let mut data = Library::default();
        let mut desk = Desk::default();
        let mut frame = |event| {
            let mut save = None;
            let _ = ctx.run(
                RawInput {
                    events: vec![event],
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        let track = rect(100., 39., 170., 2.);
                        let slider = ui.interact(
                            track.expand(10.),
                            ui.id().with("library"),
                            Sense::click_and_drag(),
                        );
                        save = desk.slide_opacity(&slider, track, false);
                        let other = track.translate(vec2(0., 50.));
                        let pet = ui.interact(
                            other.expand(10.),
                            ui.id().with("pet"),
                            Sense::click_and_drag(),
                        );
                        assert!(desk.slide_opacity(&pet, other, true).is_none());
                    });
                },
            );
            if let Some(value) = save {
                data.metric_opacity = value;
            }
            (save, desk.metric_opacity(&data))
        };
        let button = |x, pressed| Event::PointerButton {
            pos: pos2(x, 40.),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(frame(Event::PointerMoved(pos2(270., 40.))), (None, 100));
        assert_eq!(frame(button(270., true)), (None, 100));
        assert_eq!(frame(Event::PointerMoved(pos2(170., 40.))), (None, 50));
        assert_eq!(frame(Event::PointerMoved(pos2(60., 40.))), (None, 15));
        assert_eq!(frame(button(60., false)), (Some(15), 15));
    }

    #[test]
    fn rates_hide_independently_without_losing_cpu_bars() {
        let on = [true; 3];
        assert_eq!(
            segments(on, [false, false, false, true]),
            [0.76, 0., 0.61, 0.76]
        );
        assert_eq!(
            segments(on, [false, true, true, false]),
            [0.76, 0.61, 0., 0.76]
        );
        assert_eq!(
            segments([false, false, true], [true, true, false, false]),
            [0.; 4]
        );
    }
    #[test]
    fn all_switch_combinations_stay_balanced_and_inside_the_fan() {
        for bits in 0..8 {
            let enabled = [bits & 1 != 0, bits & 2 != 0, bits & 4 != 0];
            let widths = segments(enabled, [true; 4]);
            assert_eq!(
                widths.map(|v| v > 0.),
                [enabled[0], enabled[2], enabled[2], enabled[1]]
            );
            let mut start = -widths.iter().sum::<f32>() * 0.5;
            let left = start;
            assert!(left > -std::f32::consts::FRAC_PI_2);
            for width in widths {
                for n in 0..=12 {
                    let v = radial(start + width * n as f32 / 12.);
                    assert!(v.y < 0.);
                    assert!(((v * BASE).length() - BASE).abs() < 0.01);
                    assert!(((v * BAR).length() - BAR).abs() < 0.01);
                }
                start += width;
            }
            assert!((start + left).abs() < 0.001);
        }
    }
}
