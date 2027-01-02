use super::*;

impl App {
    pub(super) fn active_session(&self) -> Option<&str> {
        // A page tab shows no pane: the pane behind it has no session a person is at.
        if self.window_tab_front() {
            return None;
        }
        self.views
            .iter()
            .find(|v| v.pane == self.focused)
            .map(|v| v.session.as_str())
    }
    /// The one place the pending requests or the dismissed set change. When a different request
    /// ends up first in line it starts its own half-second wait, and what was typed or selected
    /// for the old one (the highlighted option, the prompt text) is dropped: nothing meant for
    /// the old request can answer one that was never drawn. (Answering also needs
    /// `answer_enabled` at the key.)
    pub(super) fn replace_pending(&mut self, change: impl FnOnce(&mut Self)) {
        let id_of = |app: &Self| {
            app.eligible_request()
                .map(|r| r["id"].as_str().unwrap_or("").to_owned())
        };
        let before = id_of(self);
        change(self);
        let after = id_of(self);
        if before != after {
            self.selected = 0;
            self.attention_query.clear();
            self.attention_edit = Default::default();
            self.card_checked.clear();
            self.card_details = false;
            self.card_scroll = 0.0;
            self.card_seen_end = false;
            self.card_error = None;
            self.card_focus = self
                .eligible_request()
                .map_or(request_layout::Target::Deny, Self::default_card_focus);
        }
        self.attention_shown_at = shown_at_after_refresh(
            before.as_deref(),
            after.as_deref(),
            self.attention_shown_at,
            Instant::now(),
        );
    }
    /// Whether a frame has shown approval `id` in full for at least the half second.
    pub(super) fn drawn_long_enough(&self, id: &str, now: Instant) -> bool {
        let drawn = self.drawn_approval.borrow();
        let since = drawn.as_ref().filter(|(d, _)| d == id).map(|(_, at)| *at);
        rules::seen_long_enough(since, None, now)
    }
    /// Removes an answered request from the list.
    pub(super) fn drop_request(&mut self, id: &str) {
        self.replace_pending(|app| {
            let had = app.pending_requests.len();
            app.pending_requests.retain(|other| other["id"] != id);
            // The badge counts what waits in all: an answered request is one fewer until the
            // next read says otherwise.
            if app.pending_requests.len() < had {
                app.pending_total = app.pending_total.saturating_sub(1);
            }
            app.dismissed_approvals.remove(id);
        });
    }
    /// Reloads the pending requests from the runtime (`clear_dismissed`: also forgets which
    /// approvals were dismissed with Escape).
    pub(super) fn reload_pending(&mut self, clear_dismissed: bool) {
        // Cleared before the refresh: paging looks past dismissed approvals.
        self.replace_pending(|app| {
            if clear_dismissed {
                app.dismissed_approvals.clear();
            }
            app.refresh_pending();
        });
    }
    pub(super) fn eligible_request(&self) -> Option<&Value> {
        self.pending_requests.iter().find(|request| {
            !self
                .dismissed_approvals
                .contains(request["id"].as_str().unwrap_or(""))
        })
    }
}
