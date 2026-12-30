//! A short, replayable tour. The demonstrations paint directly into the
//! dialog, so they never use the real clipboard, drop targets or history.
use super::*;
mod scene;

struct Page {
    topic: &'static str,
    title: &'static str,
    action: &'static str,
    hint: &'static str,
    icon: &'static str,
}

const PAGES: [Page; 5] = [
    Page {
        topic: "剪贴板",
        title: "欢迎使用晾剪",
        action: "复制文字、链接或图片，它们就会变成卡片，挂到晾衣绳上。",
        hint: "记录保存在本机。复制敏感内容前，可在主窗口左下角暂停监听。",
        icon: "shield-check",
    },
    Page {
        topic: "收文件",
        title: "把文件交给桌宠",
        action: "开启桌面模式后，把文件或截图拖到桌宠身上，松手就能挂上绳子。",
        hint: "拖动桌宠可以换位置，把它放在顺手的地方。",
        icon: "move-up-right",
    },
    Page {
        topic: "拖出使用",
        title: "从绳子上取一张",
        action: "按住卡片，把图片或文件拖到微信聊天框或文件夹里。",
        hint: "拖出后卡片还在绳子上。同一份文件可以反复取用。",
        icon: "copy",
    },
    Page {
        topic: "置顶参考",
        title: "双击图片，留在手边",
        action: "双击图片或截图就能置顶。拖动图片下方的滑块，调整大小和透明度。",
        hint: "双击链接可以预览网页，双击便利贴可以把它放回桌面。",
        icon: "pin",
    },
    Page {
        topic: "桌面模式",
        title: "把晾衣绳和桌宠带到桌面",
        action: "鼠标移到桌宠上，就能展开工具。右键可分别设置桌宠和晾衣绳置顶。",
        hint: "主窗口可独立打开。在「设置」左侧的「桌宠」分组里，还能换伙伴、设提醒。",
        icon: "settings-2",
    },
];
const LAST: usize = PAGES.len() - 1;
const DURATION: f32 = 3.4;
const SLIDE: f32 = 0.24;

#[derive(Clone)]
struct Tour {
    page: usize,
    started: f64,
    previous: Option<(usize, f32)>,
    photo: TextureHandle,
}

fn state_id(ctx: &Context) -> Id {
    Id::new(("clipline-tour", ctx.viewport_id()))
}

pub(super) fn reset_welcome(ctx: &Context) {
    let id = state_id(ctx);
    ctx.data_mut(|d| d.remove::<Tour>(id));
}

impl Tour {
    fn open(ctx: &Context, now: f64) -> Self {
        let id = state_id(ctx);
        if let Some(tour) = ctx.data(|d| d.get_temp::<Tour>(id)) {
            return tour;
        }
        // One small texture for all five scenes. Never decode per frame.
        let coast = ::image::load_from_memory(include_bytes!("../../assets/samples/coast.jpg"))
            .expect("bundled preview")
            .thumbnail(480, 320)
            .into_rgba8();
        let tour = Self {
            page: 0,
            started: now,
            previous: None,
            photo: texture(ctx, "tour-photo", &coast),
        };
        ctx.data_mut(|d| d.insert_temp(id, tour.clone()));
        tour
    }

    fn frame(&self, now: f64, animate: bool) -> (f32, f32) {
        if !animate {
            return (DURATION, 1.);
        }
        let age = ((now - self.started) as f32).max(0.);
        let (delay, slide) = if self.previous.is_some() {
            (SLIDE * 0.6, smooth(age / SLIDE))
        } else {
            (0., 1.)
        };
        ((age - delay).clamp(0., DURATION), slide)
    }
}

