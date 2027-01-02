//! The messages waiting for an agent, for the person who wrote them (D13): read with their
//! text, edit, remove (and take a remove back), send now.
//!
//! They are kept in `waiting.json` too (`waiting_store`): a live handoff carries them to the same
//! agent, and after a cold restart they come back as `unsent` (never typed by themselves), which
//! a person may edit, remove or send now. A window that restarts reads them again. A person sees and changes every waiting message; a grant (an agent or a limited
//! token) sees the text of, and changes, only the messages it queued itself. Text never goes to
//! another agent. Nothing here types into a pane except `send_now`, which goes through the same
//! check as `agent.prompt`: a question, an approval, a shell or an ended agent refuses it.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::sync::LockExt;

use super::waiting_store::UNSENT_BASE;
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

    /// The unsent rows of `name` as the list shows them; only a person reads the text.
    fn unsent_rows(&self, name: &str) -> Vec<Value> {
        let person = Asker::now().person;
        self.unsent_of(name)
            .into_iter()
            .map(|u| {
                let mut row = json!({"id": u.id, "status": "unsent", "queued_ms": u.queued_ms,
                    "delivered_ms": null, "mine": person, "maybe_sent": u.maybe_sent});
                if person {
                    row["text"] = json!(u.text);
                }
                row
            })
            .collect()
    }

    /// Messages that were not sent, for names no agent has now. Only a person reads their text.
    fn gone_unsent(self: &Arc<Self>) -> CallResult {
        let person = Asker::now().person;
        let live: std::collections::HashSet<String> =
            self.agents.locked().keys().cloned().collect();
        let mut rows = self.x_team(|t| t.waiting.unsent.clone());
        rows.retain(|u| !live.contains(&u.agent));
        rows.sort_by_key(|u| (u.queued_ms, u.id));
        let items: Vec<Value> = rows
            .iter()
            .map(|u| {
                let mut row = json!({"agent": u.agent, "id": u.id, "status": "unsent",
                    "queued_ms": u.queued_ms, "maybe_sent": u.maybe_sent, "mine": person});
                if person {
                    row["text"] = json!(u.text);
                }
                row
            })
            .collect();
        // A person who reads the list has been told: a message written up to the newest one read
        // is not announced again (`new` counts those written since).
        let mut fresh = 0;
        if person {
            let newest = rows.iter().map(|u| u.queued_ms).max().unwrap_or(0);
            fresh = self.x_team(|t| {
                let fresh = rows
                    .iter()
                    .filter(|u| u.queued_ms > t.waiting.announced_ms)
                    .count();
                if fresh > 0 {
                    t.waiting.announced_ms = newest.max(t.waiting.announced_ms);
                }
                fresh
            });
            if fresh > 0 {
                self.persist_waiting();
            }
        }
        Ok(json!({"items": items, "new": fresh,
            "note": "messages that were not sent for agents that are gone; an agent of the same name does not take them by itself"}))
    }

    fn x_queue_messages(self: &Arc<Self>, p: &Value) -> CallResult {
        if p["agent"].is_null() {
            return self.gone_unsent();
        }
        let (name, sid) = match self.queue_target(p) {
            Ok(t) => t,
            // The agent is gone but messages for its name were not sent: say so.
            Err(e) if e.code == "not_found" && !self.unsent_of(req_str(p, "agent")?).is_empty() => {
                let name = req_str(p, "agent")?;
                return Ok(json!({"agent": name, "session": "", "agent_state": "ended",
                    "items": self.unsent_rows(name),
                    "note": "these messages were not sent; nothing is typed into an agent by itself"}));
            }
            Err(e) => return Err(e),
        };
        let who = Asker::now();
        // Why they wait: the agent's own state, read without holding the queue.
        let state = self
            .x_state_with_evidence(&name, Some(&sid))
            .map(|(view, _, _)| why_waiting(&view))
            .unwrap_or("unknown");
        let unsent = self.unsent_rows(&name);
        self.x_per_of(&name, &sid, |per| {
            let mut items: Vec<Value> = per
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
            items.extend(unsent);
            json!({"agent": name, "session": sid, "agent_state": state, "items": items,
                "note": "waiting messages are saved and survive a restart of the service; after a \
                    cold restart they are `unsent` and only a person sends them. ids start again \
                    for a new agent of the same name, so read them with `session`"})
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
        if id >= UNSENT_BASE {
            return self.unsent_edit(req_str(p, "agent")?, id, text);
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
        .inspect(|_| {
            self.persist_waiting();
            self.queue_changed(&name)
        })
    }

    fn x_queue_remove(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = p["id"]
            .as_u64()
            .ok_or_else(|| err("invalid_params", "id is required"))?;
        let undo = p["undo"].as_bool().unwrap_or(false);
        if undo && self.waiting_rows() >= super::waiting_store::MAX_ROWS {
            return Err(err(
                "limit",
                "too many messages are saved; remove some first",
            ));
        }
        if id >= UNSENT_BASE {
            return self.unsent_remove(req_str(p, "agent")?, id, undo);
        }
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
                if undo && q.text.is_empty() {
                    return Err(err("not_found", "that message was erased"));
                }
                q.status = to;
                Ok(to)
            })
            .ok_or_else(|| replaced(&name))??;
        self.persist_waiting();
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
        if id >= UNSENT_BASE {
            return self.unsent_send_now(p, &name, &sid, id);
        }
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
                if q.text.is_empty() {
                    return Err(err("conflict", "that message is empty"));
                }
                q.status = "sending";
                Ok(q.text.clone())
            })
            .ok_or_else(|| replaced(&name))??;
        // Restored by session and number on every way out, a panic too (a rename moves the
        // record, and a name would find nothing).
        let claim = super::waiting_store::SendClaim::new(self, &sid, id);
        // On disk as "sending" before it is typed (a stop in between reads "may have been sent").
        // Not written means not typed.
        if !self.persist_waiting() && self.waiting_on_disk() {
            drop(claim);
            self.queue_changed(&name);
            return Err(err(
                "persistence_unavailable",
                "the message could not be saved before it was sent, so nothing was sent; it is still waiting",
            ));
        }
        // The same way `agent.prompt` goes, structured agents included.
        let sent = self.ext_prompt(
            json!({"agent": name, "text": text, "holder": p["holder"]}),
            Some(&sid),
            false,
            Self::grant_token().as_deref(),
        );
        let outcome = sent;
        match outcome {
            Ok(_) => {
                self.finish_waiting_claim(&sid, id, Some(now_ms()));
                claim.finish();
                self.persist_waiting();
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
                drop(claim);
                self.persist_waiting();
                self.x_start_pump();
                self.queue_changed(&name);
                Err(e)
            }
        }
    }
}

