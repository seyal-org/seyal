use super::{App, RunApproval, RunView, Value};
use crate::app::appearance::StateMark;

pub(super) fn matching_agent<'a>(run: &Value, agent: &'a Value) -> Option<&'a Value> {
    (run["disposition"] == "live"
        && run["run_id"].as_str().is_some()
        && run["session"].as_str().is_some()
        && agent["run_id"] == run["run_id"]
        && agent["session"] == run["session"])
        .then_some(agent)
}

pub(super) fn state_projection(agent: Option<&Value>) -> (bool, Option<StateMark>) {
    (
        agent.is_some_and(|agent| agent.get("state_id").is_some()),
        agent.and_then(StateMark::parse),
    )
}

impl App {
    pub(in crate::app) fn refresh_live_run_finished(&mut self, result: Value) {
        let row = &result["run"];
        if row.get("error").is_some() {
            if row["error"] == "not_found" && self.panels.run_evidence.is_some() {
                // The run was pruned or erased: nothing of it stays on screen.
                let gone = self
                    .panels
                    .run_evidence
                    .as_ref()
                    .map(|run| run.run_id.clone());
                self.clear_run_detail_for_context_change();
                if let Some(gone) = gone {
                    self.panels.activity.runs.retain(|item| item.run_id != gone);
                }
                self.force_dirty = true;
                return;
            }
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
        let selected_target = run.selected_target.clone();
        let expanded_task_id = run.expanded_task_id.clone();
        run.run_state = row["state"].as_str().unwrap_or("").to_owned();
        (run.has_state_projection, run.state_mark) =
            state_projection(matching_agent(row, &result["agent"]));
        run.source = row["source"].as_str().unwrap_or("").to_owned();
        run.disposition = row["disposition"].as_str().unwrap_or("").to_owned();
        run.stale = row["disposition"] == "live";
        run.pinned = row["pinned"] == true;
        run.pinned_known = row.get("pinned").is_some();
        run.turns = row["turns"].as_u64();
        run.task_failed = row["task_failed"] == true;
        run.task_given = row["task_given"] == true;
        run.title = row["title"]
            .as_str()
            .filter(|title| !title.is_empty())
            .map(|title| crate::app::panels::plain(title, 48));
        run.ended_ms = row["ended_ms"].as_u64();
        run.files_touched = row["files_touched"].as_u64().map(|n| n as usize);
        run.submission_generation = row["submission_generation"].as_u64();
        run.submission_settled = row["submission_settled"].as_bool();
        run.turn_started_ms = row["turn_started_ms"].as_u64();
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
                    id: crate::app::panels::plain(request["id"].as_str()?, 96),
                    title: crate::app::panels::plain(
                        request["title"].as_str().unwrap_or("Approval"),
                        96,
                    ),
                    kind: crate::app::panels::plain(
                        request["kind"].as_str().unwrap_or("request"),
                        24,
                    ),
                })
            })
            .collect();
        run.approvals_error = result["requests"]["message"]
            .as_str()
            .or_else(|| result["requests"]["error"]["message"].as_str())
            .map(|message| crate::app::panels::plain(message, 120));
        if let Some(tasks) = row["tasks"].as_object() {
            let (parsed, included, omitted) = super::super::run_tasks::parse_run_tasks(tasks);
            run.tasks_truncated = parsed.len() < tasks.len();
            run.tasks = parsed;
            run.unresolved_tasks_included = included;
            run.unresolved_tasks_omitted = omitted;
            run.task_count = Some(tasks.len());
        }
        run.expanded_task_id =
            expanded_task_id.filter(|id| run.tasks.iter().any(|task| &task.id == id));
        let selected_index = selected_target
            .as_ref()
            .and_then(|target| run.target_index(target));
        run.selected_target = selected_index.and_then(|_| selected_target.clone());
        let selection_was_lost = selected_target.is_some() && selected_index.is_none();
        if selected_index.is_some() {
            run.selection_disarmed = false;
        } else if selection_was_lost {
            run.selection_disarmed = true;
        }
        let target_count = run.tasks.len() + run.approvals.len();
        let task_view = run.view == RunView::Tasks;
        let changed = before != *run;
        let refresh_reply = run.view == RunView::Reply
            && run.reply_follow_latest
            && (before.turns != run.turns || before.run_state != run.run_state);
        let refresh_reply_history = run.view == RunView::Reply
            && !run.reply_follow_latest
            && run.reply_selected_turn.is_some()
            && (before.turns != run.turns
                || before.submission_generation != run.submission_generation
                || before.submission_settled != run.submission_settled
                || before.turn_started_ms != run.turn_started_ms);
        let reply_run_id = run.run_id.clone();
        let reply_path = run.path.clone();
        let _ = run;
        if task_view && let Some(index) = selected_index {
            self.panels.selected = index;
            self.panels.first = crate::app::panels::keep_visible(
                self.panels.first,
                index,
                self.geometry()
                    .right_panel
                    .map(|rect| crate::app::panels::panel_layout(rect, &self.panels).list_rows())
                    .unwrap_or(1),
                target_count,
            );
        } else if task_view && selection_was_lost {
            self.panels.selected = self.panels.selected.min(target_count.saturating_sub(1));
        }
        if changed || selection_was_lost {
            self.force_dirty = true;
        }
        if refresh_reply {
            self.refresh_following_run_reply(&reply_run_id, &reply_path);
        } else if refresh_reply_history && let Some(run) = self.panels.run_evidence.as_mut() {
            run.reply_history_refresh_pending = true;
        }
        self.start_pending_run_reply_history_refresh();
        self.refresh_failed_card(false);
    }
}
