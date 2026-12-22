//! Switching state and the refusal for a pack that is off (the settings side of `packs`).

use std::sync::Arc;

use serde_json::json;

use super::{PackState, setting_key};
use crate::runtime::Runtime;

impl Runtime {
    /// Whether pack `id` is switched on, read from its `packs.<id>` setting. An id with no row in
    /// the table is on (nothing refuses what no pack owns).
    pub(crate) fn pack_state(&self, id: &str) -> PackState {
        let on = super::pack(id).is_none_or(|p| {
            self.settings
                .locked()
                .get(&setting_key(id))
                .and_then(|v| v.as_str().map(|s| s == "on"))
                .unwrap_or(p.default_state == PackState::On)
        });
        if on { PackState::On } else { PackState::Off }
    }

    /// A `packs.<id>` setting changed (set, reset or a held config-file change approved): tell
    /// clients to refresh. Other keys do nothing.
    pub(crate) fn pack_setting_changed(self: &Arc<Self>, key: &str) {
        let Some(id) = key.strip_prefix("packs.").and_then(super::pack) else {
            return;
        };
        self.emit(
            "pack.changed",
            json!({"pack": id.id, "state": self.pack_state(id.id).as_str()}),
        );
    }
}