impl App {
    pub(super) fn welcome(&mut self, ui: &mut Ui, r: Rect) -> Option<bool> {
        let ctx = ui.ctx();
        let p = ui.painter();
        let at = |x, y| r.min + vec2(x, y);
        let now = ui.input(|i| i.time);
        let mut tour = Tour::open(ctx, now);
        let current = tour.page;
        let animate = enabled(ctx);
        let (age, slide) = tour.frame(now, animate);
        if age < DURATION && ui.is_enabled() && ui.input(|i| i.focused) {
            ctx.request_repaint();
        }
        let mut next = None;
        let previous = current.saturating_sub(1);
        let following = (current + 1).min(LAST);
        if ui.is_enabled() {
            if current > 0 && ui.input(|i| i.key_pressed(Key::ArrowLeft)) {
                next = Some(previous);
            } else if current < LAST && ui.input(|i| i.key_pressed(Key::ArrowRight)) {
                next = Some(following);
            }
        }

        image(
            p,
            &self.art.logo,
            Rect::from_center_size(at(16., 16.), Vec2::splat(31.)),
        );
        p.text(
            at(40., 16.),
            Align2::LEFT_CENTER,
            "Clipline",
            bold(18.),
            rgb(0x2860c9),
        );
        let old = tour.previous.map_or(current, |(i, _)| i);
        for (i, page) in PAGES.iter().enumerate() {
            let c = at(265. + 30. * i as f32, 16.);
            let hit = area(
                ui,
                ("welcome-page", i),
                Rect::from_center_size(c, vec2(30., 34.)),
                page.topic,
            );
            let hot = hover(ctx, hit.id.with("hover"), hit.hovered() || hit.has_focus());
            let selected = lerp(
                u8::from(i == old) as f32..=u8::from(i == current) as f32,
                slide,
            );
            let tint = mix(rgb(0xd4dfec), BLUE, selected.max(hot * 0.55));
            p.rect_filled(
                Rect::from_center_size(c, vec2(8. + 15. * selected, 8.)),
                4,
                tint,
            );
            if hit.clicked() && i != current {
                next = Some(i);
            }
        }
        let skip = area(
            ui,
            "welcome-skip",
            Rect::from_center_size(at(604., 16.), vec2(92., 34.)),
            "",
        );
        let over = hover(
            ctx,
            skip.id.with("over"),
            skip.hovered() || skip.has_focus(),
        );
        let (name, glyph) = if current == LAST {
            ("从头看", "rotate-ccw")
        } else {
            ("跳过介绍", "chevron-right")
        };
        let ink = mix(SUB, BLUE, over);
        p.text(at(625., 16.), Align2::RIGHT_CENTER, name, font(14.), ink);
        icon(p, glyph, at(639., 16.), 15., ink);
        if skip.clicked() {
            next = Some(if current == LAST { 0 } else { LAST });
        }

        let sky = Rect::from_min_size(at(0., 46.), vec2(r.width(), 232.));
        Rotation {
            origin: sky.center(),
            angle: 0.,
        }
        .photo(p, &self.art.sky, sky, 17.);
        let draw = |index: usize, time, offset, alpha| {
            let mut painter = p.with_clip_rect(sky);
            painter.multiply_opacity(alpha);
            scene::Scene {
                p: &painter,
                art: &self.art,
                photo: &tour.photo,
                origin: sky.min + vec2(offset, 0.),
                pet: self.store.data.pet,
                t: time,
            }
            .draw(index);
            let page = &PAGES[index];
            let shifted = |y| at(325. + offset * 0.5, y);
            let mut body = p.with_clip_rect(Rect::from_min_max(at(0., 280.), at(650., 405.)));
            body.multiply_opacity(alpha);
            body.text(
                shifted(313.),
                Align2::CENTER_CENTER,
                page.title,
                bold(25.),
                INK,
            );
            centered(&body, shifted(351.), page.action, 15.5, SUB);
            let hint = body.layout_no_wrap(page.hint.to_owned(), font(13.5), DIM);
            let start = shifted(381.) - vec2(hint.size().x * 0.5 - 11., 0.);
            icon(&body, page.icon, start - vec2(14., 0.), 15., DIM);
            body.galley(start - vec2(0., hint.size().y * 0.5), hint, DIM);
        };
        let direction = if current > old { 1. } else { -1. };
        if slide < 1.
            && let Some((page, time)) = tour.previous
        {
            draw(page, time, -68. * slide * direction, 1. - slide);
        }
        draw(current, age, 68. * (1. - slide) * direction, slide);
        if animate {
            let box_ = Rect::from_center_size(at(595., 253.), vec2(77., 28.));
            let replay = area(ui, "welcome-replay", box_, "");
            let hot = hover(
                ctx,
                replay.id.with("hover"),
                replay.hovered() || replay.has_focus(),
            );
            p.rect_filled(box_, 14, mix(white(195), WHITE, hot));
            let ink = mix(SUB, BLUE, hot);
            icon(p, "rotate-ccw", at(578., 253.), 14., ink);
            label(p, at(593., 253.), "重播", 13., ink);
            if replay.clicked() {
                next = Some(current);
            }
        }

        p.line_segment([at(0., 407.), at(650., 407.)], Stroke::new(1_f32, EDGE));
        let action = |x, w| Rect::from_center_size(at(x, 448.), vec2(w, 46.));
        if current != LAST {
            p.text(
                at(5., 448.),
                Align2::LEFT_CENTER,
                format!("0{}", current + 1),
                bold(17.),
                BLUE,
            );
            label(p, at(33., 448.), "/ 05", 14., DIM);
            label(p, at(83., 448.), PAGES[current].topic, 14., SUB);
            if current > 0 && button(ui, action(431., 110.), "chevron-left", "上一步", WHITE) {
                next = Some(previous);
            }
            if button(ui, action(576., 148.), "", "继续", BLUE) {
                next = Some(following);
            }
        } else {
            let startup = area(ui, "welcome-autostart", action(77., 154.), "");
            let hot = hover(
                ctx,
                startup.id.with("hot"),
                startup.hovered() || startup.has_focus(),
            );
            label(p, at(4., 448.), "开机自启", 15., mix(INK, BLUE, hot));
            if startup.clicked() {
                self.toggle_autostart();
            }
            setting_switch(p, &startup, at(123., 448.), self.autostart, hot);
            if button(ui, action(211., 100.), "chevron-left", "上一步", WHITE) {
                next = Some(previous);
            }
            if button(
                ui,
                action(351., 146.),
                "panels-top-left",
                "先看主窗口",
                WHITE,
            ) {
                return Some(false);
            }
            let primary = Rect::from_center_size(at(547., 448.), vec2(205., 48.));
            let enter = if self.store.data.immersive {
                button(ui, primary, "panel-top", "继续在桌面使用", BLUE)
            } else {
                self.desktop_entry(ui, primary)
            };
            if enter {
                return Some(true);
            }
        }
        if let Some(page) = next {
            tour.previous = (current != page).then_some((current, age));
            tour.page = page;
            tour.started = now;
            let id = state_id(ctx);
            ctx.data_mut(|d| d.insert_temp(id, tour));
            ctx.request_repaint();
        }
        None
    }
}
