use super::*;
use crate::card::Tile;
use crate::motion::{Key as SlotKey, Slot, glide, hover, mix};
use crate::shortcuts::Action as Shortcut;
use egui::*;
use std::collections::HashSet;

mod launch;
mod ropes;
pub(crate) mod titlebar;
pub(crate) use ropes::Ropes;

const SORT: [&str; 3] = ["最新优先", "最早优先", "收藏优先"];

fn matches_filter(data: &Library, item: &Item, tab: Tab, query: &str) -> bool {
    let in_tab = match tab {
        Tab::All => true,
        Tab::Stars => item.star,
        Tab::Kind(Kind::Text) => matches!(item.kind, Kind::Text | Kind::Sticky),
        Tab::Kind(kind) => item.kind == kind,
    };
    if !in_tab || query.is_empty() {
        return in_tab;
    }
    if item.kind != Kind::Sticky {
        return item.matches(query);
    }
    let Some(note) = data.stickies.get(&item.id).filter(|n| !n.tasks.is_empty()) else {
        return item.matches(query);
    };
    // A query can span the body and several tasks. Keep the searchable text
    // transient so checking an item never invalidates a separate index.
    let mut text = format!("{} {}", item.kind.label(), item.text);
    if item.star {
        text.push_str(" 收藏");
    }
    for task in &note.tasks {
        text.push('\n');
        text.push_str(&task.text);
    }
    let text = text.to_lowercase();
    query.split_whitespace().all(|term| text.contains(term))
}

/// Scale a card from its natural size at 100%. Reflowing the row must
/// change the gaps, never cancel out a size adjustment.
struct Grid {
    columns: usize,
    pitch: f32,
    card: Vec2,
    row_h: f32,
    rope_height: f32,
}

impl Grid {
    fn new(visible: Rect, side: f32, scale: f32) -> Self {
        let w = visible.width();
        let available = w - 2. * side;
        let base = if w < 1080. { 3. } else { 4. };
        let pitch = (available / base).min(415.);
        let tw = (pitch * 0.854).min(346.);
        let rope_height = (visible.height() * 0.081).clamp(34., 57.);
        let row_h = (visible.height() / 2.)
            .max(190. + rope_height + 57.)
            .min(tw * 0.95 + rope_height + 63.);
        let th = (row_h - rope_height - 49.).min(tw * 0.902).max(179.);
        // Reserve the end of the cord for the hanging broom. Tighten the
        // gaps before wrapping a column, without scaling the paper itself.
        let span = w - 2. * sweep::end_margin(scale);
        let min_pitch = (tw + 16.) * scale;
        let columns = (base / scale)
            .round()
            .min(((span + 16. * scale) / min_pitch).floor())
            .max(1.);
        let pitch = (available / columns)
            .min(415. * scale)
            .min((span - tw * scale) / (columns - 1.).max(1.))
            .max(min_pitch);
        Self {
            columns: columns as usize,
            pitch,
            card: vec2(tw, th) * scale,
            row_h: row_h * scale,
            rope_height: rope_height * scale,
        }
    }
}

struct Header {
    badge: Rect,
    search: Rect,
    shot: Rect,
    add: Rect,
    divider: f32,
    recover: Rect,
}

fn header_actions(w: f32, left: f32, end: f32, cy: f32) -> Header {
    let width = remap_clamp(w, 850.0..=1000., 188.0..=205.);
    let badge = rect(left, cy - 22., width, 44.);
    let compact = w < 1020.;
    let recover = if w >= 1110. {
        center(end - 136., cy, 78., 36.)
    } else {
        center(end - 103., cy, 36., 36.)
    };
    let divider = recover.left() - if compact { 12. } else { 16. };
    let (shot, add) = if compact {
        (
            center(end - 268., cy, 76., 40.),
            center(end - 184., cy, 74., 39.),
        )
    } else {
        (
            center(divider - 163., cy, 94., 40.),
            center(divider - 63., cy, 84., 39.),
        )
    };
    let between = shot.left() - badge.right();
    let sw = (w * 0.327).min(510.).min(between - 30.).max(98.);
    let search = center(badge.right() + between * 0.5, cy, sw, 41.);
    Header {
        badge,
        search,
        shot,
        add,
        divider,
        recover,
    }
}

// A single rounded mesh shares the rest of the toolbar's texture atlas.
fn entry_background(p: &Painter, r: Rect, start: Color32, end: Color32) {
    let mut mesh = Mesh::default();
    let edge = Rotation {
        origin: r.center(),
        angle: 0.,
    }
    .polygon(r, 16.);
    for (i, point) in edge.into_iter().enumerate() {
        let uv = (point - r.min) / r.size();
        mesh.colored_vertex(point, mix(start, end, 0.82 * uv.x + 0.18 * uv.y));
        if i >= 2 {
            mesh.add_triangle(0, i as u32 - 1, i as u32);
        }
    }
    p.add(Shape::mesh(mesh));
    p.rect_stroke(r, 16, Stroke::new(1_f32, white(44)), StrokeKind::Inside);
}

