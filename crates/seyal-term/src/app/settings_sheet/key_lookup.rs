//! A read-only capture control. It uses the window's key resolution without invoking an action.

use super::super::{commands, hints, keyboard, keys, kit};
use super::{App, SettingsSheet, Target, draw};
use serde_json::Value;
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// Common system-wide chords macOS handles before the application. See docs/term-keys.md.
const SYSTEM_KEYS: &[&str] = &[
    "cmd+tab",
    "shift+cmd+tab",
    "alt+cmd+escape",
    "cmd+space",
    "ctrl+cmd+f",
    "ctrl+cmd+space",
];
pub(super) const HEIGHT: f32 = if kit::MAC {
    75.0 + SYSTEM_KEYS.len() as f32 * 28.0
} else {
    80.0
};

#[derive(Default)]
pub(super) struct Lookup {
    pub capturing: bool,
    ready: bool,
    result: Option<(String, String)>,
}

impl Lookup {
    pub(super) fn show_system(&mut self, index: usize) {
        self.capturing = false;
        if let Some(chord) = SYSTEM_KEYS.get(index) {
            self.result = Some((kit::format_chord(chord, true), "Taken by macOS".into()));
        }
    }
}

impl App {
    pub(in crate::app) fn set_shortcut_lookup_ready(&mut self, ready: bool) {
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.lookup.ready = ready;
        }
    }

    pub(in crate::app) fn inspect_shortcut(&mut self, input: &keyboard::KeyInput) -> bool {
        let Some(sheet) = self.settings_sheet.as_mut() else {
            return false;
        };
        if sheet.focus != Target::InspectKey || !sheet.lookup.capturing || sheet.popup.is_some() {
            return false;
        }
        let mods = self.modifiers;
        let other = mods.super_key() || mods.control_key() || mods.alt_key();
        if !other && matches!(input.logical, Key::Named(NamedKey::Escape | NamedKey::Tab)) {
            sheet.lookup.capturing = false;
            if input.logical == Key::Named(NamedKey::Tab) {
                return false;
            }
        } else if !hints::is_modifier_key(&input.logical) {
            let logical = keyboard::key_chord(&input.logical, mods);
            let bare = keyboard::key_chord(&input.bare, mods);
            let base = commands::base_key(&input.bare)
                .map(|key| super::super::palette_rows::chord_string(commands::mods_of(mods), key));
            let named = match &input.bare {
                Key::Named(name) => Some(format!("{name:?}").to_lowercase()),
                _ => None,
            };
            let named = named.map(|name| {
                let mods = commands::mods_of(mods);
                let mut parts = Vec::with_capacity(5);
                for (on, label) in [
                    (mods.ctrl, "ctrl"),
                    (mods.alt, "alt"),
                    (mods.shift, "shift"),
                    (mods.logo, "cmd"),
                ] {
                    if on {
                        parts.push(label);
                    }
                }
                parts.push(&name);
                parts.join("+")
            });
            let (chord, answer) = describe(
                kit::MAC,
                mods,
                logical.as_deref(),
                bare.as_deref().or(base.as_deref()).or(named.as_deref()),
                &input.bare,
                &self.user_bindings,
            );
            let answer = if sheet.page_loading {
                "Loading shortcuts…".to_owned()
            } else if !sheet.lookup.ready {
                "Couldn’t read shortcuts".to_owned()
            } else {
                sheet
                    .bindings
                    .iter()
                    .find(|b| b.action == answer)
                    .map_or(answer.clone(), |b| b.title.clone())
            };
            sheet.lookup.result = Some((chord, answer));
        }
        self.force_dirty = true;
        self.sync();
        true
    }
}

