use crate::motion::{self, fade, hover, mix, smooth};
use crate::{
    art::*,
    history::{Item, Kind, StickyData},
};
use egui::*;
mod file;
mod gesture;
mod sticky;
pub use file::file_icon;
pub(crate) use file::{FOLDER, color as file_color, document};
pub(crate) use sticky::{accent as sticky_accent, preview as sticky_preview, sticky_color};

#[derive(Clone, Copy)]
pub enum Operation {
    Select(u64),
    Menu(u64),
    Copy(u64, Option<Id>),
    Lift(u64),
    Star(u64, Option<Id>),
    Detail(u64),
    EditText(u64),
    Pin(u64),
    Mark(u64, Option<Rect>),
    Delete(u64),
    Check(u64, usize),
}

pub fn kind_icon(c: &Item) -> (&'static str, Color32) {
    match c.kind {
        Kind::File if c.is_folder() => ("folder-open", file::FOLDER),
        Kind::File => ("file-text", file::color(&c.name)),
        Kind::Shot => ("scan", rgb(0x337df4)),
        Kind::Image => ("image", rgb(0x9165e7)),
        Kind::Link => ("link", rgb(0x16a37d)),
        Kind::Sticky => ("notebook-pen", sticky::accent(c.color)),
        Kind::Text if c.is_code() => ("code-xml", rgb(0x8453d5)),
        Kind::Text => (
            "type",
            if c.color == 2 {
                rgb(0x349779)
            } else {
                rgb(0xd68928)
            },
        ),
    }
}

