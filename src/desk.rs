//! The desktop strip reuses the main GL surface and its existing textures.
//! The transparent window owns its own inline dialogs and annotation sheet.
use super::*;
use crate::{
    card::Tile,
    motion::{self, Key as SlotKey, Slot},
    platform::desktop::{self, HitTest},
};
use egui::*;
mod carry;
mod companion;
mod delivery;
pub(crate) use companion::rounded_hits;
pub(crate) use companion::welcome_icon;
mod idle;
mod incoming;
mod layers;
mod life;
mod lift;
mod metrics;
mod perch;
mod play;
mod relay;
mod screens;
pub(crate) mod string;
mod summon;
pub(crate) mod tug;

pub(super) const HEIGHT: f32 = 306.;
// Time from release at the animal, through the airborne arc, to the peg.
const GRASP: f32 = 0.33;
const THROW: f32 = 0.66;
const PICKER_SPACE: f32 = crate::quota::Quotas::SCHEDULE_HEIGHT + 26.;
const LAND: f32 = 1.40;
fn landing_delay(index: usize) -> f32 {
    index.min(6) as f32 * 0.08
}
const SETTLED: f32 = LAND + 0.85;
pub(super) const GUTTER: f32 = 202.;
struct Window {
    scale: f32,
    origin: Pos2,
    size: Vec2,
    maximized: bool,
    fullscreen: bool,
}

pub(super) struct Parcel {
    pub ids: Vec<u64>,
    pub start: f64,
    pub origin: Pos2,
    pub skipped: usize,
    flair: incoming::Flair,
}
impl Parcel {
    fn last_landing(&self) -> f32 {
        LAND + landing_delay(self.ids.len().saturating_sub(1))
    }
    fn ready_at(&self) -> f64 {
        self.start + f64::from(self.last_landing()) + 0.10
    }
    fn age(&self, clock: f64) -> f32 {
        (clock - self.start) as f32
    }
}
#[derive(Default)]
pub(super) struct Desk {
    pub(crate) screens: screens::Screens,
    pet_work: Option<Rect>,
    saved: Option<Window>,
    level: Option<WindowLevel>,
    refresh_level: bool,
    realign_at: Option<f64>,
    pub(super) editing: bool,
    layout_until: f64,
    watch: platform::approach::Watch,
    idle: idle::Idle,
    life: life::Life,
    visits: perch::Visits,
    line: string::Line,
    tug: tug::Tug,
    paper: Vec<card::Paper>,
    player: pet::Player,
    toolbar: companion::Toolbar,
    reminder: Option<companion::reminder::Reminder>,
    pet_press: Option<(Pos2, PointerButton)>,
    hit: HitTest,
    separate: bool,
    pet_window: Option<desktop::Companion>,
    pet_hover: bool,
    relay: relay::Relay,
    pet_height: f32,
    dock_height: f32,
    stage: motion::Stage,
    page: usize,
    folded: bool,
    summon: summon::Summon,
    #[cfg(any(target_os = "macos", test))]
    revealing_desktop: bool,
    pub(super) picker: bool,
    perch_options: bool,
    system_options: bool,
    media_options: bool,
    pub(super) playback: crate::media::Playback,
    pub(super) wellness: crate::wellness::Wellness,
    media_space: bool,
    devices: crate::storage::Layout,
    system_arc: bool,
    number_rows: bool,
    // The desktop and library can both have their system panel open.
    // Only the surface that started a gesture may end it.
    metric_preview: Option<(bool, u8)>,
    sampler: metrics::Sampler,
    usage: metrics::Sample,
    last_scroll: f64,
    parcel: Option<Parcel>,
    handoff: delivery::Handoff,
    incoming: incoming::Queue,
    picker_active: summon::Summon,
    greeting: Option<f64>,
    pat: Option<f64>,
    play: Option<f64>,
    aim: bool,
    destination: Option<Pos2>,
    grab: Option<lift::Lift>,
    crossing: Option<lift::Crossing>,
    pending_perch: Option<(f32, carry::Pose, Vec2)>,
    surface_height: f32,
    area: Option<Rect>,
    check_at: f64,
}

// Some X11 managers ignore ABOVE until BELOW has been removed.
fn set_level(ctx: &Context, level: WindowLevel) {
    #[cfg(target_os = "linux")]
    if level != WindowLevel::Normal {
        ctx.send_viewport_cmd(View::WindowLevel(WindowLevel::Normal));
    }
    ctx.send_viewport_cmd(View::WindowLevel(level));
}

impl Desk {
    // The library can evict off-page thumbnails while the companion still
    // needs them for a delivery in a different viewport.
    pub(super) fn flying_preview(&self, id: u64) -> bool {
        self.parcel
            .as_ref()
            .is_some_and(|p| p.ids.iter().take(delivery::PREVIEWS).any(|&key| key == id))
    }

    // Keep a single actor from the first decoded frame to the last peg.
    // Changes made in the library take effect as soon as the batch is down.
    fn delivering_kind(&self, now: f64) -> Option<u8> {
        self.parcel
            .as_ref()
            .filter(|p| now < p.ready_at())
            .map(|p| p.flair.kind)
            .or_else(|| self.incoming.offer().map(|o| o.flair.kind))
    }

    pub(super) fn reserve_devices(&mut self, layout: crate::storage::Layout) {
        if self.devices != layout {
            self.devices = layout;
            self.check_at = 0.;
        }
    }
    fn metric_opacity(&self, data: &Library) -> u8 {
        self.metric_preview
            .map_or(data.metric_opacity, |(_, value)| value)
            .clamp(15, 100)
    }

