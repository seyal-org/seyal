//! Changes for one agent, opened from its row: the window's side of
//! [`AgentChanges`](super::super::panels::AgentChanges).

use super::*;
use crate::app::confirm::{Confirm, Rich};
use crate::app::panels::{AgentChanges, ChangedFile, Changes, RunEvidence};

pub(super) fn run_prune_confirmation(run_id: &str, digest: &str, count: usize) -> Confirm {
    Confirm {
        title: "Prune retained run evidence?".into(),
        subject: run_id.to_owned(),
        detail: format!(
            "This preview removes retained evidence for {count} run{}.",
            if count == 1 { "" } else { "s" }
        ),
        agents: None,
        action: "run.prune".into(),
        params: json!({"run_id":run_id,"digest":digest}),
        label: "Prune".into(),
        focus: 0,
        remember: None,
        dont_ask: false,
        // Core accepts only the exact preview digest retained here. This card supplies the
        // second human confirmation and does not put the digest in a text field.
        confirm_value: None,
        rich: Some(Rich {
            lead: "Review the exact retained run evidence selected by Core.".into(),
            rows: vec![
                ("Run".into(), run_id.into()),
                ("Affected runs".into(), count.to_string()),
                ("Preview".into(), digest.into()),
            ],
            note: Some("Worktrees and branches are never removed.".into()),
            typed: None,
        }),
    }
}

impl App {
    pub(in crate::app) fn toggle_selected_run_pin(&mut self) {
        let Some(run_id) = self
            .panels
            .act_rows()
            .get(self.panels.act_sel)
            .and_then(|row| row.run_id.clone())
        else {
            return;
        };
        let Some(run) = self
            .panels
            .activity
            .runs
            .iter()
            .find(|run| run.run_id == run_id)
        else {
            return;
        };
        let pinned = !run.pinned;
        let result = self.call("run.pin", json!({"run_id":run_id,"pinned":pinned}));
        if result.get("error").is_some() {
            self.note_action_result("run.pin", &result);
            return;
        }
        if let Some(run) = self
            .panels
            .activity
            .runs
            .iter_mut()
            .find(|run| run.run_id == run_id)
        {
            run.pinned = pinned;
        }
        self.force_dirty = true;
    }

    pub(in crate::app) fn preview_selected_run_prune(&mut self) {
        let Some(run_id) = self
            .panels
            .act_rows()
            .get(self.panels.act_sel)
            .and_then(|row| row.run_id.clone())
        else {
            return;
        };
        let preview = self.call("run.prune", json!({"run_id":run_id}));
        if preview.get("error").is_some() {
            self.note_action_result("run.prune", &preview);
            return;
        }
        let Some(digest) = preview["digest"].as_str() else {
            return;
        };
        let count = preview["run_ids"].as_array().map_or(1, Vec::len);
        self.confirm = Some(run_prune_confirmation(&run_id, digest, count));
        self.set_overlay(Overlay::Confirm);
    }

    /// Explicitly exports the selected run as redacted Markdown to the system clipboard.
    pub(in crate::app) fn export_selected_run(&mut self) {
        let Some(run_id) = self
            .panels
            .act_rows()
            .get(self.panels.act_sel)
            .and_then(|row| row.run_id.clone())
        else {
            return;
        };
        let result = self.call("run.export", json!({"run_id":run_id,"format":"markdown"}));
        if result.get("error").is_some() {
            self.note_action_result("run.export", &result);
            return;
        }
        let Some(markdown) = result["markdown"].as_str().filter(|text| !text.is_empty()) else {
            self.note_action_result(
                "run.export",
                &json!({"error":"Core returned an empty export"}),
            );
            return;
        };
        if self.copy_text(
            &mut crate::clipboard::RealClipboard,
            "The run export",
            markdown,
        ) {
            self.confirm("Run export copied");
        }
    }

