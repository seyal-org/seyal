//! A bounded, owner-facing signal for recoverable socket access failures.

use crate::runtime::Runtime;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use serde_json::json;

#[derive(Clone, Copy)]
pub(crate) enum Reason {
    SharedMcpOff,
    PaneCredential,
    ConnectionCredential,
    OutsideGrant,
}

/// Clock for each static reason. A new connection cannot reset the limit.
#[derive(Default)]
pub(crate) struct Notices(Mutex<[Option<Instant>; 4]>);

impl Notices {
    fn due(&self, reason: Reason) -> bool {
        let now = Instant::now();
        let mut notices = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let last = &mut notices[reason as usize];
        if last.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(30)) {
            return false;
        }
        *last = Some(now);
        true
    }
}

impl Reason {
    pub(crate) fn emit(self, rt: &Runtime) {
        if !rt.access_notices.due(self) {
            return;
        }
        let reason = match self {
            Self::SharedMcpOff => "shared_mcp_off",
            Self::PaneCredential => "pane_credential",
            Self::ConnectionCredential => "connection_credential",
            Self::OutsideGrant => "outside_grant",
        };
        // Deliberately untargeted: restricted event readers cannot see this, and it does
        // not reveal the originating pane, the requested target or any credential.
        rt.emit("agent.access_denied", json!({"reason": reason}));
    }
}

/// The notice is for an attempted action, never for tool inventory, reads or waits.
pub(crate) fn actionable(method: &str) -> bool {
    let Some((family, _)) = method.split_once('.') else {
        return false;
    };
    if !matches!(family, "agent" | "pane" | "session" | "tab") {
        return false;
    }
    crate::runtime::spec_of(method)
        .and_then(crate::policy::of)
        .is_some_and(|policy| {
            matches!(
                policy.effect,
                crate::policy::Effect::Mutate
                    | crate::policy::Effect::Input
                    | crate::policy::Effect::Execute
                    | crate::policy::Effect::Destroy
            )
        })
}