pub fn paper_color(color: u8) -> Color32 {
    match color {
        1 => rgb(0xfff4c8),
        2 => rgb(0xdff6e8),
        3 => rgb(0xf0ecff),
        4 => rgb(0xe3f2ff),
        _ => WHITE,
    }
}
fn actions(ui: &Ui, rot: Rotation, tile: &Tile<'_>, r: Rect, list: bool) -> Option<Operation> {
    let p = ui.painter();
    let entry = tile.entry;
    let mut result = None;
    let y = if list { r.center().y } else { r.bottom() - 23. };
    let space = if list {
        38.
    } else {
        (r.width() * 0.121).clamp(25., 33.)
    };
    for (i, (name, tooltip)) in [
        ("ellipsis", "更多操作"),
        (
            "copy",
            match entry.kind {
                Kind::File if entry.collection.is_some() => "仅复制清单内的项目",
                Kind::File if entry.is_folder() => "复制文件夹",
                Kind::File => "复制文件",
                Kind::Sticky => "复制内容",
                _ => "复制",
            },
        ),
        (
            if entry.star { "star-filled" } else { "star" },
            if entry.star { "取消收藏" } else { "收藏" },
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let c = rot.at(pos2(r.right() - 20. - i as f32 * space, y));
        let res = area(
            ui,
            ("action", entry.id, i),
            Rect::from_center_size(c, vec2(space.min(30.), 30.)),
            "",
        );
        let ctx = ui.ctx();
        if res.hovered() && !res.clicked() && !crate::notice::describes(&res) {
            res.clone().on_hover_text(tooltip);
        }
        let hot = hover(ctx, res.id.with("hover"), res.hovered());
        let down = fade(
            ctx,
            res.id.with("press"),
            res.is_pointer_button_down_on(),
            0.07,
        );
        let bump = 1. + hot * 0.09 - down * 0.18;
        let tint = mix(SUB, BLUE, hot);
        let accent = if i == 2 { GOLD } else { BLUE };
        if hot > 0. {
            p.circle_filled(c, 14. * bump, accent.gamma_multiply(0.10 * hot));
        }
        match i {
            2 => {
                let t = fade(ctx, res.id.with("favorite"), entry.star, 0.275);
                let pulse = if entry.star {
                    (std::f32::consts::PI * t.sqrt()).sin().max(0.)
                } else {
                    0.
                };
                let size = (16.8 + 5.4 * pulse) * bump;
                let fill = smooth(t * 3.4);
                if fill < 1. {
                    icon(
                        p,
                        "star",
                        c,
                        size,
                        mix(tint, GOLD, fill).gamma_multiply(1. - fill),
                    );
                }
                if fill > 0. {
                    icon(p, "star-filled", c, size, GOLD.gamma_multiply(fill));
                }
                if pulse > 0.001 {
                    for j in 0..6 {
                        let d = Vec2::angled((j as f32 + 0.1) * std::f32::consts::TAU / 6.);
                        let a = 12. + 5. * t;
                        p.line_segment(
                            [c + d * a, c + d * (a + 3.3 * pulse)],
                            Stroke::new(1.5 * pulse, GOLD.gamma_multiply(pulse)),
                        );
                    }
                }
            }
            1 => {
                let age = tile
                    .copied_at
                    .map(|at| ctx.input(|i| (i.time - at) as f32))
                    .unwrap_or(f32::INFINITY);
                let t = if age < 1.23 {
                    let moving = motion::enabled(ctx);
                    if moving && !(0.18..1.06).contains(&age) {
                        ctx.request_repaint();
                        smooth(age / 0.18) * smooth((1.23 - age) / 0.17)
                    } else {
                        let end = if moving { 1.06 } else { 1.23 };
                        ctx.request_repaint_after(std::time::Duration::from_secs_f32(end - age));
                        1.
                    }
                } else {
                    0.
                };
                if t < 1. {
                    icon(
                        p,
                        name,
                        c,
                        16.5 * bump * (1. - 0.25 * t),
                        tint.gamma_multiply(1. - t),
                    );
                }
                if t > 0. {
                    p.circle_filled(c, 11. * t, rgb(0x17a478).gamma_multiply(t));
                    icon(p, "check", c, 14. * t, white((255. * t) as u8));
                }
            }
            _ => icon(p, name, c, 19. * bump, tint),
        }
        if res.secondary_clicked() {
            result = Some(Operation::Menu(entry.id));
        } else if res.clicked() {
            result = Some(match i {
                1 => Operation::Copy(entry.id, Some(res.id)),
                2 => Operation::Star(entry.id, Some(res.id)),
                _ => Operation::Menu(entry.id),
            });
        }
    }
    result
}

pub fn image_box(r: Rect) -> Rect {
    rect(
        r.left() + 9.,
        r.top() + 9.,
        r.width() - 18.,
        r.height() - 53.,
    )
}

/// The actual painted sheet and its drag target, including the last hover
/// lift. Keep this until the next press is hit-tested, before advancing time.
pub(crate) struct Paper {
    rect: Rect,
    angle: f32,
    body: Rect,
    scale: f32,
}

impl Paper {
    pub(crate) fn new(rect: Rect, angle: f32) -> Self {
        let rot = Rotation {
            origin: rect.center_top(),
            angle,
        };
        let body = Rect::from_min_max(rect.min, rect.max - vec2(0., 43.));
        Self {
            rect,
            angle,
            body: body.translate(rot.at(body.center()) - body.center()),
            scale: 1.,
        }
    }

    pub(crate) fn bounds(&self) -> Rect {
        let r = self.rect;
        let rotation = Rotation {
            origin: r.center_top(),
            angle: self.angle,
        };
        Rect::from_points(
            &[
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
            ]
            .map(|pt| rotation.at(pt)),
        )
    }

    fn transformed(mut self, transform: emath::TSTransform) -> Self {
        self.rect = transform * self.rect;
        self.body = transform * self.body;
        self.scale = transform.scaling;
        self
    }

    pub(crate) fn covers(&self, p: Pos2) -> bool {
        let origin = self.rect.center_top();
        let local = Rotation {
            origin,
            angle: -self.angle,
        }
        .at(p);
        let peg = Rect::from_center_size(
            origin - vec2(0., 7.) * self.scale,
            vec2(37., 80.) * self.scale,
        );
        self.body.contains(p) || peg.contains(p) || self.rect.expand(0.5).contains(local)
    }
}

pub struct Tile<'a> {
    pub entry: &'a Item,
    pub sticky: Option<&'a StickyData>,
    pub photo: Option<&'a TextureHandle>,
    pub art: &'a Art,
    pub r: Rect,
    pub pose: motion::Pose,
    pub copied_at: Option<f64>,
    pub selected: bool,
    pub pull: f32,
}

