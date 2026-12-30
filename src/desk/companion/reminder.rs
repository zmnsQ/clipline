//! Timers, wellness reminders and quotas share one short, local reaction.
//! Never take focus or interrupt a delivery, game or menu.
use super::*;
use crate::quota::AlertKind;

const DURATION: f32 = 5.4;
const HEIGHT: f32 = 56.;

#[derive(Clone, Copy)]
enum Source {
    Quota { provider: usize, kind: AlertKind },
    Pomodoro,
    Wellness(usize),
}

impl Source {
    fn allowed(self, quotas_ready: bool, data: &Library) -> bool {
        match self {
            Self::Quota { provider, .. } => {
                quotas_ready && data.pet_quotas.get(provider) == Some(&true)
            }
            Self::Pomodoro => true,
            Self::Wellness(index) => data.reminders.enabled.get(index) == Some(&true),
        }
    }

    fn style(self) -> (Color32, Option<&'static str>) {
        let (provider, kind) = match self {
            Self::Pomodoro => return (rgb(0xc34a40), None),
            Self::Wellness(index) => {
                let color = match index {
                    0 => 0x1376aa, // water
                    1 => 0x087967, // movement
                    2 => 0x3964b9, // cold snap
                    3 => 0x5759ae, // rain
                    4 => 0xc03e32, // severe weather
                    _ => 0xb15c1a, // sunset
                };
                return (rgb(color), None);
            }
            Self::Quota { provider, kind } => (provider, kind),
        };
        let (color, symbol) = match kind {
            AlertKind::Low => (rgb(0xb55312), "circle-alert"),
            AlertKind::Soon | AlertKind::Scheduled => (rgb(0x345fbf), "clock-3"),
            AlertKind::Completed => (rgb(0x067669), "star-filled"),
            AlertKind::Refilled => (rgb(0x057866), "check"),
        };
        // All ChatGPT and Codex messages stay monochrome.
        (
            if provider == 0 { rgb(0x161616) } else { color },
            Some(symbol),
        )
    }
}

pub(in crate::desk) struct Reminder {
    source: Source,
    title: String,
    text: String,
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
        match self.source {
            Source::Wellness(4)
            | Source::Quota {
                kind: AlertKind::Low,
                ..
            } => {
                pose.look += vec2(-0.7 * attention, 0.94 * glance);
                pose.wag -= 1.55 * attention;
            }
            Source::Wellness(_)
            | Source::Quota {
                kind: AlertKind::Soon | AlertKind::Scheduled,
                ..
            } => {
                pose.look += vec2(0.65 * attention, -0.91 * glance);
                pose.welcome = pose.welcome.max(0.62 * bob);
            }
            Source::Pomodoro
            | Source::Quota {
                kind: AlertKind::Refilled | AlertKind::Completed,
                ..
            } => {
                pose.cheer = pose.cheer.max(0.61 * bob + 0.25 * pulse(t, 0.69, 0.35));
                pose.wag += (t * 12.).sin() * attention;
            }
        }
    }
}

