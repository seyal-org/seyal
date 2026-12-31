//! What the window itself does with a review: opening the wide view, the All / Since sent choice,
//! undoing one hunk (asked first, Cancel focused) and putting it back, and the palette's rows.
//! Every change to the repository is a Core action (`changes.revert_hunk`) made off the UI
//! thread.

use super::super::confirm;
use super::super::panels::{self, DiffKind};
use super::super::*;
use super::Reply;

const REVERT: &str = "changes.revert_hunk";
const OPEN: &str = "ui.review.open";
const SEND: &str = "ui.review.send";

/// The agents Core named in an `active_writer` refusal (`["name"] is working in ...`).
pub(super) fn writers(message: &str) -> String {
    let names: Vec<String> = message
        .split('"')
        .skip(1)
        .step_by(2)
        .take(3)
        .map(|n| panels::plain(n, 48))
        .filter(|n| !n.is_empty())
        .collect();
    if names.is_empty() {
        "An agent".into()
    } else {
        names.join(", ")
    }
}

/// A card that asks before the working file changes; Cancel is focused.
fn card(
    title: &str,
    subject: String,
    detail: String,
    label: &str,
    params: Value,
) -> confirm::Confirm {
    confirm::Confirm {
        title: title.into(),
        subject,
        detail,
        agents: Some("A checkpoint is saved first; you can undo this.".into()),
        action: REVERT.into(),
        params,
        label: label.into(),
        focus: 0,
        remember: None,
        dont_ask: false,
        confirm_value: None,
        rich: None,
    }
}

impl App {
    /// The wide view is up, or under a dialog of its own.
    pub(in crate::app) fn review_view_up(&self) -> bool {
        self.overlay == Overlay::ReviewView || self.cx_review_is_under()
    }

    /// Opens the wide review view over the panes, and reads what it shows.
    pub(in crate::app) fn review_open_view(&mut self) {
        let repo = self
            .panels
            .focused_row()
            .and_then(|r| r.repo.clone())
            .unwrap_or_default();
        self.cx_let_go();
        // The view shows the checkout: a retained run's or an agent's changes are closed first.
        self.close_agent_changes();
        self.panels.review.mode = panels::ReviewMode::Normal;
        self.set_overlay(Overlay::ReviewView);
        let view = &mut self.panels.review.view;
        view.orphan = None;
        view.first = 0;
        view.file_first = 0;
        view.cursor = 0;
        view.anchor = None;
        view.comment = None;
        view.armed = None;
        view.hover = None;
        if !repo.is_empty() {
            self.panels.changes_at = Some(Instant::now());
            self.request_changes(repo);
        }
        self.announce("Review view".to_owned());
        self.force_dirty = true;
        self.sync();
    }

    /// Reads the changes of the shown checkout again.
    pub(in crate::app) fn review_reread(&mut self) {
        let repo = self.panels.review.repo.clone();
        // A retained run or an agent's changes own the list: leave them alone.
        if self.panels.agent_changes.is_some()
            || self.panels.run_evidence.is_some()
            || repo.is_empty()
            || self.panels.focused_row().and_then(|r| r.repo.as_ref()) != Some(&repo)
        {
            return;
        }
        self.panels.changes_at = Some(Instant::now());
        self.request_changes(repo);
    }

    /// All changes, or only those since the last send.
    pub(in crate::app) fn review_set_since(&mut self, on: bool) {
        if (on && !self.panels.since_known()) || self.panels.review.show_since == on {
            return;
        }
        let review = &mut self.panels.review;
        review.show_since = on;
        review.select = None;
        review.view.first = 0;
        review.view.cursor = 0;
        review.view.file_changed();
        self.panels.diff_first = 0;
        self.panels.first = 0;
        self.announce(if on {
            "Changes since you sent".to_owned()
        } else {
            "All changes".to_owned()
        });
        self.force_dirty = true;
        self.review_reread();
        self.sync();
    }

    /// Asks before undoing the hunk that diff row `at` belongs to.
    pub(in crate::app) fn review_ask_undo(&mut self, at: usize) {
        let (lines, _) = self.panels.review_rows();
        let Some(header) = (0..=at.min(lines.len().saturating_sub(1)))
            .rev()
            .find(|&i| lines.get(i).is_some_and(|l| l.0 == DiffKind::Hunk))
        else {
            return;
        };
        if !panels::hunk_undoable(&self.panels, &lines, header) {
            return;
        }
        let Some(file) = self.panels.selected_file().map(|f| f.path.clone()) else {
            return;
        };
        let review = &self.panels.review;
        let hunk = lines[header].1.clone();
        let range = panels::hunk_range(&hunk);
        let params = json!({
            "path": review.repo,
            "file": file,
            "tree": review.tree,
            "base": review.base,
            "hunk": hunk,
        });
        self.confirm = Some(card(
            "Undo this change?",
            format!("{file}, {range}"),
            "Only the working file changes.".into(),
            "Undo Change",
            params,
        ));
        self.review_show_confirm("Undo this change? Cancel is focused");
    }

    fn review_show_confirm(&mut self, words: &str) {
        self.cx_keep_under();
        self.announce(words.to_owned());
        self.set_overlay(Overlay::Confirm);
        self.force_dirty = true;
        self.sync();
    }