impl Tile<'_> {
    fn body(&self, ui: &Ui, r: Rect) -> Response {
        let key = ("card-body", self.entry.id);
        let hint = match self.entry.kind {
            Kind::Sticky => return area(ui, key, r, "双击移到桌面 · 右键更多操作"),
            Kind::Text => "双击编辑文字 · 拖到输入框插入文字",
            Kind::Link => "双击预览网页 · 拖到输入框插入链接",
            Kind::Image | Kind::Shot => "双击置顶 · 右键更多操作 · 拖到聊天或文件夹",
            Kind::File if self.entry.is_folder() => "双击展开清单 · 拖动整张卡片可批量带走",
            Kind::File => "双击查看详情 · 拖到聊天或文件夹",
        };
        ui.interact(r, ui.id().with(key), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Grab)
            .on_hover_text(hint)
    }
    pub fn row(&self, ui: &Ui) -> Option<Operation> {
        let Tile {
            entry, photo, r, ..
        } = *self;
        let p = ui.painter();
        let mut op = None;
        let body = Rect::from_min_max(r.min, r.max - vec2(136., 0.));
        let res = self.body(ui, body).union(area(
            ui,
            ("row-tail", entry.id),
            Rect::from_min_max(body.right_top(), r.max),
            "",
        ));
        if res.drag_started_by(PointerButton::Primary) {
            op = Some(Operation::Lift(entry.id));
        }
        let mut paper = p.clone();
        paper.multiply_opacity(1. - 0.64 * self.pull.max(0.));
        let p = &paper;
        let r = r.translate(vec2(9., 3.) * self.pull);
        let hot = hover(ui.ctx(), res.id.with("hot"), res.hovered());
        p.rect_filled(r, 12, mix(white(224), WHITE, hot));
        p.rect_stroke(
            r,
            12,
            Stroke::new(1_f32, BLUE.gamma_multiply(hot * 0.34)),
            StrokeKind::Inside,
        );
        if self.selected {
            p.rect_stroke(r, 12, Stroke::new(2_f32, BLUE), StrokeKind::Inside);
        }
        let (ic, hue) = kind_icon(entry);
        let y = r.center().y;
        if entry.kind == Kind::Sticky {
            sticky::row(p, r, entry, self.sticky);
        } else if let Some(t) = photo {
            Rotation {
                origin: r.center(),
                angle: 0.,
            }
            .photo(p, t, center(r.left() + 46., y, 64., 48.), 6.);
        } else if entry.kind == Kind::File {
            let at = pos2(r.left() + 46., y);
            p.rect_filled(
                Rect::from_center_size(at, vec2(64., 48.)),
                8,
                mix(WHITE, hue, 0.1),
            );
            file_icon(p, at, 36., entry);
        } else {
            p.rect_filled(
                center(r.left() + 46., y, 64., 48.),
                8,
                paper_color(entry.color),
            );
            icon(p, ic, pos2(r.left() + 46., y), 24., hue)
        }
        if entry.kind != Kind::Sticky {
            let file_title;
            let title = if entry.kind == Kind::File {
                file_title = entry.name.replace(char::is_control, " ");
                &file_title
            } else {
                entry.title()
            };
            label(
                p,
                pos2(r.left() + 99., y),
                &short(p, title, font(16.), r.width() - 444.),
                16.,
                INK,
            );
        }
        icon(p, ic, pos2(r.right() - 314., y), 17., hue);
        label(
            p,
            pos2(r.right() - 297., y),
            if entry.collection.is_some() {
                "文件组"
            } else if entry.is_folder() {
                "文件夹"
            } else {
                entry.kind.label()
            },
            14.,
            SUB,
        );
        label(p, pos2(r.right() - 218., y), &entry.age(), 14., DIM);
        let op = actions(
            ui,
            Rotation {
                origin: r.center(),
                angle: 0.,
            },
            self,
            r,
            true,
        )
        .or(op);
        gesture::resolve(&res, entry, op)
    }
    pub fn hang(&self, ui: &Ui, papers: &mut Vec<Paper>) -> Option<Operation> {
        let Tile {
            entry: e,
            photo,
            art,
            r,
            pose,
            selected,
            ..
        } = *self;
        let mut op = None;
        let mut paper = ui.painter().clone();
        let pull = self.pull;
        paper.multiply_opacity(1. - 0.81 * pull.max(0.));
        let p = &paper;
        let id = e.id;
        let ctx = ui.ctx();
        let layer = ui.layer_id();
        let to_screen = ctx.layer_transform_to_global(layer).unwrap_or_default();
        // A scaled child layer paints widgets but owns no Area. egui reports
        // its parent here, unless a popup or dialog is covering the card.
        let pointer = ui.is_enabled()
            && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| {
                (to_screen * r.shrink(1.).intersect(ui.clip_rect())).contains(p)
                    && ctx.memory(|m| {
                        m.layer_id_at(p).is_some_and(|top| {
                            top == layer || m.areas().parent_layer(layer) == Some(top)
                        })
                    })
            });
        let lift = fade(ctx, ui.id().with(("lift", id)), pointer, 0.215);
        // Keep the hook stationary. The paper draws slightly closer and settles
        // under the peg. Buttons keep the same minimum target throughout.
        let amount = if motion::enabled(ctx) { lift } else { 0. };
        let r = r.translate(vec2(11. * pull, 39. * pull - 3. * amount));
        let rot = Rotation {
            origin: r.center_top(),
            angle: pose.angle * (1. - 0.69 * amount) + 0.073 * pull,
        };
        let face = Paper::new(r, rot.angle);
        // Keep the footer clickable without extending the native drag
        // target over the individual action buttons.
        let footer = Rect::from_min_max(pos2(r.left(), r.bottom() - 43.), r.max);
        let footer = footer.translate(rot.at(footer.center()) - footer.center());
        let res = self
            .body(ui, face.body)
            .union(area(ui, ("footer", id), footer, ""));
        papers.push(face.transformed(to_screen));
        let from_editor_button = e.kind.image()
            && ctx
                .input(|i| i.pointer.press_origin())
                .is_some_and(|point| {
                    let point = to_screen.inverse() * point;
                    Rect::from_center_size(
                        rot.at(pos2(r.right() - 49., r.top() + 37.)),
                        vec2(64., 36.),
                    )
                    .contains(point)
                });
        if res.drag_started_by(PointerButton::Primary) && !from_editor_button {
            op = Some(Operation::Lift(id));
        }
        let radius = if matches!(e.kind, Kind::Text | Kind::Sticky) {
            7.
        } else {
            10.
        };
        let uv = rect(0., 0., 1., 1.);
        let spread = 17. + lift * 5.;
        let shadow_box = r
            .expand2(vec2(spread, spread * r.height() / r.width()))
            .translate(vec2(1., 6. + lift * 4.5));
        rot.quad(
            p,
            &art.penumbra,
            shadow_box,
            uv,
            rgb(0x24436c).gamma_multiply(0.24 + 0.06 * lift),
        );
        rot.paper(
            p,
            r.translate(vec2(0.2, 1.25)),
            radius,
            rgb(0xb6c2d4).gamma_multiply(0.63),
            Stroke::NONE,
        );
        let edge = if selected {
            Stroke::new(2.3_f32, BLUE)
        } else {
            Stroke::new(1_f32, white(194))
        };
        let fill = match e.kind {
            Kind::Text => paper_color(e.color),
            Kind::Sticky => sticky_color(e.color),
            _ => WHITE,
        };
        rot.paper(p, r, radius, fill, edge);
        let x = r.left();
        let y = r.top();
        let w = r.width();
        if e.kind == Kind::Sticky {
            op = sticky::hang(ui, rot, r, e, self.sticky);
        } else if let Some(t) = photo {
            let display = image_box(r);
            if e.kind == Kind::Shot && e.id != 1 {
                rot.paper(p, display, 4., rgb(0xf7f9fc), Stroke::NONE);
                rot.photo(p, t, contain(t, display), 2.);
            } else {
                rot.photo(p, t, display, 4.5);
            }
            if (lift > 0.001 || pointer) && pull <= 0. {
                let c = rot.at(pos2(r.right() - 49., y + 34. + 7. * (1. - lift)));
                let edit = area(
                    ui,
                    ("mark", id),
                    Rect::from_center_size(c, vec2(64., 29.)),
                    "",
                );
                let t = hover(ctx, edit.id.with("hot"), edit.hovered());
                let mut overlay = p.clone();
                overlay.multiply_opacity(lift);
                shadow(&overlay, edit.rect, 10);
                overlay.rect_filled(edit.rect, 10, mix(white(242), BLUE, t));
                let ink = mix(INK, WHITE, t);
                icon(&overlay, "pencil", c - vec2(17., 0.), 14., ink);
                centered(&overlay, c + vec2(9., 0.), "标注", 13., ink);
                if edit.secondary_clicked() {
                    op = Some(Operation::Menu(id));
                } else if edit.clicked() {
                    op = Some(Operation::Mark(
                        id,
                        Some(
                            to_screen
                                * display.translate(rot.at(display.center()) - display.center()),
                        ),
                    ))
                }
            }
        } else if e.kind == Kind::File {
            file::hang(p, rot, r, e, amount);
        } else if e.kind == Kind::Link {
            let url = url::Url::parse(e.text.trim()).ok();
            let host = url
                .as_ref()
                .and_then(|v| v.host_str())
                .unwrap_or("")
                .trim_start_matches("www.");
            let cap = rect(x + 9., y + 9., w - 18., r.height() - 116.);
            if host == "figma.com" {
                rot.photo(p, &art.figma, cap, 4.5);
            } else {
                rot.paper(p, cap, 6., rgb(0xe9f1ff), Stroke::NONE);
                icon(p, "globe", rot.at(cap.center()), 34., BLUE);
            }
            let heading = if e.name.is_empty() { host } else { &e.name };
            let face = bold((w / 16.8).clamp(13., 16.));
            rot.text(
                p,
                pos2(x + 16., cap.bottom() + 21.),
                &short(p, heading, face.clone(), w - 32.),
                face,
                INK,
            );
            let info = if e.name.is_empty() { &e.text } else { host };
            rot.text(
                p,
                pos2(x + 16., cap.bottom() + 44.),
                &short(p, info, font(13.5), w - 30.),
                font(13.5),
                DIM,
            );
        } else if e.is_code() {
            code_card(p, rot, r, e)
        } else if e.kind == Kind::Text {
            op = note(ui, rot, r, e).or(op);
        }
        if (e.kind.image() || e.kind == Kind::File) && lift > 0.001 && pull <= 0. {
            let mut hint = p.clone();
            hint.multiply_opacity(lift);
            let c = rot.at(pos2(x + 48., y + 34. + 7. * (1. - lift)));
            let badge = Rect::from_center_size(c, vec2(62., 29.));
            shadow(&hint, badge, 10);
            hint.rect_filled(badge, 10, white(242));
            icon(&hint, "move-up-right", c - vec2(16., 0.), 14., BLUE);
            centered(&hint, c + vec2(9., 0.), "拖出", 13., INK);
        }
        let baseline = r.bottom() - 23.;
        let (ic, hue) = kind_icon(e);
        icon(p, ic, rot.at(pos2(x + 23., baseline)), 17., hue);
        rot.text(p, pos2(x + 40., baseline), &e.age(), font(13.), SUB);
        let actions = if pull < 0.32 {
            actions(ui, rot, self, r, false).or(op)
        } else {
            op
        };
        // A checkbox owns its own click target. Its secondary click
        // should still open this paper's menu without changing the task.
        let actions = actions.or_else(|| {
            (pointer && ctx.input(|i| i.pointer.secondary_clicked())).then_some(Operation::Menu(id))
        });
        let p = ui.painter();
        let open = (pull * 1.7).clamp(0., 1.);
        if open > 0. {
            let amt = (std::f32::consts::PI * pull).sin().max(0.);
            for side in [-1., 1.] {
                let c = self.r.center_top() + vec2(side * (13. + 10. * pull), -1.);
                for dir in [-0.55, 0.55] {
                    let d = vec2(side, dir);
                    p.line_segment(
                        [c + d * 2., c + d * (2. + 7. * amt)],
                        Stroke::new(2_f32, WHITE.gamma_multiply(amt)),
                    );
                }
            }
        }
        let peg = Rotation {
            origin: self.r.center_top() - vec2(3. * open, pose.peg_lift + 6. * open),
            angle: pose.peg_angle - amount * 0.03 - open * 0.34,
        };
        let tall = (w * 0.225).clamp(45., 63.);
        let peg_rect = Rect::from_center_size(peg.origin - vec2(0., 6.), vec2(tall * 0.40, tall));
        let uv = rect(0., 0., 1., 1.);
        for i in 0..3 {
            peg.quad(
                p,
                &art.peg,
                peg_rect
                    .translate(vec2(1.5, i as f32 + 2.))
                    .expand(i as f32),
                uv,
                Color32::from_black_alpha(22),
            );
        }
        peg.quad(p, &art.peg, peg_rect, uv, WHITE);
        gesture::resolve(&res, e, actions)
    }
}

