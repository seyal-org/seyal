use super::*;

#[test]
fn a_persons_yes_lets_the_identical_retry_through_once() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    let mut c = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.task",
        json!({"new": new_child("one"), "task": "a"}),
    );
    let second = json!({"new": new_child("two"), "task": "b", "access":"read"});
    let e = c
        .call("agent.task", second.clone())
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("approval_required"), "{e}");
    let req = e
        .split("request ")
        .nth(1)
        .and_then(|x| x.split([' ', ',', ';', ')']).next())
        .unwrap()
        .to_string();
    ok(&rt, "request.answer", json!({"id": req, "approve": true}));
    let r = call(&mut c, "agent.task", second.clone());
    assert_eq!(r["to"], "two");
    // The yes is spent: a third identical-limit call asks again.
    let e = c
        .call(
            "agent.task",
            json!({"new": new_child("three"), "task": "c", "access":"read"}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("approval_required"), "{e}");
}

#[test]
fn a_failed_task_start_gives_back_the_place_and_the_yes() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    let mut c = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.task",
        json!({"new": new_child("keep"), "task": "a"}),
    );
    // A start that cannot run (a name already taken) fails before anything is created: the place
    // it reserved is not left behind.
    let dup = json!({"new": new_child("keep"), "task": "again"});
    assert!(c.call("agent.task", dup).is_err());
    let list = ok(&rt, "agent.list", json!({}));
    assert_eq!(
        list.as_array()
            .unwrap()
            .iter()
            .filter(|a| a["agent"] == "keep")
            .count(),
        1
    );
}

#[test]
fn a_start_that_fails_after_the_reservation_gives_back_the_place_and_the_yes() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss9"));
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":1}),
    );
    given(
        &rt,
        "boss9",
        tab_with("holder", BUSY),
        "occupies the only place",
    );
    // Over the limit: asks. The retry spends the yes, and the start fails on a name that is taken.
    let dup = json!({"from":"boss9","new": tab_with("holder", BUSY), "task":"x", "access":"read"});
    let e = rt.call("agent.task", dup.clone()).unwrap_err();
    assert_eq!(e.code, "approval_required", "{}", e.message);
    ok(
        &rt,
        "request.answer",
        json!({"id": request_in(&e.message), "approve": true}),
    );
    let seen = requests(&rt);
    for _ in 0..2 {
        let e = rt.call("agent.task", dup.clone()).unwrap_err();
        assert_eq!(
            e.code, "conflict",
            "the start failed, not the limit again: {}",
            e.message
        );
    }
    assert_eq!(
        requests(&rt),
        seen,
        "the yes came back each time: nobody was asked again"
    );
}

#[test]
fn a_yes_is_not_given_back_once_a_program_ran() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("bossa"));
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":1}),
    );
    given(
        &rt,
        "bossa",
        tab_with("holder2", BUSY),
        "occupies the only place",
    );
    // The program starts, then the call fails (a file that is not there cannot be packed).
    let call = json!({"from":"bossa","new": tab_with("runner", BUSY), "task":"x",
        "share": true, "context": {"files": ["/nonexistent/seyal-orch-file"]}});
    let e = rt.call("agent.task", call.clone()).unwrap_err();
    assert_eq!(e.code, "approval_required");
    ok(
        &rt,
        "request.answer",
        json!({"id": request_in(&e.message), "approve": true}),
    );
    let e = rt.call("agent.task", call.clone()).unwrap_err();
    assert_ne!(
        e.code, "approval_required",
        "the retry ran and failed later: {}",
        e.message
    );
    let e = rt.call("agent.task", call).unwrap_err();
    assert_eq!(
        e.code, "approval_required",
        "the program ran, so the yes was spent and cannot start it again: {}",
        e.message
    );
}

#[test]
fn a_pane_over_both_limits_is_asked_once_and_the_retry_goes_through() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":1}),
    );
    let mut c = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.task",
        json!({"new": new_child("l1"), "task": "a"}),
    );
    let second = json!({"new": new_child("l2"), "task": "b", "access":"read"});
    let e = c
        .call("agent.task", second.clone())
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("approval_required"), "{e}");
    ok(
        &rt,
        "request.answer",
        json!({"id": request_in(&e), "approve": true}),
    );
    let r = call(&mut c, "agent.task", second);
    assert_eq!(r["to"], "l2", "one yes covers the whole call: {r}");
}

#[test]
fn a_yes_the_pane_gate_spent_comes_back_when_the_call_fails_before_anything_ran() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    let mut c = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.task",
        json!({"new": new_child("g1"), "task": "a"}),
    );
    // Over the pane limit: asked. The name is taken, so the call fails before a program starts.
    let dup = json!({"new": new_child("g1"), "task": "b"});
    let e = c.call("agent.task", dup.clone()).unwrap_err().to_string();
    assert!(e.starts_with("approval_required"), "{e}");
    assert!(
        e.contains("max_parallel_turns"),
        "the request names every limit it lifts: {e}"
    );
    ok(
        &rt,
        "request.answer",
        json!({"id": request_in(&e), "approve": true}),
    );
    let seen = requests(&rt);
    for _ in 0..2 {
        let e = c.call("agent.task", dup.clone()).unwrap_err().to_string();
        assert!(
            !e.starts_with("approval_required"),
            "the yes came back: {e}"
        );
    }
    assert_eq!(requests(&rt), seen, "nobody was asked again");
}

#[test]
fn a_yes_spent_at_the_pane_gate_comes_back_on_every_early_failure() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    let mut c = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.task",
        json!({"new": new_child("e1"), "task": "a"}),
    );
    let variants = [
        (
            "verify is a command this pane token may not run",
            "agent.task",
            json!({"new": new_child("e4"), "task": "b", "verify": {"command": "true"}}),
            "job.start",
        ),
        (
            "the name is taken (refused inside agent.start)",
            "agent.start",
            new_child("e1"),
            "e1",
        ),
    ];
    for (what, method, params, mentions) in variants {
        let e = c.call(method, params.clone()).unwrap_err().to_string();
        assert!(
            e.starts_with("approval_required"),
            "{what}: asked first: {e}"
        );
        ok(
            &rt,
            "request.answer",
            json!({"id": request_in(&e), "approve": true}),
        );
        let seen = requests(&rt);
        for _ in 0..2 {
            let e = c.call(method, params.clone()).unwrap_err().to_string();
            assert!(
                !e.starts_with("approval_required"),
                "{what}: the yes came back, nobody is asked again: {e}"
            );
            assert!(
                e.starts_with("denied") || e.starts_with("conflict"),
                "{what}: the intended refusal: {e}"
            );
            assert!(e.contains(mentions), "{what}: names {mentions}: {e}");
        }
        assert_eq!(requests(&rt), seen, "{what}: no new request");
    }
}
