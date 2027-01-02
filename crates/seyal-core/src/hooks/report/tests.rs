use super::super::tests::{CLAUDE, KINDS, prof};
use super::super::*;
use super::*;
use crate::agents::manifest::HookWait;

fn report_fits(r: &Value) -> bool {
    seyal_protocol::frame::check_request("pane.report", r).is_ok()
}

/// What the daemon answers a hook's `needs` question, as the hook process reads it.
fn needs_of(profile: &HookProfile, event: &str) -> Option<Needs> {
    serde_json::from_value(needs_answer(profile, event)).ok()
}

#[test]
fn a_hook_report_is_always_one_control_frame_and_keeps_what_the_rule_reads() {
    let profile = prof(CLAUDE).unwrap();
    let mut payload = serde_json::Map::new();
    for i in 0..40 {
        payload.insert(format!("z{i:02}"), json!("é".repeat(5000)));
    }
    payload.insert("notification_type".into(), json!("permission_prompt"));
    payload.insert("message".into(), json!("Allow Edit?"));
    payload.insert("last_assistant_message".into(), json!("r".repeat(8000)));
    let payload = Value::Object(payload);
    assert!(bound_fields(&payload).to_string().len() > 64 * 1024);
    let needed = || needs_of(&profile, "Stop");
    let report = hook_report("p1", CLAUDE, "Stop", &payload, needed).unwrap();
    assert!(report_fits(&report));
    let sent = &report["hook"]["fields"];
    assert_eq!(sent["last_assistant_message"], "r".repeat(8000));
    assert_eq!(sent, &json!({"last_assistant_message":"r".repeat(8000)}));
    let m = map_event(&profile, "Stop", sent).unwrap();
    assert_eq!(m.reply.as_deref().map(str::len), Some(8000));

    // A needed field that is too big alone is cut rather than dropping the report.
    let huge = json!({"a": "x".repeat(30_000), "b": "y".repeat(30_000), "c": "z".repeat(30_000)});
    let report = hook_report("p1", CLAUDE, "Stop", &huge, || {
        Some(Needs {
            revision: None,
            digest: None,
            digest_envelope: None,
            edit: None,
            submit_metadata: None,
            submit_match_digests: false,
            legacy_matched: Vec::new(),
            fields: vec!["a".into(), "b".into(), "c".into()],
            matched: Some(Vec::new()),
            background: None,
            exact: Vec::new(),
        })
    })
    .unwrap();
    assert!(report_fits(&report));
    assert!(report["hook"]["fields"]["a"].as_str().unwrap().len() > 1000);

    // Small payloads receive the same projection and still retain a declared reply.
    let small = json!({"message": "hi", "last_assistant_message":"hello"});
    let report = hook_report("p1", CLAUDE, "Stop", &small, needed).unwrap();
    assert_eq!(
        report["hook"]["fields"],
        json!({"last_assistant_message":"hello"})
    );

    // Nothing fits an event name that is itself over the frame.
    assert_eq!(
        hook_report("p1", CLAUDE, &"e".repeat(70_000), &small, || None),
        Err(NotReported::NameTooLong)
    );
}

/// What the daemon maps a sent report by: only the fields the event's rules read.
fn daemon_view(profile: &HookProfile, event: &str, sent: &Value) -> Value {
    Value::Object(bound_named(sent, &fields_read(profile, event)))
}

#[test]
fn a_field_the_rule_reads_is_kept_past_the_forwarded_field_cap() {
    let profile = prof(CLAUDE).unwrap();
    let mut payload = serde_json::Map::new();
    // Forty short fields that sort before the one the rule reads: past the cap of 32.
    for i in 0..40 {
        payload.insert(format!("a{i:02}"), json!("x"));
    }
    payload.insert("notification_type".into(), json!("elicitation_dialog"));
    let payload = Value::Object(payload);
    assert!(!bounded(&payload).1, "the generic bound leaves fields out");
    assert!(bound_fields(&payload).get("notification_type").is_none());
    let mut asked = false;
    let report = hook_report("p1", CLAUDE, "Notification", &payload, || {
        asked = true;
        needs_of(&profile, "Notification")
    })
    .unwrap();
    assert!(
        asked,
        "a payload past the field cap asks what the rule reads"
    );
    assert!(report_fits(&report));
    let sent = &report["hook"]["fields"];
    assert_eq!(sent["notification_type"], "elicitation_dialog");
    let m = map_event(
        &profile,
        "Notification",
        &daemon_view(&profile, "Notification", sent),
    )
    .unwrap();
    assert_eq!(m.state, State::Blocked);
    assert_eq!(m.wait.unwrap()["kind"], "input");
}

#[test]
fn running_tasks_listed_after_many_finished_ones_still_count_as_background_work() {
    let profile = prof(CLAUDE).unwrap();
    let mut tasks: Vec<Value> = (0..100)
        .map(|i| json!({"type": "bash", "status": "completed", "description": format!("old {i}")}))
        .collect();
    tasks.push(json!({"type": "monitor", "status": "running", "description": "tail -f log"}));
    let payload = json!({"background_tasks": tasks});
    let forwarded = bound_fields(&payload);
    assert_eq!(
        forwarded["background_tasks"].as_array().unwrap().len(),
        1,
        "finished entries are left out before the cap"
    );
    let report = hook_report("p1", CLAUDE, "Stop", &payload, || {
        needs_of(&profile, "Stop")
    })
    .unwrap();
    let sent = &report["hook"]["fields"];
    let w = map_event(&profile, "Stop", &daemon_view(&profile, "Stop", sent))
        .unwrap()
        .wait
        .unwrap();
    assert_eq!(
        (w["kind"].as_str(), w["background"]["count"].as_u64()),
        (Some("background"), Some(1))
    );
    assert_eq!(w["detail"], "tail -f log");
    // More running tasks than the cap: the 32 kept are all running ones.
    let many: Vec<Value> = (0..40)
        .map(|_| json!({"type": "bash", "status": "completed"}))
        .chain((0..40).map(|_| json!({"type": "bash", "status": "running"})))
        .collect();
    let kept = bound_fields(&json!({"background_tasks": many}));
    let kept = kept["background_tasks"].as_array().unwrap();
    assert_eq!(kept.len(), MAX_TASKS);
    assert!(kept.iter().all(|t| t["status"] == "running"));
}

