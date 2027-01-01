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
    /// The configured pointer to explicit diff paths.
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

    /// Absent and null leave the last payload alone. A new content list replaces it.
    /// Older declarations can load, but only ACP diff entries can report writes.
    fn paths(&self, update: &Value) -> Option<ReportedEdits> {
        if self.path_field != "/content/*/path" {
            return None;
        }
        let content = update.get("content")?.as_array()?;
        let mut out = ReportedEdits::default();
        for entry in content.iter().filter(|entry| entry["type"] == "diff") {
            let Some(path) = entry["path"].as_str().filter(|path| {
                !path.is_empty() && path.len() <= MAX_PATH && !path.chars().any(char::is_control)
            }) else {
                continue;
            };
            if out.paths.iter().any(|known| known == path) {
                continue;
            }
            if out.paths.len() == MAX_PATHS {
                out.incomplete = true;
                break;
            }
            out.paths.push(path.to_owned());
        }
        Some(out)
    }
}

#[derive(Default)]
pub(super) struct ReportedEdits {
    pub(super) paths: Vec<String>,
    pub(super) incomplete: bool,
}

#[derive(Default)]
struct ToolCall {
    kind_is_edit: Option<bool>,
    ever_edit: bool,
    declared: bool,
    complete: bool,
    edits: ReportedEdits,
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
    pub(super) fn take_edit_paths(&self, generation: u64, update: &mut Value) -> ReportedEdits {
        let event = update["sessionUpdate"].as_str().unwrap_or_default();
        if !matches!(event, "tool_call" | "tool_call_update") {
            return ReportedEdits::default();
        }
        let mut pending = self.pending_edits.lock().unwrap_or_else(|e| e.into_inner());
        if pending.generation != generation {
            pending.generation = generation;
            pending.calls.clear();
        }
        let kind = update["kind"].as_str().and_then(|kind| match kind {
            "edit" | "delete" | "move" => Some(true),
            "read" | "search" | "execute" | "think" | "fetch" | "switch_mode" | "other" => {
                Some(false)
            }
            _ => None,
        });
        let kind_present = update.get("kind").is_some();
        let id = update["toolCallId"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 256);
        let status = update["status"]
            .as_str()
            .filter(|status| matches!(*status, "pending" | "in_progress" | "completed" | "failed"));
        let edit = self.edit.as_ref();
        let declared = edit.is_some_and(|edit| event == edit.event);
        let mut private = kind != Some(false);
        let mut edits = ReportedEdits::default();
        if let Some(id) = id {
            if (event == "tool_call" || declared) && pending.calls.len() < MAX_CALLS {
                pending.calls.entry(id.to_owned()).or_default();
            }
            if let Some(call) = pending.calls.get_mut(id) {
                call.ever_edit |= kind == Some(true);
                let current_kind = if kind_present {
                    kind
                } else {
                    call.kind_is_edit
                };
                private = call.ever_edit || current_kind != Some(false);
                if !call.complete {
                    if current_kind != Some(true) {
                        call.edits = ReportedEdits::default();
                    }
                    call.kind_is_edit = current_kind;
                    call.declared |= declared;
                    if call.kind_is_edit == Some(true)
                        && let Some(replacement) = edit.and_then(|edit| edit.paths(update))
                    {
                        call.edits = replacement;
                    }
                    if let Some(status @ ("completed" | "failed")) = status {
                        call.complete = true;
                        if status == "completed" && call.declared && call.kind_is_edit == Some(true)
                        {
                            edits = std::mem::take(&mut call.edits);
                        } else {
                            call.edits = ReportedEdits::default();
                        }
                    }
                }
            } else if edit.is_some_and(|edit| edit.path_field == "/content/*/path")
                && pending.calls.len() == MAX_CALLS
                && kind != Some(false)
            {
                edits.incomplete = true;
            }
        }
        if private {
            *update = json!({
                "sessionUpdate": event, "toolCallId": id,
                "kind": update["kind"].as_str().filter(|_| kind.is_some()), "status": status,
            });
        }
        edits
    }
}
