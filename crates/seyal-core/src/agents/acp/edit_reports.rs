//! Correlate reported edit paths with completion of the same ACP tool call and turn.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Driver;

const MAX_CALLS: usize = 64;
const MAX_PATHS: usize = 8;
const MAX_PATH: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditReport {
    pub event: String,
    /// A JSON pointer to a path, or a path field on each array member.
    pub path_field: String,
}

impl EditReport {
    pub(super) fn valid(&self) -> bool {
        matches!(self.event.as_str(), "tool_call" | "tool_call_update")
            && self.path_field.starts_with('/')
            && self.path_field.len() <= 96
            && self
                .path_field
                .split('/')
                .filter(|token| *token == "*")
                .count()
                <= 1
            && self.path_field.split('/').skip(1).all(|token| {
                token == "*"
                    || (!token.is_empty()
                        && token
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)))
            })
    }

    /// Absent and null mean leave the previous locations alone. An empty collection
    /// replaces them, as it does in the ACP tool-call update.
    fn paths(&self, update: &Value) -> Option<Vec<String>> {
        let mut out = Vec::new();
        let mut add = |value: &Value| {
            if let Some(path) = value.as_str().filter(|p| {
                !p.is_empty() && p.len() <= MAX_PATH && !p.chars().any(char::is_control)
            }) && !out.iter().any(|known| known == path)
            {
                out.push(path.to_owned());
            }
        };
        if let Some((array, field)) = self.path_field.split_once("/*") {
            let raw = update.pointer(array).filter(|v| !v.is_null())?;
            if let Some(items) = raw.as_array() {
                for path in items
                    .iter()
                    .take(MAX_PATHS)
                    .filter_map(|item| item.pointer(field))
                {
                    add(path);
                }
            }
        } else {
            add(update.pointer(&self.path_field).filter(|v| !v.is_null())?);
        }
        Some(out)
    }
}

#[derive(Default)]
struct ToolCall {
    kind_is_edit: Option<bool>,
    declared: bool,
    complete: bool,
    paths: Vec<String>,
}

#[derive(Default)]
pub(super) struct PendingEdits {
    generation: u64,
    // Keep settled IDs to prevent replays from sampling a later write. New calls beyond
    // the cap cannot establish evidence during this generation.
    calls: BTreeMap<String, ToolCall>,
}

impl Driver {
    /// Retain only routing metadata when publishing edit updates to clients and the run log.
    pub(super) fn take_edit_paths(&self, generation: u64, update: &mut Value) -> Vec<String> {
        let Some((edit, pending)) = &self.edits else {
            return Vec::new();
        };
        let event = update["sessionUpdate"].as_str().unwrap_or_default();
        if !matches!(event, "tool_call" | "tool_call_update") {
            return Vec::new();
        }
        let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
        if pending.generation != generation {
            pending.generation = generation;
            pending.calls.clear();
        }
        let kind = update["kind"]
            .as_str()
            .map(|kind| matches!(kind, "edit" | "delete" | "move"));
        let id = update["toolCallId"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 256);
        let mut private = kind == Some(true);
        let mut paths = Vec::new();
        let mut recognized = false;
        if let Some(id) = id {
            if (event == "tool_call" || event == edit.event)
                && pending.calls.len() < MAX_CALLS
                && !pending.calls.contains_key(id)
            {
                pending.calls.insert(id.to_owned(), ToolCall::default());
            }
            if let Some(call) = pending.calls.get_mut(id) {
                recognized = true;
                private |= call.kind_is_edit == Some(true);
                if !call.complete {
                    call.kind_is_edit = kind.or(call.kind_is_edit);
                    call.declared |= event == edit.event;
                    if let Some(replacement) = edit.paths(update) {
                        call.paths = replacement;
                    }
                    if let Some(status @ ("completed" | "failed")) = update["status"].as_str() {
                        call.complete = true;
                        if status == "completed" && call.declared && call.kind_is_edit == Some(true)
                        {
                            paths = std::mem::take(&mut call.paths);
                        } else {
                            call.paths.clear();
                        }
                    }
                }
            }
        }
        if private {
            *update = json!({
                "sessionUpdate": update["sessionUpdate"], "toolCallId": update["toolCallId"],
                "kind": update["kind"], "status": update["status"],
            });
        } else if !recognized
            && event == "tool_call_update"
            && kind.is_none()
            && let Some(fields) = update.as_object_mut()
        {
            // A bare update without a matching start may still contain edit content.
            // Keep its structured metadata and drop free-form payloads.
            for field in ["content", "rawInput", "rawOutput", "title"] {
                fields.remove(field);
            }
        }
        paths
    }
}