    pub(super) fn start_sweep(&mut self, now: f64) {
        self.stage.sweep(now, 0.);
    }

    pub(super) fn reveal_latest(&mut self) {
        self.idle.wake();
        self.page = 0;
        self.folded = false;
        self.picker = false;
    }

    fn pet_center(&self, normalized: Option<[f32; 2]>) -> Pos2 {
        let size = self
            .pet_work
            .or(self.area)
            .map_or(vec2(1340., HEIGHT), |r| r.size());
        self.home(size, normalized)
    }

    // The work area still governs the line and popovers. Only the pet can
    // travel behind the Dock. Accessory rows never change a saved anchor.
    fn pet_space(&self, work: Vec2) -> Vec2 {
        work + vec2(0., self.dock_height)
    }

    fn pet_area(&self, ctx: &Context) -> Rect {
        let work = self.pet_work_rect(ctx);
        Rect::from_min_size(work.min, self.pet_space(work.size()))
    }

    fn home(&self, work: Vec2, saved: Option<[f32; 2]>) -> Pos2 {
        match saved {
            Some(point) => position(self.pet_space(work), point),
            None => self.allow_room(work, work.to_pos2()),
        }
    }
    fn allow_room(&self, size: Vec2, p: Pos2) -> Pos2 {
        let side = if self.system_arc {
            161_f32
        } else if self.number_rows {
            125.
        } else {
            108.
        };
        let top = companion::headroom(self.system_arc);
        let bottom = self.bottom_margin();
        let margin = side.max(self.devices.edge).min(size.x / 2.);
        pos2(
            p.x.clamp(margin, size.x - margin),
            p.y.clamp(top.min(size.y - bottom), size.y - bottom),
        )
    }
    fn bottom_margin(&self) -> f32 {
        let base = if self.number_rows { 172. } else { 126. };
        base + self.devices.extra + if self.media_space { 52. } else { 0. }
    }
    fn fit(&mut self, ctx: &Context, frame: &eframe::Frame, pet: Option<[f32; 2]>) {
        let displays = &self.screens;
        let surface = |i| {
            displays
                .native
                .get(i)
                .map(|s: &desktop::Display| s.in_context(ctx).for_surface(ctx))
        };
        let work = surface(displays.line)
            .map(|s| s.work)
            .unwrap_or_else(|| desktop::work_area(frame, ctx));
        let pet_monitor = surface(displays.pet);
        let pet_work = pet_monitor.as_ref().map_or(work, |s| s.work);
        self.pet_work = Some(pet_work);
        #[cfg(target_os = "macos")]
        {
            self.dock_height = pet_monitor.map_or_else(
                || desktop::dock_height(frame, ctx),
                |s| (s.full.bottom() - s.work.bottom()).max(0.),
            );
        }
        let extent = self.pet_space(pet_work.size()).y;
        let height =
            if self.editing || self.grab.is_some() || self.aim || self.destination.is_some() {
                extent - 1.
            } else {
                let home = self.home(pet_work.size(), pet);
                (self.life.travel_bottom(home) + self.bottom_margin().max(142.))
                    .max(if self.picker { PICKER_SPACE } else { 0. })
                    .ceil()
                    .max(if self.visits.falling() {
                        perch::floor(extent, home.y) + 148.
                    } else if self.visits.extended() {
                        HEIGHT * self.line.scale() + 169.
                    } else {
                        HEIGHT * self.line.scale()
                    })
                    .min(extent - 1.)
            };
        // The extra viewport follows the same work-area origin. The line
        // needs no full-height buffer just because the pet moved downstairs.
        self.pet_height = height;
        let height = if self.screens.split() && self.editing {
            work.height() - 1.
        } else if self.separate && !self.editing {
            let extra = if self.visits.extended() || self.tug.held() {
                169.
            } else {
                0.
            };
            (HEIGHT * self.line.scale() + extra).min(work.height() - 1.)
        } else {
            height
        };
        if self.area != Some(work) || self.surface_height != height {
            ctx.send_viewport_cmd(View::InnerSize(vec2(work.width(), height)));
            let origin = displays
                .native
                .get(displays.line)
                .map_or(work.min, |s| s.work.min / desktop::scale(ctx));
            ctx.send_viewport_cmd(View::OuterPosition(origin));
            self.area = Some(work);
            self.surface_height = height;
            ctx.request_repaint();
        }
        self.check_at = ctx.input(|i| i.time) + 4.;
    }
    pub(super) fn sync(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        data: &Library,
        editing: bool,
    ) {
        let active = data.immersive;
        self.sync_screens(ctx, data);
        if let Some((x, pose, speed)) = self.pending_perch.take()
            && active
            && self.rope_reachable(data)
            && let Some(work) = self.area
        {
            self.visits.place(
                ctx.input(|i| i.time),
                work.width(),
                x,
                pose.at,
                pose.angle,
                speed,
                data.pet.min(3),
            );
        }
        let numbers = active
            && data.quota_numbers
            && data
                .pet_quotas
                .iter()
                .zip(data.quota_visible)
                .any(|(on, rows)| *on && rows.contains(&true));
        // Reserve one row when the user opts into both indicators. The pet
        // stays anchored while tracks change or playback is paused.
        let media_space = active
            && data.media_enabled
            && (data.pet_quotas.contains(&true) || self.devices.count > 0);
        if self.number_rows != numbers || self.media_space != media_space {
            self.number_rows = numbers;
            self.media_space = media_space;
            self.check_at = 0.;
        }
        if !active || !self.picker || !self.system_options {
            self.media_options = false;
        }
        let arc = active && data.sample_metrics().contains(&true);
        if self.system_arc != arc {
            self.system_arc = arc;
            self.check_at = 0.;
            if !arc {
                self.sampler = metrics::Sampler::default();
                self.usage = metrics::Sample::default();
            }
        }
        if !active || editing {
            self.reminder = None;
        }
        let pet = data.pet_position;
        let raise = self
            .summon
            .sync(active, data.desktop_on_top, ctx.input(|i| i.focused));
        #[cfg(target_os = "macos")]
        if active && (raise || self.saved.is_none()) {
            // A minimized library can become the root desktop. On an explicit
            // summon also restore an existing companion and re-apply geometry.
            ctx.send_viewport_cmd(View::Minimized(false));
            if raise {
                desktop::wake_desktop();
                ctx.send_viewport_cmd(View::Visible(true));
                self.refresh_level = true;
                self.surface_height = 0.;
                self.check_at = 0.;
            }
        }
        #[cfg(any(target_os = "macos", test))]
        if !self.summon.active() {
            self.revealing_desktop = false;
        }
        let separate = self.companion_level(data).is_some();
        if self.separate != separate {
            self.separate = separate;
            self.check_at = 0.;
            self.unmount_pet();
        }
        if active && self.picker && self.pet_height < PICKER_SPACE {
            self.check_at = 0.;
        }
        if active && self.line.scale() != data.rope_scale() {
            self.idle.wake();
            self.line.set_scale(data.rope_scale());
            self.check_at = 0.;
            self.paper.clear();
        }
        let level = workspace::level(data, active, editing || self.summon.active());
        if active && self.editing != editing {
            self.editing = editing;
            self.layout_until = ctx.input(|i| i.time) + 0.3;
            self.check_at = 0.;
            self.picker = false;
            self.grab = None;
            self.aim = false;
            ctx.stop_dragging();
        }
        if active && self.saved.is_none() {
            let scale = desktop::scale(ctx);
            let prev = ctx.input(|i| {
                let v = i.viewport();
                Window {
                    scale,
                    origin: v
                        .outer_rect
                        .or(v.inner_rect)
                        .map(|r| r.min)
                        .unwrap_or(pos2(24., 60.)),
                    size: v
                        .inner_rect
                        .map(|r| r.size())
                        .unwrap_or(i.screen_rect().size()),
                    maximized: v.maximized.unwrap_or(false),
                    fullscreen: v.fullscreen.unwrap_or(false),
                }
            });
            if prev.fullscreen {
                ctx.send_viewport_cmd(View::Fullscreen(false));
            }
            if prev.maximized {
                ctx.send_viewport_cmd(View::Maximized(false));
            }
            self.saved = Some(prev);
            // Some WMs apply the first position using the *old* frame insets.
            // Reconcile once after leaving maximized or full-screen mode.
            self.realign_at = Some(ctx.input(|i| i.time) + 0.16);
            ctx.request_repaint_after(Duration::from_millis(165));
            ctx.send_viewport_cmd(View::MinInnerSize(Vec2::ZERO));
            ctx.send_viewport_cmd(View::Resizable(false));

            self.fit(ctx, frame, pet);
            self.stage = motion::Stage::default();
            self.greeting = Some(ctx.input(|i| i.time));
            ctx.request_repaint();
        } else if !active && let Some(prev) = self.saved.take() {
            self.realign_at = None;
            self.hit.reset(frame, ctx);
            self.relay.close_panels();
            self.picker = false;
            self.parcel = None;
            self.area = None;
            self.pet_work = None;
            self.watch = Default::default();
            self.idle = Default::default();
            self.life = life::Life::default();
            self.visits = perch::Visits::default();
            self.line = string::Line::default();
            self.tug = tug::Tug::default();
            self.paper.clear();
            self.player = pet::Player::default();
            self.toolbar = companion::Toolbar::default();
            self.pet_press = None;
            self.grab = None;
            self.aim = false;
            self.destination = None;
            self.pat = None;
            self.play = None;
            if self.level.take() == Some(WindowLevel::AlwaysOnBottom) {
                desktop::background(frame, false);
            }
            self.editing = false;
            set_level(ctx, level);
            ctx.send_viewport_cmd(View::Resizable(true));
            ctx.send_viewport_cmd(View::MinInnerSize(vec2(850., 600.)));
            ctx.send_viewport_cmd(View::InnerSize(prev.size));
            ctx.send_viewport_cmd(View::OuterPosition(
                prev.origin * (prev.scale / desktop::scale(ctx)),
            ));
            if prev.maximized {
                ctx.send_viewport_cmd(View::Maximized(true));
            }
            if prev.fullscreen {
                ctx.send_viewport_cmd(View::Fullscreen(true));
            }
            ctx.request_repaint();
            ctx.send_viewport_cmd(View::Focus);
        } else if active && ctx.input(|i| i.time) >= self.check_at {
            self.fit(ctx, frame, pet);
        }
        if let Some(at) = self.realign_at {
            let now = ctx.input(|i| i.time);
            if now >= at {
                self.realign_at = None;
                // Xfwm may create its frame after the first XShape update.
                // Reapply once after mapping, even if reduced motion kept
                // the silhouette unchanged. Keep the existing mask in place.
                #[cfg(target_os = "linux")]
                {
                    self.hit = HitTest::default();
                }
                if let Some(work) = self.area
                    && let Some(rect) = ctx.input(|i| i.viewport().inner_rect)
                {
                    let origin = self
                        .screens
                        .native
                        .get(self.screens.line)
                        .map_or(work.min, |s| s.work.min / desktop::scale(ctx));
                    let size = vec2(work.width(), self.surface_height);
                    if rect.min.distance(origin) > 1. {
                        ctx.send_viewport_cmd(View::OuterPosition(origin));
                    }
                    if (rect.size() - size).length() > 1.5 {
                        ctx.send_viewport_cmd(View::InnerSize(size));
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(at - now));
            }
        }
        if active && (self.refresh_level || self.level != Some(level)) {
            self.refresh_level = false;
            let behind = level == WindowLevel::AlwaysOnBottom;
            if behind || self.level == Some(WindowLevel::AlwaysOnBottom) {
                desktop::background(frame, behind);
            }
            set_level(ctx, level);
            if editing && !raise {
                ctx.send_viewport_cmd(View::Focus);
            }
            self.level = Some(level);
        }
        if raise {
            self.idle.wake();
            // Lowering the bottom-window guard above must precede activation.
            ctx.send_viewport_cmd(View::Focus);
            ctx.request_repaint();
        }
    }

    pub(super) fn reset_position(&mut self, now: f64) {
        self.grab = None;
        self.pet_press = None;
        self.toolbar = companion::Toolbar::default();
        self.visits = perch::Visits::default();
        self.life.rest(self.pet_center(None), now);
        self.aim = false;
        self.play = None;
        self.destination = None;
        self.check_at = 0.;
        // Re-apply the line frame too, e.g. after unplugging a display.
        self.surface_height = 0.;
        self.greeting = Some(now);
    }

    pub(super) fn work_rect(&self, ctx: &Context) -> Rect {
        self.area.unwrap_or_else(|| ctx.screen_rect())
    }
}

impl App {
    // A dialog can be closed from the keyboard or by the window manager in
    // the middle of a drag. Discard an unfinished gesture on that surface.
    pub(super) fn trim_previews(&mut self, library_open: bool) {
        let dialog = self.tools.dialog.as_ref().filter(|_| library_open);
        if !matches!(dialog, Some(Dialog::PetSettings(7))) {
            self.store.data.rope_preview = None;
            self.store.data.rail_opacity_preview = None;
        }
        let desk = &mut self.desk;
        if !self.store.data.immersive && !matches!(dialog, Some(Dialog::PetSettings(3))) {
            desk.sampler = metrics::Sampler::default();
            desk.usage = metrics::Sample::default();
        }
        if let Some((desktop, _)) = desk.metric_preview {
            let visible = if desktop {
                self.store.data.immersive
                    && desk.picker
                    && desk.system_options
                    && !desk.media_options
            } else {
                matches!(dialog, Some(Dialog::PetSettings(3)))
            };
            if !visible {
                desk.metric_preview = None;
            }
        }
    }

