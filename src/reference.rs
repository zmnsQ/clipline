//! Session-only floating references. Deferred viewports can sleep independently
//! of desktop animation and share the renderer's existing texture atlas.
use crate::{art::*, history::Store, motion, platform};
use egui::{ViewportCommand as View, *};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
pub(super) struct Pins {
    pending: Option<(u64, bool)>,
    open: Vec<(u64, Arc<Mutex<Photo>>)>,
}

impl Pins {
    pub fn request(&mut self, id: u64, desktop: bool) {
        self.pending = Some((id, desktop));
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    pub fn unmount(&self) {
        for (_, photo) in &self.open {
            photo.lock().unwrap().mounted = false;
        }
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        store: &Store,
    ) -> Result<(), (bool, image::ImageError)> {
        self.open
            .retain(|(id, p)| !p.lock().unwrap().closed && store.data.find(*id).is_some());
        let mut result = Ok(());
        if let Some((id, desktop)) = self.pending.take() {
            if let Some((_, existing)) = self.open.iter().find(|(key, _)| *key == id) {
                existing.lock().unwrap().focus = true;
            } else {
                match store.image(id, false) {
                    Ok(rgba) => {
                        let work = platform::desktop::work_area(frame, ctx);
                        // A pin can fill one screen. Don't keep a print-size
                        // texture alive when it cannot reveal more detail.
                        let px = work.size() * ctx.pixels_per_point();
                        let resized;
                        let displayed = if rgba.width() as f32 > px.x || rgba.height() as f32 > px.y
                        {
                            resized = image::DynamicImage::ImageRgba8(rgba)
                                .thumbnail(px.x.ceil() as u32, px.y.ceil() as u32)
                                .into_rgba8();
                            &resized
                        } else {
                            &rgba
                        };
                        let image = texture(ctx, "reference", displayed);
                        let occupied: Vec<_> = self
                            .open
                            .iter()
                            .map(|(_, p)| p.lock().unwrap().bounds)
                            .collect();
                        let top = if desktop {
                            crate::desk::HEIGHT * store.data.rope_scale()
                        } else {
                            0.
                        };
                        let photo = Photo::new(image, work, top, &occupied);
                        self.open.push((id, Arc::new(Mutex::new(photo))));
                    }
                    Err(e) => result = Err((desktop, e)),
                }
            }
        }
        for (id, photo) in &self.open {
            let viewport = ViewportId::from_hash_of(("reference", id));
            let mut window = ViewportBuilder::default()
                .with_title("Clipline · 参考图")
                .with_decorations(false)
                .with_titlebar_shown(false)
                .with_resizable(false)
                .with_taskbar(false)
                .with_transparent(true)
                .with_always_on_top();
            {
                let mut p = photo.lock().unwrap();
                if !p.mounted {
                    p.mounted = true;
                    window = window
                        .with_position(p.bounds.min)
                        .with_inner_size(p.bounds.size())
                        .with_active(p.focus);
                } else if p.focus {
                    ctx.request_repaint_of(viewport);
                }
            }
            let photo = Arc::clone(photo);
            ctx.show_viewport_deferred(viewport, window, move |ctx, _| {
                photo.lock().unwrap().render(ctx);
            });
        }
        result
    }
}

struct Photo {
    image: TextureHandle,
    work: Rect,
    bounds: Rect,
    anchor: Pos2,
    resizing_until: f64,
    initial: Vec2,
    zoom: f32,
    focus: bool,
    mounted: bool,
    closed: bool,
    controls_until: f64,
}

const MIN_SIZE: Vec2 = vec2(174., 76.);

fn fit(image: Vec2, work: Vec2) -> Vec2 {
    let max_size = work * vec2(0.44, 0.55);
    // Preserve aspect, even for long, thin selections and tiny icons.
    image
        * (MIN_SIZE / image)
            .max_elem()
            .max(1.)
            .min((max_size / image).min_elem())
}

fn bounds(work: Rect, center: Pos2, size: Vec2) -> Rect {
    let size = size.round().max(MIN_SIZE).min(work.size());
    let mut origin = (center - size * 0.5).round();
    // Keep the image on the monitor it was dragged to.
    if work.contains(center) {
        origin = origin.clamp(work.min, (work.max - size).max(work.min));
    }
    Rect::from_min_size(origin, size)
}

/// Prefer free space below the desktop line, leaving existing references
/// where the user put them. Stagger windows only if they cannot fit apart.
fn placement(work: Rect, size: Vec2, top: f32, occupied: &[Rect]) -> Rect {
    let center = work.center() + vec2(0., top.min((work.height() - size.y - 36.).max(0.)) * 0.5);
    let side = ((work.width() - size.x) * 0.5 - 24.).max(0.);
    for x in [0., side, -side] {
        let candidate = bounds(work, center + vec2(x, 0.), size);
        if !occupied
            .iter()
            .any(|r| candidate.expand(12.).intersects(*r))
        {
            return candidate;
        }
    }
    bounds(
        work,
        center + Vec2::splat((occupied.len() % 6) as f32 * 36.),
        size,
    )
}

#[derive(Default)]
struct Input {
    steps: f32,
    reset: bool,
    close: bool,
}

impl Input {
    fn read(i: &mut InputState) -> Self {
        let mut cmd = Self {
            close: i.viewport().close_requested(),
            ..Default::default()
        };
        // Consume local shortcuts before egui's shared application zoom.
        i.events.retain(|event| {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            match key {
                Key::Plus | Key::Equals => cmd.steps += 1.,
                Key::Minus => cmd.steps -= 1.,
                Key::Num0 => cmd.reset = true,
                Key::Escape => cmd.close = true,
                Key::W if modifiers.command => cmd.close = true,
                _ => return true,
            }
            false
        });
        let wheel = i.raw_scroll_delta.y;
        if wheel.abs() > 0. {
            cmd.steps += (wheel / 45.).clamp(-1., 1.);
        }
        cmd
    }
}

impl Photo {
    fn new(image: TextureHandle, work: Rect, top: f32, occupied: &[Rect]) -> Self {
        let initial = fit(image.size_vec2(), work.size());
        let bounds = placement(work, initial, top, occupied);
        Self {
            image,
            work,
            initial,
            bounds,
            anchor: bounds.center(),
            resizing_until: 0.,
            zoom: 1.,
            mounted: false,
            closed: false,
            focus: true,
            controls_until: 0.,
        }
    }

