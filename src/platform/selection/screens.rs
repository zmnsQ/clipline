//! Every display has its own overlay and local egui coordinate system. Use
//! the global cursor only for routing, never for converting a crop to pixels.
use super::*;
use crate::platform::desktop::Display;

pub(super) struct Surface {
    pub display: Display,
    pub id: ViewportId,
    pub window: ViewportBuilder,
    pub fallback: Option<TextureHandle>,
    mounted: bool,
    #[cfg(target_os = "linux")]
    focus_after_map: Option<Instant>,
}

fn frame(full: Rect, native_scale: f32, zoom: f32) -> Rect {
    full / (native_scale * zoom)
}

impl Surface {
    pub fn new(ctx: &Context, display: Display, index: usize, active: bool) -> Self {
        #[cfg(target_os = "macos")]
        let scale = 1.; // Quartz bounds are points already, even on Retina.
        #[cfg(not(target_os = "macos"))]
        let scale = display.scale;
        let bounds = frame(display.full, scale, ctx.zoom_factor());
        let title = if index == 0 {
            TITLE.to_owned()
        } else {
            format!("{TITLE} · {}", index + 1)
        };
        let window = ViewportBuilder::default()
            .with_title(title)
            .with_position(bounds.min)
            .with_inner_size(bounds.size())
            .with_clamp_size_to_monitor_size(false)
            .with_resizable(false)
            .with_decorations(false)
            .with_titlebar_shown(false)
            .with_transparent(true)
            .with_taskbar(false)
            .with_active(active)
            .with_always_on_top();
        // A managed X11 client is constrained to keep part of its title
        // bar on the launch monitor. A temporary dock (without a strut)
        // receives its exact RandR bounds and reserves no desktop space.
        #[cfg(target_os = "linux")]
        let window = window.with_window_type(egui::X11WindowType::Dock);
        #[cfg(any(windows, target_os = "macos"))]
        let window = window
            .with_visible(false)
            .with_minimize_button(false)
            .with_has_shadow(false);
        Self {
            display,
            id: ViewportId::from_hash_of(("clipline-region", index)),
            window,
            fallback: None,
            mounted: false,
            #[cfg(target_os = "linux")]
            focus_after_map: None,
        }
    }

    // Place before showing to avoid a flash on the launch display. A frame
    // sampled before a native resize is not usable for precision input.
    pub fn prepare(&mut self, ctx: &Context, active: bool) -> bool {
        ctx.set_cursor_icon(CursorIcon::Crosshair);
        if self.mounted {
            // On X11 a dock doesn't focus on click, and winit ignores
            // the initial focus request until MapNotify has arrived.
            #[cfg(target_os = "linux")]
            if self
                .focus_after_map
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                self.focus_after_map = None;
                if active && !ctx.input(|i| i.focused) {
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
            }
            return true;
        }
        self.mounted = true;
        #[cfg(any(windows, target_os = "macos"))]
        let moved = {
            let title = self.window.title.as_deref().unwrap_or(TITLE);
            let moved = native::place_selection(title, self.display.full);
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            moved
        };
        #[cfg(target_os = "linux")]
        let moved = {
            // A mixed-DPI X11 session may have interpreted the initial
            // logical frame using the launch display's scale.
            let expected = self.display.full / desktop::scale(ctx);
            let actual = ctx.input(|i| i.viewport().inner_rect);
            if actual.is_some_and(|r| {
                r.min.distance(expected.min) > 0.5 || (r.size() - expected.size()).length() > 0.5
            }) {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(expected.min));
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(expected.size()));
                true
            } else {
                false
            }
        };
        if active {
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            #[cfg(target_os = "linux")]
            {
                let wait = Duration::from_millis(90);
                self.focus_after_map = Some(Instant::now() + wait);
                ctx.request_repaint_after_for(wait, ViewportId::ROOT);
            }
        }
        ctx.request_repaint_of(ViewportId::ROOT);
        !moved
    }

    pub fn background(&self, ctx: &Context, image_rect: Rect) {
        let paint = ctx.layer_painter(LayerId::background());
        if let Some(texture) = &self.fallback {
            paint.image(
                texture.id(),
                image_rect,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            // Keep transparent areas hit-testable on layered windows.
            paint.rect_filled(ctx.screen_rect(), 0, Color32::from_black_alpha(1));
        }
    }
}

pub(super) fn pointer(ctx: &Context) -> Option<Pos2> {
    let (pointer, _) = desktop::window_drag(ctx)?;
    let native = pointer * desktop::scale(ctx);
    // Restore integer device coordinates after a fractional root scale.
    // Quartz reports points and may deliver a sub-point location.
    Some(if cfg!(target_os = "macos") {
        native
    } else {
        native.round()
    })
}

pub(super) fn at(mut bounds: impl Iterator<Item = Rect>, pointer: Option<Pos2>) -> Option<usize> {
    let p = pointer?;
    // Adjacent monitors share an edge. Only one owns its first pixel.
    bounds.position(|r| p.x >= r.left() && p.x < r.right() && p.y >= r.top() && p.y < r.bottom())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_routing_precedes_monitor_dpi_and_application_zoom() {
        let displays = [
            Rect::from_min_size(pos2(0., 0.), vec2(1920., 1080.)),
            Rect::from_min_size(pos2(-3840., -720.), vec2(3840., 2160.)),
            Rect::from_min_size(pos2(0., -1440.), vec2(2560., 1440.)),
        ];
        let hit = |x, y| at(displays.into_iter(), Some(pos2(x, y)));
        assert_eq!(hit(-1., -1.), Some(1));
        assert_eq!(hit(0., -1.), Some(2));
        assert_eq!(hit(-1., 0.), Some(1));
        assert_eq!(hit(0., 0.), Some(0));
        assert_eq!(hit(1920., 0.), None);
        assert_eq!(hit(-3840., -720.), Some(1));
        let bounds = frame(displays[1], 2., 1.25);
        assert_eq!(bounds.min, pos2(-1536., -288.));
        let local = Rect::from_min_size(Pos2::ZERO, bounds.size());
        let area = Rect::from_two_pos(pos2(472., 200.), pos2(72., 100.));
        assert_eq!(
            pixel_bounds(area, local, (3840, 2160)),
            (180, 250, 1000, 250)
        );
    }
}
