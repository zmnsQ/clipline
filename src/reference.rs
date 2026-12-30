//! Session-only floating references. Deferred viewports can sleep independently
//! of desktop animation and share the renderer's existing texture atlas.
use crate::{art::*, history::Store, motion, platform};
use egui::{ViewportCommand as View, *};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

pub(crate) mod controls;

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
        for (id, photo) in &self.open {
            platform::desktop::forget_reference(&title(*id));
            let mut photo = photo.lock().unwrap();
            photo.mounted = false;
            photo.grab = None;
            photo.corner = None;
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
                            .map(|(_, p)| p.lock().unwrap().occupied())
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
    foot: Pos2,
    initial: Vec2,
    limits: [f32; 2],
    zoom: f32,
    opacity: f32,
    shown_zoom: f32,
    shown_opacity: f32,
    corner: Option<CornerDrag>,
    grab: Option<Pos2>,
    focus: bool,
    mounted: bool,
    closed: bool,
    controls_until: f64,
    over: bool,
}

const MIN_SIZE: Vec2 = vec2(174., 76.);
const MIN_OPACITY: f32 = 15.;
const FOOTER: f32 = 64.;
const WIDTH: f32 = 438.;

struct CornerDrag {
    from: Pos2,
    zoom: f32,
    axis: Vec2,
}

