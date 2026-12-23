//! `policy.status`: what the device policy is and what it locks.

use serde_json::{Value, json};

use super::{DevicePolicy, SourceState, lockable_keys};
use crate::runtime::{ActionSpec, CallResult, Runtime};

pub(crate) const SPECS: &[ActionSpec] = &[ActionSpec {
    name: "policy.status",
    description: "The device restrictions an administrator set: each source file (absent, valid or untrusted, with the reason), the settings it locks and why, and every lockable key. Read only; needs no administrator rights. Read once when Seyal opens",
    scope: "read",
    params: "{}",
}];

impl DevicePolicy {
    pub(crate) fn status(&self) -> Value {
        let sources: Vec<Value> = self
            .reports
            .iter()
            .map(|r| {
                let mut v =
                    json!({"label": r.source.label, "path": r.source.path.display().to_string()});
                match &r.state {
                    SourceState::Absent => v["status"] = json!("absent"),
                    SourceState::Valid {
                        organisation,
                        locks,
                        warnings,
                    } => {
                        v["status"] = json!("valid");
                        v["organisation"] = json!(organisation);
                        v["locks"] = json!(locks);
                        v["warnings"] = json!(warnings);
                    }
                    SourceState::Untrusted(why) => {
                        v["status"] = json!("untrusted");
                        v["reason"] = json!(why);
                    }
                }
                v
            })
            .collect();
        let locked: Vec<Value> = self
            .locks
            .iter()
            .map(|(k, l)| json!({"key": k, "value": l.value, "by": l.by, "reason": l.reason}))
            .collect();
        let untrusted = self
            .reports
            .iter()
            .any(|r| matches!(r.state, SourceState::Untrusted(_)));
        json!({
            "active": !self.locks.is_empty(),
            "untrusted": untrusted,
            "organisation": self.organisation,
            "sources": sources,
            "locked": locked,
            "lockable": lockable_keys(),
            "applies": "at service start",
        })
    }
}

impl Runtime {
    pub(crate) fn policy_status(&self) -> CallResult {
        Ok(self.device_policy.status())
    }
}
