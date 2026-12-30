//! A prompt wait and the reply thread accept only reports stamped for the submitted turn.
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn submission(r: &Arc<Runtime>, agent: &str, previous: &Value) -> Value {
    let mut current = Value::Null;
    until("the new prompt submission", || {
        current = ok(r, "agent.get", json!({"agent": agent}))["submission"].clone();
        !current.is_null() && current != *previous
    });
    current
}

fn report(r: &Arc<Runtime>, state: &str, stamp: &Value, reply: Option<&str>) {
    let seq = match (stamp.is_null(), state) {
        (true, _) => 0,
        (false, "working") => 12,
        (false, _) => 13,
    };
    let mut args = json!({"agent": "late", "state": state, "reply": reply, "seq": seq});
    if !stamp.is_null() {
        args["submission"] = stamp.clone();
    }
    common::report_ok(r, args);
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("timed out waiting for {what}");
}

/// The screen shows work the whole time, as an agent in the middle of a turn does.
const WORKING: &str = "echo 'esc to interrupt'; while :; do sleep 1; done";

#[test]
fn a_malformed_report_cannot_start_a_new_generation_or_consume_its_sequence() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({
            "name": "late", "kind": "generic", "argv": ["/bin/sh", "-c", WORKING],
        }),
    );
    let stamp =
        ok(&r, "agent.prompt", json!({"agent":"late", "text":"work"}))["submission"].clone();
    report(&r, "idle", &stamp, None);
    for (field, value) in [
        ("submission", Value::Null),
        ("submission", json!({"generation": stamp["generation"]})),
        ("wait", Value::Null),
        ("wait", json!({"kind":"approval"})),
    ] {
        let mut params = json!({"agent":"late", "state":"working", "seq":14});
        params[field] = value;
        let error = common::report_as(&r, params).unwrap_err();
        assert_eq!(error.code, "invalid_params");
        assert_eq!(
            ok(&r, "agent.get", json!({"agent":"late"}))["submission"],
            stamp
        );
    }
    assert_eq!(
        common::report_ok(
            &r,
            json!({
                "agent":"late", "state":"idle", "seq":14, "submission":stamp,
            })
        )["applied"],
        true
    );
}

#[test]
fn pane_report_rejects_malformed_fields_before_registering_an_agent() {
    let r = Runtime::new();
    let workspace = ok(&r, "workspace.create", json!({"name":"report-test"}));
    let tab = ok(
        &r,
        "tab.create",
        json!({
            "workspace":workspace["workspace"], "argv":["/bin/sh", "-c", WORKING],
        }),
    );
    let args = json!({"pane":tab["pane"], "state":"working"});
    let agents = || ok(&r, "agent.list", json!({})).as_array().unwrap().len();
    let before = agents();
    for (field, value) in [
        ("submission", Value::Null),
        ("wait", json!({"kind":"approval"})),
        ("reply", json!("working replies are invalid")),
    ] {
        let mut invalid = args.clone();
        invalid[field] = value;
        assert_eq!(
            r.call("pane.report", invalid).unwrap_err().code,
            "invalid_params"
        );
        assert_eq!(agents(), before);
    }
    let mut foreign = args.clone();
    foreign["submission"] = json!({"session":"elsewhere","generation":1});
    assert_eq!(ok(&r, "pane.report", foreign)["reason"], "stale submission");
    assert_eq!(agents(), before);
    assert_eq!(ok(&r, "pane.report", args)["applied"], true);
    assert_eq!(agents(), before + 1);
}

