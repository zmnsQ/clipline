use super::{Card, Playback, Style};
use crate::{
    art::*,
    desk::rounded_hits,
    motion::{self, hover, mix},
};
use egui::*;
use std::time::Duration;

const WIDTH: f32 = 218.;
const HEIGHT: f32 = 46.;
const MINT: Color32 = rgb(0x86f0ce);
const TEAL: Color32 = rgb(0x00856f);

fn place(screen: Rect, pet: Pos2, bottom: f32) -> Rect {
    let x = pet.x.clamp(
        screen.left() + 115.,
        (screen.right() - 115.).max(screen.left() + 115.),
    );
    center(x, pet.y + bottom - 29., WIDTH, HEIGHT)
}

impl Style {
    // These are playback indicators, not sampled audio. Never ask the
    // player for audio buffers or require system recording permission.
    fn signal(self, p: &Painter, c: Pos2, t: f32, ink: Color32) {
        let level =
            |i: f32| (t * 5.2 + i * 1.42).sin() * 0.25 + (t * 8.1 - i * 0.88).cos() * 0.17 + 0.53;
        match self {
            Self::Bars => {
                for i in 0..6 {
                    let x = i as f32 - 2.5;
                    let h = 3.5 + level(i as f32) * (20. - x.abs() * 4.);
                    p.rect_filled(center(c.x + x * 4.8, c.y, 3., h), 2, ink);
                }
            }
            Self::Wave => {
                for j in 0..2 {
                    let points = (0..=32)
                        .map(|i| {
                            let x = i as f32 / 32.;
                            let envelope = (x * std::f32::consts::PI).sin();
                            c + vec2(
                                31. * (x - 0.5),
                                envelope * (x * 14. - t * 5.5 + 2.4 * j as f32).sin() * 7.4,
                            )
                        })
                        .collect();
                    p.add(Shape::line(
                        points,
                        Stroke::new(
                            1.9_f32,
                            if j == 0 {
                                ink.gamma_multiply(0.43)
                            } else {
                                ink
                            },
                        ),
                    ));
                }
            }
            Self::Dots => {
                for i in 0..5 {
                    let lvl = level(i as f32);
                    for j in -2..=2i32 {
                        let alpha = (lvl * 3. - j.abs() as f32 + 0.1).clamp(0.16, 1.);
                        p.circle_filled(
                            c + vec2((i as f32 - 2.) * 5.8, j as f32 * 4.6),
                            1.65,
                            ink.gamma_multiply(alpha),
                        );
                    }
                }
            }
        }
    }
}

fn time(ctx: &Context, animate: bool) -> f32 {
    if animate && motion::enabled(ctx) {
        ctx.request_repaint_after(Duration::from_millis(48));
        ctx.input(|i| (i.time % 3600.) as f32)
    } else {
        0.4
    }
}

fn note(p: &Painter, c: Pos2, bg: Color32, ink: Color32) {
    p.circle_filled(c, 16., bg);
    for x in [-5., 4.] {
        let pos = c + vec2(x, if x < 0. { 5. } else { 3. });
        p.add(Shape::ellipse_filled(pos, vec2(3.7, 2.85), ink));
        p.line_segment(
            [pos + vec2(2.6, 0.), pos + vec2(2.6, -11.)],
            Stroke::new(2.1_f32, ink),
        );
    }
    p.line_segment(
        [c + vec2(-3.4, -5.3), c + vec2(7.6, -7.6)],
        Stroke::new(3_f32, ink),
    );
}

fn paint(
    p: &Painter,
    r: Rect,
    track: Option<&Card<TextureHandle>>,
    style: Style,
    animate: bool,
    light: bool,
) {
    let (fill, edge, title_ink, subtitle_ink, signal, disc) = if light {
        (
            Color32::from_rgba_unmultiplied(251, 253, 255, 246),
            Color32::from_rgba_unmultiplied(45, 75, 98, 42),
            INK,
            SUB,
            TEAL,
            rgb(0xd7f3eb),
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(22, 32, 51, 241),
            white(42),
            WHITE,
            rgb(0xbac9df),
            MINT,
            rgb(0x48697b),
        )
    };
    p.rect_filled(r, 23, fill);
    p.rect_stroke(r, 23, Stroke::new(1_f32, edge), StrokeKind::Inside);
    let c = r.left_center() + vec2(23., 0.);
    if let Some(tex) = track.and_then(|t| t.cover.as_ref()) {
        let cover = Rect::from_center_size(c, Vec2::splat(34.));
        p.add(
            epaint::RectShape::filled(cover, 17, WHITE)
                .with_texture(tex.id(), Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))),
        );
        p.circle_stroke(
            c,
            16.8,
            Stroke::new(0.8_f32, if light { edge } else { white(75) }),
        );
    } else {
        note(p, c, disc, signal);
    }
    let (title, detail) = track.map_or(("媒体名称", "播放来源"), |t| {
        (t.title.as_str(), t.detail.as_str())
    });
    let x = r.left() + 49.;
    let title = short(p, title, font(13.5), 119.);
    label(
        p,
        pos2(x, c.y - if detail.is_empty() { 0. } else { 8. }),
        &title,
        13.5,
        title_ink,
    );
    if !detail.is_empty() {
        let sub = short(p, detail, font(11.5), 119.);
        label(p, pos2(x, c.y + 9.), &sub, 11.5, subtitle_ink);
    }
    style.signal(
        p,
        r.right_center() - vec2(28., 0.),
        time(p.ctx(), animate),
        signal,
    );
}