    /// Puts the last undone hunk back.
    pub(in crate::app) fn review_undo_last(&mut self) {
        if let Some(params) = self.panels.review.undo.clone() {
            self.review_revert(params);
        }
    }

    fn review_revert(&mut self, params: Value) {
        // One undo at a time: a second press would act on a file that is changing.
        if std::mem::replace(&mut self.panels.review.reverting, true) {
            return;
        }
        let repo = self.panels.review.repo.clone();
        let sent = params.clone();
        self.review_call(REVERT, params, move |value| Reply::Reverted {
            repo,
            params: sent,
            value,
        });
    }

    /// Actions this window runs itself: the card's accept and the palette's review rows.
    pub(in crate::app) fn review_action(&mut self, name: &str, params: &Value) -> bool {
        match name {
            REVERT => self.review_revert(params.clone()),
            OPEN => self.review_open_view(),
            SEND => {
                if !self.panels.review_here() {
                    self.review_open_view();
                }
                if self.panels.review.listing || !self.panels.review_bound() {
                    self.review_status("Reading comments. Press S to send");
                } else {
                    self.review_send();
                }
            }
            _ => return false,
        }
        true
    }

    /// The answer to an undo (`params` had `hunk`) or to a put-back (`params` had `from`).
    pub(super) fn review_reverted(&mut self, repo: &str, params: Value, value: &Value) {
        if self.panels.review.repo != repo {
            self.review_reverted_elsewhere(repo, &params, value);
            return;
        }
        self.panels.review.reverting = false;
        let back = params.get("from").is_some();
        if let Some(error) = value.get("error").filter(|e| !e.is_null()) {
            let code = error["code"].as_str().unwrap_or("");
            let message = panels::plain(
                error["message"].as_str().unwrap_or("That did not work"),
                300,
            );
            if code == "active_writer" && params["allow_active"] != true {
                self.review_ask_again(params, &message);
                return;
            }
            if back && code == "stale" {
                // The file moved on: that step can no longer be taken.
                self.panels.review.undo = None;
            }
            self.review_status(message);
        } else {
            let verified = value["verified"] != false;
            let undo = &value["undo"];
            let next = (undo["action"] == REVERT && undo["params"].is_object())
                .then(|| undo["params"].clone());
            let safety = panels::plain(value["safety_checkpoint"].as_str().unwrap_or(""), 80);
            self.panels.review.undo = if back { None } else { next };
            match (back, verified, self.panels.review.undo.is_some()) {
                (true, true, _) => self.review_status("Change put back"),
                (true, false, _) => self.review_status("Change put back, not verified"),
                (false, _, false) => {
                    self.review_status(format!("Change undone. Safety checkpoint {safety}"));
                }
                // The footer's own words say it, beside the comment counts.
                (false, true, true) => {
                    self.panels.review.status = None;
                    self.announce("Change undone".to_owned());
                }
                (false, false, true) => self.review_status("Change undone, not verified"),
            }
        }
        self.panels.review.view.file_changed();
        self.review_reread();
        self.review_refresh();
        self.force_dirty = true;
    }

    /// The answer came after another checkout took the view: the file may have changed all the
    /// same, so say so in a notice.
    fn review_reverted_elsewhere(&mut self, repo: &str, params: &Value, value: &Value) {
        let file = panels::plain(params["file"].as_str().unwrap_or("a file"), 200);
        let folder = panels::folder_name(repo);
        match value.get("error").filter(|e| !e.is_null()) {
            Some(error) => {
                let message = error["message"].as_str().unwrap_or("That did not work");
                self.failed(
                    "Change not undone",
                    format!("{file} in {folder}: {}", panels::plain(message, 300)),
                );
            }
            None => {
                let what = if params.get("from").is_some() {
                    "put back"
                } else {
                    "undone"
                };
                self.confirm(format!("Change {what} in {file} ({folder})"));
            }
        }
    }

    /// An agent works in the checkout: a second question, naming it.
    fn review_ask_again(&mut self, mut params: Value, message: &str) {
        if !matches!(self.overlay, Overlay::None | Overlay::ReviewView) {
            self.review_status(message.to_owned());
            return;
        }
        let file = panels::plain(params["file"].as_str().unwrap_or("this file"), 200);
        let detail = format!("{} is working in this checkout.", writers(message));
        params["allow_active"] = json!(true);
        self.confirm = Some(card(
            "Undo while an agent works?",
            file,
            detail.clone(),
            "Undo Anyway",
            params,
        ));
        self.review_show_confirm(&format!(
            "Undo while an agent works? {detail} Cancel is focused"
        ));
    }

    /// The palette's rows, only for a pane in a repository.
    pub(in crate::app) fn review_palette_rows(&self) -> Vec<Value> {
        if self
            .panels
            .focused_row()
            .and_then(|r| r.repo.as_ref())
            .is_none()
        {
            return Vec::new();
        }
        let row = |title: &str, about: &str, action: &str| {
            super::super::palette_rows::local_row(
                title,
                about,
                "Review",
                json!({"action": action, "params": {}}),
            )
        };
        vec![
            row(
                "Review Changes",
                "Open the wide review view: diff, comments and send.",
                OPEN,
            ),
            row(
                "Send Review Comments",
                "Send the open comments to a running agent.",
                SEND,
            ),
        ]
    }
}
