use super::*;
use crate::agent::{ApprovalGuard, WAIT_GRACE};

#[test]
fn only_post_approval_pty_output_can_clear_screen_work_evidence() {
    let now = Instant::now();
    let guard = ApprovalGuard {
        report_id: 1,
        at: now - WAIT_GRACE - Duration::from_secs(1),
        screen_gen: 10,
        screen: Some(7),
        generation: 2,
        recognized: true,
        ambiguous: false,
        answer: None,
        cancel_baseline: None,
    };
    let evidence =
        |observed, generation, output_at, screen, confirmed_idle| ApprovalAnswerEvidence {
            shell_back: false,
            observed,
            submission_generation: guard.generation,
            screen_generation: generation,
            output_at,
            screen,
            changed_after_baseline: screen != Some(7),
            confirmed_idle,
            now,
        };
    assert!(!approval_answered_on_screen(
        guard,
        evidence(
            State::Working,
            11,
            Some(guard.at - Duration::from_millis(1)),
            Some(8),
            false
        )
    ));
    assert!(!approval_answered_on_screen(
        guard,
        evidence(
            State::Working,
            10,
            Some(guard.at + Duration::from_millis(1)),
            Some(8),
            false
        )
    ));
    assert!(!approval_answered_on_screen(
        guard,
        evidence(
            State::Working,
            11,
            Some(guard.at + Duration::from_millis(1)),
            Some(7),
            false
        )
    ));
    assert!(approval_answered_on_screen(
        guard,
        evidence(
            State::Working,
            11,
            Some(guard.at + Duration::from_millis(1)),
            Some(8),
            false
        )
    ));
    assert!(!approval_answered_on_screen(
        guard,
        evidence(
            State::Idle,
            11,
            Some(guard.at + Duration::from_millis(1)),
            Some(8),
            false
        )
    ));
    assert!(approval_answered_on_screen(
        guard,
        evidence(
            State::Idle,
            11,
            Some(guard.at + Duration::from_millis(1)),
            Some(8),
            true
        )
    ));
    let later_work = evidence(
        State::Working,
        11,
        Some(guard.at + Duration::from_millis(1)),
        Some(8),
        false,
    );
    assert!(!approval_answered_on_screen(
        guard,
        ApprovalAnswerEvidence {
            submission_generation: guard.generation + 1,
            ..later_work
        },
    ));
}

#[test]
fn direct_idle_clear_requires_a_correlated_terminal_in_the_guarded_generation() {
    let now = Instant::now();
    let guard = ApprovalGuard {
        report_id: 1,
        at: now - WAIT_GRACE - Duration::from_secs(1),
        screen_gen: 10,
        screen: Some(7),
        generation: 2,
        recognized: true,
        ambiguous: false,
        answer: None,
        cancel_baseline: None,
    };
    let terminal = Report {
        state: State::Idle,
        message: None,
        seq: 2,
        id: 2,
        at: now,
        wait: None,
        screen_gen: 11,
        set_aside: false,
        reply: None,
        via: "token",
    };
    assert!(approval_terminal_matches_guard(
        guard,
        2,
        Some(&terminal),
        now,
        Limits {
            ttl: Duration::from_secs(60),
            wait_max: Duration::from_secs(90)
        }
    ));
    assert!(!approval_terminal_matches_guard(
        guard,
        3,
        Some(&terminal),
        now,
        Limits {
            ttl: Duration::from_secs(60),
            wait_max: Duration::from_secs(90)
        }
    ));
    assert!(!approval_terminal_matches_guard(
        guard,
        2,
        None,
        now,
        Limits {
            ttl: Duration::from_secs(60),
            wait_max: Duration::from_secs(90)
        }
    ));
    let mut stale = terminal.clone();
    stale.set_aside = true;
    assert!(!approval_terminal_matches_guard(
        guard,
        2,
        Some(&stale),
        now,
        Limits {
            ttl: Duration::from_secs(60),
            wait_max: Duration::from_secs(90)
        }
    ));
    let mut expired = terminal;
    expired.at = now - Duration::from_secs(91);
    assert!(!approval_terminal_matches_guard(
        guard,
        2,
        Some(&expired),
        now,
        Limits {
            ttl: Duration::from_secs(60),
            wait_max: Duration::from_secs(90)
        }
    ));
}