    /// Switches between Core-recorded worktrees for the selected run without leaving Changes.
    pub(in crate::app) fn switch_run_worktree(&mut self, delta: isize) {
        let Some(current) = self.panels.run_evidence.as_ref() else {
            return;
        };
        if current.worktrees < 2 {
            return;
        }
        let run_id = current.run_id.clone();
        let next =
            (current.worktree as isize + delta).rem_euclid(current.worktrees as isize) as usize;
        let changes = self.call("run.changes", json!({"run_id":run_id,"worktree":next}));
        if changes.get("error").is_some() {
            self.note_action_result("run.changes", &changes);
            return;
        }
        let path = changes["path"].as_str().unwrap_or("").to_owned();
        self.panels.changes = Changes {
            repo: path.clone(),
            files: changes["files"]
                .as_array()
                .into_iter()
                .flatten()
                .take(500)
                .filter_map(|file| {
                    let path = file["path"].as_str()?;
                    let added = file["added"].as_u64().unwrap_or(0);
                    let deleted = file["deleted"].as_u64().unwrap_or(0);
                    let status = if added > 0 && deleted == 0 {
                        'A'
                    } else if deleted > 0 && added == 0 {
                        'D'
                    } else {
                        'M'
                    };
                    Some(ChangedFile {
                        path: super::panels::plain(path, 1024),
                        status,
                    })
                })
                .collect(),
            diff: changes["diff"].as_str().unwrap_or("").to_owned(),
            truncated: changes["truncated"] == true,
            error: None,
        };
        if let Some(run) = self.panels.run_evidence.as_mut() {
            run.worktree = next;
            run.path = path;
            run.link_kind = changes["link_kind"]
                .as_str()
                .unwrap_or("unknown")
                .to_owned();
            run.base = changes["base"].as_str().unwrap_or("").to_owned();
            run.head = changes["head"].as_str().unwrap_or("").to_owned();
            run.initial = changes["initial"].as_str().unwrap_or("").to_owned();
            run.end = changes["end"].as_str().unwrap_or("").to_owned();
            run.commits = changes["commits"]
                .as_array()
                .into_iter()
                .flatten()
                .take(100)
                .filter_map(|commit| {
                    Some(format!(
                        "{} {}",
                        super::panels::plain(commit["id"].as_str()?, 24),
                        super::panels::plain(commit["subject"].as_str().unwrap_or(""), 160)
                    ))
                })
                .collect();
            run.earlier_changes = changes["earlier_changes"].as_str().map(str::to_owned);
            run.exclusive_writer_verified = changes["exclusive_writer_verified"] == true;
        }
        self.panels.selected = 0;
        self.panels.first = 0;
        self.panels.diff_first = 0;
        self.force_dirty = true;
    }

