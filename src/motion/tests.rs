use super::*;
use egui::{RawInput, ViewportId, pos2};

fn card(id: u64, index: usize) -> Slot {
    Slot {
        key: Key::Card(id, index / 2),
        rect: Rect::from_min_size(
            pos2(
                40. + 300. * (index % 2) as f32,
                30. + 260. * (index / 2) as f32,
            ),
            vec2(240., 210.),
        ),
        index,
    }
}

#[derive(Default)]
struct Board {
    ctx: Context,
    stage: Stage,
    repaint: bool,
}

impl Board {
    fn frame(&mut self, time: f64, order: &[u64], visible: &[Slot]) -> Vec<Visual> {
        let mut result = Vec::new();
        let output = self.ctx.run(
            RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ctx| {
                result = self
                    .stage
                    .arrange(ctx, order, false, vec2(850., 600.), visible, 120.);
            },
        );
        self.repaint = output.viewport_output[&ViewportId::ROOT]
            .repaint_delay
            .is_zero();
        result
    }
}

fn assert_rest(visual: &Visual) {
    let pose = visual.pose;
    assert!(!visual.leaving);
    assert_eq!(pose.rect, visual.slot.rect);
    assert_eq!(pose.opacity, 1.);
    assert_eq!(pose.peg_lift, 0.);
    assert_eq!(pose.angle, visual.slot.resting().angle);
}

#[test]
fn attachment_settles_and_stops_repainting() {
    let mut board = Board::default();
    let rope = Slot {
        key: Key::Rope(0),
        ..card(0, 0)
    };
    let slots = [card(1, 0), rope];
    let start = board.frame(0., &[1], &slots);
    assert_eq!(start[0].slot.key, rope.key);
    assert_eq!(start[1].pose.opacity, 0.);
    assert!(start[1].pose.peg_lift > 0.);
    let first = board.frame(0.15, &[1], &slots);
    assert!(first[1].pose.opacity > 0. && first[1].pose.opacity < 1.);
    board.frame(0.30, &[1], &slots);
    assert!(board.repaint);
    // egui carries one outstanding repaint into the next frame.
    board.frame(1., &[1], &slots);
    let settled = board.frame(1.1, &[1], &slots);
    settled.iter().for_each(assert_rest);
    assert!(!board.repaint);
}

#[test]
fn reversing_a_sort_starts_from_the_current_position_on_the_rope() {
    let mut board = Board::default();
    let original = [card(1, 0), card(2, 1)];
    let reversed = [card(2, 0), card(1, 1)];
    board.frame(0., &[1, 2], &original);
    board.frame(1., &[2, 1], &reversed);
    let moving = board.frame(1.14, &[2, 1], &reversed)[1].pose;
    assert!(moving.rect.left() > original[0].rect.left());
    assert!(moving.rect.left() < reversed[1].rect.left());
    assert!(moving.rect.top() > original[0].rect.top());
    // Re-target at exactly the same clock tick to detect even a one-frame jump.
    let turned = board.frame(1.14, &[1, 2], &original)[0].pose;
    assert_eq!(turned.rect, moving.rect);
    assert_eq!(turned.angle, moving.angle);
    assert_eq!(turned.peg_angle, moving.peg_angle);
    let returning = board.frame(1.3, &[1, 2], &original);
    assert!(returning[0].pose.rect.left() < moving.rect.left());
    board
        .frame(2., &[1, 2], &original)
        .iter()
        .for_each(assert_rest);
}

#[test]
fn reversing_a_filter_reuses_the_departing_card_without_duplicates() {
    let mut board = Board::default();
    let slot = [card(7, 0)];
    board.frame(0., &[7], &slot);
    board.frame(1., &[], &[]);
    let exiting = board.frame(1.07, &[], &[])[0];
    assert!(exiting.leaving);
    assert!(exiting.pose.opacity > 0. && exiting.pose.opacity < 1.);
    let restored = board.frame(1.07, &[7], &slot);
    assert_eq!(restored.len(), 1);
    assert!(!restored[0].leaving);
    assert_eq!(restored[0].pose.opacity, exiting.pose.opacity);
    assert_eq!(restored[0].pose.rect, exiting.pose.rect);
    assert_rest(&board.frame(2., &[7], &slot)[0]);
    board.frame(3., &[], &[]);
    assert!(board.frame(4., &[], &[]).is_empty());
}