#[test]
fn a_needed_task_list_keeps_a_running_task_when_the_report_is_cut() {
    let profile = prof(CLAUDE).unwrap();
    // Control characters are escaped six bytes each: far over one frame once serialized.
    let wide = "\u{1}".repeat(MAX_TASK_TEXT);
    let tasks: Vec<Value> = (0..MAX_TASKS)
        .map(|_| json!({"type": "bash", "status": "running", "description": wide, "summary": wide}))
        .collect();
    let payload = json!({"background_tasks": tasks,
        "last_assistant_message": "\u{1}".repeat(MAX_TEXT),
        "transcript_path": "\u{1}".repeat(MAX_TEXT)});
    let report = hook_report("p1", CLAUDE, "Stop", &payload, || {
        needs_of(&profile, "Stop")
    })
    .unwrap();
    assert!(report_fits(&report));
    let sent = &report["hook"]["fields"];
    assert_eq!(
        sent["background_tasks"].as_array().unwrap().len(),
        MAX_TASKS,
        "no unfinished task is dropped"
    );
    let m = map_event(&profile, "Stop", &daemon_view(&profile, "Stop", sent)).unwrap();
    let w = m.wait.unwrap();
    assert_eq!(
        (w["kind"].as_str(), w["background"]["count"].as_u64()),
        (Some("background"), Some(MAX_TASKS as u64))
    );
    assert!(
        sent.get("transcript_path").is_none(),
        "a path is whole or absent: {sent}"
    );
}

#[test]
fn the_daemon_maps_from_the_named_fields_alone_as_from_the_whole_payload() {
    let payloads = [
        json!({"notification_type": "permission_prompt", "message": "m", "transcript_path": "/t"}),
        json!({"notification_type": "elicitation_dialog"}),
        json!({"notification_type": "idle_prompt"}),
        json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
        json!({"background_tasks": [{"type": "bash", "status": "running", "description": "d"}],
            "last_assistant_message": "done"}),
        json!({"error_details": "429", "error": "rate_limit"}),
        json!({}),
    ];
    for agent in KINDS {
        let profile = prof(agent).unwrap();
        for event in profile.events.iter().map(|e| e.event.as_str()) {
            for p in &payloads {
                assert_eq!(
                    map_event(&profile, event, &daemon_view(&profile, event, p)),
                    map_event(&profile, event, p),
                    "{agent} {event} {p}"
                );
            }
        }
    }
}

#[test]
fn the_fields_a_profile_reads_for_an_event_are_listed_once() {
    let profile = prof(CLAUDE).unwrap();
    let got = fields_read(&profile, "Stop");
    assert!(got.contains(&"transcript_path".to_string()));
    let mut unique = got.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), got.len());
    assert_eq!(
        fields_read(&profile, "NoSuchEvent"),
        vec!["transcript_path".to_string(), "session_id".to_string()]
    );
}

#[test]
fn the_needs_answer_says_which_fields_are_compared_and_which_go_whole() {
    let profile = prof(CLAUDE).unwrap();
    let needs = needs_of(&profile, "Notification").unwrap();
    assert!(needs.fields.contains(&"notification_type".to_string()));
    assert!(
        needs
            .matched
            .as_ref()
            .unwrap()
            .contains(&"notification_type".to_string())
    );
    assert_eq!(needs.exact, ["transcript_path", "session_id"]);
    // An answer from a daemon that does not name roles: every needed field counts as compared.
    let older: Needs = serde_json::from_value(json!({"applied": false, "needs": ["a"]})).unwrap();
    assert_eq!((older.fields.len(), older.matched), (1, None));
}

#[test]
fn correlated_submit_is_digested_before_any_payload_is_forwarded() {
    use crate::agents::manifest::{HookCorrelation, HookEvent};
    let profile = HookProfile {
        settings: vec![".fixture".into(), "hooks.json".into()],
        events: vec![
            HookEvent {
                event: "UserPromptSubmit".into(),
                report: "hook".into(),
            },
            HookEvent {
                event: "Stop".into(),
                report: "hook".into(),
            },
        ],
        shared_server: None,
        correlation: Some(HookCorrelation {
            submit_event: "UserPromptSubmit".into(),
            stop_event: "Stop".into(),
            session_field: "session_id".into(),
            submit_key_field: "prompt_id".into(),
            prompt_field: "prompt".into(),
            reply_field: "last_assistant_message".into(),
            prompt_envelope: None,
        }),
        ..HookProfile::default()
    };
    let prompt = "a unique managed task body";
    let payload = json!({"prompt":prompt, "session_id":"provider-session", "prompt_id":"p1"});
    let mut requests = Vec::new();
    let mut call = |request: Value| -> Result<Value, crate::client::ClientError> {
        if request["hook"]["needs"] == true {
            return Ok(needs_answer(&profile, "UserPromptSubmit"));
        }
        requests.push(request);
        Ok(json!({"applied":false}))
    };
    send_hook_report(
        "pane-1",
        "fixture-agent",
        "UserPromptSubmit",
        &payload,
        &mut call,
        &|| true,
    )
    .unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0]["hook"]["fields"]["prompt"],
        crate::work::sha256_hex(prompt.as_bytes())
    );
    assert_ne!(requests[0]["hook"]["fields"]["prompt"], prompt);
    assert_eq!(requests[0]["hook"]["revision"], profile_revision(&profile));
    assert_eq!(requests[0]["hook"]["fields"]["prompt_id"], "p1");
}