impl App {
    pub(super) fn update_reminder(&mut self, ui: &Ui, pet: Pos2, busy: bool) {
        let data = &self.store.data;
        let quotas_enabled = data.quota_alerts && data.pet_quotas.contains(&true);
        if !quotas_enabled {
            self.quotas.clear_alerts();
        }
        let now = self.clock;
        if busy {
            self.desk.reminder = None;
            return;
        }
        // Quota changes wait until the pet wakes. The timer and personal
        // reminders can wake it, but still wait for a free bubble.
        let quotas_ready = quotas_enabled
            && matches!(
                self.desk.life.pose.frame,
                pet::Frame::Sit | pet::Frame::Look(_)
            );
        if self.desk.reminder.as_ref().is_some_and(|v| {
            !v.source.allowed(quotas_ready, data) || now - v.start >= DURATION as f64
        }) {
            self.desk.reminder = None;
        }
        if self.desk.reminder.is_none() {
            let (source, title, text) = if let Some(timer) = self.toolbox.take_pomodoro_notice() {
                (Source::Pomodoro, timer.title, timer.text)
            } else if !self.toolbox.simulating()
                && let Some(notice) = self.desk.wellness.take_notice()
                && Source::Wellness(notice.index).allowed(quotas_ready, data)
            {
                (Source::Wellness(notice.index), notice.title, notice.text)
            } else if quotas_ready && let Some(alert) = self.quotas.take_alert(history::now()) {
                (
                    Source::Quota {
                        provider: alert.provider,
                        kind: alert.kind,
                    },
                    alert.title,
                    alert.text,
                )
            } else {
                return;
            };
            self.desk.reminder = Some(Reminder {
                source,
                title,
                text,
                start: now,
                bounds: Rect::NOTHING,
            });
        }
        if let Some(note) = &mut self.desk.reminder {
            let label_width = note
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
                .layout_no_wrap(note.title.clone(), bold(12.), INK);
            let width = (label_width + 31.)
                .max(title.size().x + 71.)
                .clamp(205., 384.);
            let height = if note.text.contains('\n') {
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
        let source = note.source;
        let (ink, symbol) = source.style();
        let tip = match source {
            Source::Pomodoro => "打开番茄钟",
            Source::Wellness(_) => "提醒设置",
            Source::Quota { .. } => "查看 AI 额度",
        };
        let mut open = r;
        open.max.x -= 32.;
        let show = area(ui, ("pet-reminder", tip), open, tip);
        let close = area(
            ui,
            ("close-pet-reminder", tip),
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
        if let Some(symbol) = symbol {
            p.circle_filled(c, 9., mix(WHITE, ink, 0.11));
            icon(&p, symbol, c, 13., ink);
        } else if let Source::Wellness(index) = source {
            crate::wellness::glyph(&p, c, index, 1.);
        } else {
            crate::toolbox::tomato(&p, c, 0.75, hot);
        }
        p.text(
            c + vec2(15., 0.),
            Align2::LEFT_CENTER,
            &note.title,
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
        for (index, line) in note.text.lines().enumerate() {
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
                self.quotas.panel = matches!(source, Source::Quota { .. });
                match source {
                    Source::Pomodoro => self.toolbox.open_pomodoro(),
                    Source::Wellness(_) => self.toolbox.open_wellness(),
                    Source::Quota { .. } => (),
                }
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
    fn timer_bubbles_ignore_quota_settings_and_use_their_own_artwork() {
        let timer = Source::Pomodoro;
        let codex = Source::Quota {
            provider: 0,
            kind: AlertKind::Completed,
        };
        let mut data = Library::default();
        assert!(timer.allowed(false, &data));
        assert!(timer.style().1.is_none());
        assert!(!codex.allowed(true, &data));
        data.pet_quotas[0] = true;
        assert!(!codex.allowed(false, &data));
        assert!(codex.allowed(true, &data));
        assert_eq!(codex.style(), (rgb(0x161616), Some("star-filled")));
    }

    #[test]
    fn wellness_reminders_follow_only_their_own_switch() {
        let mut data = Library::default();
        for index in 0..6 {
            data.reminders.enabled.fill(false);
            data.reminders.enabled[index] = true;
            let source = Source::Wellness(index);
            assert!(source.allowed(false, &data));
            assert!(source.style().1.is_none());
            assert!(!Source::Wellness((index + 1) % 6).allowed(true, &data));
            data.reminders.enabled[index] = false;
            assert!(!source.allowed(true, &data));
        }
        assert!(!Source::Wellness(6).allowed(true, &data));
    }

    #[test]
    fn a_finished_timer_gets_one_brief_celebration() {
        let note = Reminder {
            source: Source::Pomodoro,
            title: String::new(),
            text: String::new(),
            start: 42.,
            bounds: Rect::NOTHING,
        };
        let mut pose = pet::Pose::default();
        note.react(&mut pose, 42.4);
        assert!(pose.cheer > 0.5);
        let mut idle = pet::Pose::default();
        note.react(&mut idle, 43.2);
        assert_eq!((idle.cheer, idle.wag), (0., 0.));
    }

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
