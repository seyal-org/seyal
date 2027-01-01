//! What the comment box and the Send sheet ask of Core, and what Core's answers do. An answer is
//! taken only by the request it belongs to: one for an earlier request, another checkout or a
//! closed box changes nothing on screen.

use super::form::Choice;
use super::panels::review_composer::Place;
use super::panels::{self, Comment, ReviewMode, ReviewTarget, parse_comments, parse_since};
use super::*;

pub(super) use super::panels::REVIEW_OFF_NOTE as OFF_NOTE;

/// Agents listed in the send form.
pub(super) const MAX_AGENTS: usize = 100;

/// An answer to a review call made off the UI thread.
#[derive(Clone, Debug)]
pub(super) enum Reply {
    List {
        ticket: u64,
        repo: String,
        value: Value,
    },
    /// Resolve, reopen or delete.
    Changed { value: Value },
    /// `agent.list`, for the send form.
    Agents {
        ticket: u64,
        repo: String,
        value: Value,
    },
    /// `changes.revert_hunk` with `params`.
    Reverted {
        repo: String,
        params: Value,
        value: Value,
    },
    /// What the comment box sent.
    Composer { ticket: u64, value: Value },
    /// What `review.send` answered.
    Send { ticket: u64, value: Value },
}

fn failure(value: &Value) -> Option<(String, String)> {
    let error = value.get("error").filter(|e| !e.is_null())?;
    let code = error["code"].as_str().unwrap_or("").to_owned();
    let message = error["message"]
        .as_str()
        .or_else(|| error.as_str())
        .unwrap_or("That did not work");
    Some((code, panels::plain(message, 300)))
}

/// What `review.send` did, in one line.
pub(super) fn send_summary(value: &Value) -> String {
    let count = |key: &str| value[key].as_array().map_or(0, Vec::len);
    let sent = value["sent"].as_u64().unwrap_or(0);
    let agent = panels::plain(value["agent"].as_str().unwrap_or("the agent"), 48);
    let mut parts = vec![format!("Sent {sent} to {agent}")];
    for (key, what) in [
        ("skipped_outdated", "outdated not sent"),
        ("skipped_resolved", "resolved not sent"),
        ("skipped_sent", "already sent"),
        ("not_sent", "didn\u{2019}t fit; send again"),
    ] {
        if count(key) > 0 {
            parts.push(format!("{} {what}", count(key)));
        }
    }
    if value["recorded"] == false {
        parts.push("not recorded".into());
    }
    parts.join(" · ")
}

/// The running agents as picker rows, those in `repo` first. The value keeps the run, so Core
/// refuses when another run has taken the name.
#[cfg(test)]
pub(super) fn agent_choices(agents: &Value, repo: &str) -> Vec<Choice> {
    agent_rows(agents, repo)
        .into_iter()
        .map(|row| row.choice)
        .collect()
}

/// One running agent as the Send sheet lists it.
pub(super) struct AgentRow {
    /// It works in this checkout.
    pub here: bool,
    pub other_checkout: bool,
    pub exited: bool,
    pub choice: Choice,
}

/// [`agent_choices`], each with whether it works in `repo`.
pub(super) fn agent_rows(agents: &Value, repo: &str) -> Vec<AgentRow> {
    let inside =
        |path: &str| path == repo || path.strip_prefix(repo).is_some_and(|r| r.starts_with('/'));
    let mut rows: Vec<AgentRow> = agents
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_AGENTS)
        .filter_map(|a| {
            let name = panels::name(a["agent"].as_str()?);
            if name.is_empty() {
                return None;
            }
            // The folder it was started in, else the one Core names as its home.
            let cwd = a["cwd"]
                .as_str()
                .or_else(|| a["home"]["path"].as_str())
                .unwrap_or("");
            // Core's home repository decides when it names one (a worktree nested in this
            // checkout is its own); the folder only when it does not.
            let repos = a["repos"].as_array();
            let home = a["home"]["repo"].as_str();
            let here = match home {
                Some(home) => home == repo,
                None => !cwd.is_empty() && inside(cwd),
            } || repos.is_some_and(|repos| repos.iter().any(|path| path == repo));
            let other_checkout = !here
                && (home.is_some() || repos.is_some())
                && a["repos_more"].as_u64().unwrap_or_default() == 0;
            let mut choice = Choice::new(
                json!({"agent": name, "run_id": a["run_id"]}).to_string(),
                panels::plain(&name, 48),
            );
            let mut detail: Vec<String> = [a["kind"].as_str(), a["state"].as_str()]
                .into_iter()
                .flatten()
                .map(|word| panels::plain(word, 32))
                .filter(|word| !word.is_empty())
                .collect();
            if !cwd.is_empty() {
                detail.push(panels::plain(&super::tabstrip::tilde_path(cwd), 200));
            }
            let exited = a["process"]["exited"] == true;
            let refused = if exited {
                Some("Exited")
            } else if a["approval_pending"] == true {
                Some("Waiting for an approval")
            } else {
                None
            };
            if let Some(reason) = refused {
                detail.insert(0, reason.into());
                choice.disabled = true;
            }
            choice.detail = Some(detail.join(" · "));
            Some(AgentRow {
                here,
                other_checkout,
                exited,
                choice,
            })
        })
        .collect();
    rows.sort_by_key(|row| !row.here);
    rows
}

