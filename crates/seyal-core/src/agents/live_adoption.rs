//! Private agent identity and report receipt carried with a live PTY handoff.
//!
//! Only an explicitly launched, persistent agent on a stable observed idle screen may cross this
//! boundary. The PTY handoff owns the session descriptor; this module binds the agent record to
//! that exact accepted session and preserves the report channel's sequence/cursor.

use std::{collections::HashSet, sync::Arc, time::Instant};

use serde::{Deserialize, Serialize};

use crate::{
    agent::{Agent, Lifetime, State},
    proto::ErrorBody,
    runtime::{Runtime, err},
    sync::LockExt,
};

/// Version is carried by the enclosing live-handoff schema. This value travels only over its
/// owner-only local socket; `agent_token` is the agent report credential, never a pane grant.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LiveAgentAdoption {
    agents: Vec<AdoptedAgent>,
    // An older predecessor has no attachment and restores from its journal as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    task_text: Vec<super::task_live_text::TaskLiveText>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl LiveAgentAdoption {
    /// Waiting messages travel: the successor must know how to take them.
    pub(crate) fn has_waiting_messages(&self) -> bool {
        self.agents.iter().any(|agent| !agent.queue.is_empty())
    }

    pub(crate) fn needs_receipt_support(&self) -> bool {
        !self.task_text.is_empty() || self.agents.iter().any(|agent| agent.rename_from.is_some())
    }

    pub(crate) fn has_task_reply_parents(&self) -> bool {
        self.task_text
            .iter()
            .any(|task| task.parent_session.is_some())
    }

    pub(crate) fn contains(&self, name: &str, session: &str) -> bool {
        self.agents
            .iter()
            .any(|agent| agent.name == name && agent.session == session)
    }
}

/// A message that waits for the agent, carried to the same agent in the successor.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WireQueued {
    id: u64,
    grant: Option<String>,
    text: String,
    queued_ms: u64,
    delivered_ms: Option<u64>,
    status: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AdoptedAgent {
    /// Additive: an older receiver refuses a receipt with it (the predecessor asks first).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    queue: Vec<WireQueued>,
    #[serde(default, skip_serializing_if = "is_zero")]
    next_queue: u64,
    run: super::runs::Identity,
    name: String,
    /// A person's rename keeps the original report channel, which is still in the worker's env.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rename_from: Option<String>,
    kind: String,
    session: String,
    pane: Option<String>,
    /// Additive: an older receiver refuses the unknown field, a missing one means false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unplaced_start: bool,
    parent: Option<String>,
    role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provider_session: Option<String>,
    lifetime: Lifetime,
    child_pid: u32,
    agent_token: String,
    submission_generation: u64,
    submission_seq: u64,
    report_seq: u64,
    report_append_seq: u64,
    report_offset: u64,
    report_file_epoch: u64,
    report_file_disabled: bool,
    report_done: bool,
    control_seq: u64,
    turn: Option<String>,
}

fn report_channel_name<'a>(per: &'a super::Per, directory: &std::path::Path) -> Option<&'a str> {
    let report = per.report_path.as_deref()?.strip_prefix(directory).ok()?;
    let prefix = report.to_str()?.strip_suffix(".rep")?;
    let (name, token) = prefix.rsplit_once('-')?;
    (crate::agent::valid_name(name)
        && per.token.get(..8) == Some(token)
        && per.control_path.as_deref() == Some(directory.join(format!("{prefix}.ctl")).as_path()))
    .then_some(name)
}

