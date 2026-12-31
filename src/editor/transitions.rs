//! Local animation state belongs to this editing session. Track the last rendered
//! position so rapid tool changes can reverse direction without jumping.
use crate::motion;
use egui::{Context, Response, emath::easing::cubic_out};

#[derive(Default)]
pub(super) struct Transitions {
    opened: Option<f64>,
    dialog: Option<f64>,
    zoom: Option<Track>,
    selection: Option<Track>,
}

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub entrance: f32,
    pub scale: f32,
    pub tool_index: f32,
}

struct Track {
    start: f64,
    from: f32,
    to: f32,
    displayed: f32,
}

impl Track {
    fn at(value: f32) -> Self {
        Self {
            start: 0.,
            from: value,
            to: value,
            displayed: value,
        }
    }

    fn advance(&mut self, ctx: &Context, now: f64, target: f32, duration: f64, held: bool) -> f32 {
        if self.to != target || held {
            self.from = self.displayed;
            self.to = target;
            self.start = now;
        }
        if !held && self.displayed != target {
            let t = progress(ctx, now - self.start, duration);
            self.displayed = if t == 1. {
                target
            } else {
                self.from + t * (target - self.from)
            };
        }
        self.displayed
    }
}

fn progress(ctx: &Context, elapsed: f64, duration: f64) -> f32 {
    if elapsed >= duration || !motion::enabled(ctx) {
        return 1.;
    }
    ctx.request_repaint();
    cubic_out((elapsed / duration).max(0.) as f32)
}

impl Transitions {
    pub fn frame(&mut self, ctx: &Context, scale: f32, tool_index: f32, drawing: bool) -> Frame {
        let (now, pointer_down) = ctx.input(|i| (i.time, i.pointer.any_down()));
        let start = *self.opened.get_or_insert(now);
        let entrance = progress(ctx, now - start, 0.25);
        let zoom = self
            .zoom
            .get_or_insert_with(|| Track::at(scale * (0.965 + 0.035 * entrance)));
        // Lock the visible transform during a gesture. The image, stroke preview
        // and pointer-to-source conversion all use this exact scale.
        let scale = zoom.advance(ctx, now, scale, 0.205, drawing || pointer_down);
        let tool_index = self
            .selection
            .get_or_insert_with(|| Track::at(tool_index))
            .advance(ctx, now, tool_index, 0.185, false);
        Frame {
            entrance,
            scale,
            tool_index,
        }
    }

    pub fn clear_zoom(&mut self) {
        self.zoom = None;
    }

    pub fn dialog(&mut self, ctx: &Context, open: bool) -> f32 {
        if !open {
            self.dialog = None;
            return 0.;
        }
        let now = ctx.input(|i| i.time);
        progress(ctx, now - *self.dialog.get_or_insert(now), 0.175)
    }
}

pub(super) fn feedback(response: &Response, enabled: bool) -> (f32, f32) {
    let ctx = &response.ctx;
    let hover = motion::hover(
        ctx,
        response.id.with("over"),
        enabled && (response.hovered() || response.has_focus()),
    );
    let down = enabled && response.is_pointer_button_down_on();
    let press = motion::fade(ctx, response.id.with("press"), down, 0.078);
    (hover, press)
}

use egui::{Color32, Id, LayerId, Order, Rect, TextureHandle, Vec2, layers::PaintList};

/// Preserve only the previous draw commands while the photo leaves its peg.
/// The board still owns the textures. There is no framebuffer readback.
pub(super) struct Opening {
    pub source: Rect,
    board: PaintList,
}

impl Opening {
    pub fn from_card(ctx: &Context, source: Rect) -> Option<Self> {
        if !motion::enabled(ctx) {
            return None;
        }
        ctx.graphics(|g| g.get(LayerId::background()).cloned())
            .map(|board| Self { source, board })
    }
    pub fn paint(&self, ctx: &Context) {
        ctx.graphics_mut(|g| {
            let dst = g.entry(LayerId::background());
            for item in self.board.all_entries() {
                dst.add(item.clip_rect, item.shape.clone());
            }
        });
    }
}

/// Only retain a texture reference, never another copy of the source bitmap.
/// The target is updated from the actual board layout on each frame.
pub struct ReturnFlight {
    pub id: u64,
    pub target: Option<Rect>,
    texture: TextureHandle,
    origin: Rect,
    start: Option<f64>,
}
impl ReturnFlight {
    pub(super) fn new(id: u64, texture: TextureHandle, origin: Rect) -> Self {
        Self {
            id,
            texture,
            origin,
            start: None,
            target: None,
        }
    }

    pub fn paint(&mut self, ctx: &Context) -> bool {
        let (now, interrupt) = ctx.input(|i| {
            (
                i.time,
                i.pointer.any_pressed()
                    || i.smooth_scroll_delta != Vec2::ZERO
                    || i.events
                        .iter()
                        .any(|e| matches!(e, egui::Event::Key { pressed: true, .. })),
            )
        });
        let Some(target) = self.target.take() else {
            return false;
        };
        let t = ((now - *self.start.get_or_insert(now)) / 0.34) as f32;
        if interrupt || t >= 1. || !motion::enabled(ctx) {
            return false;
        }
        let mut p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("saved-photo")));
        let fade = 1. - motion::smooth(t * 1.42);
        let screen = ctx.screen_rect();
        let radius = super::titlebar::radius(ctx);
        p.rect_filled(screen, radius, super::CANVAS.gamma_multiply(fade));
        for (y, h) in [(screen.top() + 32., 64.), (screen.bottom() - 22., 44.)] {
            p.rect_filled(
                Rect::from_center_size(
                    egui::pos2(screen.center().x, y),
                    egui::vec2(screen.width(), h),
                ),
                super::titlebar::band(radius, y < screen.center().y),
                Color32::WHITE.gamma_multiply(fade),
            );
        }
        let bounds = crate::art::contain(&self.texture, target);
        let progress = motion::smooth(t * 1.11);
        let rect = self.origin.lerp_towards(&bounds, progress);
        let clip = screen
            .shrink2(egui::vec2(0., 64.))
            .lerp_towards(&screen, progress);
        p.set_clip_rect(clip);
        p.multiply_opacity(1. - motion::smooth((t - 0.68) / 0.32));
        super::shadow(&p, rect, 4, [0, 6], 26, 55);
        p.rect_filled(rect, 3, Color32::WHITE);
        crate::art::image(&p, &self.texture, rect);
        ctx.request_repaint();
        true
    }
}
