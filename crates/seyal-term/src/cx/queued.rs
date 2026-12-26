//! A `host.connect` waits its turn on the window's action queue, behind whatever is slow there,
//! and Core cannot cancel what has not reached it. Each one therefore carries a flag that a
//! disconnect of its host raises: a queued connect then never runs.

use crate::app::backend::CallResult;
use serde_json::{Value, json};
use seyal_protocol::ErrorBody;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The flag of the connects launched for each host since it was last disconnected.
#[derive(Default)]
pub(in crate::app) struct Connects(HashMap<String, Arc<AtomicBool>>);

impl Connects {
    /// Notes an action about to be queued. A connect gets its host's flag; a disconnect raises
    /// it for every connect launched before.
    pub(in crate::app) fn launched(
        &mut self,
        name: &str,
        params: &Value,
    ) -> Option<Arc<AtomicBool>> {
        let host = params["host_id"].as_str()?;
        match name {
            "host.connect" => Some(self.0.entry(host.to_owned()).or_default().clone()),
            "host.disconnect" => {
                self.cancel(host);
                None
            }
            _ => None,
        }
    }

    pub(in crate::app) fn cancel(&mut self, host: &str) {
        if let Some(flag) = self.0.remove(host) {
            flag.store(true, Ordering::Release);
        }
    }
}

/// Runs a queued connect unless it was cancelled. A cancel that lands between the look and
/// Core's own start is seen afterwards, and what came up is closed.
pub(in crate::app) fn connect(
    cancelled: &AtomicBool,
    params: Value,
    mut call: impl FnMut(&str, Value) -> CallResult,
) -> CallResult {
    let answer = || Err(ErrorBody::new("cancelled", "the connect was cancelled"));
    if cancelled.load(Ordering::Acquire) {
        return answer();
    }
    let host = params["host_id"].clone();
    let reply = call("host.connect", params);
    if reply.is_ok() && cancelled.load(Ordering::Acquire) {
        call("host.disconnect", json!({"host_id": host}))?;
        return answer();
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(cancelled: &AtomicBool, during: impl Fn()) -> (Vec<String>, CallResult) {
        let mut calls = Vec::new();
        let reply = connect(cancelled, json!({"host_id": "h1"}), |name, params| {
            assert_eq!(params["host_id"], "h1");
            calls.push(name.to_owned());
            during();
            Ok(json!({"state": "connected"}))
        });
        (calls, reply)
    }

    #[test]
    fn a_connect_cancelled_while_it_is_queued_never_reaches_core() {
        let mut connects = Connects::default();
        let host = json!({"host_id": "h1"});
        let first = connects.launched("host.connect", &host).unwrap();
        let other = connects
            .launched("host.connect", &json!({"host_id": "h2"}))
            .unwrap();
        connects.cancel("h1");
        let (calls, reply) = asked(&first, || {});
        assert!(calls.is_empty(), "{calls:?}");
        assert_eq!(reply.unwrap_err().code, "cancelled");
        assert!(!other.load(Ordering::Acquire), "another host's goes on");

        // A connect after the cancel is a new one, and a queued disconnect cancels like Cancel.
        let again = connects.launched("host.connect", &host).unwrap();
        assert_eq!(asked(&again, || {}).0, ["host.connect"]);
        assert!(connects.launched("host.disconnect", &host).is_none());
        assert!(again.load(Ordering::Acquire));
    }

    #[test]
    fn a_cancel_core_was_too_early_to_see_closes_what_came_up() {
        let flag = AtomicBool::new(false);
        let (calls, reply) = asked(&flag, || flag.store(true, Ordering::Release));
        assert_eq!(calls, ["host.connect", "host.disconnect"]);
        assert_eq!(reply.unwrap_err().code, "cancelled");
    }
}
