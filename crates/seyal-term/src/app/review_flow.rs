//! The two review forms (write or edit a comment, send comments to a running agent) and what
//! Core's answers do. An answer is taken only by the request it belongs to: one for an earlier
//! request, another checkout or a closed form changes nothing on screen.

use super::form::{Choice, Control, Field, Form, Kind};
use super::panels::{
    self, Comment, MAX_COMMENT_BYTES, ReviewMode, ReviewTarget, parse_comments, parse_since,
};
use super::*;

pub(super) use super::panels::REVIEW_OFF_NOTE as OFF_NOTE;

/// Agents listed in the send form.
const MAX_AGENTS: usize = 100;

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
    /// What a form submitted.
    Form {
        ticket: u64,
        repo: String,
        value: Value,
    },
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

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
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
pub(super) fn agent_choices(agents: &Value, repo: &str) -> Vec<Choice> {
    let inside =
        |path: &str| path == repo || path.strip_prefix(repo).is_some_and(|r| r.starts_with('/'));
    let mut rows: Vec<(bool, Choice)> = agents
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
            let here = a["home"]["repo"].as_str() == Some(repo) || (!cwd.is_empty() && inside(cwd));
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
            let refused = if a["process"]["exited"] == true {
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
            Some((here, choice))
        })
        .collect();
    rows.sort_by_key(|(here, _)| !here);
    rows.into_iter().map(|(_, choice)| choice).collect()
}

fn comment_form(title: &str, submit: &str, description: String, text: &str) -> Form {
    let mut field = Field::new(
        "text",
        "Comment",
        Control::Multiline {
            max_bytes: MAX_COMMENT_BYTES,
            rows: 5,
        },
    );
    field.text = text.to_owned();
    let mut form = Form::new("review.comment", title, submit, vec![field]);
    form.description = Some(description);
    form.kind = Kind::ReviewComment;
    form
}

impl App {
    fn show_review_form(&mut self, form: Form) {
        // Over the wide view, the form returns to it.
        self.cx_keep_under();
        self.announce(form.title.clone());
        self.panels.review.status = None;
        self.form = Some(form);
        self.set_overlay(Overlay::Palette);
        self.force_dirty = true;
        self.sync();
    }

    /// The form for a new comment on `target`, about the diff on screen.
    pub(super) fn open_comment_form(&mut self, target: ReviewTarget) {
        let Some(file) = self.panels.selected_file().map(|f| f.path.clone()) else {
            return;
        };
        let review = &self.panels.review;
        let lines = if target.end_line > target.line {
            format!("lines {}-{}", target.line, target.end_line)
        } else {
            format!("line {}", target.line)
        };
        let removed = if target.new_side { "" } else { " (removed)" };
        let quote = target.quote.get(1..).unwrap_or("").trim();
        let description = format!("{file} {lines}{removed}: {}", panels::plain(quote, 80));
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
        let mut form = comment_form("Comment", "Comment", description, "");
        form.preset = params.as_object().cloned().unwrap_or_default();
        self.show_review_form(form);
    }

    pub(super) fn open_edit_form(&mut self, comment: &Comment) {
        let mut form = comment_form("Edit Comment", "Save", comment.location(), &comment.text);
        form.action = "review.edit".into();
        form.preset
            .insert("path".into(), json!(self.panels.review.repo));
        form.preset.insert("id".into(), json!(comment.id));
        self.show_review_form(form);
    }

    /// The form that sends every open, anchored, unsent comment to one running agent.
    fn open_send_form(&mut self, agents: &Value) {
        let ids: Vec<u64> = self
            .panels
            .review
            .comments
            .iter()
            .filter(|c| c.sendable())
            .map(|c| c.id)
            .collect();
        if ids.is_empty() {
            self.review_status("Nothing new to send");
            return;
        }
        let repo = self.panels.review.repo.clone();
        let choices = agent_choices(agents, &repo);
        let none = choices.iter().all(|c| c.disabled);
        let listed = !choices.is_empty();
        let mut field = Field::new("agent", "Agent", Control::Pick(choices));
        field.unset = true;
        let mut note = Field::new(
            "message",
            "Message",
            Control::Multiline {
                max_bytes: MAX_COMMENT_BYTES,
                rows: 3,
            },
        );
        note.optional = true;
        let mut form = Form::new("review.send", "Send Comments", "Send", vec![field, note]);
        form.kind = Kind::ReviewSend;
        form.description = Some(format!(
            "{} will be typed into the agent\u{2019}s prompt.",
            plural(ids.len(), "comment")
        ));
        if none {
            form.blocked = Some(
                if listed {
                    "No agent can take a prompt now"
                } else {
                    "No agents are running"
                }
                .into(),
            );
        }
        form.preset.insert("path".into(), json!(repo));
        form.preset.insert("ids".into(), json!(ids));
        self.show_review_form(form);
    }

