//! The window's side of the prefix (I10.5, I10.6, I10.8): after the prefix the next key is a
//! binding, the prefix again (the program gets it) or nothing (it is not typed into the shell),
//! and a pane that runs tmux, or a server, keeps the prefix for itself. The decisions are in
//! `keys::prefix`; this applies them to the window.

use super::*;
use crate::app::keys::prefix::{self, Unbound};

/// Something that happens while the window waits for the key after the prefix.
pub(crate) enum Interrupt {
    Click,
    FocusLost,
    /// Composed text: dead keys, an input method.
    Text(String),
    Key {
        repeat: bool,
        chord: Option<String>,
        /// A copy or paste chord.
        clipboard: bool,
    },
}

impl App {
    /// Turns what the key table answered into what the window does; `None` means the key is
    /// consumed and typed nowhere. `waiting` is the prefix
    /// already pressed, `candidate` the chord looked up (prefix and key).
    pub(super) fn prefix_gate(
        &mut self,
        waiting: Option<&str>,
        step: KeySequenceStep,
        candidate: Option<&str>,
    ) -> Option<KeySequenceStep> {
        Some(match (waiting, step) {
            (None, KeySequenceStep::Prefix(p)) => {
                // Settings changed since the bindings were read (the wait, the prefix keys) count now.
                if let Some(list) = self.read_answer("keys.list", json!({})) {
                    prefix::remember(&list);
                }
                if prefix::is_prefix(&p) && self.pane_keeps_prefix() {
                    KeySequenceStep::None
                } else {
                    prefix::started_in(&self.focused, &self.tab);
                    KeySequenceStep::Prefix(p)
                }
            }
            (Some(wait), KeySequenceStep::None) => {
                let key = candidate
                    .and_then(|c| c.strip_prefix(wait))
                    .map_or("", str::trim);
                // A symbol typed with Shift is bound without it.
                if let Some(alt) = prefix::without_shift_for_symbol(key) {
                    let step = key_sequence_step(&self.user_bindings, &format!("{wait} {alt}"));
                    if !matches!(step, KeySequenceStep::None) {
                        return Some(step);
                    }
                }
                match prefix::unbound(wait, key) {
                    Unbound::ToProgram => KeySequenceStep::None,
                    Unbound::Swallow => {
                        // Holding the key repeats it: the repeats are swallowed too.
                        prefix::swallowed(Some(key.to_owned()));
                        self.result = Some((prefix::unbound_text(key), Instant::now()));
                        return None;
                    }
                }
            }
            (_, step) => step,
        })
    }

    /// The window-close binding (prefix and `d`): the window closes and its terminals stay in the
    /// service. A window that hosts its own runtime asks first, as its close button does.
    pub(crate) fn close_this_window(&mut self) {
        self.revert_open_preview();
        if self.rt.is_remote() {
            self.close_window = true;
            self.force_dirty = true;
        } else {
            self.request_quit(quit::Verb::Close);
        }
    }

    /// Whether the program in the focused pane wants the prefix: tmux on this Mac, or a
    /// connection when the person chose to send the prefix to servers.
    fn pane_keeps_prefix(&mut self) -> bool {
        let Some(session) = self.active_session().map(str::to_owned) else {
            return false;
        };
        // `front` is the program in front even when it is the pane's first process (a pane
        // started directly as tmux, or as Seyal's own connection to a server).
        let front = self
            .rt
            .call("session.foreground", json!({"session": session}))
            .ok()
            .and_then(|v| {
                v["front"]
                    .as_str()
                    .or_else(|| v["name"].as_str())
                    .map(str::to_owned)
            });
        if front.is_none() {
            return false;
        }
        let programs = self.call("settings.get", json!({"key": "keys.prefix_programs"}))["value"]
            .as_str()
            .unwrap_or("tmux")
            .to_owned();
        let on_server =
            self.call("settings.get", json!({"key": "keys.prefix_on_server"}))["value"] == true;
        prefix::program_wants_prefix(front.as_deref(), &programs, on_server)
    }

