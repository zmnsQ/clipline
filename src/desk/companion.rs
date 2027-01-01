use super::*;
use crate::motion::{ease_out, hover, mix, smooth};
use crate::shortcuts::Action as Shortcut;

fn glass(p: &Painter, r: Rect, radius: u8) {
    p.add(
        Shadow {
            offset: [0, 5],
            blur: 16,
            spread: 1,
            color: rgb(0x142950).gamma_multiply(0.2),
        }
        .as_shape(r, radius),
    );
    p.rect_filled(r, radius, white(247));
    p.rect_stroke(r, radius, Stroke::new(1_f32, WHITE), StrokeKind::Inside);
}

mod fan;
pub(crate) use fan::welcome_icon;
mod preferences;
pub(super) mod reminder;
mod system;
pub(super) use fan::Toolbar;
pub(super) use fan::headroom;
use fan::{Badge, Control};

/// A resting animal has a little bed of its own. It never appears during
/// a rope visit. The transition stops ticking once the pet is asleep.
fn cushion(p: &Painter, foot: Pos2, kind: u8, t: f32, hits: &mut Vec<Rect>) {
    if t <= 0.001 {
        return;
    }
    let mut p = p.clone();
    p.multiply_opacity(t);
    let (fabric, seam) = [
        (0xb3d7f9, 0x5484c1),
        (0xe2d3ff, 0x9678c7),
        (0xc0e7d7, 0x5eaa93),
        (0xffdabf, 0xce886c),
    ][kind.min(3) as usize];
    let center = foot + vec2(0., 3. + 3. * (1. - t));
    let width = 75. * (0.86 + 0.14 * t);
    if desktop::clips_drawing() {
        for row in -12..15 {
            let dy = (row as f32 + 0.5).clamp(0., 3.) - (row as f32 + 0.5);
            let span = width * (1. - (dy / 12.).powi(2)).sqrt();
            hits.push(rect(center.x - span, center.y + row as f32, 2. * span, 1.));
        }
    }
    for (dy, h, c) in [
        (3., 12., rgb(seam)),
        (0., 12., rgb(fabric)),
        (-3., 9., white(128)),
        (-4., 7., rgb(seam).gamma_multiply(0.29)),
    ] {
        p.add(Shape::ellipse_filled(
            center + vec2(0., dy),
            vec2(width, h),
            c,
        ));
    }
    for i in -8..=8 {
        let x = i as f32 * 0.11;
        let pt = center + vec2(width * x, 10. * (1. - x * x).sqrt());
        p.line_segment(
            [pt - vec2(1.8, -x * 0.36), pt + vec2(1.8, -x * 0.36)],
            Stroke::new(1.1_f32, white(218)),
        );
    }
}

fn spark(p: &Painter, c: Pos2, r: f32, color: Color32, hits: &mut Vec<Rect>) {
    if r < 0.35 {
        return;
    }
    if desktop::clips_drawing() {
        hits.push(Rect::from_center_size(c, Vec2::splat(2. * r)));
    }
    for d in [Vec2::X, Vec2::Y] {
        p.line_segment([c - d * r, c + d * r], Stroke::new(r * 0.42, color));
    }
    p.circle_filled(c, r * 0.38, color);
}

fn pulse(t: f32, start: f32, duration: f32) -> f32 {
    let f = (t - start) / duration;
    if !(0.0..1.).contains(&f) {
        0.
    } else {
        (f * std::f32::consts::PI).sin()
    }
}
// Do not leave a rectangular hit area in the corners of the glass pills.
pub(crate) fn rounded_hits(hits: &mut Vec<Rect>, r: Rect, radius: f32, density: f32) {
    let rows = (radius * density).ceil() as i32;
    let step = radius / rows as f32;
    if r.height() > 2. * radius {
        hits.push(r.shrink2(vec2(0., radius)));
    }
    for i in 0..rows {
        let y = i as f32 * step;
        let dy = radius - y - step / 2.;
        let inset = radius - (radius * radius - dy * dy).max(0.).sqrt();
        for top in [r.top() + y, r.bottom() - y - step] {
            hits.push(rect(r.left() + inset, top, r.width() - 2. * inset, step));
        }
    }
}

#[derive(PartialEq, Debug)]
enum Gesture {
    Pat,
    Menu,
    Carry(Pos2),
}

impl Desk {
    pub(super) fn pet_hit(&self, p: Pos2) -> bool {
        self.relay.contains(p)
            || self.player.body.contains(p)
            || self.toolbar.contains(p)
            || self.reminder.as_ref().is_some_and(|r| r.bounds.contains(p))
    }

    // The last drawn frame is the one that received the press. Remember
    // ownership even if the next expression moves a paw out of the way.
    fn gesture(&mut self, input: &InputState) -> Option<Gesture> {
        for event in &input.events {
            match *event {
                Event::WindowFocused(false)
                | Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    ..
                } => self.pet_press = None,
                Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    ..
                } => {
                    self.pet_press = (!self.relay.contains(pos)
                        && !self.toolbar.contains(pos)
                        && self.player.body.contains(pos))
                    .then_some((pos, button));
                }
                Event::PointerButton {
                    button,
                    pressed: false,
                    ..
                } => {
                    if self.pet_press.take().is_some_and(|(_, b)| b == button)
                        && input.pointer.button_clicked(button)
                    {
                        return match button {
                            PointerButton::Primary => Some(Gesture::Pat),
                            PointerButton::Secondary => Some(Gesture::Menu),
                            _ => None,
                        };
                    }
                }
                _ => {}
            }
        }
        if let Some((press, PointerButton::Primary)) = self.pet_press
            && input.pointer.primary_down()
            && input.pointer.is_decidedly_dragging()
        {
            self.pet_press = None;
            return Some(Gesture::Carry(press));
        }
        if !input.pointer.any_down() {
            self.pet_press = None;
        }
        None
    }
}

const PAT_TIME: f32 = 1.32;
const DELIVERY_TIME: f32 = 2.24;

