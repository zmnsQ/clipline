//! Keep the primary row next to the selected edge. The palette opens away
//! from the crop where possible and never moves the tool under the pointer.
use super::*;
use crate::motion;
use art::{area, centered};

const ROW: f32 = 44.;
const CELLS: f32 = 16.;
const TOOLS: [(Option<Tool>, &str, &str); 8] = [
    (None, "mouse-pointer-2", "选择标注或移动选区 (V)"),
    (Some(Rectangle), "square", "矩形 (R)"),
    (Some(Ellipse), "circle", "椭圆 (O)"),
    (Some(Arrow), "move-up-right", "箭头 (A)"),
    (Some(Pen), "pencil", "画笔 (P)"),
    (Some(Mosaic), "grid-3x3", "马赛克 (M)"),
    (Some(Text), "type", "文字 (T)"),
    (Some(Badge), "number", "连续编号 (N)"),
];

fn placement(screen: Rect, selection: Rect) -> (Rect, f32) {
    let pad = 10.;
    let width = (CELLS * 34. + 16.).min(screen.width() - pad * 2.);
    let left = (selection.center().x - width / 2.)
        .clamp(screen.left() + pad, screen.right() - width - pad);
    let below = screen.bottom() - selection.bottom();
    let above = selection.top() - screen.top();
    let space = 2. * (pad + ROW);
    let (y, dir) = if below >= space || (below >= ROW + pad * 2. && above < space) {
        (selection.bottom() + pad, 1.)
    } else if above >= ROW + pad * 2. {
        (selection.top() - pad - ROW, -1.)
    } else {
        (screen.bottom() - ROW - pad, -1.)
    };
    let dir = if y + ROW * 2. > screen.bottom() - 4. {
        -1.
    } else if y - ROW < screen.top() + 4. {
        1.
    } else {
        dir
    };
    (Rect::from_min_size(pos2(left, y), vec2(width, ROW)), dir)
}

fn cell(bar: Rect, n: usize) -> Rect {
    let w = (bar.width() - 16.) / CELLS;
    Rect::from_center_size(
        pos2(bar.left() + 8. + (n as f32 + 0.5) * w, bar.center().y),
        vec2(w, 32.),
    )
}

impl Quick {
    pub fn on_bar(&self, screen: Rect, selection: Rect, point: Pos2) -> bool {
        let (bar, dir) = placement(screen, selection);
        let palette = if self.tool.is_some() {
            bar.translate(vec2(0., dir * ROW))
        } else {
            bar
        };
        bar.union(palette).contains(point)
    }