impl CornerDrag {
    fn at(&self, pos: Pos2) -> f32 {
        self.zoom + (pos - self.from).dot(self.axis) / self.axis.length_sq().max(1.)
    }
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
            foot,
            initial,
            limits: [min, max],
            zoom: 1.,
            shown_zoom: 1.,
            opacity: 100.,
            shown_opacity: 100.,
            corner: None,
            grab: None,
            mounted: false,
            closed: false,
            focus: true,
            controls_until: 0.,
            over: false,
        }
    }

    fn picture(&self, frame: Rect) -> Rect {
        let size = (self.initial * self.shown_zoom).min(frame.size());
        let half = 0.5 * size.x;
        let x = self.foot.x.clamp(
            frame.left() + half,
            (frame.right() - half).max(frame.left() + half),
        );
        Rect::from_center_size(pos2(x, self.foot.y - size.y * 0.5), size)
    }

    fn occupied(&self) -> Rect {
        let frame = Rect::from_min_size(Pos2::ZERO, self.surface.size());
        self.picture(frame)
            .union(self.bar(frame))
            .translate(self.surface.min.to_vec2())
    }

    fn bar(&self, frame: Rect) -> Rect {
        let pad = WIDTH * 0.5 + 6.;
        let x = self.foot.x.clamp(
            frame.left() + pad,
            (frame.right() - pad).max(frame.left() + pad),
        );
        center(x, self.foot.y + 32., WIDTH, 44.)
    }

    // A pin reserves transparent space *above* the picture for zooming.
    // A native title-bar drag can hit the menu bar before the image moves,
    // or consume the release and leave the next gesture without a press.
    // Translate the borderless window directly, including negative origins.
    fn move_picture(&mut self, ctx: &Context, picture: Rect, corners: &[Rect; 4], held: bool) {
        let mut motion = None;
        let mut released = false;
        ctx.input(|i| {
            for event in &i.events {
                match *event {
                    Event::WindowFocused(false) => self.grab = None,
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        ..
                    } => {
                        released = !pressed;
                        if pressed {
                            let body =
                                picture.contains(pos) && !corners.iter().any(|r| r.contains(pos));
                            self.grab = body.then_some(pos);
                            motion = None;
                        }
                    }
                    Event::PointerMoved(pos) if !released => motion = Some(pos),
                    _ => {}
                }
            }
        });
        let Some(grab) = self.grab else { return };
        let live = platform::desktop::reference_drag(ctx);
        // Stop at the last motion before mouse-up, even if the same frame
        // contains more hovering. A lost release outside the view also ends
        // the grab. Never accumulate the window's own motion as a mouse delta.
        let pointer = if released || !held || live.is_some_and(|(_, down)| !down) {
            self.grab = None;
            motion.map(|p| self.surface.min + p.to_vec2())
        } else {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            live.map(|(p, _)| p)
                .or_else(|| motion.map(|p| self.surface.min + p.to_vec2()))
        };
        let Some(pointer) = pointer else { return };
        let target = pointer - grab.to_vec2();
        if (target - self.surface.min).abs().max_elem() * ctx.pixels_per_point() >= 0.5 {
            ctx.send_viewport_cmd(View::OuterPosition(target));
        }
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
        if let Some(r) = actual.filter(|r| r.is_positive()) {
            self.surface = Rect::from_min_size(r.min, self.surface.size());
        }
        let id = ctx.viewport_id().0;
        let mut input = ctx.input_mut(Input::read);
        let frame = ctx.screen_rect();
        let before = self.picture(frame);
        let bar = self.bar(frame);
        let hover = pos.is_some_and(|p| before.contains(p) || bar.contains(p));
        if focus || input.reset || input.steps != 0. {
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
            let corners = self.corners(before);
            ui.interact(before, id.with("move"), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::Grab);
            self.move_picture(ctx, before, &corners, held);
            for (index, hit) in corners.into_iter().enumerate() {
                let res = ui
                    .interact(hit, id.with(("corner", index)), Sense::drag())
                    .on_hover_cursor(if index == 0 || index == 3 {
                        CursorIcon::ResizeNwSe
                    } else {
                        CursorIcon::ResizeNeSw
                    });
                if res.drag_started_by(PointerButton::Primary)
                    && let Some(from) = ctx.input(|i| i.pointer.press_origin())
                {
                    let sign = if index % 2 == 0 { -1. } else { 1. };
                    // The top grips follow the diagonal; pulling the bottom
                    // corners horizontally keeps the lower edge stationary.
                    let axis = vec2(
                        sign * self.initial.x * 0.5,
                        if index < 2 { -self.initial.y } else { 0. },
                    );
                    self.corner = Some(CornerDrag {
                        from,
                        zoom: self.shown_zoom,
                        axis,
                    });
                }
            }
            if let Some(ref corner) = self.corner
                && let Some(point) = ui.input(|i| i.pointer.interact_pos())
            {
                self.zoom = corner.at(point);
            }
            let mut adjusting = self.corner.is_some();
            if !held {
                self.corner = None;
            }
            if alpha > 0.001 {
                adjusting |= self.controls(ui, bar, alpha, &mut input);
                crate::desk::rounded_hits(&mut hits, bar, 22., ctx.pixels_per_point());
            }
            if input.reset {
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
            hits.push(photo);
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
    fn pin_moves_up_after_down_even_with_the_surface_already_at_the_screen_top() {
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
            for zoom in [1., 0.7, 1.] {
                photo.zoom = zoom;
                photo.shown_zoom = zoom;
                let image = photo.picture(frame);
                let bar = photo.bar(frame);
                let at = image.center() + vec2(12., -8.);
                for delta in [
                    vec2(30., 100.),
                    vec2(-30., work.top() + 14. - image.top() - origin.y - 100.),
                ] {
                    assert_eq!(
                        drag_frame(&ctx, &mut photo, origin, vec![press(at, true)]),
                        None
                    );
                    let next = drag_frame(
                        &ctx,
                        &mut photo,
                        origin,
                        vec![Event::PointerMoved(at + delta)],
                    );
                    origin += delta;
                    assert_eq!(next, Some(origin));
                    // The moved window catches up, with no new pointer event.
                    assert_eq!(drag_frame(&ctx, &mut photo, origin, vec![]), None);
                    assert_eq!(
                        drag_frame(&ctx, &mut photo, origin, vec![press(at, false)]),
                        None
                    );
                    assert!(photo.grab.is_none());
                    assert_eq!(photo.bar(frame), bar);
                    assert_eq!(photo.picture(frame), image);
                }
                assert!(origin.y < work.top());
                assert!((photo.occupied().top() - work.top() - 14.).abs() < 0.01);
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
        let delta = vec2(-35., -160.);
        let events = vec![
            press(at, true),
            Event::PointerMoved(at + delta * 0.5),
            Event::PointerMoved(at + delta),
            press(at + delta, false),
            Event::PointerMoved(at + vec2(45., 120.)),
        ];
        assert_eq!(
            drag_frame(&ctx, &mut photo, origin, events),
            Some(origin + delta)
        );
        assert!(photo.grab.is_none());
        assert_eq!(
            drag_frame(&ctx, &mut photo, origin, vec![press(at, true)]),
            None
        );
        assert!(photo.grab.is_some());
        assert_eq!(
            drag_frame(
                &ctx,
                &mut photo,
                origin,
                vec![Event::WindowFocused(false), Event::PointerMoved(at + delta)]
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
