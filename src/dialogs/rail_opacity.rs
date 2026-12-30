//! The two rail controls share their dimensions, keyboard steps and reset
//! gestures. Preview values never enter the persisted clipboard index.
use super::*;

enum Setting {
    Size,
    IdleOpacity,
}

pub(super) fn rope_slider(ui: &Ui, origin: Pos2, width: f32, data: &mut Library) -> Option<u16> {
    slider(ui, origin, width, data, Setting::Size)
}

impl App {
    pub(crate) fn rail_opacity_slider(&mut self, ui: &Ui, origin: Pos2, width: f32) {
        if let Some(percent) = slider(
            ui,
            origin,
            width,
            &mut self.store.data,
            Setting::IdleOpacity,
        ) {
            self.change(|s| s.rail_opacity_percent = percent as u8);
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
    }
}

fn slider(ui: &Ui, origin: Pos2, width: f32, data: &mut Library, setting: Setting) -> Option<u16> {
    const STEP: u16 = 5;
    let (id, glyph, title, hint, saved, min, max, normal) = match setting {
        Setting::Size => (
            "rope-size",
            "maximize",
            "晾衣绳大小",
            "桌面与主窗口同步",
            data.rope_percent,
            Library::ROPE_MIN,
            Library::ROPE_MAX,
            100,
        ),
        Setting::IdleOpacity => (
            "rail-opacity",
            "eye",
            "闲置不透明度",
            "鼠标靠近时恢复",
            u16::from(data.rail_opacity_percent),
            u16::from(Library::RAIL_OPACITY_MIN),
            100,
            u16::from(Library::RAIL_OPACITY_DEFAULT),
        ),
    };
    let ctx = ui.ctx();
    let p = ui.painter();
    let x = origin.x;
    let y = origin.y;
    let rail = rect(x + 186., y - 3., (width - 294.).max(1.), 6.);
    let slider = ui
        .interact(
            rail.expand2(vec2(12., 16.)),
            ui.id().with(id),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    let reset_box = center(x + width - 46., y, 84., 34.);
    let reset = area(ui, (id, "reset"), reset_box, &format!("恢复为 {normal}%"));
    let mut value = saved.clamp(min, max);
    let release =
        slider.clicked_by(PointerButton::Primary) || slider.drag_stopped_by(PointerButton::Primary);
    if release {
        slider.request_focus();
    }
    if slider.has_focus() {
        ctx.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                slider.id,
                EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
    let held = slider.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_down());
    let mut commit = release;
    if reset.clicked() {
        value = normal;
        commit = true;
    } else if held || release {
        if let Some(pos) = slider
            .interact_pointer_pos()
            .or_else(|| ctx.input(|i| i.pointer.latest_pos()))
        {
            let fraction = remap_clamp(pos.x, rail.x_range(), 0.0..=1.0);
            let range = max - min;
            value = min + (fraction * f32::from(range)).round() as u16;
        }
    } else if slider.has_focus() {
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowLeft)) {
            value = (value - STEP).max(min);
            commit = true;
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowRight)) {
            value = (value + STEP).min(max);
            commit = true;
        }
    }
    let hot = hover(
        ctx,
        slider.id.with("over"),
        held || slider.hovered() || slider.has_focus(),
    );
    icon(p, glyph, pos2(x + 17., y), 19., mix(SUB, BLUE, hot));
    label(p, pos2(x + 46., y - 10.), title, 16., INK);
    label(p, pos2(x + 46., y + 11.), hint, 13.5, DIM);
    let point = |n: u16| {
        let t = f32::from(n - min) / f32::from(max - min);
        pos2(lerp(rail.x_range(), t), y)
    };
    let thumb = point(value);
    p.rect_filled(rail, 3, rgb(0xe3ebf7));
    if value > min {
        p.rect_filled(
            Rect::from_min_max(rail.min, pos2(thumb.x, rail.bottom())),
            3,
            BLUE,
        );
    }
    p.circle_filled(
        point(normal),
        2.,
        if value > normal { WHITE } else { rgb(0x92a6c2) },
    );
    p.circle_filled(thumb, 15., BLUE.gamma_multiply(0.12 * hot));
    p.circle_filled(thumb + vec2(0., 1.5), 10., Color32::from_black_alpha(21));
    p.circle_filled(thumb, 9. + hot, BLUE);
    p.circle_filled(thumb, 6. + hot, WHITE);
    let over = hover(
        ctx,
        reset.id.with("over"),
        reset.hovered() || reset.has_focus(),
    );
    p.rect_filled(reset_box, 10, mix(FAINT, rgb(0xd5e6ff), over));
    centered(
        p,
        reset_box.center() - vec2(10., 0.),
        &format!("{value}%"),
        14.,
        BLUE,
    );
    icon(
        p,
        "rotate-ccw",
        reset_box.center() + vec2(26., 0.),
        15. + over,
        BLUE,
    );
    let preview = (held && !commit).then_some(value);
    let previous = match setting {
        Setting::Size => std::mem::replace(&mut data.rope_preview, preview),
        Setting::IdleOpacity => {
            std::mem::replace(&mut data.rail_opacity_preview, preview.map(|v| v as u8))
                .map(u16::from)
        }
    };
    if previous != preview {
        ctx.request_repaint();
        ctx.request_repaint_of(ViewportId::ROOT);
    }
    (commit && saved != value).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_opacity_commits_only_on_release_and_resets_to_thirty() {
        let ctx = Context::default();
        let mut data = Library::default();
        let mut frame = |event| {
            let mut change = None;
            let _ = ctx.run(
                RawInput {
                    events: vec![event],
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        change = slider(ui, pos2(0., 40.), 510., &mut data, Setting::IdleOpacity);
                    });
                },
            );
            if let Some(value) = change {
                data.rail_opacity_percent = value as u8;
            }
            (change, data.rail_opacity())
        };
        let pointer = |x| Event::PointerMoved(pos2(x, 40.));
        let button = |x, pressed| Event::PointerButton {
            pos: pos2(x, 40.),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(frame(pointer(234.)), (None, 0.30));
        assert_eq!(frame(button(234., true)), (None, 0.30));
        assert_eq!(frame(pointer(104.)), (None, 0.10));
        assert_eq!(frame(pointer(410.)), (None, 1.));
        assert_eq!(frame(pointer(294.)), (None, 0.55));
        assert_eq!(frame(button(294., false)), (Some(55), 0.55));
        assert_eq!(frame(pointer(464.)), (None, 0.55));
        assert_eq!(frame(button(464., true)), (None, 0.55));
        assert_eq!(frame(button(464., false)), (Some(30), 0.30));
    }
}
