//! Orchestration: tasks sent to agents, awaited, cancelled and approved (AGT-060, -063, -069,
//! -070). Every kind goes through the same path; nothing here names an agent.

use std::sync::Arc;

use serde_json::Value;

use crate::runtime::{CallResult, Runtime};

impl Runtime {
    pub(crate) fn task_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "agent.guide" => self.agent_guide(p),
            _ => return None,
        })
    }
}