/// Snapshot agent identities only for the exact sessions the predecessor is offering. A session
/// that does not contain a known agent is ordinary terminal state and is omitted. An agent that
/// is present but cannot be proven safe makes the handoff fail closed.
pub(crate) fn snapshot_for_sessions(
    rt: &Arc<Runtime>,
    offered_sessions: &[String],
) -> Result<LiveAgentAdoption, ErrorBody> {
    let offered: HashSet<&str> = offered_sessions.iter().map(String::as_str).collect();
    if offered.len() != offered_sessions.len() || offered.iter().any(|id| id.is_empty()) {
        return Err(err("handoff_failed", "invalid offered session identities"));
    }

    let report_dir = rt.st.dir.as_deref().map(|dir| dir.join(super::REPORT_DIR));
    // An agent hidden from the layout keeps a held id in `pane`, so "has a pane" is asked of
    // the layout itself (read before the agents lock).
    let in_layout: std::collections::HashSet<String> = rt
        .model
        .locked()
        .panes
        .iter()
        .map(|pane| pane.session.clone())
        .collect();
    let candidates = {
        let agents = rt.agents.locked();
        let inner = rt.ext.inner.locked();
        let mut candidates = Vec::new();
        for agent in agents
            .values()
            .filter(|agent| offered.contains(agent.session.as_str()))
        {
            if agent.discovered_pgid.is_some() || agent.lifetime != Lifetime::Persistent {
                return Err(err(
                    "handoff_failed",
                    "a discovered or non-persistent agent cannot be adopted",
                ));
            }
            let per = inner
                .per
                .get(&agent.name)
                .filter(|per| per.session == agent.session)
                .ok_or_else(|| err("handoff_failed", "agent report identity is unavailable"))?;
            if per.holder.is_some()
                || per.private
                || per.token.len() != 32
                || !per.token.bytes().all(|b| b.is_ascii_hexdigit())
                || per.report_path.is_none()
                || per.control_path.is_none()
            {
                return Err(err(
                    "handoff_failed",
                    "agent report identity is private, held or incomplete",
                ));
            }
            let directory = report_dir
                .as_ref()
                .ok_or_else(|| err("handoff_failed", "agent report directory is unavailable"))?;
            let launch_name = report_channel_name(per, directory).ok_or_else(|| {
                err(
                    "handoff_failed",
                    "agent report channel cannot be re-created safely",
                )
            })?;
            let renamed = per.was_manually_renamed();
            if launch_name != agent.name && (!renamed || !in_layout.contains(&agent.session)) {
                return Err(err(
                    "handoff_failed",
                    "agent report channel cannot be re-created safely",
                ));
            }
            let rename_from = renamed.then(|| launch_name.to_owned());
            let child_pid = per
                .child_pid
                .ok_or_else(|| err("handoff_failed", "agent process identity is unavailable"))?;
            candidates.push((
                agent.run.clone(),
                agent.name.clone(),
                rename_from,
                agent.kind.clone(),
                agent.session.clone(),
                agent.pane.clone(),
                agent.unplaced_start,
                agent.parent.clone(),
                agent.role.clone(),
                agent.provider_session.clone(),
                agent.lifetime,
                agent.submission_generation,
                agent.submission_seq,
                child_pid,
                per.token.clone(),
                per.report_seq,
                per.report_append_seq,
                per.report_offset,
                per.report_file_epoch,
                per.report_file_disabled,
                per.report_done,
                per.control_seq,
                per.turn.clone(),
            ));
        }
        candidates
    };

    let mut records = Vec::with_capacity(candidates.len());
    for (
        run,
        name,
        rename_from,
        kind,
        session,
        pane,
        unplaced_start,
        parent,
        role,
        provider_session,
        lifetime,
        submission_generation,
        submission_seq,
        child_pid,
        agent_token,
        report_seq,
        report_append_seq,
        report_offset,
        report_file_epoch,
        report_file_disabled,
        report_done,
        control_seq,
        turn,
    ) in candidates
    {
        let live = rt
            .get(&session)
            .map_err(|_| err("handoff_failed", "agent session is unavailable"))?;
        let (process_pid, _) = live.pids();
        if live.has_exited() || process_pid != Some(child_pid) {
            return Err(err(
                "handoff_failed",
                "agent process identity is no longer the launched process",
            ));
        }
        let view = rt
            .clone()
            .x_view(&name)
            .map_err(|_| err("handoff_failed", "agent state could not be verified"))?;
        if view["session"].as_str() != Some(&session)
            || view["kind"].as_str() != Some(&kind)
            || crate::agent::view_pane(&view) != pane.as_deref()
            || view["state"] != "idle"
            || view["source"] != "observed"
            || view["lifecycle_state"] != "idle"
            || view["lifecycle_source"] != "observed"
            || view["process"]["exited"] != false
            || view["approval_pending"] != false
            || view["person_draft"] != false
        {
            return Err(err(
                "handoff_failed",
                "agent is not at a verified, unblocked idle prompt",
            ));
        }
        // The screen sample is taken without either identity lock. Confirm that its occupant and
        // report high-water still match the receipt we captured before sampling.
        let unchanged = {
            let agents = rt.agents.locked();
            let inner = rt.ext.inner.locked();
            agents.get(&name).is_some_and(|agent| {
                agent.session == session
                    && agent.run == run
                    && agent.kind == kind
                    && agent.pane == pane
                    && agent.parent == parent
                    && agent.role == role
                    && agent.provider_session == provider_session
                    && agent.lifetime == lifetime
                    && agent.discovered_pgid.is_none()
                    && agent.approval_guard.is_none()
                    && agent.submission_generation == submission_generation
                    && agent.submission_seq == submission_seq
            }) && inner.per.get(&name).is_some_and(|per| {
                per.session == session
                    && per.holder.is_none()
                    && !per.private
                    && per.child_pid == Some(child_pid)
                    && per.token == agent_token
                    && per.was_manually_renamed() == rename_from.is_some()
                    && report_dir
                        .as_deref()
                        .and_then(|dir| report_channel_name(per, dir))
                        == Some(rename_from.as_deref().unwrap_or(&name))
                    && per.report_seq == report_seq
                    && per.report_append_seq == report_append_seq
                    && per.report_offset == report_offset
                    && per.report_file_epoch == report_file_epoch
                    && per.report_file_disabled == report_file_disabled
                    && per.report_done == report_done
                    && per.control_seq == control_seq
                    && per.turn == turn
            })
        };
        if !unchanged {
            return Err(err(
                "handoff_failed",
                "agent identity changed while its idle screen was checked",
            ));
        }
        let (queue, next_queue, sending) = rt
            .x_per_of(&name, &session, |per| {
                let team = per.team();
                let rows: Vec<WireQueued> = team
                    .queue
                    .iter()
                    // What still waits (or was dropped with its agent); removed and delivered
                    // rows are not worth a handoff that an older service would have to refuse.
                    .filter(|q| matches!(q.status, "queued" | "dropped"))
                    .map(|q| WireQueued {
                        id: q.id,
                        grant: q.grant.clone(),
                        text: q.text.clone(),
                        queued_ms: q.queued_ms,
                        delivered_ms: q.delivered_ms,
                        status: q.status.to_owned(),
                    })
                    .collect();
                let next = if rows.is_empty() { 0 } else { team.next_queue };
                (rows, next, team.queue.iter().any(|q| q.status == "sending"))
            })
            .unwrap_or_default();
        if sending {
            return Err(err(
                "handoff_failed",
                "a message is being sent to an agent; try again in a moment",
            ));
        }
        records.push(AdoptedAgent {
            queue,
            next_queue,
            run,
            name,
            rename_from,
            kind,
            session,
            pane,
            unplaced_start,
            parent,
            role,
            provider_session,
            lifetime,
            child_pid,
            agent_token,
            submission_generation,
            submission_seq,
            report_seq,
            report_append_seq,
            report_offset,
            report_file_epoch,
            report_file_disabled,
            report_done,
            control_seq,
            turn,
        });
    }
    Ok(LiveAgentAdoption {
        agents: records,
        task_text: super::task_live_text::snapshot(rt, &offered)?,
    })
}

