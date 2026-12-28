//! Visible PTY continuation after a qualified ACP takeover.

use std::sync::Arc;

use serde_json::json;

use super::super::takeover_support::takeover_receipt;
use crate::{
    agents::runs::Identity,
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err},
    sync::LockExt,
};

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
