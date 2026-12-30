//! Native shortcuts are registered on the UI thread. The process-wide callback
//! only forwards an ID and wakes the root viewport, never keeping a stale map.
use super::{Event, Output, Platform};
use crate::{
    history::Store,
    shortcuts::{Action, Binding, Shortcuts},
};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::sync::mpsc::{self, Receiver};

pub(super) struct Keys {
    manager: Option<GlobalHotKeyManager>,
    pub(super) active: Shortcuts,
    presses: Receiver<u32>,
    recording: bool,
    recorded: Option<Binding>,
}

impl Keys {
    pub(super) fn new(output: &Output, mut active: Shortcuts) -> Self {
        let manager = GlobalHotKeyManager::new().ok();
        let (send, presses) = mpsc::channel();
        let ctx = output.ctx.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |key: GlobalHotKeyEvent| {
            if key.state == HotKeyState::Pressed && send.send(key.id).is_ok() {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        }));
        for action in Action::GLOBALS {
            if let Some(key) = active[action]
                && let Err(err) = switch(manager.as_ref(), key, true)
            {
                active[action] = None;
                output.send(Event::Error(format!("{} · {err}", action.label())));
            }
        }
        Self {
            manager,
            active,
            presses,
            recording: false,
            recorded: None,
        }
    }

    pub(super) fn poll(&mut self, events: &mut Vec<Event>) {
        for id in self.presses.try_iter() {
            let Some((action, key)) = globals(self.active).find(|(_, key)| key.native().id() == id)
            else {
                continue;
            };
            // Registered keys are consumed by the OS and never reach egui's
            // recorder. Return the binding to it without executing the action.
            if self.recording {
                self.recorded.get_or_insert(key);
            } else {
                events.push(match action {
                    Action::Show => Event::Show,
                    Action::Capture => Event::Capture,
                    Action::Summon => Event::Summon,
                    Action::Sticky => Event::Sticky,
                    _ => unreachable!("only global actions have registrations"),
                });
            }
        }
    }
}

impl Platform {
    pub fn shortcut_active(&self, action: Action) -> bool {
        self.keys.active[action].is_some()
    }

    pub fn recording(&mut self, recording: bool) {
        self.keys.recording = recording;
        if !recording {
            self.keys.recorded = None;
        }
    }

    pub fn take_recorded(&mut self) -> Option<Binding> {
        self.keys.recorded.take()
    }

    pub fn apply_shortcuts(&mut self, store: &mut Store, next: Shortcuts) -> Result<(), String> {
        let keys = &mut self.keys;
        let manager = keys.manager.as_ref();
        apply(
            &mut keys.active,
            store.data.shortcuts,
            next,
            |key, register| switch(manager, key, register),
            || {
                store
                    .change(|s| s.shortcuts = next)
                    .map_err(|e| format!("快捷键保存失败，{e}"))
            },
        )
    }
}

fn switch(
    manager: Option<&GlobalHotKeyManager>,
    key: Binding,
    register: bool,
) -> Result<(), String> {
    let manager = manager.ok_or("全局快捷键不可用，请重启晾剪")?;
    let native = key.native();
    if register {
        manager
            .register(native)
            .map_err(|_| format!("{} 已被占用或被系统保留", key.label()))
    } else {
        manager
            .unregister(native)
            .map_err(|_| format!("无法解除 {}，请重试", key.label()))?;
        // global-hotkey 0.10 queues XUngrabKey without flushing. A second
        // idempotent release forces its keyboard mapping round trip so the
        // old chord can immediately be claimed by another application.
        #[cfg(target_os = "linux")]
        let _ = manager.unregister(native);
        Ok(())
    }
}

fn globals(keys: Shortcuts) -> impl Iterator<Item = (Action, Binding)> {
    Action::GLOBALS
        .into_iter()
        .filter_map(move |a| Some((a, keys[a]?)))
}