fn theme_picker(ui: &Ui, p: &Painter, c: Pos2, light: bool) -> bool {
    let track = Rect::from_center_size(c, vec2(144., 29.));
    p.rect_filled(track, 11, rgb(0xeaf0f7));
    let mut selected = light;
    let options = [(true, "浅色", -35.), (false, "深色", 35.)].map(|(is_light, name, x)| {
        let pos = c + vec2(x, 0.);
        let r = Rect::from_center_size(pos, vec2(70., 29.));
        let res = area(ui, ("media-theme", is_light), r, "");
        if res.clicked() {
            selected = is_light;
        }
        (
            is_light,
            name,
            pos,
            hover(ui.ctx(), res.id.with("hot"), res.hovered()),
        )
    });
    let x = motion::glide(
        ui.ctx(),
        ui.id().with("media-theme-slide"),
        if selected { -35. } else { 35. },
        0.16,
    );
    let thumb = Rect::from_center_size(c + vec2(x, 0.), vec2(69., 25.));
    p.rect_filled(thumb, 9, WHITE);
    p.rect_stroke(thumb, 9, Stroke::new(1_f32, EDGE), StrokeKind::Inside);
    for (is_light, name, pos, hot) in options {
        let ink = if selected == is_light {
            INK
        } else {
            mix(SUB, INK, hot)
        };
        centered(p, pos, name, 13., ink);
    }
    selected
}

impl Playback {
    pub(crate) fn capsule(
        &self,
        ui: &Ui,
        pet: Pos2,
        bottom: f32,
        style: Style,
        hits: &mut Vec<Rect>,
        light: bool,
    ) -> bool {
        let Some(track) = &self.shown else {
            return false;
        };
        if self.reveal < 0.015 {
            return false;
        }
        let r = place(ui.max_rect(), pet, bottom).translate(vec2(0., 4. * (1. - self.reveal)));
        if !r.intersects(ui.clip_rect()) {
            return false;
        }
        let mut p = ui.painter().clone();
        p.multiply_opacity(self.reveal);
        rounded_hits(hits, r, HEIGHT / 2., ui.ctx().pixels_per_point());
        paint(&p, r, Some(track), style, self.playing, light);
        self.playing && area(ui, "open-media-style", r, "").clicked()
    }

    pub(crate) fn settings(
        &self,
        ui: &Ui,
        p: &Painter,
        r: Rect,
        on: bool,
        style: Style,
        light: bool,
    ) -> (bool, Style, bool) {
        let at = |x, y| r.min + vec2(x, y);
        p.text(
            at(50., 29.),
            Align2::LEFT_CENTER,
            "媒体播放",
            bold(17.),
            INK,
        );
        let toggle = area(
            ui,
            "media-show",
            center(at(340., 29.).x, at(0., 29.).y, 164., 36.),
            "",
        );
        let hot = hover(ui.ctx(), toggle.id.with("hot"), toggle.hovered());
        label(p, at(267., 29.), "桌宠下方显示", 14., SUB);
        crate::dialogs::setting_switch(p, &toggle, at(389., 29.), on, hot);
        let preview = Rect::from_center_size(at(219., 101.), vec2(WIDTH, HEIGHT));
        p.rect_filled(
            Rect::from_center_size(at(219., 100.), vec2(406., 93.)),
            16,
            rgb(0xe8eef8),
        );
        let light = theme_picker(ui, p, at(350., 169.), light);
        paint(p, preview, self.shown.as_ref(), style, true, light);
        label(p, at(20., 169.), "播放动效", 14., INK);
        let mut selected = style;
        for (i, (variant, name)) in [
            (Style::Bars, "律动条"),
            (Style::Wave, "波浪"),
            (Style::Dots, "点阵"),
        ]
        .into_iter()
        .enumerate()
        {
            let c = at(81. + 138. * i as f32, 230.);
            let item = Rect::from_center_size(c, vec2(129., 86.));
            let response = area(ui, ("media-style", i), item, "");
            let over = hover(ui.ctx(), response.id.with("hot"), response.hovered());
            let pick = motion::fade(ui.ctx(), response.id.with("chosen"), variant == style, 0.18);
            let ink = mix(SUB, BLUE, pick);
            p.rect_filled(
                item,
                14,
                mix(rgb(0xf2f5fa), FAINT, (pick + over * 0.6).min(1.)),
            );
            p.rect_stroke(
                item,
                14,
                Stroke::new(1.5_f32, BLUE.gamma_multiply(pick.max(0.35 * over))),
                StrokeKind::Inside,
            );
            variant.signal(
                p,
                c - vec2(0., 11.),
                time(ui.ctx(), response.hovered() || variant == style),
                ink,
            );
            centered(p, c + vec2(0., 18.), name, 13.5, ink);
            if response.clicked() {
                selected = variant;
            }
        }
        (on != toggle.clicked(), selected, light)
    }

