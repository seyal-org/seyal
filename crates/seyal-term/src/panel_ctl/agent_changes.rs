//! Changes for one agent, opened from its row: the window's side of
//! [`AgentChanges`](super::super::panels::AgentChanges).

use super::*;
use crate::app::confirm::{Confirm, Rich};
use crate::app::panels::{
    AgentChanges, ChangedFile, Changes, RunApproval, RunEvidence, RunTask, RunView,
};

fn value_summary(value: &Value, max: usize) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let text = if let Some(text) = value.as_str() {
        super::panels::plain(text, max)
    } else if let Some(number) = value.as_u64() {
        number.to_string()
    } else if let Some(number) = value.as_i64() {
        number.to_string()
    } else if let Some(number) = value.as_f64() {
        number.to_string()
    } else if let Some(flag) = value.as_bool() {
        flag.to_string()
    } else if let Some(values) = value.as_object() {
        values
            .iter()
            .take(8)
            .filter_map(|(key, value)| {
                let value = value
                    .as_str()
                    .map(|text| super::panels::plain(text, 40))
                    .or_else(|| value.as_u64().map(|value| value.to_string()))
                    .or_else(|| value.as_i64().map(|value| value.to_string()))
                    .or_else(|| value.as_bool().map(|value| value.to_string()))?;
                Some(format!("{}: {value}", super::panels::plain(key, 32)))
            })
            .collect::<Vec<_>>()
            .join(" · ")
    } else {
        let values = value.as_array()?;
        format!("{} recorded items", values.len())
    };
    (!text.is_empty()).then(|| super::panels::plain(&text, max))
}

fn task_number(id: &str) -> Option<u64> {
    id.strip_prefix('t')?.parse().ok()
}

fn ordered_task_entries(tasks: &serde_json::Map<String, Value>) -> Vec<(&str, &Value)> {
    let mut entries = tasks
        .iter()
        .map(|(id, task)| (id.as_str(), task))
        .collect::<Vec<_>>();
    entries.sort_by(|(left, _), (right, _)| {
        task_number(right)
            .unwrap_or(0)
            .cmp(&task_number(left).unwrap_or(0))
            .then_with(|| right.cmp(left))
    });
    entries
}

fn unresolved_task(status: &str) -> bool {
    !matches!(
        status,
        "done"
            | "failed"
            | "cancelled"
            | "deadline"
            | "undelivered"
            | "dependency_failed"
            | "child_finished_without_result"
    )
}

fn visible_task_entries(
    tasks: &serde_json::Map<String, Value>,
) -> (Vec<(&str, &Value)>, usize, usize) {
    const RECENT: usize = 8;
    const MAX_VISIBLE: usize = 16;
    let ordered = ordered_task_entries(tasks);
    let mut visible = ordered.iter().take(RECENT).copied().collect::<Vec<_>>();
    let mut unresolved_included = 0;
    let older_unresolved = ordered
        .iter()
        .skip(RECENT)
        .filter(|entry| unresolved_task(entry.1["status"].as_str().unwrap_or("")))
        .count();
    for entry in ordered.iter().skip(RECENT) {
        if visible.len() == MAX_VISIBLE {
            break;
        }
        if unresolved_task(entry.1["status"].as_str().unwrap_or("")) {
            visible.push(*entry);
            unresolved_included += 1;
        }
    }
    visible.sort_by(|(left, _), (right, _)| {
        task_number(right)
            .unwrap_or(0)
            .cmp(&task_number(left).unwrap_or(0))
            .then_with(|| right.cmp(left))
    });
    (
        visible,
        unresolved_included,
        older_unresolved.saturating_sub(unresolved_included),
    )
}

fn retained_prompt_excerpts(items: &[Value]) -> Vec<(u64, String)> {
    items
        .iter()
        .filter(|event| event["kind"] == "prompt")
        .filter_map(|event| {
            let generation = event["data"]["generation"].as_u64()?;
            let text = event["data"]["text"].as_str()?;
            (!text.is_empty()).then(|| (generation, text.to_owned()))
        })
        .take(64)
        .collect()
}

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
            review: None,
        }),
    }
}

impl App {
    pub(in crate::app) fn clear_run_detail_for_context_change(&mut self) {
        if self.panels.run_evidence.take().is_some() {
            self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
            self.panels.changes = Changes::default();
            self.panels.selected = 0;
            self.panels.first = 0;
            self.panels.diff_first = 0;
            self.force_dirty = true;
        }
    }

    pub(in crate::app) fn show_run_view(&mut self, view: RunView) {
        let Some(run) = self.panels.run_evidence.as_mut() else {
            return;
        };
        if view != RunView::Reply {
            run.reply_loading = false;
        }
        run.timeline_inflight = None;
        run.view = view;
        self.panels.selected = 0;
        self.panels.first = 0;
        self.panels.diff_first = 0;
        self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
        let load_reply = view == RunView::Reply && !run.reply_loaded && !run.reply_loading;
        if load_reply {
            run.reply_loading = true;
            run.reply_error = None;
        }
        let reply_run = run.run_id.clone();
        let reply_path = run.path.clone();
        if view == RunView::Changes && !run.git_loaded && run.worktrees > 0 && !run.path.is_empty()
        {
            let run_id = run.run_id.clone();
            let path = run.path.clone();
            let worktree = run.worktree;
            if !self.start_run_io(&run_id, &path, None, RunIoOperation::Changes { worktree })
                && let Some(run) = self.panels.run_evidence.as_mut()
            {
                run.git_error = Some("Run evidence is busy; try again shortly".into());
            }
        }
        if load_reply
            && !self.start_run_io(&reply_run, &reply_path, None, RunIoOperation::Reply)
            && let Some(run) = self.panels.run_evidence.as_mut()
        {
            run.reply_loading = false;
            run.reply_error = Some("Reply is busy; try again shortly".into());
        }
        self.force_dirty = true;
    }

