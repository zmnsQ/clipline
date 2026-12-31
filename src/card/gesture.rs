//! A widget receives only one click response even when a slow redraw collects
//! two releases. egui's click count is global to the viewport, not the card.
use super::*;

#[derive(Clone, Copy)]
struct Pending {
    body: Id,
    pass: u64,
    pos: Pos2,
    deadline: f64,
}

/// A first click selects immediately. Remember its location for double
/// clicks on this same card, without a timer that could open a later popup.
pub(super) fn resolve(res: &Response, item: &Item, action: Option<Operation>) -> Option<Operation> {
    let ctx = &res.ctx;
    let key = Id::new(("card-click", ctx.viewport_id()));
    let pending = ctx
        .data(|d| d.get_temp::<Pending>(key))
        .filter(|p| p.body == res.id);
    let click = res.clicked_by(PointerButton::Primary);
    let immediate = action.or_else(|| {
        if res.secondary_clicked() {
            Some(Operation::Menu(item.id))
        } else if res.clicked() && !click {
            Some(Operation::Detail(item.id))
        } else {
            None
        }
    });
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
    // A view that was closed, paged, filtered or scrolled away breaks the pair.
    let pending =
        pending.filter(|p| p.pass + 1 == pass && now <= p.deadline && visible.contains(p.pos));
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
            .or_else(|| pending.map(|p| p.pos))
            .filter(|p| visible.contains(*p));
        if previous.is_some_and(|p| p.distance(pos) <= tolerance) {
            return Some(
                if item.kind.image() || matches!(item.kind, Kind::Sticky | Kind::Link) {
                    Operation::Pin(item.id)
                } else if item.kind == Kind::Text {
                    Operation::EditText(item.id)
                } else {
                    Operation::Detail(item.id)
                },
            );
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

    ctx.data_mut(|d| d.insert_temp(key, next));
    click.then_some(Operation::Select(item.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Library;
    use Operation::*;

    const SHOT: Pos2 = pos2(25., 44.);
    const TEXT: Pos2 = pos2(25., 124.);
    const IMAGE: Pos2 = pos2(25., 284.);
    const STICKY: Pos2 = pos2(25., 364.);

    fn test_items() -> Vec<Item> {
        let mut library = Library::default();
        for kind in [
            Kind::Shot,
            Kind::Text,
            Kind::Link,
            Kind::Image,
            Kind::Sticky,
            Kind::File,
        ] {
            library.push(kind, String::new(), "test".into(), 0);
        }
        library.items.reverse();
        library.items
    }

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
            sticky: None,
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

    fn secondary(pos: Pos2) -> Vec<Event> {
        [true, false]
            .map(|pressed| Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            })
            .to_vec()
    }

    #[test]
    fn every_kind_uses_the_same_menu_and_reserves_double_click_for_its_own_action() {
        for (i, item) in test_items().iter().enumerate() {
            let ctx = setup();
            let body = pos2(25., SHOT.y + i as f32 * 80.);
            let dots = pos2(630., body.y);
            let id = item.id;
            for events in [secondary(body), click(dots), secondary(dots)] {
                assert!(matches!(frame(&ctx, 0.1, events), Some(Menu(key)) if key == id));
            }
            assert!(matches!(frame(&ctx, 0.4, click(body)), Some(Select(key)) if key == id));
            assert!(frame(&ctx, 0.9, vec![]).is_none());
            let pair = [click(body), click(body)].concat();
            let result = frame(&ctx, 1., pair);
            if matches!(
                item.kind,
                Kind::Image | Kind::Shot | Kind::Sticky | Kind::Link
            ) {
                assert!(matches!(result, Some(Pin(key)) if key == id));
            } else if item.kind == Kind::Text {
                assert!(matches!(result, Some(EditText(key)) if key == id));
            } else {
                assert!(matches!(result, Some(Detail(key)) if key == id));
            }
        }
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
                for (idx, item) in test_items().iter().enumerate() {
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
        crate::art::init(&ctx);
        frame(&ctx, 0., vec![]);
        ctx
    }

    #[test]
    fn sticky_click_only_selects_and_double_click_moves_to_desktop() {
        let ctx = setup();
        assert!(matches!(frame(&ctx, 0.1, click(STICKY)), Some(Select(5))));
        assert!(frame(&ctx, 0.6, vec![]).is_none());
        assert!(matches!(frame(&ctx, 1.0, click(STICKY)), Some(Select(5))));
        assert!(matches!(frame(&ctx, 1.1, click(STICKY)), Some(Pin(5))));
        assert!(frame(&ctx, 1.7, vec![]).is_none());
        assert!(matches!(frame(&ctx, 2.0, click(STICKY)), Some(Select(5))));
        assert!(matches!(
            frame(&ctx, 2.1, click(pos2(592., 364.))),
            Some(Copy(5, _))
        ));
        assert!(frame(&ctx, 2.7, vec![]).is_none());
    }

    #[test]
    fn hanging_sticky_check_consumes_the_click_before_pin_or_preview() {
        let ctx = Context::default();
        crate::art::init(&ctx);
        motion::set_enabled(&ctx, false);
        let art = test_art(&ctx);
        let r = rect(35., 70., 194., 180.);
        let entry = &test_items()[4];
        let data = StickyData {
            tasks: vec![crate::history::Task {
                done: false,
                text: "带相机".into(),
            }],
            images: vec![10, 11],
            ..Default::default()
        };
        let mut card = tile(entry, &art, r);
        card.sticky = Some(&data);
        let paint = |time, events| {
            let mut op = None;
            let _ = ctx.run(
                RawInput {
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        op = card.hang(ui, &mut vec![]);
                    });
                },
            );
            op
        };
        paint(0., vec![]);
        let mark = r.min + vec2(24., 67.);
        assert!(matches!(paint(0.1, click(mark)), Some(Check(5, 0))));
        assert!(matches!(paint(0.25, secondary(mark)), Some(Menu(5))));
        assert!(paint(0.6, vec![]).is_none());
        assert!(matches!(paint(1., click(r.center())), Some(Select(5))));
        assert!(matches!(paint(1.1, click(r.center())), Some(Pin(5))));
        assert!(paint(1.7, vec![]).is_none());
    }

    #[test]
    fn attachment_click_cycles_the_sticky_thumbnails_in_one_texture_slot() {
        let temp = tempfile::tempdir().unwrap();
        let mut store = crate::history::Store::open(temp.path().into()).unwrap();
        let id = store.data.create_sticky();
        let pixels = image::RgbaImage::new(12, 18);
        let first = store.attach_sticky(id, &pixels).unwrap();
        let second = store.attach_sticky(id, &pixels).unwrap();
        let item = store.data.find(id).unwrap();
        let ctx = Context::default();
        let mut cache = None;
        let bounds = rect(10., 20., 414., 112.);
        let mut paint = |events| {
            let _ = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        assert!(sticky_preview(ui, bounds, item, &store, &mut cache).is_none());
                    });
                },
            );
            cache.as_ref().unwrap().0
        };
        assert_eq!(paint(vec![]), first);
        assert_eq!(paint(click(bounds.center())), second);
        assert_eq!(paint(vec![]), second);
        assert_eq!(paint(click(bounds.center())), first);
    }

    #[test]
    fn second_click_pins_and_consumes_preview_even_in_a_single_frame() {
        let ctx = setup();
        assert!(matches!(frame(&ctx, 0.1, click(SHOT)), Some(Select(1))));
        assert!(matches!(frame(&ctx, 0.2, click(SHOT)), Some(Pin(1))));
        assert!(frame(&ctx, 0.6, vec![]).is_none());
        let rapid = [click(IMAGE), click(IMAGE)].concat();
        assert!(matches!(frame(&ctx, 0.7, rapid), Some(Pin(4))));
        assert!(frame(&ctx, 1.2, vec![]).is_none());
    }

    #[test]
    fn changing_cards_only_selects_until_a_second_click_on_the_same_body() {
        let ctx = setup();
        assert!(matches!(frame(&ctx, 0.1, click(IMAGE)), Some(Select(4))));
        assert!(matches!(frame(&ctx, 0.2, click(SHOT)), Some(Select(1))));
        assert!(frame(&ctx, 0.42, vec![]).is_none());
        assert!(frame(&ctx, 0.55, vec![]).is_none());
        assert!(frame(&ctx, 0.8, vec![]).is_none());
        assert!(matches!(frame(&ctx, 1., click(SHOT)), Some(Select(1))));
        assert!(matches!(frame(&ctx, 1.1, click(TEXT)), Some(Select(2))));
        assert!(matches!(frame(&ctx, 1.2, click(TEXT)), Some(EditText(2))));
        assert!(frame(&ctx, 1.6, vec![]).is_none());
    }

    #[test]
    fn clicks_cannot_pair_across_desktop_and_window() {
        let ctx = setup();
        let desktop = ViewportId::from_hash_of("desk");
        assert!(matches!(frame(&ctx, 0.1, click(SHOT)), Some(Select(1))));
        frame_in(&ctx, desktop, 0.12, vec![]);
        assert!(matches!(
            frame_in(&ctx, desktop, 0.14, click(SHOT)),
            Some(Select(1))
        ));
        assert!(matches!(
            frame_in(&ctx, desktop, 0.18, click(SHOT)),
            Some(Pin(1))
        ));
        assert!(matches!(frame(&ctx, 0.2, click(SHOT)), Some(Pin(1))));
    }

    #[test]
    fn coalesced_clicks_on_distinct_cards_are_not_a_double_click() {
        let ctx = setup();
        assert!(matches!(
            frame(&ctx, 0.1, [click(SHOT), click(IMAGE)].concat()),
            Some(Select(4))
        ));
        assert!(frame(&ctx, 0.6, vec![]).is_none());
    }

    #[test]
    fn text_and_link_lift_from_both_list_and_hanging_cards_without_a_click() {
        for (id, row) in [(2, TEXT), (3, pos2(25., 204.))] {
            let ctx = setup();
            let end = row + vec2(80., 0.);
            frame(&ctx, 0.1, vec![button(row, true)]);
            assert!(
                matches!(frame(&ctx,0.2, vec![Event::PointerMoved(end)]), Some(Lift(i)) if i==id)
            );
            assert!(frame(&ctx, 0.3, vec![button(end, false)]).is_none());

            let ctx = Context::default();
            crate::art::init(&ctx);
            let art = test_art(&ctx);
            let mut item = test_items().remove(id as usize - 1);
            item.text = if id == 2 {
                "第一行\n第二行"
            } else {
                "https://example.org"
            }
            .into();
            let r = rect(30., 72., 244., 208.);
            let card = tile(&item, &art, r);
            let paint = |time, events| {
                let mut op = None;
                let _ = ctx.run(
                    RawInput {
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                            op = card.hang(ui, &mut vec![]);
                        });
                    },
                );
                op
            };
            let end = r.center() + vec2(84., 0.);
            paint(0., vec![]);
            paint(0.1, vec![button(r.center(), true)]);
            assert!(matches!(paint(0.2,vec![Event::PointerMoved(end)]),Some(Lift(i)) if i==id));
            assert!(paint(0.3, vec![button(end, false)]).is_none());
        }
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
            Some(Menu(1))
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
        assert!(matches!(frame(&ctx, 0.3, events), Some(Select(1))));
        assert!(frame(&ctx, 0.7, vec![]).is_none());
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
        let item = &test_items()[0];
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
        assert!(matches!(paint(secondary(body)), Some(Menu(1))));
        assert!(matches!(
            paint(click(scale * (r.right_bottom() - vec2(20., 23.)))),
            Some(Menu(1))
        ));
        assert!(matches!(paint(click(body)), Some(Select(1))));
        assert!(matches!(paint(click(body)), Some(Pin(1))));
    }
}
