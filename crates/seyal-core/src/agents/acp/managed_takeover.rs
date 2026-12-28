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
    if !managed.status.can_prompt() {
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
    identity: &Identity,
) -> CallResult {
    let run_id = identity.id.as_str();
    let started = runtime.ext_start_made_with_run(
        json!({"name":name,"kind":kind,"cwd":cwd,"argv":argv,"placement":"tab"}),
        Some(identity),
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