    /// A validated review form: it stays up, with what was typed, until Core answers.
    pub(super) fn review_form_run(&mut self, form: Form) {
        let values = form.values();
        let mut params = form.preset.clone();
        let method = if form.kind == Kind::ReviewSend {
            let picked: Value = values
                .get("agent")
                .and_then(Value::as_str)
                .and_then(|v| serde_json::from_str(v).ok())
                .unwrap_or_default();
            if picked["agent"].as_str().is_none() {
                return;
            }
            params.insert("agent".into(), picked["agent"].clone());
            if picked["run_id"].is_string() {
                params.insert("run_id".into(), picked["run_id"].clone());
            }
            if let Some(message) = values.get("message") {
                params.insert("message".into(), message.clone());
            }
            "review.send"
        } else {
            params.insert("text".into(), values["text"].clone());
            if params.contains_key("id") {
                "review.edit"
            } else {
                "review.comment"
            }
        };
        let Some(open) = self.form.as_mut().filter(|f| !f.busy) else {
            return;
        };
        open.busy = true;
        let ticket = self.panels.review.next_ticket();
        self.panels.review.form_ticket = ticket;
        let repo = params["path"].as_str().unwrap_or("").to_owned();
        self.force_dirty = true;
        self.review_call(method, Value::Object(params), move |value| Reply::Form {
            ticket,
            repo,
            value,
        });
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
                    self.overlay == Overlay::None && self.panels.review_here()
                };
                if ticket != review.agents_ticket || repo != review.repo || !here {
                    return;
                }
                match failure(&value) {
                    Some((_, message)) => self.review_status(message),
                    None => self.open_send_form(&value),
                }
            }
            Reply::Form {
                ticket,
                repo,
                value,
            } => self.review_form_answered(ticket, &repo, &value),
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
        if reread {
            self.review_reread();
        }
        if again {
            self.review_refresh();
        }
    }

    fn review_form_answered(&mut self, ticket: u64, repo: &str, value: &Value) {
        if ticket != self.panels.review.form_ticket {
            // An earlier form's call: what it changed still shows in the list.
            self.review_refresh();
            return;
        }
        let here = self.panels.review.repo == repo;
        let open = self
            .form
            .as_ref()
            .is_some_and(|f| f.busy && matches!(f.kind, Kind::ReviewComment | Kind::ReviewSend));
        let sending = value["sent"].is_u64();
        match failure(value) {
            Some((code, message)) if open => {
                if let Some(form) = self.form.as_mut() {
                    form.busy = false;
                    // A message that leaves no room for a comment is the message's error.
                    let at = form
                        .fields
                        .iter()
                        .position(|f| {
                            code == "limit" && f.key == "message" && !f.text.trim().is_empty()
                        })
                        .unwrap_or(0);
                    if let Some(field) = form.fields.get_mut(at) {
                        field.error = Some(message.clone());
                    }
                    form.focus = at;
                }
                self.announce(format!("Error. {message}"));
                self.force_dirty = true;
            }
            Some((_, message)) => self.failed("Comment not saved or sent", &message),
            None => {
                if open {
                    self.form = None;
                    self.set_overlay(Overlay::None);
                }
                if here {
                    self.panels.review.select = None;
                    if sending {
                        // A new round: the last undo is behind it.
                        self.panels.review.undo = None;
                        self.review_status(send_summary(value));
                    }
                }
                self.force_dirty = true;
            }
        }
        self.review_refresh();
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
#[path = "review_flow_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "review_view_tests.rs"]
mod view_tests;
