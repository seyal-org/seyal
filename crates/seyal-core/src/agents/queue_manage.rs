//! The messages waiting for an agent, for the person who wrote them (D13): read with their
//! text, edit, remove (and take a remove back), send now.
//!
//! They live in Core's memory only, as `agent.queue_reply` keeps them: nothing is written to
//! disk, a service restart ends them, and a window that restarts against the same service reads
//! them again. A person sees and changes every waiting message; a grant (an agent or a limited
//! token) sees the text of, and changes, only the messages it queued itself. Text never goes to
//! another agent. Nothing here types into a pane except `send_now`, which goes through the same
//! check as `agent.prompt`: a question, an approval, a shell or an ended agent refuses it.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{now_ms, req_str, sanitize, team::Queued};
use crate::runtime::{CallResult, Runtime, err};

/// The longest waiting message, as `agent.queue_reply` keeps it.
const LONGEST: usize = 4096;

/// Who is asking: a person sees everything; a grant sees what it queued.
struct Asker {
    /// Nobody holds a grant: a call a person approved for a grant is the grant's, not theirs.
    person: bool,
    grant: Option<String>,
}

impl Asker {
    fn now() -> Self {
        let caller = crate::access::current();
        Self {
            person: caller.grant().is_none(),
            grant: caller.grant().map(str::to_owned),
        }
    }

    /// The shared opt-in grant is held by every MCP client at once, so it says nothing about who
    /// queued a message: it gives no text and no right to change.
    fn owns(&self, q: &Queued) -> bool {
        self.person
            || self
                .grant
                .as_deref()
                .is_some_and(|g| !crate::profiles::is_opt_in(g) && q.grant.as_deref() == Some(g))
    }
}

/// What the agent is doing, in the words the window shows next to a waiting message.
fn why_waiting(view: &Value) -> &'static str {
    if super::ended(view) {
        return "ended";
    }
    match view["lifecycle_state"].as_str() {
        Some("idle") => "idle",
        Some("working") => "working",
        Some("blocked") => "asks",
        Some("failed") => "failed",
        _ => "unknown",
    }
}

fn replaced(name: &str) -> crate::proto::ErrorBody {
    err("agent_replaced", format!("agent {name} changed sessions"))
}

