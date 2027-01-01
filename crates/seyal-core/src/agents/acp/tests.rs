#[cfg(test)]
use super::*;

#[test]
fn bundled_acp_edit_declarations_require_recorded_diff_paths() {
    for profile in [
        include_str!("../profiles/claude.toml"),
        include_str!("../profiles/codex.toml"),
        include_str!("../profiles/copilot.toml"),
        include_str!("../profiles/opencode.toml"),
    ] {
        assert!(!profile.contains("[drivers.acp.edit]"), "{profile}");
    }
}

#[test]
fn an_unknown_kind_keeps_diff_paths_private_until_edit_completion() {
    let mut driver = fixture("read line");
    driver.edit = Some(EditReport {
        event: "tool_call".into(),
        path_field: "/content/*/path".into(),
    });
    for (id, kind, status, reported) in [
        ("edit", "edit", "completed", true),
        ("read", "read", "completed", false),
        ("failed", "edit", "failed", false),
    ] {
        let mut update = json!({"sessionUpdate":"tool_call", "toolCallId":id,
            "content":[{"type":"diff", "path":"written.txt", "newText":"private"}]});
        assert!(driver.take_edit_paths(1, &mut update).paths.is_empty());
        assert!(update.get("content").is_none());
        let mut completed = json!({"sessionUpdate":"tool_call_update", "toolCallId":id,
            "kind":kind, "status":status});
        let edits = driver.take_edit_paths(1, &mut completed);
        assert_eq!(
            edits.paths,
            if reported {
                vec!["written.txt"]
            } else {
                vec![]
            }
        );
    }
}
#[test]
fn schema_is_the_pinned_official_v1_document() {
    let schema: Value = serde_json::from_str(include_str!("schema-v1.39.1.json")).unwrap();
    assert_eq!(schema["title"], "Agent Client Protocol");
    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    assert!(schema["$defs"]["InitializeRequest"].is_object());
    assert!(schema["$defs"]["PromptResponse"].is_object());
    assert!(schema["$defs"]["RequestPermissionRequest"].is_object());
}
#[test]
fn profile_argv_is_literal_bounded_and_takeover_pinned() {
    let good = Profile {
        command: vec!["bob".into(), "acp".into()],
        takeover: Some(vec!["bob".into(), "--resume".into(), "{session}".into()]),
        meta: HashMap::new(),
        permissions: vec![],
        edit: None,
    };
    assert!(good.validate().is_ok());
    let bad = Profile {
        command: vec!["bob".into()],
        takeover: Some(vec!["bob".into(), "--resume".into()]),
        meta: HashMap::new(),
        permissions: vec![],
        edit: None,
    };
    assert!(bad.validate().is_err());
    for takeover in [
        vec!["/bin/sh".into(), "-c".into(), "resume {session}".into()],
        vec!["{session}".into(), "--resume".into()],
        vec!["agent".into(), "--resume={session}".into()],
    ] {
        let unsafe_profile = Profile {
            takeover: Some(takeover),
            ..good.clone()
        };
        assert!(unsafe_profile.validate().is_err());
    }
}
#[test]
fn permission_decisions_bind_all_identity_and_exact_option_id() {
    let binding = Binding {
        run_id: "run-a".into(),
        connection_id: "conn-a".into(),
        session: "session-a".into(),
        provider_session: "provider-a".into(),
        generation: 3,
    };
    let request = PermissionRequest {
        binding: binding.clone(),
        request_id: json!(9),
        tool_call: json!({}),
        options: vec![PermissionOption {
            option_id: "allow-once".into(),
            name: "Allow once".into(),
            kind: "allow_once".into(),
        }],
    };
    let accepted = request.decision(Some("allow-once".into()));
    assert_eq!(request.accepted_option(&accepted), Some("allow-once"));
    let mut foreign = accepted.clone();
    foreign.binding.connection_id = "conn-b".into();
    assert_eq!(request.accepted_option(&foreign), None);
    let mut stale = accepted.clone();
    stale.binding.generation += 1;
    assert_eq!(request.accepted_option(&stale), None);
    let mut wrong = accepted;
    wrong.option_id = Some("allow-always".into());
    assert_eq!(request.accepted_option(&wrong), None);
}
#[test]
fn reader_rejects_oversize_and_malformed_messages() {
    let (tx, rx) = mpsc::sync_channel(2);
    read_messages(std::io::Cursor::new(vec![b'x'; MAX_MESSAGE + 2]), tx);
    assert!(matches!(rx.recv().unwrap(), Incoming::Failed(_)));
}

