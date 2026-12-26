//! Key steps of a capture script while the Connections keys or overlays are involved. A script
//! writes one chord for both platforms: `Cmd` is the platform's own key, so `Cmd+Shift+K` is
//! Ctrl+Shift+K elsewhere (and the other way round).

use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::{App, KeyInput, keys};
use crate::app::backend::EventSource;

fn chord(name: &str) -> Option<(ModifiersState, WinitKey)> {
    let mac = cfg!(target_os = "macos");
    let mut parts: Vec<&str> = name.split('+').collect();
    let last = parts.pop()?;
    let mut mods = ModifiersState::empty();
    for part in parts {
        mods |= match part {
            "Cmd" | "Ctrl" if mac => ModifiersState::SUPER,
            "Cmd" | "Ctrl" => ModifiersState::CONTROL,
            "Alt" => ModifiersState::ALT,
            "Shift" => ModifiersState::SHIFT,
            _ => return None,
        };
    }
    let named = |key| Some(WinitKey::Named(key));
    let key = match last {
        "Enter" => named(NamedKey::Enter),
        "Escape" => named(NamedKey::Escape),
        "Tab" => named(NamedKey::Tab),
        "Up" => named(NamedKey::ArrowUp),
        "Down" => named(NamedKey::ArrowDown),
        "Left" => named(NamedKey::ArrowLeft),
        "Right" => named(NamedKey::ArrowRight),
        "Backspace" => named(NamedKey::Backspace),
        "Space" => named(NamedKey::Space),
        one if one.chars().count() == 1 => {
            Some(WinitKey::Character(one.to_ascii_lowercase().into()))
        }
        _ => None,
    }?;
    Some((mods, key))
}

impl App {
    /// Applies what Core has said so far, as a live window does at once: a script then sees the
    /// overlay a key asked for without a wait step.
    pub(in crate::app) fn cx_hear(&mut self, events: &mut EventSource, after: &mut u64) {
        let Some(last) = self.rt.local().map(|runtime| runtime.last_seq()) else {
            return;
        };
        // Bounded: a poll that fails answers at once and moves nothing.
        for _ in 0..64 {
            if *after >= last {
                break;
            }
            let batch = events.poll(after);
            self.apply_events(batch);
        }
    }

    /// Runs a script's key step if it is for Quick Connect or the Connections view: one of the
    /// two opening chords, or any key while one is up. False leaves it to the other key steps.
    pub(in crate::app) fn cx_script_key(&mut self, name: &str) -> bool {
        let Some((mods, key)) = chord(name) else {
            return false;
        };
        let primary = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        };
        let opens = matches!(&key, WinitKey::Character(c) if c.as_str() == "k")
            && (mods == primary | ModifiersState::SHIFT
                || mods == primary | ModifiersState::SHIFT | ModifiersState::ALT);
        if self.cx_open() {
            self.modifiers = mods;
            let text = match &key {
                WinitKey::Named(NamedKey::Space) => Some(" ".to_owned()),
                WinitKey::Character(c) if mods.difference(ModifiersState::SHIFT).is_empty() => {
                    Some(c.to_string())
                }
                _ => None,
            };
            self.handle_key(&KeyInput {
                logical: key.clone(),
                bare: key,
                text,
                repeat: false,
            });
            self.modifiers = ModifiersState::empty();
        } else if opens {
            self.run_command(if mods.alt_key() {
                keys::Command::OpenConnections
            } else {
                keys::Command::ToggleConnections
            });
        } else {
            return false;
        }
        true
    }
}