/// Unsent messages: those a restart left, or an agent that went away. Only a person changes them.
impl Runtime {
    fn unsent_person() -> Result<(), crate::proto::ErrorBody> {
        if Asker::now().person {
            Ok(())
        } else {
            Err(err("denied", "only a person changes unsent messages"))
        }
    }

    fn unsent_edit(self: &Arc<Self>, name: &str, id: u64, text: String) -> CallResult {
        Self::unsent_person()?;
        self.x_team(|t| {
            let u = t
                .waiting
                .unsent
                .iter_mut()
                .find(|u| u.id == id && u.agent == name)
                .ok_or_else(|| err("not_found", "no such message"))?;
            if u.sending {
                return Err(err("conflict", "that message is being sent"));
            }
            u.text = text.clone();
            Ok(())
        })?;
        self.persist_waiting();
        self.queue_changed(name);
        Ok(json!({"agent": name, "id": id, "status": "unsent", "text": text}))
    }

    fn unsent_remove(self: &Arc<Self>, name: &str, id: u64, undo: bool) -> CallResult {
        Self::unsent_person()?;
        if undo {
            return Err(err("conflict", "an unsent message is erased when removed"));
        }
        self.x_team(|t| {
            let at = t
                .waiting
                .unsent
                .iter()
                .position(|u| u.id == id && u.agent == name)
                .ok_or_else(|| err("not_found", "no such message"))?;
            if t.waiting.unsent[at].sending {
                return Err(err("conflict", "that message is being sent"));
            }
            t.waiting.unsent.remove(at);
            Ok(())
        })?;
        self.persist_waiting();
        self.queue_changed(name);
        Ok(json!({"agent": name, "id": id, "status": "removed"}))
    }

    /// The person's choice to type an unsent message into the agent that runs under this name now.
    /// It is written as "may have been sent" first, so a stop in between never sends it twice.
    fn unsent_send_now(self: &Arc<Self>, p: &Value, name: &str, sid: &str, id: u64) -> CallResult {
        Self::unsent_person()?;
        let text = self.x_team(|t| {
            let u = t
                .waiting
                .unsent
                .iter_mut()
                .find(|u| u.id == id && u.agent == name)
                .ok_or_else(|| err("not_found", "no such message"))?;
            if u.sending {
                return Err(err("conflict", "that message is being sent"));
            }
            u.sending = true;
            Ok(u.text.clone())
        })?;
        if !self.persist_waiting() && self.waiting_on_disk() {
            self.x_team(|t| {
                t.waiting
                    .unsent
                    .iter_mut()
                    .for_each(|u| u.sending &= u.id != id)
            });
            return Err(err(
                "persistence_unavailable",
                "the message could not be saved before it was sent; nothing was sent",
            ));
        }
        let sent = self.ext_prompt(
            json!({"agent": name, "text": text, "holder": p["holder"]}),
            Some(sid),
            false,
            Self::grant_token().as_deref(),
        );
        let done = sent.is_ok();
        self.x_team(|t| {
            if done {
                t.waiting.unsent.retain(|u| u.id != id);
            } else if let Some(u) = t.waiting.unsent.iter_mut().find(|u| u.id == id) {
                u.sending = false;
            }
        });
        self.persist_waiting();
        self.queue_changed(name);
        match sent {
            Ok(_) => {
                self.emit(
                    "agent.reply_delivered",
                    json!({"agent": name, "id": id, "delivery": "written_to_terminal"}),
                );
                Ok(json!({"agent": name, "id": id, "status": "delivered",
                    "delivery": "written_to_terminal"}))
            }
            Err(e) => Err(e),
        }
    }
}
