//! Compact projections of a desktop sticky. Text stays separate from the
//! checklist and attachment IDs, even when the body happens to be a URL.
use super::*;
use crate::history::{Store, Task};

pub(crate) fn sticky_color(color: u8) -> Color32 {
    rgb(match color {
        1 => 0xddf6e9,
        2 => 0xdeeeff,
        3 => 0xffe2e6,
        4 => 0xede4ff,
        _ => 0xfff2bc,
    })
}

pub(crate) fn accent(color: u8) -> Color32 {
    rgb(match color {
        1 => 0x247659,
        2 => 0x3468af,
        3 => 0xae4d63,
        4 => 0x7552a8,
        _ => 0x97621d,
    })
}

fn summary(note: Option<&StickyData>) -> String {
    let Some(note) = note else {
        return String::new();
    };
    let mut text = String::new();
    if !note.tasks.is_empty() {
        let done = note.tasks.iter().filter(|t| t.done).count();
        text = format!("待办 {done}/{}", note.tasks.len());
    }
    if !note.images.is_empty() {
        if !text.is_empty() {
            text.push_str("  ·  ");
        }
        text.push_str(&format!("图片 {}", note.images.len()));
    }
    text
}

pub(super) fn row(p: &Painter, r: Rect, item: &Item, note: Option<&StickyData>) {
    let ink = accent(item.color);
    let y = r.center().y;
    let thumbnail = center(r.left() + 46., y, 64., 48.);
    p.rect_filled(thumbnail, 8, sticky_color(item.color));
    icon(p, "notebook-pen", thumbnail.center(), 23., ink);
    let title = item
        .text
        .trim()
        .lines()
        .next()
        .or_else(|| {
            note?
                .tasks
                .iter()
                .find_map(|t| t.text.trim().lines().next())
        })
        .unwrap_or("图片便利贴");
    let info = summary(note);
    let x = r.left() + 99.;
    let w = r.width() - 444.;
    let dy = if info.is_empty() { 0. } else { 11. };
    label(p, pos2(x, y - dy), &short(p, title, font(16.), w), 16., INK);
    if !info.is_empty() {
        label(
            p,
            pos2(x, y + 12.),
            &short(p, &info, font(13.), w),
            13.,
            ink,
        );
    }
}

fn checkbox(
    p: &Painter,
    rot: Rotation,
    center: Pos2,
    task: &Task,
    tint: Color32,
    res: &Response,
) -> f32 {
    let hot = hover(p.ctx(), res.id.with("hot"), res.hovered());
    let checked = fade(p.ctx(), res.id.with("done"), task.done, 0.18);
    let ink = mix(tint, BLUE, hot);
    let fill = mix(white(120), ink, checked);
    rot.paper(
        p,
        Rect::from_center_size(center, Vec2::splat(14.)),
        4.,
        fill,
        Stroke::new(1.3_f32, ink),
    );
    if checked > 0. {
        icon(
            p,
            "check",
            rot.at(center),
            8. + 5. * checked,
            WHITE.gamma_multiply(checked),
        );
    }
    checked
}

pub(super) fn hang(
    ui: &Ui,
    rot: Rotation,
    r: Rect,
    item: &Item,
    note: Option<&StickyData>,
) -> Option<Operation> {
    let p = ui.painter();
    let tint = accent(item.color);
    let tasks = note.map_or(&[][..], |n| n.tasks.as_slice());
    let x = r.left() + 16.;
    let w = r.width() - 32.;
    let size = (w * 0.076).clamp(14., 16.);
    let info = summary(note);
    let bottom = if info.is_empty() {
        r.bottom() - 51.
    } else {
        let y = r.bottom() - 58.;
        let text = short(p, &info, font(12.), w - 16.);
        let width = p.layout_no_wrap(text.clone(), font(12.), tint).size().x + 16.;
        rot.paper(
            p,
            rect(x, y - 11., width, 22.),
            9.,
            white(143),
            Stroke::NONE,
        );
        rot.text(p, pos2(x + 8., y), &text, font(12.), tint);
        y - 26.
    };
    let content = item.text.trim();
    let face = bold(size + 1.);
    let lines = p.layout(content.chars().take(320).collect(), face.clone(), INK, w);
    let title = if content.is_empty() {
        if tasks.is_empty() {
            "图片便利贴"
        } else {
            "待办清单"
        }
        .to_owned()
    } else {
        lines
            .rows
            .first()
            .map(|line| line.text())
            .unwrap_or_default()
    };
    rot.text(
        p,
        pos2(x, r.top() + 34.),
        &short(p, &title, face.clone(), w),
        face,
        INK,
    );
    let rule = pos2(x, r.top() + 50.);
    p.line_segment(
        [rot.at(rule), rot.at(rule + vec2(w, 0.))],
        Stroke::new(1_f32, tint.gamma_multiply(0.22)),
    );
    let mut y = r.top() + 67.;
    let stride = size + 10.;
    let reserved = if tasks.is_empty() { 0. } else { stride };
    for row in lines.rows.iter().skip(1) {
        if y + reserved > bottom {
            break;
        }
        rot.text(p, pos2(x, y), &row.text(), font(size), INK);
        y += stride;
    }
    let mut action = None;
    for (i, task) in tasks.iter().enumerate() {
        if y > bottom {
            break;
        }
        let mark = pos2(x + 8., y);
        let hit = Rect::from_center_size(rot.at(mark), Vec2::splat(24.));
        let check = area(ui, ("sticky-task", item.id, i), hit, "切换完成状态");
        let checked = checkbox(p, rot, mark, task, tint, &check);
        let text = task.text.lines().next().unwrap_or_default();
        let ink = mix(INK, sticky_color(item.color), checked * 0.48);
        rot.text(
            p,
            pos2(x + 24., y),
            &short(p, text, font(size), w - 24.),
            font(size),
            ink,
        );
        if check.clicked() {
            action = Some(Operation::Check(item.id, i));
        }
        y += stride;
    }
    action
}