#[test]
fn claude_prompt_wrapper_is_stripped_once_before_digest_and_malformed_data_is_refused() {
    let mut profile = prof(CLAUDE).unwrap();
    profile.correlation.as_mut().unwrap().prompt_envelope = Some("pasted_content_v1".into());
    let prompt = "Task t1 from lead.\n\nTask:\nReply only pong. No tools.";
    let payload = json!({
        "prompt": format!("\n\n<pasted_content id=\"767c\">\n{prompt}\n</pasted_content id=\"767c\">\n"),
        "session_id":"provider-session", "prompt_id":"p1"
    });
    let mut requests = Vec::new();
    let mut call = |request: Value| -> Result<Value, crate::client::ClientError> {
        if request["hook"]["needs"] == true {
            return Ok(needs_answer(&profile, "UserPromptSubmit"));
        }
        requests.push(request);
        Ok(json!({"applied":false}))
    };
    send_hook_report(
        "p1",
        CLAUDE,
        "UserPromptSubmit",
        &payload,
        &mut call,
        &|| true,
    )
    .unwrap();
    assert_eq!(
        requests[0]["hook"]["fields"]["prompt"],
        crate::work::sha256_hex(prompt.as_bytes())
    );

    let malformed = json!({
        "prompt":"\n\n<pasted_content id=\"767c\">\nfirst\n</pasted_content id=\"1234\">\n",
        "session_id":"provider-session", "prompt_id":"p2"
    });
    let mut sent = Vec::new();
    let mut refuse = |request: Value| -> Result<Value, crate::client::ClientError> {
        if request["hook"]["needs"] == true {
            return Ok(needs_answer(&profile, "UserPromptSubmit"));
        }
        sent.push(request);
        Ok(json!({"applied":false}))
    };
    send_hook_report(
        "p1",
        CLAUDE,
        "UserPromptSubmit",
        &malformed,
        &mut refuse,
        &|| true,
    )
    .unwrap();
    let multiple = json!({
        "prompt":"\n\n<pasted_content id=\"767c\">\nfirst\n</pasted_content id=\"767c\">\n\n<pasted_content id=\"1234\">\nsecond\n</pasted_content id=\"1234\">\n",
        "session_id":"provider-session", "prompt_id":"p4"
    });
    send_hook_report(
        "p1",
        CLAUDE,
        "UserPromptSubmit",
        &multiple,
        &mut refuse,
        &|| true,
    )
    .unwrap();
    assert_eq!(sent.len(), 2);
    assert!(
        sent.iter()
            .all(|request| request["hook"]["fields"]["prompt"].is_null())
    );
    assert!(
        !sent
            .iter()
            .any(|request| request.to_string().contains("first"))
    );
    assert!(
        !sent
            .iter()
            .any(|request| request.to_string().contains("second"))
    );

    let bare = json!({
        "prompt":"single-line task t1", "session_id":"provider-session", "prompt_id":"p3"
    });
    let mut single = Vec::new();
    let mut send_single = |request: Value| -> Result<Value, crate::client::ClientError> {
        if request["hook"]["needs"] == true {
            return Ok(needs_answer(&profile, "UserPromptSubmit"));
        }
        single.push(request);
        Ok(json!({"applied":false}))
    };
    send_hook_report(
        "p1",
        CLAUDE,
        "UserPromptSubmit",
        &bare,
        &mut send_single,
        &|| true,
    )
    .unwrap();
    assert_eq!(
        single[0]["hook"]["fields"]["prompt"],
        crate::work::sha256_hex(b"single-line task t1")
    );
}

#[test]
fn a_failed_needs_probe_never_sends_the_raw_payload() {
    use crate::client::ClientError;
    let payload = json!({"prompt":"never forward this text", "session_id":"s", "turn_id":"t"});
    let mut sent = 0;
    let mut call = |request: Value| -> Result<Value, ClientError> {
        if request["hook"]["needs"] == true {
            return Err(ClientError::Link("offline".into()));
        }
        sent += 1;
        Ok(json!({"applied":true}))
    };
    assert!(matches!(
        send_hook_report(
            "pane",
            "other-fixture",
            "UserPromptSubmit",
            &payload,
            &mut call,
            &|| true
        ),
        Err(SendFailure::Call(ClientError::Link(_)))
    ));
    assert_eq!(sent, 0);
}

#[test]
fn metadata_only_declared_events_keep_only_normalized_scalar_receipts() {
    let profile = HookProfile {
        events: vec![crate::agents::manifest::HookEvent {
            event: "SessionStart".into(),
            report: "hook".into(),
        }],
        ..HookProfile::default()
    };
    let names = fields_read(&profile, "SessionStart");
    assert!(names.contains(&"cwd".into()));
    assert!(names.contains(&"tool_input.path".into()));
    assert!(names.contains(&"push_remote".into()));
    assert!(!names.contains(&"tool_input".into()));
    assert!(fields_read(&profile, "Unknown").is_empty());
    let fields = json!({"cwd":"/work","tool_input.path":"src/a.rs",
        "tool_input":{"command":"never retained","path":"/raw"},"command":"never retained"});
    let kept = Value::Object(bound_named(&fields, &names));
    assert_eq!(kept["cwd"], "/work");
    assert_eq!(kept["tool_input.path"], "src/a.rs");
    assert!(kept.get("tool_input").is_none());
    assert!(kept.get("command").is_none());
}

/// `Stop` rules competing for one report: two on `when` fields (`mode`, whose configured value a
/// shortened longer value could equal, and `phase`), one on `kind` that fails, then a stop that may
/// leave background work. Every rule names large text to show.
fn competing_profile() -> HookProfile {
    use crate::agents::manifest::{HookEvent, HookRule, HookWhen};
    let when = |field: &str, value: String| {
        Some(HookWhen {
            field: field.into(),
            values: vec![value.into()],
        })
    };
    let rule = |when, out| HookRule {
        event: "Stop".into(),
        when,
        out,
    };
    HookProfile {
        shape: Default::default(),
        matcher_events: vec![],
        plugin: None,
        opt_in_events: None,
        shared_server: None,
        correlation: None,
        edit: None,
        prompt_submit_events: Vec::new(),
        legacy_omit_field: None,
        settings: vec![".competing".into(), "hooks.json".into()],
        events: vec![HookEvent {
            event: "Stop".into(),
            report: "hook".into(),
        }],
        rules: vec![
            rule(
                when("mode", "p".repeat(128)),
                HookOut::Blocked {
                    wait: HookWait::Approval,
                    detail: Some("tool".into()),
                },
            ),
            rule(
                when("phase", "ask".into()),
                HookOut::Blocked {
                    wait: HookWait::Input,
                    detail: Some("question".into()),
                },
            ),
            rule(
                when("kind", "error".into()),
                HookOut::Failed {
                    fields: vec!["error".into(), "message".into()],
                },
            ),
            rule(
                None,
                HookOut::Idle {
                    background: Some("jobs".into()),
                    reply: Some("final".into()),
                },
            ),
        ],
        transcript_field: Some("transcript".into()),
        session_field: None,
    }
}

