//! The map and the rows share a stable display identity. A temporary summon
//! changes the drawing and the current badge, not the saved selection.
use super::*;
use crate::{platform::desktop::Display, shortcuts::Action};

pub(super) fn monitors(p: &Painter, c: Pos2, color: Color32) {
    let line = Stroke::new(1.45_f32, color);
    p.rect_stroke(
        center(c.x - 2.4, c.y - 1.8, 12., 9.),
        2,
        line,
        StrokeKind::Middle,
    );
    p.line_segment([c + vec2(-5., 0.7), c + vec2(-5., 5.6)], line);
    p.line_segment([c + vec2(-7., 5.6), c + vec2(-3., 5.6)], line);
    p.rect_stroke(
        center(c.x + 5.4, c.y + 2.1, 6., 10.),
        1,
        line,
        StrokeKind::Middle,
    );
}

fn map_rect(bounds: Rect, desktop: Rect, display: Rect) -> Rect {
    let scale = (bounds.width() / desktop.width()).min(bounds.height() / desktop.height());
    Rect::from_center_size(
        bounds.center() + (display.center() - desktop.center()) * scale,
        display.size() * scale,
    )
    .shrink(4.)
}

fn monitor(p: &Painter, r: Rect, number: usize, line: bool, kind: Option<u8>, hot: f32) {
    if r.width() < 12. || r.height() < 12. {
        return;
    }
    let accent = if line {
        BLUE
    } else {
        mix(rgb(0xa1b5d1), BLUE, hot)
    };
    let inner = r.shrink(2.);
    p.rect_filled(r.translate(vec2(0., 3.)), 9, Color32::from_black_alpha(13));
    p.rect_filled(r, 9, accent);
    p.rect_filled(inner, 7, if line { rgb(0xeaf4ff) } else { WHITE });
    let p = &p.with_clip_rect(inner);
    let k = (r.width() / 158.).min(r.height() / 92.).min(1.25);
    if k > 0.4 {
        let base = inner.bottom();
        let wave = |start: f32, h: f32, ink| {
            let mut pts = Vec::new();
            for i in 0..=32 {
                let t = i as f32 / 32.;
                let y = h - 80. * (t - start).powi(2);
                if y > 0. {
                    let x = inner.left() + inner.width() * t;
                    let inset = (7. - (x - inner.left()).min(inner.right() - x)).max(0.);
                    let bottom = base - 7. + (49. - inset * inset).sqrt();
                    if base - y * k < bottom {
                        pts.push(pos2(x, base - y * k));
                    }
                }
            }
            let mut polygon = pts.clone();
            for pt in pts.iter().rev() {
                let inset = (7. - (pt.x - inner.left()).min(inner.right() - pt.x)).max(0.);
                polygon.push(pos2(pt.x, base - 7. + (49. - inset * inset).sqrt()));
            }
            p.add(Shape::convex_polygon(polygon, ink, Stroke::NONE));
        };
        wave(0.78, 28., rgb(0xdbeaff));
        wave(0.17, 20., rgb(0xc3dbff));
        if line {
            let point = |t: f32| {
                pos2(
                    inner.left() + t * inner.width(),
                    inner.top() + (8. + 32. * t * (1. - t)) * k,
                )
            };
            p.add(Shape::line(
                (0..=20).map(|i| point(i as f32 / 20.)).collect(),
                Stroke::new(1.5 * k, rgb(0x8b6848)),
            ));
            for (i, t) in [0.21, 0.46, 0.71].into_iter().enumerate() {
                let pt = point(t);
                let paper = Rect::from_center_size(pt + vec2(0., 11. * k), vec2(19., 20.) * k);
                p.rect_filled(paper.translate(vec2(0., 1.)), 3, rgb(0xb6ccea));
                p.rect_filled(paper, 3, [rgb(0xffca79), BLUE, rgb(0x3ac7ae)][i]);
                p.rect_filled(
                    Rect::from_center_size(pt, vec2(4., 10.) * k),
                    2,
                    rgb(0xaf7847),
                );
                for y in [9., 13.] {
                    p.hline(
                        pt.x - 5. * k..=pt.x + 5. * k,
                        pt.y + y * k,
                        Stroke::new(k, WHITE),
                    );
                }
            }
        }
        if let Some(kind) = kind {
            let size = 45. * k;
            pet::paint(
                p,
                kind,
                inner.right_bottom() - vec2(size * 0.64, size * 0.54),
                size,
                Default::default(),
            );
        }
    }
    let fs = (18. * k).clamp(10., 18.);
    p.text(
        inner.center() + vec2(0., if line { 7. * k } else { 0. }),
        Align2::CENTER_CENTER,
        number.to_string(),
        bold(fs),
        if line { BLUE } else { SUB },
    );
}