fn code_card(p: &Painter, rot: Rotation, r: Rect, e: &Item) {
    let h = r.height();
    let x = r.left() + 18.;
    let y = r.top() + h * 0.17;
    let js = e.text.contains("=>") || e.text.starts_with("function ");
    let caption = if js {
        "JavaScript"
    } else if e.text.starts_with("fn ") {
        "Rust"
    } else {
        "代码片段"
    };
    icon(p, "code-xml", rot.at(pos2(x + 9., y)), 19., rgb(0x8151c7));
    rot.text(p, pos2(x + 26., y), caption, bold(14.), rgb(0x60459b));
    let size = ((r.width() - 36.) / 16.2).clamp(11., 15.5);
    let f = FontId::monospace(size);
    let line = ((h - 99.) / 4.).clamp(18., 26.);
    for (idx, s) in e.text.lines().take(5).enumerate() {
        let pos = y + line * (idx as f32 + 1.) + 11.;
        if pos > r.bottom() - 48. {
            break;
        }
        let mut cur = x;
        let content = short(p, s, f.clone(), r.width() - 34.);
        for segment in content.split_inclusive([' ', '(', ')', ';', ',']) {
            let color = match segment.trim().trim_end_matches('(') {
                "const" | "new" | "fn" | "import" | "let" | "class" | "def" | "return" | "="
                | "=>" => rgb(0x9745c0),
                "main" | "println!" | "sleep" | "setTimeout" | "Promise" => rgb(0x236ec6),
                s if s.contains('"') => rgb(0x24816a),
                "city" | "resolve" | "resolve," | "ms)" => rgb(0xc4692a),
                _ => rgb(0x33354b),
            };
            rot.text(p, pos2(cur, pos), segment, f.clone(), color);
            cur += p.layout_no_wrap(segment.into(), f.clone(), color).size().x;
        }
    }
}