fn glint(p: &Painter, c: Pos2, radius: f32, color: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, color);
    for i in 0..8 {
        let tip = Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
        let scale = if i % 2 == 0 { 1. } else { 0.32 };
        mesh.colored_vertex(c + tip * radius * scale, color);
        mesh.add_triangle(0, i + 1, (i + 1) % 8 + 1);
    }
    p.add(Shape::mesh(mesh));
}

impl App {
    /// Reused in the header, onboarding and preferences. Keep a single hit
    /// rectangle even as the ears pop above the button and the peg swings.
    pub(crate) fn desktop_entry(&self, ui: &Ui, bounds: Rect) -> bool {
        let active = self.store.data.immersive;
        let title = if active {
            "收起桌宠与晾衣绳"
        } else {
            "唤出桌宠与晾衣绳"
        };
        let hint = if active {
            "从桌面收起桌宠和晾衣绳，保留所有卡片"
        } else {
            "在桌面顶部挂起晾衣绳，让桌宠帮你收文件"
        };
        let tap = area(
            ui,
            "enter-desktop",
            bounds,
            &self.shortcut_hint(Shortcut::Desktop, hint),
        );
        let ctx = ui.ctx();
        let p = ui.painter();
        let over = tap.hovered() || tap.has_focus();
        let hot = hover(ctx, tap.id.with("hover"), over);
        let down = motion::fade(
            ctx,
            tap.id.with("press"),
            tap.is_pointer_button_down_on(),
            0.08,
        );
        let on = motion::fade(ctx, tap.id.with("on"), active, 0.22);
        let start = mix(rgb(0x5886fc), rgb(0x259f96), on);
        let end = mix(rgb(0x443ac7), rgb(0x085e60), on);
        let shade = hot * 0.075 + down * 0.1;
        let (lift, sway) = if motion::enabled(ctx) {
            // The paw follows the faster button lift, then settles. The
            // delayed motion reverses smoothly and stops repainting at rest.
            let follow = motion::fade(ctx, tap.id.with("follow"), over, 0.38);
            (hot - down * 1.8, hot - follow)
        } else {
            (0., 0.)
        };
        let face = bounds.translate(vec2(0., -lift));
        p.add(
            Shadow {
                offset: [0, 3],
                blur: 11,
                spread: 0,
                color: end.gamma_multiply((0.17 + hot * 0.09) * (1. - down)),
            }
            .as_shape(face, 16),
        );
        entry_background(p, face, mix(start, INK, shade), mix(end, INK, shade));
        let at = |x, y| face.min + vec2(x, y);
        let pet = face.left_center() + vec2(29., -sway * 2.3);
        pet::paint(
            p,
            self.store.data.pet,
            pet,
            face.height() * 1.08,
            pet::Pose {
                welcome: 1.,
                wag: sway * 2.5,
                look: vec2(0.3 + lift * 0.35, -lift * 0.3),
                ..Default::default()
            },
        );
        let cord = |t: f32| {
            at(
                4. + 55. * t,
                face.height() - 11. + (6. + sway * 2.) * 4. * t * (1. - t),
            )
        };
        let path = (0..=12).map(|i| cord(i as f32 / 12.)).collect();
        p.add(Shape::line(path, Stroke::new(1.5_f32, rgb(0xffddac))));
        let hook = cord(0.85);
        Rotation {
            origin: hook,
            angle: 0.18 - sway * 0.47,
        }
        .quad(
            p,
            &self.art.peg,
            Rect::from_center_size(hook - vec2(0., 2.), vec2(7.4, 18.5)),
            rect(0., 0., 1., 1.),
            WHITE,
        );
        glint(p, at(8., 12.), 2.8 + sway, white(235));
        glint(p, at(53., 9.), 4. + 1.6 * sway, rgb(0xffedb1));
        let size = remap_clamp(face.width(), 188.0..=205., 14.5..=15.8);
        p.text(
            face.center() + vec2(24., 0.),
            Align2::CENTER_CENTER,
            title,
            bold(size),
            WHITE,
        );
        tap.clicked()
    }

