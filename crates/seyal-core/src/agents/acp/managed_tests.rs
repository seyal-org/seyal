#[cfg(test)]
use super::managed_events::ErrorCompletion;
#[cfg(test)]
use super::*;

#[test]
fn prompt_failure_settlement_requires_the_full_current_binding() {
    let profile = super::super::Profile {
        command: vec!["/bin/sh".into(), "-c".into(), "sleep 60".into()],
        ..Default::default()
    };
    let driver = Arc::new(Driver::spawn(&profile, "/", &HashMap::new(), &[]).unwrap());
    let runtime = Runtime::new();
    let binding = Binding {
        run_id: "a4b7c8d9e0f112233445566778899abc".into(),
        connection_id: "connection-current".into(),
        session: "acp-current".into(),
        provider_session: "provider-current".into(),
        generation: 9,
    };
    let identity = Identity::new(binding.run_id.clone(), None);
    runtime.acp.lock().unwrap().by_run.insert(
        binding.run_id.clone(),
        Managed {
            name: "structured".into(),
            run: identity,
            session: binding.session.clone(),
            connection_id: binding.connection_id.clone(),
            pane_task: None,
            provider_session: binding.provider_session.clone(),
            cancel: driver.cancel_handle(),
            control: Arc::new(std::sync::Mutex::new(())),
            driver,
            generation: binding.generation,
            status: Status::Working,
            stop_reason: None,
            reply: "partial provider text".into(),
            reply_truncated: false,
            reply_message_id: Some("message-1".into()),
            seen_reply_message_ids: HashSet::from(["message-1".into()]),
            events: VecDeque::new(),
            updated_ms: 0,
        },
    );

    for stale in [
        Binding {
            generation: binding.generation - 1,
            ..binding.clone()
        },
        Binding {
            connection_id: "replacement-connection".into(),
            ..binding.clone()
        },
        Binding {
            session: "replacement-session".into(),
            ..binding.clone()
        },
        Binding {
            provider_session: "replacement-provider".into(),
            ..binding.clone()
        },
    ] {
        assert!(!runtime.settle_prompt_failed(&stale));
    }
    assert!(runtime.settle_prompt_failed(&binding));
    let registry = runtime.acp.lock().unwrap();
    let managed = &registry.by_run[&binding.run_id];
    assert_eq!(managed.status, Status::PromptFailed);
    assert!(managed.status.terminal());
    assert!(managed.status.submission_settled());
    assert!(!managed.status.can_prompt());
    assert_eq!(managed.stop_reason.as_deref(), Some("prompt_error"));
    assert!(managed.reply.is_empty());
    assert!(managed.reply_message_id.is_none());
    assert!(managed.seen_reply_message_ids.is_empty());
    drop(registry);
    assert!(!runtime.settle_prompt_failed(&binding));
}

