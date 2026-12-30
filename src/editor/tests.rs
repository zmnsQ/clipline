use super::*;
use egui::{Event, Modifiers, PointerButton, RawInput};
use image::Rgba;

const FONT: &[u8] = include_bytes!("../../assets/clipline-sc.otf");

fn source() -> RgbaImage {
    RgbaImage::from_fn(680, 420, |x, y| Rgba([x as u8, y as u8, 180, 255]))
}

fn mark(tool: Tool) -> Mark {
    Mark {
        tool,
        color: COLORS[0],
        weight: if tool == Text { 30. } else { 5. },
        points: vec![pos2(40., 25.), pos2(395., 194.)],
        text: "试一下编辑图片".into(),
    }
}

#[test]
fn all_operations_can_be_undone_and_replayed_exactly() {
    let mut editor = Editor::new(source(), FONT);
    for (tool, ..) in TOOLS {
        let before = editor.image.clone();
        editor.push(Some(mark(tool)));
        let after = editor.image.clone();
        assert!(before != after);
        editor.travel(false);
        assert!(editor.image == before);
        editor.travel(true);
        assert!(editor.image == after);
    }
    assert_eq!(editor.image.dimensions(), (355, 169));
    editor.dispatch(Request::Reset, 1.);
    assert!(editor.image == source());
    editor.travel(false);
    assert_eq!(editor.image.dimensions(), (355, 169));
    editor.push(Some(mark(Text)));
    assert!(!editor.layers.redo());
}

#[test]
fn draw_on_transparency_and_crop_at_edges() {
    let mut editor = Editor::new(RgbaImage::new(10, 10), FONT);
    let mut dot = mark(Pen);
    dot.points = vec![pos2(2., 2.)];
    editor.push(Some(dot));
    assert!(editor.image.get_pixel(1, 1)[3] > 0);
    assert_eq!(editor.image.get_pixel(9, 9)[3], 0);
    let mut crop = mark(Crop);
    crop.points = vec![pos2(10., 10.), pos2(9., 9.)];
    editor.push(Some(crop));
    assert_eq!(editor.image.dimensions(), (1, 1));
}

fn frame(ctx: &Context, editor: &mut Editor, events: Vec<Event>) -> Option<Action> {
    let mut output = None;
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 760.))),
        events,
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| output = editor.show(ctx));
    output
}

fn drag(ctx: &Context, editor: &mut Editor, a: Pos2, b: Pos2) -> Option<Action> {
    let press = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(ctx, editor, vec![Event::PointerMoved(a)]);
    frame(ctx, editor, vec![press(a, true)]);
    frame(ctx, editor, vec![Event::PointerMoved(b)]);
    frame(ctx, editor, vec![press(b, false)])
}

#[test]
fn real_pointer_edits_text_and_export() {
    let ctx = Context::default();
    let mut editor = Editor::new(source(), FONT);
    frame(&ctx, &mut editor, vec![]);
    let start = pos2(315., 224.);
    let end = pos2(522., 292.);
    drag(&ctx, &mut editor, start, end);
    assert_eq!(editor.layers.cursor, 1);
    let type_button = pos2(372., 667.);
    drag(&ctx, &mut editor, type_button, type_button);
    assert!(editor.tool == Text);
    drag(&ctx, &mut editor, start, start);
    frame(&ctx, &mut editor, vec![Event::Text("晾剪".into())]);
    assert_eq!(editor.layers.draft.as_ref().unwrap().text, "晾剪");
    let save = pos2(
        if cfg!(target_os = "macos") {
            936.
        } else {
            804.
        },
        32.,
    );
    let Some(Action::Save(image)) = drag(&ctx, &mut editor, save, save) else {
        panic!("missing save action")
    };
    assert_eq!(editor.layers.cursor, 2);
    assert!(image == editor.image);
    let crop_button = pos2(456., 667.);
    drag(&ctx, &mut editor, crop_button, crop_button);
    assert!(editor.tool == Crop);
    drag(&ctx, &mut editor, start, end);
    let apply = pos2(759., 667.);
    drag(&ctx, &mut editor, apply, apply);
    assert_eq!(editor.image.dimensions(), (207, 68));
}