    pub(crate) fn header(ui: &Ui, p: &Painter, r: Rect, on: bool, style: Style) -> (bool, bool) {
        let c = r.right_top() + vec2(-132., 29.);
        let label_area = Rect::from_center_size(c, vec2(130., 34.));
        let res = area(ui, "media-page", label_area, "");
        let hot = hover(ui.ctx(), res.id.with("hot"), res.hovered());
        p.rect_filled(label_area, 12, mix(rgb(0xeaf6f3), rgb(0xd7f3ec), hot));
        let ink = rgb(0x087d69);
        style.signal(p, c - vec2(40., 0.), time(ui.ctx(), res.hovered()), ink);
        centered(p, c + vec2(9., 0.), "媒体播放", 13.5, ink);
        icon(p, "chevron-right", c + vec2(51. + hot, 0.), 14., ink);
        let switch = r.right_top() + vec2(-40., 29.);
        let toggle = area(
            ui,
            "media-enable",
            Rect::from_center_size(switch, vec2(52., 36.)),
            "",
        );
        let over = hover(ui.ctx(), toggle.id.with("hot"), toggle.hovered());
        crate::dialogs::setting_switch(p, &toggle, switch, on, over);
        (toggle.clicked(), res.clicked())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playing_without_artwork_reaches_the_separately_pinned_pet_and_pause_clears_it() {
        let ctx = Context::default();
        crate::art::init(&ctx);
        motion::set_enabled(&ctx, false);
        let (send, events) = std::sync::mpsc::sync_channel(1);
        let (stop, _rx) = std::sync::mpsc::channel();
        let mut playback = Playback {
            enabled: true,
            worker: Some(crate::media::Worker {
                events,
                _stop: stop,
            }),
            ..Default::default()
        };
        // The root only covers the line. The pet and the capsule below the
        // two quota readings belong to a taller, independently pinned window.
        let screen = rect(0., 0., 1440., 899.);
        let viewport_id = ViewportId::from_hash_of("clipline-companion");
        for title in [Some("Safari"), None, Some("哔哩哔哩")] {
            send.send(title.map(|label| {
                crate::media::output::Source {
                    label,
                    pid: 241,
                    foreground: true,
                }
                .track()
                .prepare()
            }))
            .unwrap();
            let root = RawInput {
                screen_rect: Some(rect(0., 0., 1440., 250.)),
                ..Default::default()
            };
            let _ = ctx.run(root, |ctx| playback.sync(ctx, true));
            let mut input = RawInput {
                viewport_id,
                screen_rect: Some(screen),
                ..Default::default()
            };
            input.viewports.entry(viewport_id).or_default();
            let mut hits = Vec::new();
            let output = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    playback.capsule(ui, pos2(1315., 676.), 224., Style::Bars, &mut hits, true);
                });
            });
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    Shape::Text(text) => Some(text.galley.text()),
                    _ => None,
                })
                .collect();
            if let Some(name) = title {
                assert_eq!(labels, [name, "正在播放"]);
                assert!(!hits.is_empty());
                assert!(
                    hits.iter()
                        .all(|r| screen.contains_rect(*r) && r.top() >= 848.)
                );
            } else {
                assert!(labels.is_empty() && hits.is_empty());
            }
        }
    }

    #[test]
    fn screen_edges_and_both_quota_layouts_leave_room_for_the_capsule() {
        let screen = rect(0., 0., 1440., 900.);
        for bottom in [126., 178., 224.] {
            for x in [108., 1332.] {
                let pet = pos2(x, 900. - bottom);
                let r = place(screen, pet, bottom);
                assert!(screen.shrink(5.).contains_rect(r));
                let prior = if bottom > 180. {
                    157.
                } else if bottom > 140. {
                    115.
                } else {
                    70.
                };
                assert!(r.top() >= pet.y + prior + 4.);
            }
        }
    }
}
