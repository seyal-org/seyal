//! Delegation, subagent aggregation, rollups and the agent inbox
//! (AGT-021, AGT-024, AGT-025, AGT-039, AGT-040, AGT-044).
//!
//! A child finishing never completes its parent: the parent's own state is only ever what the
//! parent shows. Unread completion, observed state and a delegated task's reported result are
//! three independent facts and are kept in separate fields.

use crate::sync::LockExt;
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{manifest::redact, now_ms, req_str, sanitize};
use crate::runtime::{CallResult, Runtime, err};

pub(super) const MAX_DEPTH: usize = 3;
pub(super) const MAX_FANOUT: usize = 8;
pub(super) const MAX_TASKS: usize = 256;

fn counts(states: &[String]) -> Value {
    let mut c: BTreeMap<&str, u64> = ["blocked", "working", "idle", "done", "failed", "unknown"]
        .into_iter()
        .map(|k| (k, 0))
        .collect();
    for s in states {
        *c.entry(match s.as_str() {
            "blocked" => "blocked",
            "working" => "working",
            "idle" => "idle",
            "done" => "done",
            "failed" => "failed",
            _ => "unknown",
        })
        .or_default() += 1;
    }
    json!(c)
}

impl Runtime {
    pub(crate) fn orch_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "agent.delegate" => {
                let from = p["parent"].as_str().unwrap_or("client");
                self.with_task_budget("agent.delegate", from, p, || self.x_delegate(p))
            }
            "agent.delegation" => self.x_delegation(p),
            "agent.delegation_result" => self.x_delegation_result(p),
            "agent.children" => self.x_children(p),
            "agent.rollup" => self.x_rollup(p),
            "agent.inbox" => self.x_inbox(),
            "agent.settle" => self.x_settle(p, true),
            "agent.mark_unread" => self.x_settle(p, false),
            "agent.snooze" => self.x_snooze(p),
            _ => return None,
        })
    }

    pub(super) fn depth_of(&self, name: &str) -> usize {
        let a = self.agents.locked();
        let (mut d, mut cur) = (0, name.to_string());
        while let Some(par) = a.get(&cur).and_then(|x| x.parent.clone()) {
            d += 1;
            cur = par;
            if d > 32 {
                break;
            }
        }
        d
    }

    /// Refuses a new child under `parent` past the depth or fan-out limit.
    pub(super) fn check_spawn_limits(&self, parent: &str) -> Result<(), crate::proto::ErrorBody> {
        if self.depth_of(parent) + 1 > MAX_DEPTH {
            return Err(err(
                "limit_depth",
                format!("delegation depth is limited to {MAX_DEPTH}"),
            ));
        }
        let fan = self
            .agents
            .locked()
            .values()
            .filter(|a| a.parent.as_deref() == Some(parent))
            .count();
        if fan >= MAX_FANOUT {
            return Err(err(
                "limit_fanout",
                format!("an agent may have at most {MAX_FANOUT} children"),
            ));
        }
        Ok(())
    }

    /// `agent.delegate` is an `agent.task` that starts a new child with the prompt as given; this
    /// builds that request, starts it through `start_task`, and waits for the prompt to be taken.
    fn x_delegate(self: &Arc<Self>, p: &Value) -> CallResult {
        let parent = req_str(p, "parent")?;
        let name = req_str(p, "name")?;
        self.x_guard(parent, p["holder"].as_str())?;
        self.check_spawn_limits(parent)?;
        if self.x_team(|i| {
            super::task_table::evict_finished(i);
            i.tasks.len()
        }) >= MAX_TASKS
        {
            return Err(err("busy", "too many delegation tasks"));
        }
        let mut sp = json!({"name": name, "kind": p["kind"]});
        for k in ["argv", "workspace", "role", "lifetime"] {
            if !p[k].is_null() {
                sp[k] = p[k].clone();
            }
        }
        let req = json!({"task": p["prompt"], "from": parent, "holder": p["holder"], "new": sp,
            "delivery_timeout_secs": super::READY_TIMEOUT_MS / 1000});
        let launch_started = Instant::now();
        let started = self.start_task(&req, super::task_shape::Shape::Delegate)?;
        let id = req_str(&started, "task")?.to_string();
        let child_session = self
            .x_team(|i| i.tasks.get(&id).map(|t| t.child_session.clone()))
            .ok_or_else(|| err("not_found", "task vanished"))?;
        let depth = started["depth"].clone();
        self.emit(
            "agent.delegated",
            json!({"task": id, "parent": parent, "child": name}),
        );
        let submitted = if p["prompt"].is_string() {
            let end = Instant::now() + Duration::from_millis(super::READY_TIMEOUT_MS + 2_000);
            let session = self.get(&child_session)?;
            loop {
                let delivery = self
                    .x_team(|i| i.tasks.get(&id).map(|t| t.delivery.clone()))
                    .unwrap_or_default();
                match delivery.as_str() {
                    "delivered" => break Some(true),
                    "undelivered" | "refused" | "agent_gone" | "timed_out" | "person_draft" => {
                        break Some(false);
                    }
                    _ => {}
                }
                if session
                    .human_idle()
                    .is_some_and(|idle| idle <= launch_started.elapsed())
                {
                    // Nothing is typed over a person: the delivery is called off.
                    self.x_team(|i| {
                        if let Some(t) = i.tasks.get_mut(&id)
                            && !super::task::is_terminal(&t.status)
                            && t.delivery != "delivered"
                        {
                            t.status = "running".into();
                            t.delivery = "refused".into();
                        }
                    });
                    return Err(err(
                        "human_active",
                        "a person typed in the child session during startup",
                    ));
                }
                if Instant::now() >= end {
                    break Some(false);
                }
                session.wait_change(session.generation(), Duration::from_millis(25));
            }
        } else {
            None
        };
        Ok(
            json!({"task": id, "parent": parent, "child": name, "depth": depth,
            "prompt_submitted": submitted,
            "return_channel": "child posts agent.delegation_result {task, token: $SEYAL_AGENT_TOKEN, result}",
            "limits": {"max_depth": MAX_DEPTH, "max_fanout": MAX_FANOUT}}),
        )
    }

    fn x_delegation(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "task")?;
        let t = self
            .x_team(|i| {
                i.tasks.get(id).map(|t| {
                    (
                        t.parent.clone(),
                        t.child.clone(),
                        t.parent_session.clone(),
                        t.child_session.clone(),
                        t.status.clone(),
                        t.result.clone(),
                        t.depth,
                        t.created_ms,
                    )
                })
            })
            .ok_or_else(|| err("not_found", format!("no task {id}")))?;
        let (parent, child, parent_session, child_session, mut status, result, depth, created) = t;
        let child_state = self.x_state_in_session(&child, Some(&child_session)).ok();
        let parent_state = self.x_state_in_session(&parent, Some(&parent_session)).ok();
        if status == "running"
            && child_state
                .as_ref()
                .is_some_and(|(v, _)| crate::agents::ended(v))
        {
            status = "child_finished_without_result".into();
        }
        let private = child_state
            .as_ref()
            .is_some_and(|(_, sid)| self.x_per(&child, sid, |per| per.private));
        let evidence = child_state.as_ref().and_then(|(v, _)| {
            (!private).then(|| {
                let text = v["text"].as_str().unwrap_or("");
                let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                let tail = tail[tail.len().saturating_sub(10)..].join("\n");
                redact(&tail).0
            })
        });
        Ok(
            json!({"task": id, "parent": parent, "child": child, "depth": depth, "status": status, "age_ms": now_ms().saturating_sub(created),
            "child_state": child_state.as_ref().map(|(v, _)| json!({"state": v["state"], "source": v["source"]})),
            "parent_state": parent_state.as_ref().map(|(v, _)| json!({"state": v["state"], "source": v["source"]})),
            "result": result.map(|(r, at)| json!({"text": r, "source": "claimed", "verified_sender": true, "untrusted": true, "at_ms": at})),
            "observed_evidence": {"screen_tail": evidence, "source": "observed"},
            "note": "the child finishing never marks the parent or the objective done"}),
        )
    }

    fn x_delegation_result(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "task")?;
        let token = req_str(p, "token")?;
        let text = sanitize(req_str(p, "result")?, 8192, true);
        let (parent, child, parent_session, child_session) = self
            .x_team(|i| {
                i.tasks.get(id).map(|t| {
                    (
                        t.parent.clone(),
                        t.child.clone(),
                        t.parent_session.clone(),
                        t.child_session.clone(),
                    )
                })
            })
            .ok_or_else(|| err("not_found", format!("no task {id}")))?;
        let sid = self.x_session(&child)?;
        let valid_token = self.x_inner(|i| {
            i.per
                .get(&child)
                .is_some_and(|per| per.session == sid && super::token_matches(&per.token, token))
        });
        if sid != child_session || !valid_token {
            return Err(err(
                "bad_token",
                "token does not belong to the child of this task",
            ));
        }
        // One result per task: a second report for the same submission is ignored and logged.
        let first = self.x_team(|i| match i.tasks.get_mut(id) {
            Some(t) if t.result.is_none() => {
                t.result = Some((text.clone(), now_ms()));
                // A cancel that was asked for is never undone by the report. A task of its own
                // is confirmed by its driver; a handover or delegation has none, so the report
                // (its agent finished) is the confirmation.
                if t.status == "running" {
                    t.status = "result_ready".into();
                } else if t.status == "cancel_requested" && t.kind != "task" {
                    t.status = "cancelled".into();
                }
                // Until the notice below is delivered, this row is the only copy.
                i.unread_results.insert(id.to_string());
                true
            }
            _ => false,
        });
        if !first {
            self.x_team(|i| {
                if let Some(e) = i.tasks.get_mut(id).and_then(|t| t.ext.as_mut()) {
                    e.ignored_reports += 1;
                }
            });
            self.emit(
                "agent.result_ignored",
                json!({"task": id, "child": child, "reason": "already_reported"}),
            );
            return Ok(
                json!({"task": id, "delivered": Value::Null, "accepted": false, "reason": "already_reported", "source": "claimed"}),
            );
        }
        // Return through authorized mail: the child must be allowed to write to its parent. The
        // result is already recorded above (result_ready) and readable via agent.await, so a failed
        // back-channel notice (e.g. the parent was closed or replaced) is reported truthfully rather
        // than as an error that would wrongly imply the result was not accepted.
        match self.mail_deliver(super::workflow::Outgoing {
            to: &parent,
            expected_session: Some(&parent_session),
            from: &child,
            verified: true,
            kind: "result",
            thread: id,
            subject: "delegation result",
            body: &text,
        }) {
            Ok(mail) => {
                self.x_team(|i| i.unread_results.remove(id));
                Ok(json!({"task": id, "accepted": true, "delivered": mail, "source": "claimed"}))
            }
            Err(e) => {
                self.emit(
                    "agent.result_notice_failed",
                    json!({"task": id, "child": child, "reason": e.code}),
                );
                Ok(
                    json!({"task": id, "accepted": true, "delivered": Value::Null, "notify_error": e.code, "source": "claimed",
                    "note": "the result was recorded (read it with agent.await); the parent could not be notified"}),
                )
            }
        }
    }

    /// A reply that carried a task's result to anyone but the agent that produced it: it was
    /// read, so its row may be reclaimed like any other.
    pub(crate) fn note_results_read(&self, reply: &Value) {
        let reader = self.caller_agent().map(|c| c.name);
        let rows = reply["done"]
            .as_array()
            .or_else(|| reply.as_array())
            .map_or(std::slice::from_ref(reply), Vec::as_slice);
        self.x_team(|i| {
            for row in rows.iter().filter(|r| !r["result"].is_null()) {
                if let Some(id) = row["task"].as_str()
                    && i.tasks
                        .get(id)
                        .is_some_and(|t| reader.as_deref() != Some(t.child.as_str()))
                {
                    i.unread_results.remove(id);
                }
            }
        });
    }

    fn x_children(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let (pv, sid) = self.x_state(name)?;
        let mut kids: Vec<String> = self
            .agents
            .locked()
            .values()
            .filter(|a| a.parent.as_deref() == Some(name))
            .map(|a| a.name.clone())
            .collect();
        kids.sort();
        let mut items = vec![];
        let mut states = vec![];
        let mut known_settled = !kids.is_empty();
        let mut pending = false;
        for k in &kids {
            match self.x_state(k) {
                Ok((v, _)) => {
                    known_settled &= Self::lifecycle_settled(&v);
                    states.push(v["state"].as_str().unwrap_or("unknown").to_string());
                    items.push(json!({"agent": k, "state": v["state"], "source": v["source"]}));
                }
                Err(ref e) if super::transient_state_error(e) => {
                    pending = true;
                    states.push("unknown".into());
                    items.push(json!({"agent": k, "state": "unknown", "source": "observed",
                        "sample_pending": true}));
                }
                Err(_) => known_settled = false,
            }
        }
        let all_settled = known_settled && !pending;
        // One coalesced event per settle, not one per child.
        let emit = self.x_per(name, &sid, |per| {
            let team = per.team();
            let fire = all_settled && !team.children_settled_emitted;
            if !known_settled || all_settled {
                team.children_settled_emitted = all_settled;
            }
            fire
        });
        if emit {
            self.emit(
                "agent.children_settled",
                json!({"parent": name, "counts": counts(&states)}),
            );
        }
        Ok(json!({"agent": name,
            "parent_state": {"value": pv["state"], "source": pv["source"]},
            "children": items, "counts": counts(&states), "all_children_settled": all_settled,
            "note": "child completion is shown here and never changes parent_state"}))
    }

    /// Global counts always cover every agent; the filtered view is a projection only.
    fn x_rollup(self: &Arc<Self>, p: &Value) -> CallResult {
        let names: Vec<String> = {
            let mut n: Vec<_> = self.agents.locked().keys().cloned().collect();
            n.sort();
            n
        };
        let saved;
        let f = match p["view"].as_str() {
            Some(v) => {
                saved = crate::agents::integ::saved_view(self, v)
                    .ok_or_else(|| err("not_found", format!("no saved view {v}")))?;
                &saved
            }
            None => &p["filter"],
        };
        let mut all = vec![];
        let mut sel = vec![];
        let mut unread = (0u64, 0u64);
        for n in &names {
            let Ok((v, sid)) = self.x_state(n) else {
                continue;
            };
            let state = v["state"].as_str().unwrap_or("unknown").to_string();
            let (labels, un) = self.x_per(n, &sid, |per| (per.labels.clone(), per.unread));
            all.push(state.clone());
            unread.0 += un as u64;
            let mut ok = f["kind"].is_null() || f["kind"] == v["kind"];
            ok &= f["state"].is_null() || f["state"] == state.as_str();
            ok &= f["parent"].is_null() || f["parent"] == v["parent"];
            if let Some(l) = f["label"].as_object() {
                ok &= l.iter().all(|(k, x)| {
                    x.as_str()
                        .is_some_and(|x| labels.get(k).map(|s| s.as_str()) == Some(x))
                });
            }
            if ok {
                unread.1 += un as u64;
                sel.push((n.clone(), state));
            }
        }
        let tasks = self.x_team(|i| {
            let mut c: BTreeMap<String, u64> = BTreeMap::new();
            for t in i.tasks.values() {
                *c.entry(t.status.clone()).or_default() += 1;
            }
            c
        });
        Ok(
            json!({"global": {"counts": counts(&all), "unread_completions": unread.0, "total": all.len()},
            "filtered": {"filter": f, "counts": counts(&sel.iter().map(|x| x.1.clone()).collect::<Vec<_>>()),
                "unread_completions": unread.1, "agents": sel.iter().map(|x| json!({"agent": x.0, "state": x.1})).collect::<Vec<_>>()},
            "delegation_tasks": tasks,
            "note": "counts are observed/reported lifecycle; unread_completions is separate; task statuses are claims about objectives"}),
        )
    }

    fn x_inbox(self: &Arc<Self>) -> CallResult {
        self.poll_reports();
        let mut names: Vec<String> = self.agents.locked().keys().cloned().collect();
        names.sort();
        let now = now_ms();
        let mut g: BTreeMap<&str, Vec<Value>> = [
            "needs_input",
            "review_ready",
            "working",
            "idle",
            "settled",
            "snoozed",
        ]
        .into_iter()
        .map(|k| (k, vec![]))
        .collect();
        for n in &names {
            let Ok((v, sid)) = self.x_state(n) else {
                continue;
            };
            let state = v["state"].as_str().unwrap_or("unknown");
            let (unread, settled, snooze, alias) = self.x_per(n, &sid, |per| {
                (
                    per.unread,
                    per.settled_by.clone(),
                    per.snoozed_until,
                    per.alias.clone(),
                )
            });
            let item = json!({"agent": n, "alias": alias, "state": state, "source": v["source"], "unread": unread,
                "settled_by": settled.as_ref().map(|(b, t)| json!({"by": b, "at_ms": t}))});
            let group = if snooze.is_some_and(|t| t > now) {
                "snoozed"
            } else if state == "blocked" {
                "needs_input"
            } else if settled.is_some() && state != "working" {
                "settled"
            } else if state == "working" {
                "working"
            } else if unread && matches!(state, "idle" | "done" | "failed") {
                "review_ready"
            } else {
                "idle"
            };
            if let Some(list) = g.get_mut(group) {
                list.push(item);
            }
        }
        Ok(
            json!({"groups": g, "note": "group comes from observed state plus human actions; unread is separate and never implies the work was accepted"}),
        )
    }

    fn x_settle(self: &Arc<Self>, p: &Value, settle: bool) -> CallResult {
        let name = req_str(p, "agent")?;
        let by = req_str(p, "by")?;
        if by.is_empty() || by.len() > 48 {
            return Err(err("invalid_params", "by identifies who acted"));
        }
        let (_, sid) = self.x_state(name)?;
        let at = now_ms();
        self.x_per(name, &sid, |per| {
            if settle {
                per.settled_by = Some((by.to_string(), at));
                per.unread = false;
            } else {
                per.settled_by = None;
                per.unread = true;
                per.unread_by = Some((by.to_string(), at));
            }
        });
        self.emit(
            if settle {
                "agent.settled"
            } else {
                "agent.marked_unread"
            },
            json!({"agent": name, "by": by, "at_ms": at}),
        );
        Ok(json!({"agent": name, "settled": settle, "unread": !settle, "by": by, "at_ms": at}))
    }

    fn x_snooze(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let (_, sid) = self.x_state(name)?;
        let ms = p["for_ms"].as_u64().unwrap_or(0).min(7 * 24 * 3600 * 1000);
        let until = (ms > 0).then(|| now_ms() + ms);
        self.x_per(name, &sid, |per| per.snoozed_until = until);
        Ok(json!({"agent": name, "snoozed_until_ms": until}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A notice that cannot be delivered leaves the result recorded and marked as not had; an
    /// await by anyone but its author is the reading of it.
    #[test]
    fn a_result_whose_notice_failed_is_marked_until_the_parent_reads_it() {
        let rt = Runtime::new();
        for name in ["boss", "w"] {
            rt.call(
                "agent.start",
                json!({"name": name, "kind": "fake", "argv": ["sleep", "60"], "placement": "tab"}),
            )
            .unwrap();
        }
        for _ in 0..64 {
            rt.call("agent.mail_send", json!({"to": "boss", "body": "x"}))
                .unwrap();
        }
        let task = rt
            .call(
                "agent.handover",
                json!({"from": "boss", "to": "w", "task": "look"}),
            )
            .unwrap()["task"]
            .as_str()
            .unwrap()
            .to_string();
        let sid = rt.x_session("w").unwrap();
        rt.x_per("w", &sid, |per| per.token = "syt_test".into());
        let reply = rt
            .call(
                "agent.delegation_result",
                json!({"task": task, "token": "syt_test", "result": "R"}),
            )
            .unwrap();
        assert_eq!(reply["notify_error"], "mailbox_full", "{reply}");
        let unread = || rt.x_team(|i| i.unread_results.contains(&task));
        assert!(unread());
        let got = rt
            .call("agent.await", json!({"tasks": [task], "timeout_ms": 100}))
            .unwrap();
        assert_eq!(got["done"][0]["result"]["text"], "R", "{got}");
        assert!(!unread());
    }

    /// A report that arrives after a cancel was asked for is recorded, and the task still ends
    /// cancelled, never done.
    #[test]
    fn a_late_report_does_not_undo_a_cancel() {
        let rt = Runtime::new();
        for name in ["boss", "w"] {
            rt.call(
                "agent.start",
                json!({"name": name, "kind": "fake", "argv": ["sleep", "60"], "placement": "tab"}),
            )
            .unwrap();
        }
        let sid = rt.x_session("w").unwrap();
        for kind in ["task", "handover"] {
            let task = rt
                .call(
                    "agent.handover",
                    json!({"from": "boss", "to": "w", "task": kind}),
                )
                .unwrap()["task"]
                .as_str()
                .unwrap()
                .to_string();
            rt.x_team(|i| {
                let t = i.tasks.get_mut(&task).unwrap();
                t.kind = kind;
                t.status = "cancel_requested".into();
            });
            rt.x_per("w", &sid, |per| per.token = "syt_test".into());
            rt.call(
                "agent.delegation_result",
                json!({"task": task, "token": "syt_test", "result": "R"}),
            )
            .unwrap();
            let status = rt.x_team(|i| i.tasks[&task].status.clone());
            let want = if kind == "task" {
                "cancel_requested"
            } else {
                "cancelled"
            };
            assert!(status == want || status == "cancelled", "{kind}: {status}");
        }
    }
}
