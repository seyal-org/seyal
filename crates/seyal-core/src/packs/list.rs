//! `packs.list`: what packs exist and in what state.

use serde_json::{Value, json};

use super::{PACKS, PackState, setting_key};
use crate::runtime::{ActionSpec, CallResult, Runtime};

pub(crate) const SPECS: &[ActionSpec] = &[ActionSpec {
    name: "packs.list",
    description: "The packs (feature groups a person can switch off): id, title, description, setting, state (off, idle or running), requires, default state, live object count, health and whether an administrator locked it. A person switches one with settings.set on packs.<id>",
    scope: "read",
    params: "{}",
}];

impl Runtime {
    pub(crate) fn packs_list(&self) -> CallResult {
        let rows: Vec<Value> = PACKS
            .iter()
            .map(|p| {
                let on = self.pack_state(p.id) == PackState::On;
                let hooks = self.packs.get(p.id);
                let live = hooks.map_or(0, |h| h.live_objects().len());
                let state = match (on, live) {
                    (false, _) => "off",
                    (true, 0) => "idle",
                    (true, _) => "running",
                };
                let mut row = json!({
                    "id": p.id,
                    "title": p.title,
                    "description": p.description,
                    "setting": setting_key(p.id),
                    "state": state,
                    "default_state": p.default_state.as_str(),
                    "requires": p.requires,
                    "live_objects": live,
                    "store_health": hooks
                        .and_then(|h| h.health())
                        .unwrap_or_else(|| json!("not_reported")),
                    // An administrator lock (a later feature) sits above the person's setting.
                    "locked": false,
                });
                if let Some(l) = self.device_policy.lock(&setting_key(p.id)) {
                    row["locked"] = json!(true);
                    row["locked_by"] = json!(l.by);
                }
                row
            })
            .collect();
        Ok(json!({"packs": rows}))
    }
}