fn competing_payload(mode: String, phase: String, kind: String) -> Value {
    let jobs: Vec<Value> = (0..8)
        .map(|i| {
            json!({"type": "bash", "status": "running",
                "description": format!("{i}{}", "d".repeat(200)), "summary": "s".repeat(200)})
        })
        .collect();
    json!({
        "mode": mode, "phase": phase, "kind": kind,
        "tool": "t".repeat(1500), "question": "q".repeat(1500), "error": "e".repeat(1500),
        "message": "\u{1}".repeat(200), "final": "r".repeat(1500),
        "transcript": format!("/t/{}", "a".repeat(1000)), "jobs": jobs,
    })
}

/// What decides an event: the state, the wait kind and the background count (not shown text).
fn outcome(m: Option<Mapped>) -> Option<(State, Option<String>, Option<u64>)> {
    m.map(|m| {
        let w = m.wait.unwrap_or(Value::Null);
        (
            m.state,
            w["kind"].as_str().map(str::to_owned),
            w["background"]["count"].as_u64(),
        )
    })
}

#[test]
fn cutting_a_report_never_changes_the_rule_it_selects_or_hides_running_work() {
    let profile = competing_profile();
    let needs = needs_of(&profile, "Stop").unwrap();
    let cases = [
        // `mode` is longer than any configured value, but halving it twice would equal one.
        (
            competing_payload("p".repeat(512), "x".repeat(300), "\u{1}error".into()),
            (State::Idle, Some("background"), Some(8)),
        ),
        (
            competing_payload("p".repeat(512), "ask".into(), "\u{1}error".into()),
            (State::Blocked, Some("input"), None),
        ),
        (
            competing_payload("p".repeat(128), "ask".into(), "error".into()),
            (State::Blocked, Some("approval"), None),
        ),
        (
            competing_payload("p".repeat(512), "x".repeat(300), "error".into()),
            (State::Failed, Some("error"), None),
        ),
    ];
    for (payload, (state, wait, count)) in cases {
        let whole = bound_named(&payload, &needs.fields);
        let full = outcome(map_event(&profile, "Stop", &Value::Object(whole.clone())));
        assert_eq!(
            full,
            Some((state, wait.map(str::to_owned), count)),
            "{payload}"
        );
        let (mut sent, mut refused) = (0, 0);
        for budget in (20..=12_000).step_by(100) {
            let small = |m: &Map<String, Value>| serde_json::to_string(m).unwrap().len() <= budget;
            let mut kept = whole.clone();
            if !report::fit(&mut kept, &needs, small) {
                refused += 1;
                continue;
            }
            sent += 1;
            assert!(small(&kept), "{budget}");
            let cut = outcome(map_event(&profile, "Stop", &Value::Object(kept.clone())));
            assert_eq!(cut, full, "budget {budget}: {kept:?}");
            for field in ["mode", "phase", "kind"] {
                let original = &payload[field];
                if crate::agents::manifest::when_value_ok(original.as_str().unwrap()) {
                    assert_eq!(kept.get(field), Some(original), "{field} at {budget}");
                } else {
                    assert!(
                        kept.get(field).is_none_or(|v| v == original),
                        "{field} is whole or absent at {budget}"
                    );
                }
            }
            assert!(
                kept.get("transcript")
                    .is_none_or(|t| *t == payload["transcript"]),
                "the path is whole or absent at {budget}"
            );
            if count.is_some() {
                assert_eq!(kept["jobs"].as_array().unwrap().len(), 8, "{budget}");
            }
        }
        assert!(sent > 0 && refused > 0, "sent {sent}, refused {refused}");
    }
}

#[test]
fn an_answer_without_roles_never_shortens_a_needed_text() {
    let profile = competing_profile();
    let mut needs = needs_of(&profile, "Stop").unwrap();
    needs.matched = None;
    needs.exact.clear();
    let payload = competing_payload("p".repeat(512), "x".repeat(300), "error".into());
    let whole = bound_named(&payload, &needs.fields);
    let full = outcome(map_event(&profile, "Stop", &Value::Object(whole.clone())));
    for budget in (20..=12_000).step_by(100) {
        let mut kept = whole.clone();
        if report::fit(&mut kept, &needs, |m| {
            serde_json::to_string(m).unwrap().len() <= budget
        }) {
            for (name, value) in &kept {
                if let Some(text) = value.as_str() {
                    assert_eq!(
                        Some(text),
                        payload[name.as_str()].as_str(),
                        "{name} at {budget}"
                    );
                }
            }
            let cut = outcome(map_event(&profile, "Stop", &Value::Object(kept)));
            assert_eq!(cut, full, "{budget}");
        }
    }
}

#[test]
fn the_largest_valid_profile_always_fits_one_report() {
    use crate::agents::manifest::{HookEvent, HookRule, HookWhen};
    // 64 rules, each comparing its own 64-byte field with a 256-byte value that escapes to twice
    // its length, and each naming its own background list.
    let name = |prefix: char, i: usize| format!("{prefix}{i:02}{}", "x".repeat(61));
    let value = "\"".repeat(256);
    let rules: Vec<HookRule> = (0..64)
        .map(|i| HookRule {
            event: "Stop".into(),
            when: Some(HookWhen {
                field: name('w', i),
                values: vec![value.clone().into()],
            }),
            out: HookOut::Idle {
                background: Some(name('b', i)),
                reply: None,
            },
        })
        .collect();
    let profile = HookProfile {
        shape: Default::default(),
        matcher_events: vec![],
        plugin: None,
        opt_in_events: None,
        shared_server: None,
        correlation: None,
        edit: None,
        prompt_submit_events: Vec::new(),
        legacy_omit_field: None,
        settings: vec![".largest".into(), "hooks.json".into()],
        events: vec![HookEvent {
            event: "Stop".into(),
            report: "hook".into(),
        }],
        rules,
        transcript_field: None,
        session_field: None,
    };
    let tasks: Vec<Value> = (0..MAX_TASKS)
        .map(|_| json!({"type": "bash", "status": "running"}))
        .collect();
    let mut payload = serde_json::Map::new();
    for i in 0..64 {
        // Every compared value could match; only the last one does.
        let v = if i == 63 {
            value.clone()
        } else {
            format!("{}'", "\"".repeat(255))
        };
        payload.insert(name('w', i), json!(v));
        payload.insert(name('b', i), json!(tasks));
    }
    let payload = Value::Object(payload);
    let report = hook_report("p1", "largest", "Stop", &payload, || {
        needs_of(&profile, "Stop")
    })
    .unwrap();
    assert!(report_fits(&report));
    let sent = &report["hook"]["fields"];
    for i in 0..64 {
        let (w, b) = (name('w', i), name('b', i));
        assert_eq!(
            sent[w.as_str()],
            payload[w.as_str()],
            "compared value {i} unchanged"
        );
        assert_eq!(
            sent[b.as_str()].as_array().map(Vec::len),
            Some(MAX_TASKS),
            "every task of list {i}"
        );
    }
    let w = map_event(&profile, "Stop", &daemon_view(&profile, "Stop", sent))
        .unwrap()
        .wait
        .unwrap();
    assert_eq!(w["background"]["count"].as_u64(), Some(MAX_TASKS as u64));
}