/// Restore the receipt only after the PTY receiver confirms these exact sessions were accepted.
/// Validation finishes before the first record is inserted, so a malformed handoff cannot leave
/// a partial agent table behind.
pub(crate) fn restore_for_accepted_sessions(
    rt: &Runtime,
    adoption: LiveAgentAdoption,
    accepted_sessions: &[String],
) -> Result<(), ErrorBody> {
    let accepted: HashSet<&str> = accepted_sessions.iter().map(String::as_str).collect();
    if accepted.len() != accepted_sessions.len() {
        return Err(err(
            "handoff_failed",
            "duplicate accepted session identities",
        ));
    }
    let mut names = HashSet::new();
    let mut runs = HashSet::new();
    let mut sessions = HashSet::new();
    let mut restored = Vec::with_capacity(adoption.agents.len());
    for record in adoption.agents {
        if !record.run.valid()
            || !runs.insert(record.run.id.clone())
            || !names.insert(record.name.clone())
            || !sessions.insert(record.session.clone())
            || !accepted.contains(record.session.as_str())
            || !crate::agent::valid_name(&record.name)
            || record
                .rename_from
                .as_deref()
                .is_some_and(|name| !crate::agent::valid_name(name))
            || record.kind.trim().is_empty()
            || record
                .provider_session
                .as_deref()
                .is_some_and(|id| !super::launch::resume_id_ok(id))
            || record.lifetime != Lifetime::Persistent
            || record.child_pid <= 1
            || record.submission_generation == u64::MAX
            || record.queue.len() > super::workflow::QUEUE_CAP * 2
            || record.queue.iter().any(|q| {
                !matches!(q.status.as_str(), "queued" | "removed" | "dropped" | "delivered")
                    || q.text.chars().count() > 4096
            })
            || record.agent_token.len() != 32
            || !record.agent_token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(err("handoff_failed", "agent adoption receipt is invalid"));
        }
        let session = rt
            .get(&record.session)
            .map_err(|_| err("handoff_failed", "accepted agent session is missing"))?;
        let (pid, _) = session.pids();
        if session.has_exited() || pid != Some(record.child_pid) {
            return Err(err(
                "handoff_failed",
                "accepted agent session no longer matches its launched process",
            ));
        }
        let report_dir = rt
            .st
            .dir
            .as_deref()
            .map(|dir| dir.join(super::REPORT_DIR))
            .ok_or_else(|| err("handoff_failed", "agent report directory is unavailable"))?;
        if !crate::platform::private_dir_ok(&report_dir) {
            return Err(err(
                "handoff_failed",
                "agent report directory is not private",
            ));
        }
        let channel_name = record.rename_from.as_deref().unwrap_or(&record.name);
        let prefix = format!("{channel_name}-{}", &record.agent_token[..8]);
        restored.push((
            record,
            report_dir.join(format!("{prefix}.rep")),
            report_dir.join(format!("{prefix}.ctl")),
        ));
    }

    let now = Instant::now();
    let max_generation = restored
        .iter()
        .map(|(record, _, _)| record.submission_generation)
        .max()
        .unwrap_or(0);
    crate::agent::observe_submission_generation(max_generation)
        .map_err(|_| err("handoff_failed", "agent submission generation is exhausted"))?;

    let adopted_sessions: Vec<String> = restored
        .iter()
        .map(|(record, _, _)| record.session.clone())
        .collect();
    let mut agents = rt.agents.locked();
    let mut inner = rt.ext.inner.locked();
    if restored.iter().any(|(record, _, _)| {
        agents.contains_key(&record.name) || inner.per.contains_key(&record.name)
    }) {
        return Err(err(
            "handoff_failed",
            "agent name became occupied during adoption",
        ));
    }
    for (record, report_path, control_path) in restored {
        let name = record.name.clone();
        let session = record.session.clone();
        agents.insert(
            name.clone(),
            Agent {
                run: record.run,
                name: record.name,
                kind: record.kind,
                pane: record.pane,
                unplaced_start: record.unplaced_start,
                session: session.clone(),
                discovered_pgid: None,
                parent: record.parent,
                role: record.role,
                lifetime: record.lifetime,
                report: None,
                approval_guard: None,
                submission_generation: record.submission_generation,
                report_generation: record.submission_generation,
                submission_report: None,
                submission_seq: record.submission_seq,
                awaiting_reported_idle: false,
                reported_work: None,
                completion_emitted: false,
                turn_record: Default::default(),
                conversation: Default::default(),
                provider_session: record.provider_session,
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
            },
        );
        let per = inner
            .per
            .entry(name)
            .or_insert_with(|| super::Per::new(&session));
        *per = super::Per::new(&session);
        per.child_pid = Some(record.child_pid);
        per.token = record.agent_token;
        per.report_path = Some(report_path);
        per.control_path = Some(control_path);
        per.report_seq = record.report_seq;
        per.report_append_seq = record.report_append_seq;
        per.report_offset = record.report_offset;
        per.report_file_epoch = record.report_file_epoch;
        per.report_file_disabled = record.report_file_disabled;
        per.report_done = record.report_done;
        per.control_seq = record.control_seq;
        if record.rename_from.is_some() {
            per.mark_manually_renamed();
        }
        per.turn = record.turn;
        let team = per.team();
        team.next_queue = record.next_queue;
        team.queue = record
            .queue
            .into_iter()
            .map(|q| super::team::Queued {
                id: q.id,
                grant: q.grant,
                text: q.text,
                queued_ms: q.queued_ms,
                delivered_ms: q.delivered_ms,
                status: match q.status.as_str() {
                    "queued" => "queued",
                    "dropped" => "dropped",
                    "delivered" => "delivered",
                    _ => "removed",
                },
            })
            .collect();
    }
    drop(inner);
    drop(agents);
    rt.note_adopted(&adopted_sessions);
    // Tasks whose agent came through the handoff are not "after a restart": their agent is the
    // same one, and Try Again keeps checking that it is.
    rt.x_team(|t| {
        for task in t.tasks.values_mut() {
            if accepted.contains(task.child_session.as_str())
                && let Some(e) = task.ext.as_mut()
            {
                e.cold_restored = false;
            }
        }
    });
    super::task_live_text::restore(rt, adoption.task_text, &accepted)
}

