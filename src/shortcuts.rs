//! One set of shortcuts for recording, native registration, in-app handling and hints.
//! Persist stable action names and physical keys, never localized display strings.
use egui::{Context, Event, Key};
use global_hotkey::hotkey::{CMD_OR_CTRL, HotKey, Modifiers};
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeMap};
use std::ops::{Index, IndexMut};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Action {
    Show,
    Capture,
    Summon,
    Sticky,
    Search,
    New,
    Desktop,
}

impl Action {
    pub const ALL: [Self; 7] = [
        Self::Show,
        Self::Capture,
        Self::Summon,
        Self::Sticky,
        Self::Search,
        Self::New,
        Self::Desktop,
    ];
    pub const GLOBALS: [Self; 4] = [Self::Show, Self::Capture, Self::Summon, Self::Sticky];

    pub fn global(self) -> bool {
        Self::GLOBALS.contains(&self)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Show => "唤起主窗口",
            Self::Capture => "截图",
            Self::Summon => "唤起绳子",
            Self::Sticky => "新建便利贴",
            Self::Search => "搜索",
            Self::New => "添加内容",
            Self::Desktop => "切换桌宠与晾衣绳",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::Capture => "capture",
            Self::Summon => "summon",
            Self::Sticky => "sticky",
            Self::Search => "search",
            Self::New => "new",
            Self::Desktop => "desktop",
        }
    }

    fn default_binding(self) -> Option<Binding> {
        let shifted = CMD_OR_CTRL | Modifiers::SHIFT;
        let (key, mods) = match self {
            Self::Show => (Key::V, shifted),
            Self::Capture => (Key::A, shifted),
            Self::Summon | Self::Sticky => return None,
            Self::Search => (Key::K, CMD_OR_CTRL),
            Self::New => (Key::N, CMD_OR_CTRL),
            Self::Desktop => (Key::I, shifted),
        };
        Some(Binding { key, mods })
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Binding {
    key: Key,
    mods: Modifiers,
}

fn modifiers(input: egui::Modifiers) -> Modifiers {
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::SHIFT, input.shift);
    mods.set(Modifiers::ALT, input.alt);
    mods.set(Modifiers::CONTROL, input.ctrl);
    mods.set(Modifiers::META, input.mac_cmd);
    if input.command {
        mods |= CMD_OR_CTRL;
    }
    mods
}

impl Binding {
    pub fn from_key(key: Key, input: egui::Modifiers) -> Result<Self, String> {
        Self::checked(key, modifiers(input))
    }

    fn checked(key: Key, mods: Modifiers) -> Result<Self, String> {
        if !mods.intersects(Modifiers::META | Modifiers::CONTROL | Modifiers::ALT) {
            return Err(if cfg!(target_os = "macos") {
                "请同时按住 ⌘、Ctrl 或 Option"
            } else {
                "请同时按住 Ctrl 或 Alt"
            }
            .into());
        }
        if !cfg!(target_os = "macos") && mods.contains(Modifiers::META) {
            return Err("请改用 Ctrl 或 Alt 组合键".into());
        }
        let name = key.name();
        if !(key == Key::Space
            || (name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric())
            || name
                .strip_prefix('F')
                .and_then(|n| n.parse::<u8>().ok())
                .is_some_and(|n| (1..=12).contains(&n)))
        {
            return Err("请选择字母、数字、空格或 F1–F12".into());
        }
        if (mods == CMD_OR_CTRL
            && matches!(
                key,
                Key::C | Key::X | Key::V | Key::A | Key::Z | Key::Q | Key::W
            ))
            || (mods == Modifiers::ALT && key == Key::F4)
        {
            return Err("这组按键用于常用操作，请增加修饰键或换一组".into());
        }
        Ok(Self { key, mods })
    }

