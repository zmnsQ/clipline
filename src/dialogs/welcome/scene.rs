//! Timed, local mock interactions. All coordinates are relative to the sky.
use super::*;
use crate::desk::welcome_icon;
use std::f32::consts::PI;

pub(super) struct Scene<'a> {
    pub p: &'a Painter,
    pub art: &'a Art,
    pub photo: &'a TextureHandle,
    pub origin: Pos2,
    pub pet: u8,
    pub t: f32,
}

fn pulse(t: f32) -> f32 {
    (PI * t.clamp(0., 1.)).sin().max(0.)
}

fn sway(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    (t * 13.).sin() * (1. - t).powi(2)
}

fn arc(a: Pos2, b: Pos2, t: f32, lift: f32) -> Pos2 {
    a.lerp(b, t) - vec2(0., 4. * lift * t * (1. - t))
}

fn arrow(p: &Painter, start: Pos2, end: Pos2, lift: f32) {
    let at = |t| arc(start, end, t, lift);
    let color = rgb(0x6e9dc8);
    for i in 0..16 {
        p.circle_filled(at(i as f32 / 16.), 1.55, color);
    }
    let v = (end - at(0.9)).normalized();
    p.add(Shape::line(
        vec![
            end - v * 7. + v.rot90() * 5.,
            end,
            end - v * 7. - v.rot90() * 5.,
        ],
        Stroke::new(2_f32, color),
    ));
}

fn pointer(p: &Painter, tip: Pos2, press: f32) {
    let size = 1. - 0.22 * press;
    let at = |x, y| tip + vec2(x, y) * size;
    let outline = vec![
        at(0., 0.),
        at(18., 13.),
        at(10., 14.),
        at(15., 23.),
        at(10., 25.5),
        at(6., 16.),
        at(0., 21.),
    ];
    let mut mesh = Mesh::default();
    for pt in &outline {
        mesh.colored_vertex(*pt, INK);
    }
    mesh.indices
        .extend_from_slice(&[0, 1, 2, 0, 2, 5, 0, 5, 6, 2, 3, 4, 2, 4, 5]);
    p.add(Shape::closed_line(outline, Stroke::new(3.6_f32, WHITE)));
    p.add(Shape::mesh(mesh));
}

fn caption(p: &Painter, c: Pos2, text: &str) {
    let g = p.layout_no_wrap(text.to_owned(), font(12.5), WHITE);
    let r = Rect::from_center_size(c, g.size() + vec2(21., 9.));
    p.rect_filled(r, 10, INK);
    let b = r.center_bottom();
    p.add(Shape::convex_polygon(
        vec![b - vec2(5., 1.), b + vec2(5., -1.), b + vec2(0., 4.)],
        INK,
        Stroke::NONE,
    ));
    p.galley(c - g.size() * 0.5, g, WHITE);
}

