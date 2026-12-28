//! Coalesced refreshes for the currently open run detail.

use super::*;
use crate::app::panels::RunView;

impl App {
    pub(super) fn start_pending_run_update(&mut self) {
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

    pub(super) fn run_detail_is_visible(&self) -> bool {
        matches!(self.panels.mode, RightMode::Changes | RightMode::Activity)
            && self.panels.right_shown()
            && self.panel_plan().right > 0.0
            && self.panels.run_evidence.is_some()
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
        let reply_view = run.view == RunView::Reply;
        let follow_latest = run.reply_follow_latest;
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
        if reply_view {
            self.panels.run_view_generation = self.panels.run_view_generation.wrapping_add(1);
            if follow_latest && let Some(run) = self.panels.run_evidence.as_mut() {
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
            }
            if let Some(run) = self.panels.run_evidence.as_mut() {
                run.reply_history_loading = true;
                run.reply_history_complete = false;
                run.reply_history_error = None;
            }
        }
        let _ = self.start_run_io(run_id, &path, None, RunIoOperation::Update);
        if reply_view {
            if follow_latest
                && !self.start_run_io(run_id, &path, None, RunIoOperation::Reply { turn: None })
                && let Some(run) = self.panels.run_evidence.as_mut()
            {
                run.reply_loading = false;
                run.reply_error = Some("Reply is busy; try again shortly".into());
            }
            if !self.start_run_io(run_id, &path, None, RunIoOperation::ReplyHistory)
                && let Some(run) = self.panels.run_evidence.as_mut()
            {
                run.reply_history_loading = false;
                run.reply_history_complete = false;
                run.reply_history_error = Some("Turn history is busy; press V to retry".into());
            }
        }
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
}