fn resolution(s: &Display) -> String {
    let px = s.full.size()
        * if cfg!(target_os = "macos") {
            s.scale
        } else {
            1.
        };
    format!("{:.0} × {:.0}", px.x, px.y)
}

impl App {
    pub(super) fn display_settings(&mut self, ui: &mut Ui, r: Rect, dialog: &mut Dialog) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let at = |x, y| r.min + vec2(x, y);
        let w = r.width();
        let map = Rect::from_min_size(at(0., 66.), vec2(w, 170.));
        p.rect_filled(map, 17, rgb(0xf2f6fe));
        let screens = &self.desk.screens;
        let list = &screens.native;
        let saved = self.store.data.line_display.as_deref();
        let mut choose = None;
        let active = screens.line;
        let live = self.store.data.immersive;
        let diagram = map
            .shrink2(vec2(18., 10.))
            .shrink2(vec2(0., 13.))
            .translate(vec2(0., -13.));
        let union = list.iter().fold(Rect::NOTHING, |a, d| a.union(d.full));
        for (i, display) in list.iter().enumerate() {
            let screen = map_rect(diagram, union, display.full);
            let resp = area(ui, ("map", i), screen, &format!("常驻到 {}", display.name));
            let hot = hover(&ctx, resp.id, resp.hovered());
            monitor(
                &p,
                screen.translate(vec2(0., -2. * hot)),
                i + 1,
                i == active,
                (i == screens.pet).then_some(self.store.data.pet),
                hot,
            );
            if resp.clicked() {
                choose = Some(Some(display.id.clone()));
            }
        }
        let offline = saved.is_some_and(|s| !list.iter().any(|d| d.id == s));
        let hint = if list.is_empty() {
            "正在识别显示器…"
        } else if offline {
            "常驻屏幕已断开，重新连接后自动恢复"
        } else {
            "点击屏幕设置晾衣绳位置，桌宠可直接跨屏拖动"
        };
        centered(
            &p,
            at(w * 0.5, 215.),
            hint,
            13.,
            if offline { rgb(0xad6628) } else { SUB },
        );
        p.text(
            at(0., 262.),
            Align2::LEFT_CENTER,
            "晾衣绳常驻屏幕",
            bold(16.),
            INK,
        );
        let follow = area(
            ui,
            "screen-follow",
            Rect::from_min_max(at(w - 152., 245.), at(w, 280.)),
            "",
        );
        let tint = if saved.is_none() || follow.hovered() {
            BLUE
        } else {
            SUB
        };
        let check = at(w - 123., 262.);
        let box_rect = Rect::from_center_size(check, Vec2::splat(16.));
        if saved.is_none() {
            p.rect_filled(box_rect, 5, BLUE);
            icon(&p, "check", check, 13., WHITE);
        } else {
            p.rect_stroke(box_rect, 5, Stroke::new(1.4_f32, tint), StrokeKind::Inside);
        }
        label(&p, at(w - 105., 262.), "跟随系统主屏", 14., tint);
        if follow.clicked() {
            choose = Some(if saved.is_some() {
                None
            } else {
                list.get(active).map(|d| d.id.clone())
            });
        }
        let view = Rect::from_min_max(at(0., 284.), at(w, 433.));
        ui.scope_builder(UiBuilder::new().max_rect(view), |ui| {
            ScrollArea::vertical()
                .id_salt("screen-rows")
                .max_height(view.height())
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.;
                    for (i, s) in list.iter().enumerate() {
                        let (row, resp) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 50.), Sense::click());
                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                        let selected = saved.map_or(s.primary, |id| id == s.id);
                        let row = row.shrink2(vec2(0., 2.));
                        let c = row.left_center();
                        let p = ui.painter();
                        let color = if selected { BLUE } else { SUB };
                        let hot = hover(&ctx, resp.id, resp.hovered());
                        p.rect_filled(
                            row,
                            12,
                            if selected {
                                rgb(0xecf3ff)
                            } else {
                                mix(rgb(0xf7f9fc), rgb(0xebf1fc), hot)
                            },
                        );
                        let key = c + vec2(25., 0.);
                        p.rect_filled(
                            Rect::from_center_size(key, vec2(28., 22.)),
                            6,
                            if selected { BLUE } else { rgb(0xe2e9f4) },
                        );
                        centered(
                            p,
                            key,
                            &(i + 1).to_string(),
                            13.,
                            if selected { WHITE } else { SUB },
                        );
                        let name = if s.primary {
                            format!("{} · 主屏", s.name)
                        } else {
                            s.name.clone()
                        };
                        let name = short(p, &name, font(14.), (row.width() - 295.).max(80.));
                        label(p, c + vec2(52., 0.), &name, 14., INK);
                        let end = row.right_center();
                        label(p, end - vec2(227., 0.), &resolution(s), 13., SUB);
                        if i == active {
                            p.circle_filled(
                                end - vec2(111., 0.),
                                3.,
                                if live { rgb(0x10ab90) } else { DIM },
                            );
                            label(
                                p,
                                end - vec2(102., 0.),
                                if live { "当前所在" } else { "启动位置" },
                                12.,
                                if live { rgb(0x088876) } else { SUB },
                            );
                        }
                        let radio = end - vec2(23., 0.);
                        p.circle_stroke(
                            radio,
                            8.,
                            Stroke::new(1.5_f32, if selected { color } else { rgb(0xb4c2d6) }),
                        );
                        if selected {
                            p.circle_filled(radio, 4.5, BLUE);
                        }
                        if resp.clicked() {
                            choose = Some(Some(s.id.clone()));
                        }
                    }
                });
        });
        let link = Rect::from_min_max(at(0., 443.), at(w, 514.));
        p.hline(link.x_range(), link.top(), Stroke::new(1_f32, EDGE));
        let resp = area(ui, "summon-setting", link, "");
        let c = link.left_center();
        icon(&p, "keyboard", c + vec2(12., 0.), 21., BLUE);
        label(&p, c + vec2(37., -10.), "唤起到鼠标所在屏幕", 15., INK);
        label(
            &p,
            c + vec2(37., 13.),
            "临时移动晾衣绳，保留常驻位置",
            13.,
            SUB,
        );
        let key = Action::Summon;
        let text = if self.store.data.shortcuts[key].is_some() {
            self.store.data.shortcuts.label(key)
        } else {
            "设置快捷键".to_owned()
        };
        let button = Rect::from_center_size(link.right_center() - vec2(85., 0.), vec2(170., 36.));
        p.rect_filled(
            button,
            11,
            if resp.hovered() {
                rgb(0xd9e8ff)
            } else {
                rgb(0xedf4ff)
            },
        );
        centered(&p, button.center() - vec2(7., 0.), &text, 14., BLUE);
        icon(
            &p,
            "chevron-right",
            button.right_center() - vec2(18., 0.),
            15.,
            BLUE,
        );
        if resp.clicked() {
            let mut panel = BindingsPanel::default();
            panel.listen(self, Some(key));
            *dialog = Dialog::Shortcuts(panel);
            ctx.request_repaint();
        }
        if let Some(value) = choose
            && self.change(|s| s.line_display = value)
        {
            self.desk.screens.follow_home();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_preserves_the_separation_of_portrait_and_negative_origin_monitors() {
        let a = rect(-1440., -500., 1440., 2560.);
        let b = rect(0., 0., 2560., 1440.);
        let viewport = rect(16., 18., 460., 130.);
        let first = map_rect(viewport, a.union(b), a);
        let second = map_rect(viewport, a.union(b), b);
        assert!(viewport.contains_rect(first) && viewport.contains_rect(second));
        assert!(first.top() < second.top() && first.right() < second.left());
        assert!(first.width() < first.height());
        assert!(second.width() > second.height());
    }
}
