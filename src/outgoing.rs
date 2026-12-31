//! The peg opens before the OS takes control. OLE runs a nested modal loop,
//! AppKit and Xdnd complete asynchronously. Both come back through Finish.
use crate::{
    App,
    history::{Drag, Export},
    motion,
    platform::drag,
};
use egui::ViewportId;
use egui::{Context, CursorIcon, Key, PointerButton};
use raw_window_handle::HasWindowHandle;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub struct Outgoing {
    source: drag::Source,
    current: Option<Session>,
    cleanup: f64,
    #[cfg(target_os = "macos")]
    release: bool,
}

struct Session {
    owner: ViewportId,
    paths: Option<Vec<PathBuf>>,
    id: u64,
    pull: f32,
    phase: Phase,
}
enum Phase {
    Lift(f64),
    // Only a file-backed session needs to keep an export alive.
    Native(Option<Export>, Receiver<bool>),
    Return(f64, f32),
}

impl Outgoing {
    pub fn active(&self) -> bool {
        self.current.is_some()
    }
    pub fn begin(&mut self, id: u64, now: f64, secondary: bool) {
        if !matches!(
            self.current.as_ref().map(|s| &s.phase),
            Some(Phase::Native(..))
        ) {
            self.current = Some(Session {
                owner: if secondary {
                    ViewportId::from_hash_of("clipline-library")
                } else {
                    ViewportId::ROOT
                },
                paths: None,
                id,
                pull: 0.,
                phase: Phase::Lift(now),
            });
        }
    }
    /// Snapshot a collection at drag start, never a parent folder or a zip.
    pub fn begin_paths(&mut self, paths: Vec<PathBuf>, now: f64, owner: ViewportId) {
        if paths.is_empty() || self.active() {
            return;
        }
        self.current = Some(Session {
            owner,
            paths: Some(paths),
            id: 0,
            pull: 1.,
            phase: Phase::Lift(now),
        });
    }

    pub fn pull(&self, id: u64) -> f32 {
        self.current
            .as_ref()
            .filter(|s| s.id == id)
            .map_or(0., |s| s.pull)
    }
    #[cfg(target_os = "macos")]
    pub fn release(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        // The native dragging loop may consume mouse-up before winit sees it.
        if std::mem::take(&mut self.release) {
            let pos = ctx.input(|i| i.pointer.latest_pos()).unwrap_or_default();
            input.events.insert(0, egui::Event::PointerGone);
            input.events.insert(
                0,
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: input.modifiers,
                },
            );
        }
    }
}
fn settle(elapsed: f32, from: f32) -> f32 {
    // A small upward overshoot as the jaws close.
    from * (1.
        - motion::ease_out(elapsed / 0.26)
        - 0.085
            * (motion::smooth((elapsed - 0.08) / 0.12) - motion::smooth((elapsed - 0.20) / 0.16)))
}

