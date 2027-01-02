//! The window's side of the prefix (I10.5, I10.6, I10.8): after the prefix the next key is a
//! binding, the prefix again (the program gets it) or nothing (it is not typed into the shell),
//! and a pane that runs tmux, or a server, keeps the prefix for itself. The decisions are in
//! `keys::prefix`; this applies them to the window.

use super::*;
use crate::app::keys::prefix::{self, Unbound};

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
                if prefix::is_prefix(&p) && self.pane_keeps_prefix() {
                    KeySequenceStep::None
                } else {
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
        let front = self
            .rt
            .call("session.foreground", json!({"session": session}))
            .ok()
            .filter(|v| v["running"] == true)
            .and_then(|v| v["name"].as_str().map(str::to_owned));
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

    /// After half a second of waiting, lists the keys that can follow; clears the list when the
    /// sequence is over.
    pub(crate) fn prefix_hint(&mut self, now: Instant) {
        let shown = self
            .result
            .as_ref()
            .is_some_and(|(text, _)| text.starts_with(prefix::HINT_MARK));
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