#[test]
fn animated_zoom_uses_the_displayed_scale_while_drawing() {
    let ctx = Context::default();
    let mut transitions = Transitions::default();
    let mut sample = |time, zoom, tool, drawing| {
        let mut result = None;
        let _ = ctx.run(
            RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ctx| result = Some(transitions.frame(ctx, zoom, tool, drawing)),
        );
        result.unwrap()
    };
    let start = sample(0., 1., 0., false);
    assert!(start.scale < 1.);
    let settled = sample(0.3, 1., 0., false);
    assert_eq!(settled.scale, 1.);
    sample(0.4, 1.25, 3., false);
    let moving = sample(0.47, 1.25, 3., false);
    assert!((1. ..1.25).contains(&moving.scale));
    assert!((0. ..3.).contains(&moving.tool_index));
    let held = sample(1., 1.25, 3., true);
    assert_eq!(held.scale, moving.scale);
    assert_eq!(held.tool_index, 3.);
    let released = sample(1.3, 1.25, 3., false);
    assert_eq!(released.scale, 1.25);
    crate::motion::set_enabled(&ctx, false);
    let reduced = sample(1.31, 2., 5., false);
    assert_eq!(reduced.scale, 2.);
    assert_eq!(reduced.tool_index, 5.);
}

#[test]
fn editor_stops_requesting_frames_after_transitions() {
    let ctx = Context::default();
    let mut editor = Editor::new(source(), FONT);
    let mut delay = std::time::Duration::ZERO;
    for i in 0..40 {
        let output = ctx.run(
            RawInput {
                time: Some(i as f64 / 60.),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 760.))),
                ..Default::default()
            },
            |ctx| {
                editor.show(ctx);
            },
        );
        delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    }
    assert_eq!(delay, std::time::Duration::MAX);
}

#[test]
fn dismissing_the_discard_prompt_preserves_the_annotation() {
    let ctx = Context::default();
    let mut editor = Editor::new(source(), FONT);
    editor.push(Some(mark(Arrow)));
    let before = editor.image.clone();
    editor.dispatch(Request::Close, 1.);
    for _ in 0..15 {
        frame(&ctx, &mut editor, vec![]);
    }
    let stay = pos2(592., 422.);
    assert!(drag(&ctx, &mut editor, stay, stay).is_none());
    assert!(!editor.confirm);
    assert!(editor.image == before);
    editor.dispatch(Request::Close, 1.);
    for _ in 0..15 {
        frame(&ctx, &mut editor, vec![]);
    }
    let close = pos2(472., 422.);
    assert!(matches!(
        drag(&ctx, &mut editor, close, close),
        Some(Action::Close)
    ));
}

#[test]
fn photo_opens_from_its_card_and_releases_the_transfer_after_save() {
    let ctx = Context::default();
    let mut editor = Editor::new(source(), FONT);
    let card = Rect::from_min_size(pos2(80., 210.), vec2(170., 105.));
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000., 760.));
    let input = |t| RawInput {
        time: Some(t),
        screen_rect: Some(screen),
        ..Default::default()
    };
    let _ = ctx.run(input(0.), |ctx| {
        ctx.layer_painter(egui::LayerId::background())
            .rect_filled(card, 0, Color::WHITE);
        editor.open_from_card(ctx, card);
    });
    let _ = ctx.run(input(0.1), |ctx| {
        editor.show(ctx);
    });
    assert_eq!(editor.last_rect, card);
    let _ = ctx.run(input(0.2), |ctx| {
        editor.show(ctx);
    });
    assert!((card.width()..680.).contains(&editor.last_rect.width()));
    let _ = ctx.run(input(0.5), |ctx| {
        editor.show(ctx);
    });
    assert_eq!(editor.last_rect.size(), vec2(680., 420.));
    assert!(editor.opening.is_none());
    let mut flight = editor.saved(42).unwrap();
    drop(editor);
    for (time, active) in [(0.6, true), (0.72, true), (1., false)] {
        let _ = ctx.run(input(time), |ctx| {
            flight.target = Some(card);
            assert_eq!(flight.paint(ctx), active);
        });
    }
    crate::motion::set_enabled(&ctx, false);
    let _ = ctx.run(input(1.2), |ctx| {
        let mut ed = Editor::new(source(), FONT);
        ed.open_from_card(ctx, card);
        assert!(ed.opening.is_none());
        ed.show(ctx);
        assert_eq!(ed.last_rect.size(), vec2(680., 420.));
    });
}