// Reserve the new keys before releasing old ones. A swap changes only the
// dispatch map. Any error undoes completed OS changes in reverse order.
fn apply(
    active: &mut Shortcuts,
    saved: Shortcuts,
    next: Shortcuts,
    mut switch: impl FnMut(Binding, bool) -> Result<(), String>,
    save: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    next.validate()?;
    let mut target = next;
    if saved != next {
        for a in Action::GLOBALS {
            // A conflict at startup must not prevent editing other shortcuts.
            if active[a].is_none() && next[a] == saved[a] {
                target[a] = None;
            }
        }
    }
    let mut done = Vec::new();
    let result = (|| {
        for (source, other, register) in [(target, *active, true), (*active, target, false)] {
            for (_, key) in globals(source) {
                if !globals(other).any(|(_, old)| key == old) {
                    switch(key, register)?;
                    done.push((key, register));
                }
            }
        }
        save()
    })();
    if let Err(err) = result {
        let mut rollback_failed = false;
        for (key, registered) in done.into_iter().rev() {
            if switch(key, !registered).is_err() {
                rollback_failed = true;
                if !registered {
                    for action in Action::GLOBALS {
                        if active[action] == Some(key) {
                            active[action] = None;
                        }
                    }
                }
            }
        }
        return Err(if rollback_failed {
            format!("{err}，部分按键未能恢复，请重启晾剪")
        } else {
            err
        });
    }
    *active = target;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers};
    use std::collections::HashSet;

    fn bind(key: Key) -> Binding {
        Binding::from_key(key, Modifiers::ALT | Modifiers::SHIFT).unwrap()
    }

    #[test]
    fn sticky_hotkey_dispatches_only_while_registered() {
        let (tx, presses) = mpsc::channel();
        let mut keys = Keys {
            active: Shortcuts::default(),
            manager: None,
            presses,
            recording: false,
            recorded: None,
        };
        let key = bind(Key::S);
        let mut changes = Vec::new();
        for enabled in [true, false] {
            let saved = keys.active;
            let mut next = saved;
            next[Action::Sticky] = enabled.then_some(key);
            apply(
                &mut keys.active,
                saved,
                next,
                |binding, register| {
                    changes.push((binding, register));
                    Ok(())
                },
                || Ok(()),
            )
            .unwrap();
            tx.send(key.native().id()).unwrap();
            let mut events = Vec::new();
            keys.poll(&mut events);
            if enabled {
                assert!(matches!(events.as_slice(), [Event::Sticky]));
            } else {
                assert!(events.is_empty());
            }
        }
        assert_eq!(changes, [(key, true), (key, false)]);
    }

    #[test]
    fn conflicts_and_failed_saves_leave_previous_keys_registered() {
        let old = Shortcuts::default();
        let mut new = old;
        new[Action::Show] = Some(bind(Key::Y));
        new[Action::Summon] = Some(bind(Key::U));
        new[Action::Capture] = None;
        for conflict in [true, false] {
            let mut active = old;
            let previous: HashSet<_> = globals(old).map(|(_, key)| key).collect();
            let mut registered = previous.clone();
            let result = apply(
                &mut active,
                old,
                new,
                |key, register| {
                    if register {
                        if conflict && key == bind(Key::U) {
                            return Err("conflict".into());
                        }
                        assert!(registered.insert(key));
                    } else {
                        assert!(registered.remove(&key));
                    }
                    Ok(())
                },
                || Err("save failed".into()),
            );
            assert_eq!(
                result.unwrap_err(),
                if conflict { "conflict" } else { "save failed" }
            );
            assert_eq!(active, old);
            assert_eq!(registered, previous);
        }
    }

    #[test]
    fn duplicate_with_local_key_rejected_and_swap_keeps_both_reservations() {
        let mut active = Shortcuts::default();
        let old = active;
        let mut new = old;
        new[Action::Summon] = old[Action::Search];
        assert!(
            apply(
                &mut active,
                old,
                new,
                |_, _| unreachable!(),
                || unreachable!()
            )
            .is_err()
        );
        new[Action::Summon] = old[Action::Show];
        new[Action::Show] = None;
        apply(&mut active, old, new, |_, _| unreachable!(), || Ok(())).unwrap();
        assert_eq!(active, new);
    }

    #[test]
    fn recording_consumes_existing_hotkeys_and_dispatch_tracks_the_active_map() {
        let (tx, presses) = mpsc::channel();
        let mut keys = Keys {
            active: Shortcuts::default(),
            manager: None,
            presses,
            recording: true,
            recorded: None,
        };
        let key = keys.active[Action::Show].unwrap();
        let mut events = Vec::new();
        tx.send(key.native().id()).unwrap();
        keys.poll(&mut events);
        assert_eq!(keys.recorded, Some(key));
        assert!(events.is_empty());
        keys.recording = false;
        keys.active[Action::Show] = None;
        keys.active[Action::Summon] = Some(key);
        tx.send(key.native().id()).unwrap();
        keys.poll(&mut events);
        assert!(matches!(events.as_slice(), [Event::Summon]));
    }
}
