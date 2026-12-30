//! The line and pet share the work-area origin, textures and simulation.
//! Allocate a second native surface only while their window levels differ.
use super::*;

pub(super) fn pet_level(data: &Library, summoned: bool, picker: bool) -> Option<WindowLevel> {
    if data.immersive && picker && !data.pet_on_top {
        return Some(WindowLevel::Normal);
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
    ) {
        if !self.desk.editing && !dropped.is_empty() {
            let origin = pointer
                .filter(|v| ctx.screen_rect().contains(*v))
                .unwrap_or(pet_pos);
            self.receive_drop(ctx, dropped, origin);
        }
        // A click on the line is outside a picker in another native surface.
        if !pet_owner && self.desk.picker && ctx.input(|i| i.pointer.any_pressed()) {
            self.desk.picker = false;
        }
        if pet_owner
            && self.desk.grab.is_some()
            && ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, Event::WindowFocused(false)))
            })
        {
            self.desk.grab = None;
            self.desk.check_at = 0.;
            ctx.stop_dragging();
            ctx.request_repaint();
        }
        if !self.desk.editing && ctx.input(|i| i.key_pressed(Key::Escape)) {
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
        target: Option<Rect>,
    ) {
        let work = self.desk.work_rect(root);
        // Window managers can keep an inset even on an undecorated window.
        // Keep both sets of input coordinates anchored to the same client.
        let origin = root
            .input(|i| i.viewport().inner_rect)
            .filter(|r| (r.width() - work.width()).abs() < 2. && r.min.distance(work.min) < 70.)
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
            // Let an unpinned pet present its menu above a partially covering
            // window. Only request focus once, then dismiss on focus transfer.
            if level == WindowLevel::Normal {
                let opening = &mut self.desk.picker_active;
                if !opening.active() {
                    *opening = summon::Summon::Requested;
                }
                if opening.sync(true, false, ctx.input(|i| i.focused)) {
                    ctx.send_viewport_cmd(View::Focus);
                } else if !opening.active() {
                    self.desk.picker = false;
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
            } else {
                self.desk.picker_active = summon::Summon::Idle;
            }
            let (drag, dropped) = desktop::incoming(ctx);
            if self.desk.pet_hover != drag {
                self.desk.pet_hover = drag;
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            let pointer = (!dropped.is_empty())
                .then(|| desktop::pointer(frame, ctx))
                .flatten()
                .or_else(|| ctx.input(|i| i.pointer.hover_pos()));
            self.surface_input(ctx, dropped, pointer, pet, true);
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
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                assert_eq!(pet_level(&data, false, true), Some(WindowLevel::Normal));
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
