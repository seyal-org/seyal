use super::*;

#[test]
fn agent_mail_summary_contains_only_counts_and_wake_reason() {
    let mut team = TeamState::default();
    team.mail.insert(
        "fixture_receiver".into(),
        std::collections::VecDeque::from([
            Mail {
                id: 1,
                thread: "m1".into(),
                from: "fixture_sender".into(),
                verified: true,
                kind: "message".into(),
                subject: "one".into(),
                body: "body is not projected".into(),
                at_ms: 1,
                seen: false,
                wake: Some(MailWake {
                    mode: "hook".into(),
                    woken: false,
                    reason: Some("hook_event_only".into()),
                }),
            },
            Mail {
                id: 2,
                thread: "m2".into(),
                from: "fixture_sender".into(),
                verified: true,
                kind: "message".into(),
                subject: "two".into(),
                body: "other body is not projected".into(),
                at_ms: 2,
                seen: false,
                wake: Some(MailWake {
                    mode: "idle".into(),
                    woken: true,
                    reason: None,
                }),
            },
        ]),
    );
    team.mail_summary.insert(
        "fixture_receiver".into(),
        super::super::team::MailSummary {
            unread_count: 2,
            unwoken: [(1, "hook_event_only".into())].into_iter().collect(),
        },
    );
    let mail = team.mail_facts("fixture_receiver").unwrap();
    assert_eq!(mail.unread_count, 2);
    assert_eq!(mail.unwoken_count, 1);
    assert_eq!(mail.last_unwoken_reason.as_deref(), Some("hook_event_only"));
}

struct GateRelease(Arc<super::super::team::FanTestGate>);

impl Drop for GateRelease {
    fn drop(&mut self) {
        self.0.release();
    }
}

fn fan(created_ms: u64, status: &str, agent: &str) -> Fan {
    Fan {
        created_ms,
        prompt: String::new(),
        caller: crate::access::Caller::full(),
        max_parallel: 1,
        attempts: vec![Attempt {
            idx: 0,
            agent: agent.into(),
            kind: "k".into(),
            launch: None,
            launch_profile_sha256: None,
            command_path: String::new(),
            worktree: Default::default(),
            worktree_identity: (0, 0),
            branch: String::new(),
            baseline: String::new(),
            status: status.into(),
            session: None,
            ended: false,
            error: None,
            verify: None,
            options: vec![],
        }],
        selected: None,
        advancing: false,
        #[cfg(test)]
        advance_gate: None,
        #[cfg(test)]
        prompt_gate: None,
    }
}

/// CNC-02: a full table forgets its oldest finished fans, and a running or pending one stays.
#[test]
fn a_full_fan_table_forgets_the_oldest_finished_fans_and_keeps_live_ones() {
    let mut i = TeamState::default();
    for n in 0..MAX_FANS as u64 {
        i.fans.insert(format!("old{n}"), fan(n, "failed", ""));
    }
    i.fans.insert("pending".into(), fan(0, "pending", ""));
    let mut running = fan(0, "started", "alive");
    running.attempts[0].ended = true;
    running.advancing = true;
    i.fans.insert("running".into(), running);
    let mut gone = fan(0, "started", "closed-agent");
    gone.attempts[0].ended = true;
    i.fans.insert("gone".into(), gone);
    evict_finished_fans(&mut i);
    assert!(i.fans.len() < MAX_FANS, "{}", i.fans.len());
    assert!(i.fans.contains_key("pending") && i.fans.contains_key("running"));
    assert!(
        !i.fans.contains_key("gone"),
        "a started attempt whose agent is gone is finished"
    );
    assert!(!i.fans.contains_key("old0") && i.fans.contains_key(&format!("old{}", MAX_FANS - 1)));
}

#[test]
fn fan_start_admission_counts_pending_ids_toward_global_capacity() {
    let mut state = TeamState::default();
    for idx in 0..MAX_FANS - 1 {
        state.fan_starts.insert(format!("reserved-{idx}"));
    }
    assert!(claim_fan_start(&mut state, "last-slot"));
    assert!(!claim_fan_start(&mut state, "different-id"));
    assert_eq!(state.fan_starts.len(), MAX_FANS);

    let mut mixed = TeamState::default();
    for idx in 0..MAX_FANS - 1 {
        mixed
            .fans
            .insert(format!("finished-{idx}"), fan(idx as u64, "failed", ""));
    }
    mixed.fan_starts.insert("in-flight-id".into());
    assert!(claim_fan_start(&mut mixed, "another-id"));
    assert!(mixed.fans.len() + mixed.fan_starts.len() < MAX_FANS);
}