#[test]
fn a_late_stop_from_the_previous_turn_does_not_complete_the_new_one() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "late", "kind": "generic", "argv": ["/bin/sh", "-c", WORKING]}),
    );
    let previous = ok(
        &r,
        "agent.prompt",
        json!({"agent": "late", "text": "first task"}),
    )["submission"]
        .clone();
    let waiter = {
        let r = r.clone();
        thread::spawn(move || {
            ok(
                &r,
                "agent.prompt",
                json!({"agent": "late", "text": "next task", "wait": true, "timeout_ms": 40_000}),
            )
        })
    };
    let current = submission(&r, "late", &previous);
    assert!(current["generation"].as_u64() > previous["generation"].as_u64());
    report(&r, "done", &previous, Some("old done"));
    thread::sleep(Duration::from_millis(250));
    assert!(
        !waiter.is_finished(),
        "a stale done started and ended the turn"
    );
    report(&r, "working", &current, None);
    thread::sleep(Duration::from_millis(250));
    report(&r, "idle", &previous, Some("old idle"));
    report(&r, "idle", &Value::Null, Some("unattributed idle"));
    thread::sleep(Duration::from_millis(250));
    assert!(!waiter.is_finished(), "a stale idle ended the new turn");
    report(&r, "idle", &current, Some("current reply"));
    until("the wait to end", || waiter.is_finished());
    let done = waiter.join().unwrap();
    assert_eq!(done["outcome"], "settled_after_activity", "{done}");
    assert_eq!(done["reply"]["text"], "current reply", "{done}");
    let thread = ok(&r, "thread.get", json!({"agent": "late"}));
    let entries = thread["entries"].as_array().unwrap();
    let messages: Vec<_> = entries
        .iter()
        .map(|entry| {
            (
                entry["role"].as_str().unwrap(),
                entry["text"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        messages,
        [
            ("prompt", "first task"),
            ("prompt", "next task"),
            ("reply", "current reply")
        ],
        "{thread}"
    );
}

#[test]
fn a_replaced_wait_keeps_its_already_submitted_prompt_in_the_thread() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "late", "kind": "generic", "argv": ["/bin/sh", "-c", WORKING]}),
    );
    let waiter = {
        let r = r.clone();
        thread::spawn(move || {
            r.call(
                "agent.prompt",
                json!({"agent": "late", "text": "first task", "wait": true, "timeout_ms": 40_000}),
            )
        })
    };
    let first = submission(&r, "late", &Value::Null);
    let second = ok(
        &r,
        "agent.prompt",
        json!({"agent": "late", "text": "next task"}),
    );
    assert_ne!(second["submission"], first);
    until("the replaced wait to end", || waiter.is_finished());
    assert_eq!(waiter.join().unwrap().unwrap_err().code, "turn_replaced");

    let thread = ok(&r, "thread.get", json!({"agent": "late", "role": "prompt"}));
    let prompts: Vec<_> = thread["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["text"].as_str().unwrap())
        .collect();
    assert_eq!(prompts, ["first task", "next task"], "{thread}");
}

#[test]
fn a_reported_reply_is_masked_bounded_kept_and_returned_by_the_wait() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name": "rep", "kind": "generic", "argv": ["/bin/sh", "-c", WORKING]}),
    );
    let waiter = {
        let r = r.clone();
        thread::spawn(move || {
            ok(
                &r,
                "agent.prompt",
                json!({"agent": "rep", "text": "go", "wait": true, "timeout_ms": 40_000}),
            )
        })
    };
    let stamp = submission(&r, "rep", &Value::Null);
    // A reply belongs to a finished turn: it is refused with working.
    let e = common::report_as(
        &r,
        json!({"agent": "rep", "state": "working", "reply": "early"}),
    )
    .expect_err("a reply with working");
    assert_eq!(e.code, "invalid_params");
    let secret = "api_key=sk-abcdefghijklmnopqrstuvwxyz0123456789";
    let long = format!("done: {secret} {}", "x".repeat(20_000));
    common::report_ok(
        &r,
        json!({"agent": "rep", "state": "idle", "reply": long, "submission": stamp, "seq": 1}),
    );
    until("the wait to end", || waiter.is_finished());
    let done = waiter.join().unwrap();
    assert_eq!(done["outcome"], "settled_after_activity", "{done}");
    let text = done["reply"]["text"].as_str().expect("a reply");
    assert_eq!(done["reply"]["source"], "reported");
    assert!(text.len() <= 8192, "bounded: {}", text.len());
    assert!(text.starts_with("done: "), "{text}");
    assert!(!text.contains("abcdefghijklmnopqrstuvwxyz0123"), "masked");
    // The reply is also a reported entry of the agent's thread.
    let thread_view = ok(&r, "thread.get", json!({"agent": "rep", "role": "reply"}));
    let last = thread_view["entries"]
        .as_array()
        .and_then(|e| e.last())
        .cloned()
        .unwrap_or_else(|| panic!("no reply entries: {thread_view}"));
    assert_eq!(last["source"], "reported", "{last}");
}