#[test]
fn selected_permission_write_and_subject_revocation_share_the_grant_gate() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let runtime = Arc::new(Runtime::new());
    let issued = runtime
        .call(
            "token.issue",
            serde_json::json!({"label":"acp gate","kind":"agent","subject":"fixture","scopes":["read"],"ttl_secs":600}),
        )
        .unwrap();
    let token_id = issued["token_id"].as_str().unwrap().to_owned();
    let profile = super::super::Profile {
        command: vec!["/bin/sh".into(), "-c".into(), "sleep 60".into()],
        ..Default::default()
    };
    let driver = Arc::new(Driver::spawn(&profile, "/", &HashMap::new(), &[]).unwrap());
    let binding = Binding {
        run_id: "b4b7c8d9e0f112233445566778899abc".into(),
        connection_id: "connection-gate".into(),
        session: "acp-gate".into(),
        provider_session: "provider-gate".into(),
        generation: 1,
    };
    runtime.acp.lock().unwrap().by_run.insert(
        binding.run_id.clone(),
        Managed {
            name: "gate-test".into(),
            run: Identity::new(binding.run_id.clone(), None),
            session: binding.session.clone(),
            connection_id: binding.connection_id.clone(),
            pane_task: None,
            provider_session: binding.provider_session.clone(),
            cancel: driver.cancel_handle(),
            control: Arc::new(std::sync::Mutex::new(())),
            driver,
            generation: binding.generation,
            status: Status::Working,
            stop_reason: None,
            reply: String::new(),
            reply_truncated: false,
            reply_message_id: None,
            seen_reply_message_ids: HashSet::new(),
            events: VecDeque::new(),
            updated_ms: 0,
        },
    );
    let permit = PaneTaskGrant {
        token_id: token_id.clone(),
        pane: "pane-gate".into(),
        session: "parent-session".into(),
        parent: "parent".into(),
        parent_run: "parent-run".into(),
        kind: "fixture".into(),
        cwd: "/".into(),
        child_name: Some("gate-test".into()),
        task_id: Some("t1".into()),
    };
    let request = super::super::PermissionRequest {
        binding: binding.clone(),
        request_id: serde_json::json!(7),
        tool_call: serde_json::json!({}),
        options: vec![super::super::PermissionOption {
            option_id: "allow-once".into(),
            name: "Allow once".into(),
            kind: "allow_once".into(),
        }],
    };
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let write_rt = runtime.clone();
    let write_binding = binding.clone();
    let write = std::thread::spawn(move || {
        let mut selected = Some(request.decision(Some("allow-once".into())));
        let mut output = None;
        let mut emit = |decision: &Option<PermissionDecision>| {
            output = decision
                .as_ref()
                .and_then(|decision| decision.option_id.clone());
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            Ok(())
        };
        write_rt.write_acp_permission(
            &write_binding,
            Some(&permit),
            &request,
            &mut selected,
            &mut emit,
        )?;
        Ok::<_, Error>(output)
    });
    entered_rx.recv().unwrap();
    let revoked = Arc::new(AtomicBool::new(false));
    let revoke_rt = runtime.clone();
    let revoke_flag = revoked.clone();
    let revoke = std::thread::spawn(move || {
        revoke_rt
            .call(
                "token.revoke_subject",
                serde_json::json!({"subject":"fixture"}),
            )
            .unwrap();
        revoke_flag.store(true, Ordering::Release);
    });
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(!revoked.load(Ordering::Acquire));
    release_tx.send(()).unwrap();
    assert_eq!(
        write.join().unwrap().unwrap().as_deref(),
        Some("allow-once")
    );
    revoke.join().unwrap();
    assert!(!runtime.grant_alive(&token_id));
}