    /// Pages older retained timeline metadata into the existing Changes list.
    pub(in crate::app) fn load_more_run_timeline(&mut self) {
        let Some(run) = self.panels.run_evidence.as_ref() else {
            return;
        };
        if !run.timeline_view || !run.timeline_more {
            return;
        }
        let run_id = run.run_id.clone();
        let after = run.timeline_next;
        let result = self.call(
            "run.timeline",
            json!({"run_id":run_id,"after":after,"limit":64}),
        );
        if result.get("error").is_some() {
            self.note_action_result("run.timeline", &result);
            return;
        }
        let mut items = result["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(64)
            .filter_map(|event| {
                let kind = event["kind"].as_str()?;
                let source = event["source"].as_str().unwrap_or("unverified");
                let text = (event["data"]["text_retained"] == true)
                    .then(|| event["data"]["text"].as_str())
                    .flatten()
                    .map(|text| format!(": {}", super::panels::plain(text, 120)))
                    .unwrap_or_default();
                Some(format!(
                    "{} · {}{text}",
                    super::panels::plain(kind, 48),
                    super::panels::plain(source, 24)
                ))
            })
            .collect::<Vec<_>>();
        if let Some(run) = self.panels.run_evidence.as_mut() {
            run.timeline.append(&mut items);
            run.timeline.truncate(128);
            run.timeline_next = result["next"].as_u64().unwrap_or(after);
            run.timeline_more = result["more"] == true && run.timeline.len() < 128;
        }
        self.force_dirty = true;
    }

    /// Opens retained run evidence in the existing Changes panel.
    pub(in crate::app) fn open_run_changes(&mut self, run_id: &str) {
        let live = self
            .panels
            .activity
            .runs
            .iter()
            .any(|run| run.run_id == run_id && run.disposition == "live");
        let scan = live;
        let mut fresh = false;
        if scan {
            let value = self.call("run.scan", json!({"run_id":run_id}));
            if value.get("error").is_some() {
                self.note_action_result("run.scan", &value);
            } else {
                fresh = true;
            }
        }
        let run = self.call("run.get", json!({"run_id":run_id}));
        if run.get("error").is_some() {
            self.note_action_result("run.get", &run);
            return;
        }
        let timeline = self.call("run.timeline", json!({"run_id":run_id,"limit":64}));
        let timeline_items = timeline["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(64)
            .filter_map(|event| {
                let kind = event["kind"].as_str()?;
                let source = event["source"].as_str().unwrap_or("unverified");
                let text = (event["data"]["text_retained"] == true)
                    .then(|| event["data"]["text"].as_str())
                    .flatten()
                    .map(|text| format!(": {}", super::panels::plain(text, 120)))
                    .unwrap_or_default();
                Some(format!(
                    "{} · {}{text}",
                    super::panels::plain(kind, 48),
                    super::panels::plain(source, 24)
                ))
            })
            .collect();
        let timeline_next = timeline["next"].as_u64().unwrap_or(0);
        let timeline_more = timeline["more"] == true;
        let worktrees = run["worktrees"].as_array().map_or(0, Vec::len);
        let mut request = json!({"run_id":run_id});
        if worktrees > 0 {
            request["worktree"] = json!(0);
        }
        let changes = self.call("run.changes", request);
        if changes.get("error").is_some() {
            self.note_action_result("run.changes", &changes);
            return;
        }
        let path = changes["path"].as_str().unwrap_or("").to_owned();
        let files = changes["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| {
                let path = file["path"].as_str()?;
                let added = file["added"].as_u64().unwrap_or(0);
                let deleted = file["deleted"].as_u64().unwrap_or(0);
                let status = if added > 0 && deleted == 0 {
                    'A'
                } else if deleted > 0 && added == 0 {
                    'D'
                } else {
                    'M'
                };
                Some(ChangedFile {
                    path: super::panels::plain(path, 1024),
                    status,
                })
            })
            .take(500)
            .collect();
        let commits = changes["commits"]
            .as_array()
            .into_iter()
            .flatten()
            .take(100)
            .filter_map(|commit| {
                Some(format!(
                    "{} {}",
                    super::panels::plain(commit["id"].as_str()?, 24),
                    super::panels::plain(commit["subject"].as_str().unwrap_or(""), 160)
                ))
            })
            .collect();
        self.panels.changes = Changes {
            repo: path.clone(),
            files,
            diff: changes["diff"].as_str().unwrap_or("").to_owned(),
            truncated: changes["truncated"] == true,
            error: None,
        };
        self.panels.run_evidence = Some(RunEvidence {
            run_id: run_id.to_owned(),
            worktree: 0,
            worktrees,
            path,
            link_kind: changes["link_kind"]
                .as_str()
                .unwrap_or("unknown")
                .to_owned(),
            base: changes["base"].as_str().unwrap_or("").to_owned(),
            head: changes["head"].as_str().unwrap_or("").to_owned(),
            initial: changes["initial"].as_str().unwrap_or("").to_owned(),
            end: changes["end"].as_str().unwrap_or("").to_owned(),
            commits,
            timeline: timeline_items,
            timeline_next,
            timeline_more,
            timeline_view: false,
            earlier_changes: changes["earlier_changes"].as_str().map(str::to_owned),
            exclusive_writer_verified: changes["exclusive_writer_verified"] == true,
            stale: live && !fresh,
        });
        self.panels.agent_changes = None;
        self.panels.selected = 0;
        self.panels.first = 0;
        self.panels.diff_first = 0;
        self.set_panel("changes", true, true);
    }

    /// Opens Changes for the agent a sidebar item names (`agent:NAME`, as the screen reader
    /// keys it) and shows the right panel's Changes view.
    pub(super) fn open_agent_changes(&mut self, key: &str) {
        let Some(name) = key.strip_prefix("agent:") else {
            return;
        };
        let Some(node) = self
            .panels
            .activity
            .agents
            .iter()
            .find(|agent| agent.name == name)
        else {
            return;
        };
        let opened_from = self.panels.focused_row().map(|row| row.pane.clone());
        self.panels.agent_changes = Some(AgentChanges::new(node, opened_from));
        self.panels.selected = 0;
        self.panels.first = 0;
        self.panels.changes_at = None;
        self.set_panel("changes", true, true);
    }

    /// Back to the focused pane's changes. False when no agent's were shown.
    pub(super) fn close_agent_changes(&mut self) -> bool {
        if self.panels.agent_changes.take().is_none() && self.panels.run_evidence.take().is_none() {
            return false;
        }
        self.panels.run_evidence = None;
        self.panels.changes_request_id = self.panels.changes_request_id.wrapping_add(1);
        self.panels.changes_request_pane = None;
        self.panels.loading = None;
        self.panels.selected = 0;
        self.panels.first = 0;
        self.panels.changes_at = None;
        self.panels.changes = Default::default();
        self.force_dirty = true;
        true
    }

    /// Keeps an agent's view current. True while one is shown (the focused pane's repository is
    /// then left alone). Moving focus to another pane ends it.
    pub(super) fn refresh_agent_changes(&mut self) -> bool {
        if self.panels.run_evidence.is_some() {
            return true;
        }
        let Some(view) = &self.panels.agent_changes else {
            return false;
        };
        let focused = self.panels.focused_row().map(|row| row.pane.clone());
        if focused != view.opened_from {
            self.close_agent_changes();
            return false;
        }
        let due = !view.loaded
            || self
                .panels
                .changes_at
                .is_none_or(|at| at.elapsed() >= REFRESH_SHOWN);
        if due && !view.requested {
            let key = view.key();
            let agent = view.agent.clone();
            if let Some(view) = self.panels.agent_changes.as_mut() {
                view.requested = true;
            }
            self.panels.changes_at = Some(Instant::now());
            self.request_changes_with(key, json!({"agent": agent}));
        }
        true
    }

    /// Core's reading of the agent's repositories arrived (`key` is [`AgentChanges::key`]).
    pub(super) fn apply_agent_changes(&mut self, key: &str, value: &Value) {
        if let Some(view) = self.panels.agent_changes.as_mut()
            && view.key() == key
        {
            view.apply(value);
            self.force_dirty = true;
            self.clamp_panel_scroll();
        }
    }
}