#[test]
fn desktop_annotation_and_discard_stay_in_one_transparent_surface() {
    let ctx = Context::default();
    crate::motion::set_enabled(&ctx, false);
    // Reuse the same egui area as a larger sheet is replaced by a compact
    // one on the far right and then reopened on the left.
    for bounds in [
        Rect::from_min_size(pos2(135., 222.), vec2(754., 532.)),
        Rect::from_min_size(pos2(874., 303.), vec2(550., 400.)),
        Rect::from_min_size(pos2(16., 18.), vec2(570., 415.)),
    ] {
        check_desktop_sheet(&ctx, bounds);
    }
}

fn check_desktop_sheet(ctx: &Context, bounds: Rect) {
    let mut editor = Editor::new(source(), FONT);
    let frame = |editor: &mut Editor, events| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
            events,
            ..Default::default()
        };
        let mut action = None;
        let output = ctx.run(input, |ctx| {
            action = editor.show_desktop(ctx, bounds);
            assert!(!ctx.input(|i| i.key_pressed(Key::Escape)));
        });
        assert_eq!(output.viewport_output.len(), 1);
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .is_empty()
        );
        for item in output.shapes {
            let ink = item.shape.visual_bounding_rect().intersect(item.clip_rect);
            assert!(
                !ink.is_positive() || bounds.expand(20.).contains_rect(ink),
                "{ink:?}"
            );
        }
        action
    };
    let click = |editor: &mut Editor, pos| {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(editor, vec![Event::PointerMoved(pos)]);
        frame(editor, vec![button(true)]);
        frame(editor, vec![button(false)])
    };
    frame(&mut editor, vec![Event::PointerGone]);
    frame(&mut editor, vec![]);
    assert!(bounds.contains_rect(editor.last_rect));
    let icon = |name: &str| egui::Id::new(("editor", name));
    let action = |name: &str| egui::Id::new(("editor-action", name));
    let swatch = |i: usize| egui::Id::new(("editor-color", i));
    let weight = |i: usize| egui::Id::new(("editor-weight", i));
    let hit = |id| ctx.read_response(id).unwrap().rect;
    let mut buttons: Vec<Rect> = vec![];
    let mut check = |id| {
        let rect = hit(id);
        assert!(bounds.contains_rect(rect));
        assert!(!buttons.iter().any(|other| other.intersects(rect)));
        buttons.push(rect);
    };
    check(icon("x"));
    for name in ["保存", "复制", "导出"] {
        check(action(name));
    }
    for (_, name, ..) in TOOLS {
        check(icon(name));
    }
    for i in 0..COLORS.len() {
        check(swatch(i));
    }
    for i in 0..3 {
        check(weight(i));
    }
    click(&mut editor, hit(swatch(COLORS.len() - 1)).center());
    click(&mut editor, hit(weight(2)).center());
    assert_eq!(editor.color, Color::WHITE);
    assert_eq!(editor.width, 2);
    click(&mut editor, hit(icon("crop")).center());
    frame(&mut editor, vec![]);
    let apply = hit(action("裁剪"));
    let cancel = hit(action("取消"));
    assert!(bounds.contains_rect(apply.union(cancel)));
    assert!(!apply.intersects(cancel));
    click(&mut editor, cancel.center());
    assert!(editor.tool == Pen);
    let mid = editor.last_rect.center();
    click(&mut editor, mid);
    assert_eq!(editor.layers.cursor, 1);
    let escape = Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    assert!(frame(&mut editor, vec![escape]).is_none());
    assert!(editor.confirm);
    frame(&mut editor, vec![]);
    click(&mut editor, bounds.center() + vec2(92., 42.));
    assert!(!editor.confirm);
    let save = bounds.right_top() + vec2(-64., 32.);
    let Some(Action::Save(image)) = click(&mut editor, save) else {
        panic!("desktop save button missed")
    };
    assert!(image != source());
    assert_eq!(image.dimensions(), (680, 420));
}