    fn render(&mut self, ctx: &Context) {
        let focus = std::mem::take(&mut self.focus);
        if focus {
            ctx.send_viewport_cmd(View::Minimized(false));
            ctx.send_viewport_cmd(View::Focus);
        }
        let (now, actual, hovered) = ctx.input(|i| {
            (
                i.time,
                i.viewport().outer_rect,
                i.pointer.hover_pos().is_some(),
            )
        });
        // Position and size notifications can arrive separately. Only an
        // independent native move should change the next zoom's fixed point.
        if let Some(r) = actual.filter(|r| r.is_positive())
            && now >= self.resizing_until
        {
            if (r.min - self.bounds.min).abs().max_elem() > 1. {
                self.anchor = r.center();
            }
            self.bounds = r;
        }
        let mut input = ctx.input_mut(Input::read);
        if focus || input.reset || input.steps != 0. {
            self.controls_until = now + 1.35;
            ctx.request_repaint_after(Duration::from_millis(1360));
        }
        let id = ctx.viewport_id().0;
        let alpha = motion::fade(
            ctx,
            id.with("controls"),
            hovered || now < self.controls_until,
            0.16,
        );
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let frame = ui.max_rect();
            let p = ui.painter();
            p.rect_filled(frame, 6, WHITE);
            let r = contain(&self.image, frame);
            image(p, &self.image, r);
            p.rect_stroke(
                frame,
                6,
                Stroke::new(1_f32, Color32::from_black_alpha(30)),
                StrokeKind::Inside,
            );
            let drag = ui
                .interact(frame, id.with("move"), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::Grab);
            if drag.drag_started_by(PointerButton::Primary) {
                self.resizing_until = 0.;
                ctx.send_viewport_cmd(View::StartDrag);
            }
            if alpha > 0.001 {
                self.controls(ui, alpha, &mut input);
            }
        });
        if input.close {
            self.closed = true;
            ctx.request_repaint_of(ViewportId::ROOT);
            return;
        }
        let min = (MIN_SIZE / self.initial).min_elem().clamp(0.08, 1.);
        let max = (self.work.size() * 0.96 / self.initial).min_elem().max(1.);
        if input.reset {
            self.zoom = 1.;
        } else if input.steps != 0. {
            self.zoom = (self.zoom * 1.15_f32.powf(input.steps)).clamp(min, max);
        }
        let zoom = motion::glide(ctx, id.with("zoom"), self.zoom, 0.135);
        let next = bounds(self.work, self.anchor, self.initial * zoom);
        if (next.size() - self.bounds.size()).abs().max_elem() >= 1. {
            ctx.send_viewport_cmd(View::InnerSize(next.size()));
            ctx.send_viewport_cmd(View::OuterPosition(next.min));
            self.resizing_until = now + 0.14;
            self.bounds = next;
        }
    }

    fn controls(&self, ui: &Ui, alpha: f32, input: &mut Input) {
        let r = ui.max_rect();
        let bar = center(r.center().x, r.bottom() - 28., 158., 36.);
        let mut p = ui.painter().clone();
        p.set_opacity(alpha);
        shadow(&p, bar, 18);
        p.rect_filled(bar, 18, white(246));
        let y = bar.center().y;
        let id = ui.ctx().viewport_id().0;
        for (idx, (name, offset, width)) in [
            ("minus", -59., 30.),
            ("reset", -16., 54.),
            ("plus", 27., 30.),
            ("x", 59., 30.),
        ]
        .into_iter()
        .enumerate()
        {
            let hit = center(bar.center().x + offset, y, width, 30.);
            let res = area(ui, (id, name), hit, "");
            let t = motion::hover(ui.ctx(), id.with(name), res.hovered());
            let tint = if idx == 3 { RED } else { BLUE };
            p.rect_filled(hit, 15, tint.gamma_multiply(t * 0.10));
            let color = motion::mix(INK, tint, t);
            if idx == 1 {
                centered(
                    &p,
                    hit.center(),
                    &format!("{:.0}%", self.zoom * 100.),
                    13.,
                    color,
                );
            } else {
                icon(&p, name, hit.center(), 17., color);
            }
            if res.clicked() {
                match idx {
                    0 => input.steps -= 1.,
                    1 => input.reset = true,
                    2 => input.steps += 1.,
                    _ => input.close = true,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_fits_tall_and_wide_screenshots_and_keeps_controls_reachable() {
        let work = rect(-1280., 30., 1280., 750.);
        for image in [
            vec2(1., 1.),
            vec2(96., 5000.),
            vec2(9000., 35.),
            vec2(1920., 1080.),
        ] {
            let size = fit(image, work.size());
            assert!((size.x / size.y - image.x / image.y).abs() < 0.0001);
            let first = placement(work, size, 260., &[]);
            assert!(first.top() >= work.top() + 260.);
            for zoom in [0.08, 1., 1.75] {
                let r = bounds(work, work.right_top(), size * zoom);
                assert!(work.contains_rect(r));
                assert!(r.width() >= MIN_SIZE.x && r.height() >= MIN_SIZE.y);
            }
        }
    }

    #[test]
    fn references_avoid_existing_images_and_zoom_around_the_original_center() {
        let work = rect(0., 20., 1440., 880.);
        let wide = fit(vec2(2000., 1327.), work.size());
        let first = placement(work, wide, 0., &[]);
        let second = placement(work, vec2(345., 480.), 0., &[first]);
        assert!(!first.intersects(second));
        assert!(work.contains_rect(second));
        let anchor = first.center();
        for zoom in [1.15, 1.12, 0.93, 0.79, 1.] {
            let r = bounds(work, anchor, wide * zoom);
            assert!(r.center().distance(anchor) < 1.);
        }
        assert_eq!(bounds(work, anchor, wide), first);
    }

    #[test]
    fn reference_shortcuts_do_not_reach_application_zoom() {
        let ctx = Context::default();
        for (key, steps) in [
            (Key::Equals, 1.),
            (Key::Plus, 1.),
            (Key::Minus, -1.),
            (Key::Num0, 0.),
            (Key::Escape, 0.),
            (Key::W, 0.),
        ] {
            let input = RawInput {
                events: vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                }],
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                let action = ctx.input_mut(Input::read);
                assert_eq!(action.steps, steps);
                assert_eq!(action.reset, key == Key::Num0);
                assert_eq!(action.close, matches!(key, Key::Escape | Key::W));
                assert!(!ctx.input(|i| i.key_pressed(key)));
            });
            assert_eq!(ctx.zoom_factor(), 1.);
        }
    }
}