/// Retire report and control files left by agents that were not adopted. The caller runs this
/// only after the successor's positive release handshake; on any uncertain identity, cleanup is
/// skipped so a live channel is never removed.
pub(crate) fn sweep_unadopted_report_files(rt: &Runtime, accepted_sessions: &[String]) {
    let accepted: HashSet<&str> = accepted_sessions.iter().map(String::as_str).collect();
    if accepted.len() != accepted_sessions.len() {
        return;
    }
    let Some(state_dir) = rt.st.dir.as_deref() else {
        return;
    };
    let report_dir = state_dir.join(super::REPORT_DIR);
    let retained = {
        let agents = rt.agents.locked();
        let inner = rt.ext.inner.locked();
        let mut retained = Vec::new();
        for agent in agents
            .values()
            .filter(|agent| accepted.contains(agent.session.as_str()))
        {
            let Some(per) = inner
                .per
                .get(&agent.name)
                .filter(|per| per.session == agent.session)
            else {
                return;
            };
            let (Some(report), Some(control)) = (&per.report_path, &per.control_path) else {
                return;
            };
            if report.parent() != Some(report_dir.as_path())
                || control.parent() != Some(report_dir.as_path())
            {
                return;
            }
            retained.push(report.clone());
            retained.push(control.clone());
        }
        retained
    };
    super::sweep_report_dir_except(state_dir, &retained);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        os::{unix::fs::PermissionsExt, unix::process::CommandExt},
        path::PathBuf,
        process::{Child, Command},
        thread,
        time::Duration,
    };

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = crate::test_support::root()
                .join(format!("seyal-agent-adoption-{}-{id}", std::process::id()));
            std::fs::create_dir(&path).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = crate::test_support::remove_own(&self.0);
        }
    }

    fn until<T>(mut f: impl FnMut() -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Some(value) = f() {
                return value;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for agent screen");
    }

    fn worker() -> Child {
        Command::new("sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap()
    }

    #[test]
    fn report_cleanup_keeps_only_validated_live_channels() {
        let root = TestDir::new();
        let report_dir = root.0.join(super::super::REPORT_DIR);
        std::fs::create_dir(&report_dir).unwrap();
        std::fs::set_permissions(&report_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let retained_report = report_dir.join("kept.rep");
        let retained_control = report_dir.join("kept.ctl");
        let stale_report = report_dir.join("stale.rep");
        let stale_control = report_dir.join("stale.ctl");
        for path in [
            &retained_report,
            &retained_control,
            &stale_report,
            &stale_control,
        ] {
            std::fs::write(path, b"fixture").unwrap();
        }

        super::super::sweep_report_dir_except(
            &root.0,
            &[retained_report.clone(), retained_control.clone()],
        );

        assert!(retained_report.is_file());
        assert!(retained_control.is_file());
        assert!(!stale_report.exists());
        assert!(!stale_control.exists());
    }

    #[test]
    fn snapshot_carries_only_an_explicit_worker_at_observed_idle() {
        let root = TestDir::new();
        let rt = Runtime::with_state(Some(root.0.join("layout.json")));
        let started = rt
            .call(
                "agent.start",
                json!({
                    "name":"adopted", "kind":"generic",
                    "argv":["/bin/sh", "-c", "stty -echo; printf '> '; sleep 60"]
                }),
            )
            .unwrap();
        let session = started["session"].as_str().unwrap().to_owned();
        until(|| {
            let view = rt.call("agent.get", json!({"agent":"adopted"})).ok()?;
            (view["state"] == "idle" && view["source"] == "observed").then_some(())
        });

        let receipt = snapshot_for_sessions(&rt, std::slice::from_ref(&session)).unwrap();
        assert_eq!(receipt.agents.len(), 1);
        assert_eq!(receipt.agents[0].name, "adopted");
        assert_eq!(receipt.agents[0].session, session);
        assert!(receipt.agents[0].child_pid > 1);
        assert_eq!(receipt.agents[0].lifetime, Lifetime::Persistent);
        assert!(receipt.agents[0].unplaced_start, "started with no place");
        let encoded = serde_json::to_value(&receipt).unwrap();
        assert_eq!(encoded["agents"][0]["unplaced_start"], true);
        assert!(encoded["agents"][0]["agent_token"].as_str().is_some());
        let decoded: LiveAgentAdoption = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded.agents.len(), 1);
        rt.x_per("adopted", &session, |per| per.private = true);
        assert!(snapshot_for_sessions(&rt, std::slice::from_ref(&session)).is_err());
        rt.x_per("adopted", &session, |per| per.private = false);
        rt.call("agent.rename", json!({"agent":"adopted", "to":"renamed"}))
            .unwrap();
        assert!(snapshot_for_sessions(&rt, std::slice::from_ref(&session)).is_err());
    }

    #[test]
    fn snapshot_carries_waiting_messages_and_refuses_while_one_is_being_sent() {
        let root = TestDir::new();
        let rt = Runtime::with_state(Some(root.0.join("layout.json")));
        let started = rt
            .call(
                "agent.start",
                json!({
                    "name":"adopted", "kind":"generic",
                    "argv":["/bin/sh", "-c", "stty -echo; printf '> '; sleep 60"]
                }),
            )
            .unwrap();
        let session = started["session"].as_str().unwrap().to_owned();
        until(|| {
            let view = rt.call("agent.get", json!({"agent":"adopted"})).ok()?;
            (view["state"] == "idle" && view["source"] == "observed").then_some(())
        });
        let push = |status: &'static str| {
            rt.x_per("adopted", &session, |per| {
                let team = per.team();
                team.next_queue += 1;
                let id = team.next_queue;
                team.queue.push_back(crate::agents::team::Queued {
                    id,
                    grant: None,
                    text: "words".into(),
                    queued_ms: 1,
                    delivered_ms: None,
                    status,
                });
            })
        };
        push("queued");
        let receipt = snapshot_for_sessions(&rt, std::slice::from_ref(&session)).unwrap();
        assert!(receipt.has_waiting_messages());
        assert_eq!(receipt.agents[0].queue[0].text, "words");
        push("sending");
        let refused = snapshot_for_sessions(&rt, std::slice::from_ref(&session));
        assert!(refused.is_err(), "a message being sent blocks the handoff");
    }

    #[test]
    fn restore_requires_the_exact_accepted_live_process_and_advances_generation_floor() {
        let root = TestDir::new();
        let report_dir = root.0.join(super::super::REPORT_DIR);
        std::fs::create_dir(&report_dir).unwrap();
        std::fs::set_permissions(&report_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let rt = Runtime::with_state(Some(root.0.join("layout.json")));
        let mut child = worker();
        let pid = child.id();
        let (peer, _keep_peer) = std::os::unix::net::UnixStream::pair().unwrap();
        rt.adopt_session(
            "adopt-session",
            peer.into(),
            i32::try_from(pid).unwrap(),
            80,
            24,
            b"",
            (0, None),
            false,
            crate::runtime::state::SessMeta::default(),
        )
        .unwrap();
        let receipt = LiveAgentAdoption {
            agents: vec![AdoptedAgent {
                queue: vec![
                    WireQueued {
                        id: 4,
                        grant: None,
                        text: "still waiting".into(),
                        queued_ms: 1,
                        delivered_ms: None,
                        status: "queued".into(),
                    },
                    WireQueued {
                        id: 5,
                        grant: None,
                        text: "taken away".into(),
                        queued_ms: 2,
                        delivered_ms: None,
                        status: "removed".into(),
                    },
                ],
                next_queue: 5,
                run: super::super::runs::Identity::observed(),
                name: "adopted".into(),
                rename_from: None,
                kind: "generic".into(),
                session: "adopt-session".into(),
                pane: None,
                unplaced_start: true,
                parent: None,
                role: None,
                provider_session: Some("pinned-session".into()),
                lifetime: Lifetime::Persistent,
                child_pid: pid,
                agent_token: "a".repeat(32),
                submission_generation: 810,
                submission_seq: 4,
                report_seq: 12,
                report_append_seq: 19,
                report_offset: 207,
                report_file_epoch: 2,
                report_file_disabled: false,
                report_done: false,
                control_seq: 3,
                turn: Some("turn-a".into()),
            }],
            task_text: Vec::new(),
        };
        let run = receipt.agents[0].run.clone();
        let mut wrong_id = receipt.clone();
        wrong_id.agents[0].run.id = "../invalid".into();
        assert!(restore_for_accepted_sessions(&rt, wrong_id, &["adopt-session".into()]).is_err());
        let wrong_sessions = vec!["some-other-session".to_string()];
        assert!(restore_for_accepted_sessions(&rt, receipt.clone(), &wrong_sessions).is_err());
        let mut replaced_process = receipt.clone();
        replaced_process.agents[0].child_pid += 1;
        assert!(
            restore_for_accepted_sessions(&rt, replaced_process, &["adopt-session".into()])
                .is_err()
        );
        assert!(rt.agents.locked().is_empty());
        restore_for_accepted_sessions(&rt, receipt, &["adopt-session".into()]).unwrap();
        let agents = rt.agents.locked();
        let agent = agents.get("adopted").unwrap();
        assert_eq!(agent.run, run);
        assert_eq!(agent.session, "adopt-session");
        assert_eq!(agent.provider_session.as_deref(), Some("pinned-session"));
        assert!(agent.observed_provider_session.is_none() && agent.transcript.is_none());
        assert_eq!(agent.submission_generation, 810);
        assert_eq!(agent.submission_seq, 4);
        assert!(agent.unplaced_start, "the flag survives a live update");
        drop(agents);
        let next = crate::agent::next_submission_generation().unwrap();
        assert!(next > 810);
        assert!(crate::agent::submission_generation_high_water() >= next);
        let old_stamp = crate::agent::Submission {
            session: "adopt-session".into(),
            generation: 810,
        };
        let mut agents = rt.agents.locked();
        let agent = agents.get_mut("adopted").unwrap();
        assert!(agent.matches_submission(&old_stamp));
        agent.submission_generation = next;
        assert!(!agent.matches_submission(&old_stamp));
        drop(agents);
        let inner = rt.ext.inner.locked();
        let per = inner.per.get("adopted").unwrap();
        assert_eq!(per.report_seq, 12);
        assert_eq!(per.report_append_seq, 19);
        assert_eq!(per.report_offset, 207);
        assert_eq!(per.report_file_epoch, 2);
        assert_eq!(per.control_seq, 3);
        drop(inner);
        // The messages that waited for the agent wait for the same agent in the successor.
        let list = rt
            .call("agent.queue_messages", json!({"agent": "adopted"}))
            .unwrap();
        let rows: Vec<(u64, &str, &str)> = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                (
                    i["id"].as_u64().unwrap(),
                    i["status"].as_str().unwrap(),
                    i["text"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![(4, "queued", "still waiting"), (5, "removed", "taken away")]
        );
        assert_eq!(
            rt.x_per("adopted", "adopt-session", |per| per.team().next_queue),
            5
        );
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod task_text_tests {
    use super::*;
    use crate::agents::team::Task;
    use serde_json::json;

    #[test]
    fn p04d_live_adoption_preserves_only_the_submitting_parent_reply_grant() {
        use crate::access::{self, Caller};

        let dir = crate::test_support::unique_dir("p04d-task-parent");
        let path = dir.join("state.json");
        let incumbent = Runtime::try_with_state(Some(path.clone())).unwrap();
        let caller = |session: &str| {
            let mut caller = Caller::full();
            caller.scopes = vec!["read".into(), access::SPAWN_SCOPE.into()];
            caller.panes = Some(vec!["pane".into()]);
            caller.sessions = Some(vec![session.into()]);
            caller
        };
        let reply = |rt: &Arc<Runtime>, session, id| {
            access::with_caller(Some(caller(session)), || {
                rt.call("agent.reply", json!({"task":id}))
            })
        };
        let ids = [
            "lead-session".into(),
            "sibling-session".into(),
            "worker-session".into(),
        ];
        for (id, parent_session) in [("t1", "lead-session"), ("t2", "absent-session")] {
            incumbent.x_team(|team| {
                team.tasks.insert(
                    id.into(),
                    Task {
                        parent: "lead".into(),
                        child: "worker".into(),
                        parent_session: parent_session.into(),
                        child_session: "worker-session".into(),
                        depth: 1,
                        status: "done".into(),
                        result: Some(("fixture reply".into(), 42)),
                        created_ms: 12,
                        summary: "fixture".into(),
                        delivery: "delivered".into(),
                        kind: "task",
                        ext: Some(Box::default()),
                    },
                );
            });
        }
        incumbent
            .call(
                "settings.set",
                json!({"key":"runs.save_text","value":true,"confirm":true}),
            )
            .unwrap();
        incumbent.persist_task_checked("t1").unwrap();
        incumbent.persist_task_checked("t2").unwrap();
        assert_eq!(
            reply(&incumbent, "lead-session", "t1").unwrap()["text"],
            "fixture reply"
        );
        let wire = serde_json::to_vec(&snapshot_for_sessions(&incumbent, &ids).unwrap()).unwrap();
        drop(incumbent);

        let successor = Runtime::try_with_state_for_adoption(Some(path.clone())).unwrap();
        assert_eq!(
            reply(&successor, "lead-session", "t1").unwrap_err().code,
            "denied"
        );
        restore_for_accepted_sessions(&successor, serde_json::from_slice(&wire).unwrap(), &ids)
            .unwrap();
        assert_eq!(
            reply(&successor, "lead-session", "t1").unwrap()["text"],
            "fixture reply"
        );
        for session in ["sibling-session", "worker-session"] {
            assert_eq!(reply(&successor, session, "t1").unwrap_err().code, "denied");
        }
        assert_eq!(
            reply(&successor, "absent-session", "t2").unwrap_err().code,
            "denied"
        );
        drop(successor);
        let cold = Runtime::try_with_state(Some(path)).unwrap();
        assert_eq!(
            reply(&cold, "lead-session", "t1").unwrap_err().code,
            "denied"
        );
        drop(cold);
        crate::test_support::remove_own(dir).unwrap();
    }

    #[test]
    fn p04b_live_adoption_restores_text_for_completed_task_receipts_without_saving_it() {
        const SUMMARY: &str = "Review the synthetic green lantern";
        const REPLY: &str = "The synthetic green lantern works";
        let dir = crate::test_support::unique_dir("p04b-task-handoff");
        let path = dir.join("state.json");
        let incumbent = Runtime::try_with_state(Some(path.clone())).unwrap();
        assert!(!incumbent.run_setting("runs.save_text"));
        incumbent.x_team(|team| {
            team.tasks.insert(
                "t1".into(),
                Task {
                    parent: "lead".into(),
                    child: "worker".into(),
                    parent_session: "lead-session".into(),
                    child_session: "worker-session".into(),
                    depth: 1,
                    status: "done".into(),
                    result: Some((REPLY.into(), 42)),
                    created_ms: 12,
                    summary: SUMMARY.into(),
                    delivery: "delivered".into(),
                    kind: "task",
                    ext: Some(Box::default()),
                },
            );
        });
        incumbent.persist_task_checked("t1").unwrap();
        let file = incumbent.tasks_file().unwrap();
        let journal = std::fs::read_to_string(&file).unwrap();
        assert!(!journal.contains(SUMMARY) && !journal.contains(REPLY));
        let wire = serde_json::to_vec(&snapshot_for_sessions(&incumbent, &[]).unwrap()).unwrap();
        incumbent.shutdown(std::time::Duration::from_secs(2));
        drop(incumbent);

        let successor = Runtime::try_with_state(Some(path)).unwrap();
        // Starting the runtime on its own models a cold restart.
        successor.x_team(|team| {
            let task = &team.tasks["t1"];
            assert!(task.summary.is_empty());
            assert!(task.result.is_none());
        });
        restore_for_accepted_sessions(&successor, serde_json::from_slice(&wire).unwrap(), &[])
            .unwrap();
        successor.x_team(|team| {
            let task = &team.tasks["t1"];
            assert_eq!(task.summary, SUMMARY);
            assert_eq!(task.result, Some((REPLY.into(), 42)));
        });
        successor.persist_task_checked("t1").unwrap();
        let journal = std::fs::read_to_string(&file).unwrap();
        assert!(!journal.contains(SUMMARY) && !journal.contains(REPLY));
        // Receipts with Save Text on need no new envelope fields. A 1.0.0 peer can still
        // adopt them, and the old envelope shape is read without altering the saved receipt.
        successor
            .call(
                "settings.set",
                serde_json::json!({
                    "key":"runs.save_text","value":true,"confirm":true
                }),
            )
            .unwrap();
        successor.persist_task_checked("t1").unwrap();
        let legacy = serde_json::to_value(snapshot_for_sessions(&successor, &[]).unwrap()).unwrap();
        assert_eq!(legacy, serde_json::json!({"agents":[]}));
        successor.shutdown(std::time::Duration::from_secs(2));
        drop(successor);
        let next = Runtime::try_with_state_for_adoption(Some(dir.join("state.json"))).unwrap();
        restore_for_accepted_sessions(&next, serde_json::from_value(legacy).unwrap(), &[]).unwrap();
        next.x_team(|team| assert_eq!(team.tasks["t1"].result, Some((REPLY.into(), 42))));
        next.shutdown(std::time::Duration::from_secs(2));
        drop(next);
        crate::test_support::remove_own(&dir).unwrap();
    }

    #[test]
    fn p04c_live_handoff_refuses_a_receipt_missing_from_the_journal() {
        let dir = crate::test_support::unique_dir("compacted-live-receipt");
        let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
        rt.x_team(|team| {
            team.tasks.insert(
                "t1".into(),
                Task {
                    parent: "lead".into(),
                    child: "worker".into(),
                    parent_session: String::new(),
                    child_session: "worker-session".into(),
                    depth: 1,
                    status: "done".into(),
                    result: Some(("reply still served by incumbent".into(), 42)),
                    created_ms: 12,
                    summary: "summary still served by incumbent".into(),
                    delivery: "delivered".into(),
                    kind: "task",
                    ext: Some(Box::default()),
                },
            );
        });
        rt.persist_task_checked("t1").unwrap();
        assert!(snapshot_for_sessions(&rt, &[]).is_ok());
        std::fs::write(
            rt.tasks_file().unwrap(),
            b"{\"kind\":\"task_sequence\",\"high_water\":1}\n",
        )
        .unwrap();
        assert!(snapshot_for_sessions(&rt, &[]).is_err());
        rt.shutdown(std::time::Duration::from_secs(2));
        drop(rt);
        crate::test_support::remove_own(&dir).unwrap();
    }

    #[test]
    fn p04b_cold_recovery_keeps_only_metadata_of_waiting_queued_and_delivered_tasks() {
        let dir = crate::test_support::unique_dir("p04b-task-recovery");
        let path = dir.join("state.json");
        let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
        let states = [
            ("waiting", "waiting"),
            ("queued", "queued"),
            ("running", "delivered"),
        ];
        for (i, (status, delivery)) in states.into_iter().enumerate() {
            let id = format!("t{}", i + 1);
            rt.x_team(|team| {
                team.tasks.insert(
                    id.clone(),
                    Task {
                        parent: "lead".into(),
                        child: "worker".into(),
                        parent_session: "lead-session".into(),
                        child_session: "worker-session".into(),
                        depth: 1,
                        status: status.into(),
                        result: None,
                        created_ms: 12,
                        summary: "Do not retain this synthetic task".into(),
                        delivery: delivery.into(),
                        kind: "task",
                        ext: Some(Box::default()),
                    },
                );
            });
            rt.persist_task_checked(&id).unwrap();
        }
        assert!(!rt.packs.handoff_blockers(&rt).is_empty());
        assert!(
            snapshot_for_sessions(&rt, &[])
                .unwrap()
                .task_text
                .is_empty()
        );
        rt.shutdown(std::time::Duration::from_secs(2));
        drop(rt);

        let restarted = Runtime::try_with_state(Some(path)).unwrap();
        restarted.x_team(|team| {
            for task in team.tasks.values() {
                assert_eq!(task.status, "orphaned");
                assert_eq!(task.delivery, "restored");
                assert!(task.summary.is_empty());
                assert!(task.parent_session.is_empty());
                assert_eq!(task.child_session, "worker-session");
                assert!(task.ext.as_ref().unwrap().text.is_empty());
            }
            assert_eq!(team.tasks.len(), states.len());
        });
        restarted.shutdown(std::time::Duration::from_secs(2));
        drop(restarted);
        crate::test_support::remove_own(&dir).unwrap();
    }

    #[test]
    fn p04c_legacy_saved_text_and_metadata_only_acceptance_survive_recovery() {
        let dir = crate::test_support::unique_dir("legacy-task-text");
        let path = dir.join("state.json");
        let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
        let file = rt.tasks_file().unwrap();
        rt.shutdown(std::time::Duration::from_secs(2));
        drop(rt);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            format!(
                "{}\n{}\n",
                json!({"id":"t1","kind":"task","status":"running","delivery":"delivered",
                    "parent":"lead","parent_session":"lead-session","child":"worker",
                    "child_session":"worker-session","created_ms":12,"access_read":true,
                    "summary":"saved summary","result":{"text":"saved reply","at_ms":42}}),
                json!({"id":"t2","kind":"task","status":"done","delivery":"delivered",
                    "parent":"lead","parent_session":"lead-session","child":"worker",
                    "child_session":"worker-session","created_ms":13,"access_read":true,
                    "summary":"","result":{"text":null,"at_ms":43}})
            ),
        )
        .unwrap();
        for _ in 0..2 {
            let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
            rt.x_team(|team| {
                assert_eq!(team.tasks["t1"].status, "orphaned");
                assert_eq!(team.tasks["t1"].summary, "saved summary");
                assert_eq!(team.tasks["t1"].result, Some(("saved reply".into(), 42)));
                assert!(team.tasks["t2"].result.is_none());
            });
            let reply = rt.call("agent.reply", json!({"task":"t1"})).unwrap();
            assert_eq!(reply["text"], "saved reply");
            let receipt = rt
                .call("agent.await", json!({"tasks":["t2"],"timeout_ms":0}))
                .unwrap();
            assert_eq!(receipt["done"][0]["result"]["at_ms"], 43, "{receipt}");
            assert!(receipt["done"][0]["result"]["text"].is_null());
            rt.persist_task_checked("t2").unwrap();
            rt.shutdown(std::time::Duration::from_secs(2));
        }
        let rows = Runtime::read_task_records(&file);
        assert_eq!(rows[1]["result"], json!({"text":null,"at_ms":43}));
        let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
        rt.erase_task_bodies_preserving_requests().unwrap();
        rt.shutdown(std::time::Duration::from_secs(2));
        drop(rt);
        let journal = std::fs::read_to_string(&file).unwrap();
        assert!(!journal.contains("saved reply") && !journal.contains("saved summary"));
        crate::test_support::remove_own(&dir).unwrap();
    }
}
