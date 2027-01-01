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
    assert!(
        rt.resolve_pty_failure_at("t1", &task_ext(&rt), &view, evidence, now)
            == FailureDecision::Pending
    );
    assert!(
        rt.resolve_pty_failure_at(
            "t1",
            &task_ext(&rt),
            &view,
            evidence,
            now + Duration::from_millis(29_999)
        ) == FailureDecision::Pending
    );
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

    assert!(
        rt.resolve_pty_failure_at(
            "t1",
            &task_ext(&rt),
            &view,
            evidence,
            now + Duration::from_secs(30)
        ) == FailureDecision::Failed
    );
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
fn failure_grace_accepting_result_invalidates_the_already_sampled_failure() {
    let rt = Runtime::new();
    let (session, submission, token) = seed_submitted(&rt, "while :; do sleep 1; done");
    report(&rt, &submission, "failed", 1);
    rt.tick_task("t1", &[]);
    // Accept the result after the watcher sampled the failed turn, before its status write.
    let (view, evidence) = rt.sample_task_turn("worker", &session).unwrap();
    assert_eq!(result(&rt, &token)["accepted"], true);
    assert!(
        rt.resolve_pty_failure_at(
            "t1",
            &task_ext(&rt),
            &view,
            evidence.unwrap(),
            Instant::now()
        ) == FailureDecision::Unhandled
    );
    rt.x_team(|team| {
        assert_eq!(team.tasks["t1"].status, "running");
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
    assert!(
        rt.resolve_pty_failure_at(
            "t1",
            &task_ext(&rt),
            &view,
            evidence.unwrap(),
            Instant::now() + Duration::from_secs(30)
        ) == FailureDecision::Unhandled
    );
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

fn age_reports(rt: &Runtime, age: Duration) {
    let mut agents = rt.agents.locked();
    let agent = agents.get_mut("worker").unwrap();
    for report in [&mut agent.report, &mut agent.submission_report]
        .into_iter()
        .flatten()
    {
        report.at -= age;
    }
}

#[test]
fn failure_episode_keeps_the_first_deadline_and_blocks_turn_inference() {
    for (case, grace, fresh_for) in [
        ("expiry", 30, 10),
        ("repeat", 30, 30),
        ("scroll", 30, 10),
        ("result before failure", 30, 30),
        ("result while fresh", 30, 30),
        ("result after repeat", 30, 30),
        ("result before deadline", 30, 10),
        ("different failure before result", 30, 30),
        ("result after deadline", 30, 10),
        ("retry", 30, 30),
        ("new turn", 30, 30),
        ("zero", 0, 1),
        ("long grace", 300, 1),
    ] {
        let resolves_failure = matches!(
            case,
            "result while fresh" | "result after repeat" | "result before deadline"
        );
        let rt = Runtime::new();
        rt.call(
            "settings.set",
            json!({"key":"agents.failed_turn_grace_secs","value":grace}),
        )
        .unwrap();
        let command = if case == "scroll" {
            r#"for n in $(seq 1 80); do printf 'history %s\n' "$n"; done; while :; do sleep 1; done"#
        } else {
            "while :; do sleep 1; done"
        };
        let (session, submission, token) = seed_submitted(&rt, command);
        let live = rt.get(&session).unwrap();
        let wait_for_screen = |ready: fn(&seyal_protocol::screen::Screen) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let snap = live.snapshot();
                if ready(&snap.screen) {
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "screen did not reach the expected scroll position"
                );
                live.wait_change(snap.generation, Duration::from_millis(20));
            }
        };
        if case == "scroll" {
            wait_for_screen(|screen| screen.scroll.history > 0);
        }
        rt.x_team(|team| {
            team.tasks
                .get_mut("t1")
                .unwrap()
                .ext
                .as_mut()
                .unwrap()
                .reply = "turn".into()
        });
        if case == "result before failure" {
            assert_eq!(result(&rt, &token)["accepted"], true);
        }
        report(&rt, &submission, "failed", 1);
        let fresh_for = Duration::from_secs(fresh_for);
        let limits = rt.report_limits();
        age_reports(&rt, limits.wait_max.max(limits.ttl) - fresh_for);
        let now = Instant::now();
        let (view, evidence) = rt.sample_task_turn("worker", &session).unwrap();
        let prior_task = task_ext(&rt);
        rt.resolve_pty_failure_at("t1", &prior_task, &view, evidence.unwrap(), now);
        if grace != 0 && case != "result before failure" {
            assert!(task_ext(&rt).has_failed_turn(), "{case}");
            match case {
                "repeat" | "result after repeat" => report(&rt, &submission, "failed", 2),
                "result while fresh" => (),
                "different failure before result" => {
                    // Replace the report without cancelling the first episode or ticking again.
                    report(&rt, &submission, "idle", 2);
                    report(&rt, &submission, "failed", 3);
                }
                "retry" => report(&rt, &submission, "working", 2),
                "new turn" => {
                    rt.call(
                        "agent.report",
                        json!({"agent":"worker","state":"working","seq":2}),
                    )
                    .unwrap();
                    let (next, _) = rt.sample_task_turn("worker", &session).unwrap();
                    assert_ne!(next["submission"]["generation"], submission.generation);
                    assert!(!task_ext(&rt).has_failed_turn());
                    continue;
                }
                _ => age_reports(&rt, fresh_for + Duration::from_secs(1)),
            }
            if case == "scroll" {
                rt.call("session.scroll", json!({"session":session,"to":"top"}))
                    .unwrap();
                wait_for_screen(|screen| screen.scroll.offset > 0);
                let (scrolled, evidence) = rt.sample_task_turn("worker", &session).unwrap();
                assert_eq!(scrolled["submission_settled"], false, "{scrolled}");
                assert_eq!(
                    rt.resolve_pty_failure_at(
                        "t1",
                        &task_ext(&rt),
                        &scrolled,
                        evidence.unwrap(),
                        now + fresh_for + Duration::from_secs(1),
                    ),
                    FailureDecision::Pending
                );
                rt.call("session.scroll", json!({"session":session,"to":"bottom"}))
                    .unwrap();
                wait_for_screen(|screen| screen.scroll.offset == 0);
            }
            let (mut view, evidence) = rt.sample_task_turn("worker", &session).unwrap();
            if !matches!(
                case,
                "repeat"
                    | "retry"
                    | "result while fresh"
                    | "result after repeat"
                    | "different failure before result"
            ) {
                assert_eq!(view["report"]["stale"], true, "{case}: {view}");
                // Model the ready composer after the report expires.
                view["lifecycle_state"] = json!("idle");
                view["submission_settled"] = json!(true);
                assert!(rt.resolve_task_turn("t1", &prior_task, &view, false, "running", evidence));
                assert!(
                    rt.note_inferred("t1", "worker", &session, &prior_task, &view)
                        .is_none(),
                    "{case}"
                );
            }
            rt.resolve_pty_failure_at(
                "t1",
                &task_ext(&rt),
                &view,
                evidence.unwrap(),
                now + Duration::from_secs(grace - 1),
            );
            assert_eq!(task_ext(&rt).has_failed_turn(), case != "retry", "{case}");
            if resolves_failure || case == "different failure before result" {
                assert_eq!(result(&rt, &token)["accepted"], true);
                assert!(!task_ext(&rt).has_failed_turn(), "{case}");
            }
            let (_, latest) = rt.sample_task_turn("worker", &session).unwrap();
            rt.resolve_pty_failure_at(
                "t1",
                &task_ext(&rt),
                &view,
                latest.unwrap(),
                now + Duration::from_secs(grace),
            );
        }
        let expected = if resolves_failure || case == "retry" {
            "running"
        } else {
            "failed"
        };
        assert_eq!(
            rt.x_team(|team| team.tasks["t1"].status.clone()),
            expected,
            "{case}"
        );
        if case == "result after deadline" {
            assert_eq!(result(&rt, &token)["accepted"], false);
        }
        if matches!(
            case,
            "result before failure" | "different failure before result"
        ) {
            rt.x_team(|team| {
                assert_eq!(team.tasks["t1"].result.as_ref().unwrap().0, "worker reply");
            });
        }
        if resolves_failure {
            // A new sequence can refresh the same outcome, even after its report expires.
            age_reports(
                &rt,
                limits.wait_max.max(limits.ttl) + Duration::from_secs(1),
            );
            report(&rt, &submission, "failed", 3);
            rt.tick_task("t1", &[]);
            assert_eq!(
                rt.x_team(|team| team.tasks["t1"].status.clone()),
                "running",
                "{case}"
            );

            let expected = if case == "result while fresh" {
                report(&rt, &submission, "done", 4);
                "done"
            } else {
                report(&rt, &submission, "working", 4);
                report(&rt, &submission, "failed", 5);
                "failed"
            };
            rt.tick_task("t1", &[]);
            rt.x_team(|team| {
                assert_eq!(team.tasks["t1"].status, expected, "{case}");
                assert_eq!(team.tasks["t1"].result.as_ref().unwrap().0, "worker reply");
            });
        }
    }
}

#[test]
fn borrowed_task_reads_and_events_share_the_projected_state() {
    let rt = Runtime::new();
    let (session, submission, _) = seed_submitted(&rt, "while :; do sleep 1; done");
    rt.x_team(|team| {
        let task = team.tasks.get_mut("t1").unwrap();
        task.kind = "handover";
        task.ext.as_mut().unwrap().reply = "result".into();
    });
    let run_id = task_ext(&rt).run_id.unwrap();
    rt.run_task_receipt(&json!({
        "id":"t1","kind":"handover","status":"running","delivery":"delivered",
        "run_id":run_id,"submission":submission.generation
    }));
    let caller = crate::access::Caller {
        scopes: vec!["read".into(), crate::access::SPAWN_SCOPE.into()],
        sessions: Some(vec![session.clone()]),
        panes: Some(vec!["p-worker".into()]),
        ..crate::access::Caller::full()
    };
    assert!(!crate::access::acts_for_person(&caller));
    for (seq, report_state, word) in [
        (1, "blocked", "Needs you"),
        (2, "failed", "Failed"),
        (4, "idle", "Failed"),
    ] {
        let after = rt.last_seq();
        if report_state == "idle" {
            report(&rt, &submission, "working", 3);
        }
        report(&rt, &submission, report_state, seq);
        rt.tick_borrowed("t1");
        if report_state == "failed" {
            // Leave the witnessed failure in grace beyond the report's freshness window.
            let limits = rt.report_limits();
            age_reports(
                &rt,
                limits.wait_max.max(limits.ttl) + Duration::from_secs(1),
            );
            crate::access::with_caller(Some(caller.clone()), || {
                rt.agent_state("worker", Some(&session))
            })
            .unwrap();
            let events = rt.call("events.poll", json!({"after":after})).unwrap();
            for event in events.as_array().unwrap().iter().filter(|event| {
                event["kind"] == "agent.state" && event["data"]["agent"] == "worker"
            }) {
                assert_eq!(event["data"]["state_word"], "Failed", "{event}");
            }
        }
        rt.agent_state("worker", Some(&session)).unwrap();
        let awaited = rt
            .call("agent.await", json!({"tasks":["t1"],"timeout_ms":0}))
            .unwrap();
        if report_state == "idle" {
            assert!(task_ext(&rt).inferred.is_some(), "{awaited}");
        }
        let await_row = if matches!(report_state, "idle" | "blocked") {
            &awaited["done"][0]
        } else {
            &awaited["pending"][0]
        };
        let handover = rt.call("agent.handovers", json!({"task":"t1"})).unwrap();
        let delegated = rt.call("agent.delegation", json!({"task":"t1"})).unwrap();
        let run = rt.call("run.get", json!({"run_id":run_id})).unwrap();
        let agent = rt.call("agent.get", json!({"agent":"worker"})).unwrap();
        let scoped_agent = crate::access::with_caller(Some(caller.clone()), || {
            rt.call("agent.get", json!({"agent":"worker"}))
        })
        .unwrap();
        assert!(scoped_agent.get("current_task").is_none(), "{scoped_agent}");
        let events = rt.call("events.poll", json!({"after":after})).unwrap();
        let event = events
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|event| event["kind"] == "agent.state" && event["data"]["agent"] == "worker")
            .unwrap();
        for (name, row) in [
            ("await", await_row),
            ("handover", &handover),
            ("delegation", &delegated),
            ("run", &run["tasks"]["t1"]),
            ("agent", &agent),
            ("session-scoped agent", &scoped_agent),
            ("event", &event["data"]),
        ] {
            assert_eq!(row["state_word"], word, "{report_state} in {name}: {row}");
            assert_eq!(
                row["state_id"], await_row["state_id"],
                "{report_state} in {name}"
            );
            assert_eq!(
                row["state_priority"], await_row["state_priority"],
                "{report_state} in {name}"
            );
        }
        assert_eq!(
            handover["status"],
            if report_state == "idle" {
                "child_finished_without_result"
            } else {
                "running"
            }
        );
        assert_eq!(delegated["status"], "running");
        assert_eq!(run["tasks"]["t1"]["status"], "running");
    }
}

#[test]
fn overdue_failure_wins_without_another_turn_sample() {
    for action in ["result", "working", "watcher"] {
        let rt = Runtime::new();
        let (session, submission, token) = seed_submitted(&rt, "while :; do sleep 1; done");
        report(&rt, &submission, "failed", 1);
        let (view, evidence) = rt.sample_task_turn("worker", &session).unwrap();
        assert_eq!(
            rt.resolve_pty_failure_at(
                "t1",
                &task_ext(&rt),
                &view,
                evidence.unwrap(),
                Instant::now() - Duration::from_secs(31),
            ),
            FailureDecision::Pending
        );
        match action {
            "result" => assert_eq!(result(&rt, &token)["accepted"], false),
            "working" => report(&rt, &submission, "working", 2),
            _ => {
                rt.sample_task_turn("worker", &session).unwrap();
            }
        }
        assert_eq!(
            rt.x_team(|team| team.tasks["t1"].status.clone()),
            "failed",
            "{action}"
        );
    }
}