fn note(ui: &Ui, rot: Rotation, r: Rect, item: &Item) -> Option<Operation> {
    let p = ui.painter();
    let lines: Vec<_> = item.text.lines().take(6).collect();
    let x = r.left() + 21.;
    let w = r.width() - 41.;
    let s = (r.width() * 0.063).clamp(14., 17.);
    let mut action = None;
    let checklist = lines.iter().any(|l| l.starts_with(['☑', '☐']));
    if checklist {
        let distance = ((r.height() - 86.) / 3.9).clamp(23., 34.);
        for (i, l) in lines.into_iter().enumerate() {
            let mut y = r.top() + r.height() * 0.19 + i as f32 * distance;
            if i != 0 {
                y += 8.
            }
            if y > r.bottom() - 46. {
                break;
            }
            if l.starts_with(['☑', '☐']) {
                let checked = l.starts_with('☑');
                let text = short(p, l[3..].trim(), font(s), w - 28.);
                let c = pos2(x + 7.5, y);
                let mark = rot.at(c);
                let icon_rect = Rect::from_center_size(c, Vec2::splat(15.));
                let res = area(
                    ui,
                    ("task", item.id, i),
                    Rect::from_center_size(mark, Vec2::splat(25.)),
                    "切换完成状态",
                );
                let check = fade(ui.ctx(), res.id.with("checked"), checked, 0.19);
                let hot = hover(ui.ctx(), res.id.with("hot"), res.hovered());
                let color = mix(mix(rgb(0x9d916e), rgb(0x678862), check), BLUE, hot);
                rot.paper(
                    p,
                    icon_rect,
                    3.,
                    color.gamma_multiply(check),
                    Stroke::new(1.4_f32, color),
                );
                if check > 0. {
                    icon(
                        p,
                        "check",
                        mark,
                        14. * (0.6 + 0.4 * check),
                        WHITE.gamma_multiply(check),
                    );
                }
                let a = pos2(x + 26., y);
                rot.text(
                    p,
                    a,
                    &text,
                    font(s),
                    mix(rgb(0x4d4432), rgb(0x938969), check),
                );
                if check > 0. {
                    let len = p.layout_no_wrap(text, font(s), INK).size().x;
                    p.line_segment(
                        [rot.at(a), rot.at(a + vec2(len * check, 0.))],
                        Stroke::new(1_f32, rgb(0x9b8d68)),
                    );
                }
                if res.clicked() {
                    action = Some(Operation::Check(item.id, i));
                }
            } else {
                let value = short(p, l, bold(s + 2.), w);
                if i == 0 {
                    let left = pos2(x, y + distance * 0.5 + 4.);
                    p.line_segment(
                        [rot.at(left), rot.at(left + vec2(w, 0.))],
                        Stroke::new(0.85_f32, rgb(0xa28c40).gamma_multiply(0.26)),
                    );
                }
                for dx in [0., 0.5] {
                    rot.text(p, pos2(x + dx, y), &value, bold(s + 2.), rgb(0x413b2c));
                }
            }
        }
    } else {
        let quote = item.color == 2 && item.text.chars().count() <= 50;
        let ink = if quote { rgb(0x234f47) } else { INK };
        let mut y = r.top() + 37.;
        if quote {
            rot.text(p, pos2(x - 3., y + 12.), "“", bold(58.), rgb(0x65b097));
            y += r.height() * 0.20;
        }
        let size = if quote { s + 1.5 } else { s };
        let gap = if quote { size * 1.83 } else { size * 1.57 };
        let galley = p.layout(item.text.chars().take(320).collect(), font(size), ink, w);
        // Keep the illustration clear of longer quotations.
        if quote && galley.rows.len() <= 2 && r.bottom() - (y + gap) > 102. {
            sprig(p, rot, r.right_bottom() - vec2(75., 49.));
        }
        for row in &galley.rows {
            if y > r.bottom() - 48. {
                break;
            }
            let text = row.text();
            let value = if y + gap > r.bottom() - 48.
                && galley
                    .rows
                    .last()
                    .is_some_and(|last| !std::ptr::eq(last, row))
            {
                short(p, &(text + "…"), font(size), w)
            } else {
                text
            };
            rot.text(p, pos2(x, y), &value, font(size), ink);
            y += gap;
        }
    }
    action
}

