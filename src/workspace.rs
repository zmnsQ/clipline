//! One event loop, renderer, clipboard worker and library. Each surface keeps
//! its own modal state so opening the library never takes over a desktop draft.
use super::*;
use egui::{Id, Rect, ViewportBuilder, ViewportId, WindowLevel, vec2};

pub(crate) const LIBRARY_TITLE: &str = "Clipline 晾剪 · 主窗口";

pub(super) struct Tools {
    pub desktop: bool,
    pub selected: Option<u64>,
    pub dialog: Option<Dialog>,
    pub folder: Option<dialogs::FolderView>,
    pub preview: Option<(u64, egui::TextureHandle)>,
    pub editor: Option<editor::Editor>,
    pub editor_kind: Kind,
    pub toast: Option<notice::Toast>,
    pub bounds: Option<Rect>,
    // Source paper in viewport points. Each surface keeps its own geometry.
    pub card: Option<(u64, Rect)>,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            desktop: false,
            selected: None,
            dialog: None,
            folder: None,
            preview: None,
            editor: None,
            editor_kind: Kind::Shot,
            toast: None,
            bounds: None,
            card: None,
        }
    }
}

impl Tools {
    pub fn copy_source(&self, item: Option<u64>, button: Option<Id>) -> platform::CopySource {
        platform::CopySource {
            item,
            desktop: self.desktop,
            button,
            origin: if button.is_none() {
                self.origin()
            } else {
                None
            },
        }
    }

    pub fn origin(&self) -> Option<Rect> {
        self.card.map(|(_, rect)| rect)
    }

    pub fn previewing(&self) -> bool {
        self.card.is_some() && matches!(self.dialog, Some(Dialog::Detail(_) | Dialog::CardMenu(_)))
    }

    pub fn paper(&mut self, id: u64, bounds: Rect, action: Option<Operation>) {
        if !bounds.is_positive() {
            return;
        }
        let opening = matches!(action,
            Some(Operation::EditText(key) | Operation::Detail(key) | Operation::Menu(key) | Operation::Delete(key) | Operation::Mark(key,_)) if key == id);
        // When the cursor leaves the paper for its controls the paper settles
        // by a few points. Keep that small change from flipping a panel to the
        // other side of the screen under the cursor. Still follow scrolling.
        let moved = self.previewing()
            && self.card.is_some_and(|(key, old)| {
                key == id
                    && (old.min.distance(bounds.min) > 16. || old.max.distance(bounds.max) > 16.)
            });
        if opening || moved {
            self.card = Some((id, bounds));
        }
    }

    pub fn annotation_bounds(&self, work: Rect, scale: f32) -> Rect {
        self.origin().map_or_else(
            || editor_bounds(work),
            |card| dialogs::Placement::editor(work, card, scale),
        )
    }

    pub fn busy(&self) -> bool {
        self.dialog.is_some() || self.editor.is_some()
    }
}

#[derive(Default)]
pub(super) struct Windows {
    desktop: Tools,
    library: bool,
    focus: bool,
    search: bool,
    bounds: Option<Rect>,
    bounds_scale: f32,
    recover_library: Option<Rect>,
    #[cfg(windows)]
    corners: platform::desktop::LibraryCorners,
    mounted: bool,
    pub(super) capture: Option<bool>,
    shot_on_desktop: bool,
    pending_export: Option<RgbaImage>,
    #[cfg(target_os = "macos")]
    quitting: bool,
    #[cfg(target_os = "macos")]
    hidden: bool,
    #[cfg(target_os = "macos")]
    retry_focus: Option<f64>,
}

impl Windows {
    fn present_library(&self) -> bool {
        self.library && (self.mounted || self.focus || !self.desktop.busy())
    }
}

pub(super) fn level(data: &Library, desktop: bool, editing: bool) -> WindowLevel {
    if desktop {
        if data.desktop_on_top {
            WindowLevel::AlwaysOnTop
        } else if editing {
            WindowLevel::Normal
        } else {
            WindowLevel::AlwaysOnBottom
        }
    } else if data.on_top {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::Normal
    }
}