    pub(in crate::app) fn inspect_selected_run_task(&mut self) {
        let Some(current) = self.panels.run_evidence.as_ref() else {
            return;
        };
        let Some(task) = current.tasks.get(self.panels.selected) else {
            return;
        };
        let run_id = current.run_id.clone();
        let path = current.path.clone();
        let task_id = task.id.clone();
        if let Some(task) = self
            .panels
            .run_evidence
            .as_mut()
            .and_then(|run| run.tasks.get_mut(self.panels.selected))
        {
            task.detail = Some("Loading the exact task record…".into());
        }
        self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
        if !self.start_run_io(&run_id, &path, None, RunIoOperation::Task { task_id }) {
            self.failed("Task details are busy", "Try again shortly");
        }
        self.force_dirty = true;
    }

    pub(in crate::app) fn inspect_selected_run_target(&mut self) {
        let Some(run) = self.panels.run_evidence.as_ref() else {
            return;
        };
        if self.panels.selected < run.tasks.len() {
            self.inspect_selected_run_task();
            return;
        }
        let Some(approval) = run
            .approvals
            .get(self.panels.selected.saturating_sub(run.tasks.len()))
        else {
            return;
        };
        let run_id = run.run_id.clone();
        let path = run.path.clone();
        let request_id = approval.id.clone();
        self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
        if !self.start_run_io(
            &run_id,
            &path,
            None,
            RunIoOperation::Approval { request_id },
        ) {
            self.failed("Approval details are busy", "Try again shortly");
        }
    }

    fn start_run_io(
        &mut self,
        run_id: &str,
        checkout: &str,
        cursor: Option<u64>,
        operation: RunIoOperation,
    ) -> bool {
        let is_update = operation == RunIoOperation::Update;
        if is_update && self.panels.run_update_inflight {
            self.panels.run_update_pending = Some(run_id.to_owned());
            return true;
        }
        if self.panels.run_io_tickets.len() >= 4 {
            if is_update {
                self.panels.run_update_pending = Some(run_id.to_owned());
                return true;
            }
            return false;
        }
        self.panels.run_io_next_ticket = self.panels.run_io_next_ticket.wrapping_add(1);
        let ticket = RunIoTicket {
            id: self.panels.run_io_next_ticket,
            connection_epoch: self.rt.restarts(),
            run_id: run_id.to_owned(),
            checkout: checkout.to_owned(),
            tab: self.tab.clone(),
            pane: self.focused.clone(),
            activity_view: self.panels.mode == RightMode::Activity,
            view_generation: self.panels.run_view_generation,
            cursor,
            operation,
        };
        self.panels.run_io_tickets.insert(ticket.id);
        if is_update {
            self.panels.run_update_inflight = true;
        }
        if let Some(proxy) = self.proxy.clone() {
            let rt = self.rt.clone();
            std::thread::spawn(move || {
                let reply = super::run_io::perform(&rt, ticket);
                let _ = proxy.send_event(UserEvent::RunIo(reply));
            });
        } else {
            let reply = super::run_io::perform(&self.rt, ticket);
            self.run_io_finished(reply);
        }
        true
    }