#[test]
fn an_earlier_done_report_cannot_start_a_later_turn() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({
            "name": "late", "kind": "generic", "argv": ["/bin/sh", "-c", "sleep 60"],
        }),
    );
    let earlier = ok(
        &r,
        "agent.prompt",
        json!({"agent": "late", "text": "first"}),
    )["submission"]
        .clone();
    let waiter = {
        let r = r.clone();
        thread::spawn(move || {
            ok(
                &r,
                "agent.prompt",
                json!({
                    "agent": "late", "text": "second", "wait": true, "timeout_ms": 1500,
                }),
            )
        })
    };
    submission(&r, "late", &earlier);
    report(&r, "done", &earlier, Some("earlier reply"));
    let outcome = waiter.join().unwrap();
    assert_eq!(
        outcome["outcome"], "uncertain_no_activity_seen",
        "{outcome}"
    );
    assert_eq!(outcome["started"], false, "{outcome}");
    assert!(outcome.get("reply").is_none(), "{outcome}");
}

#[test]
fn correlated_completion_reaches_event_reader_once_without_sampling() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name":"late","kind":"generic","argv":["/bin/sh","-c",WORKING]}),
    );
    let stamp = ok(&r, "agent.prompt", json!({"agent":"late","text":"go"}))["submission"].clone();
    let after = r.last_seq();
    let completed = || {
        ok(&r, "events.poll", json!({"after": after}))
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| {
                event["kind"] == "agent.state" && event["data"]["turn_finished"] == true
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    let replies = || ok(&r, "thread.get", json!({"agent": "late", "role": "reply"}));
    report(&r, "working", &stamp, None);
    let send = |p| common::report_ok(&r, p);
    let mut idle =
        json!({"agent":"late","state":"idle","submission":stamp,"reply":"current reply"});
    let stale = json!({"applied":false,"reason":"stale seq"});
    assert_eq!(send(idle.clone()), stale);
    assert_eq!(
        send(json!({"agent":"late","state":"working","submission":stamp})),
        json!({"applied":true})
    );
    for seq in [0, 12] {
        idle["seq"] = json!(seq);
        assert_eq!(send(idle.clone()), stale);
    }
    assert!(completed().is_empty());
    assert_eq!(replies()["entries"], json!([]));

    idle["seq"] = json!(13);
    assert_eq!(send(idle.clone()), json!({"applied":true}));
    assert_eq!(send(idle), stale);
    let events = completed();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["data"]["submission"], stamp);
    let thread = replies();
    assert_eq!(thread["entries"].as_array().unwrap().len(), 1, "{thread}");
    assert_eq!(thread["entries"][0]["text"], "current reply");
}