/// A small two-tone botanical print on short mint notes.
fn sprig(p: &Painter, rot: Rotation, base: Pos2) {
    let at = |x: f32, y: f32| rot.at(base + vec2(x, -y));
    let ink = rgb(0x46997e);
    let stem = |t: f32| at(47. * t, 11. * t + 22. * t * t);
    let path = (0..=12).map(|i| stem(i as f32 / 12.)).collect();
    p.add(Shape::line(
        path,
        Stroke::new(1.3_f32, ink.gamma_multiply(0.52)),
    ));
    for (t, x, y, w) in [
        (0.21, 12., 21., 3.5),
        (0.32, 33., 0., 3.9),
        (0.5, 24., 29., 4.2),
        (0.65, 51., 11., 3.9),
        (0.8, 37., 40., 3.7),
        (0.94, 58., 27., 3.0),
        (1., 55., 44., 3.0),
    ] {
        let root = stem(t);
        let axis = at(x, y) - root;
        let mid = root + axis * 0.52;
        let spread = axis.normalized().rot90() * w;
        for (sign, alpha) in [(1., 0.40), (-1., 0.23)] {
            let flank = mid + spread * sign;
            p.add(Shape::convex_polygon(
                vec![
                    root,
                    flank - axis * 0.18 - spread * sign * 0.18,
                    flank,
                    flank + axis * 0.18 - spread * sign * 0.18,
                    root + axis,
                ],
                ink.gamma_multiply(alpha),
                Stroke::NONE,
            ));
        }
    }
}