#[test]
fn a_same_turn_approval_revokes_a_sample_before_input_or_checkpointing() {
    let rt = Runtime::new();
    rt.call(
        "agent.start",
        json!({"name":"review","kind":"generic","argv":["/bin/sh","-c","sleep 60"]}),
    )
    .unwrap();
    let sent = rt
        .call("agent.prompt", json!({"agent":"review","text":"work"}))
        .unwrap();
    let stamp = &sent["submission"];
    rt.call(
        "agent.report",
        json!({"agent":"review","state":"idle","submission":stamp,"seq":1}),
    )
    .unwrap();
    let ready = rt.agent_state("review", None).unwrap();
    assert_eq!(ready.lifecycle.0, State::Idle);
    rt.call(
        "agent.report",
        json!({"agent":"review","state":"blocked","submission":stamp,"seq":2,
               "wait":{"kind":"approval"}}),
    )
    .unwrap();
    {
        let agents = rt.agents.locked();
        let agent = &agents["review"];
        assert_eq!(agent.submission_generation, ready.evidence.generation);
        assert_eq!(
            ready.evidence.check_agent(agent).unwrap_err().code,
            "report_changed"
        );
    }
    let send = |_: &str| -> Result<(), crate::proto::ErrorBody> {
        panic!("stale readiness allowed automatic input");
    };
    let denied = rt
        .submit_agent_input("review", &ready.session, ready.evidence, None, false, send)
        .unwrap_err();
    assert_eq!(denied.code, "not_ready");
    let current = rt.agent_state("review", Some(&ready.session)).unwrap();
    assert_eq!(current.lifecycle.0, State::Blocked);
}

#[test]
fn active_approval_guard_blocks_a_fresh_input_submission_before_send() {
    use std::cell::Cell;

    let rt = Runtime::new();
    rt.call(
        "agent.start",
        json!({"name":"review","kind":"generic","argv":["/bin/sh","-c","sleep 60"]}),
    )
    .unwrap();
    let sent = rt
        .call("agent.prompt", json!({"agent":"review","text":"work"}))
        .unwrap();
    rt.call(
        "agent.report",
        json!({"agent":"review","state":"blocked","submission":sent["submission"],"seq":1,
               "wait":{"kind":"approval"}}),
    )
    .unwrap();

    let (_, session, evidence) = rt.x_state_with_evidence("review", None).unwrap();
    let called = Cell::new(false);
    let denied = rt
        .submit_agent_input("review", &session, evidence, None, true, |_| {
            called.set(true);
            Ok(())
        })
        .unwrap_err();
    assert_eq!(denied.code, "blocked");
    assert!(!called.get(), "blocked input reached its send closure");
}

#[test]
fn ambiguous_approval_veto_is_not_replaced_by_a_later_approval_report() {
    let rt = Runtime::new();
    rt.call(
        "agent.start",
        json!({"name":"sticky","kind":"generic","argv":["/bin/sh","-c","sleep 60"]}),
    )
    .unwrap();
    let at = Instant::now();
    rt.agents.locked().get_mut("sticky").unwrap().approval_guard = Some(ApprovalGuard {
        report_id: 11,
        at,
        screen_gen: 10,
        screen: None,
        generation: 0,
        recognized: false,
        ambiguous: true,
        answer: None,
        cancel_baseline: None,
    });
    rt.call(
        "agent.report",
        json!({"agent":"sticky","state":"blocked","wait":{"kind":"approval"}}),
    )
    .unwrap();
    assert_eq!(
        rt.agents.locked()["sticky"].approval_guard,
        Some(ApprovalGuard {
            report_id: 11,
            at,
            screen_gen: 10,
            screen: None,
            generation: 0,
            recognized: false,
            ambiguous: true,
            answer: None,
            cancel_baseline: None,
        })
    );
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn direct_sampling_retries_and_applies_the_queued_in_band_approval() {
    use std::{cell::Cell, sync::mpsc};

    let rt = Runtime::new();
    let script = r#"stty -echo; printf '> '; read trigger
printf '\033]7501;{"token":"%s","seq":1,"state":"blocked","wait":{"kind":"approval"}}\007' "$SEYAL_AGENT_TOKEN"
sleep 60"#;
    let agent = rt
        .call(
            "agent.start",
            json!({
                "name":"initial", "kind":"generic",
                "argv":["/bin/sh","-c",script],
            }),
        )
        .unwrap();
    let sid = agent["session"].as_str().unwrap();
    let session = rt.get(sid).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if rt
            .agent_state("initial", Some(sid))
            .is_ok_and(|view| view.lifecycle.0 == State::Idle)
        {
            break;
        }
        assert!(Instant::now() < deadline, "initial prompt did not settle");
        session.wait_change(session.generation(), Duration::from_millis(20));
    }
    let (pending, received) = mpsc::channel();
    let (unblock, resume) = mpsc::channel();
    session.set_tap(Some(Box::new(move |_| {
        let _ = pending.send(());
        let _ = resume.recv();
        false
    })));
    session.write_raw(b"trigger\n".to_vec());
    received.recv_timeout(Duration::from_secs(10)).unwrap();
    let release = Cell::new(Some(unblock));
    let retries = Cell::new(0);
    let state = rt
        .sample_prompt_state(
            "initial",
            sid,
            false,
            Instant::now() + Duration::from_secs(10),
            |duration| {
                retries.set(retries.get() + 1);
                let generation = session.generation();
                if let Some(unblock) = release.take() {
                    unblock.send(()).unwrap();
                }
                session.wait_change(generation, duration);
            },
        )
        .unwrap();
    assert!(retries.get() >= 1);
    assert_eq!(state.lifecycle.0, State::Blocked);
}

