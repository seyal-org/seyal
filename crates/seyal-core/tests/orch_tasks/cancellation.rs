use super::*;

#[test]
fn cancel_goes_children_first_and_says_requested_versus_confirmed() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss2"));
    let t = given(&rt, "boss2", tab_with("mid", WORKS_FOREVER), "lead");
    until("delivered", || {
        screen(&rt, "mid").contains("Task t").then_some(())
    });
    let mut leaf = tab_with("leaf", BUSY);
    leaf["parent"] = json!("mid");
    ok(&rt, "agent.start", leaf);
    let r = ok(&rt, "agent.task_cancel", json!({"task": t, "tree": true}));
    let order: Vec<&str> = r["order"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["agent"].as_str())
        .collect();
    assert_eq!(order, ["leaf", "mid"], "children first: {r}");
    // An agent that keeps working through the interrupt is only ever asked: requested, not confirmed,
    // and the task reads cancel_requested, not cancelled.
    assert_eq!(r["order"][1]["requested"], true, "{r}");
    assert_eq!(r["order"][1]["confirmed"], false, "{r}");
    assert_eq!(r["status"], "cancel_requested", "{r}");
}

#[test]
fn an_agent_that_stops_when_asked_confirms_and_the_task_reads_cancelled() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss3"));
    let t = given(&rt, "boss3", tab_with("stopper", STOPS_WHEN_ASKED), "work");
    until("delivered and working", || {
        (screen(&rt, "stopper").contains("esc to interrupt")
            && ok(&rt, "agent.get", json!({"agent": "stopper"}))["state"] == "working")
            .then_some(())
    });
    let r = ok(&rt, "agent.task_cancel", json!({"task": t}));
    assert_eq!(r["order"][0]["requested"], true, "{r}");
    // Confirmed within the call's own window on an idle machine; on a loaded one the stand-in
    // stops a little later and the task driver confirms it. Either way the agent really stopped:
    // the record says confirmed (a driver that gave up after its window records confirmed false).
    let v = until("the task reads cancelled and confirmed", || {
        let v = await_rt(&rt, &t, 100);
        (v["status"] == "cancelled" && v["cancel"]["confirmed"] == true).then_some(v)
    });
    assert_eq!(v["cancel"]["confirmed"], true, "{v}");
}

#[test]
fn a_cancel_and_deadline_leave_an_approval_guarded_pty_untouched() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("approval-lead"));
    for (worker, deadline) in [("guarded-cancel", None), ("guarded-deadline", Some(5))] {
        let t = ok(
            &rt,
            "agent.task",
            json!({"from":"approval-lead", "new":tab_with(worker, STOPS_WHEN_ASKED),
                "task":"work", "deadline_secs":deadline}),
        )["task"]
            .as_str()
            .unwrap()
            .to_owned();
        until("the worker is reading interrupts", || {
            screen(&rt, worker)
                .contains("esc to interrupt")
                .then_some(())
        });
        let view = ok(&rt, "agent.get", json!({"agent":worker}));
        let mut client = Client::connect(&sock).unwrap();
        call(
            &mut client,
            "core.auth",
            json!({"token":token_of(&rt, worker)}),
        );
        call(
            &mut client,
            "pane.report",
            json!({"pane":view["pane"], "state":"blocked",
            "wait":{"kind":"approval"}}),
        );
        let verdict = if deadline.is_some() {
            let task = until("deadline recorded", || {
                let task = await_rt(&rt, &t, 200);
                (task["status"] == "deadline").then_some(task)
            });
            task["cancel"].clone()
        } else {
            let cancel = ok(&rt, "agent.task_cancel", json!({"task":t}));
            assert_eq!(cancel["changed"], false, "{cancel}");
            assert!(!matches!(
                cancel["status"].as_str(),
                Some("cancelled" | "cancel_requested")
            ));
            cancel
        };
        assert_eq!(verdict["order"][0]["code"], "blocked", "{verdict}");
        assert_eq!(verdict["order"][0]["requested"], false, "{verdict}");
        assert_eq!(verdict["order"][0]["confirmed"], false, "{verdict}");
        assert!(verdict["requested_ms"].is_null(), "{verdict}");
        assert!(!screen(&rt, worker).contains("standin-stopped"));
    }
}

#[test]
fn cancelling_a_task_that_was_never_delivered_does_not_interrupt_or_deliver_it() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss4"));
    // The child is busy from the start, so the task stays queued.
    let t = given(&rt, "boss4", tab_with("slow", BUSY), "never sent");
    thread::sleep(Duration::from_millis(600));
    let r = ok(&rt, "agent.task_cancel", json!({"task": t}));
    assert_eq!(r["status"], "cancelled", "{r}");
    assert!(
        r["order"].as_array().unwrap().is_empty(),
        "no interrupt: {r}"
    );
    thread::sleep(Duration::from_millis(800));
    assert!(
        !screen(&rt, "slow").contains("never sent"),
        "{}",
        screen(&rt, "slow")
    );
    let v = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":100}));
    assert_eq!(v["done"][0]["delivery"], "not_sent", "{v}");
    assert_eq!(v["done"][0]["status"], "cancelled");
}

