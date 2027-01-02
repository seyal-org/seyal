//! Switching state and the refusal for a pack that is off (the settings side of `packs`).

use std::sync::Arc;

use serde_json::json;

use super::{PackState, setting_key};
use crate::{
    proto::ErrorBody,
    runtime::{Runtime, err},
};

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

    pub(crate) fn teamwork_epoch(&self) -> u64 {
        self.teamwork_epoch
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// What pack `id` is running now (empty for a pack not moved onto hooks yet).
    pub(crate) fn pack_live_objects(&self, id: &str) -> Vec<serde_json::Value> {
        self.packs
            .get(id)
            .map(|h| h.live_objects())
            .unwrap_or_default()
    }

    /// A `packs.<id>` setting changed (set, reset or a held config-file change approved): tell
    /// clients to refresh. Other keys do nothing.
    pub(crate) fn pack_setting_changed(self: &Arc<Self>, key: &str) {
        // Turning run history off erases what waiting messages left on disk at once.
        if key == "runs.enabled" {
            self.persist_waiting();
        }
        let Some(id) = key.strip_prefix("packs.").and_then(super::pack) else {
            return;
        };
        let state = self.pack_state(id.id);
        if id.id == "teamwork" {
            self.teamwork_epoch
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        }
        // Turning it off stops what it runs through its own shutdown path (the one service
        // shutdown uses); a person confirmed that, or it held nothing.
        if state == PackState::Off
            && let Some(h) = self.packs.get(id.id)
        {
            if id.id == "teamwork" {
                // No Teamwork delivery or watcher may silently resume if the person turns the
                // pack back on before a background tick observes the off state.
                self.suspend_teamwork_tasks();
            }
            crate::runtime::state::contain(self, id.id, || h.shutdown());
        }
        self.emit(
            "pack.changed",
            json!({"pack": id.id, "state": state.as_str()}),
        );
    }
}

/// The refusal for an action of pack `id` while it is off. The code is the stable `disabled`; the
/// machine-readable detail rides at the end of the message as one JSON object (the wire error has
/// no detail field), read back with [`refusal_detail`].
pub(crate) fn refusal(id: &str) -> ErrorBody {
    let title = super::pack(id).map_or(id, |p| p.title);
    let detail = json!({"pack": id, "reason": "pack_off", "can_enable_by": "person"});
    err(
        "disabled",
        format!("the {title} pack is off; a person can turn it on (setting packs.{id}) {detail}"),
    )
}

/// The machine-readable detail of a pack refusal, if `e` is one.
pub fn refusal_detail(e: &ErrorBody) -> Option<serde_json::Value> {
    if e.code != "disabled" {
        return None;
    }
    let at = e.message.rfind(" {")?;
    let v: serde_json::Value = serde_json::from_str(&e.message[at + 1..]).ok()?;
    (v["reason"] == "pack_off").then_some(v)
}

impl Runtime {
    /// Refuses `method` when its pack is off. Runs first in every call, before parameters are
    /// read, and again whenever an approved or scheduled call is executed (both go through
    /// `Runtime::call`), so a pack switched off after approval or scheduling refuses.
    pub(crate) fn pack_gate(&self, method: &str) -> Result<(), ErrorBody> {
        match super::owner_of(method) {
            Some(super::Owner::Pack(id)) if self.pack_state(id) == PackState::Off => {
                Err(self.pack_lock_refusal(id).unwrap_or_else(|| refusal(id)))
            }
            _ => Ok(()),
        }
    }

    /// The `locked` refusal when device policy forces pack `id` off.
    pub(crate) fn pack_lock_refusal(&self, id: &str) -> Option<ErrorBody> {
        let title = super::pack(id).map_or(id, |p| p.title);
        self.device_policy
            .refusal(&setting_key(id), &format!("the {title} pack"))
    }

    /// Whether `key` may become `new` now: a pack is not turned off while an enabled pack
    /// requires it, nor on while one it requires is off. Other keys pass.
    pub(crate) fn pack_switch_allowed(
        &self,
        key: &str,
        new: &str,
        confirm: bool,
    ) -> Result<(), ErrorBody> {
        self.check_pack_switch(key, new, confirm)?;
        if key == "packs.teamwork" && new == "off" && confirm {
            // Freeze task intents before stopping the worker.
            self.suspend_teamwork_tasks();
        }
        Ok(())
    }

    /// Pure preflight, shared with the history batch so all settings are checked first.
    pub(crate) fn check_pack_switch(
        &self,
        key: &str,
        new: &str,
        confirm: bool,
    ) -> Result<(), ErrorBody> {
        let Some(def) = key.strip_prefix("packs.").and_then(super::pack) else {
            return Ok(());
        };
        if new == "off" {
            let live = self.pack_live_objects(def.id);
            if !live.is_empty() && !confirm && self.pack_state(def.id) == PackState::On {
                return Err(err(
                    "confirm_required",
                    format!(
                        "{key} holds {} live object(s) that turning it off stops: {}; repeat with confirm:true",
                        live.len(),
                        json!(live)
                    ),
                ));
            }
            let dependants = super::dependants(super::PACKS, def.id, |p| {
                self.pack_state(p) == PackState::On
            });
            if !dependants.is_empty() {
                return Err(err(
                    "conflict",
                    format!(
                        "{} is required by {}; turn those off first",
                        key,
                        dependants.join(", ")
                    ),
                ));
            }
        } else if let Some(r) = def
            .requires
            .iter()
            .find(|r| self.pack_state(r) == PackState::Off)
        {
            return Err(err(
                "conflict",
                format!("{key} needs the {r} pack, which is off; turn packs.{r} on first"),
            ));
        }
        Ok(())
    }
}