    pub(super) fn switch_mode(&mut self, ctx: &Context, active: bool) {
        if self.editing_desktop() && !active {
            self.error("请先完成桌面上的编辑");
            return;
        }
        if self.store.data.immersive != active && self.change(|s| s.immersive = active) {
            self.desk.reveal_latest();
            #[cfg(target_os = "macos")]
            if active {
                // Explicit entry only. Restoring an existing session on
                // startup must not take focus away from another app.
                self.desk.reveal_desktop();
            }
            self.tools.toast = None;
            ctx.memory_mut(|m| m.surrender_focus(Id::new("search")));
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    pub(super) fn desktop_surface(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let data = &self.store.data;
        self.desk.usage = self.desk.sampler.sample(ctx, data.sample_metrics());
        self.quotas.tick(
            ctx,
            data.pet_quotas,
            data.quota_minutes,
            data.public_resets,
            data.quota_alerts,
        );
        let editing = self.desk.editing;
        if !editing
            && self
                .store
                .data
                .shortcuts
                .consume(ctx, crate::shortcuts::Action::New)
        {
            self.write(None);
            ctx.request_repaint();
        }
        let mut hits = CentralPanel::default()
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                if editing && !self.tools.previewing() {
                    ui.disable();
                    ui.set_opacity(1.);
                }
                self.desktop(ui, frame)
            })
            .inner;
        if editing {
            self.tools.bounds = None;
            let panel_scale = if self.tools.card.is_some() && self.tools.editor.is_none() {
                self.card_panel_scale()
            } else {
                1.
            };
            // Wait for the native strip to grow before placing the sheet.
            if ctx.screen_rect().height() + 2. < self.desk.surface_height
                && self.clock < self.desk.layout_until
            {
                ctx.request_repaint_after(Duration::from_millis(24));
            } else if self.tools.editor.is_some() {
                self.tools.bounds = Some(
                    self.tools
                        .annotation_bounds(ctx.screen_rect(), self.card_panel_scale()),
                );
                self.annotate(ctx);
            } else {
                self.dialogs(ctx);
            }
            if !matches!(self.tools.dialog, Some(Dialog::Detail(_))) {
                self.tools.preview = None;
            }
            if let Some(bounds) = self.tools.bounds {
                if desktop::clips_drawing() {
                    hits.push(bounds.expand(23. * panel_scale));
                } else {
                    rounded_hits(&mut hits, bounds, 18. * panel_scale, ctx.pixels_per_point());
                }
            }
        }
        if !self.tools.busy() {
            self.tools.card = None;
        }
        if let Some(rect) = self.notify(ctx, !editing) {
            hits.push(rect);
        }
        self.desk.hit.update(frame, ctx, &hits);
        self.desk.draw_crossing(ctx, self.store.data.pet.min(3));
    }

