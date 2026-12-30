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

// Keep all seven controls inside the strip, even in the screen corners.
fn tool_rect(controls: Rect, index: usize) -> Rect {
    center(
        controls.center().x - 78. + index as f32 * 26.,
        controls.center().y,
        26.,
        30.,
    )
}

fn pet_pin(ui: &Ui, r: Rect, pinned: bool) -> bool {
    let tip = if pinned {
        "取消桌宠置顶"
    } else {
        "置顶桌宠"
    };
    let response = area(ui, "pin-pet", r, tip);
    let ctx = ui.ctx();
    let p = ui.painter();
    let hot = hover(ctx, response.id.with("over"), response.hovered());
    let selected = motion::fade(ctx, response.id.with("on"), pinned, 0.18);
    let press = motion::fade(
        ctx,
        response.id.with("press"),
        response.is_pointer_button_down_on(),
        0.08,
    );
    let bounce = (std::f32::consts::PI * selected).sin();
    let fill = mix(FAINT.gamma_multiply(hot), BLUE, selected);
    p.circle_filled(r.center(), 12. + bounce - press, fill);
    icon(
        p,
        "pin",
        r.center(),
        18. + hot - 2. * press + bounce,
        mix(mix(SUB, BLUE, hot), WHITE, selected),
    );
    response.clicked()
}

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
fn trajectory(start: Pos2, paws: Pos2, dest: Pos2, age: f32) -> Pos2 {
    if age < THROW {
        return start.lerp(paws, ease_out(age / 0.24));
    }
    let t = smooth((age - THROW) / (LAND - THROW));
    let mut pos = paws.lerp(dest, t);
    pos.y -= t * (1. - t) * 246.;
    pos
}

fn rounded_contains(r: Rect, radius: f32, p: Pos2) -> bool {
    p.distance_sq(r.shrink(radius).clamp(p)) <= radius * radius
}