#[test]
fn cancel_requested_cannot_be_reopened_by_a_late_provider_result() {
    let runtime = Arc::new(Runtime::new());
    let profile = super::super::Profile {
        command: vec!["/bin/sh".into(), "-c".into(), "sleep 60".into()],
        ..Default::default()
    };
    let driver = Arc::new(Driver::spawn(&profile, "/", &HashMap::new(), &[]).unwrap());
    let binding = Binding {
        run_id: "c4b7c8d9e0f112233445566778899abc".into(),
        connection_id: "connection-cancelled".into(),
        session: "acp-cancelled".into(),
        provider_session: "provider-cancelled".into(),
        generation: 3,
    };
    runtime.acp.lock().unwrap().by_run.insert(
        binding.run_id.clone(),
        Managed {
            name: "cancelled-test".into(),
            run: Identity::new(binding.run_id.clone(), None),
            session: binding.session.clone(),
            connection_id: binding.connection_id.clone(),
            pane_task: None,
            provider_session: binding.provider_session.clone(),
            cancel: driver.cancel_handle(),
            control: Arc::new(std::sync::Mutex::new(())),
            driver: driver.clone(),
            generation: binding.generation,
            status: Status::CancelRequested,
            stop_reason: None,
            reply: "late result must be discarded".into(),
            reply_truncated: false,
            reply_message_id: Some("late-message".into()),
            seen_reply_message_ids: HashSet::from(["late-message".into()]),
            events: VecDeque::new(),
            updated_ms: 0,
        },
    );
    runtime.agents.locked().insert(
        "cancelled-test".into(),
        crate::agent::Agent {
            run: Identity::new(binding.run_id.clone(), None),
            name: "cancelled-test".into(),
            kind: "fixture".into(),
            pane: None,
            session: binding.session.clone(),
            unplaced_start: false,
            discovered_pgid: None,
            parent: None,
            role: None,
            lifetime: Default::default(),
            report: None,
            approval_guard: None,
            submission_generation: binding.generation,
            report_generation: 0,
            submission_report: None,
            submission_seq: 0,
            awaiting_reported_idle: false,
            reported_work: None,
            completion_emitted: false,
            turn_record: Default::default(),
            conversation: Default::default(),
            provider_session: Some(binding.provider_session.clone()),
            observed_provider_session: None,
            transcript: None,
            created: std::time::Instant::now(),
            state_since: std::time::Instant::now(),
            state_since_ms: crate::agents::now_ms(),
            observed_work_ended: None,
            last_state: crate::agent::State::Working,
            last_display_state: crate::agent::State::Working,
            last_wait: None,
            wait_since: std::time::Instant::now(),
        },
    );

    assert_eq!(
        runtime.publish_prompt_error("cancelled-test", &binding, "adapter_error"),
        ErrorCompletion::CancelRequested
    );
    assert!(runtime.finish_cancelled_acp_prompt("cancelled-test", &binding, &driver, None, true,));
    assert!(!runtime.settle_prompt_failed(&binding));
    let registry = runtime.acp.lock().unwrap();
    let managed = &registry.by_run[&binding.run_id];
    assert_eq!(managed.status, Status::StoppedCancelled);
    assert!(!managed.status.can_prompt());
    assert_eq!(managed.stop_reason.as_deref(), Some("cancelled"));
    assert!(managed.reply.is_empty());
    drop(registry);

    let retry_profile = super::super::Profile {
        command: vec!["/bin/sh".into(), "-c".into(), "sleep 60".into()],
        ..Default::default()
    };
    let retry_driver = Arc::new(Driver::spawn(&retry_profile, "/", &HashMap::new(), &[]).unwrap());
    {
        let mut registry = runtime.acp.lock().unwrap();
        let managed = registry.by_run.get_mut(&binding.run_id).unwrap();
        managed.driver = retry_driver;
        managed.status = Status::StopUnconfirmed;
    }
    runtime
        .close_acp(
            &serde_json::json!({"agent":"cancelled-test"}),
            Some(&binding.session),
        )
        .unwrap_or_else(|error| panic!("owner retry failed: {} {}", error.code, error.message));
    assert!(
        !runtime
            .acp
            .lock()
            .unwrap()
            .by_run
            .contains_key(&binding.run_id)
    );
}