    fn desktop(&mut self, ui: &mut Ui, frame: &eframe::Frame) -> Vec<Rect> {
        let ctx = ui.ctx().clone();
        let w = ui.max_rect().width();
        let pet_pos = self.desk.pet_center(self.store.data.pet_position);
        let (hovering, dropped) = desktop::incoming(&ctx);
        let pointer = if hovering || !dropped.is_empty() {
            desktop::pointer(frame, &ctx).or_else(|| ctx.input(|i| i.pointer.hover_pos()))
        } else {
            ctx.input(|i| i.pointer.hover_pos())
        };
        self.surface_input(
            &ctx,
            dropped,
            pointer,
            pet_pos,
            !self.desk.separate,
            hovering,
        );
        let hovering = (hovering && !self.desk.screens.split()) || self.desk.pet_hover;
        let mut hits = vec![];
        let mut op = None;
        let mut targets = Vec::new();
        let fold = motion::fade(&ctx, Id::new("fold-strip"), self.desk.folded, 0.29);
        let animate = motion::enabled(&ctx) && !self.store.data.pet_still;
        let age = self
            .desk
            .parcel
            .as_ref()
            .filter(|_| animate)
            .map(|v| v.age(self.clock))
            .unwrap_or(f32::INFINITY);
        let scale = self.desk.line.scale();
        let layout = Layout::scaled(w, scale);
        let total = self
            .store
            .data
            .items
            .iter()
            .filter(|item| !self.stickies.is_open(item.id))
            .count();
        let pages = total.div_ceil(layout.count).max(1);
        if !self.desk.editing
            && !self.desk.picker
            && !self.desk.folded
            && !self.desk.tug.held()
            && self.desk.grab.is_none()
            && pages > 1
            && age >= LAND
        {
            let (delta, right, left) = ctx.input(|i| {
                (
                    i.raw_scroll_delta.y + i.raw_scroll_delta.x,
                    i.key_pressed(Key::ArrowRight),
                    i.key_pressed(Key::ArrowLeft),
                )
            });
            if right || left || delta.abs() > 1. && self.clock - self.desk.last_scroll > 0.27 {
                self.desk.last_scroll = self.clock;
                if right || !left && delta < 0. {
                    self.desk.page += 1;
                } else {
                    self.desk.page = self.desk.page.saturating_sub(1);
                }
            }
        }
        self.desk.page = self.desk.page.min(pages - 1);
        let items = &self.store.data.items;
        // Give the pet time to hug its parcel before the previous row
        // slides aside. No file bytes are needed to hold this pose.
        let waiting = self
            .desk
            .parcel
            .as_ref()
            .filter(|_| animate && age < THROW - 0.04);
        let ids: Vec<_> = items
            .iter()
            .filter(|item| !self.stickies.is_open(item.id))
            .filter(|item| waiting.is_none_or(|parcel| !parcel.ids.contains(&item.id)))
            .skip(self.desk.page * layout.count)
            .take(layout.count)
            .map(|e| e.id)
            .collect();
        let slots: Vec<_> = ids
            .iter()
            .enumerate()
            .map(|(idx, &id)| layout.slot(idx, id))
            .collect();

        let entering = waiting.is_some();
        let content = items
            .iter()
            .find(|item| !self.stickies.is_open(item.id))
            .map(|item| (item.id, item.created));
        let lift = -fold * 265. * scale;
        let line = self.desk.line.rect(w).translate(vec2(0., lift));
        let desk = &mut self.desk;

        let available = !desk.editing
            && !desk.picker
            && !desk.folded
            && fold == 0.
            && !desk.aim
            && desk.grab.is_none()
            && !self.outgoing.active()
            && !hovering
            && age >= LAND;
        if desk.tug.held() {
            desk.tug.native_cursor(desktop::pointer(frame, &ctx));
        }
        desk.tug
            .input(ui, line, &mut desk.line, available, 145., |pt| {
                (!desk.separate
                    && (desk.relay.contains(pt)
                        || desk.player.body.contains(pt)
                        || desk.toolbar.contains(pt)
                        || desk
                            .reminder
                            .as_ref()
                            .is_some_and(|r| r.bounds.contains(pt))))
                    || desk.paper.iter().any(|face| face.covers(pt))
                    || self.sweep.desktop_hit.is_some_and(|r| r.contains(pt))
            });
        desk.paper.clear();
        if available && !desk.separate && !desk.tug.held() {
            desk.catch(&ctx, self.clock);
        }
        let pet_pos = self.rope_pet(&ctx, frame, pet_pos, hovering, &slots, w);
        // At 100% there is no need to arm a timer or watch for approaches.
        let fade_on_idle = self.store.data.desktop_on_top
            && !self.desk.folded
            && self.store.data.rail_opacity() < 1.;
        let previewing_opacity = self.store.data.rail_opacity_preview.is_some();
        let rail_opacity =
            (1. - fold) * self.desk.idle.opacity(&ctx, fade_on_idle, &self.store.data);
        if fold < 1. {
            let mut rail = ui.new_child(UiBuilder::new().id_salt("rail").max_rect(ui.max_rect()));
            let over_pet = !self.desk.separate
                && (self.desk.pet_press.is_some()
                    || pointer.is_some_and(|pt| self.desk.pet_hit(pt)));
            if self.desk.picker
                || self.desk.tug.held()
                || self.desk.folded
                || self.desk.grab.is_some()
                || self.desk.aim
                || over_pet
            {
                rail.disable();
            }
            rail.set_opacity(rail_opacity);
            self.desk
                .line
                .paint(rail.painter(), &self.art.rope, line, &mut hits);
            hits.extend(self.desk.tug.paint(rail.painter(), line, &self.desk.line));
            if animate
                && age < SETTLED
                && let Some(parcel) = &self.desk.parcel
            {
                for (index, &id) in parcel
                    .ids
                    .iter()
                    .take(delivery::PREVIEWS.min(layout.count))
                    .enumerate()
                {
                    let slot = if entering {
                        layout.slot(index, id)
                    } else if let Some(slot) = slots.iter().find(|v| v.key == SlotKey::Card(id, 0))
                    {
                        *slot
                    } else {
                        continue;
                    };
                    let shift = self.desk.line.shift(slot.rect.center().x) + vec2(0., lift);
                    targets.push(delivery::Target {
                        index,
                        id,
                        rect: slot.rect.translate(shift),
                        angle: slot.landing(0.51).angle + self.desk.line.angle(id),
                        cover: false,
                    });
                }
            }
            let visuals = self.desk.stage.arrange(
                &ctx,
                &ids,
                false,
                vec2(w, HEIGHT * scale),
                &slots,
                line.height() * 3.31,
            );
            let mut cards = (scale != 1.).then(|| scaled_layer(&mut rail, "desktop-cards", scale));
            let to_screen = emath::TSTransform::from_scaling(scale);
            for v in visuals {
                let SlotKey::Card(id, _) = v.slot.key else {
                    continue;
                };
                let Some(item) = self
                    .store
                    .data
                    .find(id)
                    .or_else(|| self.store.swept_item(id))
                else {
                    continue;
                };
                let mut pose = v.pose;
                if animate
                    && !v.leaving
                    && let Some(parcel) = &self.desk.parcel
                    && let Some(index) = parcel.ids.iter().position(|&key| key == id)
                {
                    let elapsed = age - LAND - landing_delay(index);
                    if index < delivery::PREVIEWS {
                        // A separate companion swaps before the root. Put
                        // matching paper under its final frame, so the peg
                        // never closes on an empty slot between presents.
                        let overlap = if self.desk.separate {
                            delivery::HANDOFF
                        } else {
                            0.
                        };
                        if elapsed < -overlap {
                            continue;
                        }
                        if self.desk.separate
                            && let Some(target) = targets.iter_mut().find(|t| t.id == id)
                        {
                            target.cover = self.desk.handoff.cover(
                                index,
                                parcel.start,
                                ctx.cumulative_frame_nr(),
                            );
                        }
                        if elapsed < 0.20 {
                            pose = v.slot.landing(0.51);
                            let open = 1. - motion::ease_out(elapsed / 0.145);
                            pose.peg_lift = 10. * open;
                            pose.peg_angle -= 0.24 * open;
                        }
                    } else if elapsed < 0.51 {
                        pose = v.slot.landing(elapsed);
                    }
                }
                let x = pose.rect.center().x;
                let theta = self.desk.line.angle(id);
                pose.angle += theta;
                pose.peg_angle += theta * 0.45;
                let r = pose
                    .rect
                    .translate(vec2(0., lift) + self.desk.line.shift(x));
                let opacity = pose.opacity;
                if opacity <= 0.001 {
                    continue;
                }
                let local = to_screen.inverse() * r;
                let mut tile = cards
                    .as_mut()
                    .unwrap_or(&mut rail)
                    .new_child(UiBuilder::new().id_salt(v.slot.key).max_rect(local));
                if v.leaving || opacity < 0.3 {
                    tile.disable();
                }
                // The opaque paper, backing, shadow and photo all overlap.
                // Account for those layers when dimming a pinned line so the
                // photograph stays as see-through as the surrounding cards.
                let layers = if item.kind.image() { 2.45 } else { 1.05 };
                let alpha = if fade_on_idle || previewing_opacity {
                    rail_opacity / (1. + layers * (1. - rail_opacity))
                } else {
                    rail_opacity
                };
                tile.set_opacity(opacity * alpha);
                // Include the bottom corners of the rotated paper, also on
                // Windows where the input region doubles as a clipping mask.
                let swing = -pose.angle.sin() * r.height();
                let dy = 0.5 * r.width() * theta.sin().abs();
                hits.push(Rect::from_min_max(
                    r.min - vec2(14. * scale + (-swing).max(0.), 35. * scale),
                    r.max
                        + vec2(
                            14. * scale + swing.max(0.),
                            dy + scale * (18. + 50. * self.outgoing.pull(id).max(0.)),
                        ),
                ));
                if item.kind.image()
                    && !self.thumbs.contains_key(&id)
                    && let Ok(img) = self.store.image(id, true)
                {
                    self.thumbs.insert(id, texture(&ctx, "desktop-thumb", &img));
                }
                let t = Tile {
                    entry: item,
                    sticky: self
                        .store
                        .data
                        .stickies
                        .get(&id)
                        .or_else(|| self.store.swept_sticky(id)),
                    photo: self.thumbs.get(&id),
                    art: &self.art,
                    r: local,
                    pose,
                    selected: !v.leaving && self.tools.selected == Some(id),
                    pull: self.outgoing.pull(id),
                    copied_at: self
                        .copied
                        .filter(|(key, _)| *key == id)
                        .map(|(_, time)| time),
                };
                let action = t.hang(&tile, &mut self.desk.paper);
                if !v.leaving
                    && !self.desk.picker
                    && (!self.desk.editing || self.tools.previewing())
                    && !self.desk.tug.held()
                    && self.desk.grab.is_none()
                {
                    let anchor = self.desk.paper.last().map_or(r, card::Paper::bounds);
                    self.tools.paper(id, anchor, action);
                    if action.is_some() {
                        op = action;
                    }
                }
            }
            if self.thumbs.len() > 12 {
                self.thumbs.retain(|id, _| {
                    ids.contains(id)
                        || targets.iter().any(|t| t.id == *id)
                        || self.store.swept_item(*id).is_some()
                });
            }
            self.thumbs.retain(|id, _| {
                self.store.data.find(*id).is_some() || self.store.swept_item(*id).is_some()
            });
            if pages > 1 && !self.desk.editing {
                let bx = (w - GUTTER) * 0.5;
                let bar = center(
                    bx + self.desk.line.shift(bx).x,
                    272. * scale
                        + lift
                        + self.desk.line.offset(bx).max(0.)
                        + (1. - scale).max(0.) * 20.,
                    134.,
                    32.,
                );
                hits.push(bar.expand(8.));
                let p = rail.painter();
                shadow(p, bar, 16);
                p.rect_filled(bar, 16, white(241));
                centered(
                    p,
                    bar.center(),
                    &format!("{}  /  {}", self.desk.page + 1, pages),
                    13.,
                    INK,
                );
                for (n, sign) in [("chevron-left", -1.), ("chevron-right", 1.)] {
                    let c = bar.center() + vec2(sign * 48., 0.);
                    let res = area(
                        &rail,
                        ("page", n),
                        Rect::from_center_size(c, vec2(34., 30.)),
                        "",
                    );
                    let hot = motion::hover(&ctx, res.id.with("hot"), res.hovered());
                    p.circle_filled(c, 13., FAINT.gamma_multiply(hot));
                    icon(p, n, c, 16., motion::mix(SUB, BLUE, hot));
                    if res.clicked() && age >= LAND {
                        self.desk.page =
                            (self.desk.page + if sign < 0. { pages - 1 } else { 1 }) % pages;
                        ctx.request_repaint();
                    }
                }
            }
            let x = sweep::anchor_x(w, scale);
            let anchor = self.desk.line.point(w, x) + vec2(0., lift);
            let control = scaled_layer(&mut rail, "desktop-sweep", 1.);
            self.sweep.desktop_hit = self.sweep_control(
                &control,
                anchor,
                scale,
                available && !over_pet && !self.desk.tug.held(),
            );
            if let Some(hit) = self.sweep.desktop_hit {
                hits.push(hit);
            }
        } else {
            self.sweep.desktop_hit = None;
            self.desk.stage = motion::Stage::default();
        }
        // Only the line, paper and page controls have been painted so far.
        // The companion, its menu, quota bubbles and notices remain independent.
        let work = self.desk.work_rect(&ctx);
        let near = self.desk.watch.track_line(
            &ctx,
            work,
            if fade_on_idle { &hits } else { &[] },
            animate && self.desk.grab.is_none(),
        );
        if let Some(op) = op {
            self.operate(op);
            ctx.request_repaint();
        }
        if let Some(level) = self.desk.companion_level(&self.store.data) {
            self.pet_surface(&ctx, frame, level, pet_pos, hovering, &targets);
            if level == WindowLevel::AlwaysOnBottom
                && !self.desk.editing
                && !self.desk.screens.split()
            {
                self.desk.toolbar.yield_buttons(&mut hits, &ctx);
            }
        } else {
            if self.desk.pet_window_open() {
                self.desk.unmount_pet();
            }
            // Keep the companion above the scaled paper without scaling the pet.
            let mut pet_layer = (scale != 1.).then(|| scaled_layer(ui, "desktop-pet", 1.));
            self.companion(
                pet_layer.as_mut().unwrap_or(ui),
                frame,
                pet_pos,
                hovering,
                &targets,
                &mut hits,
            );
        }
        if self.desk.tug.held() {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        }
        let busy = near
            || self.store.swept() > 0
            || hovering
            || self.tools.busy()
            || self.outgoing.active()
            || self.desk.using_line(&ctx);
        self.desk
            .idle
            .update(&ctx, fade_on_idle, busy, content, self.desk.page);
        hits
    }
}

// Bound only the resting body. The user may let indicators cross the edge.
const PET_EDGE: Vec2 = vec2(60., 66.);
fn travel(size: Vec2) -> Vec2 {
    (size - 2. * PET_EDGE).max(Vec2::splat(1.))
}
fn position(size: Vec2, normalized: [f32; 2]) -> Pos2 {
    PET_EDGE.to_pos2() + Vec2::from(normalized).clamp(Vec2::ZERO, Vec2::splat(1.)) * travel(size)
}
fn normalize(size: Vec2, at: Pos2) -> [f32; 2] {
    ((at - PET_EDGE.to_pos2()) / travel(size))
        .clamp(Vec2::ZERO, Vec2::splat(1.))
        .into()
}
struct Layout {
    width: f32,
    count: usize,
    pitch: f32,
    card_width: f32,
    scale: f32,
}
impl Layout {
    #[cfg(test)]
    fn new(width: f32) -> Self {
        Self::scaled(width, 1.)
    }