impl App {
    /// Opens the box for a comment on the lines of `target`, in the file on screen.
    pub(super) fn open_comment_form(&mut self, target: ReviewTarget) {
        let Some(file) = self.panels.selected_file().map(|f| f.path.clone()) else {
            return;
        };
        if !self.panels.changes.usable(&file) {
            self.review_status(panels::READ_ONLY);
            return;
        }
        let review = &self.panels.review;
        let mut params = json!({
            "path": review.repo,
            "tree": review.tree,
            "base": review.base,
            "file": file,
            "line": target.line,
            "end_line": target.end_line,
            "side": if target.new_side { "new" } else { "old" },
        });
        if let Some(hunk) = target.hunk {
            params["hunk"] = json!(hunk);
        }
        let place = Place::New {
            file,
            new_side: target.new_side,
            line: target.line,
            end_line: target.end_line,
            params: params.as_object().cloned().unwrap_or_default(),
        };
        self.open_composer(place, "");
    }

    /// Opens the box in place of the comment, holding its text.
    pub(super) fn open_edit_form(&mut self, comment: &Comment) {
        let place = Place::Edit {
            id: comment.id,
            file: comment.file.clone(),
        };
        self.open_composer(place, &comment.text);
    }

    pub(super) fn review_finished(&mut self, reply: Reply) {
        match reply {
            Reply::List {
                ticket,
                repo,
                value,
            } => self.review_listed(ticket, &repo, &value),
            Reply::Changed { value } => {
                if let Some((_, message)) = failure(&value) {
                    self.review_status(message);
                }
                self.review_refresh();
            }
            Reply::Agents {
                ticket,
                repo,
                value,
            } => {
                let review = &self.panels.review;
                let here = if self.overlay == Overlay::ReviewView {
                    self.panels.review_bound()
                } else {
                    self.panel_unobstructed() && self.panels.review_here()
                };
                if ticket != review.agents_ticket || repo != review.repo || !here {
                    return;
                }
                match failure(&value) {
                    Some((_, message)) => self.review_status(message),
                    // The list was slow and a comment is being written: the sheet does not
                    // take the keys in the middle of it.
                    None if self.composer_owns() && self.panels.review.sheet.is_none() => {
                        self.review_status("Finish your comment, then Send");
                    }
                    None => self.open_send_sheet(&value),
                }
            }
            Reply::Composer { ticket, value } => {
                let why = failure(&value).map(|(_, message)| message);
                self.composer_answered(ticket, why);
            }
            Reply::Send { ticket, value } => {
                let summary = send_summary(&value);
                self.sheet_answered(ticket, failure(&value), summary);
            }
            Reply::Reverted {
                repo,
                params,
                value,
            } => self.review_reverted(&repo, params, &value),
        }
    }

    fn review_listed(&mut self, ticket: u64, repo: &str, value: &Value) {
        let review = &mut self.panels.review;
        if ticket != review.list_ticket || repo != review.repo {
            return;
        }
        review.listing = false;
        let again = std::mem::take(&mut review.list_again);
        // Only a listing that worked, asked for after a send failed, says what went.
        if failure(value).is_none() {
            review.listed_ticket = ticket;
            review
                .unconfirmed
                .retain(|(held, after)| held != repo || ticket <= *after);
        }
        let (comments, off, since) = match failure(value) {
            None => (parse_comments(value), false, parse_since(value)),
            // Agent features or the Review pack are off: there is nothing to show.
            Some((code, message)) if code == "disabled" => {
                (Vec::new(), message.contains("agent features"), None)
            }
            // A passing failure (or a service without these actions) keeps what was read.
            Some(_) => (review.comments.clone(), review.off, review.since.clone()),
        };
        // The starting point moved or went: a since view reads its diff again.
        let moved = since != review.since;
        let reread = review.show_since && moved;
        review.show_since &= since.is_some();
        review.since = since;
        let comments = {
            let mut comments = comments;
            let base = review.base.clone();
            for c in &mut comments {
                c.elsewhere =
                    !c.new_side && !c.revision.is_empty() && !base.is_empty() && c.revision != base;
            }
            comments
        };
        self.force_dirty |= moved;
        if comments != review.comments || off != review.off {
            review.comments = comments;
            review.off = off;
            review.off_shown &= off;
            let count = review.comments.len();
            if let ReviewMode::List { sel, first, armed } = &mut review.mode {
                if count == 0 {
                    review.mode = ReviewMode::Normal;
                } else {
                    *sel = (*sel).min(count - 1);
                    *first = (*first).min(*sel);
                    if !review.comments.iter().any(|c| Some(c.id) == *armed) {
                        *armed = None;
                    }
                }
            }
            self.force_dirty = true;
        }
        self.composer_found_saved();
        self.composer_check_comment();
        self.sheet_narrow();
        if reread {
            self.review_reread();
        }
        if again {
            self.review_refresh();
        }
    }
}

#[path = "review_actions.rs"]
mod actions;

#[cfg(test)]
#[path = "review_drag_tests.rs"]
mod drag_tests;
#[cfg(test)]
#[path = "review_full_journey_tests.rs"]
mod full_journey;
#[cfg(test)]
#[path = "review_journey_tests.rs"]
mod journey;
#[cfg(test)]
#[path = "review_names_tests.rs"]
mod names_tests;
#[cfg(test)]
#[path = "review_ownership_tests.rs"]
mod ownership_tests;
#[cfg(test)]
#[path = "review_recheck_tests.rs"]
mod recheck_tests;
#[cfg(test)]
#[path = "review_test_support.rs"]
mod support;
#[cfg(test)]
#[path = "review_flow_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "review_view_tests.rs"]
mod view_tests;
