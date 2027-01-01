//! The Core actions for recently closed panes and tabs.

use std::{cell::RefCell, collections::HashSet};

use super::closed_store::{KEEP_MS, PaneInfo, Record, timestamp_ms};
use super::*;
use crate::access::{self, Caller};

thread_local! {
    static REVIEWED_CLOSE: RefCell<Option<Value>> = const { RefCell::new(None) };
}

impl Runtime {
    /// Capture before the close ends the sessions and their provider identities. For a pane
    /// close, its old tree contains opaque sibling IDs but only the closed pane has metadata.
    pub(super) fn capture_close(&self, method: &str, params: &Value) -> Vec<Record> {
        let target = match method {
            "pane.close" | "pane.close_others" => params["pane"].as_str(),
            "tab.close" | "tab.close_others" => params["tab"].as_str(),
            "workspace.close" => params["workspace"].as_str(),
            _ => None,
        };
        let Some(target) = target else {
            return Vec::new();
        };
        let pane_close = matches!(method, "pane.close" | "pane.close_others");
        let closed_at_ms = timestamp_ms();
        let captured = {
            let model = self.model.locked();
            let target_tab = if pane_close {
                model.tab_id_of_pane(target)
            } else {
                Some(target.to_owned())
            };
            let workspace = model.workspaces.iter().find(|workspace| {
                if method == "workspace.close" {
                    workspace.id == target
                } else {
                    workspace
                        .tabs
                        .iter()
                        .any(|tab| Some(&tab.id) == target_tab.as_ref())
                }
            });
            let Some(workspace) = workspace else {
                return Vec::new();
            };
            let mut captured = Vec::new();
            for (index, tab) in workspace.tabs.iter().enumerate() {
                let target_matches = Some(&tab.id) == target_tab.as_ref();
                let close_tab = match method {
                    "tab.close_others" => !target_matches,
                    "workspace.close" => true,
                    _ => target_matches,
                };
                let Some(root) = tab.root.as_ref().filter(|_| close_tab) else {
                    continue;
                };
                let mut ids = Vec::new();
                root.panes(&mut ids);
                if pane_close {
                    ids.retain(|id| (id == target) == (method == "pane.close"));
                }
                let panes = ids
                    .iter()
                    .filter_map(|id| model.panes.iter().find(|pane| &pane.id == id).cloned())
                    .collect::<Vec<_>>();
                let record = Record {
                    id: 0,
                    closed_at_ms,
                    expires_at_ms: closed_at_ms.saturating_add(KEEP_MS),
                    kind: if pane_close { "pane" } else { "tab" }.into(),
                    workspace: Some(workspace.id.clone()),
                    workspace_name: Some(workspace.name.clone()),
                    tab: tab.id.clone(),
                    tab_name: tab.name.clone(),
                    tab_index: Some(index),
                    layout: Some(root.clone()),
                    closed_panes: ids,
                    panes: Vec::new(),
                };
                if pane_close {
                    captured.extend(panes.into_iter().map(|pane| {
                        let mut one = record.clone();
                        one.closed_panes = vec![pane.id.clone()];
                        (one, vec![pane])
                    }));
                } else if !panes.is_empty() {
                    captured.push((record, panes));
                }
            }
            captured
        };
        captured
            .into_iter()
            .map(|(mut record, panes)| {
                record.panes = panes.iter().map(|pane| self.pane_info(pane)).collect();
                record
            })
            .collect()
    }

    pub(super) fn maintain_closed_store(&self) {
        self.closed_store.flush();
        if let Some(message) = self.closed_store.take_notice() {
            self.emit("closed.storage_warning", json!({"message": message}));
        }
    }

