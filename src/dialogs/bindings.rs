//! Shortcut recording lives in the settings sheet. Keep the old registration
//! intact until a complete, valid replacement has actually been saved.
use super::*;
use crate::shortcuts::{Action, Binding, Shortcuts};

#[derive(Default)]
pub(crate) struct BindingsPanel {
    listening: Option<Action>,
    blurred: Option<f64>,
    feedback: Option<(String, bool)>,
}

enum Edit {
    Listen(Action),
    Stop,
    Assign(Action, Option<Binding>),
    Reset,
}

const SECTIONS: [(bool, &str, &str, f32); 2] = [
    (true, "全局快捷键", "使用其他应用时也能触发", 76.),
    (false, "应用内快捷键", "晾剪窗口获得焦点时生效", 299.),
];

fn row_bounds(panel: Rect, heading_y: f32, index: usize) -> Rect {
    center(
        panel.center().x,
        heading_y + 40. + 45. * index as f32,
        panel.width(),
        43.,
    )
}

impl BindingsPanel {
    pub fn recording(&self) -> bool {
        self.listening.is_some()
    }

    // X11 reports a temporary focus loss while a registered global key
    // is held. Give its notification time to arrive before ending capture.
    fn left_window(&mut self, ctx: &Context) -> bool {
        let (focused, now) = ctx.input(|i| (i.focused, i.time));
        if focused {
            self.blurred = None;
            return false;
        }
        if cfg!(target_os = "linux") {
            let left = self.blurred.get_or_insert(now);
            let remaining = 0.18 - (now - *left);
            if remaining > 0. {
                ctx.request_repaint_after(Duration::from_secs_f64(remaining));
                return false;
            }
        }
        true
    }

    pub(super) fn listen(&mut self, app: &mut App, action: Option<Action>) {
        self.listening = action;
        self.blurred = None;
        self.feedback = None;
        app.platform.recording(self.recording());
    }

    fn edit(&mut self, app: &mut App, edit: Edit) {
        let mut new = app.store.data.shortcuts;
        let success = match edit {
            Edit::Stop => return self.listen(app, None),
            Edit::Listen(action) => return self.listen(app, Some(action)),
            Edit::Assign(action, value) => {
                new[action] = value;
                if value.is_some() {
                    format!("「{}」已设为 {}", action.label(), new.label(action))
                } else {
                    format!("已清除「{}」的快捷键", action.label())
                }
            }
            Edit::Reset => {
                new = Shortcuts::default();
                "已恢复全部默认快捷键".into()
            }
        };
        match app.apply_shortcuts(new) {
            Ok(()) => {
                self.listen(app, None);
                self.feedback = Some((success, false));
            }
            Err(reason) => self.feedback = Some((reason, true)),
        }
    }
}

impl App {
    pub(crate) fn shortcut_hint(&self, action: Action, name: &str) -> String {
        if let Some(binding) = self.store.data.shortcuts[action]
            && (!action.global() || self.platform.shortcut_active(action))
        {
            return format!("{name}   {}", binding.label());
        }
        name.to_owned()
    }