#[test]
fn an_event_that_cannot_be_cut_without_changing_its_meaning_is_not_reported() {
    // More compared values that could each match than one frame holds.
    let names: Vec<String> = (0..300).map(|i| format!("f{i:03}")).collect();
    let payload = Value::Object(
        names
            .iter()
            .map(|n| (n.clone(), json!("v".repeat(256))))
            .collect(),
    );
    let needs = || {
        Some(Needs {
            revision: None,
            digest: None,
            digest_envelope: None,
            edit: None,
            submit_metadata: None,
            submit_match_digests: false,
            legacy_matched: Vec::new(),
            fields: names.clone(),
            matched: Some(names.clone()),
            background: None,
            exact: Vec::new(),
        })
    };
    assert_eq!(
        hook_report("p1", "k", "Stop", &payload, needs),
        Err(NotReported::Oversize)
    );
    // A payload that must be cut, with no answer about what the event reads.
    assert_eq!(
        hook_report("p1", "k", "Stop", &payload, || None),
        Err(NotReported::NeedsUnknown)
    );
    assert_eq!(
        (
            NotReported::Oversize.exit_code(),
            NotReported::NeedsUnknown.exit_code(),
            NotReported::NameTooLong.exit_code()
        ),
        (1, 1, 2)
    );
}

fn payload_requiring_fit() -> Value {
    Value::Object(
        (0..64)
            .map(|n| (format!("field{n}"), json!("padding")))
            .collect(),
    )
}

#[test]
fn small_and_large_reports_name_the_profile_used_to_project_their_fields() {
    let profile = prof(CLAUDE).unwrap();
    let needs = needs_of(&profile, "Stop").unwrap();
    assert_eq!(
        needs.revision.as_deref(),
        Some(profile_revision(&profile).as_str())
    );
    let huge = payload_requiring_fit();
    let report = hook_report("p1", CLAUDE, "Stop", &huge, || needs_of(&profile, "Stop")).unwrap();
    assert!(report_fits(&report));
    assert_eq!(
        report["hook"]["revision"],
        json!(profile_revision(&profile))
    );
    let small = json!({"message": "hi"});
    let whole = hook_report("p1", CLAUDE, "Stop", &small, || needs_of(&profile, "Stop")).unwrap();
    assert_eq!(whole["hook"]["revision"], json!(profile_revision(&profile)));
    assert_eq!(whole["hook"]["fields"], json!({}));
    // Equal profiles share a revision; any change to the rules gives another.
    let mut other = profile.clone();
    assert_eq!(profile_revision(&other), profile_revision(&profile));
    other.rules.pop();
    assert_ne!(profile_revision(&other), profile_revision(&profile));
}

#[test]
fn a_report_refused_for_a_changed_profile_is_fitted_again_within_its_bounds() {
    use crate::{client::ClientError, proto::ErrorBody};
    let profile = prof(CLAUDE).unwrap();
    let huge = payload_requiring_fit();
    let run = |refusals: usize, more_time: bool| {
        let (mut probes, mut sent) = (0usize, Vec::new());
        let result = {
            let mut call = |req: Value| -> Result<Value, ClientError> {
                if req["hook"]["needs"] == true {
                    probes += 1;
                    let mut a = needs_answer(&profile, "Stop");
                    a["revision"] = json!(format!("r{probes}"));
                    return Ok(a);
                }
                sent.push(req["hook"]["revision"].clone());
                if sent.len() <= refusals {
                    Err(ClientError::Service(ErrorBody::new(
                        PROFILE_CHANGED,
                        "changed",
                    )))
                } else {
                    Ok(json!({"applied": true}))
                }
            };
            send_hook_report("p1", CLAUDE, "Stop", &huge, &mut call, &|| more_time)
        };
        (result, probes, sent)
    };
    // Refused once: fitted again against the new answer, and delivered.
    let (r, probes, sent) = run(1, true);
    assert!(r.is_ok());
    assert_eq!((probes, sent), (2, vec![json!("r1"), json!("r2")]));
    // Always refused: gives up after PROFILE_ATTEMPTS with the refusal.
    let (r, probes, _) = run(usize::MAX, true);
    assert!(
        matches!(r, Err(SendFailure::Call(ClientError::Service(ref e))) if e.code == PROFILE_CHANGED)
    );
    assert_eq!(probes, PROFILE_ATTEMPTS);
    // Out of time: no second attempt.
    let (r, probes, _) = run(1, false);
    assert!(r.is_err());
    assert_eq!(probes, 1);
}

#[test]
fn a_nested_error_message_survives_the_hook_wire_projection() {
    let event = "session.execution.failed";
    let profile: HookProfile = serde_json::from_value(json!({
        "events": [{"event": event, "report": "hook"}],
        "rules": [{"event": event, "when": {"field": "error.kind", "values": ["provider"]},
                   "out": {"state": "failed", "fields": ["error.message"]}}]
    }))
    .unwrap();
    let payload =
        json!({"error": {"kind": "provider", "message": "fixture error", "ignored": "private"}});
    let report = hook_report("p1", "zeta", event, &payload, || needs_of(&profile, event)).unwrap();
    assert!(report_fits(&report));
    let names = fields_read(&profile, event);
    let sent = json!({"error.kind": "provider", "error.message": "fixture error"});
    assert_eq!(report["hook"]["fields"], sent);
    assert_eq!(Value::Object(bound_named(&payload, &names)), sent);
    for fields in [payload, sent] {
        let mapped = map_event(&profile, event, &fields).unwrap();
        assert_eq!(mapped.state, crate::agent::State::Failed);
        assert_eq!(mapped.wait.unwrap()["detail"], "fixture error");
    }
}

