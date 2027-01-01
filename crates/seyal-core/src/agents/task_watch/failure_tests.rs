use std::time::Duration;

use super::*;

fn seed_submitted(rt: &Arc<Runtime>, command: &str) -> (String, crate::agent::Submission, String) {
    let start = rt
        .call(
            "agent.start",
            json!({"name":"worker", "kind":"generic", "argv":["/bin/sh","-c",command]}),
        )
        .unwrap();
    let token = rt.x_inner(|inner| inner.per["worker"].token.clone());
    let session = start["session"].as_str().unwrap().to_owned();
    let submitted = rt
        .call("agent.prompt", json!({"agent":"worker", "text":"work"}))
        .unwrap();
    let submission: crate::agent::Submission =
        serde_json::from_value(submitted["submission"].clone()).unwrap();
    assert_ne!(submission.generation, 0);
    let run_id = rt.agents.locked().get("worker").unwrap().run.id.clone();
    rt.x_team(|team| {
        team.next_task = 1;
        team.tasks.insert(
            "t1".into(),
            super::super::team::Task {
                parent: "client".into(),
                child: "worker".into(),
                parent_session: String::new(),
                child_session: session.clone(),
                depth: 1,
                status: "running".into(),
                result: None,
                created_ms: now_ms(),
                summary: "test".into(),
                delivery: "delivered".into(),
                kind: "task",
                ext: Some(Box::new(TaskExt {
                    run_id: Some(run_id),
                    submission: Some(submission.generation),
                    ..Default::default()
                })),
            },
        );
    });
    (session, submission, token)
}

fn report(rt: &Arc<Runtime>, submission: &crate::agent::Submission, state: &str, seq: u64) {
    rt.call(
        "agent.report",
        json!({"agent":"worker", "state":state, "seq":seq, "submission":submission}),
    )
    .unwrap();
}

fn result(rt: &Arc<Runtime>, token: &str) -> Value {
    rt.call(
        "agent.result",
        json!({"task":"t1","result":"worker reply","token":token}),
    )
    .unwrap()
}

#[test]
fn failure_grace_keeps_dependency_waiting_and_shows_failed_until_it_expires() {
    let rt = Runtime::new();
    let (session, submission, _) = seed_submitted(&rt, "while :; do sleep 1; done");
    let dependent = rt
        .call("agent.task", json!({
            "new":{"name":"next-worker","kind":"generic","argv":["/bin/sh","-c","while :; do sleep 1; done"],"placement":"tab"},
            "task":"follow-up", "after":["t1"], "access":"read"
        }))
        .unwrap();
    assert_eq!(dependent["status"], "waiting", "{dependent}");
    let dependent = dependent["task"].as_str().unwrap();

    report(&rt, &submission, "failed", 1);
    let now = Instant::now();
    let (view, evidence) = rt.sample_task_turn("worker", &session).unwrap();
    assert_eq!(view["submission_settled"], true, "{view}");
    let evidence = evidence.unwrap();
    assert!(!rt.resolve_pty_failure_at("t1", &task_ext(&rt), &view, evidence, now));
    assert!(!rt.resolve_pty_failure_at(
        "t1",
        &task_ext(&rt),
        &view,
        evidence,
        now + Duration::from_millis(29_999)
    ));
    let waiting = rt
        .call(
            "agent.await",
            json!({"tasks":["t1", dependent], "timeout_ms":0}),
        )
        .unwrap();
    assert_eq!(waiting["done"], json!([]));
    assert_eq!(waiting["pending"][0]["status"], "working", "{waiting}");
    assert_eq!(waiting["pending"][0]["state_word"], "Failed", "{waiting}");
    assert_eq!(waiting["pending"][1]["status"], "waiting", "{waiting}");
    let worker = rt.call("agent.get", json!({"agent":"worker"})).unwrap();
    assert_eq!(worker["current_task"]["status"], "running", "{worker}");
    assert_eq!(worker["current_task"]["state_word"], "Failed", "{worker}");

    assert!(rt.resolve_pty_failure_at(
        "t1",
        &task_ext(&rt),
        &view,
        evidence,
        now + Duration::from_secs(30)
    ));
    let outcome = rt
        .call(
            "agent.await",
            json!({"tasks":["t1", dependent], "timeout_ms":5000}),
        )
        .unwrap();
    assert_eq!(outcome["done"][0]["status"], "failed", "{outcome}");
    assert_eq!(outcome["done"][0]["state_word"], "Failed");
    assert_eq!(
        outcome["done"][1]["status"], "dependency_failed",
        "{outcome}"
    );
    assert_eq!(outcome["done"][1]["state_word"], "On hold");
}