    pub(super) fn shortcut_settings(&mut self, ui: &Ui, r: Rect, panel: &mut BindingsPanel) {
        let ctx = ui.ctx();
        if let Some(action) = panel.listening
            && ui.is_enabled()
            && !ui.is_sizing_pass()
        {
            let cancel = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
                || panel.left_window(ctx);
            if cancel {
                panel.edit(self, Edit::Stop);
            } else if ctx.input(|i| i.key_pressed(Key::Backspace) || i.key_pressed(Key::Delete)) {
                panel.edit(self, Edit::Assign(action, None));
            } else if let Some(key) = self.platform.take_recorded().map(Ok).or_else(|| {
                ctx.input(|i| {
                    i.events
                        .iter()
                        .find_map(|e| Binding::from_event(e, i.modifiers))
                })
            }) {
                match key {
                    Ok(binding) => panel.edit(self, Edit::Assign(action, Some(binding))),
                    Err(error) => panel.feedback = Some((error, true)),
                }
            }
        }
        let p = ui.painter();
        let x = r.left();
        let y = r.top();
        let mut edit = None;
        if link(
            ui,
            "reset-shortcuts",
            center(r.right() - 114., y + 18., 126., 34.),
            "rotate-ccw",
            "全部恢复默认",
        ) {
            edit = Some(Edit::Reset);
        }
        p.hline(x..=r.right(), y + 51., Stroke::new(1_f32, EDGE));
        let keys = self.store.data.shortcuts;
        let mut unavailable = false;
        for (global, heading, subtitle, offset) in SECTIONS {
            let top = y + offset;
            let size = p.text(
                pos2(x + 2., top),
                Align2::LEFT_CENTER,
                heading,
                font(15.5),
                INK,
            );
            label(p, pos2(size.right() + 14., top), subtitle, 13., DIM);
            for (i, action) in Action::ALL
                .into_iter()
                .filter(|a| a.global() == global)
                .enumerate()
            {
                let failed =
                    global && keys[action].is_some() && !self.platform.shortcut_active(action);
                unavailable |= failed;
                let row = row_bounds(r, top, i);
                if let Some(cmd) = binding_row(
                    ui,
                    row,
                    keys,
                    action,
                    panel.listening == Some(action),
                    failed,
                ) {
                    edit = Some(cmd);
                }
            }
        }
        if let Some(edit) = edit {
            if matches!(edit, Edit::Listen(_)) {
                ctx.memory_mut(|m| {
                    if let Some(id) = m.focused() {
                        m.surrender_focus(id);
                    }
                });
            }
            panel.edit(self, edit);
            ctx.request_repaint();
        }
        feedback(
            p,
            rect(x, r.bottom() - 54., r.width(), 54.),
            panel,
            unavailable,
        );
    }
}

pub(super) fn link(ui: &Ui, key: &str, bounds: Rect, glyph: &str, text: &str) -> bool {
    let res = area(ui, key, bounds, "");
    let t = hover(
        ui.ctx(),
        res.id.with("hover"),
        res.hovered() || res.has_focus(),
    );
    let down = fade(
        ui.ctx(),
        res.id.with("press"),
        res.is_pointer_button_down_on(),
        0.08,
    );
    let p = ui.painter();
    p.rect_filled(bounds.shrink(down), 10, mix(FAINT, rgb(0xdceaff), t));
    let text = p.layout_no_wrap(text.to_owned(), font(14.), BLUE);
    let at = bounds.center() - vec2(text.size().x * 0.5 + 12., 0.);
    icon(p, glyph, at + vec2(9., 0.), 17., BLUE);
    p.galley(at + vec2(25., -text.size().y * 0.5), text, BLUE);
    res.clicked()
}