#[test]
fn an_idle_hook_can_report_a_named_map_of_background_tasks() {
    let event = "session.settled";
    let profile: HookProfile = serde_json::from_value(json!({
        "events": [{"event":event,"report":"hook"}],
        "rules": [{"event":event,"out":{"state":"idle","background":"data.tasks"}}]
    }))
    .unwrap();
    let payload = json!({"data":{"tasks":{
        "task-a":{"type":"shell","status":"running","description":"fixture shell","private":"discard"},
        "task-b":{"type":"shell","status":"finished"}
    }}});
    let report = hook_report("p1", "zeta", event, &payload, || needs_of(&profile, event)).unwrap();
    let fields = &report["hook"]["fields"];
    assert_eq!(
        fields,
        &json!({"data.tasks":[{"type":"shell","status":"running","description":"fixture shell"}]})
    );
    let expected = map_event(&profile, event, &payload).unwrap().wait.unwrap();
    let observed = map_event(&profile, event, fields).unwrap().wait.unwrap();
    assert_eq!(expected, observed);
    assert_eq!(observed["background"], json!({"count":1,"types":["shell"]}));
}

#[test]
fn a_boolean_settlement_marker_and_an_error_reason_survive_the_wire() {
    let profile: HookProfile = serde_json::from_value(json!({
        "events":[{"event":"Stop","report":"hook"}],
        "rules":[
            {"event":"Stop","when":{"field":"terminationReason","values":["ERROR"]},
             "out":{"state":"failed","fields":["error"]}},
            {"event":"Stop","when":{"field":"fullyIdle","values":[false]},
             "out":{"state":"background"}},
            {"event":"Stop","when":{"field":"fullyIdle","values":[true]},
             "out":{"state":"idle"}},
        ]
    }))
    .unwrap();
    for (payload, state, wait) in [
        (json!({"fullyIdle":false}), State::Idle, Some("background")),
        (json!({"fullyIdle":true}), State::Idle, None),
        (
            json!({"fullyIdle":false,"terminationReason":"ERROR","error":"fixture error"}),
            State::Failed,
            Some("error"),
        ),
    ] {
        let report = hook_report("p1", "zeta", "Stop", &payload, || {
            needs_of(&profile, "Stop")
        })
        .unwrap();
        let names = fields_read(&profile, "Stop");
        let fields = Value::Object(bound_named(&report["hook"]["fields"], &names));
        let mapped = map_event(&profile, "Stop", &fields).unwrap();
        assert_eq!(mapped.state, state);
        let observed = mapped.wait.unwrap_or_default();
        assert_eq!(observed["kind"].as_str(), wait);
        assert!(observed["background"].is_null(), "{observed}");
    }
    assert!(map_event(&profile, "Stop", &json!({"fullyIdle":"false"})).is_none());
}

#[test]
fn a_declared_edit_sends_the_exact_path_and_none_of_the_edit_payload() {
    let profile = prof(CLAUDE).unwrap();
    let event = "PostToolUse";
    let path = "/repo/with spaces/file.txt";
    let payload = json!({
        "tool_name":"Edit","session_id":"session-1",
        "tool_input":{"file_path":path,"new_string":"private edit"},
        "tool_response":"private content", "prompt":"private prompt"
    });
    let mut sent = None;
    send_hook_report(
        "p1",
        CLAUDE,
        event,
        &payload,
        &mut |report| {
            if report["hook"]["needs"] == true {
                Ok(needs_answer(&profile, event))
            } else {
                sent = Some(report);
                Ok(json!({}))
            }
        },
        &|| true,
    )
    .unwrap();
    let sent = sent.unwrap();
    assert_eq!(sent["hook"]["edit_path"], path, "{sent}");
    // Only what the event's allow-list permits goes with the path, never content or typed text.
    assert_eq!(
        sent["hook"]["fields"],
        json!({"session_id":"session-1","tool_name":"Edit"}),
        "{sent}"
    );
    assert!(!sent.to_string().contains("private"));
}

#[test]
fn a_service_that_declares_no_edit_gets_no_edit_path() {
    let profile = prof(CLAUDE).unwrap();
    let event = "PostToolUse";
    let payload = json!({
        "tool_name":"Edit","tool_input":{"file_path":"/repo/a.txt","new_string":"private edit"},
        "tool_response":"private content","prompt":"private prompt"
    });
    let mut answer = needs_answer(&profile, event);
    answer.as_object_mut().unwrap().remove("edit");
    let mut sent = None;
    send_hook_report(
        "p1",
        CLAUDE,
        event,
        &payload,
        &mut |report| {
            if report["hook"]["needs"] == true {
                Ok(answer.clone())
            } else {
                sent = Some(report);
                Ok(json!({}))
            }
        },
        &|| true,
    )
    .unwrap();
    let sent = sent.unwrap();
    assert!(sent["hook"].get("edit_path").is_none(), "{sent}");
    assert!(!sent.to_string().contains("private"), "{sent}");
}

