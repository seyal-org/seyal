//! Tests of [`super`] (session lifecycle), in their own file to keep it under the size limit.

use super::*;

#[test]
fn session_publication_rejects_a_pane_credential_added_after_gate_snapshot() {
    let rt = Runtime::new();
    let session = "s900";
    let first = rt
        .tokens()
        .issue_pane(
            "first",
            "test",
            vec!["read".into()],
            (None, None, None),
            600,
            session,
        )
        .unwrap();
    let issued = Arc::new(std::sync::Mutex::new(None::<String>));
    *rt.session_start_checkpoint.lock().unwrap() = Some(Arc::new({
        let issued = Arc::clone(&issued);
        move |runtime, point, _| {
            if point == crate::runtime::SessionStartCheckpoint::PaneTokenGatesAcquired {
                let second = runtime
                    .tokens()
                    .issue_pane(
                        "second",
                        "test",
                        vec!["read".into()],
                        (None, None, None),
                        600,
                        session,
                    )
                    .unwrap();
                *issued.lock().unwrap() = Some(second.0);
            }
        }
    }));

    let error = rt
        .spawn_session_for_with_meta_checked(
            session,
            &["/bin/sh".into(), "-c".into(), "exec sleep 30".into()],
            None,
            None,
            None,
            &[],
            PaneRef::Uncredentialed,
            crate::runtime::state::SessMeta::default(),
            None,
        )
        .unwrap_err();
    assert_eq!(error.code, "conflict", "{error}");
    assert!(rt.session(session).is_none());
    let issued = issued.lock().unwrap().clone().unwrap();
    let tokens = rt.tokens();
    assert!(tokens.items.iter().any(|grant| grant.id == first.0));
    assert!(tokens.items.iter().any(|grant| grant.id == issued));
    drop(tokens);
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn rebind_waits_for_old_pane_effect_then_retires_old_credentials_atomically() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let rt = Arc::new(Runtime::new());
    let placed = rt
        .call("pane.new", json!({"argv":["/bin/sh","-c","exec sleep 60"]}))
        .unwrap();
    let old_session = placed["session"].as_str().unwrap().to_owned();
    let pane = placed["pane"].as_str().unwrap().to_owned();
    let (token_id, _) = rt
        .tokens()
        .issue_pane(
            "rebind",
            "test",
            vec!["read".into(), "input".into()],
            (Some(vec![old_session.clone()]), None, None),
            600,
            &old_session,
        )
        .unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let effect_rt = Arc::clone(&rt);
    let effect_token = token_id.clone();
    let effect = std::thread::spawn(move || {
        effect_rt.with_grant_effect(&effect_token, || {
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        })
    });
    entered_rx.recv().unwrap();
    let replacing = Arc::clone(&rt);
    let old_for_replace = old_session.clone();
    let pane_for_replace = pane.clone();
    let finished = Arc::new(AtomicBool::new(false));
    let finished_flag = Arc::clone(&finished);
    let replacement = std::thread::spawn(move || {
        let result = replacing.new_session_replacing(
            &["/bin/sh".into(), "-c".into(), "exec sleep 60".into()],
            None,
            None,
            crate::runtime::state::SessMeta::default(),
            Replacing {
                old: &old_for_replace,
                pane: &pane_for_replace,
                environment: None,
                saved_host: None,
            },
        );
        finished_flag.store(true, Ordering::Release);
        result
    });
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(!finished.load(Ordering::Acquire));
    assert!(rt.session(&old_session).is_some());
    assert!(rt.grant_alive(&token_id));
    release_tx.send(()).unwrap();
    assert_eq!(effect.join().unwrap(), Some(()));
    let new_session = replacement.join().unwrap().unwrap();
    assert!(!rt.grant_alive(&token_id));
    assert!(rt.session(&old_session).is_none());
    assert!(rt.session(&new_session).is_some());
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn saved_host_placement_parser_owns_layout_direction_and_validation() {
    assert!(matches!(
        PanePlacement::parse("p1".into(), "split", None),
        Ok(PanePlacement::Split {
            dir: crate::layout::Dir::Right,
            ..
        })
    ));
    assert!(matches!(
        PanePlacement::parse("p1".into(), "split", Some("down")),
        Ok(PanePlacement::Split {
            dir: crate::layout::Dir::Down,
            ..
        })
    ));
    assert!(matches!(
        PanePlacement::parse("p1".into(), "new_tab", None),
        Ok(PanePlacement::NewTab { .. })
    ));
    assert_eq!(
        PanePlacement::parse("p1".into(), "new_tab", Some("right"))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert_eq!(
        PanePlacement::parse("p1".into(), "split", Some("left"))
            .unwrap_err()
            .code,
        "invalid_params"
    );
}

#[test]
fn invalid_saved_host_placement_never_starts_the_program() {
    let rt = Runtime::new();
    let issued = rt
        .call(
            "token.issue",
            json!({"label":"placement test","kind":"agent","subject":"placement-test","scopes":["control"],"ttl_secs":600}),
        )
        .unwrap();
    let token = issued["token_id"].as_str().unwrap().to_string();
    let mut caller = crate::access::Caller::full();
    caller.scopes = vec!["control".into()];
    caller.token = Some(token.clone());
    let child_pid = Arc::new(std::sync::Mutex::new(None));
    *rt.session_start_checkpoint.lock().unwrap() = Some(Arc::new({
        let child_pid = Arc::clone(&child_pid);
        move |_, point, pid| {
            if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                *child_pid.lock().unwrap() = pid;
            }
        }
    }));
    let cursor = rt.last_seq();
    let error = crate::access::with_caller(Some(caller), || {
        rt.spawn_placed_session(
            "s900",
            &["/bin/sh".into(), "-c".into(), "exec sleep 30".into()],
            PanePlacement::Split {
                anchor: "missing-pane".into(),
                dir: crate::layout::Dir::Right,
            },
            crate::runtime::state::SessMeta {
                pane_origin: Some(crate::runtime::state::PaneOrigin {
                    pack: "remote",
                    id: "h1".into(),
                    label: "saved".into(),
                    route: "h1|host".into(),
                }),
                host: Some("me@host".into()),
                ..Default::default()
            },
        )
        .unwrap_err()
    });
    assert_eq!(error.code, "not_found");
    assert!(!rt.sessions.locked().contains_key("s900"));
    assert!(!rt.st.meta.locked().contains_key("s900"));
    assert!(rt.model.locked().panes.is_empty());
    assert!(rt.tokens().owned.get(&token).is_none_or(Vec::is_empty));
    assert!(
        rt.events_after(cursor, Duration::ZERO)
            .iter()
            .all(|event| event.kind != "session.created" && event.kind != "layout.changed")
    );
    assert!(
        child_pid.lock().unwrap().is_none(),
        "invalid placement started a child"
    );
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn undersized_saved_host_placement_never_starts_the_program() {
    let rt = Runtime::new();
    let first = rt
        .call("pane.new", json!({"argv":["/bin/sleep","30"]}))
        .unwrap();
    rt.call(
        "session.resize",
        json!({"session":first["session"],"cols":80,"rows":24}),
    )
    .unwrap();
    *rt.session_start_checkpoint.lock().unwrap() = Some(Arc::new(|_, point, _| {
        assert_ne!(
            point,
            crate::runtime::SessionStartCheckpoint::ProcessStarted
        );
    }));
    let caller = crate::access::Caller {
        scopes: vec!["control".into()],
        ..crate::access::Caller::full()
    };
    let result = crate::access::with_caller(Some(caller), || {
        rt.attempt_placed_session(
            "s900",
            &["/bin/sleep".into(), "30".into()],
            PanePlacement::Split {
                anchor: first["pane"].as_str().unwrap().into(),
                dir: crate::layout::Dir::Right,
            },
            Default::default(),
        )
    })
    .unwrap();
    assert!(matches!(
        result,
        crate::runtime::PlacementAttempt::Refused(_)
    ));
}

#[test]
fn saved_host_placement_rechecks_the_target_after_unlocked_startup() {
    #[derive(Clone, Copy)]
    enum TargetEdit {
        None,
        Close,
        Move,
        RaiseMinimum,
    }

    for edit in [
        TargetEdit::None,
        TargetEdit::Close,
        TargetEdit::Move,
        TargetEdit::RaiseMinimum,
    ] {
        let rt = Runtime::new();
        let target = rt
            .call("workspace.create", json!({"name":"target workspace"}))
            .unwrap();
        let first = rt
            .call(
                "tab.create",
                json!({"workspace":target["workspace"],"argv":["/bin/sleep","30"],"cols":160,"rows":24}),
            )
            .unwrap();
        rt.call(
            "session.resize",
            json!({"session":first["session"],"cols":160,"rows":24}),
        )
        .unwrap();
        let anchor = first["pane"].as_str().unwrap().to_owned();
        let workspace = rt
            .call("workspace.create", json!({"name":"other workspace"}))
            .unwrap();
        let other = rt
            .call(
                "tab.create",
                json!({"workspace":workspace["workspace"],"argv":["/bin/sleep","30"]}),
            )
            .unwrap();
        let other_pane = other["pane"].as_str().unwrap().to_owned();
        let (started, child_pid) = std::sync::mpsc::channel();
        let (resume, resume_launch) = std::sync::mpsc::channel();
        let resume_launch = std::sync::Mutex::new(resume_launch);
        *rt.session_start_checkpoint.lock().unwrap() =
            Some(Arc::new(move |runtime, point, pid| {
                if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    runtime.session_start_checkpoint.lock().unwrap().take();
                    started.send(pid.unwrap()).unwrap();
                    resume_launch.lock().unwrap().recv().unwrap();
                }
            }));
        let launch = std::thread::spawn({
            let rt = Arc::clone(&rt);
            let anchor = anchor.clone();
            move || {
                let caller = crate::access::Caller {
                    scopes: vec!["control".into()],
                    ..crate::access::Caller::full()
                };
                crate::access::with_caller(Some(caller), || {
                    rt.attempt_placed_session(
                        "s900",
                        &["/bin/sleep".into(), "30".into()],
                        PanePlacement::Split {
                            anchor,
                            dir: crate::layout::Dir::Right,
                        },
                        Default::default(),
                    )
                })
            }
        });
        let pid = child_pid.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(crate::platform::sys::exists(pid));
        let cursor = rt.last_seq();
        let (edited, edits_finished) = std::sync::mpsc::channel();
        let edits = std::thread::spawn({
            let rt = Arc::clone(&rt);
            let target_tab = first["tab"].clone();
            move || {
                rt.call(
                    "pane.split",
                    json!({"pane":other_pane,"dir":"right","argv":["/bin/sleep","30"]}),
                )
                .unwrap();
                rt.call("pane.focus", json!({"pane":other_pane})).unwrap();
                match edit {
                    TargetEdit::None => {}
                    TargetEdit::Close => {
                        rt.call("pane.close", json!({"pane":anchor,"confirm":true}))
                            .unwrap();
                    }
                    TargetEdit::Move => {
                        rt.call(
                            "layout.move",
                            json!({
                                "source":{"kind":"tab","tab":target_tab},
                                "destination":{"kind":"new_tab","workspace":workspace["workspace"],"index":0}
                            }),
                        )
                        .unwrap();
                    }
                    TargetEdit::RaiseMinimum => {
                        rt.call(
                            "settings.set",
                            json!({"key":"agents.min_pane_columns","value":100}),
                        )
                        .unwrap();
                    }
                }
                let _ = edited.send(());
            }
        });
        let finished_before_launch = edits_finished.recv_timeout(Duration::from_secs(5));
        resume.send(()).unwrap();
        let result = launch.join().unwrap();
        edits.join().unwrap();
        assert!(
            finished_before_launch.is_ok(),
            "layout edits must finish while the saved-host launch is stalled"
        );
        if !matches!(edit, TargetEdit::None) {
            let Err(error) = result else {
                panic!("a saved-host pane was placed after its target became invalid");
            };
            assert_eq!(error.code, "conflict");
            assert!(error.message.contains("stopped"), "{}", error.message);
            assert!(rt.session("s900").is_none());
            assert!(!rt.st.meta.locked().contains_key("s900"));
            assert!(rt.model.locked().panes.iter().all(|p| p.session != "s900"));
            assert!(rt.events_after(cursor, Duration::ZERO).iter().all(|event| {
                event.kind != "session.created" || event.data["session"] != "s900"
            }));
            let deadline = Instant::now() + Duration::from_secs(5);
            while crate::platform::sys::exists(pid) {
                assert!(
                    Instant::now() < deadline,
                    "rejected child {pid} is still running"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        } else {
            let crate::runtime::PlacementAttempt::Placed(placed, Some(fit)) = result.unwrap()
            else {
                panic!("the saved-host pane was refused after unrelated edits");
            };
            assert_eq!(json!(placed.tab), first["tab"]);
            assert!(fit.size().is_some());
        }
        let _ = rt.shutdown(Duration::from_secs(1));
    }
}

#[test]
fn ending_a_retained_agent_session_leaves_the_older_pane_available_to_reopen() {
    let rt = Runtime::new();
    let first = rt
        .call("pane.new", json!({"argv":["/bin/sleep","30"]}))
        .unwrap();
    let older = rt
        .call(
            "pane.split",
            json!({"pane":first["pane"],"dir":"right","argv":["/bin/sleep","30"]}),
        )
        .unwrap();
    let workspace = rt
        .call("workspace.create", json!({"name":"retained agent"}))
        .unwrap();
    let other = rt
        .call(
            "tab.create",
            json!({"workspace":workspace["workspace"],"argv":["/bin/sleep","30"]}),
        )
        .unwrap();
    let newer = rt
        .call(
            "pane.split",
            json!({"pane":other["pane"],"dir":"right","argv":["/bin/sleep","30"]}),
        )
        .unwrap();
    for pane in [&older["pane"], &newer["pane"]] {
        rt.call("pane.close", json!({"pane":pane,"confirm":true}))
            .unwrap();
    }
    let newer_session = newer["session"].as_str().unwrap();
    assert!(rt.session(newer_session).is_some());
    rt.terminate_agent_session(newer_session).unwrap();

    assert!(rt.session(newer_session).is_none());
    assert_eq!(rt.undo_closed.locked().len(), 1);
    let reopened = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(reopened["session"], older["session"]);
    assert!(!rt.st.meta.locked().contains_key(newer_session));
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn metadata_tracks_real_detach_close_and_undo_lifecycle_actions() {
    let rt = Runtime::new();
    assert!(rt.st.meta.locked().is_empty());
    let first = rt
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    let first_session = first["session"].as_str().unwrap().to_string();
    let first_pane = first["pane"].as_str().unwrap().to_string();
    rt.st.meta.locked().get_mut(&first_session).unwrap().host =
        Some("saved-host-distinctive".into());
    assert!(rt.st.meta.locked().contains_key(&first_session));
    assert_eq!(
        rt.call("session.list", json!({})).unwrap()[0]["host"],
        "saved-host-distinctive"
    );

    rt.call("pane.detach", json!({"pane": first_pane})).unwrap();
    assert!(rt.st.meta.locked().contains_key(&first_session));
    assert!(rt.session(&first_session).is_some());
    rt.call("session.close", json!({"session": first_session}))
        .unwrap();
    assert!(rt.st.meta.locked().is_empty());

    let second = rt
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    let session = second["session"].as_str().unwrap().to_string();
    let pane = second["pane"].as_str().unwrap().to_string();
    rt.call("pane.close", json!({"pane": pane, "confirm": true}))
        .unwrap();
    assert!(rt.st.meta.locked().contains_key(&session));
    assert!(!rt.model.locked().panes.iter().any(|p| p.session == session));
    assert!(
        rt.undo_closed
            .locked()
            .iter()
            .any(|closed| closed.pane.session == session)
    );
    let listing = rt.call("session.list", json!({})).unwrap();
    assert_eq!(
        listing
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["session"] == session)
            .unwrap()["origin"],
        "created"
    );

    let reopened = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(reopened["session"], session);
    assert!(rt.st.meta.locked().contains_key(&session));
    let pane = reopened["pane"].as_str().unwrap();
    rt.call("pane.detach", json!({"pane": pane})).unwrap();
    assert!(rt.st.meta.locked().contains_key(&session));
    rt.call("session.close", json!({"session": session}))
        .unwrap();
    assert!(rt.st.meta.locked().is_empty());
    let _ = rt.shutdown(Duration::from_secs(1));
}

/// #390: what the service keeps about a terminal goes when the terminal does, whichever action
/// closed it. More cycles than the recording table holds, so a kept entry also shows as `busy`.
#[test]
fn closing_panes_retains_nothing_per_session() {
    const CYCLES: usize = 20;
    let dir = crate::test_support::unique_dir("close-retains-nothing");
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    rt.call(
        "settings.set",
        json!({"key": "mux.undo_close_secs", "value": 0}),
    )
    .unwrap();
    for close in ["pane.close", "pane.terminate", "session.close"] {
        for n in 0..CYCLES {
            let made = rt
                .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
                .unwrap();
            let session = made["session"].as_str().unwrap();
            let path = dir.join(format!("{close}-{n}.log"));
            for action in ["copymode.enter", "tape.record_start", "capture.start"] {
                let mut params = json!({"session": session});
                if action == "capture.start" {
                    params["path"] = json!(path);
                }
                rt.call(action, params)
                    .unwrap_or_else(|e| panic!("{close} cycle {n}: {action}: {e:?}"));
            }
            let pane = json!({"pane": made["pane"], "confirm": true});
            if close == "session.close" {
                rt.call(close, json!({"session": session})).unwrap();
                rt.call("pane.terminate", pane).unwrap();
            } else {
                rt.call(close, pane).unwrap();
            }
        }
        assert_eq!(rt.sessions.locked().len(), 0, "{close}: sessions");
        assert_eq!(rt.st.meta.locked().len(), 0, "{close}: metadata");
        assert_eq!(rt.sx.modes.locked().len(), 0, "{close}: copy cursors");
        assert_eq!(
            rt.session_records().captures.locked().len(),
            0,
            "{close}: captures"
        );
        assert!(rt.model.locked().session_names.is_empty(), "{close}: names");
        assert!(rt.undo_closed.locked().is_empty(), "{close}: undo entries");
    }
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn a_closed_pane_keeps_its_copy_cursor_only_while_it_can_be_reopened() {
    let rt = Runtime::new();
    let made = rt
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    rt.call("copymode.enter", json!({"session": made["session"]}))
        .unwrap();
    rt.call("pane.close", json!({"pane": made["pane"], "confirm": true}))
        .unwrap();
    assert_eq!(rt.sx.modes.locked().len(), 1);
    for closed in rt.undo_closed.locked().iter_mut() {
        closed.expires = Instant::now();
    }
    rt.expire_closed();
    assert!(rt.sx.modes.locked().is_empty());
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn closing_a_workspace_with_kept_closed_sessions_prunes_the_last_metadata_reference() {
    let rt = Runtime::new();
    let created = rt
        .call("pane.new", json!({"argv":["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    let session = created["session"].as_str().unwrap().to_string();
    let pane = created["pane"].as_str().unwrap().to_string();
    let workspace = rt.model.locked().workspace_of_pane(&pane).unwrap();
    rt.st.meta.locked().get_mut(&session).unwrap().host = Some("metadata-survivor-check".into());
    rt.call("session.close", json!({"session":session}))
        .unwrap();
    assert!(
        rt.st.meta.locked().contains_key(&session),
        "pane still refers to the closed session"
    );
    rt.call(
        "workspace.close",
        json!({"workspace":workspace,"confirm":true,"keep_sessions":true}),
    )
    .unwrap();
    assert!(!rt.st.meta.locked().contains_key(&session));
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn an_engine_panic_does_not_auto_close_a_still_running_login_shell() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key":"mux.close_on_exit","value":"always"}),
    )
    .unwrap();
    let created = rt.call("pane.new", json!({})).unwrap();
    let session = created["session"].as_str().unwrap().to_string();
    let pane = created["pane"].as_str().unwrap().to_string();
    let s = rt.session(&session).expect("live session");
    // Simulate an engine-thread panic (SYS-05): the session reads as exited with code 0, yet the
    // child shell is still running.
    s.inject_engine_fault("engine panicked in test");
    assert!(s.has_exited());
    assert_eq!(s.exit_info(), Some((0, None)), "clean-looking exit 0");
    // The auto-close sweep (even in `always`) must leave the pane: closing it would kill the live
    // shell and drop the fault record.
    let snapshot: Vec<(String, std::sync::Arc<crate::session::Session>)> = rt
        .sessions
        .locked()
        .iter()
        .map(|(k, v)| (k.clone(), std::sync::Arc::clone(v)))
        .collect();
    rt.close_exited_panes(&snapshot, &mut std::collections::HashSet::new());
    assert!(
        rt.model.locked().panes.iter().any(|p| p.id == pane),
        "the panicked shell's pane must stay open"
    );
    assert!(
        rt.session(&session).is_some(),
        "the session is kept so the fault stays recorded"
    );
    assert_eq!(
        rt.session(&session).unwrap().engine_fault().as_deref(),
        Some("engine panicked in test")
    );
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn attaching_a_closed_pane_session_forgets_its_undo_entry() {
    let rt = Runtime::new();
    let a = rt
        .call("pane.new", json!({"argv":["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    let a_pane = a["pane"].as_str().unwrap().to_string();
    let a_session = a["session"].as_str().unwrap().to_string();
    // A second pane so closing the first leaves the tab non-empty (the session is then kept under
    // an undo entry rather than ended).
    let b = rt
        .call("pane.split", json!({"pane": &a_pane, "dir":"right"}))
        .unwrap();
    let b_pane = b["pane"].as_str().unwrap().to_string();
    rt.call("pane.close", json!({"pane": &a_pane, "confirm": true}))
        .unwrap();
    assert!(
        rt.undo_closed
            .locked()
            .iter()
            .any(|c| c.pane.session == a_session),
        "pane.close keeps the session under an undo entry"
    );
    assert!(rt.session(&a_session).is_some());
    let mut already_expired = rt.undo_closed.locked().back().unwrap().clone();
    already_expired.expires = Instant::now();
    // Bring the still-alive session back into a new pane.
    rt.call(
        "pane.attach",
        json!({"session": &a_session, "pane": &b_pane, "dir":"down"}),
    )
    .unwrap();
    // The undo entry must be gone, so its timer cannot reclaim the now-visible session.
    assert!(
        !rt.undo_closed
            .locked()
            .iter()
            .any(|c| c.pane.session == a_session),
        "attach must forget the undo entry for the re-attached session"
    );
    // The expiry sweep may already have taken custody of the entry before attachment.
    // Exercise its final decision even though attach cleared the real undo list.
    rt.undo_closed.locked().push_back(already_expired);
    rt.expire_closed();
    assert!(
        rt.session(&a_session).is_some(),
        "the re-attached session survives undo expiry"
    );
    assert!(
        rt.model
            .locked()
            .panes
            .iter()
            .any(|p| p.session == a_session),
        "its pane is still present"
    );
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn full_legacy_token_store_does_not_block_cold_restore_or_explicit_reissue() {
    let dir = crate::test_support::unique_dir("full-legacy-cold-restore");
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    let created = rt
        .call("pane.new", json!({"argv":["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    let session = created["session"].as_str().unwrap().to_string();
    rt.end_session(&session);
    let file = dir.join("ext/tokens.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let rows = (1..=crate::security::token::MAX_TOKENS)
        .map(|i| crate::security::token::Grant {
            id: format!("t{i}"),
            label: format!("session s{i}"),
            kind: "agent".into(),
            subject: format!("pane-session:s{i}"),
            scopes: vec!["input".into(), "read".into()],
            sessions: Some(vec![format!("s{i}")]),
            panes: None,
            hosts: None,
            expires: crate::security::token::now() + 600,
            revoked: false,
            hash: crate::security::token::hash(&format!("legacy-{i}")),
            profile: None,
            actions: None,
            single_use: false,
            used: false,
            policy_revision: Some(crate::policy::POLICY_REVISION),
            origin: None,
            person_opened_pane: false,
            protected: false,
            kube_contexts: None,
            families: None,
        })
        .collect::<Vec<_>>();
    std::fs::write(
        &file,
        serde_json::to_vec(&json!({"store_schema":1,"data":rows})).unwrap(),
    )
    .unwrap();
    *rt.st.tokens.locked() = crate::security::token::Tokens::load(Some(file.clone()));

    let restored = rt.cold_restore();
    assert!(
        restored["restored"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == &session),
        "{restored}"
    );
    assert!(rt.session(&session).is_some());
    assert_eq!(
        rt.tokens()
            .items
            .iter()
            .filter(|g| g.unusable_reason(crate::security::token::now())
                == Some("ambiguous_legacy_pane"))
            .count(),
        crate::security::token::MAX_TOKENS
    );
    assert!(rt.tokens().items.iter().any(|g| matches!(&g.origin, Some(crate::security::token::Origin::Pane(owner)) if owner == &session)));

    rt.call(
        "session.resume",
        json!({"session":session,"argv":["/bin/sh","-c","sleep 30"]}),
    )
    .unwrap();
    assert!(!rt.tokens().items.iter().any(|g| matches!(&g.origin, Some(crate::security::token::Origin::Pane(owner)) if owner == &session)), "resume must retire the old injected credential without issuing a replacement");
    let list = rt.call("token.list", json!({})).unwrap();
    assert_eq!(
        list.as_array()
            .unwrap()
            .iter()
            .filter(|g| g["unusable_reason"] == "ambiguous_legacy_pane")
            .count(),
        crate::security::token::MAX_TOKENS
    );
    let _ = rt.shutdown(Duration::from_secs(1));
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn replacing_a_live_session_is_capped_and_keeps_the_old_process_closing_until_it_exits() {
    let rt = Runtime::new();
    let created = rt
        .call(
            "pane.new",
            json!({"argv":["/bin/sh","-c","exec sleep 300"]}),
        )
        .unwrap();
    let session = created["session"].as_str().unwrap().to_string();
    rt.st.meta.locked().get_mut(&session).unwrap().origin = Some("restored");
    let filler = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","exec sleep 300"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let filler = rt.session(&filler).unwrap();
    let old = rt.session(&session).unwrap();
    let resume = json!({"session":session,"argv":["/bin/sh","-c","exec sleep 300"]});

    // Reach the cap with live closing entries; spawning 256 real children would be slow.
    let padding = MAX_SESSIONS - rt.occupied_session_count();
    rt.closing_sessions
        .locked()
        .insert("cap-padding".into(), vec![Arc::clone(&filler); padding]);
    assert_eq!(rt.occupied_session_count(), MAX_SESSIONS);
    let refused = rt.call("session.resume", resume.clone()).unwrap_err();
    assert_eq!(refused.code, "busy");
    assert!(Arc::ptr_eq(&rt.session(&session).unwrap(), &old));
    assert!(
        old.exit_info().is_none(),
        "a refused replacement ended the live child"
    );
    assert!(!rt.closing_sessions.locked().contains_key(&session));

    rt.closing_sessions.locked().remove("cap-padding");
    // The supervisor sweep may drop the entry as soon as the killed child exits, so observe
    // the closing table just before the old process is signalled.
    let published = Arc::new(std::sync::Mutex::new(None));
    *rt.session_end_checkpoint
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new({
        let published = Arc::clone(&published);
        let old = Arc::clone(&old);
        move |rt: &Runtime, id: &str| {
            let held = rt
                .closing_sessions
                .locked()
                .get(id)
                .is_some_and(|closing| closing.iter().any(|s| Arc::ptr_eq(s, &old)));
            *published
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some((held, old.exit_info().is_none()));
        }
    }));
    rt.call("session.resume", resume).unwrap();
    *rt.session_end_checkpoint
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    assert!(!Arc::ptr_eq(&rt.session(&session).unwrap(), &old));
    assert_eq!(
        *published
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        Some((true, true)),
        "the live replaced process must be closing before it is signalled"
    );

    // An exited closing entry takes no slot once its child lock is free. It is put back each
    // time and must outlast the count, so the supervisor sweep cannot be what freed the slot.
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        rt.closing_sessions
            .locked()
            .insert(session.clone(), vec![Arc::clone(&old)]);
        let freed = rt.occupied_session_count() == rt.sessions.locked().len();
        if freed && rt.closing_sessions.locked().contains_key(&session) {
            break;
        }
        assert!(Instant::now() < until, "replaced child kept its slot");
        std::thread::sleep(Duration::from_millis(10));
    }
    rt.sweep_closing_sessions();
    assert!(!rt.closing_sessions.locked().contains_key(&session));
    let _ = rt.shutdown(Duration::from_secs(1));
}

/// A program's DECSCUSR choice survives the configured default, however early it prints: the
/// start is held after the fork until the engine has answered a query sent after the choice.
#[test]
fn the_default_cursor_never_overrides_a_shape_the_program_chose_first() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "term.cursor_style", "value": "underline"}),
    )
    .unwrap();
    let answered = crate::test_support::root().join(format!("cursor-{}", std::process::id()));
    let _ = std::fs::remove_file(&answered);
    *rt.session_start_checkpoint.locked() = Some(Arc::new({
        let answered = answered.clone();
        move |_, point, _| {
            if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                let until = Instant::now() + Duration::from_secs(30);
                while !answered.exists() {
                    assert!(Instant::now() < until, "the program got no cursor report");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }));
    // Bar, then a cursor position query: its 6-byte reply means both were processed.
    let script = format!(
        "stty raw -echo; printf '\\033[5 q\\033[6n'; dd bs=1 count=6 >/dev/null 2>&1; \
         : > '{}'; dd bs=1 count=1 >/dev/null 2>&1; printf CHOSEN; \
         dd bs=1 count=1 >/dev/null 2>&1; printf '\\033[0 qRESET'; exec sleep 30",
        answered.display()
    );
    let made = rt
        .call("session.create", json!({"argv": ["/bin/sh", "-c", script]}))
        .unwrap();
    let sid = made["session"].as_str().unwrap().to_string();
    // Each step is read from a screen published after the start finished.
    let step = |marker: &str| {
        rt.call("session.send_text", json!({"session": sid, "text": "g"}))
            .unwrap();
        let waited = rt
            .call(
                "session.wait",
                json!({"session": sid, "contains": marker, "timeout_ms": 30000}),
            )
            .unwrap();
        assert_eq!(waited["matched"], true, "no {marker}: {}", waited["text"]);
        let v = rt.call("session.screen", json!({"session": sid})).unwrap();
        (v["cursor_style"].clone(), v["cursor_blink"].clone())
    };
    assert_eq!(step("CHOSEN"), (json!("bar"), json!(true)));
    assert_eq!(step("RESET").0, json!("underline"));
    let _ = std::fs::remove_file(&answered);
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn send_text_surfaces_a_full_input_queue_instead_of_dropping_it() {
    // SYS-02: when the program is not reading, typed input is refused with `busy` so the caller
    // knows it was not delivered, rather than the queue dropping it and the action reporting ok.
    let rt = Runtime::new();
    let gate = crate::test_support::unique_dir("pty-accepted-input").join("count");
    let script = r#"
        stty raw -echo
        printf 'PTY_READY\n'
        while [ ! -f "$1" ]; do sleep 0.02; done
        IFS= read -r expected < "$1"
        count=$(dd bs=1 count="$expected" 2>/dev/null | wc -c | tr -d ' ')
        printf 'PTY_RECEIVED:%s\n' "$count"
        exec sleep 30
    "#;
    let made = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", script, "pty-accepted-input", gate]}),
        )
        .unwrap();
    let sid = made["session"].as_str().unwrap().to_string();
    let wait_for = |marker: &str| {
        let waited = rt
            .call(
                "session.wait",
                json!({"session": sid, "contains": marker, "timeout_ms": 30000}),
            )
            .unwrap();
        assert_eq!(waited["matched"], true, "no {marker}: {}", waited["text"]);
    };
    wait_for("PTY_READY");
    let big = "x".repeat(8192);
    let limit = crate::pty_input::INPUT_QUEUE * 2;
    let mut accepted = 0;
    for _ in 0..limit {
        match rt.call("session.send_text", json!({"session": sid, "text": big})) {
            Ok(_) => accepted += 1,
            Err(e) => {
                assert_eq!(
                    e.code, "busy",
                    "unexpected error: {} / {}",
                    e.code, e.message
                );
                break;
            }
        }
    }
    assert!(
        accepted > 0 && accepted < limit,
        "accepted {accepted} chunks"
    );
    rt.call("tape.record_start", json!({"session": sid}))
        .unwrap();
    let raw = rt
        .call("session.send_text", json!({"session": sid, "text": "raw"}))
        .unwrap_err();
    assert_eq!(raw.code, "busy");
    let rejected = rt
        .call(
            "session.type_text",
            json!({"session": sid, "text": "draft"}),
        )
        .unwrap_err();
    assert_eq!(rejected.code, "busy");
    let tape = rt
        .call("tape.record_stop", json!({"session": sid}))
        .unwrap();
    assert_eq!(tape["steps"], 0, "{tape}");
    let session = rt.session(&sid).unwrap();
    assert!(!session.person_unsent(), "rejected text left a draft");
    assert!(
        session.human_idle().is_none(),
        "rejected text marked human input"
    );
    let expected = accepted * big.len();
    crate::private::write(&gate, format!("{expected}\n").as_bytes()).unwrap();
    wait_for(&format!("PTY_RECEIVED:{expected}"));
    assert_eq!(session.input_dropped(), 0);
    rt.call(
        "session.type_text",
        json!({"session": sid, "text": "draft"}),
    )
    .unwrap();
    assert!(session.person_unsent());
    assert!(session.human_idle().is_some());
    let _ = rt.shutdown(Duration::from_secs(1));
}

/// Closes the session a start publishes at the first moment anything else could: right after the
/// publication lets go of its locks, before the action that started it goes on. Returns the id
/// and whether a pane showed it by then.
fn close_as_soon_as_published(
    rt: &Arc<Runtime>,
    start: impl FnOnce() -> Result<serde_json::Value, ErrorBody>,
) -> (String, bool) {
    let before: std::collections::HashSet<String> = rt.sessions.locked().keys().cloned().collect();
    let seen = Arc::new(std::sync::Mutex::new(None));
    *rt.session_start_checkpoint.lock().unwrap() = Some(Arc::new({
        let seen = Arc::clone(&seen);
        move |rt: &Runtime, point, _| {
            if point != crate::runtime::SessionStartCheckpoint::Published {
                return;
            }
            let id = rt
                .sessions
                .locked()
                .keys()
                .find(|id| !before.contains(*id))
                .cloned()
                .expect("the published session is in the table");
            let shown = rt.model.locked().panes.iter().any(|p| p.session == id);
            rt.end_session(&id);
            *seen.lock().unwrap() = Some((id, shown));
        }
    }));
    start().unwrap();
    *rt.session_start_checkpoint.lock().unwrap() = None;
    let seen = seen.lock().unwrap().take();
    seen.expect("a session was published")
}

/// #442: `session.created` and the pane come with the publication, so a close by someone else
/// is always after both.
#[test]
fn a_close_right_after_publication_follows_the_created_event_and_the_pane() {
    let rt = Runtime::new();
    let argv = json!(["/bin/sh", "-c", "exec sleep 30"]);
    let first = rt.call("pane.new", json!({"argv": argv})).unwrap();
    let pane = first["pane"].clone();
    let workspace = rt
        .model
        .locked()
        .workspace_of_pane(pane.as_str().unwrap())
        .unwrap();
    for (action, params, in_pane) in [
        ("session.create", json!({"argv": argv}), false),
        (
            "tab.create",
            json!({"workspace": workspace, "argv": argv}),
            true,
        ),
        (
            "pane.split",
            json!({"pane": pane, "dir": "right", "argv": argv}),
            true,
        ),
        ("pane.split_auto", json!({"pane": pane, "argv": argv}), true),
        ("pane.restore", json!({"pane": pane, "argv": argv}), true),
        (
            "workspace.activate_slot",
            json!({"slot": 7, "create": true}),
            true,
        ),
    ] {
        let cursor = rt.last_seq();
        let (id, shown) = close_as_soon_as_published(&rt, || rt.call(action, params));
        assert_eq!(shown, in_pane, "{action}: the pane is published with {id}");
        let kinds = rt
            .events_after(cursor, Duration::ZERO)
            .into_iter()
            .filter(|e| e.data["session"] == id.as_str())
            .map(|e| e.kind)
            .filter(|kind| kind == "session.created" || kind == "session.closed")
            .collect::<Vec<_>>();
        assert_eq!(kinds, ["session.created", "session.closed"], "{action}");
        assert!(!rt.sessions.locked().contains_key(&id), "{action}");
        // What the pane still shows about it (as after any close) goes with the pane.
        assert_eq!(rt.st.meta.locked().contains_key(&id), in_pane, "{action}");
    }
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn a_start_whose_pane_is_refused_publishes_no_session_and_ends_its_program() {
    let rt = Runtime::new();
    rt.call(
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "exec sleep 30"]}),
    )
    .unwrap();
    let sessions = rt.sessions.locked().len();
    let layout = rt.model.locked().clone();
    let meta = rt.st.meta.locked().len();
    let tokens = rt.tokens().items.len();
    let started = Arc::new(std::sync::Mutex::new(None));
    *rt.session_start_checkpoint.lock().unwrap() = Some(Arc::new({
        let started = Arc::clone(&started);
        move |_: &Runtime, point, pid| {
            if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                *started.lock().unwrap() = pid;
            }
        }
    }));
    let cursor = rt.last_seq();
    // `split_auto` looks its pane up only once the program runs.
    let error = rt
        .call(
            "pane.split_auto",
            json!({"pane": "missing-pane", "argv": ["/bin/sh", "-c", "exec sleep 30"]}),
        )
        .unwrap_err();
    assert_eq!(error.code, "not_found");
    assert_eq!(rt.sessions.locked().len(), sessions);
    assert_eq!(rt.model.locked().panes, layout.panes);
    assert_eq!(rt.st.meta.locked().len(), meta);
    assert_eq!(rt.tokens().items.len(), tokens);
    assert!(
        rt.events_after(cursor, Duration::ZERO)
            .iter()
            .all(|e| !e.kind.starts_with("session."))
    );
    let pid = started.lock().unwrap().expect("the program started");
    let until = Instant::now() + Duration::from_secs(30);
    while crate::platform::sys::exists(pid) {
        assert!(Instant::now() < until, "the refused program was not reaped");
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = rt.shutdown(Duration::from_secs(1));
}

#[test]
fn a_closed_tab_comes_back_whole_with_the_pane_reopen_action() {
    let rt = Runtime::new();
    let first = rt
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": "w1", "name": "gone", "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    let tab_id = tab["tab"].as_str().unwrap().to_string();
    let session = tab["session"].as_str().unwrap().to_string();
    let pane = tab["pane"].as_str().unwrap().to_string();
    let tabs = |rt: &Runtime| {
        rt.model
            .locked()
            .workspaces
            .iter()
            .flat_map(|w| w.tabs.iter().map(|t| t.id.clone()))
            .collect::<Vec<_>>()
    };
    assert!(tabs(&rt).contains(&tab_id));

    rt.call("tab.close", json!({"tab": tab_id, "confirm": true}))
        .unwrap();
    assert!(!tabs(&rt).contains(&tab_id));
    assert!(
        rt.session(&session).is_some(),
        "the closed tab's shell is kept for the undo window"
    );

    let back = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(back["tab"], tab_id.as_str());
    assert!(tabs(&rt).contains(&tab_id));
    assert!(rt.model.locked().panes.iter().any(|p| p.id == pane));
    assert!(rt.undo_closed.locked().is_empty());
    assert!(rt.session(first["session"].as_str().unwrap()).is_some());
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn a_closed_tab_ends_when_the_undo_window_is_off() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "mux.undo_close_secs", "value": 0}),
    )
    .unwrap();
    rt.call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": "w1", "name": "gone", "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    let session = tab["session"].as_str().unwrap().to_string();
    rt.call("tab.close", json!({"tab": tab["tab"], "confirm": true}))
        .unwrap();
    assert!(rt.undo_closed.locked().is_empty());
    assert!(rt.call("pane.reopen", json!({})).is_err());
    assert!(!rt.sessions.locked().contains_key(&session));
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn closing_the_only_pane_of_a_tab_and_the_emptied_tab_can_be_reopened() {
    let rt = Runtime::new();
    rt.call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
        .unwrap();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": "w1", "name": "solo", "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    rt.call("pane.close", json!({"pane": tab["pane"], "confirm": true}))
        .unwrap();
    // The window removes a tab that closing left empty.
    rt.call("tab.close", json!({"tab": tab["tab"], "confirm": true}))
        .unwrap();
    let back = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(back["pane"], tab["pane"]);
    assert_eq!(back["tab"], tab["tab"]);
    assert!(rt.model.locked().panes.iter().any(|p| p.id == tab["pane"]));
    let _ = rt.shutdown(Duration::from_secs(5));
}
