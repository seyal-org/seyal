#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum RunView {
    #[default]
    Now,
    Timeline,
    Reply,
    Changes,
    Tasks,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct RunTask {
    pub id: String,
    pub kind: String,
    /// Raw Core status retained for filtering and compatibility.
    pub status: String,
    /// Canonical Core state id corresponding to `state_word`.
    pub state_id: String,
    /// Canonical Core lifecycle label for people.
    pub state_word: String,
    pub delivery: String,
    pub source: String,
    pub inferred_source: Option<String>,
    pub run_id: Option<String>,
    pub verified: Option<bool>,
    pub submission_generation: Option<u64>,
    pub thread: Option<String>,
}

impl RunTask {
    /// The receipt in plain words, for the list: what kind of task, where it stands and whether
    /// its message arrived. Receipts keep no task text, so none is shown; ids and the rest are
    /// in [`Self::display_label`], which the expanded row shows.
    pub(in crate::app) fn words(&self, selected_run_id: &str) -> String {
        let kind = if self.kind.is_empty() || self.kind == "unknown" {
            "Task".to_owned()
        } else {
            format!(
                "{} task",
                super::right::activity_groups::kind_words(&self.kind.replace(['_', '-'], " "))
            )
        };
        let state = if self.state_word.is_empty() {
            &self.status
        } else {
            &self.state_word
        };
        let mut parts = vec![kind];
        if !state.is_empty() && state != "unknown" {
            parts.push(state.to_lowercase());
        }
        match self.delivery.as_str() {
            "" | "unknown" => {}
            "delivered" => parts.push("delivered".into()),
            "delivering" => parts.push("being delivered".into()),
            other => parts.push(other.replace(['_', '-'], " ")),
        }
        if self.source == "unavailable" {
            parts.push("its reply is not available".into());
        }
        if self
            .run_id
            .as_deref()
            .is_some_and(|run_id| !run_id.is_empty() && run_id != selected_run_id)
        {
            parts.push("done by another agent".into());
        }
        parts.join(", ")
    }