    pub fn board(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let screen = ui.max_rect();
        let w = screen.width();
        let h = screen.height();
        let side = ((w - 1500.) / 2.).max(0.044 * w);
        let short = h < 765.;
        let nav = if short { 65. } else { 78. };
        let toolbar = if short { 57. } else { 79. };
        let footer = launch::height(short, self.store.data.list);
        titlebar::sky(ui.painter(), screen, &self.art.sky);
        // Consume configured chords before the text editor handles them.
        let ctx = ui.ctx();
        if self.tools.dialog.is_none() && !Popup::is_any_open(ctx) {
            if self.store.data.shortcuts.consume(ctx, Shortcut::Search) {
                ctx.memory_mut(|m| m.request_focus(Id::new("search")));
            } else if self.store.data.shortcuts.consume(ctx, Shortcut::New) {
                self.write(None);
            }
        }
        self.header(ui, nav, frame);
        self.filters(ui, side, nav + toolbar * 0.52);
        let q = self.query.trim().to_lowercase();
        let mut items: Vec<&Item> = self
            .store
            .data
            .items
            .iter()
            .filter(|i| !self.stickies.is_open(i.id))
            .filter(|i| matches_filter(&self.store.data, i, self.tab, &q))
            .collect();
        match self.store.data.sort {
            1 => items.reverse(),
            2 => items.sort_by_key(|i| !i.star),
            _ => {}
        }
        let ids: Vec<_> = items.iter().map(|i| i.id).collect();
        // Saving can reset filters and reorder cards. Resolve the edited
        // item by identity after sorting, before handling the next Enter.
        if let Some(saved) = self.focus_after_edit.take() {
            self.focus = ids.iter().position(|id| *id == saved);
            self.follow_focus = self.focus.is_some();
        }
        let n = ids.len();
        let top = nav + toolbar;
        let visible = rect(0., top, w, h - top - footer);
        let list = self.store.data.list;
        let scale = self.store.data.rope_scale();
        let grid = Grid::new(visible, side, scale);
        let columns = if list { 1 } else { grid.columns };
        let mut cmd = self.keyboard(ui, &ids, columns);
        let mut track = HashSet::new();
        let mut sweep_anchor = None;
        {
            let mut body = ui.new_child(UiBuilder::new().max_rect(visible));
            body.set_clip_rect(visible);
            let pullable = !list && motion::enabled(ui.ctx());
            if self.reset_scroll || !pullable {
                self.ropes = Ropes::default();
            }
            let mut scroll = ScrollArea::vertical()
                .auto_shrink([false, false])
                .scroll_source(self.ropes.scroll_source());
            if self.reset_scroll {
                scroll = scroll.vertical_scroll_offset(0.);
                self.reset_scroll = false;
            }
            let scrolled = scroll.show(&mut body, |ui| {
                let offset = vec2(0., ui.max_rect().min.y);
                let mut targets = Vec::new();
                self.sweep.scroll = visible.top() - offset.y;
                let rows = n.div_ceil(columns);
                let Grid {
                    pitch,
                    card,
                    row_h,
                    rope_height,
                    ..
                } = grid;
                let first_offset = (visible.height() / 2. - row_h / scale).clamp(0., 68.) * scale;
                let first_line = rect(
                    -4.,
                    first_offset + scale * if short { 19. } else { 25. },
                    w + 8.,
                    rope_height,
                );
                // Keep the empty rope and the undo button exactly under
                // the same hook when the last row disappears.
                if n == 0 {
                    targets.push(Slot {
                        key: SlotKey::Empty,
                        rect: first_line,
                        index: 0,
                    });
                }
                let mut height: f32 = 0.;
                for row in 0..rows {
                    let line = first_line.translate(vec2(0., row as f32 * row_h));
                    if !list && ui.is_rect_visible(line.translate(offset).expand(28.)) {
                        targets.push(Slot {
                            key: SlotKey::Rope(row),
                            rect: line,
                            index: row,
                        });
                    }
                    for col in 0..columns {
                        let idx = row * columns + col;
                        if idx >= n {
                            break;
                        }
                        let x = w * 0.5 + pitch * (col as f32 - (columns as f32 - 1.) * 0.5);
                        let factor = (x - line.left()) / line.width();
                        let anchor =
                            line.top() + rope_height * (0.07 + 3.31 * factor * (1. - factor));
                        let r = if list {
                            rect(side, 7. + idx as f32 * 82., w - side * 2., 72.)
                        } else {
                            rect(x - card.x / 2., anchor + 7. * scale, card.x, card.y)
                        };
                        height = height.max(r.bottom() + 16. * if list { 1. } else { scale });
                        if self.follow_focus && self.focus == Some(idx) {
                            ui.scroll_to_rect(r.translate(offset).expand(10.), None);
                        }
                        if !ui.is_rect_visible(r.translate(offset).expand(42. * scale)) {
                            continue;
                        }
                        let id = ids[idx];
                        let key = if list {
                            SlotKey::List(id)
                        } else {
                            SlotKey::Card(id, row)
                        };
                        targets.push(Slot {
                            key,
                            rect: r,
                            index: idx,
                        });
                    }
                }
                let mut visuals = self.stage.arrange(
                    ui.ctx(),
                    &ids,
                    list,
                    visible.size(),
                    &targets,
                    rope_height * 3.31,
                );
                if pullable {
                    let available = self.tools.dialog.is_none()
                        && !ui.input(|i| {
                            i.pointer.interact_pos().is_some_and(|p| {
                                self.sweep.board_hit.is_some_and(|r| r.contains(p))
                            })
                        })
                        && !Popup::is_any_open(ui.ctx())
                        && !self.outgoing.active();
                    self.ropes
                        .update(ui, &mut visuals, offset, available, scale);
                }
                let held = self.ropes.held();
                let mut cards = (scale != 1.).then(|| scaled_layer(ui, "board-cards", scale));
                let to_screen = emath::TSTransform::from_scaling(scale);
                for visual in visuals {
                    let motion::Visual {
                        pose,
                        slot,
                        leaving,
                    } = visual;
                    let screen = pose.rect.translate(offset);
                    if !list
                        && !leaving
                        && sweep_anchor.is_none()
                        && matches!(slot.key, SlotKey::Rope(_) | SlotKey::Empty)
                    {
                        let anchor = self
                            .ropes
                            .anchor(slot.key, screen, sweep::anchor_x(w, scale));
                        if anchor.y >= visible.top() && anchor.y < visible.bottom() - 60. {
                            sweep_anchor = Some(anchor);
                        }
                    }
                    let (parent, r) = if let SlotKey::Card(..) = slot.key {
                        (cards.as_mut().unwrap_or(ui), to_screen.inverse() * screen)
                    } else {
                        (&mut *ui, screen)
                    };
                    let bounds = if slot.key == SlotKey::Empty {
                        visible
                    } else {
                        r
                    };
                    let mut tile_ui =
                        parent.new_child(UiBuilder::new().id_salt(slot.key).max_rect(bounds));
                    if leaving || pose.opacity < 0.3 || held {
                        tile_ui.disable();
                    }
                    tile_ui.set_opacity(pose.opacity);
                    let id = match slot.key {
                        SlotKey::Empty => {
                            self.empty(&tile_ui, r, visible);
                            continue;
                        }
                        SlotKey::Rope(_) => {
                            self.ropes
                                .paint(tile_ui.painter(), &self.art, slot.key, r, scale);
                            continue;
                        }
                        SlotKey::Card(id, _) | SlotKey::List(id) => id,
                    };
                    let Some(entry) = self
                        .store
                        .data
                        .find(id)
                        .or_else(|| self.store.swept_item(id))
                    else {
                        continue;
                    };
                    if let Some(transfer) = &mut self.returning
                        && transfer.id == id
                        && !leaving
                    {
                        transfer.target = Some(if matches!(slot.key, SlotKey::List(_)) {
                            center(r.left() + 46., r.center().y, 64., 48.)
                        } else {
                            to_screen * card::image_box(r)
                        });
                    }
                    if entry.kind.image() {
                        track.insert(id);
                        if !self.thumbs.contains_key(&id)
                            && let Ok(img) = self.store.image(id, true)
                        {
                            self.thumbs.insert(id, texture(ui.ctx(), "thumbnail", &img));
                        }
                    }
                    let tile = Tile {
                        entry,
                        sticky: self
                            .store
                            .data
                            .stickies
                            .get(&id)
                            .or_else(|| self.store.swept_sticky(id)),
                        photo: self.thumbs.get(&id),
                        art: &self.art,
                        r,
                        pose,
                        selected: !leaving && self.focus == Some(slot.index),
                        pull: self.outgoing.pull(id),
                        copied_at: self
                            .copied
                            .filter(|(key, _)| *key == id)
                            .map(|(_, time)| time),
                    };
                    let op = if matches!(slot.key, SlotKey::List(_)) {
                        tile.row(&tile_ui)
                    } else {
                        tile.hang(&tile_ui, &mut self.ropes.papers)
                    };
                    if !leaving {
                        if matches!(op, Some(Operation::Select(_) | Operation::Menu(_))) {
                            self.focus = Some(slot.index);
                            ui.ctx().request_repaint();
                        }
                        if op.is_some() {
                            cmd = op;
                        }
                        let anchor = if list {
                            // Keep wide rows attached to the actual point of
                            // use, including the ellipsis on the right edge.
                            let row = r.intersect(visible);
                            let at = if matches!(
                                op,
                                Some(
                                    Operation::Menu(_)
                                        | Operation::Detail(_)
                                        | Operation::EditText(_)
                                )
                            ) {
                                ui.ctx().input(|i| i.pointer.interact_pos()).map(|p| p.x)
                            } else {
                                self.tools
                                    .card
                                    .filter(|(key, _)| *key == id)
                                    .map(|(_, old)| old.center().x)
                            };
                            if let Some(x) = at {
                                let half = 95_f32.min(row.width() * 0.5);
                                let x = x.clamp(
                                    row.left() + half,
                                    (row.right() - half).max(row.left() + half),
                                );
                                center(x, row.center().y, 2. * half, row.height())
                            } else {
                                row
                            }
                        } else {
                            self.ropes
                                .papers
                                .last()
                                .map_or(screen, card::Paper::bounds)
                                .intersect(visible)
                        };
                        self.tools.paper(id, anchor, cmd);
                    }
                }
                ui.set_min_size(vec2(w - 1., height));
            });
            let dy = scrolled.state.offset.y;
            let below = scrolled.content_size.y - visible.height() - dy;
            if dy > 1. {
                scroll_fade(
                    ui.painter(),
                    &self.art.sky,
                    screen,
                    visible.top(),
                    dy.min(21.),
                );
            }
            if below > 1. {
                scroll_fade(
                    ui.painter(),
                    &self.art.sky,
                    screen,
                    visible.bottom(),
                    -below.min(27.),
                );
            }
        }
        self.follow_focus = false;
        // A small warm cache avoids decoding the same photos while typing or
        // reversing a filter. Evict deleted content immediately.
        let full = self.thumbs.len() > track.len().max(12);
        self.thumbs.retain(|id, _| {
            (!full || track.contains(id) || self.desk.flying_preview(*id))
                && (self.store.data.find(*id).is_some() || self.store.swept_item(*id).is_some())
        });
        if self.store.swept() > 0 && sweep_anchor.is_none() {
            sweep_anchor = Some(pos2(sweep::anchor_x(w, scale), visible.top() + 12.));
        }
        self.sweep.board_hit = sweep_anchor.and_then(|anchor| {
            let mut control = scaled_layer(ui, "board-sweep", 1.);
            control.set_clip_rect(visible);
            self.sweep_control(&control, anchor, scale, !self.ropes.held() && cmd.is_none())
        });
        self.footer(ui, side, screen.bottom() - footer / 2., n);
        if !list {
            self.launch_corner(
                ui,
                side,
                visible.bottom(),
                n <= columns && grid.row_h + 135. < visible.height(),
            );
        }
        if let Some(action) = cmd {
            self.operate(action);
            if let Operation::Mark(_, Some(from)) = action
                && let Some(editor) = &mut self.tools.editor
            {
                editor.open_from_card(ui.ctx(), from);
                ui.ctx().request_repaint();
            }
        }
    }
    fn keyboard(&mut self, ui: &Ui, ids: &[u64], columns: usize) -> Option<Operation> {
        let ctx = ui.ctx();
        if self.tools.dialog.is_some() || Popup::is_any_open(ctx) {
            return None;
        }
        let search = Id::new("search");
        let typing = ctx.memory(|m| m.has_focus(search));
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.query.clear();
            self.reset();
            ctx.memory_mut(|m| m.surrender_focus(search));
        }
        if ids.is_empty() {
            return None;
        }
        let launch_id = launch::id(ctx);
        if ctx.memory(|m| m.has_focus(launch_id)) {
            return None;
        }
        if self.focus.is_some_and(|f| f >= ids.len()) {
            self.focus = None;
        }
        let cur = self.focus.unwrap_or(0);
        if ctx.input(|i| i.key_pressed(Key::Enter)) {
            return Some(Operation::Copy(ids[cur], None));
        }
        if typing {
            if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
                ctx.memory_mut(|m| m.surrender_focus(search));
                self.focus = Some(0);
                self.follow_focus = true;
            }
            return None;
        }
        if ctx.input(|i| i.key_pressed(Key::Space)) {
            return Some(Operation::Detail(ids[cur]));
        }
        if self.focus.is_some() && ctx.input(|i| i.key_pressed(Key::Delete)) {
            return Some(Operation::Delete(ids[cur]));
        }
        for (key, delta) in [
            (Key::ArrowUp, -(columns as isize)),
            (Key::ArrowDown, columns as isize),
            (Key::ArrowLeft, -1),
            (Key::ArrowRight, 1),
        ] {
            if ctx.input(|i| i.key_pressed(key)) {
                self.focus = Some(if self.focus.is_some() {
                    cur.saturating_add_signed(delta).min(ids.len() - 1)
                } else {
                    0
                });
                self.follow_focus = true;
            }
        }
        None
    }
    fn header(&mut self, ui: &mut Ui, h: f32, frame: &eframe::Frame) {
        let w = ui.max_rect().width();
        let cy = h * 0.5;
        let p = ui.painter().clone();
        let bounds = rect(0., 0., w, h);
        titlebar::glass(&p, bounds);
        let (start, end) = titlebar::content(w, cfg!(target_os = "macos"));
        let wide = w >= 1000.;
        let logo = if wide { 37. } else { 34. };
        let left = start + if wide { 145. } else { 47. };
        let Header {
            badge,
            search: sr,
            shot,
            add,
            divider,
            recover,
        } = header_actions(w, left, end, cy);
        let tools = rect(shot.left(), cy - 22., end - shot.left() + 4., 44.);
        if titlebar::window(ui, bounds, &[badge, sr, tools]) {
            ui.ctx().send_viewport_cmd(View::Close);
            ui.ctx().request_repaint();
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        image(
            &p,
            &self.art.logo,
            center(start + logo * 0.5, cy, logo, logo),
        );
        if wide {
            p.text(
                pos2(start + 47., cy - 1.),
                Align2::LEFT_CENTER,
                "Clipline",
                bold(23.),
                rgb(0x192e51),
            );
        }
        if self.desktop_entry(ui, badge) {
            self.switch_mode(ui.ctx(), !self.store.data.immersive);
        }
        let focused = ui.memory(|m| m.has_focus(Id::new("search")));
        let t = hover(ui.ctx(), Id::new("search-focus"), focused);
        let sw = sr.width();
        let hit = ui
            .interact(sr, Id::new("search-outer"), Sense::click())
            .on_hover_cursor(CursorIcon::Text);
        let hot = hover(
            ui.ctx(),
            hit.id.with("hover"),
            hit.hovered() || ui.rect_contains_pointer(sr),
        );
        if hit.clicked() {
            ui.memory_mut(|m| m.request_focus(Id::new("search")));
        }
        p.rect_filled(sr.expand(t * 3.), 15, BLUE.gamma_multiply(t * 0.1));
        p.rect_filled(sr, 12, mix(rgb(0xf3f6fa), WHITE, t.max(0.55 * hot)));
        p.rect_stroke(
            sr,
            12,
            Stroke::new(1_f32, mix(EDGE, BLUE, t.max(0.15 * hot))),
            StrokeKind::Inside,
        );
        icon(
            &p,
            "search",
            sr.left_center() + vec2(21., 0.),
            18.,
            mix(DIM, BLUE, t),
        );
        let edit = ui.place(
            rect(sr.left() + 38., cy - 10., sw - 74., 24.),
            TextEdit::singleline(&mut self.query)
                .id("search".into())
                .frame(false)
                .margin(Margin::ZERO)
                .font(font(15.))
                .hint_text(
                    RichText::new(if sw < 145. {
                        "搜索"
                    } else if sw < 210. {
                        "搜索…"
                    } else {
                        "搜索剪贴内容…"
                    })
                    .color(rgb(0x8795a8)),
                )
                .desired_width(sw),
        );
        if edit.changed() {
            self.reset();
        }
        if !self.query.is_empty() {
            if tool(
                ui,
                center(sr.right() - 21., cy, 28., 28.),
                "x",
                "清空搜索",
                false,
            ) {
                self.query.clear();
                self.reset();
            }
        } else if t < 1.
            && sw > 235.
            && let Some(binding) = self.store.data.shortcuts[Shortcut::Search]
            && let hint = binding.label()
            && let width = p.layout_no_wrap(hint.clone(), font(12.), DIM).size().x + 12.
            && width + 174. < sw
        {
            let mut p = p.clone();
            p.multiply_opacity(1. - t);
            let key = center(sr.right() - 9. - width * 0.5, cy, width, 23.);
            p.rect_filled(key, 5, white(216));
            p.rect_stroke(key, 5, Stroke::new(1_f32, EDGE), StrokeKind::Inside);
            centered(&p, key.center(), &hint, 12., DIM);
        }
        if tool(
            ui,
            center(end - 15., cy, 36., 36.),
            "settings",
            "设置",
            false,
        ) {
            self.tools.dialog = Some(Dialog::Settings);
        }
        if tool(
            ui,
            center(end - 61., cy, 36., 36.),
            "pin",
            "主窗口置顶",
            self.store.data.on_top,
        ) {
            self.on_top(ui.ctx());
        }
        let reset = area(
            ui,
            "recover-desktop",
            recover,
            "复位桌宠、参考图、网页贴和便利贴",
        );
        let t = hover(ui.ctx(), reset.id.with("hot"), reset.hovered());
        let ink = mix(SUB, BLUE, t);
        p.rect_filled(recover, 10, FAINT.gamma_multiply(t));
        let mut rotor = Rotation {
            origin: recover.center(),
            angle: if motion::enabled(ui.ctx()) {
                -0.64 * t
            } else {
                0.
            },
        };
        if recover.width() > 40. {
            rotor.origin.x -= 18.;
            centered(&p, recover.center() + vec2(12., 0.), "复位", 14., ink);
        }
        rotor.icon(&p, "rotate-ccw", 19. + t, ink);
        if reset.clicked() {
            self.recover_desktop(ui.ctx(), frame, false);
        }
        p.vline(divider, cy - 11.0..=cy + 11., Stroke::new(1_f32, EDGE));
        if button_with_hint(
            ui,
            add,
            "plus",
            "添加",
            WHITE,
            &self.shortcut_hint(Shortcut::New, "新建便签"),
        ) {
            self.write(None);
        }
        if button_with_hint(
            ui,
            shot,
            "scan",
            "截图",
            BLUE,
            &self.shortcut_hint(Shortcut::Capture, "截图"),
        ) {
            self.capture(ui.ctx(), frame);
        }
    }
    fn filters(&mut self, ui: &Ui, side: f32, cy: f32) {
        use Kind::*;
        let p = ui.painter();
        let w = ui.max_rect().width();
        let compact = w < 1024.;
        let gap = if compact { 1. } else { 5. };
        let width = if compact { 74. } else { 87. };
        let tabs = [
            (Tab::All, "layout-grid", "全部"),
            (Tab::Kind(Text), "type", "文本"),
            (Tab::Kind(Image), "image", "图片"),
            (Tab::Kind(Shot), "scan", "截图"),
            (Tab::Kind(Link), "link", "链接"),
            (Tab::Kind(File), "file-text", "文件"),
            (Tab::Stars, "star", "收藏"),
        ];
        let tab_rect = |i: f32| {
            rect(
                side + i * (width + gap) + 12. * (i - 5.).clamp(0., 1.),
                cy - 18.,
                width,
                36.,
            )
        };
        let ctx = ui.ctx();
        let rule = tab_rect(6.).left() - 6.;
        p.vline(
            rule,
            cy - 10.0..=cy + 10.,
            Stroke::new(1_f32, rgb(0xadcde3)),
        );
        for (idx, (tab, _, _)) in tabs.iter().enumerate() {
            let r = tab_rect(idx as f32);
            let res = area(ui, ("tab", idx), r, "");
            if res.clicked() && self.tab != *tab {
                self.tab = *tab;
                self.reset();
            }
            let t = hover(ctx, res.id.with("hover"), res.hovered());
            if t > 0. {
                p.rect_filled(r, 18, white((t * 138.) as u8));
            }
        }
        let selected = tabs.iter().position(|t| t.0 == self.tab).unwrap_or(0);
        let cursor = glide(ctx, Id::new("active-filter"), selected as f32, 0.255);
        let active = tab_rect(cursor);
        p.add(
            Shadow {
                offset: [0, 3],
                blur: 12,
                spread: 0,
                color: BLUE.gamma_multiply(0.22),
            }
            .as_shape(active, 18),
        );
        p.rect_filled(active, 18, BLUE);
        p.rect_stroke(
            active.shrink(0.5),
            18,
            Stroke::new(1_f32, white(43)),
            StrokeKind::Inside,
        );
        // Clip the light label at the moving capsule so contrast stays high
        // even while the indicator passes over the intermediate filters.
        let on_blue = p.with_clip_rect(active.shrink2(vec2(3., 0.)));
        for (idx, (_, ic, text)) in tabs.iter().enumerate() {
            let r = tab_rect(idx as f32);
            let draw = |p: &Painter, col| {
                icon(p, ic, r.center() - vec2(19., 0.), 17.5, col);
                centered(p, r.center() + vec2(12., 0.), text, 15., col);
            };
            if !active.contains_rect(r.shrink(5.)) {
                draw(p, rgb(0x384d63));
            }
            if active.intersects(r) {
                draw(&on_blue, WHITE);
            }
        }
        let group = center(w - side - 41., cy, 82., 38.);
        p.rect_filled(group, 12, white(155));
        p.rect_stroke(
            group,
            12,
            Stroke::new(1_f32, white(146)),
            StrokeKind::Inside,
        );
        let list = motion::fade(ctx, Id::new("view-slide"), self.store.data.list, 0.182);
        let thumb = center(group.left() + 22. + 38. * list, cy, 37., 32.);
        shadow(p, thumb, 9);
        p.rect_filled(thumb, 9, WHITE);
        for (i, (name, tip)) in [("layout-grid", "晾衣绳视图"), ("list", "列表视图")]
            .into_iter()
            .enumerate()
        {
            let r = center(group.left() + 22. + 38. * i as f32, cy, 37., 32.);
            let res = area(ui, ("view", i), r, tip);
            let t = hover(ctx, res.id.with("hot"), res.hovered());
            let active = if i == 1 { list } else { 1. - list };
            icon(
                p,
                name,
                r.center(),
                18.,
                mix(SUB, BLUE, active.max(t * 0.6)),
            );
            if res.clicked() && self.store.data.list != (i == 1) {
                self.change(|s| s.list = i == 1);
                self.reset();
            }
        }
        let sort = self.store.data.sort.min(2) as usize;
        let sr = center(group.left() - 79., cy, 132., 37.);
        let res = area(ui, "sort", sr, "");
        let popup = Popup::menu(&res).width(140.).gap(6.);
        let t = hover(ctx, res.id.with("hot"), res.hovered() || popup.is_open());
        p.rect_filled(sr, 11, white((173. + t * 75.) as u8));
        p.rect_stroke(sr, 11, Stroke::new(1_f32, white(147)), StrokeKind::Inside);
        icon(
            p,
            "arrow-down-wide-narrow",
            sr.left_center() + vec2(20., 0.),
            18.,
            SUB,
        );
        centered(p, sr.center() + vec2(3., 0.), SORT[sort], 14., INK);
        let flip = hover(ctx, res.id.with("open"), popup.is_open());
        let c = sr.right_center() - vec2(18., 0.);
        let v = 1.9 * (1. - flip * 2.);
        p.add(Shape::line(
            vec![c - vec2(4.3, v), c + vec2(0., v), c + vec2(4.3, -v)],
            Stroke::new(1.6_f32, mix(SUB, BLUE, t)),
        ));
        popup.show(|ui| {
            for (idx, t) in SORT.iter().enumerate() {
                if ui.selectable_label(idx == sort, *t).clicked() {
                    self.change(|s| s.sort = idx as u8);
                    self.reset();
                    ui.close();
                }
            }
        });
    }
    fn empty(&mut self, ui: &Ui, r: Rect, visible: Rect) {
        let p = ui.painter();
        let c = visible.center() - vec2(0., 40.);
        self.ropes.paint(
            p,
            &self.art,
            SlotKey::Empty,
            r,
            self.store.data.rope_scale(),
        );
        let search = !self.query.trim().is_empty();
        let text = if search {
            "没有匹配的内容"
        } else if self.tab == Tab::Stars {
            "暂时没有收藏"
        } else {
            "这里还没有内容"
        };
        let hint = if search {
            "试试更短的关键词"
        } else if self.tab == Tab::Stars {
            "点卡片上的星标，把常用内容留在这里"
        } else {
            "复制文字或图片，或把图片拖到这里"
        };
        p.circle_filled(c, 40., white(195));
        icon(p, if search { "search" } else { "inbox" }, c, 35., BLUE);
        centered(p, c + vec2(0., 74.), text, 21., INK);
        centered(p, c + vec2(0., 108.), hint, 15., SUB);
        let all = !search && self.tab == Tab::All;
        if button(
            ui,
            center(c.x, c.y + 161., 125., 40.),
            if all { "plus" } else { "" },
            if all { "添加内容" } else { "查看全部" },
            BLUE,
        ) {
            if all {
                self.write(None)
            } else {
                self.show_latest()
            }
        }
    }
    fn footer(&mut self, ui: &Ui, side: f32, y: f32, n: usize) {
        let p = ui.painter();
        let on = self.store.data.monitoring;
        let w = ui.max_rect().width();
        let r = center(side + 71., y, 146., 31.);
        let res = area(ui, "monitor", r, if on { "暂停监听" } else { "恢复监听" });
        let t = hover(ui.ctx(), res.id.with("hot"), res.hovered());
        let active = motion::fade(ui.ctx(), res.id.with("active"), on, 0.18);
        p.rect_filled(r, 10, white((t * 190.) as u8));
        let led = pos2(side + 8., y);
        let light = mix(GOLD, rgb(0x20b986), active);
        p.circle_filled(led, 7. + 2. * t, light.gamma_multiply(0.13));
        p.circle_filled(led, 4.3, light);
        label(
            p,
            pos2(side + 22., y),
            if on {
                "剪贴板监听中"
            } else {
                "已暂停监听"
            },
            13.5,
            SUB,
        );
        icon(
            p,
            if on { "pause" } else { "play" },
            pos2(side + 119., y),
            14.,
            SUB,
        );
        p.vline(
            side + 144.,
            y - 7.0..=y + 7.,
            Stroke::new(1_f32, rgb(0xb4c6d8)),
        );
        label(p, pos2(side + 161., y), &format!("共 {n} 条"), 13.5, SUB);
        if res.clicked() {
            self.monitor()
        }
        let mut x = w - side - launch::reserve(self.store.data.list);
        for (action, fixed, text) in [
            (Some(Shortcut::Capture), "", "截图"),
            (Some(Shortcut::Show), "", "唤起"),
            (Some(Shortcut::Summon), "", "唤起绳子"),
            (None, "Enter", "复制"),
            (None, "Space", "预览"),
        ] {
            let label_text;
            let key = if let Some(action) = action {
                let Some(binding) = self.store.data.shortcuts[action] else {
                    continue;
                };
                if !self.platform.shortcut_active(action) {
                    continue;
                }
                label_text = binding.label();
                label_text.as_str()
            } else {
                fixed
            };
            let tw = p.layout_no_wrap(key.into(), font(11.8), SUB).size().x + 13.;
            let text_w = p.layout_no_wrap(text.into(), font(13.), SUB).size().x + 2.;
            if x - (tw + 7. + text_w) < side + 260. {
                continue;
            }
            x -= text_w;
            label(p, pos2(x, y), text, 13., SUB);
            x -= tw + 7.;
            let keycap = rect(x, y - 10., tw, 21.);
            p.rect_filled(keycap, 5, white(180));
            p.rect_stroke(
                keycap,
                5,
                Stroke::new(1_f32, rgb(0xcbdce9)),
                StrokeKind::Inside,
            );
            centered(p, keycap.center(), key, 11.8, SUB);
            x -= 20.;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_keeps_the_search_and_capture_hit_boxes_clear() {
        for w in (850..=1920).chain([3840]).map(|w| w as f32) {
            for mac in [true, false] {
                let (start, end) = titlebar::content(w, mac);
                let left = start + if w >= 1000. { 145. } else { 47. };
                let Header {
                    badge: entry,
                    search,
                    shot,
                    add,
                    divider,
                    recover,
                } = header_actions(w, left, end, 32.5);
                assert!(shot.right() + 8. <= add.left());
                assert!(add.right() < divider && divider < recover.left());
                assert!(recover.right() + 5. <= end - 79.);
                assert!(entry.width() >= 187.99);
                assert!(search.width() >= 109.);
                assert!(entry.right() + 14.9 <= search.left());
                assert!(search.right() + 14.9 <= shot.left());
            }
        }
    }

    #[test]
    fn text_filter_includes_stickies_and_search_spans_their_tasks() {
        let mut data = Library::default();
        let id = data.create_sticky();
        let item = data.get_mut(id).unwrap();
        item.text = "周五".into();
        item.star = true;
        data.stickies.get_mut(&id).unwrap().tasks = vec![
            history::Task {
                done: true,
                text: "寄出 PDF".into(),
            },
            history::Task {
                done: false,
                text: "开会".into(),
            },
        ];
        let card = data.find(id).unwrap();
        assert!(matches_filter(
            &data,
            card,
            Tab::Kind(Kind::Text),
            "周五 pdf 开会"
        ));
        assert!(matches_filter(&data, card, Tab::Stars, "收藏 寄出"));
        assert!(!matches_filter(&data, card, Tab::Kind(Kind::Link), ""));
        assert!(!matches_filter(&data, card, Tab::All, "周五 周六"));
    }

    #[test]
    fn reflow_keeps_the_requested_paper_size_and_gap() {
        for width in (850..=1920).chain([3840]).map(|w| w as f32) {
            let side = ((width - 1500.) * 0.5).max(0.044 * width);
            for height in [439., 655., 888.] {
                let visible = rect(0., 0., width, height);
                let base = Grid::new(visible, side, 1.);
                let mut previous = usize::MAX;
                for percent in (70..=140).step_by(5) {
                    let scale = percent as f32 / 100.;
                    let g = Grid::new(visible, side, scale);
                    assert_eq!(g.card, base.card * scale);
                    assert_eq!(g.rope_height, base.rope_height * scale);
                    assert!(g.columns <= previous && g.columns > 0);
                    previous = g.columns;
                    assert!(g.pitch > g.card.x + 10.);
                    let span = g.pitch * (g.columns - 1) as f32 + g.card.x;
                    assert!(span <= width - 2. * sweep::end_margin(scale) + 0.001);
                    assert!(g.row_h > g.rope_height + g.card.y + 20.);
                }
            }
        }
    }
}
