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
        let (run_id, connection_id, driver) = {
            let agents = self.agents.locked();
            let agent = agents
                .get(name)
                .filter(|agent| agent.session == expected_session)
                .ok_or_else(|| crate::runtime::err("agent_replaced", "agent session changed"))?;
            let run_id = agent.run.id.clone();
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let managed = registry
                .by_run
                .get_mut(&run_id)
                .filter(|managed| managed.session == expected_session)
                .ok_or_else(|| {
                    crate::runtime::err("unsupported_driver", "agent is not an ACP run")
                })?;
            managed.status = Status::CancelRequested;
            managed.updated_ms = crate::agents::now_ms();
            (
                run_id,
                managed.connection_id.clone(),
                managed.driver.clone(),
            )
        };

        // No registry or agent lock is held across process I/O. This bounded group stop also
        // wakes permission waits; their exact request is withdrawn when the run entry disappears.
        driver.stop_and_confirm().map_err(driver_error)?;
        self.confirm_stopped(&run_id);
        let removed = {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            if registry.by_run.get(&run_id).is_some_and(|managed| {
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
