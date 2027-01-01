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