    fn scaled(width: f32, scale: f32) -> Self {
        let available = (width - GUTTER - 18.).max(100.);
        let base = (available / 238.).round().clamp(1., 12.);
        let card_width = ((available / base - 34.).clamp(165., 241.) * scale).min(available - 16.);
        let count = ((base / scale)
            .round()
            .min((available / (card_width + 12. * scale)).floor()) as usize)
            .max(1);
        Self {
            width,
            count,
            pitch: available / count as f32,
            card_width,
            scale,
        }
    }
    fn slot(&self, index: usize, id: u64) -> Slot {
        let x = 18. + self.pitch * (0.5 + index as f32);
        let y = (7. + string::Line::y(self.width, x)) * self.scale;
        let w = self.card_width;
        Slot {
            key: SlotKey::Card(id, 0),
            index,
            rect: rect(x - w / 2., y, w, 184. * self.scale),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pet_defaults_to_the_bottom_right_until_a_position_is_saved() {
        for size in [vec2(850., 600.), vec2(1440., 900.), vec2(3840., 2160.)] {
            let desk = Desk {
                area: Some(Rect::from_min_size(pos2(-1440., 24.), size)),
                ..Default::default()
            };
            assert_eq!(desk.pet_center(None), size.to_pos2() - vec2(108., 126.));
            assert_eq!(
                desk.pet_center(Some([1., 0.])),
                pos2(size.x - PET_EDGE.x, PET_EDGE.y)
            );
        }
    }

    #[test]
    fn manual_placement_ignores_dock_and_optional_accessories() {
        let work = vec2(1440., 820.);
        let mut desk = Desk {
            area: Some(Rect::from_min_size(pos2(-1440., 24.), work)),
            dock_height: 80.,
            system_arc: true,
            number_rows: true,
            media_space: true,
            ..Default::default()
        };
        desk.devices.extra = 91.;
        let saved = normalize(desk.pet_space(work), pos2(1500., 900.));
        let at = pos2(1380., 834.);
        assert!(desk.pet_center(None).y <= work.y - 315.);
        assert_eq!(desk.pet_center(Some(saved)), at);
        assert_eq!(perch::floor(900., at.y), at.y);
        desk.number_rows = false;
        desk.devices.extra = 0.;
        desk.media_space = false;
        desk.system_arc = false;
        assert_eq!(desk.pet_center(Some(saved)), at);
        assert_eq!(desk.pet_center(None), pos2(1332., 694.));
    }

    #[test]
    fn drag_anchors_remain_visible_across_resolutions() {
        for size in [vec2(1440., 900.), vec2(850., 600.), vec2(3840., 2160.)] {
            for point in [pos2(-500., -200.), pos2(9999., 9999.), pos2(520., 335.)] {
                let p = position(size, normalize(size, point));
                assert!(p.x >= PET_EDGE.x && p.x <= size.x - PET_EDGE.x);
                assert!(p.y >= PET_EDGE.y && p.y <= size.y - PET_EDGE.y);
                assert!(p.distance(position(size, normalize(size, p))) < 0.01);
            }
            assert_eq!(position(size, [1., 1.]), size.to_pos2() - PET_EDGE);
        }
    }
    #[test]
    fn resized_desktop_keeps_pegs_on_the_cord_without_covering_the_pet() {
        let mut line = string::Line::default();
        for w in [800., 1024., 1340., 1440., 1920., 3840.] {
            let normal = Layout::new(w).slot(0, 0).rect.size();
            for percent in (70..=140).step_by(5) {
                let scale = percent as f32 / 100.;
                line.set_scale(scale);
                let layout = Layout::scaled(w, scale);
                let mut right = 0.;
                for i in 0..layout.count {
                    let r = layout.slot(i, i as u64).rect;
                    assert!(r.left() > right && r.right() < w - GUTTER);
                    assert!((r.size() - normal * scale).length() < 0.001);
                    assert!((r.top() - 7. * scale - line.anchor(w, r.center().x)).abs() < 0.001);
                    assert!(r.bottom() < 272. * scale - 15.);
                    right = r.right();
                }
            }
        }
    }
    #[test]
    fn cards_clear_paging_controls_and_the_pet_at_desktop_sizes() {
        for width in [
            800., 850., 1024., 1280., 1340., 1440., 1536., 1920., 3440., 5120.,
        ] {
            let layout = Layout::new(width);
            let mut previous = 0.;
            for i in 0..layout.count {
                let slot = layout.slot(i, i as u64);
                let r = slot.rect;
                assert!(r.left() > previous && r.right() < width - 200.);
                assert!(r.top() > 32. && r.bottom() < 249.);
                assert_eq!(slot.landing(-0.2).opacity, 0.);
                let landed = slot.landing(0.55);
                assert_eq!(landed.rect, r);
                assert_eq!(landed.peg_lift, 0.);
                assert_eq!(landed.opacity, 1.);
                previous = r.right();
            }
        }
    }
}