#[test]
fn reader_validates_rpc_shapes_and_rejects_fractional_ids() {
    assert!(valid_rpc_message(
        &json!({"jsonrpc":"2.0","id":1,"result":{}})
    ));
    assert!(valid_rpc_message(
        &json!({"jsonrpc":"2.0","method":"session/update","params":{}})
    ));
    assert!(!valid_rpc_message(
        &json!({"jsonrpc":"2.0","id":1,"result":{},"error":{}})
    ));
    assert!(!valid_rpc_message(
        &json!({"jsonrpc":"2.0","id":1.5,"result":{}})
    ));
    assert!(!valid_rpc_message(
        &json!({"jsonrpc":"2.0","method":"session/update","id":null,"params":{}})
    ));
}

#[test]
fn stale_or_duplicate_response_id_fails_the_handshake() {
    let d = fixture(
        "read line; printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":99,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{}}}'",
    );
    assert!(matches!(d.initialize(), Err(Error::Protocol(_))));
}

#[test]
fn cancel_while_permission_waits_returns_cancelled_without_approval() {
    let d = Arc::new(fixture(&format!(
        "{INIT} read prompt; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":77,\"method\":\"session/request_permission\",\"params\":{{\"sessionId\":\"fixture-session\",\"toolCall\":{{}},\"options\":[{{\"optionId\":\"allow-once\",\"name\":\"Allow once\",\"kind\":\"allow_once\"}}]}}}}'; read cancel; read decision; case $decision in *'\"outcome\":\"cancelled\"'*) ;; *) exit 8 ;; esac; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"cancelled\"}}}}'"
    )));
    d.initialize().unwrap();
    let sid = d.new_session("/").unwrap();
    let binding = Binding {
        run_id: "run-permission-cancel".into(),
        connection_id: "conn-permission-cancel".into(),
        session: sid.clone(),
        provider_session: sid.clone(),
        generation: 7,
    };
    let cancel = d.cancel_handle();
    let (seen_tx, seen_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let worker = d.clone();
    let join = thread::spawn(move || {
        worker.prompt(&binding, "hello", |event| {
            if let Event::PermissionRequest(request) = event {
                seen_tx.send(request).unwrap();
                release_rx.recv().unwrap();
                Ok(None)
            } else {
                Ok(None)
            }
        })
    });
    seen_rx
        .recv_timeout(std::time::Duration::from_secs(30)) // failure bound only
        .unwrap();
    cancel.cancel(&sid).unwrap();
    release_tx.send(()).unwrap();
    assert_eq!(join.join().unwrap().unwrap().stop_reason, "cancelled");
}

#[test]
fn child_that_stops_reading_stdin_is_killed_after_bounded_write() {
    let d = fixture(&format!("{INIT} while :; do :; done"));
    d.initialize().unwrap();
    let sid = d.new_session("/").unwrap();
    let binding = Binding {
        run_id: "run-stalled-writer".into(),
        connection_id: "conn-stalled-writer".into(),
        session: sid.clone(),
        provider_session: sid,
        generation: 1,
    };
    let prompt = "x".repeat(256 * 1024);
    assert!(matches!(
        d.prompt(&binding, &prompt, |_| Ok(None)),
        Err(Error::TimedOut)
    ));
    assert!(!d.process_is_running().unwrap());
}
#[test]
fn bounded_write_failure_kills_and_confirms_the_owned_process_group() {
    let d = fixture(&format!("{INIT} sleep 60 & wait"));
    d.initialize().unwrap();
    let sid = d.new_session("/").unwrap();
    let pgid = i32::try_from(d.process_id()).unwrap();
    let binding = Binding {
        run_id: "run-stalled-group".into(),
        connection_id: "conn-stalled-group".into(),
        session: sid.clone(),
        provider_session: sid,
        generation: 1,
    };
    let prompt = "x".repeat(256 * 1024);
    assert!(matches!(
        d.prompt(&binding, &prompt, |_| Ok(None)),
        Err(Error::TimedOut)
    ));
    assert!(!crate::platform::sys::group_exists(pgid));
}
#[test]
fn an_already_exited_group_is_confirmed_without_signalling_its_numeric_id() {
    let d = fixture("exit 0");
    for _ in 0..100 {
        if !d.process_is_running().unwrap() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(!d.process_is_running().unwrap());
    assert!(d.stop_and_confirm().is_ok());
}

fn fixture(script: &str) -> Driver {
    let profile = Profile {
        command: vec!["/bin/sh".into(), "-c".into(), script.into()],
        takeover: None,
        meta: HashMap::new(),
        permissions: vec![],
        edit: None,
    };
    Driver::spawn(&profile, "/", &HashMap::new(), &[]).unwrap()
}

#[test]
fn stderr_ring_redacts_split_lines_and_keeps_only_bounded_tail() {
    let mut ring = StderrRing::with_redactions(64, Vec::new());
    ring.push(b"api_");
    ring.push(b"key: credential-value\n");
    let excerpt = ring.excerpt();
    assert!(excerpt.contains("[redacted]"), "{excerpt}");
    assert!(!excerpt.contains("credential-value"));

    let mut small = StderrRing::with_redactions(4, Vec::new());
    small.push(b"abc");
    small.push(b"def");
    assert_eq!(small.bytes.len(), 4);
    assert_eq!(small.bytes.iter().copied().collect::<Vec<_>>(), b"cdef");

    let mut truncated = StderrRing::with_redactions(16, Vec::new());
    truncated.push(b"1234567890 api_");
    truncated.push(b"key: hidden-value");
    let truncated_excerpt = truncated.excerpt();
    assert!(
        !truncated_excerpt.contains("hidden-value"),
        "{truncated_excerpt}"
    );

    let mut custom = StderrRing::with_redactions(16, vec!["local-secret".into()]);
    custom.push(b"prefix local-");
    custom.push(b"secret suffix");
    assert!(!custom.excerpt().contains("local-secret"));
}

#[test]
fn stderr_drain_stops_without_waiting_for_an_inherited_open_pipe() {
    use std::os::unix::net::UnixStream;

    let (reader, _writer) = UnixStream::pair().unwrap();
    reader.set_nonblocking(true).unwrap();
    let ring = Arc::new(Mutex::new(StderrRing::with_redactions(
        STDERR_LIMIT,
        Vec::new(),
    )));
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    let drain = thread::spawn(move || {
        drain_stderr(reader, ring, thread_stop);
        let _ = tx.send(());
    });
    thread::sleep(std::time::Duration::from_millis(30));
    stop.store(true, Ordering::Release);
    rx.recv_timeout(std::time::Duration::from_millis(250))
        .expect("nonblocking stderr drain did not stop");
    drain.join().unwrap();
}

const INIT: &str = "read line; printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{}}}'; read line; printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"fixture-session\"}}';";
#[test]
fn initialization_advertises_no_client_capabilities() {
    let d = fixture(
        r#"read line; case $line in *'"clientCapabilities":{}'*) ;; *) exit 7 ;; esac; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{}}}'"#,
    );
    assert!(!d.initialize().unwrap().close);
}
#[test]
fn resume_is_capability_gated_and_does_not_replay_pre_response_updates() {
    let d = fixture(
        r#"read line; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{}}}}}'; read line; printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"provider-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"historical"}}}}'; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{}}'; read line; printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"provider-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"current"}}}}'; printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'"#,
    );
    let caps = d.initialize().unwrap();
    assert!(caps.resume);
    d.resume("provider-session", "/").unwrap();
    let binding = Binding {
        run_id: "run-resume".into(),
        connection_id: "connection-resume".into(),
        session: "acp-core-session".into(),
        provider_session: "provider-session".into(),
        generation: 2,
    };
    let mut chunks = Vec::new();
    d.prompt(&binding, "continue", |event| {
        if let Event::Update { update, .. } = event {
            chunks.push(
                update["content"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
        Ok(None)
    })
    .unwrap();
    assert_eq!(chunks, ["current"]);
}

#[test]
fn prompt_admission_is_signalled_after_the_request_is_written() {
    let d = fixture(&format!(
        "{INIT} read line; read cancel; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"cancelled\"}}}}'"
    ));
    d.initialize().unwrap();
    let sid = d.new_session("/").unwrap();
    let binding = Binding {
        run_id: "run-admit".into(),
        connection_id: "conn-admit".into(),
        session: sid.clone(),
        provider_session: sid.clone(),
        generation: 1,
    };
    let (tx, rx) = mpsc::sync_channel(1);
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    let worker = Arc::new(d);
    let cancel = worker.cancel_handle();
    let cloned = worker.clone();
    let join = thread::spawn(move || {
        let result = cloned.prompt_with_admission(
            &binding,
            "hello",
            || {
                let _ = tx.send(());
            },
            |_| Ok(None),
        );
        let _ = done_tx.send(result.is_ok());
    });
    rx.recv_timeout(std::time::Duration::from_secs(1)).unwrap();
    assert_eq!(
        done_rx.recv_timeout(std::time::Duration::from_millis(10)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    cancel.cancel(&sid).unwrap();
    assert!(
        done_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap()
    );
    join.join().unwrap();
}
#[test]
fn handshake_session_prompt_events_and_exact_permission_option() {
    let d = fixture(&format!(
        "{INIT} read line; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"fixture-session\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"ok\"}}}}}}}}'; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":99,\"method\":\"session/request_permission\",\"params\":{{\"sessionId\":\"fixture-session\",\"toolCall\":{{}},\"options\":[{{\"optionId\":\"allow-once\",\"name\":\"Allow once\",\"kind\":\"allow_once\"}},{{\"optionId\":\"deny\",\"name\":\"Deny\",\"kind\":\"reject_once\"}}]}}}}'; read decision; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"end_turn\"}}}}'"
    ));
    let caps = d.initialize().unwrap();
    assert!(!caps.load_session && !caps.resume && !caps.close);
    assert!(matches!(
        d.resume("fixture-session", "/"),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        d.load("fixture-session", "/"),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        d.close("fixture-session"),
        Err(Error::Unsupported(_))
    ));
    let sid = d.new_session("/").unwrap();
    assert_eq!(sid, "fixture-session");
    let binding = Binding {
        run_id: "run-1".into(),
        connection_id: "connection-1".into(),
        session: sid.clone(),
        provider_session: sid.clone(),
        generation: 4,
    };
    let mut seen = 0;
    let result = d
        .prompt(&binding, "hello", |event| match event {
            Event::Update { binding: b, update } => {
                assert_eq!(b, binding);
                assert_eq!(update["sessionUpdate"], "agent_message_chunk");
                seen += 1;
                Ok(None)
            }
            Event::PermissionRequest(request) => {
                assert_eq!(request.binding, binding);
                assert_eq!(request.options.len(), 2);
                seen += 1;
                Ok(Some(request.decision(Some("allow-once".into()))))
            }
            Event::UnknownUpdate { .. } => panic!("unexpected unknown update"),
        })
        .unwrap();
    assert_eq!(result.stop_reason, "end_turn");
    assert_eq!(seen, 2);
}
#[test]
fn foreign_session_update_is_a_protocol_error() {
    let d = fixture(&format!(
        "{INIT} read line; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"other-session\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\"}}}}}}'"
    ));
    d.initialize().unwrap();
    let sid = d.new_session("/").unwrap();
    let binding = Binding {
        run_id: "run-1".into(),
        connection_id: "connection-1".into(),
        session: sid,
        provider_session: "fixture-session".into(),
        generation: 1,
    };
    assert!(matches!(
        d.prompt(&binding, "hello", |_| Ok(None)),
        Err(Error::Protocol(_))
    ));
}

#[test]
fn only_exact_well_formed_prompt_error_is_classified_as_prompt_failed() {
    let matched = fixture(&format!(
        r#"{INIT} read line; printf '%s\n' '{{"jsonrpc":"2.0","id":3,"error":{{"code":-32603,"message":"private diagnostic"}}}}'"#
    ));
    matched.initialize().unwrap();
    let session = matched.new_session("/").unwrap();
    let binding = test_binding(session);
    assert!(matches!(
        matched.prompt(&binding, "hello", |_| Ok(None)),
        Err(Error::PromptFailed)
    ));

    let wrong_id = fixture(&format!(
        r#"{INIT} read line; printf '%s\n' '{{"jsonrpc":"2.0","id":44,"error":{{"code":-32603,"message":"private diagnostic"}}}}'"#
    ));
    wrong_id.initialize().unwrap();
    let session = wrong_id.new_session("/").unwrap();
    assert!(matches!(
        wrong_id.prompt(&test_binding(session), "hello", |_| Ok(None)),
        Err(Error::Protocol(_))
    ));

    let malformed = fixture(&format!(
        r#"{INIT} read line; printf '%s\n' '{{"jsonrpc":"2.0","id":3,"error":{{"code":"-32603","message":"private diagnostic"}}}}'"#
    ));
    malformed.initialize().unwrap();
    let session = malformed.new_session("/").unwrap();
    assert!(matches!(
        malformed.prompt(&test_binding(session), "hello", |_| Ok(None)),
        Err(Error::Protocol(_))
    ));

    let eof = fixture(&format!("{INIT} read line; exit 0"));
    eof.initialize().unwrap();
    let session = eof.new_session("/").unwrap();
    assert!(!matches!(
        eof.prompt(&test_binding(session), "hello", |_| Ok(None)),
        Err(Error::PromptFailed)
    ));
}

fn test_binding(session: String) -> Binding {
    Binding {
        run_id: "run-prompt-error".into(),
        connection_id: "connection-prompt-error".into(),
        session: session.clone(),
        provider_session: session,
        generation: 3,
    }
}

#[test]
fn cloned_cancel_handle_sends_notification_and_prompt_waits_for_terminal() {
    let d = Arc::new(fixture(&format!(
        "{INIT} read line; read cancel; printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"cancelled\"}}}}'"
    )));
    d.initialize().unwrap();
    let sid = d.new_session("/").unwrap();
    let cancel = d.cancel_handle();
    let binding = Binding {
        run_id: "run-1".into(),
        connection_id: "connection-1".into(),
        session: sid.clone(),
        provider_session: sid.clone(),
        generation: 1,
    };
    let (admitted_tx, admitted_rx) = mpsc::sync_channel(1);
    let worker = d.clone();
    let join = thread::spawn(move || {
        worker.prompt_with_admission(
            &binding,
            "hello",
            || {
                let _ = admitted_tx.send(());
            },
            |_| Ok(None),
        )
    });
    admitted_rx
        .recv_timeout(std::time::Duration::from_secs(1))
        .unwrap();
    cancel.cancel(&sid).unwrap();
    assert_eq!(join.join().unwrap().unwrap().stop_reason, "cancelled");
}