    pub(in crate::app) fn run_io_finished(&mut self, reply: RunIoReply) {
        let is_update = reply.ticket.operation == RunIoOperation::Update;
        self.panels.run_io_tickets.remove(&reply.ticket.id);
        if is_update {
            self.panels.run_update_inflight = false;
        }
        let active_run = if reply.ticket.activity_view {
            self.panels.mode == RightMode::Activity
                && self
                    .panels
                    .activity
                    .runs
                    .iter()
                    .any(|run| run.run_id == reply.ticket.run_id)
        } else {
            self.run_detail_is_visible()
                && self
                    .panels
                    .run_evidence
                    .as_ref()
                    .is_some_and(|run| run.run_id == reply.ticket.run_id)
        };
        if reply.ticket.connection_epoch != self.rt.restarts()
            || reply.ticket.tab != self.tab
            || reply.ticket.pane != self.focused
            || reply.ticket.view_generation != self.panels.run_view_generation
            || !active_run
            || (!reply.ticket.checkout.is_empty()
                && self
                    .panels
                    .run_evidence
                    .as_ref()
                    .is_none_or(|run| run.path != reply.ticket.checkout))
        {
            self.start_pending_run_update();
            return;
        }
        match reply.ticket.operation {
            RunIoOperation::Open { .. } => {
                self.open_run_changes_finished(&reply.ticket, reply.result)
            }
            RunIoOperation::Update => self.refresh_live_run_finished(reply.result),
            RunIoOperation::Timeline { after } => {
                let visible = self
                    .geometry()
                    .right_panel
                    .map(|rect| panel_layout(rect, &self.panels).list_rows())
                    .unwrap_or(8)
                    .max(1);
                if reply.ticket.cursor == Some(after)
                    && let Some(run) = self.panels.run_evidence.as_mut()
                    && run.timeline_inflight == Some(after)
                    && run.timeline_next == after
                {
                    let was_live_edge = !run.timeline_more
                        && self.panels.first.saturating_add(visible) >= run.timeline.len();
                    Self::append_timeline_page(run, &reply.result, after);
                    if was_live_edge && !run.timeline.is_empty() {
                        self.panels.selected = run.timeline.len() - 1;
                        self.panels.first = run.timeline.len().saturating_sub(visible);
                    }
                }
            }
            RunIoOperation::Reply => {
                self.apply_run_reply(reply.ticket.run_id.as_str(), reply.result)
            }
            RunIoOperation::Refresh { worktree } => {
                self.refresh_run_evidence_finished(&reply.ticket, worktree, reply.result);
            }
            RunIoOperation::Changes { worktree } => {
                self.switch_run_worktree_finished(&reply.ticket, worktree, reply.result);
            }
            RunIoOperation::Pin { pinned } => {
                if reply.result.get("error").is_some() {
                    self.note_action_result("run.pin", &reply.result);
                } else if let Some(run) = self
                    .panels
                    .activity
                    .runs
                    .iter_mut()
                    .find(|run| run.run_id == reply.ticket.run_id)
                {
                    run.pinned = pinned;
                }
            }
            RunIoOperation::Task { task_id } => {
                let detail = if reply.result.get("error").is_some() {
                    format!(
                        "Task details unavailable: {}",
                        super::panels::plain(
                            reply.result["message"]
                                .as_str()
                                .unwrap_or("service did not return task details"),
                            120
                        )
                    )
                } else if reply.result["id"].as_str() == Some(task_id.as_str()) {
                    format!(
                        "{} · {} · {}{}",
                        super::panels::plain(reply.result["title"].as_str().unwrap_or("Task"), 96),
                        super::panels::plain(
                            reply.result["stage"].as_str().unwrap_or("unknown"),
                            24
                        ),
                        if reply.result["blocked"].as_bool() == Some(true) {
                            "blocked"
                        } else {
                            "available"
                        },
                        reply.result["work"]
                            .as_str()
                            .map(|work| format!(" · {}", super::panels::plain(work, 48)))
                            .unwrap_or_default()
                    )
                } else {
                    "Task details unavailable: service returned a different task".into()
                };
                if let Some(task) = self
                    .panels
                    .run_evidence
                    .as_mut()
                    .filter(|run| run.run_id == reply.ticket.run_id)
                    .and_then(|run| run.tasks.iter_mut().find(|task| task.id == task_id))
                {
                    task.detail = Some(detail);
                }
            }
            RunIoOperation::Approval { request_id } => {
                if reply.result.get("error").is_some() {
                    self.failed(
                        "Approval unavailable",
                        super::panels::plain(
                            reply.result["message"]
                                .as_str()
                                .unwrap_or("Could not read pending requests"),
                            160,
                        ),
                    );
                } else {
                    let target = self
                        .panels
                        .run_evidence
                        .as_ref()
                        .filter(|run| {
                            run.run_id == reply.ticket.run_id && run.disposition == "live"
                        })
                        .and_then(|run| {
                            run.approvals
                                .iter()
                                .find(|approval| approval.id == request_id)
                                .map(|_| (run.agent.clone(), run.pane.clone(), run.session.clone()))
                        });
                    let request = reply.result["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|request| {
                            request["id"] == request_id
                                && request["status"] == "pending"
                                && target.as_ref().is_some_and(|(agent, pane, session)| {
                                    request["agent"] == agent.as_str()
                                        && request["session"] == session.as_str()
                                        && pane.as_ref().is_some_and(|pane| {
                                            request["return_pane"] == pane.as_str()
                                        })
                                })
                        })
                        .cloned();
                    if let Some(request) = request {
                        self.open_exact_request(request);
                    } else {
                        self.failed(
                            "Approval no longer pending",
                            "Refresh this run or open the inbox to see current requests.",
                        );
                    }
                }
            }
            RunIoOperation::Export => {
                if reply.result["partial"] == true {
                    let cursor = serde_json::to_string(&reply.result["next"])
                        .unwrap_or_else(|_| "unavailable".into());
                    self.failed(
                        "Run export is partial",
                        format!("More retained pages remain. Next cursor: {cursor}"),
                    );
                    return;
                }
                if let Some(markdown) = reply.result["markdown"].as_str().filter(|s| !s.is_empty())
                {
                    if self.copy_text(
                        &mut crate::clipboard::RealClipboard,
                        "The run export",
                        markdown,
                    ) {
                        self.confirm("Run export copied");
                    }
                } else {
                    self.note_action_result("run.export", &reply.result);
                }
            }
            RunIoOperation::PrunePreview => {
                if let Some(digest) = reply.result["digest"].as_str() {
                    let count = reply.result["run_ids"].as_array().map_or(1, Vec::len);
                    self.confirm =
                        Some(run_prune_confirmation(&reply.ticket.run_id, digest, count));
                    self.set_overlay(Overlay::Confirm);
                } else {
                    self.note_action_result("run.prune", &reply.result);
                }
            }
        }
        self.start_pending_run_update();
        if !is_update {
            self.force_dirty = true;
        }
    }

    fn start_pending_run_update(&mut self) {
        if self.panels.run_update_inflight {
            return;
        }
        if !self.run_detail_is_visible() {
            self.panels.run_update_pending = None;
            return;
        }
        if self
            .panels
            .run_update_pending
            .as_ref()
            .is_some_and(|pending| {
                self.panels
                    .run_evidence
                    .as_ref()
                    .is_none_or(|run| run.run_id != *pending)
            })
        {
            self.panels.run_update_pending = None;
            return;
        }
        if let Some(pending_run_id) = self.panels.run_update_pending.clone()
            && let Some(run) = self.panels.run_evidence.as_ref().filter(|run| {
                run.disposition == "live" && run.run_id == pending_run_id && !run.details_loading
            })
        {
            let (run_id, path) = (run.run_id.clone(), run.path.clone());
            self.panels.run_update_pending = None;
            let _ = self.start_run_io(&run_id, &path, None, RunIoOperation::Update);
        }
    }

    fn refresh_live_run_finished(&mut self, result: Value) {
        let row = &result["run"];
        if row.get("error").is_some() {
            if let Some(run) = self.panels.run_evidence.as_mut() {
                let message = Some("Live run update unavailable; retry by reopening".into());
                if run.timeline_error != message {
                    run.timeline_error = message;
                    self.force_dirty = true;
                }
            }
            return;
        }
        let Some(run) = self.panels.run_evidence.as_mut() else {
            return;
        };
        if row["run_id"] != run.run_id || row["session"] != run.session || row["agent"] != run.agent
        {
            return;
        }
        let before = run.clone();
        run.run_state = row["state"].as_str().unwrap_or("").to_owned();
        run.source = row["source"].as_str().unwrap_or("").to_owned();
        run.disposition = row["disposition"].as_str().unwrap_or("").to_owned();
        run.stale = row["disposition"] == "live";
        run.pinned = row["pinned"] == true;
        run.pinned_known = row.get("pinned").is_some();
        run.turns = row["turns"].as_u64();
        run.tools = row["tools"].as_u64();
        run.task_count = row["task_count"].as_u64().map(|n| n as usize);
        run.repo_count = row["repo_count"].as_u64().map(|n| n as usize);
        run.state_since_ms = row["state_since_ms"].as_u64();
        run.stalled = row["stalled"].as_bool();
        run.last_activity_ms = row["last_activity_ms"].as_u64();
        run.wait = row["wait"].as_str().unwrap_or("").to_owned();
        run.attention = row["needs_attention"]["kind"].as_str().map(str::to_owned);
        run.approvals = result["requests"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|request| {
                row["disposition"] == "live"
                    && request["status"] == "pending"
                    && request["session"] == run.session
                    && request["agent"] == run.agent
                    && if let Some(pane) = row["pane"].as_str() {
                        request["return_pane"] == pane
                    } else {
                        false
                    }
            })
            .take(8)
            .filter_map(|request| {
                Some(RunApproval {
                    id: super::panels::plain(request["id"].as_str()?, 96),
                    title: super::panels::plain(
                        request["title"].as_str().unwrap_or("Approval"),
                        96,
                    ),
                    kind: super::panels::plain(request["kind"].as_str().unwrap_or("request"), 24),
                })
            })
            .collect();
        run.approvals_error = result["requests"]["message"]
            .as_str()
            .or_else(|| result["requests"]["error"]["message"].as_str())
            .map(|message| super::panels::plain(message, 120));
        if let Some(tasks) = row["tasks"].as_object() {
            let (visible, included, omitted) = visible_task_entries(tasks);
            run.tasks = visible
                .iter()
                .map(|(id, task)| RunTask {
                    id: super::panels::plain(id, 96),
                    status: super::panels::plain(task["status"].as_str().unwrap_or("unknown"), 32),
                    delivery: super::panels::plain(
                        task["delivery"].as_str().unwrap_or("unknown"),
                        32,
                    ),
                    source: super::panels::plain(task["source"].as_str().unwrap_or("unknown"), 32),
                    child_run_id: task["child_run_id"].as_str().map(str::to_owned),
                    detail: task["detail"]
                        .as_str()
                        .map(|text| super::panels::plain(text, 120)),
                })
                .collect();
            run.tasks_truncated = visible.len() < tasks.len();
            run.unresolved_tasks_included = included;
            run.unresolved_tasks_omitted = omitted;
            run.task_count = Some(tasks.len());
        }
        if before != *run {
            self.force_dirty = true;
        }
    }

    fn apply_run_reply(&mut self, run_id: &str, result: Value) {
        let Some(run) = self
            .panels
            .run_evidence
            .as_mut()
            .filter(|run| run.run_id == run_id && run.view == RunView::Reply)
        else {
            return;
        };
        run.reply_loading = false;
        run.reply_loaded = true;
        if result.get("error").is_some() {
            run.reply_availability = "unavailable".into();
            run.reply_text = None;
            run.reply_source = None;
            run.reply_provenance = None;
            run.reply_generation = None;
            run.reply_error = Some(super::panels::plain(
                result["message"]
                    .as_str()
                    .unwrap_or("Core cannot provide this reply"),
                120,
            ));
            self.force_dirty = true;
            return;
        }
        if result["run_id"].as_str() != Some(run_id) || result["untrusted"] != true {
            run.reply_availability = "unavailable".into();
            run.reply_text = None;
            run.reply_error = Some("Core returned an unbound reply".into());
            self.force_dirty = true;
            return;
        }
        run.reply_generation = result["generation"].as_u64();
        run.reply_availability = match result["availability"].as_str().unwrap_or("") {
            "complete" | "truncated" | "unknown" | "unavailable" => {
                result["availability"].as_str().unwrap_or("").to_owned()
            }
            _ => "unavailable".into(),
        };
        run.reply_display_truncated = false;
        if let Some(text) = result["text"].as_str() {
            const LIMIT: usize = 64 * 1024;
            run.reply_display_truncated = text.len() > LIMIT;
            let mut end = text.len().min(LIMIT);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            run.reply_text = Some(text[..end].to_owned());
        } else {
            run.reply_text = None;
        }
        run.reply_source = result["source"]
            .as_str()
            .map(|source| super::panels::plain(source, 32));
        run.reply_provenance = result["provenance"]
            .as_str()
            .map(|source| super::panels::plain(source, 24));
        run.reply_error = None;
        self.force_dirty = true;
    }

    pub(in crate::app) fn run_updated_event(&mut self, run_id: &str) {
        if !self.run_detail_is_visible() {
            return;
        }
        let Some(run) = self.panels.run_evidence.as_ref() else {
            return;
        };
        if run.run_id != run_id || run.disposition != "live" {
            return;
        }
        if run.details_loading {
            self.panels.run_update_pending = Some(run_id.to_owned());
            return;
        }
        let path = run.path.clone();
        let timeline_cursor = if run.view == RunView::Timeline {
            if run.timeline_inflight.is_some() || run.timeline_more {
                if let Some(run) = self.panels.run_evidence.as_mut() {
                    run.timeline_new_activity = true;
                }
                None
            } else {
                Some(run.timeline_next)
            }
        } else {
            None
        };
        let _ = self.start_run_io(run_id, &path, None, RunIoOperation::Update);
        if let Some(after) = timeline_cursor {
            if let Some(run) = self.panels.run_evidence.as_mut() {
                run.timeline_inflight = Some(after);
            }
            if !self.start_run_io(
                run_id,
                &path,
                Some(after),
                RunIoOperation::Timeline { after },
            ) && let Some(run) = self.panels.run_evidence.as_mut()
            {
                run.timeline_inflight = None;
                run.timeline_new_activity = true;
            }
        }
    }

    fn run_detail_is_visible(&self) -> bool {
        self.panels.mode == RightMode::Changes
            && self.panels.right_shown()
            && self.panel_plan().right > 0.0
            && self.panels.run_evidence.is_some()
    }

    fn append_timeline_page(run: &mut RunEvidence, result: &Value, after: u64) {
        if result.get("error").is_some() {
            run.timeline_error = Some("Timeline unavailable; press Page Down to retry".into());
            return;
        }
        let text_available = result["items"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|event| {
                event["data"]["text"]
                    .as_str()
                    .or_else(|| event["data"]["message"].as_str())
                    .is_some_and(|text| !text.trim().is_empty())
            });
        for (generation, text) in
            retained_prompt_excerpts(result["items"].as_array().map(Vec::as_slice).unwrap_or(&[]))
        {
            if let Some(existing) = run
                .prompt_excerpts
                .iter_mut()
                .find(|(old_generation, _)| *old_generation == generation)
            {
                existing.1 = text;
            } else if run.prompt_excerpts.len() < 64 {
                run.prompt_excerpts.push((generation, text));
            }
        }
        let mut items = result["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(64)
            .filter_map(|event| {
                let kind = event["kind"].as_str()?;
                let source = event["source"].as_str().unwrap_or("unverified");
                let text = event["data"]["text"]
                    .as_str()
                    .or_else(|| event["data"]["message"].as_str())
                    .map(|text| format!(" · {}", super::panels::plain(text, 112)))
                    .unwrap_or_default();
                Some(format!(
                    "#{} · {} · {}{}",
                    event["seq"].as_u64().unwrap_or(0),
                    super::panels::plain(kind, 48),
                    super::panels::plain(source, 24),
                    text
                ))
            })
            .collect::<Vec<_>>();
        run.timeline.append(&mut items);
        if run.timeline.len() > 128 {
            let drop = run.timeline.len() - 128;
            run.timeline.drain(..drop);
            run.timeline_gap = true;
        }
        run.timeline_next = result["next"].as_u64().unwrap_or(after);
        run.timeline_more = result["more"] == true;
        run.timeline_inflight = None;
        if !run.timeline_more
            && result["items"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        {
            run.timeline_new_activity = false;
        }
        run.timeline_gap |= result["gap"] == true;
        run.timeline_text_available |= text_available;
        run.timeline_error = None;
    }

    fn open_run_changes_finished(&mut self, ticket: &RunIoTicket, result: Value) {
        let run = &result["run"];
        if run["run_id"] != ticket.run_id {
            return;
        }
        if run.get("error").is_some() {
            self.note_action_result("run.get", run);
            self.panels.run_evidence = None;
            return;
        }
        let selected_target = self
            .panels
            .run_evidence
            .as_ref()
            .filter(|previous| {
                previous.run_id == run["run_id"].as_str().unwrap_or("")
                    && previous.view == RunView::Tasks
            })
            .and_then(|previous| {
                if let Some(task) = previous.tasks.get(self.panels.selected) {
                    Some((false, task.id.clone()))
                } else {
                    previous
                        .approvals
                        .get(self.panels.selected.saturating_sub(previous.tasks.len()))
                        .map(|approval| (true, approval.id.clone()))
                }
            });
        let timeline = &result["timeline"];
        let prompt_excerpts = retained_prompt_excerpts(
            timeline["items"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[]),
        );
        let timeline_items = timeline["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(64)
            .filter_map(|event| {
                let kind = event["kind"].as_str()?;
                let source = event["source"].as_str().unwrap_or("unverified");
                let text = event["data"]["text"]
                    .as_str()
                    .or_else(|| event["data"]["message"].as_str())
                    .map(|text| format!(" · {}", super::panels::plain(text, 112)))
                    .unwrap_or_default();
                Some(format!(
                    "#{} · {} · {}{}",
                    event["seq"].as_u64().unwrap_or(0),
                    super::panels::plain(kind, 48),
                    super::panels::plain(source, 24),
                    text
                ))
            })
            .collect();
        let timeline_text_available =
            timeline["items"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|event| {
                    event["data"]["text"]
                        .as_str()
                        .or_else(|| event["data"]["message"].as_str())
                        .is_some_and(|text| !text.trim().is_empty())
                });
        let worktrees = run["worktrees"].as_array().map_or(0, Vec::len);
        let worktrees_known = run["worktrees"].is_array();
        let first = run["worktrees"].as_array().and_then(|v| v.first());
        let path = first
            .and_then(|w| w["path"].as_str())
            .unwrap_or("")
            .to_owned();
        self.panels.changes = Changes {
            repo: if path.is_empty() {
                "Run evidence".into()
            } else {
                path.clone()
            },
            ..Changes::default()
        };
        let current_task = if result["agent"]["run_id"] == run["run_id"]
            && result["agent"]["session"] == run["session"]
        {
            result["agent"]["current_task"].clone()
        } else {
            Value::Null
        };
        let tasks = run["tasks"].as_object();
        let task_count = run["task_count"]
            .as_u64()
            .map(|count| count as usize)
            .or_else(|| tasks.map(serde_json::Map::len));
        let (visible_tasks, unresolved_tasks_included, unresolved_tasks_omitted) =
            tasks.map(visible_task_entries).unwrap_or_default();
        let tasks_truncated = tasks.is_some_and(|tasks| visible_tasks.len() < tasks.len());
        let repo_count = run["repos"].as_array().map(Vec::len);
        let home_path = run["home"]["path"]
            .as_str()
            .map(|path| super::panels::plain(path, 1024));
        let mut known_files = Vec::new();
        for worktree in run["worktrees"].as_array().into_iter().flatten().take(16) {
            for file in worktree["files"].as_array().into_iter().flatten().take(8) {
                let path = file.as_str().or_else(|| file["path"].as_str());
                if let Some(path) = path
                    && !path.is_empty()
                    && !known_files.iter().any(|known| known == path)
                    && known_files.len() < 6
                {
                    known_files.push(super::panels::plain(path, 64));
                }
            }
        }
        let run_pane = run["pane"].as_str();
        let run_agent = run["agent"].as_str().unwrap_or("");
        let approvals = result["requests"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|request| {
                run["disposition"] == "live"
                    && request["status"] == "pending"
                    && request["session"] == run["session"]
                    && request["agent"] == run_agent
                    && if let Some(pane) = run_pane {
                        request["return_pane"] == pane
                    } else {
                        false
                    }
            })
            .take(8)
            .filter_map(|request| {
                Some(RunApproval {
                    id: super::panels::plain(request["id"].as_str()?, 96),
                    title: super::panels::plain(
                        request["title"].as_str().unwrap_or("Approval"),
                        96,
                    ),
                    kind: super::panels::plain(request["kind"].as_str().unwrap_or("request"), 24),
                })
            })
            .collect();
        self.panels.run_evidence = Some(RunEvidence {
            details_loading: false,
            run_id: run["run_id"].as_str().unwrap_or("").to_owned(),
            session: run["session"].as_str().unwrap_or("").to_owned(),
            agent: run_agent.to_owned(),
            pane: run_pane.map(str::to_owned),
            worktree: 0,
            worktrees,
            worktrees_known,
            path,
            home_path,
            link_kind: first
                .and_then(|w| w["link_kind"].as_str())
                .unwrap_or("")
                .to_owned(),
            driver: run["driver"]
                .as_str()
                .map(|driver| super::panels::plain(driver, 40)),
            base: first
                .and_then(|w| w["base"].as_str())
                .unwrap_or("")
                .to_owned(),
            head: first
                .and_then(|w| w["head"].as_str())
                .unwrap_or("")
                .to_owned(),
            initial: first
                .and_then(|w| w["initial"].as_str())
                .unwrap_or("")
                .to_owned(),
            end: first
                .and_then(|w| w["end"].as_str())
                .unwrap_or("")
                .to_owned(),
            commits: Vec::new(),
            timeline: timeline_items,
            timeline_next: timeline["next"].as_u64().unwrap_or(0),
            timeline_more: timeline["more"] == true,
            timeline_new_activity: false,
            timeline_inflight: None,
            view: RunView::Now,
            timeline_gap: timeline["gap"] == true,
            timeline_text_available,
            prompt_excerpts,
            timeline_error: timeline["error"]
                .as_str()
                .map(|_| "Timeline unavailable; reopen this run to retry".into()),
            reply_loaded: false,
            reply_loading: false,
            reply_generation: None,
            reply_text: None,
            reply_source: None,
            reply_provenance: None,
            reply_availability: "unknown".into(),
            reply_error: None,
            reply_display_truncated: false,
            earlier_changes: first
                .and_then(|w| w["earlier_changes"].as_str())
                .map(str::to_owned),
            exclusive_writer_verified: false,
            stale: run["disposition"] == "live",
            run_state: run["state"].as_str().unwrap_or("").to_owned(),
            source: run["source"].as_str().unwrap_or("").to_owned(),
            disposition: run["disposition"].as_str().unwrap_or("").to_owned(),
            pinned: run["pinned"] == true,
            pinned_known: run.get("pinned").is_some(),
            parent_run_id: run["parent_run_id"].as_str().map(str::to_owned),
            root_run_id: run["root_run_id"]
                .as_str()
                .unwrap_or(run["run_id"].as_str().unwrap_or(""))
                .to_owned(),
            tasks: tasks
                .map(|_| {
                    visible_tasks
                        .iter()
                        .map(|(id, task)| RunTask {
                            id: super::panels::plain(id, 96),
                            status: super::panels::plain(
                                task["status"].as_str().unwrap_or("unknown"),
                                24,
                            ),
                            delivery: super::panels::plain(
                                task["delivery"].as_str().unwrap_or("unknown"),
                                24,
                            ),
                            source: super::panels::plain(
                                task["source"].as_str().unwrap_or("unknown"),
                                24,
                            ),
                            child_run_id: task["run_id"]
                                .as_str()
                                .map(|id| super::panels::plain(id, 96)),
                            detail: None,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            tasks_truncated,
            unresolved_tasks_included,
            unresolved_tasks_omitted,
            approvals,
            approvals_error: result["requests"]["message"]
                .as_str()
                .or_else(|| result["requests"]["error"]["message"].as_str())
                .map(|message| super::panels::plain(message, 120)),
            subagents: run["subagents"]
                .as_object()
                .map(|subagents| {
                    subagents
                        .iter()
                        .take(16)
                        .map(|(id, child)| {
                            format!(
                                "{} · {} · {}",
                                super::panels::plain(id, 48),
                                super::panels::plain(child["kind"].as_str().unwrap_or("agent"), 32),
                                if child["active"] == true {
                                    "active"
                                } else {
                                    "ended"
                                }
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            reported_activity: value_summary(&run["activity"], 160),
            reported_plan: value_summary(&run["plan"], 160),
            usage: value_summary(&run["usage"], 120),
            adapter_health: value_summary(&run["adapter_health"], 96),
            turns: run["turns"].as_u64(),
            tools: run["tools"].as_u64(),
            task_count,
            repo_count,
            known_files,
            state_since_ms: run["state_since_ms"].as_u64(),
            stalled: run["stalled"].as_bool(),
            last_activity_ms: run["last_activity_ms"].as_u64(),
            ended_ms: run["ended_ms"].as_u64(),
            attention: current_task["needs_attention"]["kind"]
                .as_str()
                .map(|s| super::panels::plain(s, 96)),
            wait: run["wait"].as_str().unwrap_or("").to_owned(),
            git_error: None,
            git_loaded: false,
        });
        self.panels.selected = selected_target
            .and_then(|(approval, id)| {
                let run = self.panels.run_evidence.as_ref()?;
                if approval {
                    run.approvals
                        .iter()
                        .position(|approval| approval.id == id)
                        .map(|index| run.tasks.len() + index)
                } else {
                    run.tasks.iter().position(|task| task.id == id)
                }
            })
            .unwrap_or(0);
        self.panels.first = self.panels.first.min(self.panels.selected);
        self.panels.diff_first = 0;
    }

    pub(in crate::app) fn toggle_selected_run_pin(&mut self) {
        let rows = self.panels.act_rows();
        let Some(row) = rows.get(self.panels.act_sel) else {
            return;
        };
        let Some(run_id) = row.run_id.clone() else {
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
        if !self.start_run_io(&run_id, "", None, RunIoOperation::Pin { pinned }) {
            self.failed("Run action busy", "Try again shortly");
        }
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
        if !self.start_run_io(&run_id, "", None, RunIoOperation::PrunePreview) {
            self.failed("Run action busy", "Try again shortly");
        }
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
        if !self.start_run_io(&run_id, "", None, RunIoOperation::Export) {
            self.failed("Run action busy", "Try again shortly");
        }
    }

    /// Switches between Core-recorded worktrees for the selected run without leaving Changes.
    /// Switches between Core-recorded worktrees for the selected run without leaving Changes.
    pub(in crate::app) fn switch_run_worktree(&mut self, delta: isize) {
        let Some(current) = self.panels.run_evidence.as_ref() else {
            return;
        };
        if current.worktrees < 2 {
            return;
        }
        let run_id = current.run_id.clone();
        let path = current.path.clone();
        let next =
            (current.worktree as isize + delta).rem_euclid(current.worktrees as isize) as usize;
        self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
        if !self.start_run_io(
            &run_id,
            &path,
            None,
            RunIoOperation::Changes { worktree: next },
        ) {
            self.failed("Run action busy", "Try again shortly");
        }
    }

    fn switch_run_worktree_finished(
        &mut self,
        ticket: &RunIoTicket,
        worktree: usize,
        changes: Value,
    ) {
        if changes.get("error").is_some() {
            self.note_action_result("run.changes", &changes);
            return;
        }
        self.apply_run_changes(&ticket.run_id, worktree, &changes, false);
    }

    fn apply_run_changes(&mut self, run_id: &str, worktree: usize, changes: &Value, stale: bool) {
        if changes["run_id"] != run_id || changes["worktree"].as_u64() != Some(worktree as u64) {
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
                    Some(ChangedFile {
                        path: super::panels::plain(path, 1024),
                        status: if added > 0 && deleted == 0 {
                            'A'
                        } else if deleted > 0 && added == 0 {
                            'D'
                        } else {
                            'M'
                        },
                    })
                })
                .collect(),
            diff: changes["diff"].as_str().unwrap_or("").to_owned(),
            truncated: changes["truncated"] == true,
            error: None,
        };
        if let Some(run) = self
            .panels
            .run_evidence
            .as_mut()
            .filter(|run| run.run_id == run_id)
        {
            run.worktree = worktree;
            run.path = path;
            run.link_kind = changes["link_kind"].as_str().unwrap_or("").to_owned();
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
            run.stale = stale;
            run.git_error = None;
            run.git_loaded = true;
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
        if run.view != RunView::Timeline
            || (!run.timeline_more && !run.timeline_new_activity)
            || run.timeline_inflight.is_some()
        {
            return;
        }
        let run_id = run.run_id.clone();
        let after = run.timeline_next;
        let path = run.path.clone();
        if let Some(run) = self.panels.run_evidence.as_mut() {
            run.timeline_inflight = Some(after);
        }
        if !self.start_run_io(
            &run_id,
            &path,
            Some(after),
            RunIoOperation::Timeline { after },
        ) {
            if let Some(run) = self.panels.run_evidence.as_mut() {
                run.timeline_inflight = None;
            }
            self.failed("Run action busy", "Try again shortly");
        }
    }

    /// Explicitly refreshes Git evidence for the currently selected run/worktree.
    pub(in crate::app) fn refresh_run_evidence(&mut self) {
        let Some(current) = self.panels.run_evidence.as_ref() else {
            return;
        };
        let run_id = current.run_id.clone();
        let worktree = current.worktree;
        let path = current.path.clone();
        let live = current.disposition == "live";
        self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
        if !self.start_run_io(
            &run_id,
            &path,
            None,
            if live {
                RunIoOperation::Refresh { worktree }
            } else {
                RunIoOperation::Changes { worktree }
            },
        ) {
            self.failed("Run action busy", "Try again shortly");
        }
    }

    fn refresh_run_evidence_finished(
        &mut self,
        ticket: &RunIoTicket,
        worktree: usize,
        result: Value,
    ) {
        let run = &result["run"];
        if run.get("error").is_some() {
            if let Some(current) = self.panels.run_evidence.as_mut() {
                current.git_error = run["message"].as_str().map(str::to_owned);
            }
            return;
        }
        let changes = &result["changes"];
        if changes.get("error").is_some() {
            if let Some(current) = self.panels.run_evidence.as_mut() {
                current.git_error = changes["message"].as_str().map(str::to_owned);
            }
            return;
        }
        self.apply_run_changes(&ticket.run_id, worktree, changes, false);
        if let Some(current) = self.panels.run_evidence.as_mut() {
            current.worktrees = run["worktrees"]
                .as_array()
                .map_or(current.worktrees, Vec::len);
        }
    }

    /// Opens retained run evidence in the existing Changes panel.
    pub(in crate::app) fn open_run_changes(&mut self, run_id: &str) {
        let live = self
            .panels
            .activity
            .runs
            .iter()
            .any(|run| run.run_id == run_id && run.disposition == "live");
        self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
        self.panels.run_evidence = Some(RunEvidence {
            details_loading: true,
            run_id: run_id.to_owned(),
            disposition: if live { "live" } else { "closed" }.into(),
            ..RunEvidence::default()
        });
        self.panels.changes = Changes {
            repo: "Run evidence".into(),
            ..Changes::default()
        };
        self.panels.agent_changes = None;
        self.panels.selected = 0;
        self.panels.first = 0;
        self.panels.diff_first = 0;
        self.set_panel("activity", true, true);
        if !self.start_run_io(run_id, "", None, RunIoOperation::Open { live })
            && let Some(run) = self.panels.run_evidence.as_mut()
        {
            run.details_loading = false;
            run.git_error = Some("Run details are busy; try again shortly".into());
        }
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
        self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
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