    pub(in crate::app) fn display_label(&self, selected_run_id: &str, expanded: bool) -> String {
        let mut parts = vec![self.id.clone()];
        if !self.kind.is_empty() && self.kind != "unknown" {
            parts.push(self.kind.clone());
        }
        let state_word = if self.state_word.is_empty() {
            &self.status
        } else {
            &self.state_word
        };
        for value in [state_word, &self.delivery] {
            if !value.is_empty() && value != "unknown" {
                parts.push(value.clone());
            }
        }
        if self.source == "unavailable" {
            parts.push("reply unavailable".into());
        } else if !self.source.is_empty() && self.source != "unknown" {
            parts.push(self.source.clone());
        }
        if expanded {
            parts.push(format!(
                "verified {}",
                self.verified
                    .map(|verified| verified.to_string())
                    .unwrap_or_else(|| "unknown".into())
            ));
            if let Some(source) = self.inferred_source.as_deref().filter(|s| !s.is_empty()) {
                parts.push(format!("inferred source {source}"));
            }
            if let Some(generation) = self.submission_generation {
                parts.push(format!("submission generation {generation}"));
            }
            if let Some(thread) = self.thread.as_deref().filter(|s| !s.is_empty()) {
                parts.push(format!("thread {thread}"));
            }
        }
        if let Some(run_id) = self
            .run_id
            .as_deref()
            .filter(|run_id| !run_id.is_empty() && *run_id != selected_run_id)
        {
            parts.push(format!("worker run {run_id}"));
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum RunTargetKey {
    Task(String),
    Approval(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct ReplyTurn {
    pub generation: u64,
    pub state: Option<String>,
    pub stop_reason: Option<String>,
    pub settled: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct RunApproval {
    pub id: String,
    pub title: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct RunEvidence {
    pub details_loading: bool,
    pub run_id: String,
    pub session: String,
    pub agent: String,
    pub pane: Option<String>,
    pub worktree: usize,
    pub worktrees: usize,
    pub worktrees_known: bool,
    pub path: String,
    pub home_path: Option<String>,
    pub link_kind: String,
    pub driver: Option<String>,
    pub base: String,
    pub head: String,
    pub initial: String,
    pub end: String,
    pub commits: Vec<String>,
    /// Bounded, source-labelled Core timeline summaries for the selected run.
    pub timeline: Vec<super::right::story::TimelineLine>,
    /// The recorded events as Core kept them, for Details (bounded like the timeline).
    pub raw_events: Vec<String>,
    pub timeline_next: u64,
    pub timeline_more: bool,
    pub timeline_new_activity: bool,
    pub timeline_inflight: Option<u64>,
    pub view: RunView,
    pub timeline_gap: bool,
    pub timeline_text_available: bool,
    pub timeline_error: Option<String>,
    /// Opt-in, bounded prompt excerpts keyed to the exact retained turn generation.
    pub prompt_excerpts: Vec<(u64, String)>,
    /// The answer text Core kept for each turn (only when saving run text is on).
    pub reply_excerpts: Vec<(u64, String)>,
    /// The agent that gave this run its task, when the run list names it.
    pub parent_agent: Option<String>,
    /// The title of the task the run was given, when Core kept it.
    pub title: Option<String>,
    /// Whether a task receipt names this run as the one a task was given to.
    pub task_given: bool,
    /// Whether a task given to this run is recorded as failed.
    pub task_failed: bool,
    /// Whether the agent itself has stated anything in the events seen so far.
    pub reports_seen: bool,
    /// Reply text is fetched only after the person opens the Reply view.
    pub reply_loaded: bool,
    /// The run's turn count when the reply request was queued.
    pub reply_text_turns: Option<u64>,
    pub reply_loading: bool,
    pub reply_generation: Option<u64>,
    pub reply_turns: Vec<ReplyTurn>,
    pub reply_selected_turn: Option<u64>,
    pub reply_follow_latest: bool,
    pub reply_refresh_pending: bool,
    pub reply_history_refresh_pending: bool,
    pub reply_history_loading: bool,
    pub reply_history_ticket: Option<u64>,
    pub reply_history_complete: bool,
    pub reply_history_gap: bool,
    pub reply_history_error: Option<String>,
    pub reply_unavailable_reason: Option<String>,
    pub reply_text: Option<String>,
    pub reply_source: Option<String>,
    pub reply_provenance: Option<String>,
    pub reply_availability: String,
    pub reply_error: Option<String>,
    pub reply_display_truncated: bool,
    pub earlier_changes: Option<String>,
    pub exclusive_writer_verified: bool,
    pub stale: bool,
    pub run_state: String,
    pub has_state_projection: bool,
    pub state_mark: Option<super::StateMark>,
    pub source: String,
    pub disposition: String,
    pub pinned: bool,
    pub pinned_known: bool,
    pub parent_run_id: Option<String>,
    pub root_run_id: String,
    pub tasks: Vec<RunTask>,
    pub selected_target: Option<RunTargetKey>,
    pub selection_disarmed: bool,
    pub expanded_task_id: Option<String>,
    pub tasks_truncated: bool,
    pub unresolved_tasks_included: usize,
    pub unresolved_tasks_omitted: usize,
    pub approvals: Vec<RunApproval>,
    pub approvals_error: Option<String>,
    pub subagents: Vec<String>,
    pub reported_activity: Option<String>,
    pub reported_plan: Option<String>,
    pub usage: Option<String>,
    pub adapter_health: Option<String>,
    pub turns: Option<u64>,
    pub submission_generation: Option<u64>,
    pub submission_settled: Option<bool>,
    pub turn_started_ms: Option<u64>,
    pub tools: Option<u64>,
    pub task_count: Option<usize>,
    pub repo_count: Option<usize>,
    pub known_files: Vec<String>,
    pub state_since_ms: Option<u64>,
    pub stalled: Option<bool>,
    pub last_activity_ms: Option<u64>,
    pub ended_ms: Option<u64>,
    pub attention: Option<String>,
    pub wait: String,
    pub git_error: Option<String>,
    pub git_loaded: bool,
    /// What kind of agent the run is, as Core names it.
    pub kind: String,
    pub started_ms: Option<u64>,
    /// Files the recorded Git evidence says the run changed.
    pub files_touched: Option<usize>,
    /// Whether the Summary's Details are open. Session-only: a reopened run starts closed.
    pub details_open: bool,
    /// The failed task the Summary offers choices for, read from Core when it is shown.
    pub failure: Option<super::failed_task::FailedTask>,
    /// Failed tasks the person has already dealt with here.
    pub failure_handled: Vec<String>,
    /// The task ids and statuses the failed-task card was last read for, and the ones being read.
    pub failure_read: Vec<(String, String)>,
    pub failure_reading: Vec<(String, String)>,
}

impl RunEvidence {
    pub(in crate::app) fn target_key_at(&self, index: usize) -> Option<RunTargetKey> {
        if let Some(task) = self.tasks.get(index) {
            return Some(RunTargetKey::Task(task.id.clone()));
        }
        self.approvals
            .get(index.saturating_sub(self.tasks.len()))
            .map(|approval| RunTargetKey::Approval(approval.id.clone()))
    }

    pub(in crate::app) fn target_index(&self, target: &RunTargetKey) -> Option<usize> {
        match target {
            RunTargetKey::Task(id) => self.tasks.iter().position(|task| task.id == *id),
            RunTargetKey::Approval(id) => self
                .approvals
                .iter()
                .position(|approval| approval.id == *id)
                .map(|index| self.tasks.len() + index),
        }
    }

    pub(super) fn reply_rows(&self, width: f32) -> Vec<String> {
        let selected_turn = self.reply_selected_turn.or(self.reply_generation);
        let status = format!(
            "Turn {} · {}{}{}",
            selected_turn
                .map(|generation| generation.to_string())
                .unwrap_or_else(|| "unknown".into()),
            if self.reply_loading {
                "loading"
            } else {
                &self.reply_availability
            },
            self.reply_source
                .as_ref()
                .map(|source| format!(" · {source}"))
                .unwrap_or_default(),
            self.reply_provenance
                .as_ref()
                .map(|provenance| format!(" · {provenance}"))
                .unwrap_or_default()
        );
        let mut rows = super::super::kit::wrap_lines(&status, width, 12.0, 4);
        let prompt = selected_turn
            .and_then(|generation| {
                self.prompt_excerpts
                    .iter()
                    .find(|(candidate, _)| *candidate == generation)
                    .map(|(_, text)| (generation, text))
            })
            .map(|(generation, text)| {
                format!("Prompt · turn {generation} · {}", super::plain(text, 4096))
            })
            .unwrap_or_else(|| "Prompt excerpt unavailable in the loaded retained events".into());
        rows.extend(super::super::kit::wrap_lines(&prompt, width, 12.0, 16));
        if let Some(error) = &self.reply_error {
            rows.extend(super::super::kit::wrap_lines(
                &format!("Unavailable · {}", super::plain(error, 120)),
                width,
                12.0,
                8,
            ));
        }
        if self.reply_history_loading {
            rows.extend(super::super::kit::wrap_lines(
                "Loading retained turn history…",
                width,
                12.0,
                2,
            ));
        }
        if let Some(error) = &self.reply_history_error {
            rows.extend(super::super::kit::wrap_lines(error, width, 12.0, 4));
        }
        if let Some(reason) = &self.reply_unavailable_reason {
            rows.extend(super::super::kit::wrap_lines(reason, width, 12.0, 4));
        }
        let mut display_truncated = self.reply_display_truncated;
        if let Some(text) = &self.reply_text {
            const MAX_REPLY_ROWS: usize = 4096;
            let lines = text.split('\n').collect::<Vec<_>>();
            for (index, line) in lines.iter().enumerate() {
                let remaining = MAX_REPLY_ROWS.saturating_sub(rows.len());
                if remaining == 0 {
                    display_truncated = true;
                    break;
                }
                if line.is_empty() {
                    rows.push(String::new());
                    continue;
                }
                let wrapped =
                    super::super::kit::wrap_lines(line, width, 12.0, remaining.saturating_add(1));
                if wrapped.len() > remaining {
                    display_truncated = true;
                    rows.extend(wrapped.into_iter().take(remaining));
                    break;
                }
                rows.extend(wrapped);
                if rows.len() >= MAX_REPLY_ROWS {
                    display_truncated = index + 1 < lines.len();
                    break;
                }
            }
        } else if !self.reply_loading
            && self.reply_error.is_none()
            && self.reply_unavailable_reason.is_none()
        {
            rows.extend(super::super::kit::wrap_lines(
                "No reply text is available for this turn.",
                width,
                12.0,
                4,
            ));
        }
        if display_truncated {
            rows.extend(super::super::kit::wrap_lines(
                "Reply display capped. Use run.reply to retrieve the full bounded text.",
                width,
                12.0,
                64,
            ));
        }
        rows.extend(super::super::kit::wrap_lines(
            "Reply text is untrusted input.",
            width,
            12.0,
            2,
        ));
        rows
    }

    /// How many lines the Summary's list has.
    pub(super) fn now_rows(&self) -> usize {
        let summary = super::run_now::now_summary(self, 0);
        summary.selectable()
    }
}

/// Whether a task with `status` is still unresolved.
pub(in crate::app) fn task_is_open(status: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_rows_measure_wrapping_and_keep_unicode_multiline_boundaries() {
        let run = RunEvidence {
            reply_loaded: true,
            reply_generation: Some(7),
            reply_selected_turn: Some(7),
            reply_availability: "complete".into(),
            reply_text: Some("first line\n\nこんにちは世界 and a longer second line".into()),
            prompt_excerpts: vec![
                (7, "the exact saved prompt excerpt".into()),
                (9, "a different turn prompt".into()),
            ],
            ..Default::default()
        };
        let rows = run.reply_rows(96.0);
        let rendered = rows.join("\n");
        assert!(rendered.contains("first") && rendered.contains("line"));
        assert!(rows.iter().any(|row| row.contains("こんにちは")));
        assert!(rendered.contains("Prompt"), "{rendered:?}");
        let flattened = rows.join("").replace(' ', "");
        assert!(
            flattened.contains("theexactsavedpromptexcerpt"),
            "{flattened:?}"
        );
        assert!(!flattened.contains("adifferentturnprompt"), "{flattened:?}");
        assert!(
            rows.iter().any(String::is_empty),
            "blank lines are preserved"
        );
        assert!(
            rows.iter()
                .filter(|row| !row.is_empty())
                .all(|row| crate::app::kit::text_width(row, 12.0) <= 96.0)
        );
    }

    #[test]
    fn capped_display_says_the_reply_is_an_excerpt() {
        let run = RunEvidence {
            reply_loaded: true,
            reply_generation: Some(7),
            reply_availability: "complete".into(),
            reply_text: Some(
                std::iter::repeat_n("x", 5000)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            ..Default::default()
        };
        let rows = run.reply_rows(160.0);
        assert!(
            rows.join(" ").contains("Reply display capped"),
            "{}",
            rows.iter()
                .rev()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join(" | ")
        );
    }

    #[test]
    fn unavailable_turn_keeps_its_generation_and_reason_visible() {
        let run = RunEvidence {
            view: RunView::Reply,
            reply_selected_turn: Some(4),
            reply_availability: "unavailable".into(),
            reply_unavailable_reason: Some("Turn ended without a complete reply.".into()),
            ..Default::default()
        };
        let text = run.reply_rows(180.0).join(" ");
        assert!(text.contains("Turn 4"));
        assert!(text.contains("unavailable"));
        assert!(text.contains("Turn ended without a complete reply."));
    }
}
