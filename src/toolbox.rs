//! Short-lived desktop utilities. No session is serialized into user settings.
mod clean;
mod icons;
pub(crate) mod lid;
mod panel;
mod pomodoro;
pub(crate) use pomodoro::tomato;
mod update;

use crate::{
    art::*,
    motion::{hover, mix},
};
use egui::*;
use std::time::{Duration, Instant};

const UNLOCK: &str = if cfg!(target_os = "macos") {
    "Control + Option + K"
} else {
    "Ctrl + Alt + K"
};

#[derive(Default)]
pub(crate) struct Toolbox {
    pub(crate) panel: bool,
    hidden: Option<icons::Guard>,
    lid: lid::Session,
    confirm: Option<panel::Confirm>,
    pomodoro_page: bool,
    pub(crate) wellness_page: bool,
    pub(crate) storage_page: bool,
    timer: pomodoro::Timer,
    overlay: Option<Overlay>,
    error: Option<String>,
}

enum Overlay {
    Cleaning {
        started: Instant,
        _guard: clean::Guard,
    },
    Update {
        started: Instant,
        apple: bool,
        focused: bool,
        requested: bool,
    },
}

impl Toolbox {
    pub(crate) fn simulating(&self) -> bool {
        matches!(self.overlay, Some(Overlay::Update { .. }))
    }
    pub(crate) fn active(&self) -> bool {
        self.hidden.is_some() || self.overlay.is_some() || self.lid.active() || self.timer.active()
    }
    pub(crate) fn open_wellness(&mut self) {
        self.close_panel();
        self.panel = true;
        self.wellness_page = true;
    }
    pub(crate) fn open_storage(&mut self) {
        self.close_panel();
        self.panel = true;
        self.storage_page = true;
    }
    pub(crate) fn close_panel(&mut self) {
        if self.panel {
            self.error = None;
        }
        self.back_to_tools();
        self.panel = false;
    }
    pub(crate) fn back_to_tools(&mut self) -> bool {
        let nested = self.panel
            && (self.pomodoro_page
                || self.confirm.is_some()
                || self.wellness_page
                || self.storage_page);
        self.wellness_page = false;
        self.pomodoro_page = false;
        self.storage_page = false;
        self.confirm = None;
        nested
    }
    // Leaving the desktop restores system utilities. A running or paused
    // focus session belongs to the app, not to any particular viewport.
    pub(crate) fn leave_desktop(&mut self) {
        if self.panel
            || self.hidden.is_some()
            || self.lid.active()
            || self.overlay.is_some()
            || self.error.is_some()
        {
            *self = Self {
                timer: std::mem::take(&mut self.timer),
                ..Self::default()
            };
        }
    }
    pub(crate) fn dismiss(&mut self) {
        self.overlay = None;
    }
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
    fn toggle_icons(&mut self) -> Result<(), String> {
        if let Some(guard) = &mut self.hidden {
            guard.restore()?;
            self.hidden = None;
        } else {
            self.hidden = Some(icons::Guard::hide()?);
        }
        Ok(())
    }
    pub(crate) fn show(&mut self, root: &Context, work: Rect) {
        if let Err(e) = self.lid.poll(root) {
            self.error = Some(e);
        }
        let Some(overlay) = &mut self.overlay else {
            return;
        };
        let end = match overlay {
            Overlay::Cleaning {
                started,
                _guard: guard,
            } => {
                if guard.finished() || started.elapsed() >= Duration::from_secs(180) {
                    true
                } else {
                    cleaning(root, work, started.elapsed())
                }
            }
            Overlay::Update {
                started,
                apple,
                focused,
                requested,
            } => {
                let elapsed = started.elapsed().as_secs_f32();
                let screen = root
                    .input(|i| i.viewport().monitor_size)
                    .unwrap_or(work.size());
                let view = base("晾剪 · 模拟更新", work.center() - screen * 0.5, screen)
                    .with_active(true)
                    .with_fullscreen(true);
                let id = ViewportId::from_hash_of("clipline-update");
                root.show_viewport_immediate(id, view, |ctx, _| {
                    if !*requested {
                        ctx.send_viewport_cmd(ViewportCommand::Focus);
                        *requested = true;
                    }
                    let exit = ctx.input(|i| {
                        let exit = i.viewport().close_requested()
                            || leave_simulation(&i.events, i.modifiers)
                            || (!i.focused && (*focused || elapsed > 3.));
                        *focused |= i.focused;
                        exit
                    });
                    update::paint(ctx, elapsed, *apple);
                    exit
                })
            }
        };
        if end {
            self.dismiss();
            root.request_repaint();
        }
    }
}

