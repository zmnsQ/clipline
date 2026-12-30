//! Quota changes get one short, local reaction. They never take focus or
//! replace a delivery, a game, a menu, or a sleeping pet's pose.
use super::*;
use crate::quota::{Alert, AlertKind};

const DURATION: f32 = 5.4;
const HEIGHT: f32 = 56.;

pub(in crate::desk) struct Reminder {
    alert: Alert,
    start: f64,
    pub(in crate::desk) bounds: Rect,
}

fn placement(screen: Rect, pet: Pos2, width: f32, height: f32, expanded: bool) -> Rect {
    let space = screen.shrink(6.);
    let width = width.min(space.width().max(1.));
    let side = if pet.x > screen.center().x { -1. } else { 1. };
    let clearance = if expanded { 126. } else { 76. };
    let wanted = if pet.y - clearance - height >= space.top() {
        pet - vec2(0., clearance + height * 0.5)
    } else {
        pet + vec2(side * (width * 0.5 + clearance), -33.)
    };
    let half = vec2(width, height) * 0.5;
    let min = space.min + half;
    Rect::from_center_size(wanted.clamp(min, (space.max - half).max(min)), 2. * half)
}

impl Reminder {
    pub(super) fn react(&self, pose: &mut pet::Pose, now: f64) {
        let t = (now - self.start) as f32;
        let attention = pulse(t, 0., 1.12);
        let glance = pulse(t, 0.12, 0.64);
        let bob = pulse(t, 0.16, 0.52);
        match self.alert.kind {
            AlertKind::Low => {
                pose.look += vec2(-0.7 * attention, 0.94 * glance);
                pose.wag -= 1.55 * attention;
            }
            AlertKind::Soon | AlertKind::Scheduled => {
                pose.look += vec2(0.65 * attention, -0.91 * glance);
                pose.welcome = pose.welcome.max(0.62 * bob);
            }
            AlertKind::Refilled | AlertKind::Completed => {
                pose.cheer = pose.cheer.max(0.61 * bob + 0.25 * pulse(t, 0.69, 0.35));
                pose.wag += (t * 12.).sin() * attention;
            }
        }
    }
}

