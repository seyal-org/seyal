//! Exact, bounded reply-history navigation for one selected run.

use super::*;
use crate::app::panels::{ReplyTurn, RunView};

pub(super) fn retained_reply_turns(items: &[Value]) -> Vec<ReplyTurn> {
    let mut turns = items
        .iter()
        .filter(|event| event["kind"] == "turn_ended")
        .filter(|event| event["source"] == "reported")
        .filter(|event| {
            event["data"]["stop_reason"].as_str().is_some()
                && event["data"]["settled"].as_bool().is_some()
        })
        .filter_map(|event| {
            Some(ReplyTurn {
                generation: event["data"]["generation"].as_u64()?,
                state: event["data"]["state"].as_str().map(str::to_owned),
                stop_reason: event["data"]["stop_reason"].as_str().map(str::to_owned),
                settled: event["data"]["settled"].as_bool(),
            })
        })
        .collect::<Vec<_>>();
    turns.sort_by_key(|turn| turn.generation);
    turns.dedup_by_key(|turn| turn.generation);
    turns
}

impl App {
    /// Bind reply previews to the turn count before asynchronous work can refresh the run.
    pub(super) fn record_reply_request_turn_count(
        &mut self,
        run_id: &str,
        operation: &RunIoOperation,
    ) {
        if matches!(operation, RunIoOperation::Reply { .. })
            && let Some(run) = self
                .panels
                .run_evidence
                .as_mut()
                .filter(|run| run.run_id == run_id)
        {
            run.reply_text_turns = run.turns;
        }
    }

    pub(super) fn refresh_following_run_reply(&mut self, run_id: &str, path: &str) {
        if !self.panels.run_evidence.as_ref().is_some_and(|run| {
            run.run_id == run_id && run.view == RunView::Reply && run.reply_follow_latest
        }) {
            return;
        }
        if self.panels.run_io_tickets.len() + 2 > 4 {
            if let Some(run) = self.panels.run_evidence.as_mut() {
                run.reply_refresh_pending = true;
            }
            return;
        }
        self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
        if let Some(run) = self.panels.run_evidence.as_mut() {
            run.reply_refresh_pending = false;
            run.reply_history_refresh_pending = false;
            run.reply_selected_turn = None;
            run.reply_loading = true;
            run.reply_loaded = false;
            run.reply_text = None;
            run.reply_generation = None;
            run.reply_source = None;
            run.reply_provenance = None;
            run.reply_availability = "unknown".into();
            run.reply_unavailable_reason = None;
            run.reply_error = None;
            run.reply_history_loading = true;
            run.reply_history_complete = false;
            run.reply_history_error = None;
        }
        if !self.start_run_io(run_id, path, None, RunIoOperation::Reply { turn: None })
            && let Some(run) = self.panels.run_evidence.as_mut()
        {
            run.reply_loading = false;
            run.reply_error = Some("Reply is busy; try again shortly".into());
        }
        if !self.start_run_reply_history_io(run_id, path)
            && let Some(run) = self.panels.run_evidence.as_mut()
        {
            run.reply_history_loading = false;
            run.reply_history_complete = false;
            run.reply_history_error = Some("Turn history is busy; press V to retry".into());
        }
    }

    pub(in crate::app) fn select_run_reply_turn(&mut self, delta: isize) {
        let Some(run) = self.panels.run_evidence.as_ref().filter(|run| {
            run.view == RunView::Reply && run.reply_history_complete && !run.reply_turns.is_empty()
        }) else {
            return;
        };
        let current = run.reply_selected_turn.and_then(|generation| {
            run.reply_turns
                .iter()
                .position(|turn| turn.generation == generation)
        });
        let selected = current.map_or(run.reply_turns.len() - 1, |current| {
            current
                .saturating_add_signed(delta)
                .min(run.reply_turns.len() - 1)
        });
        let generation = run.reply_turns[selected].generation;
        if run.reply_selected_turn == Some(generation) {
            return;
        }
        let run_id = run.run_id.clone();
        let path = run.path.clone();
        self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
        if let Some(run) = self.panels.run_evidence.as_mut() {
            run.reply_selected_turn = Some(generation);
            run.reply_follow_latest = false;
            run.reply_refresh_pending = false;
            run.reply_loading = true;
            run.reply_loaded = false;
            run.reply_text = None;
            run.reply_generation = None;
            run.reply_source = None;
            run.reply_provenance = None;
            run.reply_availability = "unknown".into();
            run.reply_unavailable_reason = None;
            run.reply_error = None;
            run.reply_display_truncated = false;
        }
        if !self.start_run_io(
            &run_id,
            &path,
            Some(generation),
            RunIoOperation::Reply {
                turn: Some(generation),
            },
        ) && let Some(run) = self.panels.run_evidence.as_mut()
        {
            run.reply_loading = false;
            run.reply_error = Some("Reply is busy; try again shortly".into());
        }
        self.force_dirty = true;
    }

