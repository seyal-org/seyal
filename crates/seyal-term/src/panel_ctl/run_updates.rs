//! Coalesced refreshes for the currently open run detail.

use super::*;
use crate::app::panels::RunView;

impl App {
    pub(super) fn start_pending_run_reply_refresh(&mut self) {
        let Some(run) = self.panels.run_evidence.as_ref().filter(|run| {
            run.reply_refresh_pending && run.view == RunView::Reply && run.reply_follow_latest
        }) else {
            return;
        };
        if self.panels.run_io_tickets.len() + 2 > 4 {
            return;
        }
        let (run_id, path) = (run.run_id.clone(), run.path.clone());
        self.refresh_following_run_reply(&run_id, &path);
    }

    pub(super) fn start_pending_run_reply_history_refresh(&mut self) {
        let Some(run) = self.panels.run_evidence.as_ref().filter(|run| {
            run.reply_history_refresh_pending
                && run.view == RunView::Reply
                && !run.reply_follow_latest
                && run.reply_selected_turn.is_some()
        }) else {
            return;
        };
        if run.reply_history_loading || self.panels.run_io_tickets.len() >= 4 {
            return;
        }
        let (run_id, path) = (run.run_id.clone(), run.path.clone());
        if let Some(run) = self.panels.run_evidence.as_mut() {
            run.reply_history_refresh_pending = false;
            run.reply_history_loading = true;
        }
        if !self.start_run_reply_history_io(&run_id, &path)
            && let Some(run) = self.panels.run_evidence.as_mut()
        {
            run.reply_history_loading = false;
            run.reply_history_refresh_pending = true;
        }
    }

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
            && let Some(run) = self
                .panels
                .run_evidence
                .as_ref()
                .filter(|run| run.run_id == pending_run_id && !run.details_loading)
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
            // A run that changes while its detail is hidden (it may have ended and been erased) is
            // never shown again from memory. One that was live is read anew with the panel.
            if let Some(run) = self
                .panels
                .run_evidence
                .as_ref()
                .filter(|run| run.run_id == run_id)
            {
                let live = run.disposition == "live";
                self.clear_run_detail_for_context_change();
                self.panels.run_reopen = live.then(|| run_id.to_owned());
            }
            return;
        }
        let Some(run) = self.panels.run_evidence.as_ref() else {
            return;
        };
        // A closed run is read again too: a task can fail after it closed, and a prune or a
        // privacy deletion must take its words off the screen.
        if run.run_id != run_id {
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
}
