//! Delegation, subagent aggregation, rollups and the agent inbox
//! (AGT-021, AGT-024, AGT-025, AGT-039, AGT-040, AGT-044).
//!
//! A child finishing never completes its parent: the parent's own state is only ever what the
//! parent shows. Unread completion, observed state and a delegated task's reported result are
//! three independent facts and are kept in separate fields.

use crate::sync::LockExt;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{now_ms, req_str, sanitize};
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

    /// The pane of the agent leading others in `tab`: one with a child there and no parent there.
    pub(crate) fn lead_pane(&self, tab: &str) -> Option<String> {
        let panes: Vec<(String, String)> = {
            let m = self.model.locked();
            let mut ids = Vec::new();
            m.tab_ref(tab).ok()?.root.as_ref()?.panes(&mut ids);
            ids.into_iter()
                .filter_map(|id| {
                    let session = m.panes.iter().find(|p| p.id == id)?.session.clone();
                    Some((id, session))
                })
                .collect()
        };
        Self::lead_for_panes(&panes, &self.agents.locked())
    }

    pub(crate) fn lead_for_panes(
        panes: &[(String, String)],
        agents: &HashMap<String, crate::agent::Agent>,
    ) -> Option<String> {
        let here: Vec<_> = panes
            .iter()
            .filter_map(|(pane, session)| {
                let (name, a) = agents.iter().find(|(_, a)| a.session == *session)?;
                Some((pane, name, a.parent.as_deref()))
            })
            .collect();
        let among = |who: &str| here.iter().any(|(_, name, _)| *name == who);
        here.iter()
            .find(|(_, name, parent)| {
                !parent.is_some_and(among) && here.iter().any(|(_, _, p)| *p == Some(name.as_str()))
            })
            .map(|(pane, _, _)| (*pane).clone())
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
        let mut sp = json!({"name": name, "kind": p["kind"]});
        for k in ["argv", "workspace", "role", "lifetime", "cwd"] {
            if !p[k].is_null() {
                sp[k] = p[k].clone();
            }
        }
        let req = json!({"task": p["prompt"], "from": parent, "holder": p["holder"], "new": sp,
            "access":p["access"],"worktree":p["worktree"],"share":p["share"],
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
        let submitted = if p["prompt"].as_str().is_some_and(|s| !s.trim().is_empty()) {
            let end = Instant::now() + Duration::from_millis(super::READY_TIMEOUT_MS + 2_000);
            let session = self.get(&child_session)?;
            loop {
                let delivery = self
                    .x_team(|i| i.tasks.get(&id).map(|t| t.delivery.clone()))
                    .unwrap_or_default();
                match delivery.as_str() {
                    "delivered" => break Some(true),
                    "undelivered"
                    | "refused"
                    | "agent_gone"
                    | "timed_out"
                    | "person_draft"
                    | "target_scope_changed"
                    | "not_sent" => {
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
                            t.status = "undelivered".into();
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
                        t.ext.clone().unwrap_or_default(),
                        super::task_borrowed::settled_handover_reply(t).is_some(),
                        t.status.clone(),
                        t.result.clone(),
                        t.depth,
                        t.created_ms,
                    )
                })
            })
            .ok_or_else(|| err("not_found", format!("no task {id}")))?;
        let (
            parent,
            child,
            parent_session,
            child_session,
            ext,
            unreported,
            mut status,
            result,
            depth,
            created,
        ) = t;
        let result = result.map(|(text, at)| (self.scrub_text(&text), at));
        let child_state = self.x_state_in_session(&child, Some(&child_session)).ok();
        let parent_state = self.x_state_in_session(&parent, Some(&parent_session)).ok();
        let exact_child = self.agents.locked().get(&child).is_some_and(|agent| {
            agent.session == child_session
                && ext.run_id.as_ref().is_none_or(|run| &agent.run.id == run)
                && ext
                    .submission
                    .is_none_or(|generation| agent.submission_generation == generation)
        });
        let mut basis = status.clone();
        let result = result
            .map(|(text, at)| (Some(text), at))
            .or_else(|| ext.restored_result_at_ms.map(|at| (None, at)));
        let pending_settlement = result.is_some() && status != "done";
        if result.is_some() && matches!(status.as_str(), "running" | "done") {
            status = "result_ready".into();
        } else if result.is_none()
            && exact_child
            && matches!(status.as_str(), "running" | "orphaned")
            && child_state
                .as_ref()
                .is_some_and(|(v, _)| crate::agents::ended(v))
        {
            status = "child_finished_without_result".into();
            basis = status.clone();
        }
        let private = child_state
            .as_ref()
            .is_some_and(|(_, sid)| self.x_per(&child, sid, |per| per.private));
        let evidence = child_state.as_ref().and_then(|(v, _)| {
            (!private).then(|| {
                let text = v["text"].as_str().unwrap_or("");
                let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                let tail = tail[tail.len().saturating_sub(10)..].join("\n");
                self.scrub_text(&tail)
            })
        });
        let mut row = json!({"task": id, "parent": parent, "child": child, "depth": depth, "status": status, "age_ms": now_ms().saturating_sub(created),
            "child_state": child_state.as_ref().map(|(v, _)| json!({"state": v["state"], "source": v["source"]})),
            "parent_state": parent_state.as_ref().map(|(v, _)| json!({"state": v["state"], "source": v["source"]})),
            "result_pending_settlement":pending_settlement, "result": result.map(|(r, at)| json!({"text": r, "source": "claimed", "verified_sender": true, "untrusted": true, "at_ms": at})),
            "observed_evidence": {"screen_tail": evidence, "source": "observed"},
            "note": "the child finishing never marks the parent or the objective done"});
        self.add_task_choices(id, &basis, &mut row);
        let basis = Self::task_state_basis(
            &basis,
            &ext,
            unreported,
            child_state.as_ref().map(|(view, _)| view),
        );
        super::task::add_task_state_fields(
            &mut row,
            basis,
            ext.orphaned_at_restart,
            ext.status_before_uncertain.as_deref(),
        );
        Ok(row)
    }

    fn x_delegation_result(self: &Arc<Self>, p: &Value) -> CallResult {
        let id = req_str(p, "task")?;
        let token = req_str(p, "token")?;
        let text = sanitize(&self.scrub_text(req_str(p, "result")?), 8192, true);
        if text.trim().is_empty() {
            return Err(err("invalid_params", "empty result"));
        }
        let (parent, child, parent_session, child_session, task_run, task_submission) = self
            .x_team(|i| {
                i.tasks.get(id).map(|t| {
                    (
                        t.parent.clone(),
                        t.child.clone(),
                        t.parent_session.clone(),
                        t.child_session.clone(),
                        t.ext.as_ref().and_then(|e| e.run_id.clone()),
                        t.ext.as_ref().and_then(|e| e.submission),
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
        let mut agents = self.agents.locked();
        if sid != child_session || !valid_token {
            return Err(err(
                "bad_token",
                format!(
                    "token does not belong to the current child of this task (session_match={}, token_match={valid_token})",
                    sid == child_session
                ),
            ));
        }
        let Some(agent) = agents.get(&child).filter(|a| {
            a.session == child_session
                && task_run.as_ref().is_none_or(|run| &a.run.id == run)
                && task_submission.is_none_or(|generation| a.submission_generation == generation)
        }) else {
            return Err(err(
                "stale_submission",
                "task result is not from the task's current run and submitted turn",
            ));
        };
        let mut ignored_reason = "already_reported";
        // One result per task: a second report for the same submission is ignored and logged.
        let mut failure_expired = false;
        let first = self.x_team(|i| match i.tasks.get_mut(id) {
            Some(t) if t.ext.as_ref().is_some_and(|e| e.inference_claimed) => {
                ignored_reason = "already_settling";
                false
            }
            Some(t)
                if t.result.is_none()
                    && !(t.kind == "delegate" && t.delivery == "none")
                    && (task_submission.is_none() || t.delivery != "delivered") =>
            {
                ignored_reason = "not_delivered";
                false
            }
            Some(t)
                if t.result.is_none()
                    && !super::task::is_terminal(&t.status)
                    && !matches!(
                        t.status.as_str(),
                        "cancel_requested" | "closed" | "parent_closed"
                    ) =>
            {
                if Self::resolve_failed_turn_for_result(t, agent) {
                    failure_expired = true;
                    return false;
                }
                t.result = Some((text.clone(), now_ms()));
                // A delegation without a prompt has no turn to settle. Every submitted
                // turn stays live until the same driver's settlement is observed.
                if t.kind == "delegate" && t.delivery == "none" {
                    t.status = "done".into();
                    if let Some(e) = t.ext.as_mut() {
                        e.finished = true;
                    }
                }
                true
            }
            _ => false,
        });
        if first
            && task_submission.is_some()
            && let Some(ag) = agents.get_mut(&child)
        {
            ag.turn_record.note_result_activity();
        }
        drop(agents);
        if failure_expired {
            self.persist_task(id);
        }
        if first && let Err(error) = self.persist_task_checked(id) {
            return Ok(json!({
                "task": id,
                "delivered": Value::Null,
                "accepted": true,
                "source": "claimed",
                "persisted": false,
                "notification": {"outcome":"not_attempted", "reason":"result_persistence_uncertain", "detail":error.to_string()}
            }));
        }
        if !first {
            self.x_team(|i| {
                if let Some(e) = i.tasks.get_mut(id).and_then(|t| t.ext.as_mut()) {
                    e.ignored_reports += 1;
                }
            });
            self.emit(
                "agent.result_ignored",
                json!({"task": id, "child": child, "reason": ignored_reason}),
            );
            return Ok(
                json!({"task": id, "delivered": Value::Null, "accepted": false, "reason": ignored_reason, "source": "claimed", "notification":{"outcome":"not_attempted","reason":"duplicate_result"}}),
            );
        }
        let durable =
            self.task_store_required && self.owns_state_dir() && self.tasks_file().is_some();
        if parent == "client" && parent_session.is_empty() {
            return Ok(
                json!({"task":id,"delivered":Value::Null,"accepted":true,"source":"claimed","persisted":durable,
                "persistence":if durable {"durable"} else {"memory_only"},
                "notification":{"outcome":"not_attempted","reason":"local_owner_uses_agent_await"}}),
            );
        }
        let parent_outcome = {
            let current = self.agents.locked();
            match current.get(&parent) {
                None => Some("parent_unavailable"),
                Some(agent) if agent.session != parent_session => Some("parent_session_changed"),
                Some(_) => None,
            }
        };
        if let Some(reason) = parent_outcome {
            return Ok(
                json!({"task":id,"delivered":Value::Null,"accepted":true,"source":"claimed","persisted":durable,
                "persistence":if durable {"durable"} else {"memory_only"},
                "notification":{"outcome":"unavailable","reason":reason}}),
            );
        }
        // Return through authorized mail: the child must be allowed to write to its parent.
        let mail = self.mail_deliver(super::workflow::Outgoing {
            to: &parent,
            expected_session: Some(&parent_session),
            from: &child,
            verified: true,
            kind: "result",
            thread: id,
            subject: "delegation result",
            body: &text,
        });
        match mail {
            Ok(mail) => Ok(
                json!({"task": id, "delivered": mail, "accepted":true,"source":"claimed","persisted":durable,
                "persistence":if durable {"durable"} else {"memory_only"},
                "notification":{"outcome":"sent"}}),
            ),
            Err(error) => Ok(
                json!({"task": id, "delivered": Value::Null, "accepted":true,"source":"claimed","persisted":durable,
                "persistence":if durable {"durable"} else {"memory_only"},
                "notification":{"outcome":"unavailable","reason":error.code,"detail":error.message}}),
            ),
        }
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
        let mut authorized = BTreeMap::new();
        for n in &names {
            let Ok((v, sid)) = self.x_state(n) else {
                continue;
            };
            let Some(run_id) = v["run_id"].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            let pane = v["pane"]
                .as_str()
                .or(v["held_pane"].as_str())
                .map(str::to_owned);
            authorized.insert(n.clone(), (sid.clone(), run_id.to_owned(), pane));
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
            let group = if state == "blocked" {
                "needs_input"
            } else if snooze.is_some_and(|t| t > now) {
                "snoozed"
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
        let mail = {
            let agents = self.agents.locked();
            self.packs
                .inbox_items(self)
                .into_iter()
                .filter_map(|e| {
                    let (session, run_id, pane) = authorized.get(&e.id)?;
                    let current = agents.get(&e.id)?;
                    if current.session != *session
                        || current.run.id != *run_id
                        || current.pane != *pane
                    {
                        return None;
                    }
                    let pane = self.agent_pane_fields(current).0;
                    Some(json!({"key": e.key, "agent": e.id, "pane": pane,
                        "unread": e.title, "at_ms": e.at_ms}))
                })
                .collect::<Vec<_>>()
        };
        Ok(json!({"groups": g, "mail": mail,
            "note": "group comes from observed state plus human actions; unread is separate and never implies the work was accepted; mail entries contain metadata only"}))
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
        const MAX_SNOOZE_MS: u64 = 7 * 24 * 3600 * 1000;
        let now = now_ms();
        let until = if let Some(value) = p.get("until_ms") {
            let deadline = value.as_u64().ok_or_else(|| {
                err(
                    "invalid_params",
                    "until_ms must be a Unix timestamp in milliseconds",
                )
            })?;
            if deadline > now + MAX_SNOOZE_MS {
                return Err(err(
                    "invalid_params",
                    "until_ms must be within the next seven days",
                ));
            }
            (deadline > now).then_some(deadline)
        } else {
            let ms = p["for_ms"].as_u64().unwrap_or(0).min(MAX_SNOOZE_MS);
            (ms > 0).then(|| now + ms)
        };
        self.x_per(name, &sid, |per| per.snoozed_until = until);
        Ok(json!({"agent": name, "snoozed_until_ms": until}))
    }
}
