//! Event polling with gap detection (STATE-018). Sequence numbers are per daemon boot and strictly
//! increasing. A client that asks for events the daemon no longer holds, or from a previous boot,
//! gets `gap:true` and a resync hint instead of silently missing events. `Cursor` is the client
//! side (in `seyal-protocol`): it drops duplicates, notices holes and never rewinds silently.

use std::{sync::Arc, time::Duration};

use serde_json::Value;

use crate::{
    access::Caller,
    runtime::{CallResult, Runtime},
};
use seyal_protocol::{EventPoll, GapReason};

/// True when a target-restricted `caller` may see `data`: it names at least one session, pane or
/// host, and every target it names is one the caller holds. A restricted caller with no list for a
/// kind holds none of that kind, the same rule `Caller::authorize` applies to calls: a caller
/// limited to panes or hosts does not see session events (#441). Untargeted events are hidden
/// from a restricted caller (default deny).
pub fn visible_to(caller: &Caller, data: &Value) -> bool {
    if !caller.restricted() {
        return true;
    }
    let mut named = false;
    for (key, list) in [
        ("session", &caller.sessions),
        ("pane", &caller.panes),
        ("host_id", &caller.hosts),
        ("host", &caller.hosts),
    ] {
        let Some(v) = data.get(key).and_then(Value::as_str) else {
            continue;
        };
        named = true;
        if !list.as_ref().is_some_and(|l| l.iter().any(|a| a == v)) {
            return false;
        }
    }
    named
}

/// One poll's batch within its budgets: at most `limit` (default and ceiling
/// `MAX_EVENTS_PER_POLL`) events and `EVENT_BATCH_BYTES` serialized, always at least the first
/// event (an event's own data is capped when it is emitted). The consumer's cursor then
/// continues from the last event it received (a filtered answer says so in `resume_after`);
/// nothing is dropped, only deferred.
pub(crate) fn bound_batch(
    mut events: Vec<seyal_protocol::Event>,
    limit: Option<u64>,
) -> Vec<seyal_protocol::Event> {
    use seyal_protocol::limits::{EVENT_BATCH_BYTES, MAX_EVENTS_PER_POLL};
    let n = limit.map_or(MAX_EVENTS_PER_POLL, |l| {
        (l as usize).min(MAX_EVENTS_PER_POLL)
    });
    events.truncate(n);
    let mut bytes = 0usize;
    let keep = events
        .iter()
        .position(|e| {
            bytes += serde_json::to_vec(e).map_or(0, |b| b.len());
            bytes > EVENT_BATCH_BYTES
        })
        .unwrap_or(events.len())
        .max(1.min(events.len()));
    events.truncate(keep);
    events
}

pub fn poll(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    poll_as(rt, p, &Caller::full())
}

/// `poll` for a connection with `caller`'s grant: a restricted caller sees only events for its own
/// targets, marked `filtered` so its cursor does not mistake the hidden ones for a gap.
pub fn poll_as(rt: &Arc<Runtime>, p: &Value, caller: &Caller) -> CallResult {
    // The same parameter check the embedded call makes: one contract at both boundaries.
    crate::schema::validate_call("events.poll", p)
        .map_err(|m| crate::runtime::err("invalid_params", m))?;
    let after = p.get("after").and_then(Value::as_u64).unwrap_or(0);
    let ms = p
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(60_000);
    let boot = p.get("boot").and_then(Value::as_str);
    let (events, oldest, last) = rt.event_window(after, Duration::from_millis(ms));
    let reason = GapReason::detect(boot, &rt.st.boot, after, oldest, last);
    let filtered = caller.restricted();
    let poll = match reason {
        Some(r) => EventPoll::gap(r, last, &rt.st.boot, filtered),
        None => {
            let visible: Vec<_> = events
                .into_iter()
                .filter(|e| visible_to(caller, &e.data))
                .collect();
            let total = visible.len();
            let events = bound_batch(visible, p.get("limit").and_then(Value::as_u64));
            let resume = if events.len() < total {
                events.last().map_or(after, |e| e.seq)
            } else {
                last
            };
            let mut poll = EventPoll::events(events, last, &rt.st.boot, filtered);
            poll.resume_after = filtered.then_some(resume);
            poll
        }
    };
    Ok(poll.to_value())
}

// The consumer side lives in the contract crate so every client shares one cursor.
pub use seyal_protocol::{Applied, Cursor};
