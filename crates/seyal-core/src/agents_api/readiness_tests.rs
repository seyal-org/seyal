use super::*;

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
    let send = || -> Result<(), crate::proto::ErrorBody> {
        panic!("stale readiness allowed automatic input");
    };
    let denied = rt
        .submit_agent_input("review", &ready.session, ready.evidence, None, send)
        .unwrap_err();
    assert_eq!(denied.code, "not_ready");
    let current = rt.agent_state("review", Some(&ready.session)).unwrap();
    assert_eq!(current.lifecycle.0, State::Blocked);
}

#[test]
fn direct_sampling_retries_and_applies_the_queued_in_band_approval() {
    use std::{cell::Cell, sync::mpsc};

    let rt = Runtime::new();
    let script = r#"stty -echo; echo '>'; read trigger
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
        "name":"file-batch", "kind":"generic", "argv":["/bin/sh", "-c", "stty -echo; echo '>'; sleep 60"],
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
        at: Instant::now(),
        wait: None,
        screen_gen: intake.generation,
        set_aside: false,
        reply: None,
    };
    agent.record_report(report, true, false, None);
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
    batch.push_str(
        &json!({
            "token":token, "seq":1, "state":"blocked", "submission":stamp,
            "wait":{"kind":"approval"},
        })
        .to_string(),
    );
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
    assert_eq!(result["outcome"], "settled_after_activity");
    assert_eq!(result["submission"], stamp);
    assert_eq!(result["reply"]["text"], "complete");
    assert_eq!(
        screen_text(&session.snapshot().screen)
            .matches("received:one")
            .count(),
        1
    );
}

#[test]
fn unreadable_report_file_preserves_a_known_backlog_until_recovery() {
    let rt = Runtime::new();
    let started = rt.call("agent.start", json!({
        "name":"report-recovery", "kind":"generic", "argv":["/bin/sh", "-c", "stty -echo; echo '>'; sleep 60"],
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
    let before = PreSubmit::of(&session.snapshot());
    let stamp = rt
        .call("agent.prompt", json!({"agent":"tracked","text":"work"}))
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
    session.inject_output(b"\x1b[2J\x1b[H> ".to_vec());
    while screen_text(&session.snapshot().screen).contains("esc") {
        assert!(Instant::now() < deadline, "the prompt was not drawn again");
        session.wait_change(session.generation(), Duration::from_millis(50));
    }
    // The wait starts after the work is gone: it can know of it only from the shared record.
    let done = rt
        .await_submission("tracked", "work", &submission, &before, Some(10_000))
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
