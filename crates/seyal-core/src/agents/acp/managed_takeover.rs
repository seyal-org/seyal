//! Visible PTY continuation after a qualified ACP takeover.

use std::sync::Arc;

use serde_json::json;

use super::super::takeover_support::takeover_receipt;
use super::{Driver, Status};
use crate::{
    agents::runs::Identity,
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err},
    sync::LockExt,
};

pub(super) fn claim_live_source(
    runtime: &Runtime,
    run_id: &str,
    session: &str,
    provider_session: &str,
    generation: u64,
) -> Result<Option<(Arc<Driver>, String, String)>, ErrorBody> {
    let mut registry = runtime.acp.lock().unwrap_or_else(|p| p.into_inner());
    let Some(managed) = registry.by_run.get_mut(run_id) else {
        return Ok(None);
    };
    if managed.session != session
        || managed.provider_session != provider_session
        || managed.generation != generation
    {
        return Err(err("agent_replaced", "ACP source binding changed"));
    }
    if !managed.status.can_prompt() && managed.status != Status::StopUnconfirmed {
        return Err(err("busy", "takeover requires a settled turn"));
    }
    managed.status = Status::TakingOver;
    Ok(Some((
        managed.driver.clone(),
        managed.provider_session.clone(),
        managed.connection_id.clone(),
    )))
}

pub(super) fn retire_stopped_source(
    runtime: &Runtime,
    name: &str,
    session: &str,
    run_id: &str,
    connection_id: &str,
    generation: u64,
) -> bool {
    // Revocation uses the same agents -> ACP lock order. The stop happened without either lock;
    // now remove only the exact source that claimed this takeover before the I/O.
    let mut agents = runtime.agents.locked();
    let mut registry = runtime.acp.lock().unwrap_or_else(|p| p.into_inner());
    let agent_matches = agents
        .get(name)
        .is_some_and(|agent| agent.session == session && agent.run.id == run_id);
    let source_matches = registry.by_run.get(run_id).is_some_and(|managed| {
        managed.session == session
            && managed.connection_id == connection_id
            && managed.generation == generation
            && managed.status == Status::TakingOver
    });
    if !agent_matches || !source_matches {
        return false;
    }
    registry.by_run.remove(run_id);
    agents.remove(name);
    true
}

pub(super) fn start_takeover_pty(
    runtime: &Arc<Runtime>,
    name: &str,
    previous_session: &str,
    kind: &str,
    cwd: &str,
    argv: Vec<String>,
    binding: (&Identity, &str),
) -> CallResult {
    let (identity, provider_session) = binding;
    let run_id = identity.id.as_str();
    let started = runtime.ext_start_made_with_run(
        json!({"name":name,"kind":kind,"cwd":cwd,"argv":argv,"placement":"tab"}),
        Some(identity),
        Some(provider_session),
        false,
    );
    let started = match started {
        Ok(started) => started,
        Err(error) => {
            return takeover_start_failed(runtime, name, run_id, previous_session, error);
        }
    };
    let Some(session) = started["session"].as_str() else {
        return takeover_start_failed(
            runtime,
            name,
            run_id,
            previous_session,
            err(
                "invalid_state",
                "PTY continuation returned no session identity",
            ),
        );
    };
    let Some(pane) = started["pane"].as_str() else {
        return takeover_start_failed(
            runtime,
            name,
            run_id,
            previous_session,
            err(
                "invalid_state",
                "visible PTY continuation returned no pane identity",
            ),
        );
    };
    Ok(takeover_receipt(name, run_id, session, Some(pane), true))
}

fn takeover_start_failed(
    runtime: &Runtime,
    name: &str,
    run_id: &str,
    previous_session: &str,
    error: ErrorBody,
) -> CallResult {
    let attached = runtime.agents.locked().get(name).and_then(|agent| {
        (agent.run.id == run_id && agent.session != previous_session)
            .then(|| (agent.session.clone(), agent.pane.clone()))
    });
    if let Some((session, pane)) = attached {
        let durable = runtime.acp_takeover_receipt_persisted(run_id, &session);
        return Ok(takeover_receipt(
            name,
            run_id,
            &session,
            pane.as_deref(),
            durable,
        ));
    }
    runtime.finish_failed_acp_takeover(run_id)?;
    Err(error)
}

#[cfg(test)]
mod retirement_tests {
    use super::super::{Binding, Driver, Managed, Runtime, Status};
    use super::*;
    use crate::agents::acp::Profile;
    use crate::sync::LockExt;
    use serde_json::json;
    use std::{
        collections::{HashMap, HashSet, VecDeque},
        sync::Arc,
    };

