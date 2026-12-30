//! Wake an otherwise sleeping, click-through desktop only when there is
//! something to react to. Keeping this sampler off the render thread avoids
//! swapping a desktop-size transparent framebuffer just to poll a cursor.
use egui::{Context, Pos2, Rect};
use std::{
    sync::{Arc, Mutex, Weak},
    thread,
    time::Duration,
};

#[cfg_attr(windows, path = "approach/windows.rs")]
#[cfg_attr(target_os = "macos", path = "approach/macos.rs")]
#[cfg_attr(target_os = "linux", path = "approach/linux.rs")]
mod native;

#[cfg(any(windows, target_os = "macos"))]
pub(super) use native::drag_pointer;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub pos: Pos2,
    pub down: bool,
    // A drag in progress is only a hint. Files are received exclusively
    // through the system drop handler, after the user lets go.
    pub drag: bool,
}

#[derive(Default)]
struct Zone {
    pet: Pos2,
    radius: f32,
    line: Vec<Rect>,
    at_line: bool,
    last: Option<Sample>,
}
impl Zone {
    fn close(&self, sample: Option<Sample>) -> bool {
        sample.is_some_and(|s| s.pos.distance_sq(self.pet) < self.radius * self.radius)
    }
    fn near_line(&self, point: Option<Pos2>) -> bool {
        point.is_some_and(|pt| self.line.iter().any(|r| r.contains(pt)))
    }
    fn update(&mut self, sample: Option<Sample>) -> (bool, bool) {
        let changed = self.last != sample;
        let near = self.close(sample);
        // The line only needs boundary crossings. Do not speed up this
        // sampler or redraw the desktop for motion between cards.
        let at_line = self.near_line(sample.map(|s| s.pos));
        let notify = at_line != self.at_line || changed && (near || self.close(self.last));
        let moving = changed && (near || self.radius > 0. && sample.is_some_and(|s| s.down));
        self.at_line = at_line;
        self.last = sample;
        (notify, moving)
    }
}

fn run(shared: Weak<Mutex<Zone>>, ctx: Context) {
    // Construct on this thread: platform objects never change threads.
    let mut sensor = native::Sensor::default();
    let mut fast = 0_u8;
    while let Some(zone) = shared.upgrade() {
        let sample = sensor.sample();
        let (notify, moved) = zone.lock().unwrap().update(sample);
        drop(zone);
        if notify {
            ctx.request_repaint_of(egui::ViewportId::ROOT)
        }
        fast = if moved { 5 } else { fast.saturating_sub(1) };
        thread::sleep(Duration::from_millis(if fast > 0 { 33 } else { 125 }));
    }
}

#[derive(Default)]
pub struct Watch(Option<Arc<Mutex<Zone>>>);
impl Watch {
    fn shared(&mut self, ctx: &Context) -> &Mutex<Zone> {
        self.0.get_or_insert_with(|| {
            let state = Arc::new(Mutex::new(Zone::default()));
            let weak = Arc::downgrade(&state);
            let ctx = ctx.clone();
            // If thread creation fails, the pet still reacts to local hover and drops.
            let _ = thread::Builder::new()
                .name("clipline-proximity".into())
                .spawn(move || run(weak, ctx));
            state
        })
    }

    /// Observe the painted geometry without widening the native input mask.
    /// Reuse the pet's sampler even when the pointer is in a transparent gap.
    pub fn track_line(&mut self, ctx: &Context, work: Rect, hits: &[Rect], pet: bool) -> bool {
        if hits.is_empty() {
            if !pet {
                self.0 = None;
            } else if let Some(state) = &self.0 {
                let mut zone = state.lock().unwrap();
                zone.line.clear();
                zone.at_line = false;
            }
            return false;
        }
        let scale = super::desktop::scale(ctx);
        let to_screen = |p: Pos2| (work.min + p.to_vec2()) * scale;
        let (fresh, hover) = ctx.input(|i| {
            let moved = i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. }
                )
            });
            (moved, i.pointer.hover_pos().map(to_screen))
        });
        let mut zone = self.shared(ctx).lock().unwrap();
        if !pet {
            zone.radius = 0.;
        }
        zone.line.clear();
        zone.line.extend(
            hits.iter().map(|r| {
                Rect::from_min_max(to_screen(r.min), to_screen(r.max)).expand(18. * scale)
            }),
        );
        // A fresh local event beats a cached global sample. Otherwise prefer
        // native coordinates: a pass-through window may miss mouseExited.
        let cursor = if fresh {
            hover
        } else {
            zone.last.map(|s| s.pos).or(hover)
        };
        zone.at_line = zone.near_line(cursor);
        zone.at_line
    }

    pub fn sample(&mut self, ctx: &Context, work: Rect, pet: Pos2) -> Option<Sample> {
        let scale = super::desktop::scale(ctx);
        let mut zone = self.shared(ctx).lock().unwrap();
        zone.pet = (work.min + pet.to_vec2()) * scale;
        zone.radius = 280. * scale;
        let mut sample = zone.last?;
        sample.pos = sample.pos / scale - work.min.to_vec2();
        Some(sample)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transparent_margin_wakes_only_on_crossing_and_reuses_the_same_watcher() {
        let ctx = Context::default();
        let work = Rect::from_min_size(egui::pos2(-1200., 26.), egui::vec2(1200., 800.));
        let card = Rect::from_min_size(egui::pos2(200., 60.), egui::vec2(160., 180.));
        let state = Arc::new(Mutex::new(Zone::default()));
        let mut watch = Watch(Some(state.clone()));
        let point = |x| {
            Some(Sample {
                pos: work.min + egui::vec2(x, 125.),
                ..Default::default()
            })
        };
        assert!(!watch.track_line(&ctx, work, &[card], false));
        assert_eq!(state.lock().unwrap().update(point(176.)), (false, false));
        assert_eq!(state.lock().unwrap().update(point(190.)), (true, false));
        assert!(watch.track_line(&ctx, work, &[card], false));
        for x in 190..365 {
            assert_eq!(
                state.lock().unwrap().update(point(x as f32)),
                (false, false)
            );
        }
        assert_eq!(state.lock().unwrap().update(point(388.)), (true, false));
        assert_eq!(state.lock().unwrap().update(point(388.)), (false, false));
        assert!(!watch.track_line(&ctx, work, &[], false));
        assert!(watch.0.is_none());
    }

    #[test]
    fn distant_motion_and_parked_pointer_do_not_wake_renderer() {
        let mut z = Zone {
            pet: Pos2::ZERO,
            radius: 280.,
            ..Default::default()
        };
        let pt = |x| {
            Some(Sample {
                pos: egui::pos2(x, 0.),
                ..Default::default()
            })
        };
        for x in 300..500 {
            assert!(!z.update(pt(x as f32)).0)
        }
        assert!(z.update(pt(140.)).0);
        for _ in 0..1000 {
            assert_eq!(z.update(pt(140.)), (false, false))
        }
        assert!(z.update(pt(400.)).0);
        assert!(!z.update(pt(401.)).0);
    }
}