// Share the existing detail texture slot. Keep only the thumbnail we are
// looking at, even when a note has several full-size screenshots attached.
fn attachment(
    ui: &mut Ui,
    frame: Rect,
    item: &Item,
    images: &[u64],
    store: &Store,
    cache: &mut Option<(u64, TextureHandle)>,
) {
    let failed = ui.id().with(("sticky-missing", item.id));
    let missing = ui.data(|d| d.get_temp::<u64>(failed));
    let previous = missing.or_else(|| cache.as_ref().map(|(id, _)| *id));
    let mut page = images
        .iter()
        .position(|key| Some(*key) == previous)
        .unwrap_or(0);
    if images.len() > 1 && area(ui, ("sticky-image", item.id), frame, "点击查看下一张").clicked()
    {
        page = (page + 1) % images.len();
    }
    let key = images[page];
    if previous != Some(key) {
        *cache = store
            .sticky_image(item.id, key, true)
            .ok()
            .map(|img| (key, texture(ui.ctx(), "sticky-attachment", &img)));
        ui.data_mut(|d| {
            if cache.is_some() {
                d.remove::<u64>(failed);
            } else {
                d.insert_temp(failed, key);
            }
        });
    }
    let p = ui.painter();
    p.rect_filled(frame, 9, white(165));
    if let Some((_, photo)) = cache.as_ref().filter(|(id, _)| *id == key) {
        image(p, photo, contain(photo, frame.shrink(4.)));
    } else {
        icon(p, "image", frame.center(), 22., accent(item.color));
    }
    if images.len() > 1 {
        let badge = Rect::from_center_size(frame.right_bottom() - vec2(25., 15.), vec2(40., 21.));
        p.rect_filled(badge, 10, Color32::from_black_alpha(145));
        centered(
            p,
            badge.center(),
            &format!("{}/{}", page + 1, images.len()),
            12.,
            WHITE,
        );
    }
}

pub(crate) fn preview(
    ui: &mut Ui,
    bounds: Rect,
    item: &Item,
    store: &Store,
    cache: &mut Option<(u64, TextureHandle)>,
) -> Option<usize> {
    let tint = accent(item.color);
    let mut text = bounds.shrink(13.);
    let note = store.data.stickies.get(&item.id);
    let tasks = note.map_or(&[][..], |n| n.tasks.as_slice());
    if let Some(note) = note.filter(|n| !n.images.is_empty()) {
        let width = if item.text.trim().is_empty() && tasks.is_empty() {
            text.width()
        } else {
            text.height().min(108.)
        };
        let frame = Rect::from_min_max(pos2(text.right() - width, text.top()), text.max);
        text.max.x = frame.left() - 13.;
        attachment(ui, frame, item, &note.images, store, cache);
    }
    if !text.is_positive() {
        return None;
    }
    let mut toggle = None;
    ui.scope_builder(UiBuilder::new().max_rect(text), |ui| {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(("sticky-preview", item.id))
            .show(ui, |ui| {
                if !item.text.trim().is_empty() {
                    ui.add(
                        Label::new(RichText::new(&item.text).font(font(16.)).color(INK))
                            .wrap()
                            .selectable(true),
                    );
                    ui.add_space(4.);
                }
                for (index, task) in tasks.iter().enumerate() {
                    let w = ui.available_width();
                    let ink = if task.done {
                        mix(INK, sticky_color(item.color), 0.43)
                    } else {
                        INK
                    };
                    let row =
                        ui.painter()
                            .layout(task.text.clone(), font(15.), ink, (w - 26.).max(1.));
                    let (r, res) = ui
                        .allocate_exact_size(vec2(w, (row.size().y + 5.).max(26.)), Sense::click());
                    let res = res.on_hover_cursor(CursorIcon::PointingHand);
                    let c = r.left_top() + vec2(8., 13.);
                    let rot = Rotation {
                        origin: c,
                        angle: 0.,
                    };
                    checkbox(ui.painter(), rot, c, task, tint, &res);
                    ui.painter().galley(r.left_top() + vec2(25., 3.), row, ink);
                    if res.clicked() {
                        toggle = Some(index);
                    }
                }
            });
    });
    toggle
}