impl Desk {
    // Only direct interactions speak. Idle glances, proximity and toolbar
    // hover are already communicated by the pose and the button tooltips.
    fn speech(
        &self,
        over_target: bool,
        data: &Library,
        now: f64,
        animated: bool,
    ) -> Option<(String, f32)> {
        let remaining = |time: Option<f64>, duration: f32| {
            time.map_or(0., |start| duration - (now - start) as f32)
        };
        let fade = |left: f32| if animated { smooth(left / 0.18) } else { 1. };
        if over_target {
            return Some((
                if self.relay.loaded() {
                    "松手放入接力袋"
                } else {
                    "松手交给我"
                }
                .into(),
                1.,
            ));
        }
        if self.life.pose.expecting {
            return Some(("我来啦！".into(), 1.));
        }
        if let Some(offer) = self.incoming.offer() {
            return (now - offer.start > 0.7).then(|| ("正在接收…".into(), 1.));
        }
        if let Some(parcel) = &self.parcel
            && parcel.age(now) < DELIVERY_TIME
        {
            if animated && parcel.age(now) < parcel.last_landing() {
                return None;
            }
            let text = if parcel.skipped > 0 {
                format!("收到 {} 份 · 跳过 {}", parcel.ids.len(), parcel.skipped)
            } else if parcel.ids.len() == 1
                && data
                    .find(parcel.ids[0])
                    .is_some_and(|item| item.kind.image())
            {
                "已挂好 · 双击看图".into()
            } else {
                format!("已挂好 {} 份内容", parcel.ids.len())
            };
            let appear = if animated {
                smooth((parcel.age(now) - parcel.last_landing()) / 0.12)
            } else {
                1.
            };
            return Some((text, appear * fade(DELIVERY_TIME - parcel.age(now))));
        }
        if self.aim {
            return Some(("松手，我去捡！".into(), 1.));
        }
        let pat = remaining(self.pat, PAT_TIME);
        if pat > 0. {
            let text =
                ["呼噜噜～", "再摸摸我吧", "汪！好喜欢", "蹭蹭你的手"][data.pet.min(3) as usize];
            return Some((text.into(), fade(pat)));
        }
        let game = remaining(self.play, play::DURATION);
        if game > 0. {
            let text = if game > play::DURATION - 1.1 {
                "去追球啦！"
            } else {
                "捡回来啦！"
            };
            return Some((text.into(), fade(game)));
        }
        None
    }
}

// The cursor may already have travelled again when the release frame is
// painted. Preserve the position of the actual mouse-up for a pet or ball.
fn release_point(events: &[Event]) -> Option<Pos2> {
    events.iter().rev().find_map(|event| match event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            ..
        } => Some(*pos),
        _ => None,
    })
}

fn drag_position(
    ctx: &Context,
    frame: &eframe::Frame,
    window: Option<&desktop::Companion>,
) -> Option<Pos2> {
    ctx.input(|i| release_point(&i.events))
        .or_else(|| window.and_then(|w| w.pointer(ctx)))
        .or_else(|| desktop::pointer(frame, ctx))
        .or_else(|| ctx.input(|i| i.pointer.latest_pos()))
}