fn binding_row(
    ui: &Ui,
    r: Rect,
    keys: Shortcuts,
    action: Action,
    listening: bool,
    failed: bool,
) -> Option<Edit> {
    let ctx = ui.ctx();
    let p = ui.painter();
    let x = r.left();
    let y = r.center().y;
    let btn = area(
        ui,
        ("record-binding", action),
        rect(x, r.top(), r.width() - 78., r.height()),
        "",
    );
    let hot = hover(ctx, btn.id.with("hover"), btn.hovered() || btn.has_focus());
    let active = fade(ctx, btn.id.with("active"), listening, 0.14);
    let field = center(r.right() - 190., y, 222., 37.);
    p.rect_filled(field, 11, mix(rgb(0xf5f8fc), FAINT, hot.max(active)));
    let stroke = if failed && !listening {
        RED
    } else {
        mix(EDGE, BLUE, active.max(0.38 * hot))
    };
    p.rect_stroke(
        field,
        11,
        Stroke::new(1. + active * 0.5, stroke),
        StrokeKind::Inside,
    );
    let glyph = match action {
        Action::Show => "panels-top-left",
        Action::Capture => "scan",
        Action::Summon => "panel-top",
        Action::Sticky => "notebook-pen",
        Action::Desktop => "house",
        Action::Search => "search",
        Action::New => "square-pen",
    };
    let ink = mix(SUB, BLUE, active.max(hot));
    icon(p, glyph, pos2(x + 14., y), 18.5, ink);
    label(
        p,
        pos2(x + 37., y),
        action.label(),
        15.5,
        mix(INK, BLUE, active),
    );
    if failed && !listening {
        icon(p, "circle-alert", pos2(field.left() - 18., y), 16., RED);
    }
    if listening {
        let mods = ctx.input(|i| i.modifiers);
        let mut live = String::new();
        for (pressed, text) in [
            (mods.ctrl, "Ctrl "),
            (
                mods.alt,
                if cfg!(target_os = "macos") {
                    "Option "
                } else {
                    "Alt "
                },
            ),
            (mods.mac_cmd, "⌘ "),
            (mods.shift, "Shift "),
        ] {
            if pressed {
                live.push_str(text);
            }
        }
        live.push_str(if live.is_empty() {
            "请按下组合键…"
        } else {
            "…"
        });
        centered(p, field.center(), &live, 14., BLUE);
    } else if let Some(binding) = keys[action] {
        let key_label = binding.label();
        let caps: Vec<_> = key_label
            .split_whitespace()
            .map(|s| p.layout_no_wrap(s.to_owned(), font(13.), INK))
            .collect();
        // Keep even all four Mac modifiers and Space within the same field.
        let count = caps.len() as f32;
        let ink = caps.iter().map(|cap| cap.size().x.max(11.)).sum::<f32>();
        let padding = ((field.width() - 10. - ink - 5. * (count - 1.)) / count).clamp(3., 13.);
        let span = ink + count * padding + 5. * (count - 1.);
        let mut at = field.center().x - span * 0.5;
        for cap in caps {
            let w = cap.size().x.max(11.) + padding;
            let cap_r = rect(at, y - 12.5, w, 25.);
            p.rect_filled(cap_r.translate(vec2(0., 1.)), 6, rgb(0xd6e1ee));
            p.rect_filled(cap_r, 6, WHITE);
            p.rect_stroke(cap_r, 6, Stroke::new(1_f32, EDGE), StrokeKind::Inside);
            p.galley(cap_r.center() - cap.size() * 0.5, cap, INK);
            at += w + 5.;
        }
    } else {
        centered(p, field.center(), "点击设置", 13.5, DIM);
    }
    let default = Shortcuts::default()[action];
    let mut edit = btn.clicked().then_some(if listening {
        Edit::Stop
    } else {
        Edit::Listen(action)
    });
    for (which, name, tip, enabled, value) in [
        (0, "x", "清除快捷键", keys[action].is_some(), None),
        (
            1,
            "rotate-ccw",
            "恢复默认快捷键",
            keys[action] != default || failed,
            default,
        ),
    ] {
        let at = pos2(r.right() - 53. + which as f32 * 37., y);
        if enabled {
            let res = area(
                ui,
                ("change-binding", action, which),
                Rect::from_center_size(at, Vec2::splat(32.)),
                tip,
            );
            let over = hover(ctx, res.id.with("hover"), res.hovered() || res.has_focus());
            p.rect_filled(res.rect, 10, FAINT.gamma_multiply(over));
            icon(p, name, at, 16.5, mix(SUB, BLUE, over));
            if res.clicked() {
                edit = Some(Edit::Assign(action, value));
            }
        } else {
            icon(p, name, at, 16.5, rgb(0xc8d4e3));
        }
    }
    edit
}

