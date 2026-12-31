//! Session-only floating references. Deferred viewports can sleep independently
//! of desktop animation and share the renderer's existing texture atlas.
use crate::{art::*, history::Store, motion, platform};
use egui::{ViewportCommand as View, *};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

pub(crate) mod controls;
mod resize;
pub(crate) mod screens;
use platform::desktop::Display;
use resize::{Grip, Resize};

#[derive(Default)]
pub(super) struct Pins {
    pending: Option<(u64, bool)>,
    open: Vec<(u64, Arc<Mutex<Photo>>)>,
}

impl Pins {
    pub fn request(&mut self, id: u64, desktop: bool) {
        self.pending = Some((id, desktop));
    }

    pub fn recenter(&mut self, ctx: &Context, work: Rect) -> Vec<Rect> {
        let mut occupied = Vec::with_capacity(self.open.len());
        let scale = screens::for_work(ctx, &platform::desktop::displays(ctx), work)
            .map_or_else(|| screens::native_scale(ctx), |d| d.scale);
        for (id, photo) in &self.open {
            let mut photo = photo.lock().unwrap();
            photo.scale = scale;
            photo.recenter(work, &occupied);
            occupied.push(photo.occupied());
            ctx.request_repaint_of(ViewportId::from_hash_of(("reference", id)));
        }
        occupied
    }

    pub fn displays_changed(&mut self, ctx: &Context, before: &[Display], after: &[Display]) {
        let mut occupied = Vec::new();
        let mut moving = Vec::new();
        for (id, entry) in &self.open {
            let photo = entry.lock().unwrap();
            if let Some(target) = screens::changed(ctx, before, after, photo.work) {
                moving.push((id, entry, target));
            } else {
                occupied.push(photo.occupied());
            }
        }
        for (id, entry, target) in moving {
            let mut photo = entry.lock().unwrap();
            photo.scale = target.scale;
            photo.recenter(target.work, &occupied);
            occupied.push(photo.occupied());
            ctx.request_repaint_of(ViewportId::from_hash_of(("reference", id)));
        }
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        store: &Store,
    ) -> Result<(), (bool, image::ImageError)> {
        self.open.retain(|(id, p)| {
            let keep = !p.lock().unwrap().closed
                && (store.data.find(*id).is_some() || store.swept_item(*id).is_some());
            if !keep {
                platform::desktop::forget_reference(&title(*id));
            }
            keep
        });
        let mut result = Ok(());
        if let Some((id, desktop)) = self.pending.take() {
            if let Some((_, existing)) = self.open.iter().find(|(key, _)| *key == id) {
                existing.lock().unwrap().focus = true;
            } else {
                match store.image(id, false) {
                    Ok(rgba) => {
                        let (work, scale) = screens::initial(ctx, frame);
                        // A pin can fill one screen. Don't keep a print-size
                        // texture alive when it cannot reveal more detail.
                        let px = work.size() * (scale * ctx.zoom_factor());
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
                            .map(|(_, p)| p.lock().unwrap().occupied())
                            .collect();
                        let top = if desktop {
                            crate::desk::HEIGHT * store.data.rope_scale()
                        } else {
                            0.
                        };
                        let mut photo = Photo::new(image, work, top, &occupied);
                        photo.scale = scale;
                        photo.relocate = cfg!(windows) || screens::to_window(ctx, scale) != 1.;
                        self.open.push((id, Arc::new(Mutex::new(photo))));
                    }
                    Err(e) => result = Err((desktop, e)),
                }
            }
        }
        for (id, photo) in &self.open {
            let title = title(*id);
            let viewport = ViewportId::from_hash_of(("reference", id));
            let mut window = ViewportBuilder::default()
                .with_title(&title)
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
                        .with_position(p.surface.min)
                        .with_inner_size(p.surface.size())
                        .with_active(p.focus);
                } else if p.focus {
                    ctx.request_repaint_of(viewport);
                }
            }
            let photo = Arc::clone(photo);
            ctx.show_viewport_deferred(viewport, window, move |ctx, _| {
                photo.lock().unwrap().render(ctx, &title);
                #[cfg(windows)]
                crate::graphics::present(ctx, true);
            });
        }
        result
    }
}

fn title(id: u64) -> String {
    format!("Clipline · 参考图 #{id}")
}

struct Photo {
    image: TextureHandle,
    // A stable transparent surface contains both the image and its controls.
    // Only these two shapes participate in native hit testing.
    surface: Rect,
    work: Rect,
    scale: f32,
    // Local fixed point and normalized point on the photo used for zoom.
    anchor: Pos2,
    pivot: Vec2,
    pill_x: f32,
    initial: Vec2,
    limits: [f32; 2],
    zoom: f32,
    opacity: f32,
    shown_zoom: f32,
    shown_opacity: f32,
    resize: Option<Resize>,
    grab: Option<Vec2>,
    focus: bool,
    mounted: bool,
    relocate: bool,
    closed: bool,
    controls_until: f64,
    over: bool,
}