    pub fn label(self) -> String {
        let mut parts = Vec::with_capacity(5);
        for (flag, text) in [
            (Modifiers::CONTROL, "Ctrl"),
            (
                Modifiers::ALT,
                if cfg!(target_os = "macos") {
                    "Option"
                } else {
                    "Alt"
                },
            ),
            (Modifiers::META, "⌘"),
            (Modifiers::SHIFT, "Shift"),
        ] {
            if self.mods.contains(flag) {
                parts.push(text);
            }
        }
        parts.push(self.key.name());
        parts.join(" ")
    }

    pub fn native(self) -> HotKey {
        // The supported egui key names are also global-hotkey key names.
        let key = self
            .key
            .name()
            .parse::<HotKey>()
            .expect("validated shortcut key");
        HotKey::new(Some(self.mods), key.key)
    }

    fn parse(text: &str) -> Option<Self> {
        let native = text.parse::<HotKey>().ok()?;
        let name = native.key.to_string();
        let key = Key::from_name(
            name.strip_prefix("Key")
                .or_else(|| name.strip_prefix("Digit"))
                .unwrap_or(&name),
        )?;
        Self::checked(key, native.mods).ok()
    }

    pub fn from_event(event: &Event, current: egui::Modifiers) -> Option<Result<Self, String>> {
        Self::event_key(event, current).map(|(key, mods)| Self::from_key(key, mods))
    }

    fn event_key(event: &Event, current: egui::Modifiers) -> Option<(Key, egui::Modifiers)> {
        // egui-winit converts even modified C/V/X key presses to clipboard
        // events. Match the chord without reading the pasted contents.
        Some(match event {
            Event::Key {
                key,
                physical_key,
                modifiers,
                pressed: true,
                repeat: false,
                ..
            } => (physical_key.unwrap_or(*key), *modifiers),
            Event::Copy => (Key::C, current),
            Event::Paste(_) => (Key::V, current),
            Event::Cut => (Key::X, current),
            _ => return None,
        })
    }

