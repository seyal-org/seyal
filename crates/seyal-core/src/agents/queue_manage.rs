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
    person: bool,
    grant: Option<String>,
}

impl Asker {
    fn now() -> Self {
        let caller = crate::access::current();
        Self {
            person: !caller.is_grant(),
            grant: caller.grant().map(str::to_owned),
        }
    }

    fn owns(&self, q: &Queued) -> bool {
        self.person || (self.grant.is_some() && q.grant == self.grant)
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
        _ => "unknown",
    }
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

    fn x_queue_messages(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let sid = self.x_session(name)?;
        let who = Asker::now();
        // Why they wait: the agent's own state, read without holding the queue.
        let state = self
            .x_state_with_evidence(name, Some(&sid))
            .map(|(view, _, _)| why_waiting(&view))
            .unwrap_or("unknown");
        self.x_per(name, &sid, |per| {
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
            Ok(json!({"agent": name, "agent_state": state, "items": items,
                "note": "waiting messages are kept in memory only and end with the service"}))
        })
    }

    /// The one waiting message `id` of `name`, for an asker who may change it.
    fn queue_check(
        &self,
        name: &str,
        sid: &str,
        id: u64,
        who: &Asker,
        want: &[&str],
    ) -> Result<(), crate::proto::ErrorBody> {
        self.x_per(name, sid, |per| {
            let q = per
                .team()
                .queue
                .iter()
                .find(|q| q.id == id)
                .ok_or_else(|| err("not_found", "no such waiting message"))?;
            if !who.owns(q) {
                return Err(err("denied", "that message was queued by someone else"));
            }
            if !want.contains(&q.status) {
                return Err(err(
                    "conflict",
                    format!("that message is {}, not waiting", q.status),
                ));
            }
            Ok(())
        })
    }

    fn x_queue_edit(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let id = p["id"]
            .as_u64()
            .ok_or_else(|| err("invalid_params", "id is required"))?;
        let text = sanitize(req_str(p, "text")?, LONGEST, false);
        if text.is_empty() {
            return Err(err("invalid_params", "empty text"));
        }
        let (_, sid) = self.x_guard(name, p["holder"].as_str())?;
        let who = Asker::now();
        self.x_per(name, &sid, |per| {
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
    }

    fn x_queue_remove(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let id = p["id"]
            .as_u64()
            .ok_or_else(|| err("invalid_params", "id is required"))?;
        let undo = p["undo"].as_bool().unwrap_or(false);
        let sid = self.x_session(name)?;
        let who = Asker::now();
        if undo {
            // Only a live agent takes a message back, and only while there is room.
            let (view, _) = self.x_state(name)?;
            if super::ended(&view) {
                return Err(err("conflict", "agent has exited"));
            }
            self.queue_check(name, &sid, id, &who, &["removed"])?;
            let status = self.x_per(name, &sid, |per| {
                let team = per.team();
                if team.waiting() >= super::workflow::QUEUE_CAP {
                    return Err(err("limit", "too many waiting messages"));
                }
                if let Some(q) = team
                    .queue
                    .iter_mut()
                    .find(|q| q.id == id && q.status == "removed")
                {
                    q.status = "queued";
                }
                Ok("queued")
            })?;
            self.x_start_pump();
            return Ok(json!({"agent": name, "id": id, "status": status}));
        }
        self.queue_check(name, &sid, id, &who, &["queued", "dropped"])?;
        self.x_per(name, &sid, |per| {
            if let Some(q) = per
                .team()
                .queue
                .iter_mut()
                .find(|q| q.id == id && matches!(q.status, "queued" | "dropped"))
            {
                q.status = "removed";
            }
        });
        Ok(json!({"agent": name, "id": id, "status": "removed",
            "undo": "agent.queue_remove with undo:true, while the agent lives"}))
    }

    fn x_queue_send_now(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let id = p["id"]
            .as_u64()
            .ok_or_else(|| err("invalid_params", "id is required"))?;
        let sid = self.x_session(name)?;
        let who = Asker::now();
        self.queue_check(name, &sid, id, &who, &["queued"])?;
        // Claimed first: the pump skips a message being sent now, so it is typed once.
        let text = self
            .x_per(name, &sid, |per| {
                per.team()
                    .queue
                    .iter_mut()
                    .find(|q| q.id == id && q.status == "queued")
                    .map(|q| {
                        q.status = "sending";
                        q.text.clone()
                    })
            })
            .ok_or_else(|| err("conflict", "that message is no longer waiting"))?;
        let sent = self.prompt_session(
            json!({"agent": name, "text": text, "holder": p["holder"]}),
            Some(&sid),
            false,
            Self::grant_token().as_deref(),
            None,
            None,
        );
        let back = |status: &'static str, at: Option<u64>| {
            self.x_per_of(name, &sid, |per| {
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
                Ok(json!({"agent": name, "id": id, "status": "delivered",
                    "delivery": "written_to_terminal"}))
            }
            Err(e) => {
                // It stays waiting, and the refusal says why (a question, an approval, a shell).
                back("queued", None);
                Err(e)
            }
        }
    }
}