const MIN_SIZE: Vec2 = vec2(174., 76.);
const MIN_OPACITY: f32 = 15.;
const FOOTER: f32 = 64.;
const WIDTH: f32 = 438.;
const PILL_INSET: Vec2 = vec2(WIDTH * 0.5 + 6., 28.);

fn pill_center(desired: Pos2, visible: Rect) -> Pos2 {
    let min = visible.min + PILL_INSET;
    desired.clamp(min, (visible.max - PILL_INSET).max(min))
}

// Exponential following stays continuous on repeated shortcuts and when
// reversing a slider. Limit the first dt after an idle viewport wakes up.
fn follow(value: &mut f32, target: f32, dt: f32, tau: f32, tolerance: f32) -> bool {
    if (*value - target).abs() <= tolerance || tau <= 0. {
        *value = target;
        return false;
    }
    *value += (target - *value) * (1. - (-dt.clamp(0.001, 0.035) / tau).exp());
    true
}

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
        let usable = Rect::from_min_max(work.min, work.max - vec2(0., FOOTER));
        let placed = placement(usable, initial, top, occupied);
        let limit = vec2(work.width() * 0.96, placed.bottom() - work.top());
        let max = (limit / initial).min_elem().clamp(1., 6.);
        let min = (MIN_SIZE / initial).min_elem().clamp(0.08, 1.);
        // Allocate just the largest reachable image, with room for the pill.
        // No frame changes, resizes or window recreation during a gesture.
        let extent = initial * max;
        let size = vec2((WIDTH + 16.).max(extent.x), extent.y + FOOTER)
            .ceil()
            .min(work.size());
        let left = (placed.center().x - 0.5 * size.x)
            .round()
            .clamp(work.left(), (work.right() - size.x).max(work.left()));
        let surface = Rect::from_min_size(
            pos2(left, (placed.bottom() + FOOTER - size.y).max(work.top())),
            size,
        );
        let foot = pos2(placed.center().x - left, size.y - FOOTER);
        Self {
            image,
            surface,
            work,
            scale: 1.,
            anchor: foot,
            pivot: vec2(0.5, 1.),
            pill_x: foot.x,
            initial,
            limits: [min, max],
            zoom: 1.,
            shown_zoom: 1.,
            opacity: 100.,
            shown_opacity: 100.,
            resize: None,
            grab: None,
            mounted: false,
            relocate: false,
            closed: false,
            focus: true,
            controls_until: 0.,
            over: false,
        }
    }

    fn picture(&self, frame: Rect) -> Rect {
        let size = (self.initial * self.shown_zoom).min(frame.size());
        let mut start = self.anchor - size * self.pivot;
        // When a side is offscreen, zoom away from the edge still in view.
        // The clipped part can extend beyond the transparent canvas, too.
        if self.pivot.x == 0.5 {
            start.x = start
                .x
                .clamp(frame.left(), (frame.right() - size.x).max(frame.left()));
        }
        // If the top edge is already out of view, keep the bottom edge
        // and slider reachable even when the user magnifies the picture.
        if self.surface.top() >= self.work.top() || self.pivot.y == 0. {
            start.y = start
                .y
                .clamp(frame.top(), (frame.bottom() - size.y).max(frame.top()));
        }
        Rect::from_min_size(start, size)
    }

    fn recenter(&mut self, work: Rect, occupied: &[Rect]) {
        // Recover the visible photo, not the often much larger blank canvas.
        self.work = work;
        self.grab = None;
        self.resize = None;
        self.relocate = true;
        let usable = Rect::from_min_max(work.min, work.max - vec2(0., FOOTER));
        // A disconnected larger screen may have allowed a much bigger photo.
        let fits = (usable.size() / self.initial)
            .min_elem()
            .max(self.limits[0]);
        self.zoom = self.zoom.min(fits);
        self.shown_zoom = self.shown_zoom.min(fits);
        let size = self.initial * self.shown_zoom;
        let slot = placement(usable, size, 0., occupied);
        let center = slot.center().clamp(
            usable.min + size * 0.5,
            (usable.max - size * 0.5).max(usable.min + size * 0.5),
        );
        let origin = self.place_drag(center + vec2(0., size.y * 0.5), size);
        self.surface = Rect::from_min_size(origin, self.surface.size());
    }

    fn occupied(&self) -> Rect {
        let frame = Rect::from_min_size(Pos2::ZERO, self.surface.size());
        self.picture(frame)
            .union(self.bar(frame))
            .translate(self.surface.min.to_vec2())
    }

    fn bar(&self, frame: Rect) -> Rect {
        let visible = frame.intersect(self.work.translate(-self.surface.min.to_vec2()));
        let dy = if self.pivot.y == 0. { -32. } else { 32. };
        let c = pill_center(pos2(self.pill_x, self.anchor.y + dy), visible);
        center(c.x, c.y, WIDTH, 44.)
    }

    // Position the picture and the controls in desktop points first. Slide
    // the fixed-size transparent canvas under them, without moving the point
    // held by the cursor or forcing a window resize on every drag event.
    fn place_drag(&mut self, bottom: Pos2, size: Vec2) -> Pos2 {
        let work = self.work;
        let photo = Rect::from_min_size(bottom - vec2(size.x * 0.5, size.y), size);
        let above = photo.bottom() + 60. > work.bottom();
        let x = if photo.left() < work.left() {
            1.
        } else if photo.right() > work.right() {
            0.
        } else {
            0.5
        };
        self.pivot = vec2(x, if above { 0. } else { 1. });
        let visible = work.intersect(photo);
        let pill = pill_center(
            pos2(
                if self.resize.is_some() && visible.is_positive() {
                    // Hold the toolbar steady only while it still fits with the
                    // visible pixels. At maximum zoom the grip, not the toolbar,
                    // owns the anchor.
                    let room = (self.surface.width() - PILL_INSET.x - visible.width() * 0.5)
                        .clamp(0., visible.width() * 0.5);
                    let mid = visible.center().x;
                    (self.surface.left() + self.pill_x).clamp(mid - room, mid + room)
                } else if visible.is_positive() {
                    visible.center().x
                } else {
                    bottom.x
                },
                if above {
                    photo.top() - 32.
                } else {
                    photo.bottom() + 32.
                },
            ),
            work,
        );
        let canvas = self.surface.size();
        let preferred = if self.resize.is_some() {
            self.surface.min
        } else {
            pos2(
                (bottom.x - canvas.x * 0.5).round(),
                if above {
                    photo.top() - FOOTER
                } else {
                    (bottom.y + FOOTER - canvas.y)
                        .max(work.top())
                        .min(photo.top())
                },
            )
        };
        // Clamp the canvas, never the picture. If their union is wider
        // than the canvas, give the full control strip priority over pixels
        // already outside the display.
        let strip = Rect::from_center_size(pill, PILL_INSET * 2.);
        let slot = strip.union(photo);
        let origin = preferred
            .clamp((slot.max - canvas).min(slot.min), slot.min)
            .clamp(strip.max - canvas, strip.min.max(strip.max - canvas));
        self.anchor = photo.min + size * self.pivot - origin.to_vec2();
        self.pill_x = pill.x - origin.x;
        origin
    }

    fn move_picture(&mut self, ctx: &Context, picture: Rect, held: bool) -> bool {
        let mut motion = None;
        let mut released = false;
        let origin = self.surface.min.to_vec2();
        ctx.input(|i| {
            for event in &i.events {
                match *event {
                    Event::WindowFocused(false) => {
                        self.grab = None;
                        self.resize = None;
                    }
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        ..
                    } => {
                        released = !pressed;
                        if pressed {
                            let bar = self.bar(i.screen_rect());
                            let on_photo = picture.contains(pos) && !bar.contains(pos);
                            self.resize =
                                Grip::hit(picture, pos).filter(|_| on_photo).map(|grip| {
                                    self.zoom = self.shown_zoom;
                                    Resize::new(
                                        grip,
                                        pos + origin,
                                        picture.translate(origin),
                                        self.shown_zoom,
                                    )
                                });
                            let handle = bar.left_center() + vec2(184., 0.);
                            let grip = Rect::from_center_size(handle, vec2(49., 36.)).contains(pos);
                            self.grab = ((on_photo && self.resize.is_none()) || grip)
                                .then(|| pos - picture.center_bottom());
                            motion = None;
                        } else if self.resize.is_some() {
                            motion = Some(pos);
                        }
                    }
                    Event::PointerMoved(pos) if !released => motion = Some(pos),
                    _ => {}
                }
            }
        });
        let resize = self.resize;
        if self.grab.is_none() && resize.is_none() {
            return false;
        }
        let live = platform::desktop::reference_drag(ctx);
        let ratio = screens::to_window(ctx, self.scale);
        let ended = released || !held || live.is_some_and(|(_, down)| !down);
        let local = motion.map(|p| self.surface.min * ratio + p.to_vec2());
        let pointer = if ended {
            local
        } else {
            ctx.set_cursor_icon(resize.map_or(CursorIcon::Grabbing, |r| r.grip.cursor()));
            live.map(|(p, _)| p).or(local)
        };
        if let Some(pointer) = pointer {
            let target = if let Some(resize) = resize {
                // Keep the press display's coordinate space until mouse-up.
                let (zoom, photo) = resize.at(pointer / ratio, self.initial, self.limits);
                self.zoom = zoom;
                self.shown_zoom = zoom;
                self.place_drag(photo.center_bottom(), photo.size())
            } else {
                let (work, scale, pointer) = screens::drag(ctx, pointer, self.work, self.scale);
                self.work = work;
                self.scale = scale;
                self.place_drag(pointer - self.grab.unwrap(), picture.size())
            };
            let shift = target - self.surface.min;
            if shift.abs().max_elem() * ctx.pixels_per_point() >= 0.5 {
                self.surface = Rect::from_min_size(target, self.surface.size());
                ctx.send_viewport_cmd(View::OuterPosition(
                    target * screens::to_window(ctx, self.scale),
                ));
            } else {
                self.anchor += shift;
                self.pill_x += shift.x;
            }
        }
        if ended {
            self.grab = None;
            self.resize = None;
        }
        resize.is_some()
    }

    fn render(&mut self, ctx: &Context, title: &str) {
        let focus = std::mem::take(&mut self.focus);
        if focus {
            ctx.send_viewport_cmd(View::Minimized(false));
            ctx.send_viewport_cmd(View::Focus);
        }
        let pos = platform::desktop::reference_pointer(ctx, title);
        let (now, dt, actual, held) = ctx.input(|i| {
            (
                i.time,
                i.stable_dt,
                i.viewport().inner_rect,
                i.pointer.primary_down(),
            )
        });
        let ratio = screens::to_window(ctx, self.scale);
        let relocating = std::mem::take(&mut self.relocate);
        if relocating {
            ctx.send_viewport_cmd(View::Minimized(false));
            ctx.send_viewport_cmd(View::OuterPosition(self.surface.min * ratio));
            ctx.request_repaint();
        } else if let Some(r) = actual.filter(|r| r.is_positive()) {
            self.surface = Rect::from_min_size(r.min / ratio, self.surface.size());
        }
        let id = ctx.viewport_id().0;
        let mut input = ctx.input_mut(Input::read);
        let frame = ctx.screen_rect();
        let before = self.picture(frame);
        let bar = self.bar(frame);
        let shown = before
            .translate(self.surface.min.to_vec2())
            .intersect(self.work);
        // Keep a handle available when there is too little image to grab.
        let hover = shown.size().min_elem() < 24.
            || pos.is_some_and(|p| before.contains(p) || bar.contains(p));
        if focus || relocating || input.reset || input.steps != 0. {
            self.controls_until = now + 1.35;
        } else if self.over && !hover {
            // Keep controls alive while crossing the click-through gap.
            self.controls_until = self.controls_until.max(now + 0.48);
        }
        self.over = hover;
        if !hover && now < self.controls_until {
            ctx.request_repaint_after(Duration::from_secs_f64(self.controls_until - now));
        }
        let alpha = motion::fade(
            ctx,
            id.with("controls"),
            hover || held || now < self.controls_until,
            0.16,
        );
        let mut hits = Vec::new();
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let cursor = pos
                .and_then(|p| Grip::hit(before, p))
                .map_or(CursorIcon::Grab, Grip::cursor);
            ui.interact(before, id.with("move"), Sense::click_and_drag())
                .on_hover_cursor(cursor);
            let direct = self.move_picture(ctx, before, held);
            let bar = self.bar(frame);
            let mut adjusting = false;
            if alpha > 0.001 {
                adjusting |= self.controls(ui, bar, alpha, &mut input);
                crate::desk::rounded_hits(&mut hits, bar, 22., ctx.pixels_per_point());
            }
            if direct {
                self.zoom = self.shown_zoom;
            } else if input.reset {
                self.zoom = 1.;
            } else if input.steps != 0. {
                self.zoom *= 1.15_f32.powf(input.steps);
            }
            self.zoom = self.zoom.clamp(self.limits[0], self.limits[1]);
            let tau = if !motion::enabled(ctx) {
                0.
            } else if adjusting {
                0.016
            } else {
                0.052
            };
            let resizing = follow(&mut self.shown_zoom, self.zoom, dt, tau, 0.00025);
            let fading = follow(&mut self.shown_opacity, self.opacity, dt, tau, 0.07);
            if resizing || fading {
                ctx.request_repaint();
            }
            let photo = self.picture(frame);
            let min_bottom = (self.initial.y * self.shown_zoom).min(frame.height());
            if !held
                && self.surface.top() >= self.work.top()
                && self.pivot.y == 1.
                && self.anchor.y < min_bottom
            {
                // A slider can expand the picture past the old
                // footer. Settle below it only after the pointer is released.
                follow(&mut self.anchor.y, min_bottom, dt, tau, 0.25);
                ctx.request_repaint();
            }
            let hit = photo.intersect(frame);
            if hit.is_positive() {
                hits.push(hit);
            }
            let mut p = ui.painter().clone();
            p.set_opacity(self.shown_opacity / 100.);
            image(&p, &self.image, photo);
            p.rect_stroke(
                photo,
                1,
                Stroke::new(1_f32, Color32::from_black_alpha(30)),
                StrokeKind::Inside,
            );
            if alpha > 0.001 && photo.size().min_elem() >= 25. {
                let p = ui.painter();
                for hit in self.corners(photo) {
                    p.circle_filled(hit.center(), 4., WHITE.gamma_multiply(alpha));
                    p.circle_stroke(
                        hit.center(),
                        3.7,
                        Stroke::new(1.2_f32, BLUE.gamma_multiply(alpha)),
                    );
                }
            }
        });
        if input.close {
            self.closed = true;
            ctx.request_repaint_of(ViewportId::ROOT);
        } else {
            platform::desktop::reference_mask(ctx, title, &hits);
        }
    }

    fn corners(&self, photo: Rect) -> [Rect; 4] {
        let size = photo.size().min_elem().min(36.) * 0.48;
        let r = photo.shrink(size * 0.5);
        [
            r.left_top(),
            r.right_top(),
            r.left_bottom(),
            r.right_bottom(),
        ]
        .map(|c| Rect::from_center_size(c, Vec2::splat(size)))
    }
}

