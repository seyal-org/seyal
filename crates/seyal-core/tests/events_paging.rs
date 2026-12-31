//! A target-restricted consumer paging through `events.poll` receives every event it may see,
//! exactly once, however the batch is bounded.

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::{access::Caller, events::poll, runtime::Runtime};
use seyal_protocol::Cursor;

fn pane_caller() -> Caller {
    let mut c = Caller::full();
    c.panes = Some(vec!["p-mine".into()]);
    c
}

/// Emits mixed events: every third one is visible; the last few are hidden.
fn emit_mixed(rt: &Arc<Runtime>, n: u64, pad: usize) -> Vec<u64> {
    let mut visible = vec![];
    for i in 0..n {
        let mine = i % 3 != 2 && i + 4 < n;
        let pane = if mine { "p-mine" } else { "p-other" };
        rt.emit(
            "test.tick",
            json!({"pane": pane, "i": i, "pad": "x".repeat(pad)}),
        );
        if mine {
            visible.push(i);
        }
    }
    visible
}

/// Polls until a poll brings nothing and the position is at the service's end.
fn drain(rt: &Arc<Runtime>, caller: &Caller, limit: Option<u64>) -> (Vec<u64>, u64) {
    let mut cur = Cursor::default();
    let mut seen = vec![];
    for _ in 0..1000 {
        let mut p = json!({"after": cur.last});
        if let Some(l) = limit {
            p["limit"] = json!(l);
        }
        let v = poll::poll_as(rt, &p, caller).unwrap();
        let a = cur.apply(&v);
        assert!(a.error.is_none() && !a.gap, "{:?} {v}", a.error);
        seen.extend(a.fresh.iter().filter_map(|e| e.data["i"].as_u64()));
        if a.fresh.is_empty() && cur.last == v["last_seq"].as_u64().unwrap() {
            return (seen, cur.last);
        }
    }
    panic!("paging did not terminate at {}", cur.last);
}

#[test]
fn a_restricted_consumer_receives_every_visible_event_with_a_limit_of_one() {
    let rt = Runtime::new();
    let visible = emit_mixed(&rt, 40, 0);
    let (seen, last) = drain(&rt, &pane_caller(), Some(1));
    assert_eq!(seen, visible);
    assert_eq!(last, rt.last_seq(), "ends past the trailing hidden events");
}

#[test]
fn a_restricted_consumer_receives_every_visible_event_under_the_byte_budget() {
    let rt = Runtime::new();
    // About 40 KB each, so one batch holds only a few.
    let visible = emit_mixed(&rt, 40, 40_000);
    let (seen, last) = drain(&rt, &pane_caller(), None);
    assert_eq!(seen, visible);
    assert_eq!(last, rt.last_seq());
}

#[test]
fn a_full_consumer_wire_answer_carries_no_resume_position() {
    let rt = Runtime::new();
    rt.emit("test.tick", json!({"pane": "p-mine"}));
    let v: Value = poll::poll_as(&rt, &json!({"after": 0}), &Caller::full()).unwrap();
    assert!(v.get("resume_after").is_none(), "{v}");
}