fn feedback(p: &Painter, bounds: Rect, panel: &BindingsPanel, unavailable: bool) {
    let (glyph, tint, message, hint) = match &panel.feedback {
        Some((msg, true)) => (
            "circle-alert",
            RED,
            msg.as_str(),
            if panel.recording() {
                "请换个组合，或按 Esc 取消录制"
            } else {
                "原有快捷键已保留"
            },
        ),
        Some((msg, false)) => ("circle-check", rgb(0x148b65), msg.as_str(), ""),
        None if panel.recording() => (
            "keyboard",
            BLUE,
            if cfg!(target_os = "macos") {
                "按住 ⌘、Ctrl 或 Option，再按字母、数字、空格或 F1–F12"
            } else {
                "按住 Ctrl 或 Alt，再按字母、数字、空格或 F1–F12"
            },
            "按 Esc 取消录制，按 Delete 清除",
        ),
        None if unavailable => (
            "circle-alert",
            RED,
            "标红的快捷键不可用，请尝试其他组合。",
            "",
        ),
        None => (
            "keyboard",
            BLUE,
            "点击按键框录制新组合，修改后自动保存。",
            "",
        ),
    };
    p.rect_filled(bounds, 12, mix(WHITE, tint, 0.065));
    icon(p, glyph, bounds.left_center() + vec2(25., 0.), 18., tint);
    let origin = bounds.left_center() + vec2(44., 0.);
    let message = short(p, message, font(13.5), bounds.width() - 58.);
    if hint.is_empty() {
        label(p, origin, &message, 13.5, SUB);
    } else {
        label(p, origin - vec2(0., 10.), &message, 13.5, tint);
        label(p, origin + vec2(0., 10.), hint, 12.5, SUB);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_seven_bindings_fit_between_headers_and_feedback_in_the_original_sheet() {
        let panel = rect(30., 20., 510., 516.);
        let mut bottom = panel.top() + 51.;
        let mut rows = Vec::new();
        for (global, _, _, offset) in SECTIONS {
            let heading = panel.top() + offset;
            assert!(heading - 12. > bottom);
            bottom = heading + 12.;
            for (i, action) in Action::ALL
                .into_iter()
                .filter(|a| a.global() == global)
                .enumerate()
            {
                let row = row_bounds(panel, heading, i);
                assert!(row.top() > bottom && row.height() >= 37.);
                bottom = row.bottom();
                rows.push(action);
            }
        }
        assert!(bottom < panel.bottom() - 54.);
        assert_eq!(rows, Action::ALL);
        assert_eq!(rows[3], Action::Sticky);
    }

    #[test]
    fn shortcuts_have_distinct_record_clear_and_reset_targets() {
        let ctx = Context::default();
        let mut keys = Shortcuts::default();
        keys[Action::New] = Some(Binding::from_key(Key::B, Modifiers::ALT).unwrap());
        let frame = |x: Option<f32>, listening: bool| {
            let mut result = None;
            let mut input = RawInput::default();
            if let Some(x) = x {
                input
                    .events
                    .extend([true, false].map(|pressed| Event::PointerButton {
                        pos: pos2(x, 50.),
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    }));
            }
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    result = binding_row(
                        ui,
                        center(265., 50., 510., 43.),
                        keys,
                        Action::New,
                        listening,
                        false,
                    );
                });
            });
            result
        };
        frame(None, false);
        assert!(matches!(
            frame(Some(330.), false),
            Some(Edit::Listen(Action::New))
        ));
        assert!(matches!(frame(Some(330.), true), Some(Edit::Stop)));
        assert!(matches!(
            frame(Some(467.), false),
            Some(Edit::Assign(Action::New, None))
        ));
        assert!(
            matches!(frame(Some(504.), false), Some(Edit::Assign(Action::New, value)) if value == Shortcuts::default()[Action::New])
        );
    }

    #[test]
    fn recording_stops_after_switching_to_another_app() {
        let ctx = Context::default();
        let mut panel = BindingsPanel::default();
        let mut blur = |time, focused| {
            let mut left = false;
            let _ = ctx.run(
                RawInput {
                    time: Some(time),
                    focused,
                    ..Default::default()
                },
                |ctx| {
                    left = panel.left_window(ctx);
                },
            );
            left
        };
        assert!(!blur(0., true));
        assert_eq!(blur(0.1, false), !cfg!(target_os = "linux"));
        assert!(!blur(0.19, true));
        assert_eq!(blur(0.3, false), !cfg!(target_os = "linux"));
        assert!(blur(0.6, false));
    }
}