impl Runtime {
    pub(crate) fn queue_manage_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "agent.queue_messages" => self.x_queue_messages(p),
            "agent.queue_edit" => self.x_queue_edit(p),
            "agent.queue_remove" => self.x_queue_remove(p),
            "agent.queue_send_now" => self.x_queue_send_now(p),
            _ => return None,
        })
    }

    /// The agent and its session now; a caller that names the `session` it read earlier gets
    /// `agent_replaced` when the name has another occupant (message ids start again for each).
    fn queue_target(&self, p: &Value) -> Result<(String, String), crate::proto::ErrorBody> {
        let name = req_str(p, "agent")?;
        let sid = self.x_session(name)?;
        if p["session"].as_str().is_some_and(|s| s != sid) {
            return Err(replaced(name));
        }
        Ok((name.to_owned(), sid))
    }

    fn queue_changed(&self, name: &str) {
        self.emit("agent.queue_changed", json!({"agent": name}));
    }

    fn x_queue_messages(self: &Arc<Self>, p: &Value) -> CallResult {
        let (name, sid) = self.queue_target(p)?;
        let who = Asker::now();
        // Why they wait: the agent's own state, read without holding the queue.
        let state = self
            .x_state_with_evidence(&name, Some(&sid))
            .map(|(view, _, _)| why_waiting(&view))
            .unwrap_or("unknown");
        self.x_per_of(&name, &sid, |per| {
            let items: Vec<Value> = per
                .team()
                .queue
                .iter()
                .map(|q| {
                    let mut row = json!({
                        "id": q.id, "status": q.status,
                        "queued_ms": q.queued_ms, "delivered_ms": q.delivered_ms,
                        "mine": who.owns(q),
                    });
                    // The text is the sender's and the person's, never another agent's.
                    if who.owns(q)
                        && matches!(q.status, "queued" | "removed" | "dropped" | "sending")
                    {
                        row["text"] = json!(q.text);
                    }
                    row
                })
                .collect();
            json!({"agent": name, "session": sid, "agent_state": state, "items": items,
                "note": "waiting messages are kept in memory only and end with the service; \
                    ids start again for a new agent of the same name, so read them with `session`"})
        })
        .ok_or_else(|| replaced(&name))
    }

    fn x_queue_edit(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = p["id"]
            .as_u64()
            .ok_or_else(|| err("invalid_params", "id is required"))?;
        let text = sanitize(req_str(p, "text")?, LONGEST, false);
        if text.is_empty() {
            return Err(err("invalid_params", "empty text"));
        }
        let (name, _) = self.queue_target(p)?;
        let (_, sid) = self.x_guard(&name, p["holder"].as_str())?;
        if p["session"].as_str().is_some_and(|s| s != sid) {
            return Err(replaced(&name));
        }
        let who = Asker::now();
        self.x_per_of(&name, &sid, |per| {
            let q = per
                .team()
                .queue
                .iter_mut()
                .find(|q| q.id == id)
                .ok_or_else(|| err("not_found", "no such waiting message"))?;
            if !who.owns(q) {
                return Err(err("denied", "that message was queued by someone else"));
            }
            if q.status != "queued" {
                return Err(err(
                    "conflict",
                    format!("that message is {}, not waiting", q.status),
                ));
            }
            q.text = text.clone();
            Ok(json!({"agent": name, "id": id, "status": "queued", "text": text}))
        })
        .ok_or_else(|| replaced(&name))
        .and_then(|r| r)
        .inspect(|_| self.queue_changed(&name))
    }

    fn x_queue_remove(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = p["id"]
            .as_u64()
            .ok_or_else(|| err("invalid_params", "id is required"))?;
        let undo = p["undo"].as_bool().unwrap_or(false);
        let (name, sid) = self.queue_target(p)?;
        let who = Asker::now();
        // Only a live agent takes a message back.
        if undo && super::ended(&self.x_state(&name)?.0) {
            return Err(err("conflict", "agent has exited"));
        }
        // Looked at and changed under one lock: the answer is what happened.
        let done = self
            .x_per_of(&name, &sid, |per| {
                let team = per.team();
                let full = team.waiting() >= super::workflow::QUEUE_CAP;
                let q = team
                    .queue
                    .iter_mut()
                    .find(|q| q.id == id)
                    .ok_or_else(|| err("not_found", "no such waiting message"))?;
                if !who.owns(q) {
                    return Err(err("denied", "that message was queued by someone else"));
                }
                let (from, to): (&[&str], &'static str) = if undo {
                    (&["removed"], "queued")
                } else {
                    (&["queued", "dropped"], "removed")
                };
                if !from.contains(&q.status) {
                    return Err(err(
                        "conflict",
                        format!("that message is {}, not waiting", q.status),
                    ));
                }
                if undo && full {
                    return Err(err("limit", "too many waiting messages"));
                }
                q.status = to;
                Ok(to)
            })
            .ok_or_else(|| replaced(&name))??;
        self.queue_changed(&name);
        if undo {
            self.x_start_pump();
            return Ok(json!({"agent": name, "id": id, "status": done}));
        }
        Ok(json!({"agent": name, "id": id, "status": done,
            "undo": "agent.queue_remove with undo:true, while the agent lives"}))
    }

    fn x_queue_send_now(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = p["id"]
            .as_u64()
            .ok_or_else(|| err("invalid_params", "id is required"))?;
        let (name, sid) = self.queue_target(p)?;
        let who = Asker::now();
        // Checked and claimed under one lock: the pump skips a message being sent now, so it is
        // typed once.
        let text = self
            .x_per_of(&name, &sid, |per| {
                let q = per
                    .team()
                    .queue
                    .iter_mut()
                    .find(|q| q.id == id)
                    .ok_or_else(|| err("not_found", "no such waiting message"))?;
                if !who.owns(q) {
                    return Err(err("denied", "that message was queued by someone else"));
                }
                if q.status != "queued" {
                    return Err(err(
                        "conflict",
                        format!("that message is {}, not waiting", q.status),
                    ));
                }
                q.status = "sending";
                Ok(q.text.clone())
            })
            .ok_or_else(|| replaced(&name))??;
        // The same way `agent.prompt` goes, structured agents included.
        let sent = self.ext_prompt(
            json!({"agent": name, "text": text, "holder": p["holder"]}),
            Some(&sid),
            false,
            Self::grant_token().as_deref(),
        );
        let back = |status: &'static str, at: Option<u64>| {
            self.x_per_of(&name, &sid, |per| {
                if let Some(q) = per.team().queue.iter_mut().find(|q| q.id == id) {
                    q.status = status;
                    q.delivered_ms = at;
                }
            });
        };
        match sent {
            Ok(_) => {
                back("delivered", Some(now_ms()));
                self.emit(
                    "agent.reply_delivered",
                    json!({"agent": name, "id": id, "delivery": "written_to_terminal"}),
                );
                self.queue_changed(&name);
                Ok(json!({"agent": name, "id": id, "status": "delivered",
                    "delivery": "written_to_terminal"}))
            }
            Err(e) => {
                // It stays waiting, and the refusal says why (a question, an approval, a shell).
                // The pump stopped while it was claimed: start it again.
                back("queued", None);
                self.x_start_pump();
                self.queue_changed(&name);
                Err(e)
            }
        }
    }
}
