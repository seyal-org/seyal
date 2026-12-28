use super::*;
use crate::access::{Caller, with_caller};

fn grant() -> Caller {
    Caller {
        token: Some("tok".into()),
        ..Caller::full()
    }
}

/// An agent in a live session, optionally reported blocked with the given wait kind.
fn agent(rt: &Arc<Runtime>, wait: Option<&str>) -> String {
    rt.call(
        "agent.start",
        json!({"name":"gate","kind":"generic","argv":["/bin/sh","-c","sleep 60"]}),
    )
    .unwrap();
    let sent = rt
        .call("agent.prompt", json!({"agent":"gate","text":"work"}))
        .unwrap();
    if let Some(kind) = wait {
        rt.call(
            "agent.report",
            json!({"agent":"gate","state":"blocked","submission":sent["submission"],"seq":1,
                   "wait":{"kind":kind}}),
        )
        .unwrap();
    }
    rt.x_session("gate").unwrap()
}

fn input_calls(sid: &str) -> Vec<(&'static str, Value)> {
    vec![
        ("session.send_text", json!({"session":sid,"text":"y"})),
        ("session.type_text", json!({"session":sid,"text":"y"})),
        (
            "session.insert_path",
            json!({"session":sid,"path":"/tmp/x"}),
        ),
        ("session.paste", json!({"session":sid,"text":"y"})),
        ("session.send_key", json!({"session":sid,"key":"Enter"})),
        (
            "session.mouse",
            json!({"session":sid,"event":{"kind":"press","x":1,"y":1,"button":"left"}}),
        ),
        // With alternate scroll on the alternate screen a wheel turn becomes arrow keys.
        ("session.wheel", json!({"session":sid,"lines":-1})),
        ("session.run", json!({"session":sid,"command":"true"})),
        (
            "tape.run",
            json!({"session":sid,"text":"Type \"y\"","confirm":true}),
        ),
        ("agent.keys", json!({"agent":"gate","keys":["y"]})),
    ]
}

#[test]
fn a_managed_caller_cannot_type_into_an_approval_prompt() {
    let rt = Runtime::new();
    let sid = agent(&rt, Some("approval"));
    for (method, p) in input_calls(&sid) {
        let e = with_caller(Some(grant()), || rt.call(method, p)).unwrap_err();
        assert_eq!(e.code, "blocked", "{method}: {e:?}");
    }
}

#[test]
fn a_narrowed_caller_without_a_token_is_held_to_it_too() {
    let rt = Runtime::new();
    let sid = agent(&rt, Some("approval"));
    let narrowed = Caller {
        sessions: Some(vec![sid.clone()]),
        ..Caller::full()
    };
    let e = with_caller(Some(narrowed), || {
        rt.call("session.send_text", json!({"session":sid,"text":"y"}))
    })
    .unwrap_err();
    assert_eq!(e.code, "blocked");
}

#[test]
fn a_person_may_always_type() {
    let rt = Runtime::new();
    let sid = agent(&rt, Some("approval"));
    for caller in [None, Some(Caller::embedded()), Some(Caller::full())] {
        for (method, p) in input_calls(&sid) {
            let r = with_caller(caller.clone(), || rt.call(method, p));
            if let Err(e) = r {
                assert_ne!(e.code, "blocked", "{method}");
            }
        }
    }
}

#[test]
fn a_managed_caller_may_type_when_nothing_awaits_approval() {
    let rt = Runtime::new();
    let sid = agent(&rt, None);
    for (method, p) in input_calls(&sid) {
        let r = with_caller(Some(grant()), || rt.call(method, p));
        if let Err(e) = r {
            assert_ne!(e.code, "blocked", "{method}");
        }
    }
}

#[test]
fn a_question_is_not_an_approval() {
    let rt = Runtime::new();
    let sid = agent(&rt, Some("input"));
    with_caller(Some(grant()), || {
        rt.call("session.send_text", json!({"session":sid,"text":"y"}))
    })
    .unwrap();
}

#[test]
fn a_nonempty_placeholder_does_not_clear_known_unsent_text() {
    use crate::agents::manifest::Draft;

    assert!(blocked_input::screen_draft_present(
        Draft::Absent,
        "Try \"create a file\"",
        true
    ));
    assert!(!blocked_input::screen_draft_present(
        Draft::Absent,
        "",
        true
    ));
    assert!(!blocked_input::screen_draft_present(
        Draft::Absent,
        "Try \"create a file\"",
        false
    ));
}