#[test]
fn a_replacement_occupant_rejects_the_previous_sessions_stamp() {
    let r = Runtime::new();
    let start = || {
        ok(
            &r,
            "agent.start",
            json!({
                "name":"late","kind":"generic","argv":["/bin/sh","-c","sleep 60"]
            }),
        )
    };
    start();
    let stamp = ok(&r, "agent.prompt", json!({"agent":"late","text":"go"}))["submission"].clone();
    ok(&r, "agent.close", json!({"agent":"late"}));
    start();
    let get = || ok(&r, "agent.get", json!({"agent":"late"}));
    let before = get();
    assert_ne!(before["session"], stamp["session"]);
    assert!(before["submission"].is_null());
    let after = r.last_seq();
    assert_eq!(
        common::report_ok(
            &r,
            json!({
                "agent":"late","state":"done","submission":stamp,"seq":12,
                "provider_session":"old-provider","message":"old state","reply":"old reply"
            })
        ),
        json!({"applied":false,"reason":"stale submission"})
    );
    let current = get();
    for key in [
        "state",
        "source",
        "lifecycle_state",
        "submission",
        "provider_session",
        "reported_message",
    ] {
        assert_eq!(current[key], before[key], "{key}");
    }
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents":["late"],"until":["done"],"timeout_ms":100}),
    );
    assert_eq!(wait["timed_out"], true, "{wait}");
    assert_ne!(wait["agents"][0]["state"], "done", "{wait}");
    assert_eq!(
        common::report_ok(&r, json!({"agent":"late","state":"working"})),
        json!({"applied":true})
    );
    assert_eq!(get()["lifecycle_state"], "working");
    assert!(get()["submission"].is_null());
    let events = ok(&r, "events.poll", json!({"after":after}));
    assert!(
        events
            .as_array()
            .unwrap()
            .iter()
            .all(|event| event["data"]["turn_finished"] != true)
    );
}

#[test]
fn newer_unstamped_work_revokes_idle_readiness_until_correlated_idle() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name":"late","kind":"generic","argv":["/bin/sh","-c",WORKING]}),
    );
    let stamp = ok(&r, "agent.prompt", json!({"agent":"late","text":"go"}))["submission"].clone();
    let lifecycle = || ok(&r, "agent.get", json!({"agent":"late"}))["lifecycle_state"].clone();
    report(&r, "idle", &stamp, None);
    assert_eq!(lifecycle(), "idle");
    report(&r, "working", &Value::Null, None);
    let current = submission(&r, "late", &stamp);
    report(&r, "idle", &stamp, None);
    report(
        &r,
        "done",
        &Value::Null,
        Some("uncorrelated hints cannot publish this reply"),
    );
    let live = ok(&r, "agent.get", json!({"agent":"late"}));
    assert_eq!(live["lifecycle_state"], "working", "{live}");
    assert_eq!(
        live["submission_settled"], false,
        "uncorrelated terminal hint: {live}"
    );
    assert_eq!(
        ok(&r, "thread.get", json!({"agent":"late", "role":"reply"}))["entries"],
        json!([]),
        "an uncorrelated terminal hint has no reply authority"
    );
    ok(
        &r,
        "agent.mail_policy",
        json!({"agent":"late","wake":"idle"}),
    );
    let wake = || ok(&r, "agent.mail_send", json!({"to":"late","body":"check"}))["wake"].clone();
    assert_eq!(wake()["reason"], "busy");
    report(&r, "idle", &current, None);
    assert_eq!(lifecycle(), "idle");
    assert_eq!(
        ok(&r, "agent.get", json!({"agent":"late"}))["submission_settled"],
        true
    );
    assert_eq!(wake()["woken"], true);
}

#[test]
fn children_stay_unsettled_until_all_live_children_report_correlated_terminal_states() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name":"parent","kind":"generic","argv":["/bin/sh","-c",WORKING]}),
    );
    for name in ["late", "other"] {
        ok(
            &r,
            "agent.start",
            json!({"name":name,"parent":"parent","kind":"generic","argv":["/bin/sh","-c",WORKING]}),
        );
    }
    let stamp = ok(&r, "agent.prompt", json!({"agent":"late","text":"go"}))["submission"].clone();
    let other = ok(&r, "agent.prompt", json!({"agent":"other","text":"go"}))["submission"].clone();
    let after = r.last_seq();
    let children = || ok(&r, "agent.children", json!({"agent":"parent"}));
    let events = || {
        let events = ok(&r, "events.poll", json!({"after":after}));
        events
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "agent.children_settled")
            .count()
    };
    report(&r, "working", &stamp, None);
    report(&r, "done", &Value::Null, None);
    common::report_ok(
        &r,
        json!({"agent":"other","state":"idle","submission":other,"seq":1}),
    );
    assert_eq!(children()["all_children_settled"], false);
    assert_eq!(events(), 0);
    report(&r, "idle", &stamp, None);
    assert_eq!(children()["all_children_settled"], true);
    assert_eq!(events(), 1);
}

