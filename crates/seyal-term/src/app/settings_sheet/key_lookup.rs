//! A read-only capture control. It uses the window's key resolution without invoking an action.

use super::super::{commands, hints, keyboard, keys, kit};
use super::{App, SettingsSheet, Target, draw};
use serde_json::Value;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use keys::window::SYSTEM_KEYS;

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

fn shortcut_key(chord: &str) -> Option<(ModifiersState, Key)> {
    let (prefix, suffix) = chord.rsplit_once('+').unwrap_or(("", chord));
    let mut state = ModifiersState::empty();
    if !prefix.is_empty() {
        let (mods, _) = commands::parse_chord(&format!("{prefix}+a"))?;
        state.set(ModifiersState::CONTROL, mods.ctrl);
        state.set(ModifiersState::SHIFT, mods.shift);
        state.set(ModifiersState::ALT, mods.alt);
        state.set(ModifiersState::SUPER, mods.logo);
    }
    let key = match suffix {
        "backspace" => Key::Named(NamedKey::Backspace),
        "tab" => Key::Named(NamedKey::Tab),
        "space" => Key::Named(NamedKey::Space),
        "escape" => Key::Named(NamedKey::Escape),
        "enter" => Key::Named(NamedKey::Enter),
        "home" => Key::Named(NamedKey::Home),
        "end" => Key::Named(NamedKey::End),
        "left" => Key::Named(NamedKey::ArrowLeft),
        "right" => Key::Named(NamedKey::ArrowRight),
        "up" => Key::Named(NamedKey::ArrowUp),
        "down" => Key::Named(NamedKey::ArrowDown),
        "pageup" => Key::Named(NamedKey::PageUp),
        "pagedown" => Key::Named(NamedKey::PageDown),
        "f2" => Key::Named(NamedKey::F2),
        "f3" => Key::Named(NamedKey::F3),
        "f4" => Key::Named(NamedKey::F4),
        "f11" => Key::Named(NamedKey::F11),
        _ if suffix.chars().count() == 1 => Key::Character(suffix.into()),
        _ => Key::Unidentified(winit::keyboard::NativeKey::Unidentified),
    };
    Some((state, key))
}

/// The global chords whose built-in fallback dispatch can be disabled by a saved removal.
pub(super) fn has_window_default(chord: &str, context: &str) -> bool {
    if context != "global" {
        return false;
    }
    let Some((state, key)) = shortcut_key(chord) else {
        return false;
    };
    let mods = commands::mods_of(state);
    commands::base_key(&key).is_some_and(|base| keys::command(kit::MAC, mods, base).is_some())
        || keys::window::pane_chord(kit::MAC, mods, keyboard::press_of(&key))
            .is_some_and(|chord| chord.action != keys::window::PaneAction::Swallow)
}

impl App {
    pub(in crate::app) fn set_shortcut_lookup_ready(&mut self, ready: bool) {
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.lookup.ready = ready;
        }
    }

    pub(super) fn shortcut_move_conflict(&self, chord: &str, context: &str) -> Option<String> {
        let (state, key) = shortcut_key(chord)?;
        let (_, answer) = describe(
            kit::MAC,
            state,
            Some(chord),
            Some(chord),
            (&key, &key),
            &self.user_bindings,
        );
        let bindings = self
            .settings_sheet
            .as_ref()
            .map(|sheet| sheet.bindings.as_slice())
            .unwrap_or_default();
        if let Some(binding) = bindings.iter().find(|binding| {
            (binding.context == context || context == "global" || binding.context == "global")
                && (binding.chord == chord
                    || binding
                        .chord
                        .strip_prefix(chord)
                        .is_some_and(|rest| rest.starts_with(' ')))
                && (answer == binding.action
                    || matches!(answer.as_str(), "Not used" | "Starts a key sequence"))
        }) {
            return Some(binding.title.clone());
        }
        let answer = if answer == "Starts a key sequence" {
            self.user_bindings
                .iter()
                .find_map(|binding| {
                    let rest = binding["chord"].as_str()?.strip_prefix(chord)?;
                    rest.starts_with(' ')
                        .then(|| binding["action"].as_str())
                        .flatten()
                })
                .unwrap_or("a key sequence")
                .to_owned()
        } else {
            answer
        };
        (answer != "Not used").then(|| {
            self.action_titles
                .get(&answer)
                .unwrap_or_else(|| super::action_title(&answer))
        })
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
                (&input.logical, &input.bare),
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
    (logical_key, bare_key): (&Key, &Key),
    bindings: &[Value],
) -> (String, String) {
    let chord = bare.or(logical).unwrap_or("");
    let display = kit::format_chord(chord, mac);
    if keys::window::system_takes(mac, chord) {
        return (display, "Taken by macOS".into());
    }
    let mods = commands::mods_of(modifiers);
    let press = keyboard::press_of(logical_key);
    let base = commands::base_key(bare_key).or_else(|| commands::base_key(logical_key));
    if let Some(title) = before_bindings(mac, mods, base, press) {
        return (display, title.into());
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
    if keyboard::window_chord_disabled(bindings, chord) {
        return (display, "Not used".into());
    }
    use keys::window::PaneAction;
    let fallback = || -> Option<String> {
        if let Some(command) = base.and_then(|key| keys::command(mac, mods, key)) {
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

fn before_bindings(
    mac: bool,
    mods: keys::Mods,
    base: Option<keys::Key>,
    press: keys::window::Press<'_>,
) -> Option<&'static str> {
    use keys::window::{Clip, WindowChord};
    if keys::window::quit(mac, mods, base) {
        return Some("Quit");
    }
    if let Some(window) = keys::window::window_chord(mac, mods, press) {
        return Some(match window {
            WindowChord::Palette => "Command Palette",
            WindowChord::Sessions => "Sessions",
            WindowChord::Attention => "Notifications",
            WindowChord::Hints => "Keyboard Help",
            WindowChord::RotateSplit => "Rotate Split",
            WindowChord::DismissPopup => "Dismiss Notification",
        });
    }
    match keys::window::clipboard(mac, mods, press)? {
        Clip::Copy => Some("Copy"),
        Clip::Paste => Some("Paste"),
    }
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
            (&key("z".into()), &key("z".into())),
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
            (&key("p".into()), &key("p".into())),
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
            (&key("z".into()), &key("z".into())),
            &[custom]
        )
        .1,
        "pane.zoom_toggle"
    );
    let custom = serde_json::json!({"default":false,"chord":"cmd+v","action":"pane.zoom_toggle"});
    assert_eq!(
        describe(
            true,
            cmd,
            Some("cmd+v"),
            Some("cmd+v"),
            (&key("v".into()), &key("v".into())),
            &[custom]
        )
        .1,
        "Paste"
    );
    let custom =
        serde_json::json!({"default":false,"chord":"alt+cmd+v","action":"pane.zoom_toggle"});
    assert_eq!(
        describe(
            true,
            cmd | ModifiersState::ALT,
            Some("alt+cmd+√"),
            Some("alt+cmd+v"),
            (&key("√".into()), &key("v".into())),
            &[custom]
        )
        .1,
        "pane.zoom_toggle"
    );
    let tab = Key::Named(NamedKey::Tab);
    assert_eq!(
        describe(
            true,
            cmd,
            Some("cmd+tab"),
            Some("cmd+tab"),
            (&tab, &tab),
            &[]
        )
        .1,
        "Taken by macOS"
    );
    assert_ne!(
        describe(
            false,
            cmd,
            Some("cmd+tab"),
            Some("cmd+tab"),
            (&tab, &tab),
            &[]
        )
        .1,
        "Taken by macOS"
    );
}
