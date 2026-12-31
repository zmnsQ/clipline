//! One simulation with a second native surface only while the pet and
//! line have different stacking levels or live on different monitors.
use super::*;

pub(super) fn pet_level(data: &Library, summoned: bool, picker: bool) -> Option<WindowLevel> {
    if data.immersive && picker && !data.pet_on_top {
        // While the picker is open, paint over the cards when the line
        // itself is pinned. A separate normal window would sit underneath.
        return (!data.desktop_on_top).then_some(WindowLevel::Normal);
    }
    if !data.immersive || (!summoned && data.pet_on_top == data.desktop_on_top) {
        return None;
    }
    Some(if data.pet_on_top {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::AlwaysOnBottom
    })
}

impl Desk {
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn reveal_desktop(&mut self) {
        self.revealing_desktop = true;
        self.summon = summon::Summon::Requested;
    }

    pub(super) fn companion_level(&self, data: &Library) -> Option<WindowLevel> {
        if data.immersive && self.screens.split() {
            return Some(if data.pet_on_top {
                WindowLevel::AlwaysOnTop
            } else if self.picker {
                WindowLevel::Normal
            } else {
                WindowLevel::AlwaysOnBottom
            });
        }
        let line_only = self.summon.active();
        #[cfg(any(target_os = "macos", test))]
        let line_only = line_only && !self.revealing_desktop;
        // On manual entry, keep two unpinned surfaces together at normal
        // level until the first focus loss. Different pins still win.
        pet_level(data, line_only, self.picker)
    }

    pub(crate) fn pet_window_open(&self) -> bool {
        self.pet_window.is_some()
    }

    pub(crate) fn unmount_pet(&mut self) {
        self.pet_window = None;
        self.pet_hover = false;
        self.picker_active = summon::Summon::Idle;
    }
}