fn task_ext(rt: &Runtime) -> TaskExt {
    rt.x_team(|team| team.tasks["t1"].ext.as_deref().unwrap().clone())
}

#[test]
fn failure_grace_zero_settles_now_but_a_rate_limit_keeps_the_attention_path() {
    for rate_limit in [false, true] {
        let rt = Runtime::new();
        rt.call(
            "settings.set",
            json!({"key":"agents.failed_turn_grace_secs", "value":0}),
        )
        .unwrap();
        let (_, submission, _) = seed_submitted(&rt, "while :; do sleep 1; done");
        let mut params =
            json!({"agent":"worker", "state":"failed", "seq":1, "submission":submission});
        if rate_limit {
            params["wait"] = json!({"kind":"error", "detail":"rate_limit: 429 too many requests"});
        }
        rt.call("agent.report", params).unwrap();
        rt.tick_task("t1", &[]);
        rt.x_team(|team| {
            let task = &team.tasks["t1"];
            if rate_limit {
                assert_eq!(task.status, "needs_attention");
                assert_eq!(
                    task.ext.as_ref().unwrap().attention.as_ref().unwrap().kind,
                    "rate_limited"
                );
            } else {
                assert_eq!(task.status, "failed");
            }
            assert!(!task.ext.as_ref().unwrap().has_failed_turn());
        });
    }
}

#[test]
fn failure_grace_result_before_failure_keeps_main_settlement() {
    let rt = Runtime::new();
    let (_, submission, token) = seed_submitted(&rt, "while :; do sleep 1; done");
    assert_eq!(result(&rt, &token)["accepted"], true);
    report(&rt, &submission, "failed", 1);
    rt.tick_task("t1", &[]);
    rt.x_team(|team| {
        assert_eq!(team.tasks["t1"].status, "failed");
        assert_eq!(team.tasks["t1"].result.as_ref().unwrap().0, "worker reply");
    });
}

#[test]
fn failure_grace_failure_before_result_keeps_main_settlement() {
    let rt = Runtime::new();
    let (session, submission, token) = seed_submitted(&rt, "while :; do sleep 1; done");
    report(&rt, &submission, "failed", 1);
    rt.tick_task("t1", &[]);
    // Accept the result after the watcher sampled the failed turn, before its status write.
    let (view, evidence) = rt.sample_task_turn("worker", &session).unwrap();
    assert_eq!(result(&rt, &token)["accepted"], true);
    assert!(rt.resolve_pty_failure_at(
        "t1",
        &task_ext(&rt),
        &view,
        evidence.unwrap(),
        Instant::now()
    ));
    rt.x_team(|team| {
        assert_eq!(team.tasks["t1"].status, "failed");
        assert_eq!(team.tasks["t1"].result.as_ref().unwrap().0, "worker reply");
    });
}

#[test]
fn failure_grace_new_work_preserves_the_retried_submission_and_its_result() {
    let rt = Runtime::new();
    let (session, submission, token) = seed_submitted(&rt, "while :; do sleep 1; done");
    report(&rt, &submission, "failed", 1);
    rt.tick_task("t1", &[]);
    let (view, evidence) = rt.sample_task_turn("worker", &session).unwrap();
    report(&rt, &submission, "working", 2);
    assert!(!rt.resolve_pty_failure_at(
        "t1",
        &task_ext(&rt),
        &view,
        evidence.unwrap(),
        Instant::now() + Duration::from_secs(30)
    ));
    rt.tick_task("t1", &[]);
    assert_eq!(result(&rt, &token)["accepted"], true);
    report(&rt, &submission, "done", 3);
    rt.tick_task("t1", &[]);
    rt.x_team(|team| {
        assert_eq!(team.tasks["t1"].status, "done");
        assert_eq!(team.tasks["t1"].result.as_ref().unwrap().0, "worker reply");
    });
}

#[test]
fn exited_worker_with_a_submission_shows_failed_and_await_returns() {
    let rt = Runtime::new();
    let (session, _, _) = seed_submitted(&rt, "IFS= read -r trigger; exit 7");
    let live = rt.get(&session).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !live.has_exited() {
        assert!(std::time::Instant::now() < deadline, "worker did not exit");
        live.wait_change(live.generation(), std::time::Duration::from_millis(20));
    }
    rt.tick_task("t1", &[]);
    assert_eq!(
        rt.x_team(|team| team.tasks["t1"].status.clone()),
        "orphaned",
        "the raw status stays as scripts know it"
    );
    let result = rt
        .call("agent.await", json!({"tasks":["t1"], "timeout_ms":1000}))
        .unwrap();
    assert_eq!(result["done"][0]["state_word"], "Failed");
}