#[test]
fn a_deadline_stops_delivery_of_a_task_still_queued() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss5"));
    let t = ok(
        &rt,
        "agent.task",
        json!({"from":"boss5","new": tab_with("lazy", BUSY), "task": "too late", "deadline_secs": 1}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let v = until("deadline", || {
        let v = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":200}));
        (v["done"][0]["status"] == "deadline").then_some(v)
    });
    assert_eq!(
        v["done"][0]["delivery"], "not_sent",
        "never marked delivered: {v}"
    );
    thread::sleep(Duration::from_millis(700));
    assert!(!screen(&rt, "lazy").contains("too late"));
}

#[test]
fn cancelling_a_finished_task_changes_nothing_and_it_stops_counting() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss6"));
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":1}),
    );
    let t = given(&rt, "boss6", tab_child("fin"), "quick");
    until("delivered", || {
        screen(&rt, "fin").contains("got: Task").then_some(())
    });
    report(&rt, &sock, "fin", &t, "all done");
    let d = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":5000}));
    assert_eq!(d["done"][0]["status"], "done", "{d}");
    idle(&rt, "fin");
    let before = screen(&rt, "fin");
    let r = ok(&rt, "agent.task_cancel", json!({"task": t}));
    assert_eq!(r["changed"], false, "{r}");
    assert_eq!(r["status"], "done");
    assert!(r["order"].as_array().unwrap().is_empty());
    let d = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":100}));
    assert_eq!(
        d["done"][0]["status"], "done",
        "still done, still returned: {d}"
    );
    assert_eq!(screen(&rt, "fin"), before, "the agent was not interrupted");
    // It no longer counts toward the parallel limit (1): a new task is accepted.
    given(&rt, "boss6", tab_child("fin2"), "next");
}

#[test]
fn a_cancel_leaves_other_callers_tasks_on_the_same_agent_alone() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("pa"));
    ok(&rt, "agent.start", tab_child("pb"));
    let mine = given(&rt, "pa", tab_with("shared", WORKS_FOREVER), "first");
    until("first delivered", || {
        screen(&rt, "shared").contains("Task t").then_some(())
    });
    // A second caller gives the same agent a task; it waits (the agent is working).
    let theirs = ok(
        &rt,
        "agent.task",
        json!({"from":"pb","to":"shared","task":"second"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let r = ok(&rt, "agent.task_cancel", json!({"task": mine}));
    let left = r["left_alone"].as_array().unwrap();
    assert!(
        left.iter()
            .any(|l| l["task"] == theirs.as_str() && l["from"] == "pb"),
        "{r}"
    );
    let v = ok(&rt, "agent.await", json!({"tasks":[theirs],"timeout_ms":1}));
    let st = v["pending"][0]["status"].as_str().unwrap_or("?");
    assert!(
        matches!(st, "queued" | "working"),
        "the other caller's task is untouched: {v}"
    );
}

#[test]
fn a_pane_token_cannot_cancel_or_await_a_task_it_did_not_give() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("other"));
    let theirs = given(&rt, "other", tab_child("theirkid"), "theirs");
    let mut c = orchestrator(&rt, &sock);
    for m in ["agent.task_cancel", "agent.await"] {
        let p = if m == "agent.await" {
            json!({"tasks":[theirs],"timeout_ms":50})
        } else {
            json!({"task": theirs})
        };
        let e = c.call(m, p).unwrap_err().to_string();
        assert!(e.starts_with("denied"), "{m}: {e}");
    }
    // `from` cannot be used to speak as someone else.
    let e = c
        .call(
            "agent.await",
            json!({"tasks":[theirs],"from":"other","timeout_ms":50}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("denied"), "{e}");
    assert_ne!(status_of(&rt, &theirs), "cancelled");
}

#[test]
fn a_deadline_on_a_working_agent_reads_deadline_and_says_requested_versus_confirmed() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("bossb"));
    let t = ok(
        &rt,
        "agent.task",
        json!({"from":"bossb","new": tab_with("working", WORKS_FOREVER), "task":"long", "deadline_secs": 2}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("delivered", || {
        screen(&rt, "working").contains("Task t").then_some(())
    });
    let v = until("deadline and the stop recorded", || {
        let v = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":200}));
        (v["done"][0]["status"] == "deadline" && !v["done"][0]["cancel"]["order"].is_null())
            .then_some(v)
    });
    assert_eq!(v["done"][0]["cancel"]["why"], "deadline", "{v}");
    assert_eq!(v["done"][0]["cancel"]["order"][0]["requested"], true, "{v}");
    assert_eq!(
        v["done"][0]["cancel"]["order"][0]["confirmed"], false,
        "{v}"
    );
}

#[test]
fn a_cancel_does_not_interrupt_a_descendant_another_callers_task_runs_on() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("bossc"));
    ok(&rt, "agent.start", tab_child("bossd"));
    let t = given(&rt, "bossc", tab_with("midc", WORKS_FOREVER), "lead");
    until("delivered", || {
        screen(&rt, "midc").contains("Task t").then_some(())
    });
    let mut leaf = tab_with("leafc", BUSY);
    leaf["parent"] = json!("midc");
    ok(&rt, "agent.start", leaf);
    // Someone else has a task on the grandchild.
    let theirs = ok(
        &rt,
        "agent.task",
        json!({"from":"bossd","to":"leafc","task":"theirs"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let r = ok(&rt, "agent.task_cancel", json!({"task": t}));
    let order: Vec<&str> = r["order"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["agent"].as_str())
        .collect();
    assert_eq!(
        order,
        ["midc"],
        "the grandchild with another caller's task was not interrupted: {r}"
    );
    let left = r["left_alone"].as_array().unwrap();
    assert!(
        left.iter().any(|l| l["task"] == theirs.as_str()
            && l["why"].as_str().unwrap().contains("not interrupted")),
        "{r}"
    );
}
