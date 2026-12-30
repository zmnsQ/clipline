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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub pos: Pos2,
    pub down: bool,
    // A drag in progress is only a hint. Files are received exclusively
    // through the system drop handler, after the user lets go.
    pub drag: bool,
}

struct Zone {
    pet: Pos2,
    radius: f32,
    last: Option<Sample>,
}
impl Zone {
    fn close(&self, sample: Option<Sample>) -> bool {
        sample.is_some_and(|s| s.pos.distance_sq(self.pet) < self.radius * self.radius)
    }
    fn update(&mut self, sample: Option<Sample>) -> (bool, bool) {
        let near = self.close(sample);
        let notify = (near || self.close(self.last)) && self.last != sample;
        let moving = (near || sample.is_some_and(|s| s.down)) && self.last != sample;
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
            ctx.request_repaint()
        }
        fast = if moved { 5 } else { fast.saturating_sub(1) };
        thread::sleep(Duration::from_millis(if fast > 0 { 33 } else { 125 }));
    }
}

#[derive(Default)]
pub struct Watch(Option<Arc<Mutex<Zone>>>);
impl Watch {
    pub fn sample(&mut self, ctx: &Context, work: Rect, pet: Pos2) -> Option<Sample> {
        let scale = super::desktop::scale(ctx);
        let center = (work.min + pet.to_vec2()) * scale;
        let radius = 280. * scale;
        let state = self.0.get_or_insert_with(|| {
            let state = Arc::new(Mutex::new(Zone {
                pet: center,
                radius,
                last: None,
            }));
            let weak = Arc::downgrade(&state);
            let ctx = ctx.clone();
            // If thread creation fails, the pet still reacts to local hover and drops.
            let _ = thread::Builder::new()
                .name("clipline-proximity".into())
                .spawn(move || run(weak, ctx));
            state
        });
        let mut zone = state.lock().unwrap();
        zone.pet = center;
        zone.radius = radius;
        let mut sample = zone.last?;
        sample.pos = sample.pos / scale - work.min.to_vec2();
        Some(sample)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distant_motion_and_parked_pointer_do_not_wake_renderer() {
        let mut z = Zone {
            pet: Pos2::ZERO,
            radius: 280.,
            last: None,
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
