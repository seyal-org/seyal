//! ACP lifecycle projection used by managed runs and their permission bridge.

use std::sync::Arc;

use serde_json::json;

use super::{Binding, Managed, Runtime};
use crate::{agent::State, sync::LockExt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Idle,
    Working,
    Blocked,
    Settled,
    CancelRequested,
    Stopping,
    StoppedCancelled,
    Revoking,
    TakingOver,
    StopUnconfirmed,
    Cancelled,
    Refused,
    AdapterError,
    PromptFailed,
}

impl Status {
    pub(crate) fn terminal(self) -> bool {
        matches!(
            self,
            Self::Settled
                | Self::Cancelled
                | Self::StoppedCancelled
                | Self::Refused
                | Self::AdapterError
                | Self::PromptFailed
        )
    }

    pub(crate) fn submission_settled(self) -> bool {
        matches!(
            self,
            Self::Settled
                | Self::Cancelled
                | Self::StoppedCancelled
                | Self::Refused
                | Self::PromptFailed
        )
    }

    pub(crate) fn can_prompt(self) -> bool {
        matches!(
            self,
            Self::Idle | Self::Settled | Self::Cancelled | Self::Refused
        )
    }

    pub(crate) fn projected(self) -> &'static str {
        match self {
            Self::Working
            | Self::CancelRequested
            | Self::Stopping
            | Self::Revoking
            | Self::TakingOver => "working",
            Self::StopUnconfirmed => "unknown",
            Self::Idle | Self::Settled | Self::Cancelled | Self::StoppedCancelled => "idle",
            Self::Blocked => "blocked",
            Self::Refused | Self::PromptFailed => "failed",
            Self::AdapterError => "unknown",
        }
    }
}

impl Runtime {
    pub(super) fn set_agent_state_if(
        &self,
        name: &str,
        binding: &Binding,
        expected: Status,
        state: State,
        wait: Option<crate::agent::WaitKind>,
    ) -> bool {
        let driver =
            {
                let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                let Some(managed) = registry.by_run.get(&binding.run_id).filter(|managed| {
                    matches_binding(managed, binding) && managed.status == expected
                }) else {
                    return false;
                };
                managed.driver.clone()
            };
        let live = driver.process_is_running().ok();
        let _dispatch = self.defer_dispatch();
        let mut agents = self.agents.locked();
        let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
        if !registry.by_run.get(&binding.run_id).is_some_and(|managed| {
            matches_binding(managed, binding)
                && managed.status == expected
                && Arc::ptr_eq(&managed.driver, &driver)
        }) {
            return false;
        }
        let Some(agent) = agents.get_mut(name).filter(|agent| {
            agent.run.id == binding.run_id
                && agent.session == binding.session
                && agent.submission_generation == binding.generation
        }) else {
            return false;
        };
        if agent.last_state != state || agent.last_wait != wait {
            agent.state_since = std::time::Instant::now();
            agent.state_since_ms = crate::agents::now_ms();
        }
        agent.last_state = state;
        agent.last_display_state = state;
        agent.last_wait = wait;
        drop(registry);
        if let Some(live) = live {
            self.emit_acp_state(agent, projected_status(expected, live), binding.generation);
        }
        true
    }

    /// Samples the authoritative ACP binding for await transitions and the supervisor.
    pub(crate) fn publish_acp_state(&self, name: &str, session: &str) -> bool {
        let (binding, driver) = {
            let agents = self.agents.locked();
            let Some(agent) = agents.get(name).filter(|agent| agent.session == session) else {
                return false;
            };
            let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            let Some(managed) = registry
                .by_run
                .get(&agent.run.id)
                .filter(|run| run.session == session)
            else {
                return false;
            };
            (
                Binding {
                    run_id: agent.run.id.clone(),
                    session: managed.session.clone(),
                    connection_id: managed.connection_id.clone(),
                    provider_session: managed.provider_session.clone(),
                    generation: managed.generation,
                },
                managed.driver.clone(),
            )
        };
        let live = driver.process_is_running().ok();
        let _dispatch = self.defer_dispatch();
        let agents = self.agents.locked();
        let Some(agent) = agents.get(name).filter(|agent| {
            agent.session == session
                && agent.run.id == binding.run_id
                && agent.submission_generation == binding.generation
        }) else {
            return false;
        };
        let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
        let Some(managed) = registry.by_run.get(&binding.run_id).filter(|managed| {
            matches_binding(managed, &binding) && Arc::ptr_eq(&managed.driver, &driver)
        }) else {
            return false;
        };
        let status = managed.status;
        drop(registry);
        if let Some(live) = live {
            self.emit_acp_state(agent, projected_status(status, live), binding.generation);
        }
        true
    }

    fn emit_acp_state(&self, agent: &crate::agent::Agent, state: &str, generation: u64) {
        let wait = (state == "blocked").then(|| json!({"kind":"approval","source":"acp"}));
        let mut event = json!({
            "agent":agent.name, "session":agent.session, "run_id":agent.run.id,
            "state":state, "wait":wait, "turn_finished":false,
        });
        let mut view = event.clone();
        view["submission"] = json!({"generation":generation});
        if self.project_agent_state_event(&mut event, Some(&view)) {
            self.emit("agent.state", event);
        }
    }
}

fn matches_binding(managed: &Managed, binding: &Binding) -> bool {
    managed.connection_id == binding.connection_id
        && managed.session == binding.session
        && managed.provider_session == binding.provider_session
        && managed.generation == binding.generation
}

fn projected_status(status: Status, live: bool) -> &'static str {
    if !live && !status.submission_settled() {
        "unknown"
    } else {
        status.projected()
    }
}