#[test]
fn p04b_every_shipped_submit_hook_keeps_typed_text_inside_the_helper() {
    use crate::{agents::manifest::Manifest, runtime::Runtime};
    const TYPED: &str = "The synthetic indigo periscope points south";
    let manifest = Manifest::builtin();
    let submits = [
        ("claude", "UserPromptSubmit", "prompt_id"),
        ("codex", "UserPromptSubmit", "turn_id"),
        ("droid", "UserPromptSubmit", "prompt_id"),
        ("copilot", "userPromptSubmitted", "turnId"),
        ("bob", "UserPromptSubmit", "prompt_id"),
    ];
    for (kind, entry) in &manifest.kinds {
        let stock = submits.iter().find(|(name, _, _)| name == kind);
        let (_, event, turn_field) =
            stock
                .copied()
                .unwrap_or(("", "UserPromptSubmit", "prompt_id"));
        let profile = entry.hooks.as_ref();
        let declared: Vec<_> = profile
            .iter()
            .flat_map(|profile| &profile.events)
            .filter(|hook| {
                let name = hook.event.to_ascii_lowercase();
                name.contains("prompt") && name.contains("submit")
            })
            .map(|hook| hook.event.as_str())
            .collect();
        assert_eq!(
            declared,
            stock.map(|(_, event, _)| *event).as_slice(),
            "{kind}"
        );
        let dir = crate::test_support::unique_dir("p04b-hook-privacy");
        let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
        assert!(!rt.run_setting("runs.save_text"));
        let started = rt
            .call(
                "agent.start",
                json!({
                    "name":"fixture","kind":kind,"argv":["/bin/cat"],"placement":"tab","cwd":dir
                }),
            )
            .unwrap();
        let pane = started["pane"].as_str().unwrap();
        let payload = json!({
            "prompt":TYPED, "userPrompt":TYPED, "input":TYPED, "text":TYPED, "message":TYPED,
            "message.content":TYPED, "submission":{"prompt":TYPED,"text":TYPED},
            "messages":[{"content":TYPED}],"session_id":"fixture-session","sessionId":"fixture-session",
            (turn_field):"fixture-turn"
        });
        let mut sent = Vec::new();
        let reply = send_hook_report(
            pane,
            kind,
            event,
            &payload,
            &mut |request| {
                sent.push(request.clone());
                rt.call("pane.report", request)
                    .map_err(crate::client::ClientError::Service)
            },
            &|| true,
        );
        assert!(
            !json!(sent).to_string().contains(TYPED),
            "{kind} sent the typed sentence"
        );
        if let Some(correlation) = profile.and_then(|profile| profile.correlation.as_ref()) {
            assert_eq!(
                sent[1]["hook"]["fields"][&correlation.prompt_field],
                crate::work::sha256_hex(TYPED.as_bytes()),
                "{kind} digest"
            );
            assert_eq!(sent[1]["hook"]["fields"][turn_field], "fixture-turn");
        }
        // Bob's installed command normally reports the constant "working" without hook fields.
        if kind == "bob" {
            rt.call("pane.report", json!({"pane":pane, "state":"working"}))
                .unwrap();
        } else if profile.is_some() {
            assert_eq!(reply.unwrap()["applied"], stock.is_some(), "{kind}");
        } else {
            assert!(matches!(reply, Err(SendFailure::Call(_))), "{kind}");
            assert_eq!(sent.len(), 1, "{kind} should send only the metadata probe");
        }
        // Bypass the new sender as an installed old helper would.
        let legacy = rt.call(
            "pane.report",
            json!({"pane":pane,"hook":{"kind":kind,"event":event,"fields":payload}}),
        );
        if profile.is_some() {
            assert!(legacy.is_ok(), "{kind}: {legacy:?}");
        } else {
            let error = legacy.unwrap_err();
            assert_eq!(error.code, "invalid_params");
            assert!(!error.message.contains(TYPED));
        }
        for (method, args) in [
            ("agent.get", json!({"agent":"fixture"})),
            ("agent.list", json!({})),
            ("events.poll", json!({"after":0,"timeout_ms":0})),
            ("panel.state", json!({"processes":false})),
            ("session.read", json!({"session":started["session"]})),
            ("diagnostics.bundle", json!({})),
            ("notify.log", json!({})),
            ("run.get", json!({"run_id":started["run_id"]})),
        ] {
            let reply = rt.call(method, args).unwrap();
            assert!(!reply.to_string().contains(TYPED), "{kind} {method}");
        }
        let _ = rt.shutdown(std::time::Duration::from_secs(2));
        assert_no_saved_sentence(&dir, TYPED);
        drop(rt);
        crate::test_support::remove_own(&dir).unwrap();
    }
}

fn assert_no_saved_sentence(dir: &std::path::Path, sentence: &str) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            assert_no_saved_sentence(&entry.path(), sentence);
        } else if kind.is_file() {
            assert!(
                !std::fs::read(entry.path())
                    .unwrap()
                    .windows(sentence.len())
                    .any(|bytes| bytes == sentence.as_bytes()),
                "typed sentence was written to {}",
                entry.path().display()
            );
        }
    }
}

#[test]
fn p04b_old_helper_submit_is_sanitized_before_mapping_a_custom_profile() {
    use crate::runtime::Runtime;
    const TYPED: &str = "The synthetic violet observatory faces north";
    let rt = Runtime::new();
    let manifest = json!({"version":1,"kinds":{"fixture":{
        "command":["/bin/cat"],
        "hooks":{"settings":[".fixture","hooks.json"],
            "prompt_submit_events":["InputAccepted"],
            "events":[{"event":"InputAccepted","report":"hook"},{"event":"PromptSubmitted","report":"hook"}],
            "rules":[
                {"event":"InputAccepted","out":{"state":"blocked","wait":"input","detail":"data.text"}},
                {"event":"PromptSubmitted","out":{"state":"blocked","wait":"input","detail":"data.text"}}
            ]
        }
    }}});
    rt.call("agent.manifest_load", json!({"json":manifest.to_string()}))
        .unwrap();
    let started = rt
        .call(
            "agent.start",
            json!({
                "name":"fixture","kind":"fixture","argv":["/bin/cat"],"placement":"tab"
            }),
        )
        .unwrap();
    let pane = started["pane"].as_str().unwrap();
    for (event, fields) in [
        ("PromptSubmitted", json!({"data.text":TYPED})),
        ("InputAccepted", json!({"data":{"text":TYPED}})),
    ] {
        let reply = rt
            .call(
                "pane.report",
                json!({"pane":pane,"hook":{"kind":"fixture","event":event,"fields":fields}}),
            )
            .unwrap();
        assert_eq!(reply["applied"], true);
        let view = rt.call("agent.get", json!({"agent":"fixture"})).unwrap();
        assert_eq!(view["state"], "blocked");
        assert!(!view.to_string().contains(TYPED), "{view}");
        let sent = hook_report(pane, "fixture", event, &fields, || {
            let answer = rt
                .call(
                    "pane.report",
                    json!({
                        "pane":pane,"hook":{"kind":"fixture","event":event,"needs":true}
                    }),
                )
                .unwrap();
            serde_json::from_value(answer).ok()
        })
        .unwrap();
        assert!(!sent.to_string().contains(TYPED), "{sent}");
    }
    let _ = rt.shutdown(std::time::Duration::from_secs(2));
}