#[test]
fn a_correlated_idle_completes_only_after_the_screen_approval_resolves() {
    let r = Runtime::new();
    ok(
        &r,
        "agent.start",
        json!({"name":"late","kind":"generic","argv":["/bin/sh","-c",
            "read task; echo 'do you want to allow this'; read answer; printf '\\033[2J\\033[H> '; sleep 60"]}),
    );
    let stamp = ok(&r, "agent.prompt", json!({"agent":"late","text":"go"}))["submission"].clone();
    let get = || ok(&r, "agent.get", json!({"agent":"late"}));
    until("the approval prompt", || {
        get()["lifecycle_state"] == "blocked"
    });
    let after = r.last_seq();
    let finished = || {
        ok(&r, "events.poll", json!({"after":after}))
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "agent.state" && e["data"]["turn_finished"] == true)
            .count()
    };
    report(&r, "idle", &stamp, None);
    assert_eq!(finished(), 0);
    ok(
        &r,
        "session.type_text",
        json!({"session":stamp["session"], "text":"yes\n"}),
    );
    let wait = ok(
        &r,
        "agent.wait",
        json!({"agents":["late"], "until":["idle"], "timeout_ms":5000}),
    );
    assert_eq!(wait["satisfied"], true, "{wait}");
    assert_eq!(finished(), 1);
    get();
    assert_eq!(finished(), 1);
}

// ---------------------------------------------------------------- AGT-014

#[test]
fn in_band_osc_status_needs_the_token_and_sequence() {
    let r = Runtime::new();
    let script = "printf '\\033]7501;{\"token\":\"wrong\",\"seq\":1,\"state\":\"blocked\"}\\007'; \
         echo FORGED; sleep 1; \
         printf '\\033]7501;{\"token\":\"%s\",\"seq\":5,\"state\":\"working\",\"submission\":null}\\007' \"$SEYAL_AGENT_TOKEN\"; \
         printf '\\033]7501;{\"token\":\"%s\",\"seq\":5,\"state\":\"working\",\"wait\":\"input\"}\\007' \"$SEYAL_AGENT_TOKEN\"; \
         printf '\\033]7501;{\"token\":\"%s\",\"seq\":5,\"state\":\"working\",\"message\":\"x\"}\\007' \"$SEYAL_AGENT_TOKEN\"; \
         echo SENT; sleep 1; \
         printf '\\033]7501;{\"token\":\"%s\",\"seq\":4,\"state\":\"idle\"}\\007' \"$SEYAL_AGENT_TOKEN\"; echo OLD; sleep 60";
    ok(
        &r,
        "agent.start",
        json!({
            "name":"osc", "kind":"shell", "argv":["/bin/sh", "-c", script],
        }),
    );
    let get = || ok(&r, "agent.get", json!({"agent":"osc"}));
    let wait_text = |needle: &str| {
        until(needle, || {
            ok(&r, "agent.read", json!({"agent":"osc"}))["text"]
                .as_str()
                .is_some_and(|text| text.contains(needle))
        })
    };
    wait_text("FORGED");
    assert_ne!(get()["state"], "blocked");
    wait_text("SENT");
    until("osc report applied", || {
        let v = get();
        v["source"] == "reported" && v["state"] == "working" && v["reported_message"] == "x"
    });
    wait_text("OLD");
    // the stale seq is dropped: still working
    let d = ok(&r, "agent.describe", json!({"agent": "osc"}));
    assert_eq!(d["reports_rejected"], 4, "{d}");
    assert_eq!(get()["state"], "working");
}
