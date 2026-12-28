//! Exact-occupancy termination for a revoked pane capability.

use std::sync::Arc;

use super::{Runtime, Status, driver_error};
use crate::{runtime::CallResult, sync::LockExt};

impl Runtime {
    pub(crate) fn revoke_acp_agent(
        self: &Arc<Self>,
        name: &str,
        expected_session: &str,
    ) -> CallResult {
        let (run_id, connection_id, driver, control, starting, takeover) = {
            let agents = self.agents.locked();
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(agent) = agents
                .get(name)
                .filter(|agent| agent.session == expected_session)
            {
                let run_id = agent.run.id.clone();
                let managed = registry
                    .by_run
                    .get_mut(&run_id)
                    .filter(|managed| managed.session == expected_session)
                    .ok_or_else(|| {
                        crate::runtime::err("unsupported_driver", "agent is not an ACP run")
                    })?;
                let takeover = managed.status == Status::TakingOver;
                // Close admission before dropping the registry. A concurrent takeover cannot
                // claim a status observed before revocation; a takeover already in flight is
                // marked cancelled and stopped without waiting for its close response.
                managed.status = Status::CancelRequested;
                managed.updated_ms = crate::agents::now_ms();
                (
                    run_id,
                    managed.connection_id.clone(),
                    managed.driver.clone(),
                    managed.control.clone(),
                    false,
                    takeover,
                )
            } else {
                let (run_id, pending) = registry
                    .starting
                    .iter_mut()
                    .find(|(_, pending)| {
                        pending.name == name && pending.session == expected_session
                    })
                    .ok_or_else(|| {
                        crate::runtime::err("agent_replaced", "agent session changed")
                    })?;
                pending.revoked = true;
                (
                    run_id.clone(),
                    pending.connection_id.clone(),
                    pending.driver.clone(),
                    pending.control.clone(),
                    true,
                    false,
                )
            }
        };

        // Serialize ordinary permission and prompt admission with their final control write.
        // Takeover is the exception: it may be waiting on session/close, so revoke its exact
        // source immediately and stop the process group without waiting for that response.
        if !starting && !takeover {
            let _control = control.lock().unwrap_or_else(|p| p.into_inner());
            let agents = self.agents.locked();
            let Some(agent) = agents
                .get(name)
                .filter(|agent| agent.session == expected_session && agent.run.id == run_id)
            else {
                return Err(crate::runtime::err(
                    "agent_replaced",
                    "agent session changed",
                ));
            };
            let _ = agent;
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let managed = registry
                .by_run
                .get_mut(&run_id)
                .filter(|managed| {
                    managed.connection_id == connection_id && managed.session == expected_session
                })
                .ok_or_else(|| {
                    crate::runtime::err("agent_replaced", "ACP occupancy changed before stop")
                })?;
            managed.status = Status::CancelRequested;
            managed.updated_ms = crate::agents::now_ms();
        }

        // Process I/O runs without registry or agent locks. For a takeover, status was marked
        // before this call so its later exact retirement cannot remove a replacement.
        driver.stop_and_confirm().map_err(driver_error)?;
        if !starting {
            self.confirm_stopped(&run_id);
        }
        let removed = {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            if starting {
                if registry.starting.get(&run_id).is_some_and(|pending| {
                    pending.connection_id == connection_id && pending.session == expected_session
                }) {
                    registry.starting.remove(&run_id);
                    true
                } else {
                    false
                }
            } else if registry.by_run.get(&run_id).is_some_and(|managed| {
                managed.connection_id == connection_id && managed.session == expected_session
            }) {
                registry.by_run.remove(&run_id);
                true
            } else {
                false
            }
        };
        if !removed {
            return Err(crate::runtime::err(
                "agent_replaced",
                "ACP run changed while stopping",
            ));
        }
        self.agent_session_ended(expected_session);
        Ok(
            serde_json::json!({"closed":true,"run_id":run_id,"session":expected_session,"reason":"grant_revoked"}),
        )
    }
}