    /// Ends the wait for the next key, if there is one. True when there was one.
    pub(crate) fn prefix_cancel(&mut self) -> bool {
        if self.pending_key_sequence.take().is_none() {
            return false;
        }
        self.result = None;
        self.force_dirty = true;
        true
    }

    /// Ends the wait when the person has moved on: a card or list is open, or the pane or tab is
    /// not the one the prefix was pressed in.
    fn prefix_context_changed(&self) -> bool {
        self.pending_key_sequence.is_some()
            && (self.overlay != Overlay::None || prefix::moved_from(&self.focused, &self.tab))
    }

    /// What the window does with an event while it waits for the key after the prefix. True
    /// when the event is consumed (it is not typed into the shell).
    pub(crate) fn prefix_event(&mut self, e: &winit::event::WindowEvent) -> bool {
        use winit::event::{ElementState, Ime, WindowEvent};
        let what = match e {
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } => Interrupt::Click,
            WindowEvent::Focused(false) => Interrupt::FocusLost,
            WindowEvent::Ime(Ime::Commit(t)) => Interrupt::Text(t.clone()),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let pressed = press_of(&event.logical_key);
                let mods = commands::mods_of(self.modifiers);
                Interrupt::Key {
                    repeat: event.repeat,
                    chord: key_chord(&event.logical_key, self.modifiers),
                    clipboard: keys::window::clipboard(keys::window::MAC, mods, pressed).is_some(),
                }
            }
            _ => return false,
        };
        self.prefix_interrupt(what)
    }

    pub(crate) fn prefix_interrupt(&mut self, what: Interrupt) -> bool {
        match what {
            Interrupt::Click | Interrupt::FocusLost => {
                self.prefix_cancel();
                false
            }
            // One composed character (a dead key, an accent) is the next key. Anything longer is
            // text: it ends the wait and is typed, never swallowed.
            Interrupt::Text(text) => {
                if self.pending_key_sequence.is_none() {
                    return false;
                }
                if text.chars().count() == 1 {
                    let key = WinitKey::Character(text.as_str().into());
                    self.handle_key(&KeyInput {
                        logical: key.clone(),
                        bare: key,
                        text: Some(text),
                        repeat: false,
                    });
                    true
                } else {
                    self.prefix_cancel();
                    false
                }
            }
            Interrupt::Key {
                repeat: true,
                chord,
                ..
            } => chord.is_some_and(|c| prefix::is_swallowed(&c)),
            Interrupt::Key { clipboard, .. } => {
                prefix::swallowed(None);
                if self.prefix_context_changed()
                    || (clipboard && self.pending_key_sequence.is_some())
                {
                    self.prefix_cancel();
                }
                false
            }
        }
    }

    /// After half a second of waiting, lists the keys that can follow; clears the list when the
    /// sequence is over.
    pub(crate) fn prefix_hint(&mut self, now: Instant) {
        let shown = self
            .result
            .as_ref()
            .is_some_and(|(text, _)| text.starts_with(prefix::HINT_MARK));
        if self.prefix_context_changed() {
            self.prefix_cancel();
        }
        match self.pending_key_sequence.clone() {
            Some((pending, at)) if now.saturating_duration_since(at) >= prefix::HINT_AFTER => {
                if !shown {
                    // Held for as long as the window waits: a result is dropped after 2 s counted
                    // from its start, and a start in the future never reaches it.
                    let held = now + std::time::Duration::from_secs(3600);
                    self.result = Some((prefix::hint_text(&self.user_bindings, &pending), held));
                    self.force_dirty = true;
                }
            }
            Some(_) => {}
            None if shown => {
                self.result = None;
                self.force_dirty = true;
            }
            None => {}
        }
    }
}

#[cfg(test)]
#[path = "prefix_gate_tests.rs"]
mod prefix_gate_tests;

#[cfg(test)]
#[path = "prefix_keys_tests.rs"]
mod prefix_keys_tests;
