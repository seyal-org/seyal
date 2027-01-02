//! Changes to a person's own keys in the edit history: a shortcut bound, removed or reset, a
//! shortcut style, or keys brought from a file are each one step of Undo and Redo. The step
//! holds the keys (and the prefix setting) from before and after, and is refused when the keys
//! have changed since.

use crate::workspace::keys::Own;

use super::*;

#[derive(Clone, PartialEq)]
struct State {
    own: Own,
    prefix: String,
    server: bool,
}

fn read(rt: &Runtime) -> State {
    let (own, prefix) = rt.keys_state();
    State {
        own,
        prefix,
        server: rt.setting_bool("keys.prefix_on_server"),
    }
}

pub(super) fn handles(method: &str) -> bool {
    label_of(method).is_some()
}

fn label_of(method: &str) -> Option<&'static str> {
    Some(match method {
        "keys.bind" => "Change Shortcut",
        "keys.unbind" => "Remove Shortcut",
        "keys.reset" => "Reset Keyboard Shortcuts",
        "keys.preset" => "Change Shortcut Style",
        "keys.import" => "Bring Your Keys",
        _ => return None,
    })
}

pub(super) struct Snapshot {
    label: &'static str,
    before: State,
}

impl Snapshot {
    pub(super) fn before(rt: &Runtime, method: &str) -> Option<Self> {
        Some(Self {
            label: label_of(method)?,
            before: read(rt),
        })
    }

    /// `None` when the call changed nothing (a plan, a dry run, a repeat).
    pub(super) fn inverse(self, rt: &Runtime) -> Option<Change> {
        let after = read(rt);
        (after != self.before).then_some(Change {
            label: self.label,
            expected: after,
            restore: self.before,
        })
    }
}

#[derive(Clone)]
pub(super) struct Change {
    label: &'static str,
    expected: State,
    restore: State,
}

impl Change {
    pub(super) fn label(&self) -> &'static str {
        self.label
    }

    pub(super) fn apply(mut self, rt: &Arc<Runtime>) -> Result<Self, ErrorBody> {
        if read(rt) != self.expected {
            return Err(stale("Your shortcuts"));
        }
        if self.restore.prefix != self.expected.prefix {
            rt.call(
                "settings.set",
                json!({"key": "keys.prefix", "value": self.restore.prefix}),
            )?;
        }
        if self.restore.server != self.expected.server {
            rt.call(
                "settings.set",
                json!({"key": "keys.prefix_on_server", "value": self.restore.server}),
            )?;
        }
        rt.restore_keys(self.restore.own.clone());
        std::mem::swap(&mut self.expected, &mut self.restore);
        Ok(self)
    }
}