#[test]
fn one_osc_batch_preserves_completion_before_the_next_turn_starts() {
    let rt = Runtime::new();
    let started = rt.call("agent.start", json!({
        "name":"batch", "kind":"generic", "argv":["/bin/sh", "-c", "stty -echo; echo ready; sleep 60"],
    })).unwrap();
    let sid = started["session"].as_str().unwrap();
    let stamp = rt
        .call("agent.prompt", json!({"agent":"batch","text":"work"}))
        .unwrap()["submission"]
        .clone();
    let old_generation = stamp["generation"].as_u64().unwrap();
    let token = rt.x_inner(|inner| inner.per["batch"].token.clone());
    let done = json!({"token":token,"seq":1,"state":"done","submission":stamp});
    let working = json!({"token":token,"seq":2,"state":"working"});
    let after = rt.last_seq();
    let session = rt.get(sid).unwrap();
    session.inject_output(format!("\x1b]7501;{done}\x07\x1b]7501;{working}\x07").into_bytes());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        rt.poll_report("batch", Some(sid)).unwrap();
        if rt.agent_reports("batch", Some(sid)).unwrap().generation != old_generation {
            break;
        }
        assert!(Instant::now() < deadline, "next turn report did not arrive");
        session.wait_change(session.generation(), Duration::from_millis(20));
    }
    rt.poll_report("batch", Some(sid)).unwrap();
    let events = rt.call("events.poll", json!({"after":after})).unwrap();
    let completed: Vec<_> = events
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == "agent.state" && event["data"]["turn_finished"] == true)
        .collect();
    assert_eq!(completed.len(), 1, "{events}");
    assert_eq!(completed[0]["data"]["submission"], stamp);
    assert_eq!(
        rt.agent_state("batch", Some(sid)).unwrap().lifecycle.0,
        State::Working
    );
}

#[test]
fn an_approval_after_the_first_file_batch_is_still_applied() {
    let rt = Runtime::new();
    rt.call("agent.start", json!({
        "name":"file-batch", "kind":"generic", "argv":["/bin/sh", "-c", "stty -echo; printf '> '; sleep 60"],
    })).unwrap();
    let (path, token) = rt.x_inner(|inner| {
        let per = &inner.per["file-batch"];
        (per.report_path.clone().unwrap(), per.token.clone())
    });
    let mut batch = "bad report\n".repeat(64);
    batch.push_str(
        &json!({
            "token":token, "seq":1, "state":"blocked", "wait":{"kind":"approval"},
        })
        .to_string(),
    );
    batch.push('\n');
    std::fs::write(path, batch).unwrap();
    let blocked = rt
        .call(
            "agent.wait",
            json!({
                "agents":["file-batch"], "until":["blocked"], "timeout_ms":5000,
            }),
        )
        .unwrap();
    assert_eq!(blocked["satisfied"], true);
    let refused = rt
        .call("agent.prompt", json!({"agent":"file-batch","text":"work"}))
        .unwrap_err();
    assert_eq!(refused.code, "blocked");
}