// Do not leave a rectangular hit area in the corners of the glass pills.
pub(super) fn rounded_hits(hits: &mut Vec<Rect>, r: Rect, radius: f32, density: f32) {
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

#[derive(Default)]
pub(super) struct Toolbar {
    visible: Option<Rect>,
    leaving: Option<f64>,
    contact: Option<Pos2>,
    pub(super) parked: Option<Pos2>,
}

impl Toolbar {
    pub(super) fn contains(&self, p: Pos2) -> bool {
        self.visible.is_some_and(|r| rounded_contains(r, 20., p))
    }

    // An open menu stays available along the path from the last bit of
    // fur touched to *any* of the seven buttons. This is hover geometry
    // only: never send it to the OS as a clickable part of the window.
    fn crossing(&self, p: Pos2) -> bool {
        let (Some(strip), Some(from)) = (self.visible, self.contact) else {
            return false;
        };
        let zone = strip.expand(6.);
        if zone.contains(p) {
            return true;
        }
        let top = from.y - 12.;
        if !(top..zone.top()).contains(&p.y) {
            return false;
        }
        let t = ((p.y - top) / (zone.top() - top).max(1.)).sqrt();
        let left = egui::lerp(from.x - 26. ..=zone.left(), t);
        let right = egui::lerp(from.x + 26. ..=zone.right(), t);
        (left..=right).contains(&p.x)
    }

    fn reveal(&mut self, now: f64, over_body: bool, pointer: Option<Pos2>) -> bool {
        if over_body {
            self.contact = pointer;
        }
        // A repaint without a cursor sample (e.g. remounting the pet
        // after changing its pin) is not evidence that the pointer left.
        // A measured position outside always supersedes the last one.
        self.parked = pointer.or(self.parked).filter(|p| self.contains(*p));
        if self.parked.is_some() || over_body || pointer.is_some_and(|p| self.crossing(p)) {
            self.leaving = None;
            true
        } else if self.visible.is_some() {
            now < *self.leaving.get_or_insert(now + 0.26)
        } else {
            false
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
        self.player.body.contains(p) || self.toolbar.contains(p)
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
                    self.pet_press = self.player.body.contains(pos).then_some((pos, button));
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
            return Some(("松手交给我".into(), 1.));
        }
        if self.life.pose.expecting {
            return Some(("我来啦！".into(), 1.));
        }
        if self.incoming.busy() {
            return Some(("正在接收…".into(), 1.));
        }
        if let Some(parcel) = &self.parcel
            && parcel.age(now) < DELIVERY_TIME
        {
            let text = if parcel.skipped > 0 {
                format!("收到 {} 份 · 跳过 {}", parcel.ids.len(), parcel.skipped)
            } else if parcel.age(now) < LAND && animated {
                "接住啦！".into()
            } else if parcel.ids.len() == 1
                && data
                    .find(parcel.ids[0])
                    .is_some_and(|item| item.kind.image())
            {
                "已挂好 · 双击看图".into()
            } else {
                format!("已挂好 {} 份内容", parcel.ids.len())
            };
            return Some((text, fade(DELIVERY_TIME - parcel.age(now))));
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

fn drag_position(ctx: &Context, frame: &eframe::Frame) -> Option<Pos2> {
    ctx.input(|i| release_point(&i.events))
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
        target: Option<Rect>,
        hits: &mut Vec<Rect>,
    ) {
        let p = &ui.painter().clone();
        let ctx = &ui.ctx().clone();
        let kind = self.store.data.pet.min(3);
        let behavior = self.desk.life.pose;
        let over_target = drag;
        let drag = over_target || behavior.expecting;
        let active = motion::enabled(ctx) && !self.store.data.pet_still;
        if active {
            self.desk.player.prepare(ctx, kind)
        }
        let animated = motion::enabled(ctx);
        let now = self.clock;
        let size = self.desk.area.map_or(ui.max_rect().size(), |r| r.size());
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
        let pointer = if cfg!(target_os = "macos") || self.desk.toolbar.visible.is_some() {
            self.desk
                .pet_window
                .as_ref()
                .and_then(|w| w.pointer(ctx))
                .or_else(|| desktop::pointer(frame, ctx))
                .or(local)
        } else {
            local
        };
        let enabled = ui.is_enabled()
            && !self.desk.tug.held()
            && self.desk.grab.is_none()
            && !self.desk.aim
            && !self.outgoing.active();
        let hovered = enabled && pointer.is_some_and(|pt| self.desk.player.body.contains(pt));
        if hovered {
            ctx.set_cursor_icon(CursorIcon::Grab);
        }
        let gesture = if enabled {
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
            let mouse = drag_position(ctx, frame);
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
            return;
        }

        let pat = elapsed(self.desk.pat);
        let game = elapsed(self.desk.play);
        let playing = game < play::DURATION;
        if self.desk.aim {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            if let Some(cursor) = drag_position(ctx, frame) {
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
        let pose_time = if animated { age } else { f32::INFINITY };
        let greet = if animated { pulse(entry, 0., 0.6) } else { 0. };
        let wave = hover(ctx, id.with("greet"), hovered || drag || self.desk.picker);
        let expect = motion::fade(ctx, id.with("expect"), drag, 0.2);
        let hug = smooth(pose_time / 0.20) * (1. - smooth((pose_time - 0.38) / 0.18));
        let cheer = pulse(pose_time, 0.4, 0.54) + pulse(pose_time, LAND - 0.06, 0.39) * 0.63;
        let look = if let Some(ball) = fetch.ball.or(self.desk.destination) {
            ((ball - friend) / 90.).clamp(Vec2::splat(-1.), Vec2::splat(1.))
        } else if (THROW..LAND + 0.2).contains(&pose_time) {
            let glance = smooth((age - THROW) / 0.23) * (1. - smooth((age - LAND) / 0.2));
            vec2(-glance, -glance * 0.6)
        } else if active {
            behavior.look
        } else if animated {
            pointer
                .map(|v| ((v - c) / 85.).clamp(Vec2::splat(-1.), Vec2::splat(1.)))
                .unwrap_or_default()
        } else {
            Vec2::ZERO
        };
        let energy = greet.max(hug).max(cheer).max(expect);
        let welcome = (0.69 * wave + 0.46 * expect + greet).clamp(0., 1.) * (1. - hug);
        let wag = if animated {
            energy * (now as f32 * 18.).sin()
        } else {
            0.
        };
        if animated && (entry < 0.6 || age < SETTLED) {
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
        let glow = motion::fade(ctx, id.with("glow"), drag || age < 0.65, 0.205);
        if glow > 0. {
            if desktop::clips_drawing() {
                rounded_hits(
                    hits,
                    Rect::from_center_size(c, Vec2::splat(158.)),
                    79.,
                    ctx.pixels_per_point(),
                );
            }
            p.circle_filled(c, 79., white((glow * 103.) as u8));
            p.circle_stroke(c, 76., Stroke::new(2_f32, BLUE.gamma_multiply(glow)));
        }
        let foot = center(friend.x, c.y + fetch.floor + 63., 99., 12.);
        p.add(
            Shadow {
                offset: [0, 1],
                blur: 10,
                spread: 0,
                color: rgb(0x102249).gamma_multiply(0.20),
            }
            .as_shape(foot, 7),
        );
        let pose = pet::Pose {
            welcome: welcome.max(if playing || self.desk.aim { 1. } else { 0. }),
            hug,
            cheer,
            wag: wag + fetch.tilt * 2.2 + joy * (pat.min(1.4) * 13.).sin(),
            blink: if petted || (1.91..2.24).contains(&game) {
                1.
            } else {
                pulse(pose_time, 0.115, 0.21)
            },
            look,
        };
        let action = if petted
            || playing
            || self.desk.aim
            || self.desk.picker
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
        self.desk.player.draw(p, kind, pos, pose, action);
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
        if let Some((text, alpha)) = self
            .desk
            .speech(over_target, &self.store.data, now, animated)
            && alpha > 0.001
        {
            let mut p = p.clone();
            p.multiply_opacity(alpha);
            let bubble = center(
                friend.x,
                (friend.y - 93. - joy * 7.).max(24.),
                (text.chars().count() as f32 * 13. + 27.).clamp(119., 182.),
                32.,
            );
            if desktop::clips_drawing() {
                rounded_hits(hits, bubble, 16., ctx.pixels_per_point());
                hits.push(center(bubble.center().x, bubble.bottom() + 3., 12., 6.));
            }
            let accent = drag || happy;
            let color = if accent { BLUE } else { WHITE };
            shadow(&p, bubble, 16);
            p.rect_filled(bubble, 16, color);
            let tip = bubble.center_bottom();
            p.add(Shape::convex_polygon(
                vec![tip - vec2(6., 1.), tip + vec2(0., 6.), tip + vec2(6., -1.)],
                color,
                Stroke::NONE,
            ));
            centered(
                &p,
                bubble.center(),
                &text,
                13.,
                if accent { WHITE } else { INK },
            );
        }
        let over_body = pointer.is_some_and(|pt| self.desk.player.body.contains(pt));
        let menu = &mut self.desk.toolbar;
        // A visible pill has its own hover lifetime. Do not depend on a
        // fresh mouse event, the pet's outline or a pending close timer.
        let over_controls = pointer.is_some_and(|pt| menu.contains(pt));
        let show = if enabled && (!drag || over_controls) && !self.desk.visits.active() {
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
        let opacity = motion::fade(ctx, Id::new("pet-tools"), show, 0.15);
        let controls = center(c.x, c.y + 91. + (1. - opacity) * 6., 190., 40.);
        // Keep the buttons reachable even when the user arrives mid-fade.
        menu.visible = (show || opacity > 0.001).then_some(controls);
        if opacity > 0.001 {
            let mut overlay = ui.new_child(
                UiBuilder::new()
                    .id_salt("companion-tools")
                    .max_rect(ui.max_rect()),
            );
            if !enabled {
                overlay.disable();
            }
            overlay.set_opacity(opacity);
            let ui = &overlay;
            let p = ui.painter();
            rounded_hits(hits, controls, 20., ctx.pixels_per_point());
            glass(p, controls, 20);
            for (i, (name, tip)) in [
                ("panels-top-left", "打开主窗口"),
                ("scan", "截图"),
                ("pin", "桌宠置顶"),
                ("paw", "更换伙伴"),
                ("ball", "抛球"),
                ("line", "唤起绳子"),
                (
                    if self.desk.folded {
                        "chevron-down"
                    } else {
                        "minus"
                    },
                    if self.desk.folded {
                        "展开绳子"
                    } else {
                        "收起绳子"
                    },
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let r = tool_rect(controls, i);
                let clicked = match i {
                    2 => pet_pin(ui, r, self.store.data.pet_on_top),
                    3 => play::control(ui, r, false, self.desk.picker).clicked(),
                    4 => {
                        let ball = play::control(ui, r, true, playing || self.desk.aim);
                        if ball.drag_started_by(PointerButton::Primary) {
                            self.desk.picker = false;
                            self.desk.pat = None;
                            self.desk.play = None;
                            self.desk.aim = true;
                            self.desk.check_at = 0.;
                            ctx.request_repaint();
                        }
                        ball.clicked()
                    }
                    0 => tool(ui, r, name, &self.shortcut_hint(Shortcut::Show, tip), false),
                    1 => tool(
                        ui,
                        r,
                        name,
                        &self.shortcut_hint(Shortcut::Capture, tip),
                        false,
                    ),
                    5 => summon::button(
                        ui,
                        r,
                        self.desk.summon.active(),
                        &self.shortcut_hint(Shortcut::Summon, "唤起绳子 · 切换窗口后退回桌面"),
                    ),
                    _ => tool(ui, r, name, tip, false),
                };
                if clicked {
                    match i {
                        0 => self.open_library(ctx, false),
                        1 => {
                            self.desk.picker = false;
                            self.capture(ctx, frame);
                        }
                        2 => {
                            self.change(|s| s.pet_on_top = !s.pet_on_top);
                            ctx.request_repaint_of(ViewportId::ROOT);
                        }
                        3 => {
                            self.desk.play = None;
                            self.desk.picker = !self.desk.picker;
                        }
                        4 => {
                            self.desk.picker = false;
                            self.desk.pat = None;
                            self.desk.play = Some(now);
                            self.desk.destination = None;
                            self.desk.check_at = 0.;
                        }
                        5 => self.desk.summon_line(ctx),
                        _ if self.desk.folded => self.desk.summon_line(ctx),
                        _ => {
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
        if animated
            && let (Some(parcel), Some(dest)) = (&self.desk.parcel, target)
            && let Some(file) = self.store.data.find(parcel.ids[0])
        {
            let flight = parcel.age(now);
            if flight < LAND + 0.34 {
                let end = dest.center_top() + vec2(0., 46.);
                let paws = c + vec2(0., 35.);
                let point = trajectory(parcel.origin, paws, end, flight);
                let alpha = 1. - smooth((flight - LAND + 0.02) / 0.12);
                for i in (1..=6).rev() {
                    let trace = flight - 0.022 * i as f32;
                    if (THROW..LAND).contains(&trace) {
                        let v = trajectory(parcel.origin, paws, end, trace);
                        p.circle_filled(v, (7 - i) as f32 * 0.85, white((alpha * 173.) as u8));
                        if desktop::clips_drawing() && alpha > 0.01 {
                            hits.push(Rect::from_center_size(v, Vec2::splat((7 - i) as f32 * 1.7)));
                        }
                    }
                }
                let mut flying = p.clone();
                flying.set_opacity(alpha);
                let size = 36. + 24. * smooth((flight - 0.43) / 0.27);

                let bound = Rect::from_center_size(point, vec2(0.81 * size, size));
                if let Some(photo) = self.thumbs.get(&file.id) {
                    let pic = contain(photo, Rect::from_center_size(point, Vec2::splat(size)));
                    let paper = pic.expand(3.);
                    if desktop::clips_drawing() && alpha > 0.01 {
                        rounded_hits(hits, paper, 5., ctx.pixels_per_point());
                    }
                    shadow(&flying, paper, 5);
                    flying.rect_filled(paper, 5, WHITE);
                    image(&flying, photo, pic);
                } else {
                    if desktop::clips_drawing() && alpha > 0.01 {
                        hits.push(bound);
                    }
                    shadow(&flying, bound, 9);
                    card::file_icon(&flying, point, size, &file.name);
                }
                let burst = pulse(flight, LAND - 0.02, 0.36);
                for i in 0..8 {
                    let dir = Vec2::angled(i as f32 * std::f32::consts::TAU / 8.);
                    let star = end + dir * (35. + (flight - LAND) * 80.);
                    spark(p, star, burst * 5.5, rgb(0xffb324), hits);
                }
            }
        }
        let reveal = motion::fade(ctx, Id::new("pet-picker"), self.desk.picker, 0.19);
        if reveal > 0. {
            let sign = if c.x > size.x * 0.5 { -1. } else { 1. };
            let panel = center(
                (c.x + sign * (319. - (1. - reveal) * 8.)).clamp(219., (size.x - 219.).max(219.)),
                (c.y + 9.).clamp(113., (size.y - 119.).max(113.)),
                414.,
                206.,
            );
            rounded_hits(hits, panel, 20., ctx.pixels_per_point());
            if self.desk.picker
                && ctx.input(|i| i.pointer.any_pressed())
                && pointer.is_some_and(|pos| !panel.contains(pos) && !self.desk.pet_hit(pos))
            {
                self.desk.picker = false;
            }
            self.pet_picker(ui, panel, reveal);
        }
    }

    fn pet_picker(&mut self, ui: &Ui, r: Rect, t: f32) {
        let mut p = ui.painter().clone();
        p.set_opacity(t);
        glass(&p, r, 20);
        let ctx = ui.ctx();
        let header = pos2(r.left() + 21., r.top() + 28.);
        p.text(header, Align2::LEFT_CENTER, "我的桌宠", bold(17.), INK);
        let recall = center(r.left() + 141., header.y, 83., 29.);
        let raise = area(
            ui,
            "picker-summon",
            recall,
            &self.shortcut_hint(Shortcut::Summon, "唤起绳子"),
        );
        let hot = hover(ctx, raise.id.with("hot"), raise.hovered());
        p.rect_filled(recall, 14, mix(FAINT, rgb(0xd7e6ff), hot));
        centered(&p, recall.center(), "唤起绳子", 13., BLUE);
        if raise.clicked() && self.desk.picker {
            self.desk.summon_line(ctx);
        }
        let can_jump = motion::enabled(ctx) && !self.store.data.pet_still && !self.desk.folded;
        if can_jump {
            for (index, (title, tip, glyph, call)) in [
                (
                    "跳上绳子",
                    "跳上绳子玩耍 (J)",
                    "move-up-right",
                    perch::Call::Play,
                ),
                (
                    "绳上打盹",
                    "趴在绳子上打盹 (Shift + J)",
                    "cloud",
                    perch::Call::Sleep,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let bounds = center(r.left() + 233. + 93. * index as f32, header.y, 87., 29.);
                let button = area(ui, ("jump-to-rope", index), bounds, tip);
                let over = hover(ctx, button.id.with("active"), button.hovered());
                p.rect_filled(bounds, 14, mix(FAINT, rgb(0xd7e6ff), over));
                icon(&p, glyph, bounds.center() - vec2(29., 0.), 14., BLUE);
                centered(&p, bounds.center() + vec2(9., 0.), title, 13., BLUE);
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
        icon(
            &p,
            "x",
            close.center(),
            16.,
            if exit.hovered() { BLUE } else { SUB },
        );
        if exit.clicked() {
            self.desk.picker = false;
        }
        for i in 0..4 {
            let bounds = rect(r.left() + 14. + i as f32 * 98., r.top() + 53., 91., 138.);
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
                &p,
                i as u8,
                b + vec2(0., 49.),
                87.,
                pet::Pose {
                    welcome: hot,
                    ..Default::default()
                },
            );
            centered(
                &p,
                b + vec2(0., 102.),
                pet::NAMES[i],
                14.,
                mix(INK, BLUE, active),
            );
            centered(&p, b + vec2(0., 121.), pet::TYPES[i], 11.5, SUB);
            if active > 0. {
                let mark = bounds.right_top() + vec2(-11., 11.);
                p.circle_filled(mark, 8. * active, BLUE);
                icon(&p, "check", mark, 12., WHITE.gamma_multiply(active));
            }
            if pick.clicked() && self.desk.picker {
                if self.change(|s| s.pet = i as u8) {
                    self.desk.greeting = Some(self.clock);
                }
                self.desk.picker = false;
                ctx.request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn toolbar_only_opens_from_the_pet_and_waits_for_a_crossing_without_capturing_it() {
        let mut bar = Toolbar::default();
        let strip = center(300., 400., 190., 40.);
        let button = tool_rect(strip, 6).center();
        let paw = strip.center_top() - vec2(0., 15.);
        assert!(!bar.reveal(0., false, None));
        assert!(!bar.reveal(1., false, Some(button)));
        assert!(bar.reveal(2., true, Some(paw)));
        bar.visible = Some(strip);
        assert!(!bar.contains(paw));
        assert!(!bar.contains(strip.left_top() + vec2(3., 3.)));
        assert!(bar.reveal(2.4, false, None));
        assert!(bar.reveal(2.6, false, Some(button)));
        assert!(bar.reveal(6., false, Some(button)));
        let outside = Some(pos2(50., 50.));
        assert!(bar.reveal(7., false, outside));
        assert!(!bar.reveal(7.3, false, outside));
        bar.visible = None;
        assert!(!bar.reveal(9., false, Some(button)));
    }

    #[test]
    fn stationary_button_hover_cancels_an_expired_close_even_during_fade() {
        let mut bar = Toolbar::default();
        let strip = center(300., 400., 190., 40.);
        assert!(bar.reveal(0., true, Some(pos2(300., 305.))));
        bar.visible = Some(strip);
        assert!(bar.reveal(0.3, false, None));
        assert!(!bar.reveal(0.6, false, None));
        for i in 0..7 {
            let button = tool_rect(strip, i).center();
            for t in [0.63, 1., 10., 90.] {
                assert!(bar.reveal(100. * i as f64 + t, false, Some(button)));
                assert_eq!(bar.parked, Some(button));
                assert!(bar.leaving.is_none());
            }
        }
        assert!(bar.reveal(700., false, None));
        assert!(bar.reveal(750., false, None));
        assert_eq!(bar.parked, Some(tool_rect(strip, 6).center()));
        assert!(bar.reveal(751., false, Some(pos2(10., 10.))));
        assert!(!bar.reveal(752., false, None));
        assert!(bar.parked.is_none());
    }

    #[test]
    fn slow_diagonal_crossing_to_each_tool_does_not_depend_on_a_timer() {
        let strip = center(310., 370., 190., 40.);
        for from in [pos2(310., 241.), pos2(341., 291.), pos2(270., 333.)] {
            for i in 0..7 {
                let mut menu = Toolbar::default();
                let target = tool_rect(strip, i).center();
                assert!(!menu.reveal(0., false, Some(target)));
                assert!(menu.reveal(1., true, Some(from)));
                menu.visible = Some(strip);
                for n in 1..=20 {
                    let at = from.lerp(target, n as f32 / 20.);
                    assert!(menu.reveal(n as f64, false, Some(at)));
                    if at.y < strip.top() {
                        assert!(!menu.contains(at), "transparent gap must pass through");
                    }
                }
                assert!(menu.reveal(50., false, Some(target)));
                assert!(menu.reveal(51., false, Some(pos2(30., 200.))));
                assert!(!menu.reveal(52., false, Some(pos2(30., 200.))));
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
            start: 7.,
            origin: Pos2::ZERO,
            skipped: 0,
        });
        for animated in [true, false] {
            assert!(desk.speech(false, &data, 7.1, animated).is_some());
            assert!(desk.speech(false, &data, 9.3, animated).is_none());
        }
    }

    #[test]
    fn seven_controls_fit_the_strip_at_both_edges() {
        for x in [108., 1332.] {
            let strip = center(x, 213., 190., 40.);
            for (i, delta) in [-78., -52., -26., 0., 26., 52., 78.]
                .into_iter()
                .enumerate()
            {
                let hit = tool_rect(strip, i);
                assert!(strip.contains_rect(hit));
                assert!(hit.contains(pos2(x + delta, 213.)));
                if i > 0 {
                    assert!(tool_rect(strip, i - 1).right() <= hit.left());
                }
            }
        }
    }

    #[test]
    fn pin_button_is_clickable_in_both_states() {
        let ctx = Context::default();
        let r = tool_rect(center(108., 213., 190., 40.), 2);
        let mut pinned = false;
        for _ in 0..2 {
            let before = pinned;
            for event in [None, Some(true), Some(false)] {
                let mut events = vec![Event::PointerMoved(r.center())];
                if let Some(pressed) = event {
                    events.push(Event::PointerButton {
                        pos: r.center(),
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
                            if pet_pin(ui, r, pinned) {
                                pinned = !pinned;
                            }
                        });
                    },
                );
                assert_eq!(
                    pinned,
                    if event == Some(false) {
                        !before
                    } else {
                        before
                    }
                );
            }
        }
    }

    #[test]
    fn accepted_file_pauses_in_paws_then_lands_under_peg() {
        let start = pos2(1338., 110.);
        let paws = pos2(1328., 157.);
        let end = Layout::new(1440.).slot(0, 23).rect.center_top() + vec2(0., 46.);
        assert_eq!(trajectory(start, paws, end, 0.), start);
        for t in [0.24, 0.32, THROW] {
            assert_eq!(trajectory(start, paws, end, t), paws);
        }
        let mid = trajectory(start, paws, end, (THROW + LAND) / 2.);
        assert!(mid.x > end.x && mid.x < paws.x);
        assert!(mid.y < end.y);
        assert!(trajectory(start, paws, end, LAND).distance(end) < 0.001);
        let mut x = paws.x;
        for n in 0..=120 {
            let pos = trajectory(start, paws, end, THROW + (LAND - THROW) * n as f32 / 120.);
            assert!(pos.y >= 30. && pos.x <= x + 0.001);
            x = pos.x;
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
