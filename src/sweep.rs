//! One undo batch shared by the desktop and library views.
mod broom;

use super::*;
use egui::{Pos2, Rect, Ui, ViewportId};

const GRACE: f64 = 10.;

#[derive(Default)]
pub(super) struct Sweep {
    deadline: Option<f64>,
    pub scroll: f32,
    pub board_hit: Option<Rect>,
    pub desktop_hit: Option<Rect>,
}

pub(super) fn anchor_x(width: f32, scale: f32) -> f32 {
    width - 32. * scale.clamp(0.84, 1.12)
}

pub(super) fn end_margin(scale: f32) -> f32 {
    52. * scale.clamp(0.84, 1.12) + 7.
}

impl App {
    // Run on the root viewport even when the rope is folded or the user
    // changes view. Painting the countdown itself is not the commit trigger.
    pub(super) fn tick_sweep(&mut self, ctx: &Context) {
        if let Some(deadline) = self.sweep.deadline {
            if self.clock >= deadline {
                self.finish_sweep();
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(deadline - self.clock));
            }
        }
    }

    pub(super) fn finish_sweep(&mut self) -> bool {
        self.sweep.deadline = None;
        if let Err(e) = self.store.finish_sweep() {
            if self.store.swept() > 0 {
                // The durable index still contains the old records. Show
                // them again rather than accidentally committing a later edit.
                let _ = self.store.undo_sweep();
                self.error(format!("清空未能保存，{e}"));
            } else {
                self.error(format!("部分本地缓存将在下次启动时清理，{e}"));
            }
            return false;
        }
        true
    }

    pub(super) fn sweep_control(
        &mut self,
        ui: &Ui,
        anchor: Pos2,
        scale: f32,
        enabled: bool,
    ) -> Option<Rect> {
        let undo = self.sweep.deadline.map(|t| (t - self.clock) as f32);
        let count = self.store.data.items.len().saturating_sub(
            self.store
                .data
                .stickies
                .values()
                .filter(|note| note.desktop)
                .count(),
        );
        if count == 0 && undo.is_none() {
            return None;
        }
        let enabled = enabled
            && !self.busy_for_sweep()
            && !self.outgoing.active()
            && !egui::Popup::is_any_open(ui.ctx())
            && undo.is_none_or(|seconds| seconds <= GRACE as f32 - 0.48);
        let (clicked, hit) = broom::show(ui, anchor, scale, count, undo, enabled);
        if clicked {
            self.tools.card = Some((0, hit));
            if undo.is_some() {
                let result = self.store.undo_sweep();
                if self.store.swept() == 0 {
                    self.sweep.deadline = None;
                }
                if let Err(e) = result {
                    self.error(format!("恢复卡片时出错，{e}"));
                }
            } else {
                match self.store.sweep() {
                    Ok(0) => return None,
                    Ok(_) => {
                        self.sweep.deadline = Some(self.clock + GRACE);
                        if motion::enabled(ui.ctx()) {
                            self.stage.sweep(self.clock, self.sweep.scroll);
                            self.desk.start_sweep(self.clock);
                        }
                    }
                    Err(e) => {
                        self.error(format!("清空失败，{e}"));
                        return Some(hit);
                    }
                }
            }
            self.reset();
            self.clear_selection_after_sweep();
            ui.ctx().request_repaint();
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        Some(hit)
    }
}
