use super::*;

fn run_of(c: &mut Client, task: &str) -> String {
    call(c, "agent.delegation", json!({"task": task}))["run_id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn a_waiting_task_starts_now_and_one_held_by_a_failed_task_stays_startable() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let mut c = orchestrator(&rt, &sock);
    let x = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("sx"), "task": "first"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    // Still waiting for a task that is running: it starts ahead of it.
    let y = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("sy"), "task": "second", "after": [x]}),
    );
    assert_eq!(y["status"], "waiting");
    let y = y["task"].as_str().unwrap().to_string();
    let run = run_of(&mut c, &y);
    let wrong = c
        .call(
            "agent.task_start_now",
            json!({"task": y, "run": "not-this-run"}),
        )
        .unwrap_err();
    assert!(wrong.to_string().contains("target_changed"), "{wrong}");
    let started = call(
        &mut c,
        "agent.task_start_now",
        json!({"task": y, "run": run}),
    );
    assert_eq!(started["status"], "queued", "{started}");
    until("started ahead of its dependency", || {
        screen(&rt, "sy")
            .contains(&format!("got: Task {y}"))
            .then_some(())
    });
    assert!(
        c.call("agent.task_start_now", json!({"task": y, "run": run}))
            .is_err()
    );

    // Held by a task that failed: it turns dependency_failed, and can still be started.
    let a = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("sa"), "task": "a"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let b = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("sb"), "task": "b", "after": [a]}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    call(&mut c, "agent.task_cancel", json!({"task": a}));
    assert_eq!(await_one(&mut c, &b, 8000)["status"], "dependency_failed");
    let held = call(&mut c, "agent.delegation", json!({"task": a}));
    assert_eq!(held["holds"][0]["task"], b.as_str(), "{held}");
    let run = run_of(&mut c, &b);
    call(
        &mut c,
        "agent.task_start_now",
        json!({"task": b, "run": run}),
    );
    until("delivered after its dependency failed", || {
        screen(&rt, "sb")
            .contains(&format!("got: Task {b}"))
            .then_some(())
    });
    assert_ne!(
        call(&mut c, "agent.delegation", json!({"task": b}))["status"],
        "dependency_failed"
    );
}

#[test]
fn a_failed_task_is_given_again_to_the_same_agent() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let mut c = orchestrator(&rt, &sock);
    let t = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("sr"), "task": "flaky job", "deadline_secs": 1}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(await_one(&mut c, &t, 15000)["status"], "deadline");
    let row = call(&mut c, "agent.delegation", json!({"task": t}));
    assert_eq!(row["retry"]["possible"], true, "{row}");
    let run = run_of(&mut c, &t);
    let again = call(&mut c, "agent.task_retry", json!({"task": t, "run": run}));
    let new = again["task"].as_str().unwrap().to_string();
    assert_ne!(new, t);
    assert_eq!(again["to"], "sr");
    until("given again", || {
        screen(&rt, "sr")
            .contains(&format!("got: Task {new}"))
            .then_some(())
    });
}

fn failed_task(c: &mut Client, agent: &str) -> (String, String) {
    let t = call(
        c,
        "agent.task",
        json!({"new": new_child(agent), "task": "flaky job", "deadline_secs": 1}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(await_one(c, &t, 15000)["status"], "deadline");
    let run = run_of(c, &t);
    (t, run)
}

#[test]
fn trying_again_twice_gives_one_new_task_and_the_old_one_says_so() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let mut c = orchestrator(&rt, &sock);
    let (t, run) = failed_task(&mut c, "sq");
    let one = call(&mut c, "agent.task_retry", json!({"task": t, "run": run}));
    let two = call(&mut c, "agent.task_retry", json!({"task": t, "run": run}));
    assert_eq!(one["task"], two["task"], "{one} {two}");
    let old = await_one(&mut c, &t, 1000);
    assert_eq!(old["retried_as"], one["task"], "{old}");
    let row = call(&mut c, "agent.delegation", json!({"task": t}));
    assert_eq!(row["retried_as"], one["task"], "{row}");
}

#[test]
fn a_task_held_by_a_failed_one_waits_for_its_retry() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let mut c = orchestrator(&rt, &sock);
    let (a, run) = failed_task(&mut c, "sh1");
    let b = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("sh2"), "task": "b", "after": [a]}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(await_one(&mut c, &b, 8000)["status"], "dependency_failed");
    let again = call(&mut c, "agent.task_retry", json!({"task": a, "run": run}));
    let new = again["task"].as_str().unwrap().to_string();
    assert_eq!(
        again["from"],
        call(&mut c, "agent.delegation", json!({"task": a}))["parent"]
    );
    let held = call(&mut c, "agent.delegation", json!({"task": b}));
    assert_eq!(held["status"], "waiting", "{held}");
    assert_eq!(held["waits_for"], json!(["sh1"]), "{held}");
    assert_ne!(new, a);
}

#[test]
fn a_replaced_agent_is_not_given_the_task_again() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let mut c = orchestrator(&rt, &sock);
    let (t, run) = failed_task(&mut c, "sp");
    call(
        &mut c,
        "agent.close",
        json!({"agent": "sp", "confirm": true}),
    );
    call(&mut c, "agent.start", new_child("sp"));
    let e = c
        .call("agent.task_retry", json!({"task": t, "run": run}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("agent_replaced"), "{e}");
}

#[test]
fn another_pane_cannot_retry_or_start_a_task_it_did_not_give() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let mut c = orchestrator(&rt, &sock);
    let (t, run) = failed_task(&mut c, "sz");
    let mut other = orchestrator(&rt, &sock);
    for m in ["agent.task_retry", "agent.task_start_now"] {
        let e = other
            .call(m, json!({"task": t, "run": run}))
            .unwrap_err()
            .to_string();
        assert!(e.starts_with("denied"), "{m}: {e}");
    }
}

#[test]
fn an_agent_says_when_its_state_began_on_the_wall_clock() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("wc"));
    let got = ok(&rt, "agent.get", json!({"agent": "wc"}));
    let at = got["state_since_ms"].as_u64().unwrap_or(0);
    assert!(at > 1_600_000_000_000, "{got}");
}
