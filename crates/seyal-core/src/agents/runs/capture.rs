//! All writers pass an exact occupancy or a previously checked run id. Only sanitized metadata
//! reaches the archive. The book is a leaf lock: callbacks on a row must not take runtime locks.

use super::record::{Disposition, MAX_RECORDS, Record, Source};
use crate::{
    agent::{Agent, Source as AgentSource, State},
    platform::now_ms,
    runtime::Runtime,
    sync::LockExt,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

const MAX_TASK_RECEIPTS: usize = 64;

pub(super) fn task_number(id: &str) -> Option<u64> {
    id.strip_prefix('t')?.parse().ok()
}

fn retain_task(tasks: &mut BTreeMap<String, Value>, truncated: &mut bool, id: &str, data: Value) {
    if tasks.contains_key(id) {
        tasks.insert(id.to_owned(), data);
        return;
    }
    if tasks.len() >= MAX_TASK_RECEIPTS
        && let Some(incoming) = task_number(id)
        && tasks
            .keys()
            .filter_map(|key| task_number(key))
            .min()
            .is_some_and(|oldest| incoming < oldest)
    {
        *truncated = true;
        return;
    }

    tasks.insert(id.to_owned(), data);
    if tasks.len() > MAX_TASK_RECEIPTS {
        let terminal = tasks
            .iter()
            .filter(|(_, data)| {
                data["status"]
                    .as_str()
                    .is_some_and(crate::agents::task::is_terminal)
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        let candidates = if terminal.is_empty() {
            tasks.keys().cloned().collect::<Vec<_>>()
        } else {
            terminal
        };
        let victim = candidates
            .iter()
            .filter_map(|id| task_number(id).map(|n| (n, id.clone())))
            .min()
            .map(|(_, id)| id)
            .or_else(|| candidates.into_iter().min());
        if let Some(victim) = victim {
            tasks.remove(&victim);
        }
        *truncated = true;
    }
}

impl Runtime {
    fn signal_run_update(&self) {
        self.run_update_epoch
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.signal_run_event_waiters();
    }

    pub(crate) fn publish_pending_run_updates(&self) {
        let pending = std::mem::take(&mut self.runs.locked().pending_updates);
        for run_id in pending {
            self.emit("run.updated", json!({"run_id":run_id}));
        }
    }

    pub(crate) fn queue_run_update(&self, run_id: &str) {
        let inserted = self.runs.locked().pending_updates.insert(run_id.to_owned());
        if inserted {
            self.signal_run_update();
        }
    }

    pub(crate) fn validate_run_checkout(
        &self,
        run_id: &str,
        path: &Path,
    ) -> Result<(), crate::proto::ErrorBody> {
        super::actions::require_id(run_id)?;
        let anchor = {
            let book = self.runs.locked();
            let row = book
                .rows
                .get(run_id)
                .ok_or_else(|| crate::runtime::err("not_found", "no retained run with that id"))?;
            if !row.is_live() {
                return Err(crate::runtime::err("stale", "linked run is no longer live"));
            }
            row.worktrees
                .iter()
                .find(|link| link.path == path && link.kind == super::git::Kind::Created)
                .and_then(|link| link.anchor.clone())
                .ok_or_else(|| {
                    crate::runtime::err(
                        "denied",
                        "path is not a created worktree linked to this run",
                    )
                })?
        };
        anchor.verify_root(path).map_err(|_| {
            crate::runtime::err("stale", "linked worktree identity or Git checkout changed")
        })?;
        Ok(())
    }

    pub(crate) fn record_run_artifact(&self, run_id: &str, path: &Path, kind: &str, data: Value) {
        if self.validate_run_checkout(run_id, path).is_err() {
            return;
        }
        let data = self.redact_value(&data);
        let mut book = self.runs.locked();
        let changed = if let Some(row) = book.rows.get_mut(run_id).filter(|row| {
            row.is_live()
                && row.worktrees.iter().any(|link| {
                    link.path == path
                        && link.anchor.is_some()
                        && link.kind == super::git::Kind::Created
                })
        }) {
            row.append(Source::Seyal, kind, data);
            true
        } else {
            false
        };
        drop(book);
        if changed {
            self.queue_run_update(run_id);
        }
    }

    pub(crate) fn run_setting(&self, key: &str) -> bool {
        self.settings
            .locked()
            .get(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// Bind the session id before child setup or registration. A pane report or discovery can
    /// precede the return from placement. All three callers must see exactly one identity.
    pub(crate) fn remember_launch(&self, session: &str, env: &[(String, String)]) {
        if let Some((_, id)) = env.iter().find(|(k, _)| k == "SEYAL_RUN") {
            self.runs
                .locked()
                .starting
                .insert(session.to_string(), id.clone());
        }
    }

    pub(crate) fn forget_launch(&self, id: &str) {
        self.runs.locked().starting.retain(|_, v| v != id);
    }

    pub(crate) fn has_pending_run_launch(&self, session: &str) -> bool {
        self.runs.locked().starting.contains_key(session)
    }

    pub(crate) fn provisional_run(&self, session: &str) -> super::Identity {
        let id = self.runs.locked().starting.get(session).cloned();
        id.map_or_else(super::Identity::observed, |id| {
            super::Identity::new(id, None)
        })
    }

    pub(crate) fn publish_run(&self, ag: &Agent, starter: &str) {
        self.register_run(ag, starter);
        self.update_run(&ag.run.id,|row|{
            if row.session!=ag.session || (row.starter==starter && row.kind==ag.kind && row.parent_run_id==ag.run.parent){return;}
            row.agent=ag.name.clone();
            row.kind=ag.kind.clone();
            row.pane=ag.pane.clone();
            row.parent_run_id=ag.run.parent.clone();
            row.root_run_id=ag.run.root.clone();
            row.starter=starter.into();
            row.append(Source::Seyal,"managed",json!({"kind":row.kind,"agent":row.agent,"parent_run_id":row.parent_run_id,"starter":starter}));
        });
    }

    /// The only entry point that can create a projection. Called with the agent registry held.
    pub(crate) fn register_run(&self, ag: &Agent, starter: &str) {
        if self.runs.locked().rows.contains_key(&ag.run.id) {
            return;
        }
        let profile = self.x_inner(|i| i.manifest.active.sha256.clone());
        let persistent =
            self.st.dir.is_some() && self.owns_state_dir() && self.run_setting("runs.enabled");
        let provider = ag
            .provider_session
            .as_ref()
            .filter(|p| p.len() <= 1024 && !p.is_empty() && self.scrub_text(p) == **p)
            .cloned();
        let mut book = self.runs.locked();
        if book.rows.len() >= MAX_RECORDS {
            // Never forget an owned file or a live or pinned run to free an in-memory slot.
            let oldest = book
                .rows
                .values()
                .filter(|r| !r.is_live() && !r.persistent && !r.pinned)
                .min_by_key(|r| r.started_ms)
                .map(|r| r.run_id.clone());
            if let Some(id) = oldest {
                book.rows.remove(&id);
            } else {
                book.capacity_reached = true;
                return;
            }
        }
        let inserted = !book.rows.contains_key(&ag.run.id);
        book.rows.entry(ag.run.id.clone()).or_insert_with(|| {
            let mut row = Record::new(ag, starter, profile, persistent);
            row.provider_session = provider;
            if starter == "acp" {
                row.state = State::Idle;
                row.adapter_health = Some("connected".into());
            }
            row
        });
        if inserted {
            drop(book);
            self.queue_run_update(&ag.run.id);
        }
    }

    pub(super) fn update_run(&self, id: &str, update: impl FnOnce(&mut Record)) {
        let changed = {
            let mut book = self.runs.locked();
            let Some(row) = book.rows.get_mut(id).filter(|r| r.is_live()) else {
                return;
            };
            let previous = row.revision;
            update(row);
            row.revision != previous
        };
        if changed {
            self.queue_run_update(id);
        }
    }

    /// The registry is still held, so a simultaneous close, report or next submission cannot
    /// overtake the state transition. Repeated reads of identical state create no new events.
    pub(crate) fn project_run_state(
        &self,
        ag: &Agent,
        state: State,
        src: AgentSource,
        settled: bool,
        ended: bool,
    ) {
        self.register_run(ag, "observed");
        let source = match src {
            AgentSource::Observed => Source::Observed,
            AgentSource::Reported => Source::Reported,
        };
        let wait = ag.last_wait.map(|w| w.as_str().to_string());
        self.update_run(&ag.run.id, |row| {
            if row.session != ag.session {
                return;
            }
            if row.state != state
                || row.source != source
                || row.wait != wait
                || row.submission_settled != settled
            {
                if row.state != state {
                    row.state_since_ms = now_ms();
                }
                row.state = state;
                row.source = source;
                row.wait = wait;
                row.submission_settled = settled;
                row.append(
                    source,
                    "state",
                    json!({"state":state,"wait":row.wait,
                    "generation":row.submission_generation,"settled":settled}),
                );
            }
            if ended {
                row.turn_started_ms = None;
                row.append(
                    source,
                    "turn_ended",
                    json!({"generation":row.submission_generation,"state":state}),
                );
            }
        });
    }

    pub(crate) fn run_prompt(&self, ag: &Agent, text: Option<&str>) {
        self.register_run(ag, "observed");
        let excerpt = self.run_excerpt(&ag.run.id, text);
        self.update_run(&ag.run.id, |row| {
            if row.session != ag.session
                || row.submission_generation == Some(ag.submission_generation)
            {
                return;
            }
            row.turns = row.turns.saturating_add(1);
            row.turn_started_ms = Some(now_ms());
            row.submission_generation = Some(ag.submission_generation);
            row.submission_settled = false;
            row.append(
                Source::Seyal,
                "prompt",
                json!({"generation":ag.submission_generation,
                "text":excerpt,"text_retained":excerpt.is_some()}),
            );
        });
    }

    /// Whether the run's agent is known and not private: only then are its words kept. An agent
    /// that is gone (its private mark went with it) keeps none.
    pub(super) fn run_keeps_words(&self, run_id: &str) -> bool {
        let who = self
            .runs
            .locked()
            .rows
            .get(run_id)
            .map(|row| (row.agent.clone(), row.session.clone()));
        who.is_some_and(|(agent, session)| {
            self.x_per_of(&agent, &session, |per| per.private) == Some(false)
        })
    }

    pub(super) fn run_excerpt(&self, run_id: &str, text: Option<&str>) -> Option<String> {
        if !self.run_setting("runs.save_text") || !self.run_keeps_words(run_id) {
            return None;
        }
        // Scrub before taking a prefix: truncation must not make a secret unrecognizable.
        text.map(|t| self.scrub_text(t).chars().take(500).collect())
    }

    pub(crate) fn run_report(&self, ag: &Agent, correlated: bool) {
        let Some(report) = ag.report.as_ref() else {
            return;
        };
        self.register_run(ag, "reported");
        let provider = ag.provider_session.as_ref().map(|id| self.scrub_text(id));
        let reply = if correlated {
            self.run_excerpt(&ag.run.id, report.reply.as_deref())
        } else {
            None
        };
        self.update_run(&ag.run.id, |row| {
            if row.session != ag.session {
                return;
            }
            row.provider_session = provider;
            row.append(
                Source::Reported,
                "report",
                json!({"via":report.via,
                "source_seq":report.seq,"state":report.state,"correlated":correlated,
                "generation":correlated.then_some(ag.submission_generation),
                "has_transcript_pointer":ag.transcript.is_some()}),
            );
            if correlated && report.reply.is_some() {
                row.append(
                    Source::Reported,
                    "reply",
                    json!({"generation":ag.submission_generation,
                    "text":reply,"text_retained":reply.is_some()}),
                );
            }
        });
    }

    pub(crate) fn run_closed(&self, ag: &Agent, reason: &str) {
        self.register_run(ag, "observed");
        self.update_run(&ag.run.id, |row| {
            if row.session == ag.session {
                row.finish(Disposition::Closed, reason);
                if !row.worktrees.is_empty() {
                    row.scan_due = now_ms().saturating_add(1000);
                }
            }
        });
        self.flush_run(&ag.run.id);
    }

    pub(crate) fn run_renamed(&self, ag: &Agent) {
        self.update_run(&ag.run.id, |row| {
            if row.agent == ag.name || row.session != ag.session {
                return;
            }
            let old = std::mem::replace(&mut row.agent, ag.name.clone());
            row.append(Source::Seyal, "renamed", json!({"from":old,"to":row.agent}));
        });
    }

    /// A place comes from an approved launch root or a verified process, never a string
    /// interpolated into the terminal. A path in this display projection carries no authority.
    pub(crate) fn run_places(&self, name: &str, session: &str) {
        let mut places = self.redact_value(&self.agent_places(name, session));
        let mut book = self.runs.locked();
        let Some(row) = book
            .rows
            .values_mut()
            .find(|r| r.is_live() && r.session == session && r.agent == name)
        else {
            return;
        };
        let repos = places["repos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(super::super::places::MAX_REPOS)
            .map(String::from)
            .collect::<Vec<_>>();
        let home = if row.home.is_null() {
            places["home"].clone()
        } else {
            row.home.clone()
        };
        let mut retained = row.repos.clone();
        for repo in repos {
            if retained.len() < super::super::places::MAX_REPOS && !retained.contains(&repo) {
                retained.push(repo);
            }
        }
        if row.home == home && row.repos == retained {
            return;
        }
        row.home = home;
        row.repos = retained;
        places["home"] = row.home.clone();
        places["repos"] = json!(row.repos);
        row.append(Source::Observed, "worktree", places);
        let id = row.run_id.clone();
        drop(book);
        self.queue_run_update(&id);
    }

    pub(crate) fn run_subagent(
        &self,
        name: &str,
        session: &str,
        id: &str,
        kind: Option<&str>,
        active: bool,
    ) {
        let id = self.scrub_text(id);
        let kind = kind.map(|s| self.scrub_text(s));
        let mut book = self.runs.locked();
        let Some(row) = book
            .rows
            .values_mut()
            .find(|r| r.is_live() && r.session == session && r.agent == name)
        else {
            return;
        };
        let info = json!({"id":id,"kind":kind,"active":active,"source":"reported", "native":true});
        if active && row.subagents.len() < 64 {
            row.subagents.insert(id, info.clone());
        } else if !active {
            row.subagents.remove(&id);
        }
        row.append(Source::Reported, "subagent", info);
        let run_id = row.run_id.clone();
        drop(book);
        self.queue_run_update(&run_id);
    }

    pub(crate) fn run_approval(&self, decision: &Value) {
        let Some(session) = decision["session"].as_str() else {
            return;
        };
        let mut event = json!({});
        for k in [
            "id", "request", "rule", "choice", "decider", "outcome", "at_ms", "count",
        ] {
            event[k] = decision[k].clone();
        }
        let event = self.redact_value(&event);
        let mut book = self.runs.locked();
        let changed = if let Some(row) = book
            .rows
            .values_mut()
            .find(|r| r.is_live() && r.session == session && decision["agent"] == r.agent)
        {
            row.append(Source::Seyal, "approval", event);
            Some(row.run_id.clone())
        } else {
            None
        };
        drop(book);
        if let Some(run_id) = changed {
            self.queue_run_update(&run_id);
        }
    }

    /// Teamwork is the authority for all receipts. The run timeline keeps a metadata-only copy
    /// tied to the original session. A late result can be recorded after a child's pane closes.
    pub(crate) fn run_task_receipt(&self, receipt: &Value) {
        let Some(id) = receipt["id"].as_str() else {
            return;
        };
        let mut data = json!({
            "id": id,
            "kind": receipt["kind"],
            "status": receipt["status"],
            "delivery": receipt["delivery"],
            "submission_generation": receipt["submission"],
            "source": receipt["source"],
            "inferred_source": receipt["inferred"]["source"],
            "run_id": receipt["run_id"],
            "verified": receipt["verified"]["passed"],
            "thread": receipt["thread"]
        });
        for field in ["terminal_cause", "status_before_uncertain"] {
            if let Some(value) = receipt.get(field).and_then(Value::as_str) {
                data[field] = json!(value);
            }
        }
        if receipt["kind"] == "handover"
            && receipt["status"] == "running"
            && receipt["delivery"] == "delivered"
            && receipt["result"].is_null()
            && receipt["inferred"]["source"].is_string()
        {
            data["handover_unreported"] = json!(true);
        }
        let data = self.redact_value(&data);
        // The task's short title names the worker's run, only when run text is kept: a title is
        // made from the words of the task.
        let title = self
            .run_setting("runs.save_text")
            .then(|| receipt["run_id"].as_str())
            .flatten()
            .filter(|run_id| self.run_keeps_words(run_id))
            .and_then(|_| {
                self.x_team(|team| {
                    team.tasks
                        .get(id)
                        .and_then(|t| t.ext.as_ref()?.title.clone())
                })
            })
            .map(|title| self.scrub_text(&title));
        let mut book = self.runs.locked();
        let mut changed = Vec::new();
        if let Some(row) = book
            .rows
            .values_mut()
            .find(|r| receipt["run_id"] == r.run_id && !r.pruning)
            && title.is_some()
            && row.title != title
        {
            row.title = title;
            row.dirty = true;
            changed.push(row.run_id.clone());
        }
        for row in book.rows.values_mut().filter(|r| {
            receipt["run_id"] == r.run_id
                || (r.is_live()
                    && receipt["parent_session"] == r.session
                    && receipt["parent"] == r.agent)
        }) {
            if row.pruning || row.tasks.get(id) == Some(&data) {
                continue;
            }
            retain_task(&mut row.tasks, &mut row.tasks_truncated, id, data.clone());
            row.append(Source::Seyal, "task", data.clone());
            changed.push(row.run_id.clone());
        }
        drop(book);
        for run_id in changed {
            self.queue_run_update(&run_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::retain_task;
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn settled_history_keeps_the_newest_numeric_receipts() {
        let mut tasks = BTreeMap::new();
        let mut truncated = false;
        for n in 1..=112 {
            retain_task(
                &mut tasks,
                &mut truncated,
                &format!("t{n}"),
                json!({"status":"done"}),
            );
        }
        assert_eq!(tasks.len(), 64);
        for n in 49..=112 {
            assert!(tasks.contains_key(&format!("t{n}")));
        }
        assert!(!tasks.contains_key("t48"));
        assert!(truncated);
    }

    #[test]
    fn a_late_old_receipt_does_not_displace_newer_history() {
        let mut tasks = BTreeMap::new();
        let mut truncated = false;
        for n in 49..=112 {
            retain_task(
                &mut tasks,
                &mut truncated,
                &format!("t{n}"),
                json!({"status":"done"}),
            );
        }
        retain_task(
            &mut tasks,
            &mut truncated,
            "t5",
            json!({"status":"running"}),
        );
        assert_eq!(tasks.len(), 64);
        assert!(!tasks.contains_key("t5"));
        assert!(tasks.contains_key("t112"));
        assert!(truncated);
    }

    #[test]
    fn settled_receipts_are_evicted_before_active_receipts() {
        let mut tasks = BTreeMap::new();
        let mut truncated = false;
        for n in 1..=64 {
            retain_task(
                &mut tasks,
                &mut truncated,
                &format!("t{n}"),
                json!({"status": if n == 1 { "running" } else { "done" }}),
            );
        }
        retain_task(
            &mut tasks,
            &mut truncated,
            "t65",
            json!({"status":"running"}),
        );
        assert!(tasks.contains_key("t1"));
        assert!(!tasks.contains_key("t2"));
        assert!(tasks.contains_key("t65"));
    }

    #[test]
    fn unresolved_terminal_receipt_states_are_evicted_before_live_work() {
        for status in ["undelivered", "dependency_failed", "suspended"] {
            assert!(crate::agents::task::is_terminal(status));
            let mut tasks = BTreeMap::new();
            let mut truncated = false;
            for n in 1..=64 {
                let state = if n == 2 { status } else { "running" };
                retain_task(
                    &mut tasks,
                    &mut truncated,
                    &format!("t{n}"),
                    json!({"status":state}),
                );
            }
            retain_task(
                &mut tasks,
                &mut truncated,
                "t65",
                json!({"status":"running"}),
            );
            assert!(tasks.contains_key("t1"), "{status}");
            assert!(!tasks.contains_key("t2"), "{status}");
            assert!(tasks.contains_key("t65"), "{status}");
        }
    }
}