impl App {
    pub(super) fn surface_input(
        &mut self,
        ctx: &Context,
        dropped: Vec<DroppedFile>,
        pointer: Option<Pos2>,
        pet_pos: Pos2,
        pet_owner: bool,
        hovering: bool,
    ) {
        #[cfg(target_os = "macos")]
        let pointer = {
            let key = desktop::release_id(ctx.viewport_id());
            ctx.data_mut(|d| d.remove_temp::<Pos2>(key)).or(pointer)
        };
        if pet_owner && self.relay_input(ctx, &dropped, pointer, hovering) {
            return;
        }
        if !self.desk.editing && !dropped.is_empty() {
            let origin = pointer
                .filter(|v| ctx.screen_rect().contains(*v))
                .unwrap_or(pet_pos);
            // The snapshot may be a normalized PNG from TIFF/HEIC or a
            // temporary screenshot. Keep normal imports byte-first.
            #[cfg(target_os = "macos")]
            let dropped = dropped
                .into_iter()
                .map(|mut file| {
                    if file.bytes.is_some() {
                        file.path = None;
                    }
                    file
                })
                .collect();
            self.receive_drop(ctx, dropped, origin);
        }
        // An unpinned picker may switch from the pet window to a pinned
        // line. Ignore the old owner's focus loss during that handoff.
        if pet_owner {
            let opening = &mut self.desk.picker_active;
            if !self.desk.picker || self.store.data.pet_on_top {
                *opening = summon::Summon::Idle;
            } else {
                if !opening.active() {
                    *opening = summon::Summon::Requested;
                }
                if opening.sync(true, false, ctx.input(|i| i.focused)) {
                    ctx.send_viewport_cmd(View::Focus);
                    ctx.request_repaint();
                } else if !opening.active() {
                    self.desk.picker = false;
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
            }
        } else if self.desk.picker && ctx.input(|i| i.pointer.any_pressed()) {
            self.desk.picker = false;
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        if pet_owner
            && self.desk.grab.is_some()
            && ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, Event::WindowFocused(false)))
            })
            // A window manager may briefly focus the transparent preview.
            // Keep the original grab while the physical button is held.
            && !(self.desk.screens.native.len()>1 && desktop::window_drag(ctx).is_some_and(|(_,down)|down))
        {
            self.desk.grab = None;
            self.desk.check_at = 0.;
            ctx.stop_dragging();
            ctx.request_repaint();
        }
        if !self.desk.editing && ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.desk.picker
                && ((self.quotas.panel && self.quotas.dismiss_frequency(ctx))
                    || (self.toolbox.storage_page && self.storage.cancel()))
            {
                return;
            }
            if self.desk.tug.held()
                || self.desk.grab.take().is_some()
                || std::mem::take(&mut self.desk.aim)
            {
                self.desk.destination = None;
                ctx.stop_dragging();
                self.desk.check_at = 0.;
            } else if self.desk.picker {
                self.desk.picker = false;
            } else if self.desk.summon.active() {
                self.desk.summon = summon::Summon::Idle;
                ctx.request_repaint_of(ViewportId::ROOT);
            } else {
                self.switch_mode(ctx, false);
            }
        }
    }

    pub(super) fn pet_surface(
        &mut self,
        root: &Context,
        frame: &eframe::Frame,
        level: WindowLevel,
        pet: Pos2,
        hovering: bool,
        target: &[delivery::Target],
    ) {
        let work = self.desk.pet_work_rect(root);
        let split = self.desk.screens.split();
        let mut projected = Vec::new();
        let target = if split && !target.is_empty() {
            let screens = &self.desk.screens;
            let line = &screens.native[screens.line];
            let pet = &screens.native[screens.pet];
            let ratio = screens::units(line, root) / screens::units(pet, root);
            let delta = (line.work.min - pet.work.min) / screens::units(pet, root);
            projected.extend(target.iter().map(|t| {
                let rect =
                    Rect::from_min_max(t.rect.min * ratio + delta, t.rect.max * ratio + delta);
                delivery::Target { rect, ..*t }
            }));
            projected.as_slice()
        } else {
            target
        };
        // Window managers can keep an inset even on an undecorated window.
        // Keep both sets of input coordinates anchored to the same client.
        let origin = root
            .input(|i| i.viewport().inner_rect)
            .filter(|r| {
                !split && (r.width() - work.width()).abs() < 2. && r.min.distance(work.min) < 70.
            })
            .map_or(work.min, |r| r.min);
        let id = ViewportId::from_hash_of("clipline-companion");
        let window = ViewportBuilder::default()
            .with_title(desktop::PET_TITLE)
            .with_decorations(false)
            .with_titlebar_shown(false)
            .with_resizable(false)
            .with_active(false)
            .with_taskbar(false)
            .with_transparent(true)
            .with_drag_and_drop(true)
            .with_window_level(level)
            .with_position(origin)
            .with_inner_size(vec2(work.width(), self.desk.pet_height.max(1.)));
        root.show_viewport_immediate(id, window, |ctx, _| {
            // In particular, a newly mapped X11 window may be shifted back
            // toward the primary monitor by a visibility constraint.
            if let Some(actual) = ctx.input(|i| i.viewport().inner_rect) {
                let desired = self
                    .desk
                    .screens
                    .native
                    .get(self.desk.screens.pet)
                    .filter(|_| split)
                    .map_or(origin, |s| s.work.min / desktop::scale(ctx));
                if actual.min.distance(desired) > 1.5 {
                    ctx.send_viewport_cmd(View::OuterPosition(desired));
                }
                let size = vec2(work.width(), self.desk.pet_height.max(1.));
                if (actual.size() - size).length() > 1.5 {
                    ctx.send_viewport_cmd(View::InnerSize(size));
                }
            }
            self.outbound(ctx, frame);
            let (drag, dropped) = desktop::incoming(ctx);
            if self.desk.pet_hover != drag {
                self.desk.pet_hover = drag;
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            let pointer = (drag || !dropped.is_empty())
                .then(|| self.desk.pet_window.as_ref().and_then(|w| w.pointer(ctx)))
                .flatten()
                .or_else(|| ctx.input(|i| i.pointer.hover_pos()));
            self.surface_input(ctx, dropped, pointer, pet, true, drag);
            if !self.desk.editing {
                if self
                    .store
                    .data
                    .shortcuts
                    .consume(ctx, crate::shortcuts::Action::Desktop)
                {
                    self.switch_mode(ctx, false);
                }
                if self
                    .store
                    .data
                    .shortcuts
                    .consume(ctx, crate::shortcuts::Action::New)
                {
                    self.write(None);
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                if let Some(call) = perch::shortcut(ctx) {
                    self.desk.visits.request = Some(call);
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                if !self.desk.tug.held() && !self.desk.picker && !self.outgoing.active() {
                    self.desk.catch(ctx, self.clock);
                }
            }
            let locked = self.desk.editing && !self.tools.previewing();
            let mut hits = Vec::new();
            CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    if locked {
                        ui.disable();
                        ui.set_opacity(1.);
                    }
                    self.companion(ui, frame, pet, hovering || drag, target, &mut hits);
                });
            if locked {
                hits.clear();
            }
            // A newly mapped transparent viewport must not own the editor's
            // or summoned line's keys, even if the WM ignored with_active(false).
            if (locked || self.desk.summon == summon::Summon::Opening) && ctx.input(|i| i.focused) {
                ctx.send_viewport_cmd_to(ViewportId::ROOT, View::Focus);
            }
            self.desk
                .pet_window
                .get_or_insert_with(desktop::Companion::default)
                .update(ctx, frame, &hits, level == WindowLevel::AlwaysOnBottom);
            #[cfg(windows)]
            crate::graphics::present(ctx, true);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_desktop_entry_shows_both_then_restores_their_original_levels() {
        let mut data = Library::default();
        data.immersive = true;
        let mut desk = Desk::default();
        assert!(!desk.summon.active());
        desk.reveal_desktop();
        assert!(desk.summon.sync(true, false, false));
        desk.summon.sync(true, false, true);
        assert_eq!(
            workspace::level(&data, true, desk.summon.active()),
            WindowLevel::Normal
        );
        assert_eq!(desk.companion_level(&data), None);
        data.pet_on_top = true;
        assert_eq!(desk.companion_level(&data), Some(WindowLevel::AlwaysOnTop));
        data.pet_on_top = false;
        desk.summon.sync(true, false, false);
        assert_eq!(
            workspace::level(&data, true, desk.summon.active()),
            WindowLevel::AlwaysOnBottom
        );
        assert_eq!(desk.companion_level(&data), None);
        assert!(!data.desktop_on_top && !data.pet_on_top);
    }

    #[test]
    fn pet_and_line_use_only_their_own_pin_and_share_matching_levels() {
        let mut data = Library::default();
        for mask in 0..16 {
            data.immersive = mask & 1 != 0;
            data.desktop_on_top = mask & 2 != 0;
            data.pet_on_top = mask & 4 != 0;
            data.on_top = mask & 8 != 0;
            let pet = pet_level(&data, false, false);
            if data.immersive && !data.pet_on_top {
                let picker = pet_level(&data, false, true);
                if data.desktop_on_top {
                    assert_eq!(picker, None);
                } else {
                    assert_eq!(picker, Some(WindowLevel::Normal));
                }
                assert_eq!(
                    pet_level(&data, true, false),
                    Some(WindowLevel::AlwaysOnBottom)
                );
            }
            let line = workspace::level(&data, data.immersive, false);
            assert_eq!(
                pet.is_some(),
                data.immersive && data.pet_on_top != data.desktop_on_top
            );
            if data.immersive {
                assert_eq!(
                    pet.unwrap_or(line) == WindowLevel::AlwaysOnTop,
                    data.pet_on_top
                );
                assert_eq!(line == WindowLevel::AlwaysOnTop, data.desktop_on_top);
            }
            assert_eq!(
                workspace::level(&data, false, false) == WindowLevel::AlwaysOnTop,
                data.on_top
            );
        }
    }
}