#[test]
fn fan_start_publication_consumes_its_id_claim_atomically() {
    let rt = Runtime::new();
    rt.x_team(|i| assert!(claim_fan_start(i, "publish")));
    let mut guard = FanStartGuard {
        rt: rt.clone(),
        id: "publish".into(),
        active: true,
    };
    guard.publish(fan(1, "pending", "publish-0"));
    assert!(rt.x_team(|i| !i.fan_starts.contains("publish") && i.fans.contains_key("publish")));
    drop(guard);
    assert!(rt.x_team(|i| i.fans.contains_key("publish")));
}

/// The agent is closed and its name taken between an acknowledgement's check and its mark.
#[test]
fn overlapping_fan_status_and_compare_only_advance_once() {
    use std::{sync::Arc, time::Duration};

    let rt = Runtime::new();
    let gate = Arc::new(super::super::team::FanTestGate::new());
    let _release = GateRelease(gate.clone());
    rt.x_team(|i| {
        let mut f = fan(1, "pending", "race-0");
        f.prompt = "start".into();
        f.attempts[0].launch = Some(super::super::launch::Resolved {
            argv: vec!["sh".into(), "-c".into(), "sleep 30".into()],
            origin: super::super::launch::Origin::Explicit,
        });
        f.attempts[0].worktree = std::env::temp_dir();
        f.attempts[0].worktree_identity = physical_dir_identity(&f.attempts[0].worktree).unwrap();
        f.advance_gate = Some(gate.clone());
        i.fans.insert("race".into(), f);
    });
    let first_rt = rt.clone();
    let first = std::thread::spawn(move || first_rt.x_fan_status(&json!({"id": "race"}), false));
    if !gate.wait_entered(Duration::from_secs(5)) {
        gate.release();
        let outcome = first.join();
        panic!("fan status did not reach the race gate; result: {outcome:?}");
    }
    // Invoke the same internal comparison path without the public Teamwork action gate: this
    // unit test is about the once-only claim race and must remain meaningful under policy-off.
    let second = rt.x_fan_status(&json!({"id": "race"}), true).unwrap();
    assert_eq!(second["attempts"][0]["status"], "pending");
    gate.release();
    let started = first.join().unwrap().unwrap();
    assert_eq!(started["attempts"][0]["status"], "started");
    assert_eq!(
        rt.x_team(|i| i.fans["race"].attempts[0].status.clone()),
        "started"
    );
    let _ = rt.call("agent.close", json!({"agent": "race-0", "confirm": true}));
}

#[test]
fn fan_prompt_cannot_target_a_replacement_with_the_same_name() {
    use std::{sync::Arc, time::Duration};

    let rt = Runtime::new();
    let gate = Arc::new(super::super::team::FanTestGate::new());
    let _release = GateRelease(gate.clone());
    rt.x_team(|i| {
        let mut f = fan(1, "pending", "alias-0");
        f.prompt = "fan prompt".into();
        f.attempts[0].launch = Some(super::super::launch::Resolved {
            argv: vec!["sh".into(), "-c".into(), "sleep 30".into()],
            origin: super::super::launch::Origin::Explicit,
        });
        f.attempts[0].worktree = std::env::temp_dir();
        f.attempts[0].worktree_identity = physical_dir_identity(&f.attempts[0].worktree).unwrap();
        f.prompt_gate = Some(gate.clone());
        i.fans.insert("alias".into(), f);
    });
    let worker_rt = rt.clone();
    let worker = std::thread::spawn(move || worker_rt.x_fan_status(&json!({"id": "alias"}), false));
    if !gate.wait_entered(Duration::from_secs(5)) {
        gate.release();
        let outcome = worker.join();
        panic!("fan prompt did not reach the race gate; result: {outcome:?}");
    }
    let old_session = rt.x_session("alias-0").unwrap();
    rt.call("agent.close", json!({"agent": "alias-0", "confirm": true}))
        .unwrap();
    rt.call(
        "agent.start",
        json!({"name":"alias-0", "kind":"fake", "argv":["sh","-c","sleep 30"]}),
    )
    .unwrap();
    let replacement = rt.x_session("alias-0").unwrap();
    assert_ne!(old_session, replacement);
    gate.release();
    let result = worker.join().unwrap().unwrap();
    assert_eq!(result["attempts"][0]["status"], "started");
    assert!(result["attempts"][0]["state"].is_null());
    assert!(result["attempts"][0]["claimed_summary"].is_null());
    assert!(
        result["attempts"][0]["error"]
            .as_str()
            .unwrap()
            .contains("agent_replaced")
    );
    assert_eq!(
        rt.x_team(|i| i.fans["alias"].attempts[0]
            .session
            .as_deref()
            .unwrap()
            .to_owned()),
        old_session
    );
    let _ = rt.call("agent.close", json!({"agent":"alias-0", "confirm":true}));
}

