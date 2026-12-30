//! A widget receives only one click response even when a slow redraw collects
//! two releases. egui's click count is global to the viewport, not the card.
use super::*;
use std::time::Duration;

#[derive(Clone, Copy)]
struct Pending {
    body: Id,
    pass: u64,
    pos: Pos2,
    deadline: f64,
}

/// Defer only primary clicks on images. Nested controls and native drags take
/// precedence, and keyboard activation and context clicks stay immediate.
pub(super) fn resolve(res: &Response, item: &Item, action: Option<Operation>) -> Option<Operation> {
    let detail = Operation::Detail(item.id);
    if !item.kind.image() {
        return action.or_else(|| (res.clicked() || res.secondary_clicked()).then_some(detail));
    }

    let ctx = &res.ctx;
    let key = Id::new(("image-preview", ctx.viewport_id()));
    let pending = ctx
        .data(|d| d.get_temp::<Pending>(key))
        .filter(|p| p.body == res.id);
    let click = res.clicked_by(PointerButton::Primary);
    let immediate =
        action.or_else(|| (res.secondary_clicked() || (res.clicked() && !click)).then_some(detail));
    if pending.is_none() && !click {
        return immediate;
    }
    if pending.is_some() {
        ctx.data_mut(|d| d.remove::<Pending>(key));
    }
    let cancelled = ctx.input(|i| {
        i.raw_scroll_delta != Vec2::ZERO
            || !i.raw.dropped_files.is_empty()
            || !i.raw.hovered_files.is_empty()
            || i.raw.events.iter().any(|event| {
                matches!(
                    event,
                    Event::Key { pressed: true, .. } | Event::WindowFocused(false)
                )
            })
            || (!click
                && (i.pointer.any_released()
                    || (i.pointer.any_down() && !res.is_pointer_button_down_on())))
    });
    if immediate.is_some()
        || cancelled
        || !res.enabled()
        || res.dragged()
        || ctx.memory(|m| m.top_modal_layer().is_some())
    {
        return immediate;
    }

    let pass = ctx.cumulative_pass_nr();
    let now = ctx.input(|i| i.time);
    let visible = ctx
        .layer_transform_to_global(res.layer_id)
        .unwrap_or_default()
        * res.interact_rect;
    // Drop delayed work when a view was closed, paged, filtered or scrolled away.
    let pending = pending.filter(|p| p.pass + 1 == pass && visible.contains(p.pos));
    let next = if click {
        let (delay, tolerance) = ctx.options(|o| {
            (
                o.input_options.max_double_click_delay,
                2. * o.input_options.max_click_dist,
            )
        });
        let (pos, previous) = ctx.input(|i| {
            let mut releases = i.raw.events.iter().rev().filter_map(|event| match event {
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    ..
                } => Some(*pos),
                _ => None,
            });
            let pos = releases.next();
            // A drag release and a real click can arrive together too.
            let multi = i.pointer.button_double_clicked(PointerButton::Primary)
                || i.pointer.button_triple_clicked(PointerButton::Primary);
            (pos, releases.next().filter(|_| multi))
        });
        let pos = pos.filter(|p| visible.contains(*p))?;
        let previous = previous
            .or_else(|| pending.filter(|p| now <= p.deadline).map(|p| p.pos))
            .filter(|p| visible.contains(*p));
        if previous.is_some_and(|p| p.distance(pos) <= tolerance) {
            return Some(Operation::Pin(item.id));
        }
        Pending {
            body: res.id,
            pass,
            pos,
            deadline: now + delay,
        }
    } else {
        Pending { pass, ..pending? }
    };

    // A second press might still become a drag. Its release will wake us.
    if !ctx.input(|i| i.pointer.any_down()) {
        if now >= next.deadline {
            return Some(detail);
        }
        ctx.request_repaint_after(Duration::from_secs_f64(next.deadline - now));
    }
    ctx.data_mut(|d| d.insert_temp(key, next));
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Library;
    use Operation::*;

    const SHOT: Pos2 = pos2(25., 44.);
    const TEXT: Pos2 = pos2(25., 124.);
    const IMAGE: Pos2 = pos2(25., 284.);

    fn test_art(ctx: &Context) -> Art {
        let blank = ctx.load_texture(
            "test",
            ColorImage::filled([1, 1], WHITE),
            TextureOptions::LINEAR,
        );
        Art {
            penumbra: blank.clone(),
            sky: blank.clone(),
            peg: blank.clone(),
            rope: blank.clone(),
            logo: blank.clone(),
            figma: blank,
        }
    }

    fn tile<'a>(item: &'a Item, art: &'a Art, r: Rect) -> Tile<'a> {
        Tile {
            entry: item,
            photo: item.kind.image().then_some(&art.sky),
            art,
            r,
            pose: motion::Pose {
                rect: r,
                angle: 0.,
                peg_angle: 0.,
                peg_lift: 0.,
                opacity: 1.,
            },
            selected: false,
            pull: 0.,
            copied_at: None,
        }
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn click(pos: Pos2) -> Vec<Event> {
        vec![button(pos, true), button(pos, false)]
    }

    fn frame(ctx: &Context, time: f64, events: Vec<Event>) -> Option<Operation> {
        frame_in(ctx, ViewportId::ROOT, time, events)
    }

    fn frame_in(
        ctx: &Context,
        viewport_id: ViewportId,
        time: f64,
        events: Vec<Event>,
    ) -> Option<Operation> {
        let art = test_art(ctx);
        let mut result = None;
        let mut input = RawInput {
            viewport_id,
            time: Some(time),
            events,
            ..Default::default()
        };
        input.viewports.entry(viewport_id).or_default();
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                for (idx, item) in Library::default().items.iter().take(4).enumerate() {
                    let r = rect(0., 10. + 80. * idx as f32, 650., 68.);
                    if let Some(op) = tile(item, &art, r).row(ui) {
                        assert!(result.is_none());
                        result = Some(op);
                    }
                }
            });
        });
        result
    }

    fn setup() -> Context {
        let ctx = Context::default();
        frame(&ctx, 0., vec![]);
        ctx
    }

    #[test]
    fn second_click_pins_and_consumes_preview_even_in_a_single_frame() {
        let ctx = setup();
        assert!(frame(&ctx, 0.1, click(SHOT)).is_none());
        assert!(matches!(frame(&ctx, 0.2, click(SHOT)), Some(Pin(1))));
        assert!(frame(&ctx, 0.6, vec![]).is_none());
        let rapid = [click(IMAGE), click(IMAGE)].concat();
        assert!(matches!(frame(&ctx, 0.7, rapid), Some(Pin(4))));
        assert!(frame(&ctx, 1.2, vec![]).is_none());
    }

    #[test]
    fn changing_card_only_previews_latest_image_once_and_text_is_immediate() {
        let ctx = setup();
        assert!(frame(&ctx, 0.1, click(IMAGE)).is_none());
        assert!(frame(&ctx, 0.2, click(SHOT)).is_none());
        assert!(frame(&ctx, 0.42, vec![]).is_none());
        assert!(matches!(frame(&ctx, 0.55, vec![]), Some(Detail(1))));
        assert!(frame(&ctx, 0.8, vec![]).is_none());
        assert!(frame(&ctx, 1., click(SHOT)).is_none());
        assert!(matches!(frame(&ctx, 1.1, click(TEXT)), Some(Detail(2))));
        assert!(frame(&ctx, 1.6, vec![]).is_none());
    }

    #[test]
    fn clicks_cannot_pair_across_desktop_and_window() {
        let ctx = setup();
        let desktop = ViewportId::from_hash_of("desk");
        assert!(frame(&ctx, 0.1, click(SHOT)).is_none());
        frame_in(&ctx, desktop, 0.12, vec![]);
        assert!(frame_in(&ctx, desktop, 0.14, click(SHOT)).is_none());
        assert!(matches!(
            frame_in(&ctx, desktop, 0.18, click(SHOT)),
            Some(Pin(1))
        ));
        assert!(matches!(frame(&ctx, 0.2, click(SHOT)), Some(Pin(1))));
    }

    #[test]
    fn coalesced_clicks_on_distinct_cards_are_not_a_double_click() {
        let ctx = setup();
        assert!(frame(&ctx, 0.1, [click(SHOT), click(IMAGE)].concat()).is_none());
        assert!(matches!(frame(&ctx, 0.6, vec![]), Some(Detail(4))));
    }

    #[test]
    fn controls_and_drag_take_priority_over_preview() {
        let ctx = setup();
        frame(&ctx, 0.1, click(SHOT));
        assert!(matches!(
            frame(&ctx, 0.2, click(pos2(592., 44.))),
            Some(Copy(1, Some(_)))
        ));
        assert!(matches!(
            frame(&ctx, 0.3, click(pos2(554., 44.))),
            Some(Star(1, Some(_)))
        ));
        assert!(matches!(
            frame(&ctx, 0.4, click(pos2(630., 44.))),
            Some(Detail(1))
        ));
        assert!(frame(&ctx, 0.7, vec![]).is_none());
        frame(&ctx, 1., click(SHOT));
        assert!(frame(&ctx, 1.2, vec![button(SHOT, true)]).is_none());
        assert!(frame(&ctx, 1.31, vec![]).is_none());
        assert!(matches!(
            frame(&ctx, 1.32, vec![Event::PointerMoved(TEXT)]),
            Some(Lift(1))
        ));
        assert!(frame(&ctx, 1.4, vec![button(TEXT, false)]).is_none());
        assert!(frame(&ctx, 2., vec![]).is_none());
    }

    #[test]
    fn drag_release_and_quick_click_in_one_frame_only_count_as_one_click() {
        let ctx = setup();
        let end = SHOT + vec2(90., 0.);
        frame(&ctx, 0.1, vec![button(SHOT, true)]);
        assert!(matches!(
            frame(&ctx, 0.2, vec![Event::PointerMoved(end)]),
            Some(Lift(1))
        ));
        let events = [vec![button(end, false)], click(end)].concat();
        assert!(frame(&ctx, 0.3, events).is_none());
        assert!(matches!(frame(&ctx, 0.7, vec![]), Some(Detail(1))));
    }

    #[test]
    fn scroll_focus_loss_and_leaving_view_discard_preview() {
        let ctx = setup();
        frame(&ctx, 0.1, click(SHOT));
        let scroll = Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., 1.),
            modifiers: Modifiers::NONE,
        };
        assert!(frame(&ctx, 0.2, vec![scroll]).is_none());
        assert!(frame(&ctx, 0.6, vec![]).is_none());
        frame(&ctx, 1., click(SHOT));
        assert!(frame(&ctx, 1.1, vec![Event::WindowFocused(false)]).is_none());
        assert!(frame(&ctx, 1.6, vec![]).is_none());
        frame(&ctx, 2., click(SHOT));
        let _ = ctx.run(RawInput::default(), |_| {});
        assert!(frame(&ctx, 2.6, vec![]).is_none());
    }

    #[test]
    fn scaled_paper_and_peg_block_rope_drags_in_screen_coordinates() {
        let r = rect(10., 60., 180., 160.);
        let scale = emath::TSTransform::new(vec2(100., 105.), 0.6);
        let face = Paper::new(r, 0.).transformed(scale);
        assert!(face.covers(scale * r.center()));
        assert!(face.covers(scale * (r.center_top() - vec2(17., 43.))));
        assert!(!face.covers(scale * (r.center_top() - vec2(22., 43.))));
    }

    #[test]
    fn scaled_sublayer_hover_reveals_edit_and_pins_only_the_image_body() {
        let ctx = Context::default();
        motion::set_enabled(&ctx, false);
        let art = test_art(&ctx);
        let r = rect(10., 60., 180., 160.);
        let scale = emath::TSTransform::new(vec2(280., 110.), 0.72);
        let item = &Library::default().items[0];
        let tile = tile(item, &art, r);
        let paint = |events| {
            let mut op = None;
            let _ = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        let layer = LayerId::new(ui.layer_id().order, Id::new("scaled"));
                        ctx.set_sublayer(ui.layer_id(), layer);
                        ctx.set_transform_layer(layer, scale);
                        let ui = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(r));
                        op = tile.hang(&ui, &mut vec![]);
                    });
                },
            );
            op
        };
        let edit = scale * (r.right_top() + vec2(-49., 34.));
        let body = scale * r.center();
        paint(vec![]);
        paint(vec![Event::PointerMoved(edit)]);
        assert!(
            matches!(paint(click(edit)), Some(Mark(1, Some(source))) if source == scale * image_box(r))
        );
        assert!(paint(click(body)).is_none());
        assert!(matches!(paint(click(body)), Some(Pin(1))));
    }
}