pub(super) fn editor_bounds(work: Rect) -> Rect {
    let size = (work.size() - vec2(52., 56.))
        .min(vec2(1040., 702.))
        .max(vec2(1., 1.));
    let offset = ((work.height() - size.y) * 0.5 - 28.).clamp(0., 108.);
    Rect::from_center_size(work.center() + vec2(0., offset), size)
}

/// Only used on explicit recovery. Try the preferred location and then the
/// sides and corners, so a recovered pin won't hide a note's drag handle.
pub(super) fn recovery_slot(work: Rect, preferred: Rect, occupied: &mut Vec<Rect>) -> Rect {
    let mut best = preferred;
    let mut overlap = f32::INFINITY;
    let margin = egui::Vec2::splat(14.);
    let lo = (work.min + margin).min((work.max - preferred.size()).max(work.min));
    let hi = (work.max - margin - preferred.size()).max(lo);
    for y in [preferred.top(), lo.y, hi.y] {
        for x in [preferred.left(), hi.x, lo.x] {
            let r = Rect::from_min_size(egui::pos2(x, y), preferred.size());
            let covered: f32 = occupied
                .iter()
                .map(|other| other.expand(10.).intersect(r))
                .filter(|area| area.is_positive())
                .map(|area| area.area())
                .sum();
            if covered < overlap {
                best = r;
                overlap = covered;
            }
        }
    }
    occupied.push(best);
    best
}