fn leave_simulation(events: &[Event], modifiers: Modifiers) -> bool {
    modifiers.any()
        || events.iter().any(|event| {
            matches!(
                event,
                Event::Key { .. }
                    | Event::Text(_)
                    | Event::Copy
                    | Event::Cut
                    | Event::Paste(_)
                    | Event::Ime(ImeEvent::Commit(_) | ImeEvent::Preedit(_))
                    | Event::PointerButton { pressed: true, .. }
                    | Event::Touch {
                        phase: TouchPhase::Start,
                        ..
                    }
            )
        })
}

fn base(title: &str, pos: Pos2, size: Vec2) -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title(title)
        .with_decorations(false)
        .with_titlebar_shown(false)
        .with_taskbar(false)
        .with_resizable(false)
        .with_window_level(WindowLevel::AlwaysOnTop)
        .with_position(pos)
        .with_inner_size(size)
}

fn cleaning(root: &Context, work: Rect, elapsed: Duration) -> bool {
    let size = vec2(392., 84.);
    let pos = pos2(
        work.center().x - size.x / 2.,
        work.top() + work.height() * 0.12,
    );
    let window = base("晾剪 · 清洁模式", pos, size)
        .with_transparent(true)
        .with_active(false);
    let id = ViewportId::from_hash_of("clipline-clean");
    root.request_repaint_after(Duration::from_millis(120));
    root.show_viewport_immediate(id, window, |ctx, _| {
        let mut exit =
            ctx.input(|i| i.viewport().close_requested() || i.viewport().minimized == Some(true));
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let p = ui.painter();
            let r = ui.max_rect().shrink(3.);
            let c = r.center();
            p.rect_filled(r, 20, rgb(0x18283f));
            p.rect_stroke(r, 20, Stroke::new(1.0_f32, white(38)), StrokeKind::Inside);
            let icon = r.left_center() + vec2(39., 0.);
            panel::clean_icon(p, icon);
            let left = r.left() + 75.;
            p.text(
                pos2(left, c.y - 12.),
                Align2::LEFT_CENTER,
                "清洁模式",
                bold(16.),
                WHITE,
            );
            let seconds = 180_u64.saturating_sub(elapsed.as_secs());
            let time = format!("{:02}:{:02}", seconds / 60, seconds % 60);
            label(p, pos2(left + 78., c.y - 12.), &time, 14., rgb(0x94e1d5));
            label(
                p,
                pos2(left, c.y + 13.),
                &format!("{UNLOCK}  解锁键盘"),
                13.,
                rgb(0xdde9ff),
            );
            let b = center(r.right() - 52., c.y, 74., 34.);
            let step = area(ui, "clean-stop", b, "");
            let t = hover(ctx, step.id.with("over"), step.hovered());
            p.rect_filled(b, 12, mix(rgb(0x334860), rgb(0x45668a), t));
            centered(p, b.center(), "解锁", 14., WHITE);
            exit |= step.clicked();
        });
        #[cfg(windows)]
        crate::graphics::present(ctx, true);
        exit
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_single_key_or_click_stops_the_simulation_but_motion_does_not() {
        assert!(!leave_simulation(
            &[Event::Ime(ImeEvent::Disabled), Event::WindowFocused(true)],
            Modifiers::NONE
        ));
        assert!(!leave_simulation(
            &[Event::PointerMoved(Pos2::ZERO)],
            Modifiers::NONE
        ));
        assert!(leave_simulation(&[], Modifiers::SHIFT));
        for event in [
            Event::Text("字".into()),
            Event::Copy,
            Event::Key {
                key: Key::F2,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: Pos2::ZERO,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ] {
            assert!(leave_simulation(&[event], Modifiers::NONE));
        }
    }
}