    pub(super) fn apply_run_reply_history(&mut self, ticket_id: u64, run_id: &str, result: Value) {
        let Some(run) = self.panels.run_evidence.as_mut().filter(|run| {
            run.run_id == run_id
                && run.view == RunView::Reply
                && run.reply_history_ticket == Some(ticket_id)
        }) else {
            return;
        };
        run.reply_history_ticket = None;
        run.reply_history_loading = false;
        if result.get("error").is_some() || result["run_id"].as_str() != Some(run_id) {
            run.reply_history_complete = false;
            run.reply_history_error =
                Some("Turn history is incomplete. Reopen Reply to retry.".into());
            self.force_dirty = true;
            return;
        }
        let items = result["items"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let selected = run.reply_selected_turn;
        let complete = result["complete"] == true && result["interior_gap"] != true;
        if complete {
            run.reply_turns = retained_reply_turns(items);
            run.prompt_excerpts = super::agent_changes::retained_prompt_excerpts(items);
            run.reply_history_gap = result["gap"] == true;
        }
        run.reply_history_complete = complete;
        run.reply_history_error = if run.reply_history_complete {
            None
        } else {
            Some("Turn history is incomplete. Reopen Reply to retry.".into())
        };
        if complete
            && !run.reply_follow_latest
            && selected.is_some_and(|generation| {
                !run.reply_turns
                    .iter()
                    .any(|turn| turn.generation == generation)
            })
        {
            run.reply_selected_turn = None;
            run.reply_text = None;
            run.reply_generation = None;
            run.reply_availability = "unavailable".into();
            run.reply_unavailable_reason =
                Some("The selected turn is no longer in retained history.".into());
        }
        self.force_dirty = true;
    }

    pub(super) fn apply_run_reply(
        &mut self,
        run_id: &str,
        requested_turn: Option<u64>,
        result: Value,
    ) {
        let Some(run) = self.panels.run_evidence.as_mut().filter(|run| {
            run.run_id == run_id
                && run.view == RunView::Reply
                && run.reply_selected_turn == requested_turn
        }) else {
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
            run.reply_unavailable_reason = None;
            run.reply_error = Some(super::panels::plain(
                result["message"]
                    .as_str()
                    .unwrap_or("Core cannot provide this reply"),
                120,
            ));
            self.force_dirty = true;
            return;
        }
        if result["run_id"].as_str() != Some(run_id)
            || result["untrusted"] != true
            || requested_turn.is_some_and(|turn| result["generation"].as_u64() != Some(turn))
        {
            run.reply_availability = "unavailable".into();
            run.reply_text = None;
            run.reply_error = Some("Core returned an unbound reply".into());
            self.force_dirty = true;
            return;
        }
        run.reply_generation = result["generation"].as_u64();
        if run.reply_selected_turn.is_none() {
            run.reply_selected_turn = run.reply_generation;
        }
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
        run.reply_unavailable_reason = if run.reply_availability == "unavailable" {
            let turn = run.reply_generation.and_then(|generation| {
                run.reply_turns
                    .iter()
                    .find(|turn| turn.generation == generation)
            });
            Some(if let Some(turn) = turn {
                if turn.settled == Some(false) {
                    "Turn did not settle; no qualified reply is available.".into()
                } else if turn
                    .stop_reason
                    .as_deref()
                    .is_some_and(|reason| reason != "end_turn")
                {
                    "Turn ended without a complete reply.".into()
                } else if run
                    .reply_source
                    .as_deref()
                    .is_some_and(|source| !matches!(source, "acp" | "reported"))
                {
                    "This turn has an unsupported reply source.".into()
                } else if run.reply_source.is_some() {
                    "Reply text was not retained for this turn.".into()
                } else {
                    "No reply was recorded for this turn.".into()
                }
            } else {
                "No completed turn is available in the loaded history.".into()
            })
        } else {
            None
        };
        run.reply_error = None;
        self.force_dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn history_candidates_are_reported_turn_ends_deduplicated_by_generation() {
        let items = vec![
            json!({"kind":"turn_ended","source":"reported","data":{"generation":9,"state":"idle","stop_reason":"end_turn","settled":true}}),
            json!({"kind":"turn_ended","source":"observed","data":{"generation":10}}),
            json!({"kind":"turn_ended","source":"reported","data":{"generation":7,"state":"idle","stop_reason":"cancelled","settled":false}}),
            json!({"kind":"turn_ended","source":"reported","data":{"generation":9,"state":"idle","stop_reason":"end_turn","settled":true}}),
        ];
        let turns = retained_reply_turns(&items);
        assert_eq!(
            turns.iter().map(|turn| turn.generation).collect::<Vec<_>>(),
            [7, 9]
        );
        assert_eq!(turns[0].stop_reason.as_deref(), Some("cancelled"));
        assert_eq!(turns[0].settled, Some(false));
    }
}
