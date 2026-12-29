//! ACP lifecycle projection used by managed runs and their permission bridge.

use super::{Binding, Runtime};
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
        let mut agents = self.agents.locked();
        let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
        if !registry.by_run.get(&binding.run_id).is_some_and(|managed| {
            managed.connection_id == binding.connection_id
                && managed.session == binding.session
                && managed.provider_session == binding.provider_session
                && managed.generation == binding.generation
                && managed.status == expected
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
        }
        agent.last_state = state;
        agent.last_display_state = state;
        agent.last_wait = wait;
        true
    }
}