#[cfg(test)]
mod tests {
    mod resize;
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
    fn unplug_only_recovers_references_owned_by_the_lost_display() {
        let ctx = Context::default();
        let old = [
            screens::monitor("main", rect(0., 0., 1440., 900.)),
            screens::monitor("left", rect(-1920., 0., 1920., 1080.)),
        ];
        let mut pins = Pins::default();
        for (index, display) in old.iter().enumerate() {
            let image = ctx.load_texture(
                "pin",
                ColorImage::filled([300, 180], WHITE),
                TextureOptions::LINEAR,
            );
            let mut photo = Photo::new(image, display.work, 0., &[]);
            let size = photo.surface.size();
            let origin = photo.place_drag(
                display.work.right_bottom() + vec2(800., 800.),
                photo.initial,
            );
            photo.surface = Rect::from_min_size(origin, size);
            pins.open.push((index as u64, Arc::new(Mutex::new(photo))));
        }
        let original = pins.open[0].1.lock().unwrap().occupied();
        assert!(!old[0].work.contains_rect(original));
        pins.displays_changed(&ctx, &old, &old[..1]);
        assert_eq!(pins.open[0].1.lock().unwrap().occupied(), original);
        let recovered = pins.open[1].1.lock().unwrap();
        assert!(old[0].work.contains_rect(recovered.occupied()));
        assert!(recovered.relocate);
    }

