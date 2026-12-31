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

fn run_update_owner(caller: &Caller) -> bool {
    crate::access::acts_for_person(caller)
        && crate::access::acts_for_person(&crate::access::current())
        && crate::access::ambient().is_none_or(|ambient| crate::access::acts_for_person(&ambient))
}

pub(crate) fn event_visible_to(caller: &Caller, event: &seyal_protocol::Event) -> bool {
    (event.kind != "run.updated" || run_update_owner(caller)) && visible_to(caller, &event.data)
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
    let run_owner = run_update_owner(caller);
    let run_epoch = run_owner.then(|| {
        rt.run_update_epoch
            .load(std::sync::atomic::Ordering::Acquire)
    });
    if run_owner {
        rt.publish_pending_run_updates();
    }
    let should_gap =
        |oldest, last| GapReason::detect(boot, &rt.st.boot, after, oldest, last).is_some();
    if let Some(epoch) = run_epoch {
        rt.wait_for_event_or_run_update(after, Duration::from_millis(ms), epoch);
    }
    if run_owner {
        rt.publish_pending_run_updates();
    }
    let (events, oldest, last) = if run_owner {
        rt.event_window_if(after, should_gap)
    } else {
        let (events, oldest, last) = rt.event_window(after, Duration::from_millis(ms));
        (Some(events), oldest, last)
    };
    let reason = GapReason::detect(boot, &rt.st.boot, after, oldest, last);
    // A non-person stream also filters `run.updated`, even when it has no target allowlist.
    // Mark it filtered so its cursor accepts the hidden sequence number without a false gap.
    let filtered = caller.restricted() || !run_owner;
    let poll = match reason {
        Some(r) => EventPoll::gap(r, last, &rt.st.boot, filtered),
        None => {
            let visible: Vec<_> = events
                .unwrap_or_default()
                .into_iter()
                .filter(|e| event_visible_to(caller, e))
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn run_updates_are_owner_only_and_coalesced_per_poll_cycle() {
        let rt = Arc::new(Runtime::new());
        rt.queue_run_update("run-a");
        rt.queue_run_update("run-a");
        rt.queue_run_update("run-b");

        let mut restricted = Caller::full();
        restricted.scopes.clear();
        let hidden = poll_as(&rt, &json!({"after":0}), &restricted).unwrap();
        assert!(hidden["events"].as_array().unwrap().is_empty());
        let ambient_hidden = crate::access::with_caller(Some(restricted.clone()), || {
            poll_as(&rt, &json!({"after":0}), &Caller::full()).unwrap()
        });
        assert!(ambient_hidden["events"].as_array().unwrap().is_empty());

        let owner = poll_as(&rt, &json!({"after":0}), &Caller::full()).unwrap();
        let events = owner["events"].as_array().unwrap();
        assert_eq!(events.len(), 2, "{owner}");
        assert!(events.iter().all(|event| event["kind"] == "run.updated"));
        assert_eq!(events[0]["data"], json!({"run_id":"run-a"}));
        assert_eq!(events[1]["data"], json!({"run_id":"run-b"}));

        let denied = poll_as(&rt, &json!({"after":0}), &restricted).unwrap();
        assert!(denied["events"].as_array().unwrap().is_empty());

        rt.queue_run_update("run-call");
        let call = rt.call("events.poll", json!({"after":0})).unwrap();
        assert!(
            call.as_array().unwrap().iter().any(|event| {
                event["kind"] == "run.updated" && event["data"] == json!({"run_id":"run-call"})
            }),
            "{call}"
        );
    }

    #[test]
    fn run_update_wakes_a_waiting_owner_poll() {
        let rt = Arc::new(Runtime::new());
        let observed_epoch = rt
            .run_update_epoch
            .load(std::sync::atomic::Ordering::Acquire);
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let waiting = Arc::clone(&rt);
        let thread_barrier = Arc::clone(&barrier);
        let poll = std::thread::spawn(move || {
            thread_barrier.wait();
            waiting.wait_for_event_or_run_update(0, Duration::from_secs(5), observed_epoch);
            waiting.publish_pending_run_updates();
            waiting.event_window(0, Duration::ZERO).0
        });
        barrier.wait();
        rt.queue_run_update("run-wake");
        let value = poll.join().unwrap();
        assert_eq!(value.len(), 1, "{value:?}");
        assert_eq!(value[0].kind, "run.updated");
        assert_eq!(value[0].data, json!({"run_id":"run-wake"}));
    }

    #[test]
    fn gap_poll_skips_event_copy_but_fresh_after_zero_is_not_a_gap() {
        let rt = Arc::new(Runtime::new());
        let (fresh, oldest, last) = rt.event_window_if(0, |oldest, last| {
            GapReason::detect(None, &rt.st.boot, 0, oldest, last).is_some()
        });
        assert_eq!((oldest, last), (1, 0));
        assert_eq!(fresh, Some(Vec::new()));

        let gap = poll_as(&rt, &json!({"after":1}), &Caller::full()).unwrap();
        assert_eq!(gap["gap"], true, "{gap}");
        assert_eq!(gap["gap_reason"], "ahead", "{gap}");
        let (copied, oldest, last) = rt.event_window_if(1, |oldest, last| {
            GapReason::detect(None, &rt.st.boot, 1, oldest, last).is_some()
        });
        assert_eq!(
            GapReason::detect(None, &rt.st.boot, 1, oldest, last),
            Some(GapReason::Ahead)
        );
        assert!(copied.is_none());
    }

    #[test]
    fn limited_scope_stream_marks_hidden_run_events_filtered_for_cursor() {
        let rt = Arc::new(Runtime::new());
        rt.emit("ordinary.before", json!({}));
        rt.queue_run_update("run-hidden");
        let _ = poll_as(&rt, &json!({"after":1}), &Caller::full()).unwrap();
        rt.emit("ordinary.after", json!({}));

        let limited = Caller {
            scopes: vec!["read".into()],
            ..Caller::full()
        };
        assert!(!limited.restricted());
        let result = poll_as(&rt, &json!({"after":1}), &limited).unwrap();
        assert_eq!(result["filtered"], true);
        assert_eq!(result["events"].as_array().unwrap().len(), 1, "{result}");
        assert_eq!(result["events"][0]["kind"], "ordinary.after");

        let mut cursor = Cursor {
            last: 1,
            boot: Some(rt.st.boot.clone()),
        };
        let applied = cursor.apply(&result);
        assert!(!applied.gap);
        assert_eq!(cursor.last, 3);
    }
}