/// The agent is closed and its name taken between an acknowledgement's check and its mark.
#[test]
fn a_late_acknowledgement_leaves_a_successor_of_the_same_name_alone() {
    let rt = Runtime::new();
    let start = || {
        let p = json!({"name": "m", "kind": "fake", "argv": ["sleep", "60"]});
        rt.call("agent.start", p).unwrap();
        rt.x_session("m").unwrap()
    };
    let send = || {
        let sent = rt.call("agent.mail_send", json!({"to": "m", "body": "x"}));
        sent.unwrap()["id"].as_u64().unwrap()
    };
    let old = start();
    let first = send();
    rt.call("agent.close", json!({"agent": "m", "confirm": true}))
        .unwrap();
    let new = start();
    assert_ne!(old, new);
    let second = send();
    rt.x_per("m", &new, |per| {
        per.team().wake_budget = 1;
        per.team().wake = "idle".into();
    });
    let e = rt.mail_mark("m", &old, &[first, second]).unwrap_err();
    assert_eq!(e.code, "agent_replaced");
    // Waking for the old recipient's mail touches nothing of the new one either.
    assert_eq!(rt.mail_wake("m", &old, first)["reason"], "agent_replaced");
    let kept = rt.x_per_of("m", &new, |per| {
        let team = per.team();
        (team.wake_budget, team.wake.clone())
    });
    assert_eq!(kept, Some((1, "idle".into())), "the record was reset");
    assert_eq!(rt.mail_mark("m", &new, &[second]).unwrap(), (1, 0));
}

#[test]
fn a_replaced_fan_worktree_is_refused_before_start_and_prompt() {
    let rt = Runtime::new();
    let path = std::env::temp_dir().join(format!("sy-fan-identity-{}", std::process::id()));
    let moved = path.with_extension("original");
    let _ = crate::test_support::remove_own(&path);
    let _ = crate::test_support::remove_own(&moved);
    std::fs::create_dir(&path).unwrap();
    let identity = physical_dir_identity(&path).unwrap();
    let mut fan = fan(1, "pending", "replacement-0");
    fan.prompt = "MUST_NOT_BE_SENT".into();
    fan.attempts[0].launch = Some(super::super::launch::Resolved {
        argv: vec!["/bin/sh".into(), "-c".into(), "touch should-not-run".into()],
        origin: super::super::launch::Origin::Explicit,
    });
    fan.attempts[0].worktree = path.clone();
    fan.attempts[0].worktree_identity = identity;
    rt.x_team(|state| {
        state.fans.insert("physical".into(), fan);
    });

    std::fs::rename(&path, &moved).unwrap();
    std::fs::create_dir(&path).unwrap();
    let failure = rt
        .launch_attempt("physical", 0, "MUST_NOT_BE_SENT")
        .expect_err("same-path replacement must fail closed");
    assert!(failure.0.contains("identity changed"), "{failure:?}");
    assert!(
        rt.call("agent.get", json!({"agent":"replacement-0"}))
            .is_err()
    );
    assert!(!path.join("should-not-run").exists());

    let _ = crate::test_support::remove_own(&path);
    let _ = crate::test_support::remove_own(&moved);
}