#[test]
fn p04c_report_allowlists_recorded_non_submit_events() {
    for (kind, event, fixture) in [
        (
            "gemini",
            "AfterAgent",
            include_str!("../../../tests/fixtures/agents/gemini/after-agent.json"),
        ),
        (
            "antigravity",
            "PreInvocation",
            include_str!("../../../tests/fixtures/agents/antigravity/1.6.6-pre-invocation.json"),
        ),
    ] {
        let profile = prof(kind).unwrap();
        let mut payload: Value = serde_json::from_str(fixture).unwrap();
        payload["unrecognized"] = json!("arbitrary typed text");
        payload["context"] = json!([{"summary":"nested typed text"}]);
        payload["tool_name"] = json!([{"summary":"typed text in a scalar receipt"}]);
        let report =
            hook_report("p1", kind, event, &payload, || needs_of(&profile, event)).unwrap();
        let sent = &report["hook"]["fields"];
        for field in [
            "lastUserInput",
            "prompt",
            "unrecognized",
            "context",
            "tool_name",
        ] {
            assert!(sent.get(field).is_none(), "{kind}/{event}: {field}");
        }
        let (old_helper, _, _) = intake_fields(&profile, event, &payload, None);
        assert_eq!(&old_helper, sent);
        let before = map_event(&profile, event, &payload).unwrap();
        let after = map_event(&profile, event, sent).unwrap();
        assert_eq!(
            (before.state, before.wait, before.reply),
            (after.state, after.wait, after.reply)
        );
    }
}

#[test]
fn p04d_legacy_probe_has_a_redaction_instruction_for_bundled_typed_fields() {
    for (kind, event, field) in [
        ("antigravity", "PreInvocation", "lastUserInput"),
        ("antigravity", "Stop", "lastUserInput"),
        ("gemini", "AfterAgent", "prompt"),
    ] {
        let answer = needs_answer(&prof(kind).unwrap(), event);
        assert_eq!(answer["digest"], field);
        assert_eq!(answer["digest_envelope"], "omit");
    }
}

#[test]
fn p04d_legacy_needs_omits_an_unverified_submit_match() {
    let answer = json!({"needs":["prompt"],"match":["prompt"],"exact":["prompt"]});
    let report = hook_report(
        "p1",
        "fixture",
        "UserPromptSubmit",
        &json!({"prompt":"An unverified private sentence"}),
        || serde_json::from_value(answer).ok(),
    )
    .unwrap();
    assert!(report["hook"]["fields"].get("prompt").is_none());
}

#[test]
fn p04c_legacy_needs_preserves_declared_submit_matcher_and_custom_join_keys() {
    let profile: HookProfile = serde_json::from_value(json!({
        "events":[{"event":"UserPromptSubmit","report":"hook"}],
        "rules":[{"event":"UserPromptSubmit","when":{"field":"source","values":["keyboard"]},
            "out":{"state":"working"}}]
    }))
    .unwrap();
    let answer = json!({
        "revision":profile_revision(&profile),
        "needs":["transcript","identity.session","identity.turn","body.typed","source"],
        "match":["source"],"exact":["transcript"],"digest":"body.typed"
    });
    let payload = json!({
        "identity":{"session":"session-a","turn":"turn-a"},"source":"keyboard",
        "body":{"typed":"raw input"},"session_id":"undeclared"
    });
    let mut needs = serde_json::from_value(answer).unwrap();
    submit::verify_legacy_matches(&profile, "UserPromptSubmit", &payload, &mut needs);
    let report = hook_report("p1", "fixture", "UserPromptSubmit", &payload, || {
        Some(needs)
    })
    .unwrap();
    let fields = &report["hook"]["fields"];
    assert_eq!(fields["source"], "keyboard");
    assert_eq!(fields["identity.session"], "session-a");
    assert_eq!(fields["identity.turn"], "turn-a");
    assert_eq!(fields["body.typed"], crate::work::sha256_hex(b"raw input"));
    assert!(fields.get("session_id").is_none());
}

#[test]
fn p04c_new_submit_matchers_keep_typed_values_inside_the_helper() {
    let profile: HookProfile = serde_json::from_value(json!({
        "events":[{"event":"UserPromptSubmit","report":"hook"}],
        "rules":[{"event":"UserPromptSubmit","when":{"field":"data.input",
            "values":["A synthetic typed sentence"]},
            "out":{"state":"blocked","wait":"input","detail":"data.input"}}]
    }))
    .unwrap();
    let payload = json!({"data":{"input":"A synthetic typed sentence","other":"ignored"}});
    let report = hook_report("p1", "fixture", "UserPromptSubmit", &payload, || {
        needs_of(&profile, "UserPromptSubmit")
    })
    .unwrap();
    assert!(!report.to_string().contains("A synthetic typed sentence"));
    for incoming in [&payload, &report["hook"]["fields"]] {
        let (fields, _, _) = intake_fields(&profile, "UserPromptSubmit", incoming, None);
        let mapped = map_submit_event(&profile, "UserPromptSubmit", &fields).unwrap();
        assert_eq!(mapped.state, State::Blocked);
        assert!(mapped.wait.unwrap()["detail"].is_null());
    }
}

#[test]
fn p04c_legacy_needs_keeps_background_counts_without_forwarding_untyped_nested_text() {
    let profile = prof(CLAUDE).unwrap();
    let mut answer = needs_answer(&profile, "Stop");
    answer.as_object_mut().unwrap().remove("background");
    let report = hook_report(
        "p1",
        CLAUDE,
        "Stop",
        &json!({
            "last_assistant_message":[{"summary":"typed text in a scalar reply"}],
            "background_tasks":[{"status":"running","description":"background detail"},
                                {"status":"finished","summary":"finished detail"}],
        }),
        || serde_json::from_value(answer).ok(),
    )
    .unwrap();
    let fields = &report["hook"]["fields"];
    let mapped = map_event(&profile, "Stop", fields).unwrap();
    assert_eq!(mapped.wait.unwrap()["background"]["count"], 1);
    assert!(mapped.reply.is_none());
    assert!(!report.to_string().contains("typed text"));
}