    fn agent(name: &str, run_id: &str, session: &str) -> crate::agent::Agent {
        let now = std::time::Instant::now();
        crate::agent::Agent {
            run: Identity::new(run_id.into(), None),
            name: name.into(),
            kind: "fixture".into(),
            pane: None,
            session: session.into(),
            unplaced_start: false,
            discovered_pgid: None,
            parent: None,
            role: None,
            lifetime: Default::default(),
            report: None,
            approval_guard: None,
            submission_generation: 0,
            report_generation: 0,
            submission_report: None,
            submission_seq: 0,
            awaiting_reported_idle: false,
            reported_work: None,
            completion_emitted: false,
            turn_record: Default::default(),
            conversation: Default::default(),
            provider_session: Some("provider-old".into()),
            observed_provider_session: None,
            transcript: None,
            created: now,
            state_since: now,
            state_since_ms: crate::agents::now_ms(),
            observed_work_ended: None,
            last_state: crate::agent::State::Idle,
            last_display_state: crate::agent::State::Idle,
            last_wait: None,
            wait_since: now,
        }
    }

    #[test]
    fn flushing_retired_source_cannot_remove_a_reused_name() {
        let runtime = Runtime::new();
        let name = "retired";
        let run_id = "a4b7c8d9e0f112233445566778899abc";
        let old_session = "acp-old";
        let binding = Binding {
            run_id: run_id.into(),
            connection_id: "connection-old".into(),
            session: old_session.into(),
            provider_session: "provider-old".into(),
            generation: 4,
        };
        let driver = Arc::new(
            Driver::spawn(
                &Profile {
                    command: vec!["/bin/sh".into(), "-c".into(), "sleep 60".into()],
                    ..Default::default()
                },
                "/",
                &HashMap::new(),
                &[],
            )
            .unwrap(),
        );
        runtime
            .agents
            .locked()
            .insert(name.into(), agent(name, run_id, old_session));
        runtime.acp.lock().unwrap().by_run.insert(
            run_id.into(),
            Managed {
                name: name.into(),
                run: Identity::new(run_id.into(), None),
                session: old_session.into(),
                connection_id: binding.connection_id.clone(),
                pane_task: None,
                provider_session: binding.provider_session.clone(),
                cancel: driver.cancel_handle(),
                control: Arc::new(std::sync::Mutex::new(())),
                driver: driver.clone(),
                generation: binding.generation,
                status: Status::TakingOver,
                stop_reason: None,
                reply: String::new(),
                reply_truncated: false,
                reply_message_id: None,
                seen_reply_message_ids: HashSet::new(),
                events: VecDeque::new(),
                updated_ms: 0,
            },
        );
        assert!(runtime.mark_error(run_id, binding.generation));
        {
            let registry = runtime.acp.lock().unwrap();
            let debt = &registry.by_run[run_id];
            assert_eq!(debt.status, Status::StopUnconfirmed);
            assert!(!debt.status.can_prompt());
            assert!(!debt.status.submission_settled());
        }
        assert!(
            claim_live_source(
                &runtime,
                run_id,
                old_session,
                &binding.provider_session,
                binding.generation,
            )
            .unwrap()
            .is_some()
        );
        driver.stop_and_confirm().unwrap();
        assert!(retire_stopped_source(
            &runtime,
            name,
            old_session,
            run_id,
            &binding.connection_id,
            4
        ));
        runtime.confirm_stopped(run_id);
        let replacement_run = "b4b7c8d9e0f112233445566778899abc";
        let replacement_session = "acp-replacement";
        runtime.agents.locked().insert(
            name.into(),
            agent(name, replacement_run, replacement_session),
        );
        runtime.x_forget(name, old_session);
        let current = runtime.agents.locked();
        assert_eq!(current[name].run.id, replacement_run);
        assert_eq!(current[name].session, replacement_session);
    }

    #[test]
    fn stale_forget_preserves_replacement_per_observation_and_files() {
        let runtime = Runtime::new();
        let name = "reuse";
        let first = runtime
            .call(
                "agent.start",
                json!({"name":name,"kind":"generic","argv":["/bin/sh","-c","sleep 60"]}),
            )
            .unwrap();
        let old_session = first["session"].as_str().unwrap().to_owned();
        let old_paths = {
            let ext = runtime.ext.inner.locked();
            let per = &ext.per[name];
            (
                per.report_path.clone().unwrap(),
                per.control_path.clone().unwrap(),
            )
        };
        for path in [&old_paths.0, &old_paths.1] {
            std::fs::write(path, "old").unwrap();
        }
        runtime.track_agent_states();
        runtime.agents.locked().remove(name);
        runtime.end_session(&old_session);

        let replacement = runtime
            .call(
                "agent.start",
                json!({"name":name,"kind":"generic","argv":["/bin/sh","-c","sleep 60"]}),
            )
            .unwrap();
        let replacement_session = replacement["session"].as_str().unwrap().to_owned();
        let replacement_paths = {
            let ext = runtime.ext.inner.locked();
            let per = &ext.per[name];
            (
                per.report_path.clone().unwrap(),
                per.control_path.clone().unwrap(),
            )
        };
        for path in [&replacement_paths.0, &replacement_paths.1] {
            std::fs::write(path, "replacement").unwrap();
        }
        runtime.track_agent_states();
        runtime.x_forget(name, &old_session);
        {
            let ext = runtime.ext.inner.locked();
            assert_eq!(ext.per[name].session, replacement_session);
            assert_eq!(ext.observed[name].session, replacement_session);
        }
        assert!(replacement_paths.0.exists());
        assert!(replacement_paths.1.exists());
    }
}