    #[test]
    fn reset_recovers_offscreen_pixels_and_controls_without_changing_the_view() {
        let ctx = Context::default();
        let img = ctx.load_texture(
            "pin",
            ColorImage::filled([350, 240], WHITE),
            TextureOptions::LINEAR,
        );
        let old = rect(0., 25., 1600., 875.);
        let work = rect(-1440., -44., 1440., 820.);
        let mut photo = Photo::new(img, old, 0., &[]);
        photo.zoom = 1.15;
        photo.shown_zoom = photo.zoom;
        photo.opacity = 62.;
        let frame = Rect::from_min_size(Pos2::ZERO, photo.surface.size());
        for target in [pos2(-900., -700.), pos2(3200., 2100.)] {
            let origin = photo.place_drag(target, photo.picture(frame).size());
            photo.surface = Rect::from_min_size(origin, frame.size());
            photo.grab = Some(vec2(30., 40.));
            photo.recenter(work, &[]);
            assert!(work.contains_rect(photo.occupied()));
            assert!(photo.relocate && photo.grab.is_none());
            assert_eq!((photo.zoom, photo.opacity), (1.15, 62.));
        }
    }

    #[test]
    fn zoom_eases_through_intermediate_frames_without_native_window_resizes() {
        let ctx = Context::default();
        let img = ctx.load_texture(
            "test",
            ColorImage::filled([300, 200], WHITE),
            TextureOptions::LINEAR,
        );
        let mut photo = Photo::new(img, rect(-1440., 25., 1440., 875.), 0., &[]);
        let surface = photo.surface;
        let frame = Rect::from_min_size(Pos2::ZERO, surface.size());
        let bar = photo.bar(frame);
        let initial = photo.picture(frame);
        let mut step = |i, events| {
            let input = RawInput {
                time: Some(i as f64 / 60.),
                screen_rect: Some(frame),
                events,
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| photo.render(ctx, "test-pin-zoom"));
            assert!(
                !out.viewport_output
                    .values()
                    .flat_map(|v| &v.commands)
                    .any(|v| matches!(
                        v,
                        View::StartDrag | View::InnerSize(_) | View::OuterPosition(_)
                    ))
            );
            assert_eq!(bar, photo.bar(frame));
            assert_eq!(surface, photo.surface);
            let image = photo.picture(frame);
            assert!(frame.contains_rect(image) && frame.contains_rect(bar));
            assert!((image.bottom() - initial.bottom()).abs() < 0.01);
            assert!(image.bottom() < bar.top());
            image.width()
        };
        step(0, vec![]);
        let key = Event::Key {
            key: Key::Plus,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let mut w = step(1, vec![key]);
        assert!(w > initial.width() && w < initial.width() * 1.15);
        for i in 2..=36 {
            let next = step(i, vec![]);
            assert!(next >= w);
            w = next;
        }
        assert!((w - initial.width() * 1.15).abs() < 0.01);
        let at = bar.left_center() + vec2(225., 0.);
        step(37, vec![Event::PointerMoved(at), press(at, true)]);
        step(38, vec![press(at, false)]);
        for i in 39..=70 {
            w = step(i, vec![]);
        }
        assert_eq!(w, initial.width());
    }

    fn press(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn drag_frame(
        ctx: &Context,
        photo: &mut Photo,
        origin: Pos2,
        events: Vec<Event>,
    ) -> Option<Pos2> {
        let size = photo.surface.size();
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .inner_rect = Some(Rect::from_min_size(origin, size));
        let out = ctx.run(input, |ctx| photo.render(ctx, "test-pin-move"));
        let mut target = None;
        for cmd in out.viewport_output.values().flat_map(|v| &v.commands) {
            match cmd {
                View::OuterPosition(pos) => assert!(target.replace(*pos).is_none()),
                View::StartDrag | View::InnerSize(_) => panic!("unexpected native drag/resize"),
                _ => {}
            }
        }
        target
    }

    #[test]
    fn pin_reaches_the_top_even_when_the_window_manager_refuses_negative_padding() {
        let ctx = Context::default();
        motion::set_enabled(&ctx, false);
        let img = ctx.load_texture(
            "pin",
            ColorImage::filled([300, 180], WHITE),
            TextureOptions::LINEAR,
        );
        for work in [rect(0., 26., 1440., 880.), rect(-1440., -874., 1440., 880.)] {
            let mut photo = Photo::new(img.clone(), work, 0., &[]);
            let mut origin = photo.surface.min;
            let frame = Rect::from_min_size(Pos2::ZERO, photo.surface.size());
            assert_eq!(origin.y, work.top());
            for zoom in [1., 0.7, 1.25, 1.] {
                photo.zoom = zoom;
                photo.shown_zoom = zoom;
                let offset = vec2(12., -8.);
                let grip = photo.picture(frame).center() + offset;
                assert_eq!(
                    drag_frame(&ctx, &mut photo, origin, vec![press(grip, true)]),
                    None
                );
                // Continuous reversals, including several steps inside the
                // transparent canvas with no native window movement at all.
                for top in [450., 128., 35., 0., 182., 9.] {
                    let before = photo.picture(frame);
                    let destination = work.min + vec2(612. + top * 0.25, top);
                    let cursor = destination + before.size() * 0.5 + offset;
                    let local = cursor - origin.to_vec2();
                    let next =
                        drag_frame(&ctx, &mut photo, origin, vec![Event::PointerMoved(local)]);
                    origin = next.unwrap_or(origin);
                    // Model AppKit clamping the frame to this screen's menu bar.
                    origin.y = origin.y.max(work.top());
                    assert_eq!(drag_frame(&ctx, &mut photo, origin, vec![]), None);
                    let after = photo.picture(frame);
                    assert!((after.size() - before.size()).length() < 0.01);
                    assert!((after.min + origin.to_vec2()).distance(destination) < 0.01);
                    assert!(after.bottom() < photo.bar(frame).top());
                    assert!(frame.contains_rect(after) && frame.contains_rect(photo.bar(frame)));
                }
                let end = photo.picture(frame).center() + offset;
                assert_eq!(
                    drag_frame(&ctx, &mut photo, origin, vec![press(end, false)]),
                    None
                );
                assert!(photo.grab.is_none());
            }
        }
    }

    #[test]
    fn a_single_grab_can_cross_the_menu_bar_and_return_from_a_higher_display() {
        let ctx = Context::default();
        motion::set_enabled(&ctx, false);
        let img = ctx.load_texture(
            "pin",
            ColorImage::filled([300, 180], WHITE),
            TextureOptions::LINEAR,
        );
        let mut photo = Photo::new(img, rect(0., 26., 1440., 880.), 0., &[]);
        let mut origin = photo.surface.min;
        let frame = Rect::from_min_size(Pos2::ZERO, photo.surface.size());
        let offset = vec2(162., 110.);
        let at = photo.picture(frame).min + offset;
        drag_frame(&ctx, &mut photo, origin, vec![press(at, true)]);
        // First move the top of the image offscreen with the pointer still
        // on the primary display. Then take the pointer across as well.
        for y in [26., 0., -48., -108., -125., -440., -99., -6., 74., 377.] {
            let cursor = pos2(488., y) + offset;
            photo.work = rect(0., if cursor.y < 0. { -874. } else { 26. }, 1440., 880.);
            let local = cursor - origin.to_vec2();
            let next = drag_frame(&ctx, &mut photo, origin, vec![Event::PointerMoved(local)]);
            origin = next.unwrap_or(origin);
            if y < 0. {
                assert!(origin.y < 0.);
            }
            assert_eq!(drag_frame(&ctx, &mut photo, origin, vec![]), None);
            let picture = photo.picture(frame);
            assert!((picture.min + offset + origin.to_vec2()).distance(cursor) < 0.01);
            assert!(frame.contains_rect(picture));
            assert!(photo.grab.is_some());
        }
        let end = photo.picture(frame).min + offset;
        drag_frame(&ctx, &mut photo, origin, vec![press(end, false)]);
        assert!(photo.grab.is_none());
    }

    #[test]
    fn zoom_at_the_menu_bar_preserves_the_slider_until_release() {
        let ctx = Context::default();
        motion::set_enabled(&ctx, false);
        let img = ctx.load_texture(
            "pin",
            ColorImage::filled([300, 180], WHITE),
            TextureOptions::LINEAR,
        );
        let mut photo = Photo::new(img, rect(0., 25., 1440., 875.), 0., &[]);
        let origin = photo.surface.min;
        let frame = Rect::from_min_size(Pos2::ZERO, photo.surface.size());
        let grip = photo.picture(frame).center();
        drag_frame(&ctx, &mut photo, origin, vec![press(grip, true)]);
        let top = pos2(grip.x, 90.);
        assert_eq!(
            drag_frame(&ctx, &mut photo, origin, vec![Event::PointerMoved(top)]),
            None
        );
        drag_frame(&ctx, &mut photo, origin, vec![press(top, false)]);
        let bar = photo.bar(frame);
        let knob = bar.left_center() + vec2(61., 0.);
        let moved = knob + vec2(52., 0.);
        drag_frame(
            &ctx,
            &mut photo,
            origin,
            vec![Event::PointerMoved(knob), press(knob, true)],
        );
        drag_frame(&ctx, &mut photo, origin, vec![Event::PointerMoved(moved)]);
        assert!(photo.shown_zoom > 1. && photo.grab.is_none());
        assert_eq!(photo.bar(frame), bar);
        assert!(frame.contains_rect(photo.picture(frame)));
        drag_frame(&ctx, &mut photo, origin, vec![press(moved, false)]);
        drag_frame(&ctx, &mut photo, origin, vec![]);
        assert!(photo.picture(frame).bottom() < photo.bar(frame).top());
        assert!(frame.contains_rect(photo.bar(frame)));
    }

    #[test]
    fn only_the_controls_are_constrained_when_the_photo_leaves_a_display() {
        let ctx = Context::default();
        let image = ctx.load_texture(
            "pin",
            ColorImage::filled([300, 180], WHITE),
            TextureOptions::LINEAR,
        );
        for work in [rect(0., 26., 1440., 820.), rect(-1600., -800., 1600., 755.)] {
            let mut pin = Photo::new(image.clone(), work, 0., &[]);
            let frame = Rect::from_min_size(Pos2::ZERO, pin.surface.size());
            for zoom in [1., pin.limits[0], pin.limits[1]] {
                let size = pin.initial * zoom;
                let strip = size.min(Vec2::splat(40.)) * 0.8;
                for x in [
                    work.left() - size.x + strip.x,
                    work.center().x - size.x * 0.5,
                    work.right() - strip.x,
                ] {
                    for y in [
                        work.top() - size.y + strip.y,
                        work.center().y - size.y * 0.5,
                        work.bottom() - strip.y,
                    ] {
                        pin.shown_zoom = zoom;
                        let intended = Rect::from_min_size(pos2(x, y), size);
                        let origin = pin.place_drag(intended.center_bottom(), size);
                        pin.surface = Rect::from_min_size(origin, frame.size());
                        let bar = pin.bar(frame);
                        let photo = pin.picture(frame);
                        let pos = origin.to_vec2();
                        assert!((photo.min + pos).distance(intended.min) < 0.01);
                        assert!(frame.contains_rect(bar) && work.contains_rect(bar.translate(pos)));
                        assert!(
                            pin.surface
                                .expand(0.01)
                                .contains_rect(intended.intersect(work))
                        );
                        assert!(bar.bottom() < photo.top() || bar.top() > photo.bottom());
                        for next in [pin.limits[0], 1., pin.limits[1]] {
                            pin.shown_zoom = next;
                            assert_eq!(bar, pin.bar(frame));
                            let visible = pin.picture(frame).translate(pos).intersect(work);
                            assert!(visible.is_positive());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fast_pin_drag_stops_at_release_or_focus_loss() {
        let ctx = Context::default();
        let img = ctx.load_texture(
            "pin",
            ColorImage::filled([300, 180], WHITE),
            TextureOptions::LINEAR,
        );
        let mut photo = Photo::new(img, rect(0., 26., 1440., 880.), 0., &[]);
        let origin = photo.surface.min;
        let frame = Rect::from_min_size(Pos2::ZERO, photo.surface.size());
        let picture = photo.picture(frame);
        let at = picture.center();
        for start in [
            photo.bar(frame).center(),
            picture.left_top() + vec2(5., 5.),
            pos2(4., 3.),
        ] {
            assert_eq!(
                drag_frame(
                    &ctx,
                    &mut photo,
                    origin,
                    vec![
                        press(start, true),
                        Event::PointerMoved(at),
                        press(at, false),
                    ]
                ),
                None
            );
        }
        // The same-frame corner drag above now scales, keeping the far corner
        // stationary. Start the body drag from the new center, not the grip.
        let resized = photo.picture(frame);
        assert!(resized.width() < picture.width());
        assert!(resized.right_bottom().distance(picture.right_bottom()) < 0.01);
        let at = resized.center();
        let delta = vec2(-35., -160.);
        let events = vec![
            press(at, true),
            Event::PointerMoved(at + delta * 0.5),
            Event::PointerMoved(at + delta),
            press(at + delta, false),
            Event::PointerMoved(at + vec2(45., 120.)),
        ];
        let next = drag_frame(&ctx, &mut photo, origin, events).unwrap();
        let local = photo.picture(frame).center();
        let placed = local + next.to_vec2();
        assert!(placed.distance(origin + at.to_vec2() + delta) < 0.01);
        assert!(photo.grab.is_none());
        assert_eq!(
            drag_frame(&ctx, &mut photo, next, vec![press(local, true)]),
            None
        );
        assert!(photo.grab.is_some());
        assert_eq!(
            drag_frame(
                &ctx,
                &mut photo,
                next,
                vec![
                    Event::WindowFocused(false),
                    Event::PointerMoved(local + delta)
                ]
            ),
            None
        );
        assert!(photo.grab.is_none());
    }

    #[test]
    fn both_sliders_and_the_corner_grips_keep_the_pill_fixed() {
        let ctx = Context::default();
        motion::set_enabled(&ctx, false);
        let img = ctx.load_texture(
            "test",
            ColorImage::filled([300, 200], WHITE),
            TextureOptions::LINEAR,
        );
        let mut photo = Photo::new(img, rect(0., 0., 1280., 720.), 0., &[]);
        let frame = Rect::from_min_size(Pos2::ZERO, photo.surface.size());
        let bar = photo.bar(frame);
        let at = |x| bar.left_center() + vec2(x, 0.);
        let mut step = |events| {
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(frame),
                    events,
                    ..Default::default()
                },
                |ctx| photo.render(ctx, "test-pin-controls"),
            );
            assert!(
                !out.viewport_output
                    .values()
                    .flat_map(|v| &v.commands)
                    .any(|v| matches!(
                        v,
                        View::StartDrag | View::InnerSize(_) | View::OuterPosition(_)
                    ))
            );
            assert_eq!(bar, photo.bar(frame));
            (photo.shown_zoom, photo.shown_opacity, photo.picture(frame))
        };
        let high = at(347.);
        step(vec![Event::PointerMoved(high)]);
        step(vec![press(high, true)]);
        let low = at(278.);
        let (zoom, opacity, _) = step(vec![Event::PointerMoved(low)]);
        assert_eq!((zoom, opacity), (1., MIN_OPACITY));
        step(vec![press(low, false)]);
        let reset = at(372.);
        step(vec![Event::PointerMoved(reset), press(reset, true)]);
        assert_eq!(step(vec![press(reset, false)]).1, 100.);
        let first = at(73.);
        let last = at(108.);
        step(vec![Event::PointerMoved(first), press(first, true)]);
        let (zoom, opacity, image) = step(vec![Event::PointerMoved(last)]);
        assert!(zoom > 1. && opacity == 100.);
        step(vec![press(last, false)]);
        let grip = image.left_top() + vec2(8., 8.);
        step(vec![Event::PointerMoved(grip), press(grip, true)]);
        let smaller = step(vec![Event::PointerMoved(grip + vec2(30., 30.))]);
        assert!(smaller.0 < zoom);
        assert_eq!(smaller.1, 100.);
    }

    #[test]
    fn opacity_ramps_continuously_and_reverses_without_a_jump() {
        let mut value = 100.;
        for _ in 0..4 {
            let previous = value;
            assert!(follow(&mut value, MIN_OPACITY, 1. / 60., 0.052, 0.07));
            assert!(value < previous && value > MIN_OPACITY);
        }
        let previous = value;
        assert!(follow(&mut value, 100., 1. / 60., 0.052, 0.07));
        assert!(value > previous && value < 100.);
        assert!(!follow(&mut value, MIN_OPACITY, 0.16, 0., 0.07));
        assert_eq!(value, MIN_OPACITY);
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