fn keypress(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn batched_pointer_events_hit_at_press_and_stop_at_release() {
    let ctx = Context::default();
    crate::motion::set_enabled(&ctx, false);
    let mut editor = Editor::new(source(), FONT);
    frame(&ctx, &mut editor, vec![]);
    let origin = editor.last_rect.min;
    let a = origin + vec2(64., 80.);
    let b = a + vec2(160., 120.);
    let d = vec2(48., 96.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let hover = Event::PointerMoved(pos2(3., 12.));
    for tool in [Arrow, Ellipse] {
        editor.dispatch(Request::Reset, 1.);
        editor.dispatch(Request::Select(tool), 1.);
        frame(
            &ctx,
            &mut editor,
            vec![
                button(a, true),
                Event::PointerMoved(a.lerp(b, 0.6)),
                button(b, false),
                hover.clone(),
            ],
        );
        assert_eq!(
            editor.layers.marks[0].points,
            [pos2(64., 80.), pos2(224., 200.)]
        );
        let pickup = if tool == Arrow {
            a.lerp(b, 0.5)
        } else {
            a + vec2(80., 120.)
        };
        // The frame ends with the mouse already well clear of the line.
        frame(
            &ctx,
            &mut editor,
            vec![
                button(pickup, true),
                Event::PointerMoved(pickup + d * 0.3),
                Event::PointerMoved(pickup + d * 0.7),
            ],
        );
        frame(
            &ctx,
            &mut editor,
            vec![button(pickup + d, false), hover.clone()],
        );
        assert_eq!(editor.layers.marks.len(), 1);
        assert_eq!(editor.layers.marks[0].points[0], pos2(64., 80.) + d);
        // The entire return drag can also arrive in one frame.
        frame(
            &ctx,
            &mut editor,
            vec![
                button(pickup + d, true),
                Event::PointerMoved(pickup),
                button(pickup, false),
                hover.clone(),
            ],
        );
        assert_eq!(editor.layers.marks.len(), 1);
        assert_eq!(editor.layers.marks[0].points[0], pos2(64., 80.));
    }
    editor.dispatch(Request::Select(Text), 1.);
    frame(
        &ctx,
        &mut editor,
        vec![button(a, true), button(a, false), hover],
    );
    assert_eq!(
        editor.layers.draft.as_ref().unwrap().points[0],
        pos2(64., 80.)
    );
}

#[test]
fn pointer_move_restyle_delete_and_undo_are_one_change_per_gesture() {
    let ctx = Context::default();
    crate::motion::set_enabled(&ctx, false);
    let mut editor = Editor::new(source(), FONT);
    frame(&ctx, &mut editor, vec![]);
    let origin = editor.last_rect.min;
    let a = origin + vec2(71., 80.);
    let b = a + vec2(181., 113.);
    editor.dispatch(Request::Select(Rectangle), 1.);
    drag(&ctx, &mut editor, a, b);
    let first = editor.image.clone();
    let d = vec2(230., 101.);
    let center = a.lerp(b, 0.5);
    drag(&ctx, &mut editor, center, center + d);
    assert_eq!(editor.layers.cursor, 2);
    assert_eq!(editor.layers.marks.len(), 1);
    assert_eq!(editor.layers.selected, Some(0));
    assert_eq!(editor.layers.marks[0].points[0], (a + d - origin).to_pos2());
    assert_eq!(editor.image.get_pixel(71, 80), source().get_pixel(71, 80));
    let after = editor.image.clone();
    editor.travel(false);
    assert_eq!(editor.image, first);
    editor.travel(true);
    assert_eq!(editor.image, after);
    drag(&ctx, &mut editor, center + d, center + d);
    for id in [
        egui::Id::new(("editor-color", 4usize)),
        egui::Id::new(("editor-weight", 2usize)),
    ] {
        let pos = ctx.read_response(id).unwrap().rect.center();
        drag(&ctx, &mut editor, pos, pos);
    }
    assert_eq!(editor.layers.marks[0].color, COLORS[4]);
    assert_eq!(editor.layers.marks[0].weight, 7.);
    assert_eq!(editor.layers.cursor, 4);
    let changed = editor.image.clone();
    frame(&ctx, &mut editor, vec![keypress(Key::Delete)]);
    assert_eq!(editor.image, source());
    editor.travel(false);
    assert_eq!(editor.image, changed);
    editor.travel(true);
    assert_eq!(editor.image, source());
}

#[test]
fn typing_and_double_clicking_use_the_same_anchor_and_restore_the_original() {
    let ctx = Context::default();
    crate::motion::set_enabled(&ctx, false);
    let mut editor = Editor::new(source(), FONT);
    frame(&ctx, &mut editor, vec![]);
    editor.dispatch(Request::Select(Text), 1.);
    let at = editor.last_rect.min + vec2(199., 130.);
    drag(&ctx, &mut editor, at, at);
    frame(&ctx, &mut editor, vec![Event::Text("晾剪 文字".into())]);
    assert!(editor.layers.field.unwrap().min.distance(at) < 1.);
    frame(&ctx, &mut editor, vec![keypress(Key::Enter)]);
    let before = editor.image.clone();
    assert_eq!(editor.layers.marks[0].points[0], pos2(199., 130.));
    for _ in 0..28 {
        frame(&ctx, &mut editor, vec![]);
    }
    let edit = at + vec2(27., 10.);
    drag(&ctx, &mut editor, edit, edit);
    drag(&ctx, &mut editor, edit, edit);
    assert!(editor.layers.typing());
    assert_eq!(editor.image, source());
    assert_eq!(editor.layers.draft.as_ref().unwrap().text, "晾剪 文字");
    frame(&ctx, &mut editor, vec![Event::Text("修改".into())]);
    frame(&ctx, &mut editor, vec![keypress(Key::Enter)]);
    assert_eq!(editor.layers.marks.len(), 1);
    assert_eq!(editor.layers.cursor, 2);
    assert_eq!(editor.layers.marks[0].points[0], pos2(199., 130.));
    assert!(editor.layers.marks[0].text.contains("修改"));
    let mut expected = source();
    raster::apply(&mut expected, &editor.layers.marks[0], FONT);
    assert_eq!(editor.image, expected);
    editor.travel(false);
    assert_eq!(editor.image, before);
}

#[test]
fn crop_preserves_editable_geometry_and_clips_uncovered_objects() {
    let mut editor = Editor::new(source(), FONT);
    editor.push(Some(mark(Mosaic)));
    let mut arrow = mark(Arrow);
    arrow.points = vec![pos2(540., 280.), pos2(600., 355.)];
    editor.push(Some(arrow));
    let before = editor.image.clone();
    let mut crop = mark(Crop);
    crop.points = vec![pos2(90., 62.), pos2(320., 258.)];
    editor.push(Some(crop));
    assert_eq!(editor.image.dimensions(), (230, 196));
    assert_eq!(editor.layers.marks[0].points[0], pos2(-50., -37.));
    editor.layers.selected = Some(0);
    editor.dispatch(Request::Delete, 1.);
    assert_eq!(
        editor.image,
        image::imageops::crop_imm(&source(), 90, 62, 230, 196).to_image()
    );
    editor.travel(false);
    editor.travel(false);
    assert_eq!(editor.image, before);
}