fn describe(
    mac: bool,
    modifiers: ModifiersState,
    logical: Option<&str>,
    bare: Option<&str>,
    key: &Key,
    bindings: &[Value],
) -> (String, String) {
    let chord = bare.or(logical).unwrap_or("");
    let display = kit::format_chord(chord, mac);
    let reserved = chord.split('+').collect::<Vec<_>>();
    if mac
        && SYSTEM_KEYS.iter().any(|candidate| {
            let parts = candidate.split('+').collect::<Vec<_>>();
            parts.len() == reserved.len() && parts.iter().all(|part| reserved.contains(part))
        })
    {
        return (display, "Taken by macOS".into());
    }
    use keyboard::KeySequenceStep;
    for candidate in logical.into_iter().chain(bare) {
        match keyboard::key_sequence_step(bindings, candidate) {
            KeySequenceStep::Exact(binding) => {
                return (display, binding["action"].as_str().unwrap_or("").to_owned());
            }
            KeySequenceStep::Prefix(_) => return (display, "Starts a key sequence".into()),
            KeySequenceStep::None => {}
        }
    }
    let mods = commands::mods_of(modifiers);
    let press = keyboard::press_of(key);
    use keys::window::{Clip, PaneAction, WindowChord};
    let fallback = || -> Option<String> {
        if let Some(window) = keys::window::window_chord(mac, mods, press) {
            return Some(
                match window {
                    WindowChord::Palette => "Command Palette",
                    WindowChord::Sessions => "Sessions",
                    WindowChord::Attention => "Notifications",
                    WindowChord::Hints => "Keyboard Help",
                    WindowChord::RotateSplit => "Rotate Split",
                    WindowChord::DismissPopup => "Dismiss Notification",
                }
                .into(),
            );
        }
        if let Some(clip) = keys::window::clipboard(mac, mods, press) {
            return Some(
                match clip {
                    Clip::Copy => "Copy",
                    Clip::Paste => "Paste",
                }
                .into(),
            );
        }
        if let Some(command) = commands::base_key(key).and_then(|key| keys::command(mac, mods, key))
        {
            return Some(keys::command_title(command));
        }
        if let Some(pane) = keys::window::pane_chord(mac, mods, press) {
            return Some(
                match pane.action {
                    PaneAction::WindowMode => "Arrange Panes",
                    PaneAction::Palette(action) => action,
                    PaneAction::Balance => "Balance Panes",
                    PaneAction::RotateSplit => "Rotate Split",
                    PaneAction::PaneSearch => "Search Panes",
                    PaneAction::Keymap => "Keyboard Shortcuts",
                    PaneAction::CloseOthers => "Close Other Panes",
                    PaneAction::Terminate => "Terminate Session",
                    PaneAction::CopyMode => "Copy Mode",
                    PaneAction::Focus(_) => "Focus Pane",
                    PaneAction::Split(_) => "Split Pane",
                    PaneAction::StepWorkspace(_) => "Switch Workspace",
                    PaneAction::Reopen => "Reopen Last Closed",
                    PaneAction::StepTab(_) | PaneAction::NavigateTab(_) => "Switch Tab",
                    PaneAction::WorkspaceSlot(_) => "Go to Workspace",
                    PaneAction::ClosePane => "Close Pane",
                    PaneAction::NewTab => "New Tab",
                    PaneAction::NewWorkspace => "New Workspace",
                    PaneAction::Activity => "Background Activity",
                    PaneAction::Swallow => return None,
                }
                .into(),
            );
        }
        Option::None
    };
    if let Some(default) = bindings
        .iter()
        .find(|b| {
            b["default"] == true
                && b["chord"] == chord
                && b["action"]
                    .as_str()
                    .is_some_and(|a| a.ends_with(".rename") || a == "pane.title")
        })
        .and_then(|b| b["action"].as_str())
    {
        return (display, default.to_owned());
    }
    (display, fallback().unwrap_or_else(|| "Not used".into()))
}

pub(super) fn draw(out: &mut draw::Out<'_>, sheet: &SettingsSheet, rect: [f32; 4], active: bool) {
    let [x, y, w, _] = rect;
    let [x, w] = [x + 12.0, (w - 24.0).max(0.0)];
    let capture = [x, y + 26.0, w, 40.0];
    let (chord, result) = sheet
        .lookup
        .result
        .as_ref()
        .map_or(("", ""), |(c, r)| (c.as_str(), r.as_str()));
    let title = "Press a key to find what it does";
    let help = if sheet.lookup.capturing && sheet.focus == Target::InspectKey {
        "Waiting for a key"
    } else {
        "Start key lookup"
    };
    out.text([x, y, w, 23.0], title, out.c.text, 13.0, true);
    out.shape(
        capture,
        draw::mix(out.c.surface, out.c.text, 0.06),
        [0; 4],
        9.0,
        0.0,
    );
    let line = if chord.is_empty() {
        help.to_owned()
    } else {
        format!("{chord} · {result}")
    };
    out.text(
        [x + 9.0, y + 26.0, (w - 18.0).max(0.0), 40.0],
        &line,
        out.c.text,
        13.0,
        false,
    );
    out.hit(
        capture,
        Target::InspectKey,
        title,
        draw::HitKind::Button,
        &line,
        None,
        active,
    );
    if kit::MAC {
        for (i, chord) in SYSTEM_KEYS.iter().enumerate() {
            let row = [x, y + 73.0 + i as f32 * 28.0, w, 26.0];
            let text = format!("{} · Taken by macOS", kit::format_chord(chord, true));
            out.text(row, &text, out.c.muted, 12.0, false);
            out.hit(
                row,
                Target::SystemKey(i),
                &text,
                draw::HitKind::Button,
                "",
                None,
                active,
            );
        }
    }
}

#[cfg(test)]
#[test]
fn p08b_lookup_resolves_used_free_and_system_keys() {
    let key = |c| Key::Character(c);
    let cmd = ModifiersState::SUPER;
    assert_eq!(
        describe(
            true,
            cmd,
            Some("cmd+z"),
            Some("cmd+z"),
            &key("z".into()),
            &[]
        )
        .1,
        "Undo"
    );
    assert_eq!(
        describe(
            true,
            cmd,
            Some("cmd+p"),
            Some("cmd+p"),
            &key("p".into()),
            &[]
        )
        .1,
        "Not used"
    );
    let custom = serde_json::json!({"default":false,"chord":"cmd+z","action":"pane.zoom_toggle"});
    assert_eq!(
        describe(
            true,
            cmd,
            Some("cmd+z"),
            Some("cmd+z"),
            &key("z".into()),
            &[custom]
        )
        .1,
        "pane.zoom_toggle"
    );
    let tab = Key::Named(NamedKey::Tab);
    assert_eq!(
        describe(true, cmd, Some("cmd+tab"), Some("cmd+tab"), &tab, &[]).1,
        "Taken by macOS"
    );
    assert_ne!(
        describe(false, cmd, Some("cmd+tab"), Some("cmd+tab"), &tab, &[]).1,
        "Taken by macOS"
    );
}
