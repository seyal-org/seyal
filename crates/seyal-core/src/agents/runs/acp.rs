//! ACP callbacks feed the same occupancy and event log as a PTY. Provider updates are
//! untrusted metadata. Resume is a durable one-use claim on a confirmed stopped writer.
use std::{fs, os::unix::fs::MetadataExt, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::record::{Disposition, Source};
use crate::{
    agent::State,
    platform::now_ms,
    runtime::{CallResult, Runtime, err},
    sync::LockExt,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Session {
    dir: (u64, u64),
    pub stopped: bool,
    pub claimed: bool,
}

fn directory(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::symlink_metadata(path).ok()?;
    (meta.is_dir() && path.is_absolute() && fs::canonicalize(path).ok()? == path)
        .then(|| (meta.dev(), meta.ino()))
}

impl Runtime {
    pub(crate) fn preflight_takeover(&self, id: &str, provider_session: &str) -> CallResult {
        self.validate_takeover(id, provider_session, false)
            .map(|row| row.view(0))
    }

    fn validate_takeover(
        &self,
        id: &str,
        provider_session: &str,
        stopped: bool,
    ) -> Result<super::record::Record, crate::proto::ErrorBody> {
        self.require_run_owner()?;
        let snapshot = self.run_record(id)?;
        let Some(session) = snapshot.acp.as_ref() else {
            return Err(err(
                "unsupported_capability",
                "run has no recoverable ACP binding",
            ));
        };
        if snapshot.driver != "acp"
            || snapshot.pending_git.is_some()
            || session.claimed
            || !matches!(
                snapshot.disposition,
                Disposition::Live | Disposition::Closed
            )
            || snapshot.provider_session.as_deref() != Some(provider_session)
        {
            return Err(err(
                "conflict",
                "saved ACP identity or provider session changed",
            ));
        }
        if stopped && !session.stopped {
            return Err(err("conflict", "ACP process group stop is not confirmed"));
        }
        if snapshot.submission_generation.unwrap_or(0) > 0 && !snapshot.submission_settled {
            return Err(err(
                "conflict",
                "takeover requires the last submission to be settled",
            ));
        }
        if !snapshot.persistent {
            return Err(err("conflict", "takeover requires durable run storage"));
        }
        if snapshot.dirty {
            return Err(err(
                "conflict",
                "takeover run has an unflushed durable update",
            ));
        }
        if snapshot.problem.is_some() {
            return Err(err(
                "conflict",
                "takeover run has a durable storage problem",
            ));
        }
        if self.state_lock_status() != "held" || !self.run_setting("runs.enabled") {
            return Err(err(
                "persistence_unavailable",
                "takeover requires exclusive durable state",
            ));
        }
        if self.x_inner(|i| i.manifest.active.sha256.clone()) != snapshot.profile_sha256 {
            return Err(err(
                "conflict",
                "the active profile revision changed since the run",
            ));
        }
        let path = Path::new(snapshot.home["path"].as_str().unwrap_or_default());
        if directory(path) != Some(session.dir) {
            return Err(err("conflict", "the original working directory changed"));
        }
        self.authorize_repo(path)?;
        Ok(snapshot)
    }

    pub(crate) fn claim_takeover(&self, id: &str, provider_session: &str) -> CallResult {
        self.flush_run(id);
        let snapshot = self.validate_takeover(id, provider_session, true)?;
        {
            let mut book = self.runs.locked();
            let row = book
                .rows
                .get_mut(id)
                .filter(|r| !r.pruning && r.revision == snapshot.revision)
                .ok_or_else(|| err("conflict", "the takeover candidate changed"))?;
            let session = row
                .acp
                .as_mut()
                .filter(|s| s.stopped && !s.claimed)
                .ok_or_else(|| err("conflict", "the ACP stop claim changed"))?;
            session.claimed = true;
            // Keep the durable row live while the one-use continuation is being launched.
            // `run.prune` excludes live rows, and restart reconciliation turns an unattached
            // claim into an orphan rather than making it eligible for deletion or replay.
            row.disposition = Disposition::Live;
            row.ended_ms = None;
            row.git_final = false;
            row.adapter_health = Some("takeover_claimed".into());
            row.append(
                Source::Seyal,
                "takeover_claimed",
                json!({"provider_session":"verified"}),
            );
        }
        self.flush_run(id);
        let claimed = self.run_record(id)?;
        if claimed.dirty || claimed.problem.is_some() || self.state_lock_status() != "held" {
            return Err(err(
                "persistence_unavailable",
                "could not persist the one-use takeover claim",
            ));
        }
        Ok(snapshot.view(0))
    }

    pub(crate) fn complete_acp_takeover(
        &self,
        id: &str,
        session: &str,
        pane: Option<&str>,
    ) -> CallResult {
        {
            let mut book = self.runs.locked();
            let row = book
                .rows
                .get_mut(id)
                .ok_or_else(|| err("conflict", "takeover run disappeared after PTY attach"))?;
            if row.driver != "acp"
                || row.pending_git.is_some()
                || row.disposition != Disposition::Live
                || !row.acp.as_ref().is_some_and(|s| s.claimed && s.stopped)
            {
                return Err(err("conflict", "takeover run changed after PTY attach"));
            }
            row.driver = "pty".into();
            row.session = session.into();
            row.pane = pane.map(str::to_owned);
            row.disposition = Disposition::Live;
            row.ended_ms = None;
            row.state = State::Unknown;
            row.source = Source::Seyal;
            row.state_since_ms = now_ms();
            row.last_activity_ms = row.state_since_ms;
            row.adapter_health = Some("takeover_attached".into());
            row.append(
                Source::Seyal,
                "driver_changed",
                json!({"from":"acp","to":"pty","session":session,"confirmed":false}),
            );
        }
        self.flush_run(id);
        let row = self.run_record(id)?;
        if row.driver != "pty"
            || row.session != session
            || row.dirty
            || row.problem.is_some()
            || self.state_lock_status() != "held"
        {
            return Err(err(
                "persistence_unavailable",
                "could not persist the attached PTY continuation",
            ));
        }
        Ok(row.view(0))
    }

    pub(crate) fn finish_failed_acp_takeover(&self, id: &str) -> CallResult {
        {
            let mut book = self.runs.locked();
            let row = book
                .rows
                .get_mut(id)
                .ok_or_else(|| err("conflict", "takeover run disappeared after launch failure"))?;
            if row.driver != "acp"
                || !row.is_live()
                || !row
                    .acp
                    .as_ref()
                    .is_some_and(|session| session.claimed && session.stopped)
            {
                return Err(err(
                    "conflict",
                    "takeover launch failure no longer matches its consumed claim",
                ));
            }
            if row.pending_git.is_some() {
                return Err(err(
                    "persistence_unavailable",
                    "takeover launch failed while Git evidence is unresolved",
                ));
            }
            row.state = State::Unknown;
            row.git_final = false;
            row.adapter_health = Some("takeover_launch_failed".into());
            row.finish(Disposition::Closed, "takeover_launch_failed");
            row.append(
                Source::Seyal,
                "takeover_failed",
                json!({"effect":"no_pty_attached"}),
            );
        }
        self.flush_run(id);
        let row = self.run_record(id)?;
        if row.is_live() {
            return Err(err(
                "persistence_unavailable",
                "takeover launch failure could not be saved",
            ));
        }
        Ok(row.view(0))
    }

    pub(crate) fn acp_takeover_receipt_persisted(&self, id: &str, session: &str) -> bool {
        self.run_record(id).is_ok_and(|row| {
            row.driver == "pty" && row.session == session && !row.dirty && row.problem.is_none()
        })
    }

    pub(crate) fn bind_acp_home(&self, id: &str, cwd: &Path) {
        let Some(dir) = directory(cwd) else { return };
        let Some(path) = cwd.to_str().filter(|p| self.scrub_text(p) == *p) else {
            return;
        };
        let repo = self
            .authorized_checkout_root(cwd)
            .filter(|p| self.scrub_text(p) == *p);
        let branch = repo.as_deref().and_then(|repo| self.launch_branch(repo));
        self.update_run(id, |row| {
            if row.driver != "acp" || row.acp.is_some() {
                return;
            }
            row.acp = Some(Session {
                dir,
                stopped: false,
                claimed: false,
            });
            row.home = json!({"path":path,"repo":repo});
            if let Some(branch) = branch {
                row.home["branch"] = json!(branch);
            }
            if let Some(repo) = &repo {
                row.repos.push(repo.clone());
            }
            row.append(
                Source::Seyal,
                "connected",
                json!({"driver":"acp","protocol":1}),
            );
        });
        if let Some(repo) = repo {
            self.remember_run_checkout(id, &repo);
        }
        self.flush_run(id);
    }

    pub(crate) fn record_acp_prompt(&self, id: &str, generation: u64, text: &str) {
        let excerpt = self.run_excerpt(id, Some(text));
        self.update_run(id, |row| {
            if row.driver != "acp" || row.submission_generation == Some(generation) {
                return;
            }
            row.state = State::Working;
            row.wait = None;
            row.state_since_ms = now_ms();
            row.source = Source::Seyal;
            row.turn_started_ms = Some(row.state_since_ms);
            row.submission_generation = Some(generation);
            row.submission_settled = false;
            row.turns = row.turns.saturating_add(1);
            row.plan = None;
            row.activity = None;
            row.append(
                Source::Seyal,
                "prompt",
                json!({"generation":generation,"text":excerpt,"text_retained":excerpt.is_some()}),
            );
        });
        self.publish_acp_wait_target(id);
    }

    pub(crate) fn record_acp_update(&self, id: &str, generation: u64, label: &Value) {
        let payload = &label["payload"];
        let kind = label["type"].as_str().unwrap_or_default();
        if matches!(kind, "tool_call" | "tool_call_update") {
            super::paths::append_acp_path(self, id, generation, &payload["locations"][0]["path"]);
            if payload.get("push").is_some() {
                super::paths::append_reported_push(self, id, generation, &payload["push"]);
            }
        }
        // Keep no raw parameters, reasoning, command output, content chunks or full tool payload.
        let field = |s: &Value| {
            s.as_str()
                .map(|s| crate::agents::sanitize(&self.scrub_text(s), 160, false))
        };
        let detail = match kind {
            "tool_call" | "tool_call_update" => json!({
                "id":field(&payload["toolCallId"]),"kind":field(&payload["kind"]),
                "status":field(&payload["status"]),"target":field(&payload["locations"][0]["path"])
            }),
            "plan" => {
                let entries = payload["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(128)
                    .collect::<Vec<_>>();
                json!({"reported":entries.len(),"completed":entries.iter().filter(|e|e["status"]=="completed").count(),
                    "in_progress":entries.iter().filter(|e|e["status"]=="in_progress").count()})
            }
            "usage_update" => {
                json!({"used":payload["used"].as_u64(),"size":payload["size"].as_u64()})
            }
            _ => Value::Null,
        };
        self.update_run(id, |row| {
            if row.driver != "acp"
                || row.submission_generation != Some(generation)
                || row.submission_settled
            {
                return;
            }
            row.last_activity_ms = now_ms();
            match kind {
                "tool_call" | "tool_call_update" => {
                    if kind == "tool_call" {
                        row.tools = row.tools.saturating_add(1);
                    }
                    row.activity =
                        (!matches!(detail["status"].as_str(), Some("completed" | "failed")))
                            .then(|| detail.clone());
                }
                "plan" => row.plan = Some(detail.clone()),
                "usage_update" => row.usage = Some(detail.clone()),
                "permission_requested" | "permission_resolved" => {
                    let blocked = kind == "permission_requested";
                    row.state = if blocked {
                        State::Blocked
                    } else {
                        State::Working
                    };
                    row.wait = blocked.then(|| "approval".into());
                    row.state_since_ms = row.last_activity_ms;
                    row.source = Source::Reported;
                }
                _ => return,
            }
            row.append(
                Source::Reported,
                kind,
                json!({"generation":generation,"data":detail}),
            );
        });
        self.publish_acp_wait_target(id);
    }

    pub(crate) fn record_acp_stop(
        &self,
        id: &str,
        generation: u64,
        stop_reason: &str,
        reply: &str,
    ) {
        let excerpt = self.run_excerpt(id, Some(reply));
        let reason = crate::agents::sanitize(&self.scrub_text(stop_reason), 80, false);
        self.update_run(id,|row|{
            if row.driver!="acp" || row.submission_generation!=Some(generation)||row.submission_settled{return;}
            row.state=match stop_reason{
                "end_turn"|"cancelled"|"max_tokens"|"max_turn_requests"=>State::Idle,
                "adapter_error"=>State::Unknown,
                _=>State::Failed,
            };
            row.submission_settled=stop_reason!="adapter_error";
            if !row.submission_settled{row.adapter_health=Some("disconnected".into());}
            row.activity=None;
            row.wait=None;
            row.state_since_ms=now_ms();
            row.source=Source::Reported;
            row.turn_started_ms=None;
            row.append(Source::Reported,"turn_ended",json!({"generation":generation,"stop_reason":reason,"state":row.state,"settled":row.submission_settled}));
            if !reply.is_empty(){
                row.append(Source::Reported,"reply",json!({"generation":generation,"text":excerpt,"text_retained":excerpt.is_some(),"source":"acp"}));
            }
        });
        self.flush_run(id);
        self.publish_acp_wait_target(id);
    }

    fn publish_acp_wait_target(&self, id: &str) {
        let target = self
            .agents
            .locked()
            .values()
            .find(|agent| agent.run.id == id)
            .map(|agent| crate::agent_wait::WaitTarget {
                session: agent.session.clone(),
                run_id: agent.run.id.clone(),
            });
        if let Some(target) = target {
            self.agent_wait.publish_target(&target);
        }
    }

    pub(crate) fn confirm_acp_stopped(&self, id: &str) {
        self.update_run(id, |row| {
            if let Some(session) = &mut row.acp {
                // Stop confirmation is a receipt for this exact provider session. Repeated
                // close/cleanup paths must not append another receipt; a resumed provider gets
                // its own run row with `stopped == false` and can be confirmed independently.
                if session.stopped {
                    return;
                }
                session.stopped = true;
                row.adapter_health = Some("stopped".into());
                row.append(Source::Seyal, "writer_stopped", json!({}));
            }
        });
    }

    pub(crate) fn claim_resume(&self, id: &str) -> CallResult {
        self.require_run_owner()?;
        let snapshot = self.run_record(id)?;
        if snapshot.driver != "acp" {
            return Err(err(
                "unsupported_driver",
                "this run has no qualified ACP resume path",
            ));
        }
        let Some(session) = snapshot.acp.as_ref() else {
            return Err(err(
                "unsupported_capability",
                "run has no recoverable adapter binding",
            ));
        };
        if !session.stopped
            || snapshot.pending_git.is_some()
            || session.claimed
            || snapshot.disposition != Disposition::Closed
            || (snapshot.submission_generation.is_some() && !snapshot.submission_settled)
            || snapshot.provider_session.is_none()
            || !snapshot.persistent
            || snapshot.dirty
            || snapshot.problem.is_some()
        {
            return Err(err(
                "conflict",
                "resume requires a saved, settled run with one confirmed stopped writer and no previous claim",
            ));
        }
        if self.state_lock_status() != "held" || !self.run_setting("runs.enabled") {
            return Err(err(
                "persistence_unavailable",
                "resume requires exclusive durable state",
            ));
        }
        if self.x_inner(|i| i.manifest.active.sha256.clone()) != snapshot.profile_sha256 {
            return Err(err(
                "conflict",
                "the active profile revision changed since the run",
            ));
        }
        let path = Path::new(snapshot.home["path"].as_str().unwrap_or_default());
        if directory(path) != Some(session.dir) {
            return Err(err(
                "conflict",
                "the original working directory is no longer available",
            ));
        }
        self.authorize_repo(path)?;
        {
            let mut book = self.runs.locked();
            let row = book
                .rows
                .get_mut(id)
                .filter(|r| !r.pruning && r.revision == snapshot.revision)
                .ok_or_else(|| err("conflict", "the resume candidate changed"))?;
            let session = row
                .acp
                .as_mut()
                .ok_or_else(|| err("conflict", "the adapter binding changed"))?;
            session.claimed = true;
            row.append(
                Source::Seyal,
                "resume_claimed",
                json!({"previous_revision":snapshot.revision}),
            );
        }
        // A crash after this point leaves an identifiable attempted transition. Never try a
        // second writer just because the client did not see the first response.
        self.flush_run(id);
        let saved = self.run_record(id)?;
        if saved.dirty || saved.problem.is_some() || self.state_lock_status() != "held" {
            return Err(err(
                "persistence_unavailable",
                "could not persist the resume claim",
            ));
        }
        Ok(snapshot.view(0))
    }
}

#[cfg(test)]
mod takeover_failure_tests {
    use super::*;
    use crate::{
        agent::{Agent, Lifetime, State, TurnRecord},
        agents::runs::{Identity, record::Record},
        sync::LockExt,
    };
    use std::time::Instant;

    fn runtime_with_claimed_run() -> (std::sync::Arc<Runtime>, String) {
        let runtime = Runtime::try_with_state(None).unwrap();
        let id = "f".repeat(32);
        let now = Instant::now();
        let agent = Agent {
            run: Identity::new(id.clone(), None),
            name: "fixture".into(),
            kind: "fixture".into(),
            pane: None,
            session: "acp-session".into(),
            unplaced_start: false,
            discovered_pgid: None,
            parent: None,
            role: None,
            lifetime: Lifetime::Persistent,
            report: None,
            approval_guard: None,
            submission_generation: 0,
            report_generation: 0,
            submission_report: None,
            submission_seq: 0,
            awaiting_reported_idle: false,
            reported_work: None,
            completion_emitted: false,
            turn_record: TurnRecord::default(),
            conversation: Default::default(),
            provider_session: Some("provider-session".into()),
            observed_provider_session: None,
            transcript: None,
            created: now,
            state_since: now,
            state_since_ms: crate::agents::now_ms(),
            observed_work_ended: None,
            last_state: State::Idle,
            last_display_state: State::Idle,
            last_wait: None,
            wait_since: now,
        };
        let mut row = Record::new(&agent, "acp", "fixture-profile".into(), false);
        row.acp = Some(Session {
            dir: (1, 2),
            stopped: true,
            claimed: true,
        });
        row.provider_session = agent.provider_session;
        row.home = json!({"path":"/fixture"});
        runtime.runs.locked().rows.insert(id.clone(), row);
        (runtime, id)
    }

    #[test]
    fn no_effect_takeover_failure_closes_the_claimed_run_and_keeps_git_scan_open() {
        let (runtime, id) = runtime_with_claimed_run();
        let result = runtime.finish_failed_acp_takeover(&id).unwrap();
        assert_eq!(result["disposition"], "closed");
        let row = runtime.runs.locked().rows.get(&id).unwrap().clone();
        assert_eq!(row.driver, "acp");
        assert_eq!(row.disposition, Disposition::Closed);
        assert!(row.acp.as_ref().unwrap().claimed);
        assert!(!row.git_final);
        assert!(
            row.events
                .iter()
                .any(|event| event.kind == "takeover_failed")
        );
    }

    #[test]
    fn attached_receipt_is_confirmed_only_when_the_exact_pty_row_is_clean() {
        let (runtime, id) = runtime_with_claimed_run();
        {
            let mut book = runtime.runs.locked();
            let row = book.rows.get_mut(&id).unwrap();
            row.driver = "pty".into();
            row.session = "pty-session".into();
        }
        assert!(runtime.acp_takeover_receipt_persisted(&id, "pty-session"));
        runtime.runs.locked().rows.get_mut(&id).unwrap().dirty = true;
        assert!(!runtime.acp_takeover_receipt_persisted(&id, "pty-session"));
        assert!(!runtime.acp_takeover_receipt_persisted(&id, "other-session"));
    }
}