#[test]
fn terminal_acp_receipt_serializes_next_prompt_admission() {
    let runtime = Arc::new(Runtime::new());
    let profile = super::super::Profile {
        command: vec!["/bin/sh".into(), "-c".into(), "sleep 60".into()],
        ..Default::default()
    };
    let driver = Arc::new(Driver::spawn(&profile, "/", &HashMap::new(), &[]).unwrap());
    let binding = Binding {
        run_id: "c4b7c8d9e0f112233445566778899abc".into(),
        connection_id: "connection-settlement".into(),
        session: "acp-settlement".into(),
        provider_session: "provider-settlement".into(),
        generation: 1,
    };
    let agent = crate::agent::Agent {
        run: Identity::new(binding.run_id.clone(), None),
        name: "settlement-test".into(),
        kind: "fixture".into(),
        pane: None,
        session: binding.session.clone(),
        unplaced_start: false,
        discovered_pgid: None,
        parent: None,
        role: None,
        lifetime: Default::default(),
        report: None,
        approval_guard: None,
        submission_generation: binding.generation,
        report_generation: 0,
        submission_report: None,
        submission_seq: 0,
        awaiting_reported_idle: false,
        reported_work: None,
        completion_emitted: false,
        turn_record: Default::default(),
        conversation: Default::default(),
        provider_session: Some(binding.provider_session.clone()),
        observed_provider_session: None,
        transcript: None,
        created: std::time::Instant::now(),
        state_since: std::time::Instant::now(),
        state_since_ms: crate::agents::now_ms(),
        observed_work_ended: None,
        last_state: crate::agent::State::Working,
        last_display_state: crate::agent::State::Working,
        last_wait: None,
        wait_since: std::time::Instant::now(),
    };
    runtime.register_run(&agent, "acp");
    runtime.record_acp_prompt(&binding.run_id, 1, "first");
    let control = Arc::new(std::sync::Mutex::new(()));
    let stop_driver = driver.clone();
    runtime.acp.lock().unwrap().by_run.insert(
        binding.run_id.clone(),
        Managed {
            name: agent.name.clone(),
            run: agent.run.clone(),
            session: binding.session.clone(),
            connection_id: binding.connection_id.clone(),
            pane_task: None,
            provider_session: binding.provider_session.clone(),
            cancel: driver.cancel_handle(),
            control: control.clone(),
            driver,
            generation: 1,
            status: Status::Working,
            stop_reason: None,
            reply: "first reply".into(),
            reply_truncated: false,
            reply_message_id: Some("first-message".into()),
            seen_reply_message_ids: HashSet::from(["first-message".into()]),
            events: VecDeque::new(),
            updated_ms: 0,
        },
    );
    runtime.agents.locked().insert(agent.name.clone(), agent);

    let held = control.lock().unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::sync_channel(1);
    let settle_runtime = Arc::clone(&runtime);
    let settle_binding = binding.clone();
    let settle = std::thread::spawn(move || {
        started_tx.send(()).unwrap();
        settle_runtime.publish_acp_turn(
            "settlement-test",
            &settle_binding,
            &super::super::TurnResult {
                stop_reason: "end_turn".into(),
            },
        )
    });
    started_rx.recv().unwrap();
    let prompt_runtime = Arc::clone(&runtime);
    let prompt_control = Arc::clone(&control);
    let prompt_binding = binding.clone();
    let (prompt_started_tx, prompt_started_rx) = std::sync::mpsc::sync_channel(1);
    let prompt = std::thread::spawn(move || {
        prompt_started_tx.send(()).unwrap();
        let _control = prompt_control.lock().unwrap();
        let mut registry = prompt_runtime.acp.lock().unwrap();
        let managed = registry.by_run.get_mut(&prompt_binding.run_id).unwrap();
        if !managed.status.can_prompt() {
            return false;
        }
        managed.generation = 2;
        managed.status = Status::Working;
        managed.reply.clear();
        drop(registry);
        prompt_runtime.record_acp_prompt(&prompt_binding.run_id, 2, "second");
        true
    });
    prompt_started_rx.recv().unwrap();
    assert_eq!(
        runtime.acp.lock().unwrap().by_run[&binding.run_id].status,
        Status::Working
    );
    drop(held);
    assert!(matches!(
        settle.join().unwrap(),
        managed_events::TurnCompletion::Published
    ));
    let claimed_during_release = prompt.join().unwrap();

    // This mirrors prompt_acp's control-gated state transition. A premature second turn sees
    // Working and is refused; after the receipt is complete, the next attempt may start.
    let claim_next = || {
        let _control = control.lock().unwrap();
        let mut registry = runtime.acp.lock().unwrap();
        let managed = registry.by_run.get_mut(&binding.run_id).unwrap();
        if !managed.status.can_prompt() {
            return false;
        }
        managed.generation = 2;
        managed.status = Status::Working;
        managed.reply.clear();
        drop(registry);
        runtime.record_acp_prompt(&binding.run_id, 2, "second");
        true
    };
    assert!(claimed_during_release || claim_next());
    let timeline = runtime
        .call("run.timeline", serde_json::json!({"run_id":binding.run_id}))
        .unwrap();
    let items = timeline["items"].as_array().unwrap();
    let ended = items
        .iter()
        .position(|event| event["kind"] == "turn_ended" && event["data"]["generation"] == 1)
        .unwrap();
    let next_prompt = items
        .iter()
        .position(|event| event["kind"] == "prompt" && event["data"]["generation"] == 2)
        .unwrap();
    assert!(ended < next_prompt, "{timeline}");

    let next_binding = Binding {
        generation: 2,
        ..binding.clone()
    };
    let held = control.lock().unwrap();
    assert_eq!(
        runtime.publish_prompt_error_locked("settlement-test", &next_binding, "adapter_error"),
        ErrorCompletion::Published
    );
    assert_eq!(
        runtime.publish_prompt_error_locked("settlement-test", &next_binding, "adapter_error"),
        ErrorCompletion::Ignore
    );
    assert_eq!(
        runtime.acp.lock().unwrap().by_run[&binding.run_id].status,
        Status::AdapterError
    );
    drop(held);
    stop_driver.stop_and_confirm().unwrap();
    runtime.confirm_stopped(&binding.run_id);
    let timeline = runtime
        .call("run.timeline", serde_json::json!({"run_id":binding.run_id}))
        .unwrap();
    assert!(timeline["items"].as_array().unwrap().iter().any(|event| {
        event["kind"] == "turn_ended"
            && event["data"]["generation"] == 2
            && event["data"]["stop_reason"] == "adapter_error"
    }));
    assert_eq!(
        timeline["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| { event["kind"] == "turn_ended" && event["data"]["generation"] == 2 })
            .count(),
        1,
        "an admission error and its worker callback share one receipt"
    );
}

#[test]
fn acp_state_probe_releases_the_registries_and_rechecks_the_binding() {
    let runtime = Runtime::new();
    let started = runtime
        .call(
            "agent.start",
            json!({
                "name":"probing","kind":"generic","argv":["/bin/sh","-c","read line"]
            }),
        )
        .unwrap();
    // Keep the supervisor from running a second probe while this one is staged.
    runtime
        .adoption_pending
        .store(true, std::sync::atomic::Ordering::Release);
    let run_id = started["run_id"].as_str().unwrap();
    let session = started["session"].as_str().unwrap();
    let profile = super::super::Profile {
        command: vec!["/bin/sh".into(), "-c".into(), "sleep 60".into()],
        ..Default::default()
    };
    let driver = Arc::new(Driver::spawn(&profile, "/", &HashMap::new(), &[]).unwrap());
    runtime.acp.lock().unwrap().by_run.insert(
        run_id.into(),
        Managed {
            name: "probing".into(),
            run: Identity::new(run_id.into(), None),
            session: session.into(),
            connection_id: "original-connection".into(),
            pane_task: None,
            provider_session: "provider".into(),
            cancel: driver.cancel_handle(),
            control: Arc::default(),
            driver: driver.clone(),
            generation: 0,
            status: Status::Working,
            stop_reason: None,
            reply: String::new(),
            reply_truncated: false,
            reply_message_id: None,
            seen_reply_message_ids: HashSet::new(),
            events: VecDeque::new(),
            updated_ms: 0,
        },
    );
    let holders = Arc::strong_count(&driver);
    let child = driver.transport.child.lock().unwrap();
    std::thread::scope(|threads| {
        let probe = threads.spawn(|| runtime.publish_acp_state("probing", session));
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while Arc::strong_count(&driver) == holders && Instant::now() < deadline {
            std::thread::yield_now();
        }
        let probing = Arc::strong_count(&driver) > holders;
        if probing {
            // This update must complete with the child lock still held.
            let _agents = runtime.agents.locked();
            runtime
                .acp
                .lock()
                .unwrap()
                .by_run
                .get_mut(run_id)
                .unwrap()
                .connection_id = "replacement-connection".into();
        }
        drop(child);
        let published = probe.join().unwrap();
        assert!(
            probing,
            "the probe did not release the registries before waiting on the child"
        );
        assert!(!published, "a superseded binding was published");
    });
}