impl App {
    fn current_owner_disappeared(&self, ctx: &Context) -> bool {
        self.outgoing.current.as_ref().is_some_and(|s| {
            s.owner != ViewportId::ROOT && !ctx.input(|i| i.raw.viewports.contains_key(&s.owner))
        })
    }
    pub fn outbound(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let Ok(view) = frame.window_handle() else {
            return;
        };
        let handle = view.as_raw();
        #[cfg(target_os = "linux")]
        let handle = self.pet_drag_handle(ctx).unwrap_or(handle);
        let now = self.clock;
        let anim = motion::enabled(ctx);
        self.outgoing.source.prepare(handle);
        if self.outgoing.cleanup <= now && self.outgoing.current.is_none() {
            self.outgoing.cleanup = now + self.store.clean_exports();
        }
        let secondary = ctx.viewport_id() != egui::ViewportId::ROOT;
        // A drag may outlive its secondary viewport (e.g. a display was
        // unplugged). The native copy already owns its payload: don't block
        // future drags waiting for a viewport that no longer gets frames.
        if !secondary && self.current_owner_disappeared(ctx) {
            self.outgoing.current = None;
        }
        if self
            .outgoing
            .current
            .as_ref()
            .is_some_and(|s| s.owner != ctx.viewport_id())
        {
            ctx.input_mut(|i| {
                i.raw.hovered_files.clear();
                i.raw.dropped_files.clear();
            });
            return;
        }
        let Some(mut s) = self.outgoing.current.take() else {
            return;
        };
        // Never re-import our own URL on a rejected or cancelled drop.
        if !matches!(s.phase, Phase::Return(..)) {
            ctx.input_mut(|i| {
                i.raw.hovered_files.clear();
                i.raw.dropped_files.clear();
            });
        }
        match s.phase {
            Phase::Lift(start) => {
                ctx.set_cursor_icon(CursorIcon::Grabbing);
                let (esc, down, distance) = ctx.input_mut(|i| {
                    let delta = i
                        .pointer
                        .press_origin()
                        .zip(i.pointer.latest_pos())
                        .map_or(0., |(a, b)| a.distance(b));
                    (
                        i.consume_key(egui::Modifiers::NONE, Key::Escape),
                        i.pointer.button_down(PointerButton::Primary),
                        delta,
                    )
                });
                if esc || !down || !self.outgoing.source.pressed() {
                    s.phase = Phase::Return(now, s.pull);
                } else if anim && s.pull < 1. && distance < 76. {
                    let t = ((now - start) as f32 / 0.086).max(distance / 76.);
                    s.pull = motion::smooth(t);
                } else {
                    s.pull = if anim { 1. } else { 0. };
                    let (tx, rx) = mpsc::channel();
                    let done = drag::Finish {
                        tx,
                        ctx: ctx.clone(),
                    };
                    let result = (|| -> Result<Option<Phase>, String> {
                        let paths = match s.paths.take() {
                            Some(paths) => Some(paths),
                            None => self.store.data.collection_paths(s.id)?,
                        };
                        if let Some(paths) = paths {
                            if !self.outgoing.source.pressed() {
                                return Ok(None);
                            }
                            self.outgoing
                                .source
                                .start_files(handle, secondary, &paths, done)?;
                            return Ok(Some(Phase::Native(None, rx)));
                        }
                        let payload = self.store.drag(s.id)?;
                        if !self.outgoing.source.pressed() {
                            return Ok(None);
                        }
                        let source = &mut self.outgoing.source;
                        let file = match payload {
                            Drag::Text(text) => {
                                source.start_text(handle, secondary, text, done)?;
                                None
                            }
                            Drag::File(file) => {
                                source.start(handle, secondary, file.path(), done)?;
                                Some(file)
                            }
                        };
                        Ok(Some(Phase::Native(file, rx)))
                    })();
                    match result {
                        Ok(Some(native)) => {
                            ctx.stop_dragging();
                            #[cfg(target_os = "macos")]
                            {
                                if secondary {
                                    ctx.input_mut(|i| i.pointer = Default::default());
                                } else {
                                    self.outgoing.release = true;
                                }
                            }
                            s.phase = native;
                        }
                        other => {
                            if let Err(reason) = other {
                                self.error(reason)
                            }
                            s.phase = Phase::Return(now, s.pull);
                        }
                    }
                }
                ctx.request_repaint();
            }
            Phase::Native(payload, rx) => {
                ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
                match rx.try_recv() {
                    Err(TryRecvError::Empty) => s.phase = Phase::Native(payload, rx),
                    result => {
                        ctx.stop_dragging();
                        if result == Ok(true)
                            && let Some(payload) = payload
                        {
                            if matches!(payload, Export::Staged(_)) {
                                self.outgoing.cleanup = self.outgoing.cleanup.min(now + 3602.);
                            }
                            match payload.accepted() {
                                Ok(()) => self.message("已拖出副本"),
                                Err(e) => self.error(e),
                            }
                        }
                        s.phase = Phase::Return(now, s.pull);
                        ctx.request_repaint();
                    }
                }
            }
            Phase::Return(start, from) => {
                let elapsed = (now - start) as f32;
                if !anim || elapsed >= 0.36 {
                    return;
                }
                s.pull = settle(elapsed, from);
                ctx.request_repaint();
            }
        }
        self.outgoing.current = Some(s);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn return_preserves_partial_lifts_and_lands_flush() {
        for from in [0., 0.2, 0.8, 1.] {
            assert_eq!(settle(0., from), from);
            assert!(settle(0.2, from) <= 0.);
            assert_eq!(settle(0.36, from), 0.);
        }
    }
}