impl App {
    pub(super) fn update_reminder(&mut self, ui: &Ui, pet: Pos2, busy: bool) {
        let data = &self.store.data;
        if !data.quota_alerts || !data.pet_quotas.contains(&true) {
            self.desk.reminder = None;
            self.quotas.clear_alerts();
            return;
        }
        let now = self.clock;
        if busy {
            self.desk.reminder = None;
            return;
        }
        if self
            .desk
            .reminder
            .as_ref()
            .is_some_and(|v| !data.pet_quotas[v.alert.provider] || now - v.start >= DURATION as f64)
        {
            self.desk.reminder = None;
        }
        if self.desk.reminder.is_none()
            && let Some(alert) = self.quotas.take_alert(history::now())
        {
            self.desk.reminder = Some(Reminder {
                alert,
                start: now,
                bounds: Rect::NOTHING,
            });
        }
        if let Some(note) = &mut self.desk.reminder {
            let label_width = note
                .alert
                .text
                .lines()
                .map(|line| {
                    ui.painter()
                        .layout_no_wrap(line.to_owned(), font(14.), INK)
                        .size()
                        .x
                })
                .fold(0., f32::max);
            let title = ui
                .painter()
                .layout_no_wrap(note.alert.title.clone(), bold(12.), INK);
            let width = (label_width + 31.)
                .max(title.size().x + 71.)
                .clamp(205., 384.);
            let height = if note.alert.text.contains('\n') {
                HEIGHT + 21.
            } else {
                HEIGHT
            };
            note.bounds = placement(ui.clip_rect(), pet, width, height, self.desk.system_arc);
            let t = (now - note.start) as f32;
            if motion::enabled(ui.ctx()) && (t < 1.13 || t > DURATION - 0.24) {
                ui.ctx().request_repaint();
            } else {
                let end = if motion::enabled(ui.ctx()) {
                    DURATION - 0.23
                } else {
                    DURATION
                };
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f32((end - t).max(0.001)));
            }
        }
    }

    pub(super) fn show_reminder(&mut self, ui: &Ui, pet: Pos2, hits: &mut Vec<Rect>) {
        let Some(note) = &self.desk.reminder else {
            return;
        };
        let elapsed = (self.clock - note.start) as f32;
        let (alpha, lift) = if motion::enabled(ui.ctx()) {
            (
                smooth(elapsed / 0.18) * smooth((DURATION - elapsed) / 0.22),
                6. * (1. - ease_out(elapsed / 0.27)),
            )
        } else {
            (1., 0.)
        };
        if alpha < 0.02 {
            return;
        }
        let r = note.bounds.translate(vec2(0., lift));
        let mut p = ui.painter().clone();
        p.multiply_opacity(alpha);
        let (ink, symbol) = match note.alert.kind {
            AlertKind::Low => (rgb(0xb55312), "circle-alert"),
            AlertKind::Soon | AlertKind::Scheduled => (rgb(0x345fbf), "clock-3"),
            AlertKind::Completed => (rgb(0x067669), "star-filled"),
            AlertKind::Refilled => (rgb(0x057866), "check"),
        };
        // Keep all ChatGPT and Codex states in the same monochrome family.
        let ink = if note.alert.provider == 0 {
            rgb(0x161616)
        } else {
            ink
        };
        let mut open = r;
        open.max.x -= 32.;
        let show = area(ui, "quota-reminder", open, "查看 AI 额度");
        let close = area(
            ui,
            "close-quota-reminder",
            center(r.right() - 16., r.top() + 16., 29., 29.),
            "关闭",
        );
        let hot = hover(ui.ctx(), show.id.with("hot"), show.hovered());
        rounded_hits(hits, r, 15., ui.ctx().pixels_per_point());
        let side = (pet.x - r.center().x).abs() > r.width() * 0.5;
        let pointer = if side {
            let dx = (pet.x - r.center().x).signum();
            let start = r.center() + vec2(dx * (r.width() * 0.5 - 2.), 5.);
            [
                start - vec2(0., 6.),
                start + vec2(9. * dx, 2.),
                start + vec2(0., 6.),
            ]
        } else {
            let x = pet
                .x
                .clamp(r.left() + 18., (r.right() - 18.).max(r.left() + 18.));
            let start = pos2(x, r.bottom() - 2.);
            [
                start - vec2(6., 0.),
                start + vec2(0., 9.),
                start + vec2(6., 0.),
            ]
        };
        if desktop::clips_drawing() {
            hits.push(Rect::from_points(&pointer));
        }
        let fill = mix(WHITE, ink, 0.045 * hot);
        shadow(&p, r, 15);
        p.rect_filled(r, 15, fill);
        p.add(Shape::convex_polygon(pointer.to_vec(), fill, Stroke::NONE));
        let c = r.left_top() + vec2(20., 17.);
        p.circle_filled(c, 9., mix(WHITE, ink, 0.11));
        icon(&p, symbol, c, 13., ink);
        p.text(
            c + vec2(15., 0.),
            Align2::LEFT_CENTER,
            &note.alert.title,
            bold(12.),
            ink,
        );
        icon(
            &p,
            "x",
            close.rect.center(),
            14.,
            if close.hovered() { INK } else { DIM },
        );
        for (index, line) in note.alert.text.lines().enumerate() {
            let (size, color) = if index == 0 { (14., INK) } else { (13., SUB) };
            let body = short(&p, line, font(size), r.width() - 26.);
            label(
                &p,
                pos2(r.left() + 13., r.top() + 38. + index as f32 * 21.),
                &body,
                size,
                color,
            );
        }
        if show.clicked() || close.clicked() {
            self.desk.reminder = None;
            if show.clicked() {
                self.desk.picker = true;
                self.quotas.panel = true;
                self.desk.perch_options = false;
                self.desk.system_options = false;
            }
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn messages_do_not_cover_the_pet_or_its_meters_at_screen_edges() {
        for size in [vec2(800., 316.), vec2(1920., 1080.)] {
            let screen = Rect::from_min_size(Pos2::ZERO, size);
            for x in [108., size.x * 0.5, size.x - 108.] {
                for y in [122., size.y - 122.] {
                    let pet = pos2(x, y);
                    let r = placement(screen, pet, 296., HEIGHT + 21., true);
                    assert!(screen.shrink(5.).contains_rect(r));
                    assert!(!r.intersects(center(x, y, 136., 136.)));
                    assert!(!r.intersects(center(x, y + 94., 186., 42.)));
                }
            }
        }
    }
}