#[test]
fn a_completion_uses_the_snapshot_captured_before_an_intervening_publication() {
    let rt = Runtime::new();
    let started = rt.call("agent.start", json!({
        "name":"publication", "kind":"generic", "argv":["/bin/sh", "-c", "stty -echo; sleep 60"],
    })).unwrap();
    let sid = started["session"].as_str().unwrap();
    let stamp = rt
        .call("agent.prompt", json!({"agent":"publication","text":"work"}))
        .unwrap()["submission"]
        .clone();
    let session = rt.get(sid).unwrap();
    let intake = session.snapshot();
    session.inject_output(b"later frame\n".to_vec());
    assert_ne!(
        session.wait_change(intake.generation, Duration::from_secs(10)),
        intake.generation
    );
    let mut agents = rt.agents.locked();
    let agent = agents.get_mut("publication").unwrap();
    let report = Report {
        state: State::Done,
        message: None,
        seq: 1,
        id: crate::agent::next_report_id(),
        at: Instant::now(),
        wait: None,
        screen_gen: intake.generation,
        set_aside: false,
        reply: None,
        via: "control",
    };
    agent.record_report(report, true, false, None, None);
    let event = rt
        .reserve_report_completion(agent, &session, &intake)
        .unwrap();
    assert_eq!(event["submission"], stamp);
    assert!(
        rt.reserve_report_completion(agent, &session, &intake)
            .is_none()
    );
}

#[test]
fn a_correlated_failure_report_after_eof_reserves_a_failed_event() {
    let rt = Runtime::new();
    let started = rt.call("agent.start", json!({
        "name":"failed", "kind":"generic", "argv":["/bin/sh", "-c", "stty -echo; read trigger; exit 1"],
    })).unwrap();
    let sid = started["session"].as_str().unwrap();
    let stamp = rt
        .call("agent.prompt", json!({"agent":"failed","text":"work"}))
        .unwrap()["submission"]
        .clone();
    let session = rt.get(sid).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !session.has_exited() {
        let now = Instant::now();
        assert!(now < deadline, "child did not exit");
        session.wait_change(
            session.generation(),
            deadline.saturating_duration_since(now),
        );
    }
    let after = rt.last_seq();
    rt.call(
        "agent.report",
        json!({
            "agent":"failed", "state":"failed", "seq":1, "submission":stamp,
        }),
    )
    .unwrap();
    let events = rt.call("events.poll", json!({"after":after})).unwrap();
    let finished = events
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["data"]["turn_finished"] == true)
        .unwrap();
    assert_eq!(finished["data"]["submission"], stamp);
    assert_eq!(finished["data"]["state"], "failed");
    assert_eq!(finished["data"]["wait"]["kind"], "error");
}

#[test]
fn a_prompt_wait_keeps_its_submission_while_report_batches_drain() {
    let (result, stamp) = prompt_wait_report_batch(false);
    assert_eq!(result["outcome"], "settled_after_activity");
    assert_eq!(result["submission"], stamp);
    assert_eq!(result["reply"]["text"], "complete");
}

#[test]
fn a_prompt_wait_does_not_settle_while_an_approval_guard_remains() {
    let (result, stamp) = prompt_wait_report_batch(true);
    assert_eq!(
        result["outcome"], "blocked",
        "a later terminal report cannot settle a turn while its approval guard remains: {result}"
    );
    assert_eq!(result["state"], "blocked");
    assert_eq!(result["timed_out"], false);
    assert_eq!(result["submission"], stamp);
    assert!(result.get("reply").is_none());
}

