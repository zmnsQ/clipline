//! One persistent home per actor. A summon only changes the current session.
//! Keep the snapshot in native coordinates so a DPI change of the root
//! window never changes monitor identity or invalidates the other windows.
use super::*;
use desktop::Display;

#[derive(Default)]
pub(crate) struct Screens {
    pub(crate) native: Vec<Display>,
    pub(crate) line: usize,
    pub(crate) pet: usize,
    temporary: Option<String>,
    next: f64,
    zoom: f32,
    changed: bool,
}

pub(super) fn units(display: &Display, ctx: &Context) -> f32 {
    if cfg!(target_os = "macos") {
        ctx.zoom_factor()
    } else {
        display.scale * ctx.zoom_factor()
    }
}

impl Screens {
    pub(crate) fn at(&self, p: Pos2) -> Option<usize> {
        self.native.iter().position(|d| {
            p.x >= d.full.left()
                && p.x < d.full.right()
                && p.y >= d.full.top()
                && p.y < d.full.bottom()
        })
    }

    pub(crate) fn cursor(&self, ctx: &Context) -> Option<usize> {
        let (point, _) = desktop::window_drag(ctx)?;
        self.at(point * desktop::scale(ctx))
    }

    fn index(&self, id: Option<&str>) -> Option<usize> {
        let id = id?;
        self.native.iter().position(|d| d.id == id)
    }

    pub(crate) fn follow_home(&mut self) {
        self.temporary = None;
    }

    pub(crate) fn summon_to(&mut self, index: usize) {
        self.temporary = self.native.get(index).map(|s| s.id.clone());
    }

    pub(super) fn split(&self) -> bool {
        self.pet != self.line
    }

    pub(super) fn pet_scale(&self, ctx: &Context) -> f32 {
        self.native
            .get(self.pet)
            .map_or_else(|| desktop::scale(ctx), |s| units(s, ctx))
    }

    fn resolve(&mut self, data: &Library) -> bool {
        if !data.immersive || self.index(self.temporary.as_deref()).is_none() {
            self.follow_home();
        }
        let line = self
            .index(self.temporary.as_deref())
            .or_else(|| self.index(data.line_display.as_deref()))
            .unwrap_or(0);
        let pet = self.index(data.pet_display.as_deref()).unwrap_or(0);
        let changed = self.changed || (line, pet) != (self.line, self.pet);
        self.changed = false;
        self.line = line;
        self.pet = pet;
        changed
    }
}

impl App {
    pub(crate) fn refresh_displays(&mut self, ctx: &Context) {
        let now = ctx.input(|i| i.time);
        let screens = &mut self.desk.screens;
        let zoom = ctx.zoom_factor();
        let zoom_changed = screens.zoom != zoom;
        if now < screens.next && !zoom_changed {
            ctx.request_repaint_after(Duration::from_secs_f64(screens.next - now));
            return;
        }
        screens.next = now + 3.;
        ctx.request_repaint_after(Duration::from_secs(3));
        let new = desktop::native_displays();
        if new.is_empty() {
            screens.zoom = zoom;
            return;
        }
        if !zoom_changed && new == screens.native {
            return;
        }
        if !screens.native.is_empty() {
            // The open surfaces remember their work areas at the previous
            // zoom, even when only the root viewport has changed its DPI.
            let mut before = screens
                .native
                .iter()
                .map(|s| s.in_context(ctx))
                .collect::<Vec<_>>();
            if zoom_changed && screens.zoom > 0. {
                for display in &mut before {
                    display.full = display.full * (zoom / screens.zoom);
                    display.work = display.work * (zoom / screens.zoom);
                }
            }
            let after = new.iter().map(|s| s.in_context(ctx)).collect::<Vec<_>>();
            self.pins.displays_changed(ctx, &before, &after);
            self.web.displays_changed(ctx, &before, &after);
            self.stickies.displays_changed(ctx, &before, &after);
            if let Some(win) = &mut self.desk.saved {
                let point = win.origin * win.scale;
                let frame = Rect::from_min_size(point, win.size * win.scale);
                if !new.iter().any(|s| {
                    s.work.intersect(frame).width() >= 60.
                        && s.work.intersect(frame).height() >= 32.
                }) {
                    win.origin = new[0].work.min / win.scale + vec2(24., 24.);
                }
            }
        }
        screens.zoom = zoom;
        screens.native = new;
        screens.changed = true;
    }