impl Scene<'_> {
    pub(super) fn draw(&self, page: usize) {
        match page {
            0 => self.copy(),
            1 => self.collect(),
            2 => self.send(),
            3 => self.pin(),
            _ => self.fan(),
        }
    }

    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x, y)
    }

    fn progress(&self, start: f32, end: f32) -> f32 {
        smooth((self.t - start) / (end - start))
    }

    // Match the strand's texture coordinates so that the clips respond to
    // the load together with the rope, including the damped settling motion.
    fn rope(&self, drop: f32) -> impl Fn(f32) -> Pos2 + '_ {
        let height = 37. + drop;
        let r = Rect::from_min_size(self.at(0., 10.), vec2(650., height));
        self.p
            .image(self.art.rope.id(), r, rect(0.10, 0., 0.80, 1.), WHITE);
        move |x| {
            let u = 0.10 + 0.80 * x / 650.;
            self.at(x, 10. + height * (0.07 + 3.31 * u * (1. - u)))
        }
    }

    fn peg(&self, hook: Pos2, opening: f32) {
        Rotation {
            origin: hook,
            angle: 0.08 - opening * 0.45,
        }
        .quad(
            self.p,
            &self.art.peg,
            Rect::from_center_size(hook - vec2(0., 2. + opening * 8.), vec2(16., 40.)),
            rect(0., 0., 1., 1.),
            WHITE,
        );
    }

    fn paper(&self, rot: Rotation, r: Rect, color: Color32) {
        rot.quad(
            self.p,
            &self.art.penumbra,
            Rect::from_center_size(r.center() + vec2(0., 4.), r.size() * 1.27),
            rect(0., 0., 1., 1.),
            rgb(0x284d71).gamma_multiply(0.18),
        );
        rot.paper(self.p, r, 9., color, Stroke::NONE);
    }

    fn photograph(&self, c: Pos2, width: f32, tilt: f32) {
        let r = Rect::from_center_size(c, vec2(width, width * 0.79));
        let rot = Rotation {
            origin: c,
            angle: tilt,
        };
        self.paper(rot, r, WHITE);
        rot.photo(
            self.p,
            self.photo,
            r.shrink2(vec2(width * 0.045, width * 0.072))
                .translate(vec2(0., -width * 0.026)),
            5.,
        );
        rot.paper(
            self.p,
            Rect::from_center_size(
                r.center_bottom() - vec2(0., width * 0.049),
                vec2(width * 0.38, width * 0.018),
            ),
            2.,
            EDGE,
            Stroke::NONE,
        );
    }

    fn companion(&self, c: Pos2, size: f32, gesture: f32, smile: f32, look: Vec2) {
        let shadow_at = c + vec2(-4., size * 0.45);
        self.p.add(Shape::ellipse_filled(
            shadow_at,
            vec2(size * 0.39, 6.),
            Color32::from_black_alpha(15),
        ));
        pet::paint(
            self.p,
            self.pet,
            c - vec2(0., 5. * smile),
            size,
            pet::Pose {
                welcome: gesture,
                cheer: smile,
                wag: sway(self.t - 0.3) + sway(self.t - 1.82),
                look,
                ..Default::default()
            },
        );
    }

    fn copy(&self) {
        let p = self.p;
        let raised = self.progress(0.53, 1.25);
        let spring = sway(self.t - 1.24);
        let hook = self.rope(8. * spring);
        for (i, x) in [95., 393.].into_iter().enumerate() {
            let origin = hook(x);
            let rot = Rotation {
                origin,
                angle: if i == 0 { -0.072 } else { 0.072 } + 0.14 * sway(self.t - i as f32 * 0.12)
                    - 0.06 * spring,
            };
            let card = Rect::from_min_size(origin + vec2(-60., 4.), vec2(120., 112.));
            self.paper(rot, card, if i == 0 { WHITE } else { rgb(0xffedb1) });
            let at = |x, y| card.min + vec2(x, y);
            if i == 0 {
                rot.text(p, at(14., 29.), "海边日记", bold(16.), INK);
                for (row, w) in [87., 68., 78., 53.].into_iter().enumerate() {
                    rot.paper(
                        p,
                        Rect::from_min_size(at(14., 48. + row as f32 * 13.), vec2(w, 5.)),
                        3.,
                        if row == 0 { rgb(0x94c0ff) } else { EDGE },
                        Stroke::NONE,
                    );
                }
            } else {
                rot.text(p, at(15., 29.), "出发前", bold(16.), rgb(0x915c24));
                for (row, text) in ["订车票", "带相机", "查天气"].into_iter().enumerate() {
                    let y = 53. + row as f32 * 21.;
                    let c = rot.at(at(21., y));
                    if row == 0 {
                        p.circle_filled(c, 6.5, rgb(0xe89b2e));
                        icon(p, "check", c, 10., WHITE);
                    } else {
                        p.circle_stroke(c, 5.5, Stroke::new(1.5_f32, rgb(0xdba64a)));
                    }
                    rot.text(p, at(37., y), text, font(13.5), rgb(0x916024));
                }
            }
            self.peg(origin, 0.);
        }

        let dest = hook(242.);
        self.photograph(
            dest + vec2(8. * spring, 60. + 46. * (1. - raised)),
            84. + 55. * raised,
            -0.04 - 0.16 * spring,
        );
        self.peg(dest, 1. - raised);
        let press = pulse((self.t - 0.28) / 0.43);
        for (x, w, key) in [(188., 52., MOD), (240., 36., "C")] {
            let r = Rect::from_center_size(self.at(x, 200. + 3. * press), vec2(w, 27.));
            p.rect_filled(r.translate(vec2(0., 3. - 2. * press)), 7, rgb(0xb8cee5));
            p.rect_filled(r, 7, mix(WHITE, FAINT, press));
            centered(p, r.center(), key, 14., mix(INK, BLUE, press));
        }
        label(p, self.at(271., 201.), "复制到绳子上", 13., SUB);
        self.companion(
            self.at(553., 124.),
            158.,
            1.,
            pulse((self.t - 1.16) / 0.65),
            vec2(-0.65, -0.12),
        );
    }

    fn collect(&self) {
        let p = self.p;
        let take = self.progress(0.33, 1.42);
        let toss = self.progress(1.73, 2.40);
        let spring = sway(self.t - 2.39);
        let hook = self.rope(9. * spring)(310.);
        let start = self.at(108., 132.);
        let paws = self.at(510., 165.);
        let dest = hook + vec2(9. * spring, 60.);
        let folder = Rect::from_center_size(start, vec2(114., 73.));
        shadow(p, folder, 10);
        p.rect_filled(
            Rect::from_min_size(folder.min - vec2(0., 12.), vec2(53., 30.)),
            8,
            rgb(0x589af3),
        );
        p.rect_filled(folder, 10, rgb(0x589af3));
        p.rect_filled(folder.shrink2(vec2(9., 5.)), 5, WHITE);
        p.rect_filled(
            Rect::from_min_max(folder.min + vec2(-3., 11.), folder.max + vec2(3., 2.)),
            9,
            rgb(0x83c5fe),
        );
        icon(p, "image", start + vec2(0., 5.), 31., white(224));
        centered(p, start + vec2(0., 58.), "旅行照片", 13.5, SUB);
        arrow(p, self.at(185., 160.), self.at(439., 166.), -23.);
        let hug = pulse((self.t - 1.18) / 0.72);
        self.companion(
            self.at(524., 127.),
            153.,
            hug,
            pulse((self.t - 1.78) / 0.6),
            vec2(-1. + 0.75 * take - 0.68 * toss, -0.5 * toss),
        );
        let file = arc(arc(start, paws, take, 37.), dest, toss, 40.);
        self.photograph(
            file,
            68. - 15. * hug + 72. * toss,
            -0.08 + 0.14 * pulse(take) - 0.16 * spring,
        );
        self.peg(hook, pulse((self.t - 2.03) / 0.5));
        let hand =
            arc(start, paws, take, 37.) + vec2(18., 8.) + vec2(6., 5.) * self.progress(1.5, 1.9);
        pointer(p, hand, 1. - self.progress(1.3, 1.5));
    }

    fn send(&self) {
        let p = self.p;
        let pull = self.progress(0.56, 0.95);
        let drag = self.progress(0.88, 2.13);
        let back = self.progress(2.16, 2.55);
        let hook = self.rope(-6. * sway(self.t - 0.72))(150.);
        let c = hook + vec2(0., 58.);
        let panel = Rect::from_min_size(self.at(339., 31.), vec2(245., 151.));
        shadow(p, panel, 14);
        p.rect_filled(panel, 14, white(245));
        icon(p, "panels-top-left", self.at(361., 52.), 17., DIM);
        label(p, self.at(378., 52.), "聊天", 14., INK);
        p.line_segment(
            [self.at(339., 70.), self.at(584., 70.)],
            Stroke::new(1_f32, EDGE),
        );
        let input = Rect::from_min_size(self.at(350., 80.), vec2(223., 90.));
        p.rect_filled(input, 9, mix(rgb(0xf0f5fa), FAINT, pulse(drag)));
        p.rect_stroke(
            input,
            9,
            Stroke::new(1.4_f32, mix(EDGE, BLUE, pulse(drag))),
            StrokeKind::Inside,
        );
        if drag < 0.8 {
            centered(p, input.center(), "拖到这里", 14., DIM);
        }
        p.circle_filled(self.at(552., 150.), 12., BLUE);
        icon(p, "move-up-right", self.at(552., 150.), 14., WHITE);
        arrow(p, self.at(234., 103.), self.at(327., 118.), 14.);
        let dest = self.at(410., 125.);
        let file = arc(c + vec2(3., 34.) * pull, dest, drag, 15.);
        if back > 0.01 {
            self.photograph(
                c + vec2(0., (1. - back) * 25.),
                136. * back,
                -0.055 - 0.16 * sway(self.t - 2.4),
            );
        }
        self.photograph(
            file,
            136. - 48. * drag,
            -0.055 * (1. - drag) + 0.14 * pulse(drag),
        );
        self.peg(hook, pulse((self.t - 0.51) / 0.6));
        let mouse = file
            + vec2(15., 6.)
            + vec2(49., 43.) * (1. - self.progress(0.16, 0.57))
            + vec2(53., 7.) * back;
        pointer(p, mouse, pull * (1. - self.progress(2.02, 2.28)));
    }
    fn pin(&self) {
        let p = self.p;
        let hook = self.rope(0.)(137.);
        let source = hook + vec2(0., 58.);
        let open = self.progress(1.03, 1.72);
        let zoom = self.progress(2.17, 2.95);
        let press = pulse((self.t - 0.60) / 0.22) + pulse((self.t - 0.87) / 0.22);
        self.photograph(source, 136. - 5. * press, -0.065);
        self.peg(hook, 0.);
        let click = source + vec2(9., 6.);
        for when in [0.65, 0.93] {
            let t = self.progress(when, when + 0.45);
            if t > 0. && t < 1. {
                p.circle_stroke(
                    click,
                    4. + 34. * t,
                    Stroke::new(2.2_f32, WHITE.gamma_multiply(1. - t)),
                );
            }
        }
        let chip = Rect::from_center_size(self.at(137., 183.), vec2(86., 28.));
        p.rect_filled(chip, 14, white(209));
        icon(p, "mouse-pointer-click", self.at(119., 183.), 16., BLUE);
        label(p, self.at(133., 183.), "双击", 13.5, INK);
        arrow(p, self.at(224., 103.), self.at(311., 84.), 11.);
        let slider = self.at(395. + 24. * zoom, 193.);
        if open > 0. {
            let pos = source.lerp(self.at(437., 95.), open);
            let frame =
                Rect::from_center_size(pos, vec2(1., 0.64) * (126. + 56. * open + 53. * zoom));
            shadow(p, frame, 9);
            Rotation {
                origin: pos,
                angle: -0.065 * (1. - open),
            }
            .photo(p, self.photo, frame, 9.);
            let mut q = p.clone();
            q.multiply_opacity(open);
            let bar =
                Rect::from_center_size(self.at(437., 193. + 6. * (1. - open)), vec2(229., 32.));
            shadow(&q, bar, 16);
            q.rect_filled(bar, 16, WHITE);
            let y = bar.center().y;
            let at = |x| pos2(self.origin.x + x, y);
            icon(&q, "minus", at(339.), 14., INK);
            icon(&q, "plus", at(442.), 14., INK);
            icon(&q, "rotate-ccw", at(466.), 14., BLUE);
            icon(&q, "eye", at(492.), 15., INK);
            for (x, w, amount) in [(354., 73., 41. + 24. * zoom), (506., 31., 23.)] {
                q.line_segment([at(x), at(x + w)], Stroke::new(3_f32, EDGE));
                q.line_segment([at(x), at(x + amount)], Stroke::new(3_f32, BLUE));
                q.circle_filled(at(x + amount), 5., WHITE);
                q.circle_stroke(at(x + amount), 5., Stroke::new(1.5_f32, BLUE));
            }
        }
        let hand = (click + vec2(59., 46.) * (1. - self.progress(0., 0.55)))
            .lerp(slider, self.progress(1.56, 2.15));
        pointer(p, hand, press + pulse((self.t - 2.14) / 0.9));
    }

    fn fan(&self) {
        let p = self.p;
        let c = self.at(426., 163.);
        let items = [
            ("panels-top-left", "打开主窗口", "查找剪贴记录"),
            ("scan", "截图", "框选、标注和取色"),
            ("sticky", "新建便利贴", "记下待办，贴到桌面"),
            ("paw", "我的桌宠", "挑选喜欢的猫猫狗狗"),
            ("tools", "工具箱", "番茄钟和生活提醒"),
            ("ball", "抛球", "拖动指定落点"),
            ("line", "唤起绳子", "让绳子回到面前"),
            ("minus", "收起绳子", "腾出桌面空间"),
        ];
        let point = |i: usize| {
            let a = ((i as f32 - 3.5) * 20.5).to_radians();
            vec2(a.sin(), -a.cos())
        };
        let reach = 108.;
        let hovered = p
            .ctx()
            .pointer_hover_pos()
            .and_then(|pt| (0..items.len()).find(|&i| pt.distance(c + point(i) * reach) < 19.));
        let entered = self.progress(0.12, 0.73);
        let hover_at = self.progress(1.16, 1.70);
        let slide = self.progress(2.04, 2.68);
        let hand = (c + vec2(99., 14.) * (1. - entered)).lerp(
            c + lerp(point(1)..=point(4), slide) * reach + vec2(7., 7.),
            hover_at,
        );
        self.companion(
            c,
            122.,
            entered,
            pulse((self.t - 0.65) / 0.5),
            (hand - c).normalized() * 0.75,
        );
        let emphasis = |idx| match hovered {
            Some(active) => u8::from(active == idx) as f32,
            None => match idx {
                1 => hover_at * (1. - slide),
                4 => slide,
                _ => 0.,
            },
        };
        let details = [1, 2, 4];
        for (n, idx) in details.into_iter().enumerate() {
            let row = self.at(66., 56. + 60. * n as f32);
            let emphasis = emphasis(idx);
            let r = Rect::from_center_size(row + vec2(83., 0.), vec2(225., 54.));
            p.rect_filled(r, 13, white((80. + 135. * emphasis) as u8));
            let (glyph, name, hint) = items[idx];
            p.circle_filled(row, 18., WHITE);
            welcome_icon(p, glyph, row, 1.04, emphasis, 0.);
            p.text(
                row + vec2(32., -10.),
                Align2::LEFT_CENTER,
                name,
                bold(15.),
                INK,
            );
            label(p, row + vec2(32., 11.), hint, 13., SUB);
        }
        for (i, (glyph, name, _)) in items.into_iter().enumerate() {
            let delay = (i as f32 - 3.5).abs() * 0.058;
            let open = self.progress(0.64 + delay, 1.03 + delay);
            if open == 0. {
                continue;
            }
            let mut q = p.clone();
            q.multiply_opacity(open);
            let hot = emphasis(i);
            let b = c + point(i) * (lerp(74.0..=reach, ease_out(open)) + 4. * pulse(open));
            let radius = 12. + 5. * open + hot;
            shadow(
                &q,
                Rect::from_center_size(b, Vec2::splat(2. * radius)),
                radius as u8,
            );
            q.circle_filled(b, radius, WHITE);
            welcome_icon(&q, glyph, b, 0.7 + 0.35 * open + hot * 0.09, hot, 0.);
            if hot > 0.5 {
                // Keep the tooltip above its neighbours when exploring
                // the outermost bubbles with a real pointer.
                let top = (0..items.len())
                    .map(|j| c + point(j) * reach)
                    .filter(|pt| (pt.x - b.x).abs() < 59.)
                    .fold(b.y, |y, pt| y.min(pt.y));
                q.multiply_opacity(hot);
                caption(&q, pos2(b.x, top - 36.), name);
            }
        }
        if hovered.is_none() {
            pointer(p, hand, 0.);
        }
    }
}