    fn matches(self, event: &Event, current: egui::Modifiers) -> bool {
        Self::event_key(event, current)
            .is_some_and(|(key, mods)| key == self.key && modifiers(mods) == self.mods)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shortcuts([Option<Binding>; Action::ALL.len()]);

impl Default for Shortcuts {
    fn default() -> Self {
        Self(Action::ALL.map(Action::default_binding))
    }
}

impl Index<Action> for Shortcuts {
    type Output = Option<Binding>;
    fn index(&self, action: Action) -> &Self::Output {
        &self.0[action as usize]
    }
}

impl IndexMut<Action> for Shortcuts {
    fn index_mut(&mut self, action: Action) -> &mut Self::Output {
        &mut self.0[action as usize]
    }
}

impl Shortcuts {
    pub fn label(&self, action: Action) -> String {
        self[action].map_or_else(|| "未设置".to_owned(), Binding::label)
    }

    pub fn consume(&self, ctx: &Context, action: Action) -> bool {
        let Some(binding) = self[action] else {
            return false;
        };
        ctx.input_mut(|input| {
            let count = input.events.len();
            input
                .events
                .retain(|event| !binding.matches(event, input.modifiers));
            input.events.len() != count
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        for (i, action) in Action::ALL.into_iter().enumerate() {
            if let Some(binding) = self[action]
                && let Some(other) = Action::ALL[..i].iter().find(|&&a| self[a] == Some(binding))
            {
                return Err(format!(
                    "「{}」和「{}」不能使用相同的快捷键",
                    other.label(),
                    action.label()
                ));
            }
        }
        Ok(())
    }
}

impl Serialize for Shortcuts {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for a in Action::ALL {
            map.serialize_entry(a.name(), &self[a].map(|k| k.native().to_string()))?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Shortcuts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Malformed or newer bindings should never prevent reading history.
        let values = serde_json::Value::deserialize(deserializer)?;
        let mut keys = Self::default();
        for a in Action::ALL {
            match values.get(a.name()) {
                Some(serde_json::Value::Null) => keys[a] = None,
                Some(serde_json::Value::String(text)) => {
                    if let Some(binding) = Binding::parse(text) {
                        keys[a] = Some(binding);
                    }
                }
                _ => {}
            }
        }
        Ok(if keys.validate().is_ok() {
            keys
        } else {
            Self::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Library, Store};
    use egui::Modifiers as Mods;

    #[test]
    fn all_accepted_keys_roundtrip_and_keep_distinct_native_ids() {
        let mut ids = std::collections::HashSet::new();
        for &key in Key::ALL {
            if let Ok(binding) = Binding::from_key(key, Mods::COMMAND | Mods::SHIFT) {
                let native = binding.native();
                assert!(ids.insert(native.id()), "{key:?}");
                assert_eq!(Binding::parse(&native.to_string()), Some(binding));
            }
        }
        assert_eq!(ids.len(), 26 + 10 + 12 + 1);
        assert!(Binding::from_key(Key::V, Mods::COMMAND).is_err());
        assert!(Binding::from_key(Key::B, Mods::SHIFT).is_err());
        assert!(Binding::from_key(Key::Escape, Mods::ALT).is_err());
    }

    #[test]
    fn legacy_and_damaged_preferences_keep_history_readable() {
        let mut old = serde_json::to_value(Library::default()).unwrap();
        old.as_object_mut().unwrap().remove("shortcuts");
        let legacy: Library = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(legacy.shortcuts, Shortcuts::default());
        assert_eq!(legacy.shortcuts[Action::Summon], None);
        assert_eq!(legacy.shortcuts[Action::Sticky], None);
        old["shortcuts"] = serde_json::json!({"capture": "invalid key", "new": null});
        let prefs: Library = serde_json::from_value(old).unwrap();
        assert_eq!(prefs.shortcuts[Action::New], None);
        assert_eq!(
            prefs.shortcuts[Action::Capture],
            legacy.shortcuts[Action::Capture]
        );
        assert_eq!(prefs.items.len(), legacy.items.len());
    }

    #[test]
    fn sticky_is_an_opt_in_global_action_distinct_from_adding_content() {
        let mut legacy = serde_json::to_value(Shortcuts::default()).unwrap();
        assert_eq!(
            legacy.as_object_mut().unwrap().remove("sticky"),
            Some(serde_json::Value::Null)
        );
        let mut keys: Shortcuts = serde_json::from_value(legacy).unwrap();
        assert!(Action::Sticky.global() && !Action::New.global());
        assert_eq!(keys.label(Action::Sticky), "未设置");
        assert_ne!(keys[Action::New], None);
        keys[Action::Sticky] = keys[Action::New];
        assert!(keys.validate().unwrap_err().contains("新建便利贴"));
    }

    #[test]
    fn disabled_and_reassigned_actions_survive_restart() {
        let temp = tempfile::tempdir().unwrap();
        let mut keys = Shortcuts::default();
        keys[Action::Capture] = None;
        keys[Action::Summon] = Binding::from_key(Key::R, Mods::CTRL | Mods::ALT).ok();
        keys[Action::Sticky] = Some(Binding::from_key(Key::S, Mods::CTRL | Mods::ALT).unwrap());
        keys[Action::New] = Binding::from_key(Key::Num3, Mods::COMMAND).ok();
        let mut store = Store::open(temp.path().to_owned()).unwrap();
        store.change(|s| s.shortcuts = keys).unwrap();
        drop(store);
        assert_eq!(
            Store::open(temp.path().to_owned()).unwrap().data.shortcuts,
            keys
        );
    }

    #[test]
    fn local_keys_require_exact_modifiers_and_ignore_auto_repeat() {
        let keys = Shortcuts::default();
        let key = keys[Action::Search].unwrap();
        let press = |modifiers, repeat| Event::Key {
            key: Key::B,
            physical_key: Some(Key::K),
            pressed: true,
            repeat,
            modifiers,
        };
        let command = Mods::COMMAND;
        assert!(key.matches(&press(command, false), Mods::NONE));
        assert!(!key.matches(&press(command, true), Mods::NONE));
        assert!(!key.matches(&press(command | Mods::SHIFT, false), Mods::NONE));
        assert!(
            keys[Action::Show]
                .unwrap()
                .matches(&Event::Paste(String::new()), command | Mods::SHIFT)
        );
    }
}