fn prompt_wait_report_batch(approval_first: bool) -> (Value, Value) {
    let rt = Runtime::new();
    let script = "stty -echo; while IFS= read -r input; do echo \"received:$input\"; done";
    let started = rt
        .call(
            "agent.start",
            json!({
                "name":"wait-batch", "kind":"generic", "argv":["/bin/sh","-c",script],
            }),
        )
        .unwrap();
    let sid = started["session"].as_str().unwrap();
    let session = rt.get(sid).unwrap();
    let caller = {
        let rt = rt.clone();
        std::thread::spawn(move || {
            rt.call(
                "agent.prompt",
                json!({
                    "agent":"wait-batch", "text":"one", "wait":true, "timeout_ms":5000,
                }),
            )
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let generation = loop {
        let snap = session.snapshot();
        let generation = rt
            .agent_reports("wait-batch", Some(sid))
            .unwrap()
            .generation;
        if generation != 0 && screen_text(&snap.screen).contains("received:one") {
            break generation;
        }
        assert!(
            Instant::now() < deadline,
            "child did not receive the submitted prompt"
        );
        session.wait_change(snap.generation, Duration::from_millis(20));
    };
    let (path, token) = rt.x_inner(|inner| {
        let per = &inner.per["wait-batch"];
        (per.report_path.clone().unwrap(), per.token.clone())
    });
    let stamp = json!({"session":sid,"generation":generation});
    let mut batch = "bad report\n".repeat(63);
    let first_report = if approval_first {
        json!({
            "token":token, "seq":1, "state":"blocked", "submission":stamp,
            "wait":{"kind":"approval"},
        })
    } else {
        json!({"token":token, "seq":1, "state":"working", "submission":stamp})
    };
    batch.push_str(&first_report.to_string());
    batch.push('\n');
    batch.push_str(
        &json!({
            "token":token, "seq":2, "state":"idle", "submission":stamp, "reply":"complete",
        })
        .to_string(),
    );
    batch.push('\n');
    std::fs::write(path, batch).unwrap();
    let result = caller.join().unwrap().unwrap();
    if approval_first {
        let view = rt.call("agent.get", json!({"agent":"wait-batch"})).unwrap();
        assert_eq!(view["lifecycle_state"], result["state"]);
        assert_eq!(view["submission_settled"], false);
        assert!(
            rt.call(
                "agent.prompt",
                json!({"agent":"wait-batch", "text":"forbidden"})
            )
            .is_err()
        );
    }
    assert_eq!(
        screen_text(&session.snapshot().screen)
            .matches("received:one")
            .count(),
        1
    );
    (result, stamp)
}

#[test]
fn unreadable_report_file_preserves_a_known_backlog_until_recovery() {
    let rt = Runtime::new();
    let started = rt.call("agent.start", json!({
        "name":"report-recovery", "kind":"generic", "argv":["/bin/sh", "-c", "stty -echo; printf '> '; sleep 60"],
    })).unwrap();
    let sid = started["session"].as_str().unwrap();
    let session = rt.get(sid).unwrap();
    let (path, token) = rt.x_inner(|inner| {
        let per = &inner.per["report-recovery"];
        (per.report_path.clone().unwrap(), per.token.clone())
    });
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("remove test report file: {error}"),
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    let poll = loop {
        if let Some(poll) = session.begin_file_report_poll() {
            break poll;
        }
        assert!(Instant::now() < deadline, "report poll did not retire");
        std::thread::yield_now();
    };
    poll.finish(true);
    assert_eq!(
        rt.poll_report("report-recovery", Some(sid))
            .unwrap_err()
            .code,
        "report_changed"
    );
    assert!(session.snapshot().reports_pending);
    std::fs::write(
        path,
        format!(
            "{}\n",
            json!({"token":token,"seq":1,"state":"blocked",
        "wait":{"kind":"approval"}})
        ),
    )
    .unwrap();
    let result = rt
        .call(
            "agent.wait",
            json!({
                "agents":["report-recovery"], "until":["blocked"], "timeout_ms":5000,
            }),
        )
        .unwrap();
    assert_eq!(result["satisfied"], true);
}

#[test]
fn concurrent_waiters_observe_a_report_appended_mid_wait_without_pty_output() {
    use std::io::Write;

    let rt = Runtime::new();
    let started = rt
        .call(
            "agent.start",
            json!({
                "name":"wait-report-live", "kind":"generic",
                "argv":["/bin/sh", "-c", "stty -echo; printf '> '; sleep 60"],
            }),
        )
        .unwrap();
    let sid = started["session"].as_str().unwrap();
    let (path, token) = rt.x_inner(|inner| {
        let per = &inner.per["wait-report-live"];
        (per.report_path.clone().unwrap(), per.token.clone())
    });

    let waiters = (0..3)
        .map(|_| {
            let rt = rt.clone();
            std::thread::spawn(move || {
                rt.call(
                    "agent.wait",
                    json!({
                        "agents":["wait-report-live"], "until":["blocked"],
                        "timeout_ms":4000,
                    }),
                )
            })
        })
        .collect::<Vec<_>>();
    std::thread::sleep(Duration::from_millis(350));
    let mut report = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    writeln!(
        report,
        "{}",
        json!({"token":token,"seq":1,"state":"blocked","wait":{"kind":"approval"}})
    )
    .unwrap();

    for waiter in waiters {
        let result = waiter.join().unwrap().unwrap();
        assert_eq!(result["satisfied"], true, "{result}");
        assert_eq!(result["agents"][0]["state"], "blocked", "{result}");
        assert_eq!(result["agents"][0]["source"], "reported", "{result}");
    }
    assert_eq!(rt.x_session("wait-report-live").unwrap(), sid);
}

#[test]
fn a_prompt_wait_counts_work_that_only_another_reader_sampled() {
    let rt = Runtime::new();
    rt.call("settings.set", json!({"key":"agent.settle_ms","value":300}))
        .unwrap();
    let started = rt
        .call(
            "agent.start",
            json!({"name":"tracked","kind":"generic",
                "argv":["/bin/sh","-c","stty -echo; printf '> '; cat >/dev/null"]}),
        )
        .unwrap();
    let sid = started["session"].as_str().unwrap().to_owned();
    let session = rt.get(&sid).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !rt
        .agent_state("tracked", Some(&sid))
        .is_ok_and(|view| view.lifecycle.0 == State::Idle)
    {
        assert!(Instant::now() < deadline, "initial prompt did not settle");
        session.wait_change(session.generation(), Duration::from_millis(50));
    }
    let stamp = rt
        .call(
            "agent.prompt",
            json!({"agent":"tracked","text":"work suffix"}),
        )
        .unwrap()["submission"]
        .clone();
    let submission: crate::agent::Submission = serde_json::from_value(stamp.clone()).unwrap();
    let after = rt.last_seq();
    // Only the tracker samples the work frame; no waiter is running yet.
    session.inject_output(b"\x1b[2J\x1b[Hesc to interrupt".to_vec());
    while !rt
        .agent_state("tracked", Some(&sid))
        .is_ok_and(|view| view.text.contains("esc to interrupt"))
    {
        assert!(Instant::now() < deadline, "the work frame was not sampled");
        session.wait_change(session.generation(), Duration::from_millis(50));
    }
    let generation = session.generation();
    session.inject_output(b"\x1b[2J\x1b[H> work".to_vec());
    session.wait_change(generation, Duration::from_secs(10));
    assert!(screen_text(&session.snapshot().screen).contains("> work"));
    let partial = rt
        .await_submission("tracked", &submission, Some(800))
        .unwrap();
    assert_eq!(partial["outcome"], "stalled_working", "{partial}");
    session.inject_output(b"\x1b[2J\x1b[H> ".to_vec());
    while screen_text(&session.snapshot().screen).contains("esc") {
        assert!(Instant::now() < deadline, "the prompt was not drawn again");
        session.wait_change(session.generation(), Duration::from_millis(50));
    }
    // The wait starts after the work is gone: it can know of it only from the shared record.
    let done = rt
        .await_submission("tracked", &submission, Some(10_000))
        .unwrap();
    assert_eq!(done["outcome"], "settled_after_activity", "{done}");
    assert_eq!(done["started"], true, "{done}");
    rt.agent_state("tracked", Some(&sid)).unwrap();
    let events = rt.call("events.poll", json!({"after":after})).unwrap();
    let finished: Vec<_> = events
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == "agent.state" && event["data"]["turn_finished"] == true)
        .collect();
    assert_eq!(finished.len(), 1, "{events}");
    assert_eq!(finished[0]["data"]["submission"], stamp);
}

#[test]
fn a_report_message_is_masked_and_bounded_the_same_on_every_channel() {
    let rt = Runtime::new();
    rt.call(
        "agent.start",
        json!({
            "name": "msg", "kind": "generic", "argv": ["/bin/sh", "-c", "stty -echo; sleep 60"],
        }),
    )
    .unwrap();
    let (path, token) = rt.x_inner(|i| {
        let p = &i.per["msg"];
        (p.report_path.clone().unwrap(), p.token.clone())
    });
    let secret = format!("sk-{}", "A".repeat(24));
    let message = format!(
        "note {secret} https://u:p@example.com \u{7}{}",
        "m".repeat(5000)
    );
    let shown = |rt: &Arc<Runtime>| {
        rt.call("agent.get", json!({"agent": "msg"})).unwrap()["reported_message"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    rt.call(
        "agent.report",
        json!({"agent": "msg", "state": "working", "message": message}),
    )
    .unwrap();
    let by_action = shown(&rt);
    std::fs::write(
        &path,
        format!(
            "{}\n",
            json!({"token": token, "seq": 1, "state": "working", "message": message})
        ),
    )
    .unwrap();
    rt.poll_report("msg", None).unwrap();
    let by_file = shown(&rt);
    assert_eq!(by_action, by_file);
    assert!(
        by_file.len() <= 1000 && by_file.len() > 900,
        "{}",
        by_file.len()
    );
    assert!(!by_file.contains(&secret) && !by_file.contains("u:p@") && !by_file.contains('\u{7}'));
    // A status line is never the turn's reply.
    let stamp = rt
        .call("agent.prompt", json!({"agent": "msg", "text": "work"}))
        .unwrap()["submission"]
        .clone();
    std::fs::write(
        &path,
        format!(
            "{}\n",
            json!({"token": token, "seq": 2, "state": "idle",
        "submission": stamp, "message": "only a status"})
        ),
    )
    .unwrap();
    rt.poll_report("msg", None).unwrap();
    let thread = rt
        .call(
            "thread.get",
            json!({"agent": "msg", "role": "reply", "limit": 1}),
        )
        .unwrap();
    assert!(!thread.to_string().contains("only a status"), "{thread}");
}

#[test]
fn something_other_than_a_private_file_in_the_report_files_place_never_holds_the_reader() {
    for (name, plant) in [
        ("fifo-report", "fifo"),
        ("link-report", "symlink"),
        ("hardlink-report", "hardlink"),
    ] {
        let rt = Runtime::new();
        let started = rt.call("agent.start", json!({
            "name": name, "kind": "generic", "argv": ["/bin/sh", "-c", "stty -echo; printf '> '; sleep 60"],
        })).unwrap();
        let sid = started["session"].as_str().unwrap().to_owned();
        let path = rt.x_inner(|i| i.per[name].report_path.clone().unwrap());
        let _ = std::fs::remove_file(&path);
        let elsewhere = path.with_extension("elsewhere");
        std::fs::write(&elsewhere, "").unwrap();
        match plant {
            "fifo" => assert!(
                std::process::Command::new("mkfifo")
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            ),
            "symlink" => std::os::unix::fs::symlink(&elsewhere, &path).unwrap(),
            _ => std::fs::hard_link(&elsewhere, &path).unwrap(),
        }
        // Two listings return promptly (each polls the report file).
        let (tx, rx) = std::sync::mpsc::channel();
        let lister = rt.clone();
        std::thread::spawn(move || {
            for _ in 0..2 {
                let _ = lister.call("agent.list", json!({}));
            }
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("{plant}: agent.list hung on the report file"));
        // The file channel is closed for this agent, and nothing is left pending.
        assert!(rt.x_inner(|i| i.per[name].report_file_disabled), "{plant}");
        assert!(!rt.get(&sid).unwrap().snapshot().reports_pending, "{plant}");
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&elsewhere);
    }
}

#[test]
fn a_pending_sample_retains_the_agent_and_does_not_repeat_child_settlement() {
    let rt = Runtime::new();
    let call = |m, p| rt.call(m, p).unwrap();
    let start = |name, parent| {
        call(
            "agent.start",
            json!({"name":name,"parent":parent,
        "kind":"generic","argv":["/bin/sh","-c","sleep 60"]}),
        )
    };
    start("parent", None::<&str>);
    let child = start("child", Some("parent"));
    let submission =
        call("agent.prompt", json!({"agent":"child","text":"work"}))["submission"].clone();
    call(
        "agent.report",
        json!({"agent":"child","state":"idle","submission":submission,"seq":1}),
    );
    let children = || call("agent.children", json!({"agent":"parent"}));
    let after = rt.last_seq();
    assert_eq!(children()["all_children_settled"], true);
    let session = rt.get(child["session"].as_str().unwrap()).unwrap();
    let lease = session.begin_file_report_poll().unwrap();
    let listed = call("agent.list", json!({}));
    let row = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["agent"] == "child")
        .unwrap();
    assert_eq!(row["sample_pending"], true, "{row}");
    let view = call("agent.get", json!({"agent":"child"}));
    assert_eq!(view["lifecycle_state"], "unknown", "{view}");
    let pending = children();
    assert_eq!(pending["all_children_settled"], false, "{pending}");
    assert_eq!(pending["children"][0]["sample_pending"], true, "{pending}");
    drop(lease);
    assert_eq!(children()["all_children_settled"], true);
    let events = call("events.poll", json!({"after":after}));
    let finishes = events
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "agent.children_settled")
        .count();
    assert_eq!(finishes, 1, "{events}");
}

#[test]
fn an_explicit_answer_needs_new_pane_output_and_a_new_terminal_report() {
    let now = Instant::now();
    let answered = now - Duration::from_secs(1);
    let guard = ApprovalGuard {
        report_id: 1,
        at: answered - Duration::from_secs(1),
        screen_gen: 3,
        screen: Some(7),
        generation: 0,
        recognized: true,
        ambiguous: false,
        cancel_baseline: None,
        answer: Some(crate::agent::ApprovalAnswer {
            at: answered,
            screen_generation: 4,
            foreground: 11,
            denied: false,
        }),
    };
    let terminal = Report {
        state: State::Idle,
        message: None,
        seq: 2,
        id: 2,
        at: now,
        wait: None,
        screen_gen: 5,
        set_aside: false,
        reply: None,
        via: "pane",
    };
    let finished = |guard, report: &Report, foreground, generation, output| {
        explicit_approval_finished(
            guard,
            Some(report),
            foreground,
            generation,
            output,
            now,
            Limits {
                ttl: Duration::from_secs(60),
                wait_max: Duration::from_secs(90),
            },
        )
    };
    assert!(finished(guard, &terminal, Some(11), 5, Some(now)));
    assert!(!finished(
        guard,
        &Report {
            at: answered,
            ..terminal.clone()
        },
        Some(11),
        5,
        Some(now)
    ));
    assert!(!finished(
        guard,
        &Report {
            via: "control",
            ..terminal.clone()
        },
        Some(11),
        5,
        Some(now)
    ));
    assert!(!finished(guard, &terminal, Some(12), 5, Some(now)));
    assert!(!finished(guard, &terminal, Some(11), 4, Some(now)));
    assert!(!finished(guard, &terminal, Some(11), 5, Some(answered)));
    assert!(!finished(
        ApprovalGuard {
            answer: None,
            ..guard
        },
        &terminal,
        Some(11),
        5,
        Some(now)
    ));
    assert!(!finished(
        ApprovalGuard {
            ambiguous: true,
            ..guard
        },
        &terminal,
        Some(11),
        5,
        Some(now)
    ));
}

#[test]
fn approval_acknowledgement_does_not_follow_a_new_guard_or_occupant() {
    let rt = Runtime::new();
    let start = || {
        rt.call(
            "agent.start",
            json!({
                "name":"sticky-owner","kind":"generic","argv":["/bin/sh","-c","sleep 60"]
            }),
        )
        .unwrap()
    };
    let first = start();
    let approve = || {
        rt.call(
            "agent.report",
            json!({
                "agent":"sticky-owner","state":"blocked","wait":{"kind":"approval"}
            }),
        )
        .unwrap();
    };
    let acknowledge = || {
        let at = Instant::now();
        rt.agents
            .locked()
            .get_mut("sticky-owner")
            .unwrap()
            .approval_guard
            .as_mut()
            .unwrap()
            .answer = Some(crate::agent::ApprovalAnswer {
            at,
            screen_generation: 1,
            foreground: 11,
            denied: false,
        });
    };
    approve();
    acknowledge();
    approve();
    assert!(
        rt.agents.locked()["sticky-owner"]
            .approval_guard
            .unwrap()
            .answer
            .is_none()
    );

    acknowledge();
    let (_, _, old) = rt.x_state_with_evidence("sticky-owner", None).unwrap();
    rt.call("session.close", json!({"session":first["session"]}))
        .unwrap();
    let replacement = start();
    assert_ne!(first["session"], replacement["session"]);
    approve();
    let agents = rt.agents.locked();
    let agent = &agents["sticky-owner"];
    assert!(agent.approval_guard.unwrap().answer.is_none());
    assert_eq!(old.check_agent(agent).unwrap_err().code, "agent_replaced");
}