    pub(crate) fn summon_here(&mut self, ctx: &Context) {
        self.summon_line(ctx);
        if self.store.data.immersive
            && self.selection.is_none()
            && !self.editing_desktop()
            && let Some(index) = self.desk.screens.cursor(ctx)
        {
            self.desk.screens.summon_to(index);
        }
    }
}

impl Desk {
    pub(super) fn call_to_pet(&mut self, ctx: &Context) {
        self.screens.summon_to(self.screens.pet);
        self.summon_line(ctx);
    }

    pub(crate) fn pet_work_rect(&self, ctx: &Context) -> Rect {
        self.pet_work.unwrap_or_else(|| self.work_rect(ctx))
    }

    pub(super) fn sync_screens(&mut self, ctx: &Context, data: &Library) {
        if !self.screens.resolve(data) || !data.immersive {
            return;
        }
        self.check_at = 0.;
        self.surface_height = 0.;
        self.realign_at = Some(ctx.input(|i| i.time) + 0.18);
        self.visits.reset_surface();
        self.life = Default::default();
        self.toolbar = Default::default();
        self.tug = Default::default();
        self.aim = false;
        self.play = None;
        self.destination = None;
        self.pet_press = None;
        self.idle.wake();
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference::screens::monitor;

    fn setup() -> (Screens, Library) {
        let main = monitor("main", Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.)));
        let mut second = monitor(
            "studio",
            Rect::from_min_size(pos2(-2560., -540.), vec2(2560., 1440.)),
        );
        let mut data = Library::default();
        data.immersive = true;
        second.scale = 2.;
        second.work.min.y += 48.;
        (
            Screens {
                native: vec![main, second],
                ..Default::default()
            },
            data,
        )
    }

    #[test]
    fn cursor_summon_is_temporary_and_does_not_drag_the_animal() {
        let (mut screens, mut data) = setup();
        assert_eq!(screens.at(pos2(-0.1, 0.)), Some(1));
        assert_eq!(screens.at(pos2(0., 0.)), Some(0));
        assert_eq!(screens.at(pos2(0., -4.)), None);
        let target = screens.at(pos2(-2300., -536.)).unwrap();
        screens.summon_to(target);
        assert!(screens.resolve(&data));
        assert_eq!((screens.line, screens.pet), (1, 0));
        assert!(!screens.resolve(&data));
        data.immersive = false;
        screens.resolve(&data);
        assert_eq!((screens.line, screens.pet), (0, 0));
        assert!(data.line_display.is_none());
    }

    #[test]
    fn unplug_rehomes_only_missing_surfaces_and_reconnect_restores_preferences() {
        let (mut screens, mut data) = setup();
        data.line_display = Some("studio".into());
        data.pet_display = Some("main".into());
        screens.resolve(&data);
        let other = screens.native.pop().unwrap();
        assert!(screens.resolve(&data));
        assert_eq!((screens.line, screens.pet), (0, 0));
        screens.native.push(other);
        screens.resolve(&data);
        assert_eq!((screens.line, screens.pet), (1, 0));
        screens.summon_to(0);
        screens.resolve(&data);
        assert_eq!(screens.line, 0);
        screens.follow_home();
        screens.resolve(&data);
        assert_eq!(screens.line, 1);
        screens.native.swap(0, 1);
        screens.resolve(&data);
        assert_eq!((screens.line, screens.pet), (0, 1));
    }

    #[test]
    fn on_another_display_even_a_pinned_line_cannot_support_a_sleeping_pet() {
        let (screens, mut data) = setup();
        data.desktop_on_top = true;
        data.pet_on_top = true;
        data.pet_display = Some("studio".into());
        let mut desk = Desk {
            screens,
            ..Default::default()
        };
        let ctx = Context::default();
        desk.sync_screens(&ctx, &data);
        assert!(!desk.rope_reachable(&data));
        assert_eq!(desk.companion_level(&data), Some(WindowLevel::AlwaysOnTop));
        desk.call_to_pet(&ctx);
        desk.sync_screens(&ctx, &data);
        assert!(desk.rope_reachable(&data));
        assert_eq!(desk.screens.line, 1);
        assert!(data.line_display.is_none());
    }
}