    fn closed_visible(&self, caller: &Caller, record: &Record) -> bool {
        if access::acts_for_person(caller) {
            return true;
        }
        if caller.remote_grant.is_some() || caller.kube_contexts.is_some() {
            return false;
        }
        let panes = record.closed().collect::<Vec<_>>();
        !panes.is_empty()
            && panes.len() == record.closed_panes.len()
            && panes.into_iter().all(|pane| {
                let in_scope = caller
                    .panes
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&pane.id))
                    && caller.sessions.as_ref().is_none_or(|ids| {
                        pane.session
                            .as_ref()
                            .is_some_and(|session| ids.contains(session))
                    });
                let pane_or_session = caller.panes.is_some() || caller.sessions.is_some();
                let host_in_scope = match &pane.saved_host_id {
                    Some(host) => caller.hosts.as_ref().is_some_and(|ids| ids.contains(host)),
                    None => caller.hosts.is_none(),
                };
                pane_or_session && in_scope && host_in_scope
            })
    }

    pub(super) fn closed_list(&self) -> Value {
        self.expire_closed();
        let caller = access::current();
        let person = access::acts_for_person(&caller);
        let items = self.closed_store.list().iter()
            .filter(|record| self.closed_visible(&caller, record))
            .map(|record| {
                let live = self.live_closed(record);
                let shell_count = record.closed().filter(|pane| {
                    match &pane.saved_host_id {
                        Some(id) => self.reopen_host_profile(id).is_err(),
                        None => !can_resume_conversation(pane),
                    }
                }).count();
                let held = self.running_closed(record);
                let reconnect = record.closed().any(|pane| pane.saved_host_id.as_deref()
                    .is_some_and(|id| self.reopen_host_profile(id).is_ok())
                    && !held.iter().any(|entry| entry.pane.id == pane.id));
                let restore = if live.is_some() {
                    "as it was"
                } else if record.closed_panes.len() > 1 {
                    if record.closed_panes.len() == shell_count { "same layout, new shells" } else { "its layout" }
                } else if reconnect {
                    "connects again"
                } else if shell_count == 0 {
                    "its conversation"
                } else {
                    "a new shell"
                };
                let name = if record.kind == "tab" {
                    record.tab_name.as_str()
                } else {
                    record.closed().next().map_or(record.tab_name.as_str(), |pane| pane.title.as_str())
                };
                let panes = record.closed().map(|pane| {
                    // Restricted requests cannot infer unrelated sibling or provider data.
                    if person { json!(pane) } else { json!({"id": pane.id, "title": pane.title}) }
                }).collect::<Vec<_>>();
                let unavailable = if !person && live.is_none() {
                    Some("Ask the person to reopen this item.")
                } else {
                    None
                };
                json!({
                    "id": record.id.to_string(), "kind": record.kind, "name": name,
                    "tab": person.then_some(&record.tab),
                    "workspace": person.then_some(&record.workspace),
                    "workspace_name": person.then_some(&record.workspace_name),
                    "pane_count": record.closed_panes.len(), "panes": panes,
                    "layout": person.then_some(&record.layout), "restore": restore,
                    "closed_at_ms": record.closed_at_ms,
                    "remaining_secs": record.expires_at_ms.saturating_sub(timestamp_ms()) / 1000,
                    "live_remaining_secs": live.map_or(0, |duration| duration.as_millis().div_ceil(1000)),
                    "reconnect_required": reconnect, "unavailable": unavailable,
                })
            }).collect::<Vec<_>>();
        json!({"items": items})
    }

    pub(super) fn closed_reopen_last(self: &Arc<Self>, confirm: bool) -> CallResult {
        let caller = access::current();
        let record = self
            .closed_store
            .list()
            .into_iter()
            .find(|record| self.closed_visible(&caller, record))
            .ok_or_else(closed_missing)?;
        self.closed_reopen(record.id, confirm)
    }

    pub(super) fn closed_reopen(self: &Arc<Self>, id: u64, confirm: bool) -> CallResult {
        let gate = self.edit_guard("pane.reopen");
        if let Some(reviewed) = REVIEWED_CLOSE.with(RefCell::take)
            && self.closed_approval_target("closed.reopen", &json!({"id":id.to_string()}))?
                != reviewed
        {
            return Err(err(
                "mutated",
                "The recently closed item or its saved hosts changed. Ask for approval again.",
            ));
        }
        let caller = access::current();
        let person = access::acts_for_person(&caller);
        let record = self
            .closed_store
            .list()
            .into_iter()
            .find(|record| record.id == id && self.closed_visible(&caller, record))
            .ok_or_else(closed_missing)?;
        self.refuse_layout_if_handed_off()?;
        self.expire_closed();
        let record = self
            .closed_store
            .claim(record.id)
            .map_err(|why| err("not_found", why.to_string()))?;
        let result = match self.reopen_live_closed(&record, person) {
            Ok(Some(restored)) => {
                let placed = !crate::agents::lifecycle::placement_refused(&restored);
                self.closed_store.finish_reopen(record.id, placed);
                if placed {
                    self.forget_closed_edit(record.id);
                }
                return Ok(restored);
            }
            Ok(None) if person => self.restore_ended_closed(&record, confirm, gate),
            Ok(None) => Err(err(
                "denied",
                "Ask the person to reopen this ended item from Recently Closed.",
            )),
            Err(error) => Err(error),
        };
        let _gate = self.edit_guard("pane.reopen");
        self.closed_store.finish_reopen(record.id, result.is_ok());
        if result.is_ok() {
            self.forget_closed_edit(record.id);
        }
        result
    }

    pub(super) fn reopen_host_profile(
        &self,
        id: &str,
    ) -> Result<crate::remote::profile::Profile, ErrorBody> {
        self.pack_gate("remote.open_session")
            .map_err(|_| err("disabled", "The Remote pack is off."))?;
        self.closed_host_profile(id)
    }

    pub(crate) fn with_reviewed_close<T>(&self, shown: Value, call: impl FnOnce() -> T) -> T {
        struct Restore(Option<Value>);
        impl Drop for Restore {
            fn drop(&mut self) {
                REVIEWED_CLOSE.with(|reviewed| reviewed.replace(self.0.take()));
            }
        }
        let _restore = Restore(REVIEWED_CLOSE.with(|reviewed| reviewed.replace(Some(shown))));
        call()
    }

    /// Approval cards bind an explicit item and the routes the person reviewed. The request
    /// is kept in memory, so the same ID in a later service cannot consume this approval.
    pub(crate) fn closed_approval_target(&self, method: &str, args: &Value) -> CallResult {
        if method == "closed.reopen_last" {
            return Err(err(
                "invalid_params",
                "Approve a specific item. Use closed.list and request closed.reopen with its ID.",
            ));
        }
        let caller = access::current();
        let id = args["id"].as_str().and_then(|id| id.parse::<u64>().ok());
        let record = self
            .closed_store
            .list()
            .into_iter()
            .find(|record| Some(record.id) == id && self.closed_visible(&caller, record))
            .ok_or_else(closed_missing)?;
        let mut hosts = Vec::new();
        for pane in record.closed() {
            if let Some(id) = &pane.saved_host_id {
                let profile = match self.reopen_host_profile(id) {
                    Ok(profile) => profile,
                    Err(error) if matches!(error.code.as_str(), "not_found" | "disabled") => {
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                use sha2::{Digest, Sha256};
                // census: helper
                let argv =
                    serde_json::to_vec(&crate::remote::ssh::pane_argv(&profile)).map_err(|_| {
                        err(
                            "internal",
                            "Cannot review the saved connection. Edit its profile and retry.",
                        )
                    })?;
                hosts.push(json!({
                    "id": id, "name": profile.label,
                    "endpoint": crate::remote::ssh::destination(&profile), "port": profile.port,
                    "via": profile.proxy_jump, "forward_agent": profile.forward_agent,
                    "launch_fingerprint": format!("{:x}", Sha256::digest(argv)),
                }));
            }
        }
        Ok(json!({"id": record.id.to_string(), "name": record.tab_name, "hosts": hosts}))
    }

    pub(super) fn forget_reopened_close(&self, result: &Value) {
        let pane_ids = result["panes"]
            .as_array()
            .map(|panes| {
                panes
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<HashSet<_>>()
            })
            .unwrap_or_else(|| result["pane"].as_str().into_iter().collect());
        for record in self.closed_store.list() {
            if !record.closed_panes.is_empty()
                && record
                    .closed_panes
                    .iter()
                    .all(|id| pane_ids.contains(id.as_str()))
                && self.closed_store.take(record.id).is_ok()
            {
                self.forget_closed_edit(record.id);
            }
        }
    }
}

pub(super) fn can_resume_conversation(pane: &PaneInfo) -> bool {
    pane.agent_kind.is_some() && pane.agent_name.is_some() && pane.provider_session.is_some()
}

fn closed_missing() -> ErrorBody {
    err(
        "not_found",
        "No matching recently closed item. Refresh Recently Closed.",
    )
}