#[test]
fn scrolling_does_not_replay_entrances_or_leave_offscreen_cards() {
    let mut board = Board::default();
    let order = [1, 2, 3];
    board.frame(0., &order, &[card(1, 0), card(2, 1)]);
    board.frame(1., &order, &[card(1, 0), card(2, 1)]);
    let next_row = board.frame(1.1, &order, &[card(3, 2)]);
    assert_eq!(next_row.len(), 1);
    assert_rest(&next_row[0]);
    assert!(!board.repaint);
    assert!(board.frame(1.2, &order, &[]).is_empty());
    assert_rest(&board.frame(1.3, &order, &[card(1, 0)])[0]);
    assert!(!board.repaint);
}

#[test]
fn resize_and_reduced_motion_finish_active_transitions() {
    let mut board = Board::default();
    board.frame(0., &[1, 2], &[card(1, 0), card(2, 1)]);
    board.frame(0.2, &[2], &[card(2, 0)]);
    let resized = Slot {
        rect: Rect::from_min_size(pos2(60., 50.), vec2(280., 245.)),
        ..card(2, 0)
    };
    let _ = board.ctx.run(
        RawInput {
            time: Some(0.23),
            ..Default::default()
        },
        |ctx| {
            let result = board
                .stage
                .arrange(ctx, &[2], false, vec2(1050., 720.), &[resized], 130.);
            assert_eq!(result.len(), 1);
            assert_rest(&result[0]);
        },
    );

    set_enabled(&board.ctx, false);
    let instant = board.frame(1., &[1, 2], &[card(1, 0), card(2, 1)]);
    instant.iter().for_each(assert_rest);
    let filtered = board.frame(1.1, &[2], &[card(2, 0)]);
    assert_eq!(filtered.len(), 1);
    assert_rest(&filtered[0]);
    set_enabled(&board.ctx, true);
    assert_rest(&board.frame(1.2, &[2], &[card(2, 0)])[0]);
}

#[test]
fn glide_can_reverse_without_snapping() {
    let ctx = Context::default();
    let sample = |time, target| {
        let mut value = 0.;
        let _ = ctx.run(
            RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ctx| {
                value = glide(ctx, Id::new("switch"), target, 1.);
            },
        );
        value
    };
    assert_eq!(sample(0., 0.), 0.);
    assert_eq!(sample(1., 100.), 0.);
    assert_eq!(sample(1.5, 100.), 50.);
    assert_eq!(sample(1.5, 0.), 50.);
    assert_eq!(sample(2., 0.), 25.);
    assert_eq!(sample(2.5, 0.), 0.);
    set_enabled(&ctx, false);
    assert_eq!(sample(3., 100.), 100.);
}

#[test]
fn sweeping_releases_from_the_right_and_undo_attaches_again() {
    let mut board = Board::default();
    let cards = [card(1, 0), card(2, 1)];
    board.frame(0., &[1, 2], &cards);
    board.frame(1., &[1, 2], &cards);
    board.stage.sweep(1., 18.);
    let released = board.frame(1.02, &[], &[]);
    assert!(released.iter().all(|v| v.leaving));
    assert_eq!(released[0].pose.peg_lift, 0.);
    assert_eq!(released[0].pose.rect.top(), cards[0].rect.top() - 18.);
    assert!(released[1].pose.peg_lift > 0.);
    assert!(board.frame(1.5, &[], &[]).is_empty());
    board.frame(1.55, &[], &[]);
    assert!(!board.repaint);
    let back = board.frame(1.6, &[1, 2], &cards);
    assert!(back.iter().all(|v| !v.leaving && v.pose.opacity < 1.));
    assert!(
        board
            .frame(2.3, &[1, 2], &cards)
            .iter()
            .all(|v| v.pose.opacity == 1.)
    );
}