    pub fn bar(&mut self, ui: &mut Ui, selection: Rect) -> Option<Finish> {
        let ctx = ui.ctx();
        let (bar, dir) = placement(ctx.screen_rect(), selection);
        let expand = motion::fade(
            ctx,
            ui.id().with("quick-palette"),
            self.tool.is_some(),
            0.135,
        );
        let panel = bar.union(bar.translate(vec2(0., dir * ROW * expand)));
        let p = ui.painter();
        shadow(p, panel, 14, [0, 4], 20, 55);
        p.rect_filled(panel, 14, Color::WHITE);
        p.rect_stroke(panel, 14, Stroke::new(1_f32, EDGE), StrokeKind::Inside);
        if self.on_bar(
            ctx.screen_rect(),
            selection,
            ctx.pointer_hover_pos().unwrap_or(Pos2::ZERO),
        ) {
            ctx.set_cursor_icon(egui::CursorIcon::Default);
        }
        let button = |index: usize, name: &str, tip: &str, active: bool, enabled: bool| {
            let rect = cell(bar, index);
            let id = ui.id().with(("quick-tool", index));
            let res = area(ui, id, rect, tip);
            let hot = hover(ctx, id.with("hot"), enabled && res.hovered());
            let chosen = motion::fade(ctx, id.with("chosen"), active, 0.13);
            let down = motion::fade(
                ctx,
                id.with("press"),
                enabled && res.is_pointer_button_down_on(),
                0.07,
            );
            let tint = if index == 14 { art::RED } else { BLUE };
            let primary = index == 15;
            let icon_color = if !enabled {
                Color::from_rgb(187, 197, 211)
            } else if primary {
                Color::WHITE
            } else {
                mix(INK, tint, hot.max(chosen))
            };
            p.rect_filled(
                rect.shrink(1. + down),
                9,
                if primary {
                    mix(BLUE, Color::from_rgb(31, 96, 235), hot)
                } else {
                    tint.gamma_multiply(0.08 * hot + 0.11 * chosen)
                },
            );
            if name == "number" {
                p.circle_stroke(rect.center(), 8., Stroke::new(1.55_f32, icon_color));
                centered(p, rect.center(), "1", 12., icon_color);
            } else {
                icon(p, name, rect.center(), 19. + hot - 2. * down, icon_color);
            }
            enabled && res.clicked()
        };
        for (index, (tool, name, tip)) in TOOLS.into_iter().enumerate() {
            if button(index, name, tip, self.tool == tool, true) {
                self.select(tool);
            }
        }
        for n in [8, 10, 14] {
            p.vline(
                cell(bar, n).left(),
                (bar.center().y - 9.)..=(bar.center().y + 9.),
                Stroke::new(1_f32, EDGE),
            );
        }
        if button(
            8,
            "undo-2",
            "撤销",
            false,
            self.layers.cursor > 0 || self.layers.draft.is_some(),
        ) {
            self.undo();
        }
        if button(9, "redo-2", "重做", false, self.layers.redo()) {
            self.layers.travel(true);
        }
        for (i, (name, tip, outcome)) in [
            ("square-pen", "进入完整标注", Finish::Edit),
            ("download", "导出为 PNG 文件", Finish::Export),
            ("copy", "复制到剪贴板", Finish::Copy),
            ("pin", "挂到绳子并贴到屏幕", Finish::Pin),
            ("x", "取消截图 (Esc)", Finish::Cancel),
            ("check", "挂到晾衣绳并复制 (Enter)", Finish::Save),
        ]
        .into_iter()
        .enumerate()
        {
            if button(i + 10, name, tip, false, true) {
                return Some(outcome);
            }
        }
        if expand > 0. {
            let mut p = p.with_clip_rect(panel);
            p.multiply_opacity(expand);
            let y = bar.center().y + dir * ROW;
            p.hline(
                (bar.left() + 16.)..=(bar.right() - 16.),
                y - dir * ROW / 2.,
                Stroke::new(1_f32, EDGE),
            );
            let center = |n: f32| pos2(bar.center().x + (n - 5.) * (bar.width() / 13.).min(36.), y);
            let caption = match self.tool {
                Some(Text | Badge) => "大小",
                Some(Mosaic) => "颗粒",
                _ => "粗细",
            };
            centered(&p, center(0.), caption, 13., GRAY);
            for i in 0..3 {
                let pt = center(i as f32 + 1.);
                let r = Rect::from_center_size(pt, Vec2::splat(28.));
                let res = area(ui, ("quick-width", i), r, "");
                if res.clicked() {
                    self.width = i;
                    let weight = widths(self.tool.unwrap_or(Pen), true)[i] / self.scale;
                    self.layers.style(None, Some(weight));
                }
                let selected = i == self.width;
                if selected || res.hovered() {
                    p.circle_filled(pt, 13., ICE);
                }
                p.circle_filled(pt, 2. + i as f32 * 2., if selected { BLUE } else { GRAY });
            }
            if self.layers.selected.is_some() {
                let pt = bar.right_center() + vec2(-25., dir * ROW);
                let delete = area(
                    ui,
                    "quick-delete",
                    Rect::from_center_size(pt, Vec2::splat(30.)),
                    "删除选中标注 (Delete)",
                );
                if delete.hovered() {
                    p.rect_filled(delete.rect, 8, art::RED.gamma_multiply(0.08));
                }
                icon(&p, "trash-2", pt, 18., art::RED);
                if delete.clicked() {
                    self.layers.delete();
                }
            }
            if self.tool == Some(Mosaic) {
                p.multiply_opacity(0.32);
            }
            for (i, col) in COLORS.into_iter().enumerate() {
                let pt = center(i as f32 + 4.35);
                let res = area(
                    ui,
                    ("quick-color", i),
                    Rect::from_center_size(pt, Vec2::splat(28.)),
                    "",
                );
                if res.clicked() && self.tool != Some(Mosaic) {
                    self.color = col;
                    self.layers.style(Some(col), None);
                }
                let hot = hover(ctx, res.id, res.hovered());
                p.circle_filled(pt, 9. + hot, col);
                p.circle_stroke(
                    pt,
                    9. + hot,
                    Stroke::new(1_f32, Color::from_black_alpha(35)),
                );
                if col == self.color {
                    p.circle_stroke(
                        pt,
                        12.5,
                        Stroke::new(1.6_f32, if col == Color::WHITE { BLUE } else { col }),
                    );
                    icon(
                        &p,
                        "check",
                        pt,
                        13.,
                        if col.g() > 176 { INK } else { Color::WHITE },
                    );
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palette_stays_on_screen_at_corners_and_for_a_full_height_crop() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.));
        for y in [0., 40., 100., 540., 680., 758.] {
            for x in [0., 30., 900., 1180.] {
                let crop = Rect::from_min_size(pos2(x, y), vec2(100., 42.));
                let (bar, dir) = placement(screen, crop);
                assert!(screen.contains_rect(bar.union(bar.translate(vec2(0., dir * ROW)))));
                assert!(!bar.intersects(crop));
            }
        }
        let (bar, dir) = placement(screen, screen);
        assert!(screen.contains_rect(bar.union(bar.translate(vec2(0., dir * ROW)))));
    }
}