impl App {
    pub(super) fn companion(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        c: Pos2,
        drag: bool,
        targets: &[delivery::Target],
        hits: &mut Vec<Rect>,
    ) {
        let p = &ui.painter().clone();
        let ctx = &ui.ctx().clone();
        let active = motion::enabled(ctx) && !self.store.data.pet_still;
        let actor = self.desk.delivering_kind(self.clock).filter(|_| active);
        let kind = actor.unwrap_or(self.store.data.pet).min(3);
        let behavior = self.desk.life.pose;
        let over_target = drag;
        let drag = over_target || behavior.expecting;
        let pending = self.desk.incoming.offer().is_some();
        if active {
            self.desk.player.prepare(ctx, kind)
        }
        let animated = motion::enabled(ctx);
        let now = self.clock;
        let size = self.desk.pet_work_rect(ctx).size();
        let elapsed = |time: Option<f64>| time.map_or(f32::INFINITY, |then| (now - then) as f32);
        let visible = c + if animated && !drag {
            play::fetch(c, size.x, elapsed(self.desk.play), self.desk.destination).run
        } else {
            Vec2::ZERO
        };
        let id = ui.id().with("pet");
        let local = ctx.input(|i| i.pointer.hover_pos());
        // There is no egui cursor while crossing click-through pixels. Use
        // the actual pet surface, including when the root is a short strip.
        let pointer = if drag || cfg!(target_os = "macos") || self.desk.toolbar.visible.is_some() {
            self.desk
                .pet_window
                .as_ref()
                .and_then(|w| w.pointer(ctx))
                .or_else(|| desktop::pointer(frame, ctx))
                .or(local)
        } else {
            local
        };
        if !self.desk.picker {
            self.toolbox.close_panel();
            self.quotas.panel = false;
            self.desk.perch_options = false;
            self.desk.system_options = false;
        }
        let enabled = ui.is_enabled()
            && !self.desk.tug.held()
            && self.desk.grab.is_none()
            && !self.desk.aim
            && !self.outgoing.active();
        let hovered = enabled && pointer.is_some_and(|pt| self.desk.player.body.contains(pt));
        if hovered && actor.is_none() {
            ctx.set_cursor_icon(CursorIcon::Grab);
        }
        let gesture = if enabled && actor.is_none() {
            ctx.input(|i| self.desk.gesture(i))
        } else {
            self.desk.pet_press = None;
            None
        };
        self.desk.player.body.begin();
        if let Some(Gesture::Carry(press)) = gesture {
            let (center, angle) = self.desk.visits.center_angle().unwrap_or((visible, 0.));
            self.desk
                .lift(now, lift::Lift::pick(now, press, center, angle), ctx);
        }
        let mut c = c;
        if self.desk.grab.is_some() {
            self.desk.toolbar = Toolbar::default();
            self.desk.reminder = None;
            let mouse = drag_position(ctx, frame, self.desk.pet_window.as_ref());
            if let Some(placed) = self.hold_pet(p, size, mouse, hits) {
                c = placed;
            } else {
                return;
            }
        } else if gesture == Some(Gesture::Menu) {
            self.desk.picker = !self.desk.picker;
            self.desk.play = None;
            self.desk.visits.request = self.desk.visits.active().then_some(perch::Call::Play);
            ctx.request_repaint();
        } else if gesture == Some(Gesture::Pat) {
            if self.desk.visits.active() {
                self.desk.visits.request = Some(perch::Call::Play);
            } else {
                self.desk.pat = Some(now);
            }
            self.desk.play = None;
            self.desk.picker = false;
            ctx.request_repaint();
        }
        if self.desk.visits.show(p, &mut self.desk.player, kind, hits) {
            self.desk.toolbar = Toolbar::default();
            self.desk.reminder = None;
            return;
        }

        let pat = elapsed(self.desk.pat);
        let game = elapsed(self.desk.play);
        let playing = game < play::DURATION;
        if self.desk.aim {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            if let Some(cursor) = drag_position(ctx, frame, self.desk.pet_window.as_ref()) {
                self.desk.destination = Some(cursor.clamp(
                    pos2(85., 149.),
                    (size - vec2(85., 52.)).max(vec2(85., 149.)).to_pos2(),
                ));
            }
            if !ctx.input(|i| i.pointer.primary_down()) {
                self.desk.aim = false;
                self.desk.play = Some(now);
                ctx.request_repaint();
            }
        } else if !playing && self.desk.destination.take().is_some() {
            self.desk.check_at = 0.;
            ctx.request_repaint();
        }
        let petted = pat < PAT_TIME;
        let fetch = play::fetch(
            c,
            size.x,
            if animated && !drag {
                game
            } else {
                f32::INFINITY
            },
            self.desk.destination,
        );
        let friend = c + fetch.run;
        if petted || playing {
            if animated {
                ctx.request_repaint()
            } else {
                ctx.request_repaint_after(Duration::from_secs_f32(if petted {
                    1.34 - pat
                } else {
                    play::DURATION + 0.01 - game
                }));
            }
        }

        let age = self
            .desk
            .parcel
            .as_ref()
            .map(|p| p.age(now))
            .unwrap_or(f32::INFINITY);
        let entry = self
            .desk
            .greeting
            .map(|t| (now - t) as f32)
            .unwrap_or(f32::INFINITY);
        let delivering = drag || pending || age < DELIVERY_TIME;
        let handling = active && (drag || pending || age < SETTLED);
        let reach = motion::fade(
            ctx,
            id.with("outstretched"),
            drag || pending || age < GRASP,
            0.19,
        );
        let greet = if animated { pulse(entry, 0., 0.6) } else { 0. };
        let wave = hover(
            ctx,
            id.with("greet"),
            !delivering && (hovered || self.desk.picker),
        );
        let look = if let Some(ball) = fetch.ball.or(self.desk.destination) {
            ((ball - friend) / 90.).clamp(Vec2::splat(-1.), Vec2::splat(1.))
        } else if active {
            behavior.look
        } else if animated {
            pointer
                .map(|v| ((v - c) / 85.).clamp(Vec2::splat(-1.), Vec2::splat(1.)))
                .unwrap_or_default()
        } else {
            Vec2::ZERO
        };
        let energy = if delivering { 0. } else { greet };
        let welcome = (0.69 * wave + energy).clamp(0., 1.);
        let wag = if animated {
            energy * (now as f32 * 18.).sin()
        } else {
            0.
        };
        if (animated && entry < 0.6) || (active && age < SETTLED) {
            ctx.request_repaint();
        }
        let happy = age < DELIVERY_TIME;
        if happy {
            let finish = DELIVERY_TIME + 0.03;
            if animated && age >= DELIVERY_TIME - 0.18 {
                ctx.request_repaint();
            } else {
                let wake = if animated {
                    DELIVERY_TIME - 0.18
                } else {
                    finish
                };
                ctx.request_repaint_after(Duration::from_secs_f32((wake - age).max(0.01)));
            }
        } else {
            self.desk.parcel = None;
        }
        let joy = if animated {
            pulse(pat, 0., 0.96) + 0.52 * pulse(pat, 0.91, 0.36)
        } else {
            0.
        };
        let pos = friend
            - vec2(
                0.,
                if animated {
                    behavior.raised + wave * 3. + 3.5 * greet + joy * 5.
                } else {
                    0.
                },
            );
        let reminder_busy = self.desk.relay.choosing()
            || !enabled
            || drag
            || hovered
            || self.desk.picker
            || self.desk.editing
            || self.desk.toolbar.is_open()
            || self.desk.pet_press.is_some()
            || self.desk.incoming.busy()
            || happy
            || playing
            || petted
            || self.desk.aim
            || behavior.moving
            || matches!(
                behavior.frame,
                pet::Frame::Stretch(_) | pet::Frame::Trot(..)
            )
            || pointer.is_some_and(|pt| center(friend.x, friend.y + 94., 190., 48.).contains(pt));
        self.update_reminder(ui, friend, reminder_busy);
        // Keep the paws closed while an image is decoded. A slow decoder
        // must never send the animal back to idle or replay the catch.
        let offer = self.desk.incoming.offer().filter(|_| {
            self.desk
                .parcel
                .as_ref()
                .is_none_or(|p| now >= p.ready_at())
        });
        let parcel = self.desk.parcel.as_ref().filter(|_| offer.is_none());
        let first = targets.iter().find(|t| t.index == 0);
        let dest = first.map_or(pos2(140., 130.), |t| t.rect.center());
        let (origin, t, count, flair) = if let Some(offer) = offer {
            let age = (now - offer.start) as f32;
            if active && age < 0.57 {
                ctx.request_repaint();
            } else if age <= 0.70 {
                ctx.request_repaint_after(Duration::from_secs_f32(0.71 - age));
            }
            (offer.origin, age.clamp(0., GRASP), offer.count, offer.flair)
        } else if let Some(parcel) = parcel {
            (parcel.origin, age, parcel.ids.len(), parcel.flair)
        } else {
            (pointer.unwrap_or(c), 0., 0, incoming::Flair::default())
        };
        let catch = delivery::Catch {
            center: friend,
            origin,
            dest,
            age: t,
            kind,
            reach,
            count,
            flair,
        };
        let gesturing = active && (handling || reach > 0.01) && !behavior.moving;
        let rig = gesturing.then(|| {
            let mut pose = catch.pose();
            if drag && !pending && !happy {
                catch.anticipate(&mut pose, now);
                ctx.request_repaint_after(Duration::from_secs_f32(1. / 30.));
            }
            pose
        });
        let lift = rig.map_or(0., |pose| (friend.y - pose.at.y).clamp(0., 20.));
        let foot = center(
            friend.x,
            c.y + fetch.floor + 63.,
            99. - lift * 1.5,
            12. - lift * 0.35,
        );
        // A shallow blurred rounded rectangle folds over itself when its
        // diameter shrinks below the blur radius at takeoff.
        for j in 0..6 {
            let k = j as f32 / 6.;
            let alpha = (1. - lift * 0.041) * (0.017 + k * 0.044);
            p.add(Shape::ellipse_filled(
                foot.center(),
                foot.size() * (0.56 - 0.32 * k),
                rgb(0x102249).gamma_multiply(alpha),
            ));
        }
        let mut pose = pet::Pose {
            welcome: welcome.max(if playing || self.desk.aim { 1. } else { 0. }),
            hug: 0.,
            cheer: 0.,
            wag: wag + fetch.tilt * 2.2 + joy * (pat.min(1.4) * 13.).sin(),
            blink: if petted || (1.91..2.24).contains(&game) {
                1.
            } else {
                0.
            },
            look,
        };
        if animated && let Some(reminder) = &self.desk.reminder {
            reminder.react(&mut pose, now);
        }
        let action = if self.desk.relay.busy()
            || petted
            || playing
            || self.desk.aim
            || self.desk.picker
            || pending
            || happy
            || greet > 0.05
            || (drag && !behavior.moving)
        {
            pet::Frame::Sit
        } else {
            behavior.frame
        };
        let bed = motion::fade(ctx, id.with("bed"), action == pet::Frame::Nap, 0.20);
        cushion(p, foot.center(), kind, bed, hits);
        let draw_papers = |hits: &mut Vec<Rect>| {
            if !handling {
                return;
            }
            if let Some(offer) = offer {
                delivery::Paper {
                    target: delivery::Target {
                        rect: Rect::from_center_size(dest, vec2(210., 184.)),
                        angle: 0.,
                        id: 0,
                        cover: false,
                        index: 0,
                    },
                    name: &offer.name,
                    folder: offer.folder,
                    photo: None,
                    shot: false,
                    developing: offer.image,
                    art: &self.art,
                }
                .draw(p, hits, catch);
            } else if parcel.is_some() {
                for &target in targets.iter().rev() {
                    if let Some(file) = self.store.data.find(target.id) {
                        delivery::Paper {
                            target,
                            name: &file.name,
                            folder: file.is_folder(),
                            photo: self.thumbs.get(&target.id),
                            shot: file.kind == Kind::Shot,
                            developing: false,
                            art: &self.art,
                        }
                        .draw(p, hits, catch);
                    }
                }
            }
        };
        if let Some(rig) = rig {
            self.desk.player.receive(p, kind, rig, || {
                if t < THROW {
                    draw_papers(hits);
                }
            });
            let accent = offer.map_or(catch, |o| delivery::Catch {
                age: (now - o.start) as f32,
                ..catch
            });
            delivery::accents(p, hits, accent, rig);
        } else {
            self.desk.player.draw(p, kind, pos, pose, action, active);
        }
        if !gesturing || t >= THROW {
            draw_papers(hits);
        }

        hits.extend(self.desk.player.body.regions());
        if behavior.sleep > 0. && action == pet::Frame::Nap {
            let t = behavior.sleep;
            for (i, (x, y, size)) in [(44., -26., 12.), (57., -40., 15.), (71., -56., 19.)]
                .into_iter()
                .enumerate()
            {
                let alpha = smooth(t * 1.7 - i as f32 * 0.35);
                let pt = pos + vec2(x, y + 9. * (1. - alpha));
                if desktop::clips_drawing() && alpha > 0.01 {
                    hits.push(Rect::from_center_size(pt, Vec2::splat(size + 2.)));
                }
                let shade = rgb(0x214170).gamma_multiply(0.46 * alpha);
                p.text(
                    pt + vec2(0., 1.4),
                    Align2::CENTER_CENTER,
                    "Z",
                    bold(size),
                    shade,
                );
                p.text(
                    pt,
                    Align2::CENTER_CENTER,
                    "Z",
                    bold(size),
                    WHITE.gamma_multiply(alpha),
                );
            }
        }
        if animated && petted {
            play::hearts(p, c, pat, hits);
        }
        if let Some(ball) = fetch.ball {
            if desktop::clips_drawing() && fetch.size >= 0.5 {
                rounded_hits(
                    hits,
                    Rect::from_center_size(ball, Vec2::splat(fetch.size * 2.)),
                    fetch.size,
                    ctx.pixels_per_point(),
                );
            }
            play::toy(p, ball, fetch.size, game * 8.);
        } else if playing && !animated {
            play::toy(p, c + vec2(0., 34.), 15., 0.54);
        }
        if energy > 0. && !playing {
            for (x, y, r) in [
                (-67., -29., 6.),
                (-58., -45., 3.),
                (60., -26., 5.),
                (58., -53., 3.5),
            ] {
                spark(
                    p,
                    c + vec2(x, y - greet * 4.),
                    r * energy,
                    rgb(0xffc02f),
                    hits,
                );
            }
        }
        if !self.desk.picker
            && self.desk.grab.is_none()
            && self.relay_overlay(ui, friend, pointer, hits)
        {
            self.desk.toolbar = Toolbar::default();
            return;
        }
        let speech = self.desk.speech(over_target, &self.store.data, now, active);
        let speaking = delivering || speech.as_ref().is_some_and(|(_, alpha)| *alpha > 0.001);
        if let Some((text, alpha)) = speech
            && alpha > 0.001
        {
            let mut p = p.clone();
            p.multiply_opacity(alpha);
            let bubble = center(
                friend.x,
                if !delivering && (self.desk.toolbar.visible.is_some() || hovered) {
                    friend.y + 91.
                } else {
                    (friend.y - 93. - joy * 7.).max(24.)
                },
                (text.chars().count() as f32 * 13. + 27.).clamp(119., 182.),
                32.,
            );
            let dir = if bubble.center().y > friend.y {
                -1.
            } else {
                1.
            };
            let tip = bubble.center() + vec2(0., dir * bubble.height() * 0.5);
            if desktop::clips_drawing() {
                rounded_hits(hits, bubble, 16., ctx.pixels_per_point());
                hits.push(center(tip.x, tip.y + dir * 3., 12., 6.));
            }
            let color = WHITE;
            shadow(&p, bubble, 16);
            p.rect_filled(bubble, 16, color);
            p.add(Shape::convex_polygon(
                vec![
                    tip - vec2(6., dir),
                    tip + vec2(0., dir * 6.),
                    tip + vec2(6., -dir),
                ],
                color,
                Stroke::NONE,
            ));
            centered(&p, bubble.center(), &text, 13., INK);
        }
        if self.desk.system_arc && !drag && !playing && !self.desk.aim && !speaking {
            system::arc(
                p,
                friend,
                self.store.data.pet_metrics,
                self.store.data.metric_numbers,
                self.desk.usage,
                f32::from(self.desk.metric_opacity(&self.store.data)) / 100.,
                hits,
            );
        }
        self.show_reminder(ui, friend, hits);
        let over_body = pointer
            .is_some_and(|pt| self.desk.player.body.contains(pt) || self.desk.relay.on_bag(pt));
        let menu = &mut self.desk.toolbar;
        // A visible fan has its own hover lifetime. Do not depend on a
        // fresh mouse event, the pet's outline or a pending close timer.
        let over_controls = pointer.is_some_and(|pt| menu.contains(pt));
        let show = if enabled && !delivering && !self.desk.visits.active() {
            menu.reveal(now, over_body, pointer)
        } else {
            menu.parked = None;
            false
        };
        if show && !over_body {
            if let Some(deadline) = menu.leaving {
                ctx.request_repaint_after(Duration::from_secs_f64((deadline - now).max(0.001)));
            } else if !pointer.is_some_and(|p| menu.contains(p)) {
                // A motionless pet has no proximity watcher. While the cursor
                // is in the gap, check for an exit even without a local event.
                ctx.request_repaint_after(Duration::from_millis(95));
            }
        }
        let progress = if animated {
            ctx.animate_bool_with_time(Id::new("pet-tools"), show, 0.225)
        } else {
            u8::from(show) as f32
        };
        let arc = motion::fade(ctx, id.with("status-expand"), self.desk.system_arc, 0.24);
        let fan = (show || progress > 0.001).then(|| {
            let fan = fan::Fan::at(c, progress, arc);
            if self.desk.relay.loaded() && !self.desk.picker {
                fan.with_relay(progress, arc)
            } else {
                fan
            }
        });
        menu.visible = fan;
        menu.caption = None;
        let mut caption = None;
        if let Some(fan) = fan {
            let mut overlay = ui.new_child(
                UiBuilder::new()
                    .id_salt("companion-tools")
                    .max_rect(ui.max_rect()),
            );
            if !enabled {
                overlay.disable();
            }
            let folded = self.desk.folded;
            for (button, control) in fan.actions() {
                let selected = match control {
                    Control::Pet => self.desk.picker && !self.toolbox.panel,
                    Control::Tools => self.toolbox.panel || self.toolbox.active(),
                    Control::Ball => playing || self.desk.aim,
                    Control::Summon => self.desk.summon.active(),
                    _ => false,
                };
                if button.alpha <= 0.001 {
                    continue;
                }
                let res = button.draw(&overlay, control, folded, selected, hits);
                if res.hovered() && pointer.is_some_and(|p| button.contains(p)) {
                    let (_, tip, shortcut, _) = control.appearance(folded);
                    let hint = shortcut
                        .map_or_else(|| tip.to_owned(), |action| self.shortcut_hint(action, tip));
                    caption = Some((fan, button, hint));
                }
                if control == Control::Ball && res.drag_started_by(PointerButton::Primary) {
                    self.desk.picker = false;
                    self.desk.pat = None;
                    self.desk.play = None;
                    self.desk.aim = true;
                    self.desk.check_at = 0.;
                    ctx.request_repaint();
                }
                let clicked = res.clicked()
                    && res
                        .interact_pointer_pos()
                        .is_none_or(|p| button.contains(p));
                if clicked {
                    match control {
                        Control::Contents => self.desk.relay.inspect(ctx, false),
                        Control::Empty => self.desk.relay.inspect(ctx, true),
                        Control::Library => self.open_library(ctx, false),
                        Control::Capture => {
                            self.desk.picker = false;
                            self.capture(ctx, frame);
                        }
                        Control::Sticky => {
                            self.desk.picker = false;
                            self.stickies.create();
                            ctx.request_repaint_of(ViewportId::ROOT);
                        }
                        Control::Pet | Control::Tools => {
                            let tools = control == Control::Tools;
                            let close = self.desk.picker
                                && tools == self.toolbox.panel
                                && !self.quotas.panel
                                && !self.desk.system_options
                                && !self.desk.perch_options;
                            self.desk.play = None;
                            self.desk.perch_options = false;
                            self.desk.system_options = false;
                            self.quotas.panel = false;
                            self.toolbox.close_panel();
                            self.desk.picker = !close;
                            self.toolbox.panel = tools && !close;
                            ctx.request_repaint_of(ViewportId::ROOT);
                        }
                        Control::Ball => {
                            self.desk.picker = false;
                            self.desk.pat = None;
                            self.desk.play = Some(now);
                            self.desk.destination = None;
                            self.desk.check_at = 0.;
                        }
                        Control::Summon => self.desk.call_to_pet(ctx),
                        Control::Fold if self.desk.folded => self.desk.call_to_pet(ctx),
                        Control::Fold => {
                            self.desk.picker = false;
                            self.desk.summon = summon::Summon::Idle;
                            self.desk.folded = true;
                            ctx.request_repaint_of(ViewportId::ROOT);
                        }
                    }
                    ctx.request_repaint();
                }
            }
        }
        if self.desk.aim
            && let Some(at) = self.desk.destination
        {
            if desktop::clips_drawing() {
                rounded_hits(
                    hits,
                    Rect::from_center_size(at, Vec2::splat(42.)),
                    21.,
                    ctx.pixels_per_point(),
                );
            }
            p.circle_filled(at, 21., white(86));
            play::toy(p, at, 15., at.x * 0.027);
        }
        if enabled
            && !speaking
            && !playing
            && !drag
            && !over_controls
            && !self.desk.aim
            && self.quotas.rings(
                ui,
                c + vec2(self.storage.layout.quota_shift, 0.),
                self.store.data.pet_quotas,
                self.store
                    .data
                    .quota_numbers
                    .then_some(self.store.data.quota_visible),
                hits,
            )
        {
            self.desk.picker = true;
            self.desk.perch_options = false;
            self.desk.system_options = false;
            self.toolbox.close_panel();
            self.quotas.panel = true;
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        if enabled
            && !speaking
            && !playing
            && !drag
            && !over_controls
            && !self.desk.aim
            && self.storage.rings(ui, c, self.store.data.usb_numbers, hits)
        {
            self.desk.picker = true;
            self.desk.perch_options = false;
            self.desk.system_options = false;
            self.quotas.panel = false;
            self.toolbox.open_storage();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        if enabled
            && !speaking
            && !playing
            && !drag
            && !self.desk.aim
            && self.desk.playback.capsule(
                ui,
                c,
                self.desk.bottom_margin(),
                self.store.data.media_style,
                hits,
                self.store.data.media_light,
            )
        {
            self.desk.picker = true;
            self.desk.perch_options = false;
            self.desk.system_options = true;
            self.desk.media_options = true;
            self.toolbox.close_panel();
            self.quotas.panel = false;
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        if enabled
            && !speaking
            && !playing
            && !drag
            && !self.desk.aim
            && !self.desk.toolbar.is_open()
            && self.desk.reminder.is_none()
            && self.toolbox.timer_badge(
                ui,
                c,
                self.desk.system_arc,
                self.store.data.pomodoro_minutes,
                hits,
            )
        {
            self.desk.picker = true;
            self.quotas.panel = false;
            self.desk.perch_options = false;
            self.desk.system_options = false;
            self.toolbox.open_pomodoro();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        let reveal = motion::fade(ctx, Id::new("pet-picker"), self.desk.picker, 0.19);
        if reveal > 0. {
            let sign = if c.x > size.x * 0.5 { -1. } else { 1. };
            let mut panel = center(
                (c.x + sign * (335. + 56. * arc - (1. - reveal) * 8.))
                    .clamp(231., (size.x - 231.).max(231.)),
                (c.y - 12.).clamp(156., (size.y - 156.).max(156.)),
                438.,
                290.,
            );
            // Keep navigation anchored to the same header on all pages.
            if self.desk.perch_options {
                panel.set_height(220.);
            } else if self.quotas.panel && crate::quota::Quotas::scheduling(ui) {
                panel = schedule_rect(
                    panel,
                    ui.clip_rect()
                        .bottom()
                        .min(ctx.screen_rect().bottom())
                        .min(size.y),
                );
            }
            rounded_hits(hits, panel, 20., ctx.pixels_per_point());
            if self.desk.picker
                && ctx.input(|i| i.pointer.any_pressed())
                && pointer.is_some_and(|pos| !panel.contains(pos) && !self.desk.pet_hit(pos))
            {
                self.desk.picker = false;
            }
            self.pet_picker(ui, panel, reveal);
        }
        if let Some((fan, button, hint)) = caption {
            self.desk.toolbar.caption = Some(fan.caption(ui, button, hint, hits));
        }
    }

    fn perch_picker(&mut self, ui: &Ui, p: &Painter, r: Rect, enabled: bool) {
        let at = r.min;
        p.text(
            at + vec2(49., 29.),
            Align2::LEFT_CENTER,
            "自动上绳",
            bold(17.),
            INK,
        );
        for (i, (name, desc, glyph, active)) in [
            (
                "跳上绳子玩耍",
                "偶尔跳上去，用爪子拨动卡片",
                Badge::Jump,
                self.store.data.auto_perch_play,
            ),
            (
                "绳上打盹",
                "偶尔在晾衣绳上趴下休息",
                Badge::Sleep,
                self.store.data.auto_perch_sleep,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let hit = center(
                r.center().x,
                r.top() + 95. + i as f32 * 75.,
                r.width() - 32.,
                65.,
            );
            let row = area(ui, ("perch-choice", i), hit, "");
            let hot = hover(ui.ctx(), row.id.with("hot"), row.hovered());
            p.rect_filled(hit, 13, mix(rgb(0xf4f7fb), FAINT, hot));
            let a = hit.left_center();
            glyph.draw(p, a + vec2(30., 0.), 39., hot);
            label(p, a + vec2(61., -10.), name, 15., INK);
            label(p, a + vec2(61., 12.), desc, 12.5, DIM);
            crate::dialogs::setting_switch(
                p,
                &row,
                hit.right_center() - vec2(39., 0.),
                active,
                hot,
            );
            if row.clicked() && enabled {
                self.change(|s| {
                    if i == 0 {
                        s.auto_perch_play = !active
                    } else {
                        s.auto_perch_sleep = !active
                    }
                });
                ui.ctx().request_repaint_of(ViewportId::ROOT);
            }
        }
    }

    fn pet_picker(&mut self, ui: &mut Ui, r: Rect, t: f32) {
        let mut p = ui.painter().clone();
        p.set_opacity(t);
        glass(&p, r, 20);
        let ctx = &ui.ctx().clone();
        if self.quotas.panel
            || self.desk.perch_options
            || self.desk.system_options
            || self.toolbox.panel
        {
            let back = area(
                ui,
                "picker-back",
                center(r.left() + 29., r.top() + 29., 36., 34.),
                "",
            );
            Badge::Back.draw(
                &p,
                back.rect.center(),
                24.,
                hover(ctx, back.id.with("hot"), back.hovered()),
            );
            if back.clicked() {
                ctx.request_repaint_of(ViewportId::ROOT);
                if (self.toolbox.storage_page && self.storage.cancel())
                    || (self.toolbox.wellness_page && self.desk.wellness.back())
                {
                    return;
                } else if self.desk.system_options && self.desk.media_options {
                    self.desk.media_options = false;
                } else if !self.toolbox.back_to_tools() {
                    self.toolbox.close_panel();
                    self.quotas.panel = false;
                    self.desk.perch_options = false;
                    self.desk.system_options = false;
                    return;
                }
            }
            if self.quotas.panel {
                self.quota_picker(ui, &p, r);
            } else if self.desk.system_options {
                if self.desk.media_options {
                    self.media_picker(ui, &p, r, self.desk.picker);
                } else if self.system_picker(ui, &p, r, self.desk.picker) {
                    self.desk.media_options = true;
                }
            } else if self.toolbox.storage_page {
                self.storage_preferences(ui, &p, r);
            } else if self.toolbox.wellness_page {
                self.wellness_settings(ui, &p, r);
            } else if self.toolbox.panel {
                let mut minutes = self.store.data.pomodoro_minutes;
                if self
                    .toolbox
                    .picker(ui, &p, r, self.desk.picker, &mut minutes)
                {
                    self.desk.picker = false;
                }
                if minutes != self.store.data.pomodoro_minutes {
                    self.change(|s| s.pomodoro_minutes = minutes);
                }
            } else {
                self.perch_picker(ui, &p, r, self.desk.picker);
            }
            return;
        }
        let header = pos2(r.left() + 17., r.top() + 28.);
        p.text(header, Align2::LEFT_CENTER, "我的桌宠", bold(17.), INK);
        let recall = center(r.left() + 141., header.y, 94., 31.);
        let raise = area(
            ui,
            "picker-summon",
            recall,
            &self.shortcut_hint(Shortcut::Summon, "唤起绳子"),
        );
        let hot = hover(ctx, raise.id.with("hot"), raise.hovered());
        p.rect_filled(recall, 15, mix(rgb(0xeff9f6), rgb(0xd9f4ec), hot));
        Badge::Summon.draw(&p, recall.center() - vec2(30., 0.), 23., hot);
        centered(
            &p,
            recall.center() + vec2(11., 0.),
            "唤起绳子",
            13.,
            rgb(0x13796e),
        );
        if raise.clicked() && self.desk.picker {
            self.desk.call_to_pet(ctx);
        }
        let can_jump = motion::enabled(ctx) && !self.store.data.pet_still && !self.desk.folded;
        if can_jump {
            for (index, (title, tip, glyph, call, fill, ink)) in [
                (
                    "跳上绳子",
                    "跳上绳子玩耍 (J)",
                    Badge::Jump,
                    perch::Call::Play,
                    0xfff3ec,
                    0xb65334,
                ),
                (
                    "绳上打盹",
                    "趴在绳子上打盹 (Shift + J)",
                    Badge::Sleep,
                    perch::Call::Sleep,
                    0xf3efff,
                    0x7255ae,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let bounds = center(r.left() + 241. + 100. * index as f32, header.y, 94., 31.);
                let button = area(ui, ("jump-to-rope", index), bounds, tip);
                let over = hover(ctx, button.id.with("active"), button.hovered());
                p.rect_filled(bounds, 15, mix(rgb(fill), rgb(ink), over * 0.09));
                glyph.draw(&p, bounds.center() - vec2(30., 0.), 23., over);
                centered(&p, bounds.center() + vec2(11., 0.), title, 13., rgb(ink));
                if button.clicked() && self.desk.picker {
                    self.desk.visits.request = Some(call);
                    self.desk.picker = false;
                    self.desk.pat = None;
                    ctx.request_repaint();
                }
            }
        } else {
            label(
                &p,
                header + vec2(173., 1.),
                "点击切换伙伴 · 拖动可移动",
                12.,
                DIM,
            );
        }
        let close = center(r.right() - 26., header.y, 28., 28.);
        let exit = area(ui, "close-pet", close, "");
        Badge::Close.draw(
            &p,
            close.center(),
            23.,
            hover(ctx, exit.id.with("hot"), exit.hovered()),
        );
        if exit.clicked() {
            self.desk.picker = false;
        }
        self.pet_choices(ui, &p, r, false);
        for (i, (name, glyph, enabled)) in [
            (
                "自动上绳",
                Badge::Jump,
                self.store.data.auto_perch_play || self.store.data.auto_perch_sleep,
            ),
            (
                "AI 额度",
                Badge::Quota,
                self.store.data.pet_quotas.contains(&true),
            ),
            (
                "系统状态",
                Badge::Metrics,
                self.store.data.pet_metrics.contains(&true) || self.store.data.media_enabled,
            ),
            ("工具箱", Badge::Tools, self.toolbox.active()),
        ]
        .into_iter()
        .enumerate()
        {
            let hit = center(r.left() + 62.5 + 104. * i as f32, r.top() + 259., 97., 36.);
            let row = area(ui, ("pet-more", i), hit, "");
            let hot = hover(ctx, row.id.with("hot"), row.hovered());
            p.rect_filled(hit, 11, mix(rgb(0xf4f7fb), FAINT, hot));
            let at = hit.left_center();
            glyph.draw(&p, at + vec2(17., 0.), 24., hot);
            label(&p, at + vec2(33., 0.), name, 13., INK);
            if enabled {
                p.circle_filled(at + vec2(26., -9.), 3.75, WHITE);
                p.circle_filled(at + vec2(26., -9.), 2.7, BLUE);
            }
            Badge::Next.draw(&p, at + vec2(89., 0.), 12., hot);
            if row.clicked() && self.desk.picker {
                self.desk.perch_options = i == 0;
                self.quotas.panel = i == 1;
                self.desk.system_options = i == 2;
                self.toolbox.panel = i == 3;
                ctx.request_repaint();
            }
        }
    }
    fn pet_choices(&mut self, ui: &Ui, p: &Painter, r: Rect, library: bool) {
        let ctx = ui.ctx();
        for (i, (title, active)) in [
            ("桌宠置顶", self.store.data.pet_on_top),
            ("晾衣绳置顶", self.store.data.desktop_on_top),
        ]
        .into_iter()
        .enumerate()
        {
            let cy = r.top() + 218.;
            let hit = center(r.left() + 114.5 + 208. * i as f32, cy, 201., 36.);
            let row = area(ui, ("picker-pin", i), hit, "");
            let over = hover(ctx, row.id.with("over"), row.hovered());
            p.rect_filled(hit, 11, mix(rgb(0xf4f7fb), FAINT, over));
            let glyph = if i == 0 {
                Badge::PetPin
            } else {
                Badge::LinePin
            };
            glyph.draw(p, hit.left_center() + vec2(20., 0.), 27., over);
            label(p, hit.left_center() + vec2(40., 0.), title, 14., INK);
            crate::dialogs::setting_switch(p, &row, pos2(hit.right() - 34., cy), active, over);
            if row.clicked() && (library || self.desk.picker) {
                if i == 0 {
                    self.toggle_pet_pin(ctx);
                } else {
                    self.toggle_line_pin(ctx);
                }
            }
        }
        for i in 0..4 {
            let bounds = rect(r.left() + 14. + i as f32 * 104., r.top() + 53., 97., 138.);
            let pick = area(ui, ("pet-option", i), bounds, "");
            let on = self.store.data.pet == i as u8;
            let hot = hover(ctx, pick.id.with("hot"), pick.hovered());
            let active = hover(ctx, pick.id.with("active"), on);
            let fill = [0xfff3df, 0xf3f1fa, 0xffeee8, 0xedf7ee][i];
            p.rect_filled(bounds, 14, mix(rgb(fill), FAINT, active));
            p.rect_stroke(
                bounds,
                14,
                Stroke::new(1.65_f32, BLUE.gamma_multiply(active.max(0.32 * hot))),
                StrokeKind::Inside,
            );
            let b = bounds.center_top();
            pet::paint(
                p,
                i as u8,
                b + vec2(0., 49.),
                87.,
                pet::Pose {
                    welcome: hot,
                    ..Default::default()
                },
            );
            centered(
                p,
                b + vec2(0., 102.),
                pet::NAMES[i],
                14.,
                mix(INK, BLUE, active),
            );
            centered(p, b + vec2(0., 121.), pet::TYPES[i], 11.5, SUB);
            if active > 0. {
                let mark = bounds.right_top() + vec2(-11., 11.);
                p.circle_filled(mark, 8. * active, BLUE);
                icon(p, "check", mark, 12., WHITE.gamma_multiply(active));
            }
            if pick.clicked() && (library || self.desk.picker) {
                if self.change(|s| s.pet = i as u8) {
                    self.desk.greeting = Some(self.clock);
                }
                if !library {
                    self.desk.picker = false;
                }
                ctx.request_repaint();
            }
        }
    }
}

// The work area may be taller than this transparent viewport. The menu
// and its native input mask must both fit the visible part of the window.
fn schedule_rect(mut panel: Rect, bottom: f32) -> Rect {
    panel.set_height(crate::quota::Quotas::SCHEDULE_HEIGHT);
    let lift = (panel.bottom() + 11. - bottom)
        .max(0.)
        .min((panel.top() - 11.).max(0.));
    panel.translate(vec2(0., -lift))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_controls_fit_the_actual_pet_window_even_above_the_dock() {
        let bounds = Rect::from_min_size(pos2(546., 445.), vec2(438., 290.));
        for height in [424., 744., 774., 900.] {
            let r = schedule_rect(bounds, height);
            assert!(r.top() >= 11. && r.bottom() <= height - 11.);
            assert_eq!(r.height(), crate::quota::Quotas::SCHEDULE_HEIGHT);
        }
    }

    #[test]
    fn idle_pet_leaves_the_old_message_area_to_other_windows() {
        let mut desk = Desk::default();
        let data = Library::default();
        let pos = pos2(1332., 122.);
        let old_message = pos - vec2(0., 93.);
        let ctx = Context::default();
        pet::load_atlas(&ctx);
        desk.player
            .still(&ctx.debug_painter(), 0, pos, 140., pet::Pose::default());
        assert!(!desk.pet_hit(old_message));
        assert!(desk.pet_hit(pos));
        for frame in [
            pet::Frame::Sit,
            pet::Frame::Look(true),
            pet::Frame::Look(false),
            pet::Frame::Nap,
        ] {
            desk.life.pose.frame = frame;
            for animated in [true, false] {
                assert_eq!(desk.speech(false, &data, 100., animated), None);
            }
        }
    }

    #[test]
    fn transparent_pixels_do_not_start_a_drag_when_another_widget_is_underneath() {
        let ctx = Context::default();
        pet::load_atlas(&ctx);
        let mut desk = Desk::default();
        let at = pos2(400., 220.);
        let empty = at - vec2(70., 64.);
        desk.player
            .still(&ctx.debug_painter(), 0, at, 140., pet::Pose::default());
        let event = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut step = |event| {
            let mut gesture = None;
            let _ = ctx.run(
                RawInput {
                    events: vec![event],
                    ..Default::default()
                },
                |ctx| {
                    gesture = ctx.input(|i| desk.gesture(i));
                },
            );
            gesture
        };
        assert_eq!(step(event(empty, true)), None);
        assert_eq!(step(Event::PointerMoved(at)), None);
        assert_eq!(step(event(at, false)), None);
        assert_eq!(step(event(at, true)), None);
        assert_eq!(step(Event::PointerMoved(empty)), Some(Gesture::Carry(at)));
    }

    #[test]
    fn preview_and_actor_survive_filtering_and_switching_until_the_last_peg() {
        let mut desk = Desk::default();
        let parcel = Parcel {
            ids: vec![10, 7, 5, 9],
            flair: incoming::Flair {
                kind: 3,
                ..Default::default()
            },
            start: 7.,
            origin: Pos2::ZERO,
            skipped: 0,
        };
        let ready = parcel.ready_at();
        desk.parcel = Some(parcel);
        for id in [10, 7, 5] {
            assert!(desk.flying_preview(id));
        }
        assert!(!desk.flying_preview(9));
        assert_eq!(desk.delivering_kind(7.2), Some(3));
        assert_eq!(desk.delivering_kind(ready - 0.01), Some(3));
        assert_eq!(desk.delivering_kind(ready), None);
        desk.parcel = None;
        assert!(!desk.flying_preview(10));
    }

    #[test]
    fn feedback_ends_even_when_the_pointer_does_not_move() {
        let mut desk = Desk::default();
        let data = Library::default();
        assert_eq!(desk.speech(true, &data, 0., true).unwrap().0, "松手交给我");
        assert!(desk.speech(false, &data, 0.01, true).is_none());
        desk.pat = Some(1.);
        assert!(desk.speech(false, &data, 1.1, true).is_some());
        assert!(desk.speech(false, &data, 2.25, true).unwrap().1 < 1.);
        assert!(desk.speech(false, &data, 2.4, true).is_none());
        desk.play = Some(3.);
        assert!(desk.speech(false, &data, 3.5, false).is_some());
        assert!(desk.speech(false, &data, 6., false).is_none());
        desk.parcel = Some(Parcel {
            ids: vec![1],
            flair: Default::default(),
            start: 7.,
            origin: Pos2::ZERO,
            skipped: 0,
        });
        for animated in [true, false] {
            assert_eq!(
                desk.speech(false, &data, 7.1, animated).is_some(),
                !animated
            );
            assert!(desk.speech(false, &data, 8.65, animated).is_some());
            assert!(desk.speech(false, &data, 9.3, animated).is_none());
        }
    }

    #[test]
    fn all_eight_bubbles_accept_clicks_but_only_the_ball_can_be_dragged() {
        assert_eq!(fan::CONTROLS[2], Control::Sticky);
        assert_eq!(fan::CONTROLS[4], Control::Tools);
        for (index, control) in fan::CONTROLS.into_iter().enumerate() {
            let ctx = Context::default();
            let b = fan::Fan::new(pos2(108., 122.), 1.).buttons[index];
            let mut selected = false;
            for _ in 0..2 {
                let before = selected;
                for event in [None, Some(true), Some(false)] {
                    let mut events = vec![Event::PointerMoved(b.center)];
                    if let Some(pressed) = event {
                        events.push(Event::PointerButton {
                            pos: b.center,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        });
                    }
                    let _ = ctx.run(
                        RawInput {
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            CentralPanel::default().show(ctx, |ui| {
                                let response =
                                    b.draw(ui, control, false, selected, &mut Vec::new());
                                assert_eq!(response.sense.senses_drag(), control == Control::Ball);
                                if response.clicked() {
                                    selected = !selected;
                                }
                            });
                        },
                    );
                    assert_eq!(
                        selected,
                        if event == Some(false) {
                            !before
                        } else {
                            before
                        }
                    );
                }
            }
        }
    }
    #[test]
    fn later_motion_does_not_move_a_released_pet() {
        let end = pos2(1160., 620.);
        assert_eq!(
            release_point(&[
                Event::PointerButton {
                    pos: end,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE
                },
                Event::PointerMoved(pos2(312., 455.)),
            ]),
            Some(end)
        );
    }

    #[test]
    fn no_idle_bounce_or_scale_nan() {
        assert_eq!(pulse(f32::INFINITY, 0., 0.6), 0.);
        assert_eq!(pulse(0.9, 0., 0.6), 0.);
        assert_eq!(pulse(0.3, 0., 0.6), 1.);
    }
}