impl App {
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn system_menu(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        action: platform::Action,
    ) {
        use platform::Action::*;
        match action {
            Show => self.open_library(ctx, false),
            Recover => {
                // The tray remains reachable even if the library itself is lost.
                self.open_library(ctx, false);
                self.recover_desktop(ctx, frame, true);
            }
            Summon => {
                self.summon_here(ctx);
                // The system menu is also the recovery route when neither
                // desktop surface is reachable. Leave an open editor alone.
                #[cfg(target_os = "macos")]
                if self.store.data.immersive && self.selection.is_none() && !self.editing_desktop()
                {
                    self.desk.reveal_desktop();
                }
            }
            Capture => self.capture(ctx, frame),
            Monitor => self.monitor(),
            Desktop => {
                if self.selection.is_none() && self.windows.capture.is_none() {
                    self.switch_mode(ctx, !self.store.data.immersive);
                }
            }
            PinLibrary => {
                // The root is the line in desktop mode. Its library's builder
                // picks up this change even when it is currently closed.
                if self.store.data.immersive {
                    self.change(|s| s.on_top = !s.on_top);
                } else {
                    self.on_top(ctx);
                }
            }
            Quit => {
                #[cfg(target_os = "macos")]
                {
                    self.windows.quitting = true;
                }
                ctx.send_viewport_cmd(View::Close);
            }
        }
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    pub(super) fn recover_desktop(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        from_tray: bool,
    ) {
        let index = self.desk.screens.cursor(ctx).unwrap_or(0);
        let chosen = self.desk.screens.native.get(index);
        let work = chosen
            .map(|s| s.in_context(ctx).for_surface(ctx).work)
            .unwrap_or_else(|| platform::desktop::work_area(frame, ctx));
        let pet_display = chosen.filter(|d| !d.primary).map(|s| s.id.clone());
        self.desk.screens.summon_to(index);
        if from_tray {
            self.windows.recover_library = Some(work);
        }
        let mut occupied = self.pins.recenter(ctx, work);
        self.web.recenter(work, &mut occupied);
        self.stickies.recenter(work, &mut occupied);
        if self.change(|s| {
            s.pet_position = None;
            s.pet_display = pet_display;
        }) {
            self.desk.reset_position(self.clock);
            self.message("桌面内容已复位");
        }
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    pub(super) fn card_panel_scale(&self) -> f32 {
        if self.tools.desktop || !self.store.data.list {
            self.store.data.rope_scale().min(1.)
        } else {
            1.
        }
    }

    pub(super) fn editing_desktop(&self) -> bool {
        if self.tools.desktop {
            self.tools.busy()
        } else {
            self.windows.desktop.busy()
        }
    }

    pub(super) fn open_library(&mut self, ctx: &Context, search: bool) {
        if self.store.data.immersive {
            self.windows.library = true;
        }
        self.windows.search = search;
        self.windows.focus = true;
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    pub(super) fn capture(&mut self, ctx: &Context, _frame: &eframe::Frame) {
        let desktop = self.store.data.immersive
            && (self.tools.desktop || ctx.viewport_id() == ViewportId::ROOT);
        let target = if desktop && !self.tools.desktop {
            &self.windows.desktop
        } else {
            &self.tools
        };
        if self.selection.is_some() || self.windows.capture.is_some() || target.busy() {
            self.error("请先完成当前编辑");
            return;
        }
        // Create the selection surface on the root pass regardless of
        // which viewport the user invoked the command from.
        self.windows.capture = Some(desktop);
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn edit_shot(&mut self, editor: editor::Editor) {
        let target = if self.windows.shot_on_desktop {
            &mut self.windows.desktop
        } else {
            self.windows.focus = true;
            &mut self.tools
        };
        target.card = None;
        target.editor = Some(editor);
        target.editor_kind = Kind::Shot;
    }

    fn selecting(&mut self, ctx: &Context) {
        if let Some(desktop) = self.windows.capture.take() {
            self.windows.shot_on_desktop = desktop;
            match platform::Selection::start(ctx) {
                Ok(selection) => self.selection = Some(selection),
                Err(err) => self.error(err),
            }
        }
        let Some(selection) = &mut self.selection else {
            return;
        };
        if let Some(result) = selection.update(ctx) {
            let selection = self.selection.take().unwrap();
            match result {
                platform::Capture::Cancelled => {}
                platform::Capture::Failed(err) => self.error(err),
                platform::Capture::Image(command, img) => {
                    use editor::quick::Finish;
                    let desktop = self.windows.shot_on_desktop;
                    match command {
                        Finish::Edit => self.edit_shot(selection.into_editor(img)),
                        Finish::Save | Finish::Pin => {
                            if let Some(id) = self.add_image(&img, Kind::Shot, "截图".into()) {
                                if self.store.data.immersive {
                                    self.desk.reveal_latest();
                                    if desktop && command == Finish::Save {
                                        self.summon_line(ctx);
                                    }
                                }
                                if !desktop {
                                    self.show_latest();
                                }
                                if command == Finish::Pin {
                                    self.pins.request(id, desktop);
                                } else {
                                    // Hand the exact annotated pixels to the clipboard worker.
                                    // It suppresses its own write in the history listener.
                                    let surface = if desktop {
                                        &self.windows.desktop
                                    } else {
                                        &self.tools
                                    };
                                    self.platform
                                        .copy_image(img, surface.copy_source(Some(id), None));
                                }
                            } else {
                                self.edit_shot(editor::Editor::new(img, CJK));
                            }
                        }
                        Finish::Copy => {
                            let surface = if desktop {
                                &self.windows.desktop
                            } else {
                                &self.tools
                            };
                            self.platform
                                .copy_image(img, surface.copy_source(None, None));
                        }
                        // Wait until the top-level selection has been removed.
                        // In particular, AppKit's save panel sits below its level.
                        Finish::Export => self.windows.pending_export = Some(img),
                        Finish::Cancel => {}
                    }
                }
            }
            ctx.request_repaint();
        }
    }

    pub(super) fn copy_result(
        &mut self,
        source: platform::CopySource,
        result: Result<(), &'static str>,
    ) {
        if result.is_ok() {
            self.copied = source.item.map(|id| (id, self.clock));
        }
        let tools = if source.desktop && self.store.data.immersive {
            &mut self.windows.desktop
        } else {
            &mut self.tools
        };
        let mut toast = notice::Toast::new(
            result.err().unwrap_or("已复制到剪贴板"),
            self.clock,
            result.is_err(),
        );
        toast.button = source.button;
        if !source.desktop || self.store.data.immersive {
            toast.origin = source.origin;
        }
        tools.toast = Some(toast);
    }

    pub(super) fn busy_for_update(&self) -> bool {
        self.windows.capture.is_some()
            || self.selection.is_some()
            || [&self.tools, &self.windows.desktop]
                .iter()
                .any(|t| t.editor.is_some() || matches!(t.dialog, Some(Dialog::Write { .. })))
    }

    pub(super) fn busy_for_sweep(&self) -> bool {
        self.tools.busy()
            || self.windows.desktop.busy()
            || self.windows.capture.is_some()
            || self.selection.is_some()
    }

    pub(super) fn clear_selection_after_sweep(&mut self) {
        for tools in [&mut self.tools, &mut self.windows.desktop] {
            tools.selected = None;
            tools.card = None;
        }
    }

    pub(super) fn views(&mut self, ctx: &Context, frame: &eframe::Frame) {
        self.tick_sweep(ctx);
        if let Some(img) = self.windows.pending_export.take()
            && !self.export_png(&img)
        {
            self.edit_shot(editor::Editor::new(img, CJK));
        }
        self.refresh_displays(ctx);
        self.native(ctx, frame);
        self.finish_drops(ctx);
        // Worker messages belong on the visible surface even before the
        // library has been opened in this session.
        if self.store.data.immersive && !self.windows.library && self.tools.toast.is_some() {
            self.windows.desktop.toast = self.tools.toast.take().map(|mut toast| {
                toast.origin = None;
                toast
            });
        }
        // Keep all existing surfaces mounted and animating behind the
        // transparent selector. It owns mouse and keyboard input.
        let selecting = self.windows.capture.is_some() || self.selection.is_some();
        self.selecting(ctx);
        let desk = self.store.data.immersive;
        let locked = if desk {
            self.windows.desktop.busy()
        } else {
            self.tools.busy()
        };
        if !selecting
            && !locked
            && self
                .store
                .data
                .shortcuts
                .consume(ctx, shortcuts::Action::Desktop)
        {
            self.switch_mode(ctx, !desk);
        }
        let active = self.store.data.immersive;
        #[cfg(target_os = "macos")]
        {
            // Closing the last library on Mac leaves the Dock and menu bar
            // available. Quit is still an explicit application-level action.
            if !active && !self.windows.quitting && ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(View::CancelClose);
                ctx.send_viewport_cmd(View::Visible(false));
                self.platform.recording(false);
                self.windows.hidden = true;
                self.windows.focus = false;
                self.windows.retry_focus = None;
            }
            if self.windows.hidden && (active || self.windows.focus) {
                self.windows.hidden = false;
                ctx.send_viewport_cmd(View::Visible(true));
            }
        }
        let library_open = !active || self.windows.present_library();
        #[cfg(target_os = "macos")]
        let library_open = library_open && !self.windows.hidden;
        #[cfg(windows)]
        if active && (!library_open || !self.windows.mounted) {
            self.windows.corners = Default::default();
        }
        self.trim_previews(library_open);
        self.desk
            .sync(ctx, frame, &self.store.data, self.windows.desktop.busy());
        if active {
            // On a window manager that activates newly created viewports,
            // keep the library's settings sheet focused through a pin change.
            let keep_settings = self.windows.mounted
                && matches!(
                    self.tools.dialog,
                    Some(Dialog::Settings | Dialog::Rendering | Dialog::PetSettings(_))
                )
                && !self.desk.pet_window_open()
                && self.store.data.pet_on_top != self.store.data.desktop_on_top;
            self.windows.desktop.desktop = true;
            std::mem::swap(&mut self.tools, &mut self.windows.desktop);
            self.outbound(ctx, frame);
            self.desktop_surface(ctx, frame);
            std::mem::swap(&mut self.tools, &mut self.windows.desktop);
            if self.windows.present_library() && self.store.data.immersive {
                if keep_settings {
                    self.windows.focus = true;
                }
                self.library_window(ctx, frame);
            }
        } else {
            self.desk.unmount_pet();
            self.windows.library = false;
            self.windows.mounted = false;
            self.library_surface(ctx, frame);
        }
        if let Err((desktop, err)) = self.pins.show(ctx, frame, &self.store) {
            let target = if desktop {
                &mut self.windows.desktop
            } else {
                &mut self.tools
            };
            target.toast = Some(notice::Toast::new(
                format!("无法打开参考图，{err}"),
                self.clock,
                true,
            ));
            ctx.request_repaint();
        }
        if !self.stickies.is_empty() {
            match self.stickies.show(ctx, frame, &mut self.store) {
                Ok(true) => {
                    self.show_latest();
                    if self.store.data.immersive {
                        self.desk.reveal_latest();
                        self.summon_line(ctx);
                    }
                }
                Ok(false) => {}
                Err(e) => self.error(format!("便利贴保存失败，{e}")),
            }
        }
        ctx.request_repaint_after(Duration::from_secs(30));
    }

    fn library_window(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let id = ViewportId::from_hash_of("clipline-library");
        let work = self
            .windows
            .bounds
            .and_then(|r| self.desk.screens.at(r.center() * self.windows.bounds_scale))
            .and_then(|i| self.desk.screens.native.get(i))
            .map_or_else(
                || self.desk.work_rect(ctx),
                |d| d.in_context(ctx).for_surface(ctx).work,
            );
        let default_size = (work.size() - vec2(104., 256.))
            .min(vec2(1240., 812.))
            .max(vec2(850., 600.));
        let start = self.windows.bounds.unwrap_or_else(|| {
            Rect::from_center_size(
                egui::pos2(work.center().x, work.bottom() - default_size.y * 0.5 - 24.),
                default_size,
            )
        });
        let size = start.size().min(work.size()).max(vec2(850., 600.));
        let origin = start
            .min
            .clamp(work.min, (work.max - size - vec2(0., 34.)).max(work.min));
        let mut window = ViewportBuilder::default()
            .with_title(LIBRARY_TITLE)
            .with_decorations(false)
            .with_titlebar_shown(false)
            .with_transparent(true)
            .with_min_inner_size([850., 600.])
            .with_drag_and_drop(true)
            .with_window_level(level(&self.store.data, false, false));
        if !self.windows.mounted {
            // Apply geometry only on creation; never fight OS resizing or movement.
            self.windows.mounted = true;
            window = window
                .with_inner_size(size)
                .with_position(origin)
                .with_active(self.windows.focus);
        }
        ctx.show_viewport_immediate(id, window, |ctx, _| {
            let (close, bounds) = ctx.input(|i| {
                let v = i.viewport();
                let r = if v.minimized == Some(true) || v.maximized == Some(true) {
                    None
                } else {
                    v.inner_rect
                        .zip(v.outer_rect)
                        .map(|(inner, outer)| Rect::from_min_size(outer.min, inner.size()))
                };
                (v.close_requested(), r)
            });
            if let Some(r) = bounds.filter(|r| r.width() >= 840. && r.height() >= 580.) {
                self.windows.bounds = Some(r);
                self.windows.bounds_scale = platform::desktop::scale(ctx);
            }
            if close {
                // Preserve drafts even when the library is dismissed from the OS.
                self.platform.recording(false);
                self.windows.library = false;
                self.windows.mounted = false;
                self.windows.focus = false;
                ctx.request_repaint_of(ViewportId::ROOT);
                return;
            }
            if !self.tools.busy()
                && self
                    .store
                    .data
                    .shortcuts
                    .consume(ctx, shortcuts::Action::Desktop)
            {
                self.switch_mode(ctx, false);
            }
            self.library_surface(ctx, frame);
        });
    }

    fn library_surface(&mut self, ctx: &Context, frame: &eframe::Frame) {
        #[cfg(windows)]
        self.windows
            .corners
            .update(ctx, frame, board::titlebar::radius(ctx));
        #[cfg(target_os = "macos")]
        if let Some(at) = self.windows.retry_focus {
            if ctx.input(|i| i.focused) {
                self.windows.retry_focus = None;
            } else if self.clock >= at {
                self.windows.retry_focus = None;
                ctx.send_viewport_cmd(View::Focus);
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(at - self.clock));
            }
        }
        if std::mem::take(&mut self.windows.focus) {
            #[cfg(target_os = "macos")]
            if ctx.input(|i| i.viewport().minimized == Some(true)) {
                self.windows.retry_focus = Some(self.clock + 0.3);
                ctx.request_repaint_after(Duration::from_millis(300));
            }
            ctx.send_viewport_cmd(View::Minimized(false));
            ctx.send_viewport_cmd(View::Visible(true));
            ctx.send_viewport_cmd(View::Focus);
            if std::mem::take(&mut self.windows.search) && !self.tools.busy() {
                self.show_latest();
                ctx.memory_mut(|m| m.request_focus(Id::new("search")));
            }
        }
        if let Some(work) = self.windows.recover_library.take()
            && !ctx.input(|i| {
                i.viewport().maximized == Some(true) || i.viewport().fullscreen == Some(true)
            })
        {
            let size = ctx
                .screen_rect()
                .size()
                .min(work.size())
                .max(vec2(850., 600.));
            let target = Rect::from_center_size(work.center(), size);
            ctx.send_viewport_cmd(View::InnerSize(size));
            ctx.send_viewport_cmd(View::OuterPosition(target.min.max(work.min)));
        }
        self.outbound(ctx, frame);
        if self.tools.editor.is_some() {
            self.annotate(ctx);
        } else {
            if self.tools.dialog.is_none() {
                self.import_files(
                    ctx,
                    ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files)),
                );
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| self.board(ui, frame));
            if let Some(transfer) = &mut self.returning
                && (self.tools.busy() || !transfer.paint(ctx))
            {
                self.returning = None;
            }
            self.dialogs(ctx);
            if !matches!(self.tools.dialog, Some(Dialog::Detail(_))) {
                self.tools.preview = None;
            }
        }
        if !matches!(&self.tools.dialog, Some(Dialog::Shortcuts(panel)) if panel.recording()) {
            self.platform.recording(false);
        }
        if !self.tools.busy() {
            self.tools.card = None;
        }
        self.notify(ctx, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_avoids_hiding_notes_behind_pins_and_controls() {
        let work = Rect::from_min_size(egui::pos2(-1440., 26.), vec2(1440., 874.));
        let pin = Rect::from_center_size(work.center(), vec2(438., 274.));
        let mut used = vec![pin];
        let note = Rect::from_center_size(work.center() + vec2(170., 52.), vec2(326., 309.));
        for _ in 0..2 {
            let slot = recovery_slot(work, note, &mut used);
            assert!(work.contains_rect(slot));
            assert!(used[..used.len() - 1].iter().all(|r| !slot.intersects(*r)));
        }
    }

    #[test]
    fn capture_keeps_an_open_library_visible_without_opening_a_closed_one() {
        let mut windows = Windows::default();
        assert!(!windows.present_library());
        windows.capture = Some(true);
        assert!(!windows.present_library());
        windows.library = true;
        assert!(windows.present_library());
        windows.capture = None;
        windows.desktop.dialog = Some(Dialog::Detail(1));
        assert!(!windows.present_library());
        windows.focus = true;
        assert!(windows.present_library());
        windows.focus = false;
        windows.mounted = true;
        assert!(windows.present_library());
        windows.mounted = false;
        windows.desktop.dialog = None;
        assert!(windows.present_library());
    }

    #[test]
    fn moving_from_a_paper_to_its_controls_keeps_the_panel_in_place() {
        let mut tools = Tools::default();
        let card = Rect::from_min_size(egui::pos2(512., 130.), vec2(294., 258.));
        tools.paper(1, card, Some(Operation::Detail(1)));
        tools.dialog = Some(Dialog::Detail(1));
        tools.paper(1, card.translate(vec2(2., 8.)), None);
        tools.paper(2, card.translate(vec2(315., 0.)), None);
        assert_eq!(tools.origin(), Some(card));
        let scrolled = card.translate(vec2(0., -48.));
        tools.paper(1, scrolled, None);
        assert_eq!(tools.origin(), Some(scrolled));
    }

    #[test]
    fn desktop_pin_never_follows_the_library_pin() {
        let mut data = Library::default();
        for pin in [true, false] {
            data.on_top = pin;
            assert_eq!(level(&data, true, false), WindowLevel::AlwaysOnBottom);
            assert_eq!(level(&data, true, true), WindowLevel::Normal);
            data.desktop_on_top = true;
            assert_eq!(level(&data, true, false), WindowLevel::AlwaysOnTop);
            assert_eq!(level(&data, false, false) == WindowLevel::AlwaysOnTop, pin);
            data.desktop_on_top = false;
        }
    }
    #[test]
    fn desktop_editor_leaves_room_for_shadow_and_controls() {
        for size in [vec2(800., 540.), vec2(1280., 720.), vec2(1920., 1080.)] {
            let screen = Rect::from_min_size(egui::Pos2::ZERO, size);
            let sheet = editor_bounds(screen);
            assert!(sheet.width() >= 680. && sheet.height() >= 380.);
            assert!(screen.contains_rect(sheet.expand(20.)));
        }
    }
}
