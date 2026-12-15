//! State, lifecycle, jobs, event, security and mux requirements (M02/M11 P0 gaps).
//! Each test names the requirement IDs it is evidence for.
mod common;

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Barrier},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, events, runtime::Runtime, server};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "sst{}-{name}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    d
}

fn serve(rt: Arc<Runtime>) -> PathBuf {
    let sock = tmp("sock").join("core.sock");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

fn text(rt: &Arc<Runtime>, session: &str) -> String {
    rt.call("session.read", json!({"session": session}))
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string()
}

fn one_tab(rt: &Arc<Runtime>, argv: &[&str]) -> (String, String, String) {
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let t = rt
        .call("tab.create", json!({"workspace": ws, "argv": argv}))
        .unwrap();
    let pane = t["pane"].as_str().unwrap().to_string();
    let layout = rt.call("layout.get", json!({})).unwrap();
    let session = layout["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == pane.as_str())
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    (ws, pane, session)
}

// ---- STATE-004, STATE-008: cold restart and resume safety -------------------------------

#[test]
fn tab_disclosure_is_workspace_scoped_and_survives_restart() {
    let state = tmp("tab-disclosure").join("layout.json");
    let tab_id;
    let workspace;
    {
        let rt = Runtime::with_state(Some(state.clone()));
        (workspace, _, _) = one_tab(&rt, &["/bin/cat"]);
        let other = rt
            .call("workspace.create", json!({"name": "Other"}))
            .unwrap()["workspace"]
            .clone();
        let tabs = rt
            .call("tab.list", json!({"workspace": workspace}))
            .unwrap();
        tab_id = tabs[0]["tab"].clone();
        assert_eq!(tabs[0].get("collapsed"), Some(&Value::Null));

        let rejected = rt.call(
            "workspace.collapse",
            json!({
                "workspace": other, "tab": tab_id, "collapsed": true
            }),
        );
        assert_eq!(rejected.unwrap_err().code, "not_found");
        let before = rt.call("layout.get", json!({})).unwrap();
        assert_ne!(before["model"]["workspaces"][1]["collapsed"], true);
        rt.call(
            "workspace.collapse",
            json!({
                "workspace": workspace, "tab": tab_id, "collapsed": true
            }),
        )
        .unwrap();
        let after = rt.call("layout.get", json!({})).unwrap();
        assert_eq!(
            after["model"]["workspaces"][0]["tabs"][0]["collapsed"],
            true
        );
        assert_eq!(after["model"]["workspaces"][0]["collapsed"], false);
        assert_eq!(
            after["model"]["active_workspace"],
            before["model"]["active_workspace"]
        );
        assert_eq!(after["rects"], before["rects"]);
        assert_eq!(after["model"]["panes"], before["model"]["panes"]);
    }
    let rt = Runtime::with_state(Some(state));
    let collapsed =
        || rt.call("tab.get", json!({"tab": tab_id})).unwrap()["tab"]["collapsed"].clone();
    assert_eq!(collapsed(), true);
    rt.call(
        "workspace.collapse",
        json!({
            "workspace": workspace, "tab": tab_id, "collapsed": false
        }),
    )
    .unwrap();
    assert_eq!(collapsed(), false);
}

#[test]
fn cold_restart_makes_new_shells_never_replays_and_labels_panes() {
    let dir = tmp("cold");
    let state = dir.join("layout.json");
    let marker = dir.join("ran");
    let script = format!("echo ran >> {}; sleep 30", marker.display());
    let session;
    {
        let rt = Runtime::with_state(Some(state.clone()));
        let (_, _, s) = one_tab(&rt, &["/bin/sh", "-c", &script]);
        session = s;
        wait_for("original command", 5, || marker.exists());
    }
    let rt = Runtime::with_state(Some(state));
    assert!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    let r = rt.cold_restore();
    assert_eq!(r["restored"], json!([session]), "{r}");
    let list = rt.call("session.list", json!({})).unwrap();
    assert_eq!(list[0]["origin"], "restored");
    assert_eq!(list[0]["note"], "restored; original process ended");
    let layout = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(
        layout["model"]["panes"][0]["note"],
        "restored; original process ended"
    );
    // A new login shell, not the old command: the marker was written exactly once.
    thread::sleep(Duration::from_millis(500));
    assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 1);
    // No PID continuity is claimed: the new process answers for itself.
    rt.call(
        "session.send_text",
        json!({"session": session, "text": "echo alive-$((6*7))\n"}),
    )
    .unwrap();
    wait_for("new shell", 10, || text(&rt, &session).contains("alive-42"));
}

#[test]
fn restore_can_be_turned_off() {
    let dir = tmp("off");
    let state = dir.join("layout.json");
    {
        let rt = Runtime::with_state(Some(state.clone()));
        one_tab(&rt, &["/bin/sh", "-c", "sleep 30"]);
    }
    let rt = Runtime::with_state(Some(state));
    rt.call("settings.set", json!({"key":"core.restore","value":"off"}))
        .unwrap();
    let r = rt.cold_restore();
    assert!(
        r["skipped"].is_string() && r["restored"].as_array().unwrap().is_empty(),
        "{r}"
    );
    assert!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn resume_needs_an_explicit_argv_and_never_reads_terminal_output() {
    let dir = tmp("resume");
    let state = dir.join("layout.json");
    let session;
    {
        let rt = Runtime::with_state(Some(state.clone()));
        let (_, _, s) = one_tab(&rt, &["/bin/sh", "-c", "echo 'rm -rf /precious'; sleep 30"]);
        session = s;
        wait_for("banner", 5, || text(&rt, &session).contains("precious"));
    }
    let rt = Runtime::with_state(Some(state));
    rt.cold_restore();
    let e = |v: Value| {
        let e = rt.call("session.resume", v).unwrap_err();
        format!("{}: {}", e.code, e.message)
    };
    assert!(e(json!({"session": session, "argv": []})).starts_with("ambiguous"));
    assert!(e(json!({"session": session, "argv": [""]})).starts_with("ambiguous"));
    assert!(
        e(json!({"session": session, "from_output": true, "argv": ["x"]}))
            .starts_with("invalid_params")
    );
    assert!(e(json!({"session": "s999", "argv": ["x"]})).starts_with("not_resumable"));
    // Nothing was started by any of the refusals.
    assert!(!text(&rt, &session).contains("precious"));
    let ok = rt
        .call(
            "session.resume",
            json!({"session": session, "argv": ["/bin/sh","-c","echo requested-run; sleep 5"]}),
        )
        .unwrap();
    assert_eq!(
        (ok["origin"].as_str(), ok["requested"].as_bool()),
        (Some("resumed"), Some(true))
    );
    wait_for("resumed run", 5, || {
        text(&rt, &session).contains("requested-run")
    });
    assert_eq!(
        rt.call("session.list", json!({})).unwrap()[0]["origin"],
        "resumed"
    );
    // A resumed pane is no longer "restored", so it cannot be resumed again by accident.
    assert!(e(json!({"session": session, "argv": ["/usr/bin/true"]})).starts_with("not_resumable"));
}

// ---- STATE-010: stop / restart / status through the real daemon binary ------------------

fn seyald(sock: &Path, args: &[&str]) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .args(args)
        .arg(sock)
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr),
    )
}

#[test]
fn seyald_stop_restart_discard_and_restore_across_a_real_restart() {
    let dir = tmp("daemon");
    let sock = dir.join("core.sock");
    let start = || {
        Command::new(env!("CARGO_BIN_EXE_seyald"))
            .arg(&sock)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    assert_eq!(seyald(&sock, &["--status"]).0, 3, "not running yet");
    let mut first = start();
    wait_for("daemon", 10, || seyald(&sock, &["--status"]).0 == 0);
    let status = |sock: &Path| -> Value {
        serde_json::from_str(seyald(sock, &["--status"]).1.trim()).unwrap()
    };
    let pid1 = status(&sock)["pid"].as_u64().unwrap();
    let mut c = Client::connect(&sock).unwrap();
    let ws = c.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    c.call(
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh","-c","sleep 60"]}),
    )
    .unwrap();
    // a running job makes --if-idle refuse (exit 4) and nothing stops
    let j = c
        .call("job.start", json!({"argv":["/bin/sh","-c","sleep 60"]}))
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    let (code, out) = seyald(&sock, &["--stop", "--if-idle"]);
    assert_eq!(code, 4, "{out}");
    assert!(
        out.contains("busy") && out.contains("jobs running"),
        "{out}"
    );
    assert_eq!(seyald(&sock, &["--status"]).0, 0);
    // discard without --yes is refused and deletes nothing
    let (code, out) = seyald(&sock, &["--stop", "--discard"]);
    assert_eq!(code, 4, "{out}");
    assert!(out.contains("confirm_required"), "{out}");
    assert!(dir.join("layout.json").exists());
    c.call("job.cancel", json!({"job": j, "grace_ms": 200}))
        .unwrap();
    c.call("job.wait", json!({"job": j, "timeout_ms": 5000}))
        .unwrap();
    drop(c);
    // restart: a different process comes back and restores the pane as a new shell
    let (code, out) = seyald(&sock, &["--stop", "--if-idle", "--restart"]);
    assert_eq!(code, 0, "{out}");
    let _ = first.wait();
    wait_for("restarted daemon", 15, || {
        seyald(&sock, &["--status"]).0 == 0 && status(&sock)["pid"].as_u64() != Some(pid1)
    });
    let mut c = Client::connect(&sock).unwrap();
    let list = c.call("session.list", json!({})).unwrap();
    assert_eq!(list[0]["origin"], "restored", "{list}");
    drop(c);
    // plain stop ends it for good; with --discard --yes the saved layout is deleted
    let (code, out) = seyald(&sock, &["--stop", "--discard", "--yes"]);
    assert_eq!(code, 0, "{out}");
    wait_for("daemon gone", 10, || seyald(&sock, &["--status"]).0 == 3);
    assert!(
        !dir.join("layout.json").exists(),
        "discard deleted the saved layout"
    );
}

#[test]
fn core_stop_flags_are_checked_in_process() {
    let dir = tmp("stop");
    let state = dir.join("layout.json");
    let rt = Runtime::with_state(Some(state.clone()));
    let stopped = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let s = stopped.clone();
    rt.set_shutdown_hook(move || {
        s.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    one_tab(&rt, &["/bin/sh", "-c", "sleep 30"]);
    let e = rt.call("core.stop", json!({"discard": true})).unwrap_err();
    assert_eq!(e.code, "confirm_required");
    let e = rt
        .call(
            "core.stop",
            json!({"discard": true, "confirm": "discard", "restart": true}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert_eq!(stopped.load(std::sync::atomic::Ordering::SeqCst), 0);
    let r = rt.call("core.stop", json!({"restart": true})).unwrap();
    assert_eq!(
        (r["stopping"].as_bool(), r["restart"].as_bool()),
        (Some(true), Some(true))
    );
    assert!(rt.restart_requested());
    let r = rt.call("core.stop", json!({"restore": false})).unwrap();
    assert_eq!(r["restore_next_start"], false);
    assert_eq!(
        rt.call("settings.get", json!({"key":"core.restore"}))
            .unwrap()["value"],
        "off"
    );
    assert!(state.exists());
    rt.call("core.stop", json!({"discard": true, "confirm": "discard"}))
        .unwrap();
    assert!(!state.exists());
    assert_eq!(stopped.load(std::sync::atomic::Ordering::SeqCst), 3);
    // no later save brings the discarded file back
    rt.call("workspace.create", json!({"name":"again"}))
        .unwrap();
    assert!(!state.exists());
}

// ---- STATE-019: schema, migration, backup, rollback --------------------------------------

#[test]
fn state_schema_migrates_old_files_with_backup_and_rolls_back() {
    let dir = tmp("schema");
    let state = dir.join("layout.json");
    // Build a real v1 file (the bare model) from a v3 save.
    {
        let rt = Runtime::with_state(Some(state.clone()));
        one_tab(&rt, &["/bin/sh", "-c", "sleep 30"]);
    }
    let v3: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    assert_eq!(v3["schema"], 3);
    let old = serde_json::to_vec(&v3["model"]).unwrap();
    std::fs::write(&state, &old).unwrap();

    let rt = Runtime::with_state(Some(state.clone()));
    let info = rt.call("state.info", json!({})).unwrap();
    assert_eq!(
        (info["found"].as_u64(), info["migrated_from"].as_u64()),
        (Some(1), Some(1)),
        "{info}"
    );
    let backup = PathBuf::from(info["backup"].as_str().unwrap());
    assert_eq!(
        std::fs::read(&backup).unwrap(),
        old,
        "backup is the untouched old file"
    );
    let now: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    assert_eq!(
        now["schema"], 3,
        "migrated file is rewritten in the new format"
    );
    assert_eq!(now["model"], v3["model"], "no layout data lost");
    assert_eq!(
        rt.call("layout.get", json!({})).unwrap()["model"],
        v3["model"]
    );

    // Roll back for an older build: the old bytes come back and saving is frozen.
    let r = rt.call("state.rollback", json!({})).unwrap();
    assert_eq!(r["restart_required"], true);
    assert_eq!(std::fs::read(&state).unwrap(), old);
    rt.call("workspace.create", json!({"name":"x"})).unwrap();
    assert_eq!(
        std::fs::read(&state).unwrap(),
        old,
        "frozen: nothing overwrites the rolled-back file"
    );
    // ...and the old file still loads in the new build.
    // Only the id counter differs: the workspace made while frozen issued an id, and the id mark
    // (F11, `layout-id-hwm`) keeps it from being issued again.
    let again = Runtime::with_state(Some(state));
    let mut live = again.call("layout.get", json!({})).unwrap()["model"].clone();
    let mut saved = v3["model"].clone();
    assert!(live["next"].as_u64() > saved["next"].as_u64());
    live["next"] = json!(0);
    saved["next"] = json!(0);
    assert_eq!(live, saved);
}

#[test]
fn state_schema_tiles_legacy_overlays_with_equal_area_and_keeps_all_sessions() {
    let dir = tmp("tiled-migration");
    let state = dir.join("layout.json");
    let leaf = |id| json!({"type": "pane", "pane": id});
    let old_split = |a, b| json!({"type":"split","dir":"down","ratio":0.7,"a":leaf(a),"b":leaf(b)});
    let old = json!({
        "schema": 2, "revision": 42,
        "model": {
            "next": 10,
            "active_workspace": 0,
            "panes": (1..=6).map(|i| json!({
                "id": format!("p{i}"), "session": format!("s{i}"), "title": ""
            })).collect::<Vec<_>>(),
            "workspaces": [{
                "id": "w1", "name": "Main", "active_tab": 0,
                "tabs": [{
                    "id": "t1", "name": "Mixed", "root": old_split("p1", "p2"),
                    "floats": [{"pane": "p3", "minimized": true}],
                    "scratch_hidden": ["p3"], "focus": "p3", "zoomed": "p3", "autobalance": false
                }, {
                    "id": "t2", "name": "Free", "root": null, "layout_mode": "free_float",
                    "previous_root": old_split("p4", "p5"),
                    "floats": [{"pane":"p4"}, {"pane":"p5", "minimized":true}, {"pane":"p6"}],
                    "focus": "p4"
                }]
            }]
        }
    });
    let bytes = serde_json::to_vec(&old).unwrap();
    std::fs::write(&state, &bytes).unwrap();
    let rt = Runtime::with_state(Some(state.clone()));
    let info = rt.call("state.info", json!({})).unwrap();
    assert_eq!(info["migrated_from"], 2);
    assert_eq!(
        std::fs::read(dir.join("layout.json.v2.bak")).unwrap(),
        bytes
    );
    let current = rt.call("layout.get", json!({})).unwrap();
    let records = current["model"]["panes"].as_array().unwrap();
    assert_eq!(records.len(), 6);
    for (i, pane) in records.iter().enumerate() {
        assert_eq!(pane["id"], format!("p{}", i + 1));
        assert_eq!(pane["session"], format!("s{}", i + 1));
    }
    for (tab, panes) in [("t1", ["p1", "p2", "p3"]), ("t2", ["p4", "p5", "p6"])] {
        let tiles = current["rects"][tab].as_array().unwrap();
        assert_eq!(tiles.len(), panes.len());
        for (tile, pane) in tiles.iter().zip(panes) {
            assert_eq!(tile["pane"], pane);
            let rect = &tile["rect"];
            let area = rect[2].as_f64().unwrap() * rect[3].as_f64().unwrap();
            assert!((area - 1.0 / 3.0).abs() < 1e-6, "{tile}");
        }
    }
    let saved: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    assert_eq!(saved["schema"], 3);
    assert_eq!(saved["revision"], 42);
    assert_eq!(saved["model"]["workspaces"][0]["tabs"][0]["focus"], "p3");
    assert!(
        saved["model"]["workspaces"][0]["tabs"][0]
            .get("floats")
            .is_none()
    );
    assert_eq!(
        saved["model"]["workspaces"][0]["tabs"][1]["layout_mode"],
        "bsp"
    );
    drop(rt);

    // An interrupted upgrade can leave the last good snapshot in schema 2.
    std::fs::remove_file(dir.join("layout.json.v2.bak")).unwrap();
    std::fs::write(&state, b"{ truncated").unwrap();
    let recovered = Runtime::with_state(Some(state));
    assert_eq!(
        std::fs::read(dir.join("layout.json.v2.bak")).unwrap(),
        bytes
    );
    assert!(recovered.call("state.info", json!({})).unwrap()["recovered_from"].is_string());
    assert_eq!(recovered.call("layout.get", json!({})).unwrap(), current);
}

#[test]
fn newer_or_corrupt_state_is_never_overwritten() {
    let dir = tmp("future");
    let state = dir.join("layout.json");
    let future = br#"{"schema":99,"model":{"anything":true}}"#.to_vec();
    std::fs::write(&state, &future).unwrap();
    let rt = Runtime::with_state(Some(state.clone()));
    let info = rt.call("state.info", json!({})).unwrap();
    assert!(info["frozen"].as_str().unwrap().contains("newer"), "{info}");
    rt.call("workspace.create", json!({"name":"x"})).unwrap();
    assert_eq!(std::fs::read(&state).unwrap(), future);

    let dir = tmp("corrupt");
    let state = dir.join("layout.json");
    std::fs::write(&state, b"{ not json").unwrap();
    let rt = Runtime::with_state(Some(state.clone()));
    let info = rt.call("state.info", json!({})).unwrap();
    let aside = PathBuf::from(info["quarantined"].as_str().unwrap());
    assert_eq!(std::fs::read(aside).unwrap(), b"{ not json");
    rt.call("workspace.create", json!({"name":"fresh"}))
        .unwrap();
    assert!(serde_json::from_slice::<Value>(&std::fs::read(&state).unwrap()).is_ok());
}

// ---- STATE-023: layout revisions ---------------------------------------------------------

#[test]
fn layout_edits_are_serialized_and_stale_ones_conflict() {
    let rt = Runtime::new();
    let r0 = rt.call("layout.get", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    rt.call("workspace.create", json!({"name":"a"})).unwrap();
    let r1 = rt.call("layout.get", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    assert_eq!(r1, r0 + 1);
    let e = rt
        .call(
            "workspace.create",
            json!({"name":"b","expected_revision": r0}),
        )
        .unwrap_err();
    assert_eq!(e.code, "conflict");
    assert!(e.message.contains(&r1.to_string()));
    // Many clients race from the same revision: exactly one edit lands.
    let barrier = Arc::new(Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let (rt, b) = (rt.clone(), barrier.clone());
            thread::spawn(move || {
                b.wait();
                rt.call(
                    "workspace.create",
                    json!({"name": format!("r{i}"), "expected_revision": r1}),
                )
                .is_ok()
            })
        })
        .collect();
    let won = handles
        .into_iter()
        .map(|h| h.join().unwrap())
        .filter(|x| *x)
        .count();
    assert_eq!(won, 1);
    assert_eq!(
        rt.call("layout.get", json!({})).unwrap()["revision"],
        r1 + 1
    );
    // Reads do not bump it; the revision survives a restart.
    let dir = tmp("rev");
    let state = dir.join("layout.json");
    let rt = Runtime::with_state(Some(state.clone()));
    rt.call("workspace.create", json!({"name":"a"})).unwrap();
    let r = rt.call("layout.get", json!({})).unwrap()["revision"]
        .as_u64()
        .unwrap();
    assert_eq!(rt.call("layout.get", json!({})).unwrap()["revision"], r);
    drop(rt);
    assert_eq!(
        Runtime::with_state(Some(state))
            .call("layout.get", json!({}))
            .unwrap()["revision"],
        r
    );
}

// ---- STATE-018: event sequence, gaps, duplicates ----------------------------------------

#[test]
fn events_have_monotonic_seq_gap_detection_and_idempotent_cursor() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let mut c = Client::connect(&sock).unwrap();
    for i in 0..5 {
        rt.emit("test.tick", json!({"i": i}));
    }
    let a = c.poll_events(0, 0).unwrap();
    assert_eq!(a["gap"], false);
    let seqs: Vec<u64> = a["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "{seqs:?}");
    // The same page twice changes nothing for a cursor.
    let mut cur = events::poll::Cursor::default();
    let first = cur.apply(&a);
    assert_eq!(first.fresh.len(), 5);
    assert!(!first.gap);
    let dup = cur.apply(&a);
    assert!(dup.fresh.is_empty() && !dup.gap);
    // Overflow the retained history: an old cursor must be told to resync.
    for i in 0..5000 {
        rt.emit("test.flood", json!({"i": i}));
    }
    let g = c.poll_events(seqs[0], 0).unwrap();
    assert_eq!(
        (g["gap"].as_bool(), g["gap_reason"].as_str()),
        (Some(true), Some("evicted")),
        "{g}"
    );
    assert_eq!(g["events"], json!([]));
    assert_eq!(
        g["resync"]["actions"],
        json!(["layout.get", "session.list"])
    );
    let last = g["resync"]["then_poll_after"].as_u64().unwrap();
    assert_eq!(last, g["last_seq"].as_u64().unwrap());
    assert!(cur.apply(&g).gap);
    assert_eq!(cur.last, last, "cursor jumps to the snapshot point");
    let ok = c.poll_events(last, 0).unwrap();
    assert_eq!(ok["gap"], false);
    // A different daemon boot (restart) or a cursor ahead of the daemon is a gap too.
    let ahead = c.call("events.poll", json!({"after": last + 100})).unwrap();
    assert_eq!(ahead["gap_reason"], "ahead");
    let other = c
        .call("events.poll", json!({"after": last, "boot": "old-boot"}))
        .unwrap();
    assert_eq!(other["gap_reason"], "restarted");
    let mut c2 = events::poll::Cursor {
        last: 10,
        boot: Some("old-boot".into()),
    };
    assert!(c2.apply(&c.poll_events(last, 0).unwrap()).gap);
    // A hole in the sequence is flagged by the cursor itself.
    let holey = json!({"boot": "b", "gap": false, "last_seq": 9, "events": [{"seq": 3, "kind": "x", "data": null}, {"seq": 5, "kind": "x", "data": null}]});
    let mut c3 = events::poll::Cursor {
        last: 2,
        boot: Some("b".into()),
    };
    assert!(c3.apply(&holey).gap);
}

// ---- STATE-011/012/014/015: jobs -----------------------------------------------------------

fn job_start(c: &mut Client, v: Value) -> String {
    c.call("job.start", v).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn jobs_take_env_keep_exit_code_and_signal_and_timeout_is_not_failure() {
    let rt = Runtime::new();
    let mut c = Client::connect(&serve(rt)).unwrap();
    let j = job_start(
        &mut c,
        json!({"argv":["/bin/sh","-c","echo \"$SEYAL_T:$PWD\"; exit 3"],"env":{"SEYAL_T":"v1"},"cwd":"/tmp"}),
    );
    let w = c
        .call("job.wait", json!({"job": j, "timeout_ms": 5000}))
        .unwrap();
    assert_eq!(
        (
            w["state"].as_str(),
            w["exit"].as_i64(),
            w["timed_out"].as_bool()
        ),
        (Some("failed"), Some(3), Some(false)),
        "{w}"
    );
    assert_eq!(w["env"], json!(["SEYAL_T"]), "names only, never values");
    assert!(
        c.call("job.output", json!({"job": j})).unwrap()["text"]
            .as_str()
            .unwrap()
            .starts_with("v1:")
    );
    let e = c
        .call(
            "job.start",
            json!({"argv":["/usr/bin/true"],"env":{"A=B":"x"}}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("invalid_params"), "{e}");

    let k = job_start(&mut c, json!({"argv":["/bin/sh","-c","kill -9 $$"]}));
    let w = c
        .call("job.wait", json!({"job": k, "timeout_ms": 5000}))
        .unwrap();
    assert_eq!(
        (
            w["state"].as_str(),
            w["exit"].is_null(),
            w["signal"].as_i64(),
            w["signal_name"].as_str()
        ),
        (Some("failed"), true, Some(9), Some("SIGKILL")),
        "{w}"
    );

    // A wait that times out reports it, and the job is neither failed nor stopped.
    let s = job_start(
        &mut c,
        json!({"argv":["/bin/sh","-c","sleep 1; echo done-late"]}),
    );
    let w = c
        .call("job.wait", json!({"job": s, "timeout_ms": 100}))
        .unwrap();
    assert_eq!(
        (w["state"].as_str(), w["timed_out"].as_bool()),
        (Some("running"), Some(true)),
        "{w}"
    );
    let w = c
        .call("job.wait", json!({"job": s, "timeout_ms": 8000}))
        .unwrap();
    assert_eq!(
        (
            w["state"].as_str(),
            w["exit"].as_i64(),
            w["timed_out"].as_bool()
        ),
        (Some("succeeded"), Some(0), Some(false)),
        "{w}"
    );
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks existence.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[test]
fn cancel_escalates_term_to_kill_over_the_whole_tree_and_reports_survivors() {
    let rt = Runtime::new();
    let mut c = Client::connect(&serve(rt)).unwrap();
    // Ignores TERM, and so does its child: only KILL ends them.
    let j = job_start(
        &mut c,
        json!({"argv":["/bin/sh","-c","trap '' TERM; sleep 120 & echo child=$!; wait"]}),
    );
    let w = c
        .call(
            "job.wait",
            json!({"job": j, "contains": "child=", "timeout_ms": 5000}),
        )
        .unwrap();
    assert_eq!(w["matched"], true);
    let out = c.call("job.output", json!({"job": j})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    let child: i32 = out.trim().strip_prefix("child=").unwrap().parse().unwrap();
    assert!(alive(child));
    let r = c
        .call("job.cancel", json!({"job": j, "grace_ms": 300}))
        .unwrap();
    assert_eq!(r["cancelled"], true);
    let t0 = Instant::now();
    wait_for("cancel report", 10, || {
        c.call("job.get", json!({"job": j})).unwrap()["cancel"]["phase"] == "done"
    });
    let g = c.call("job.get", json!({"job": j})).unwrap();
    assert_eq!(g["state"], "cancelled");
    assert!(t0.elapsed() < Duration::from_secs(30)); // a failure bound only
    assert_eq!(g["cancel"]["survivors"], json!([]), "{g}");
    assert_eq!(g["cancel"]["uncertain"], false);
    wait_for("child gone", 5, || !alive(child));

    // A descendant that leaves the process group (new session) is still found by parentage.
    if Command::new("python3")
        .arg("-c")
        .arg("pass")
        .status()
        .is_ok_and(|s| s.success())
    {
        let code = "import os,sys,time\npid=os.fork()\nif pid==0:\n os.setsid(); time.sleep(120)\nelse:\n print('child=%d'%pid); sys.stdout.flush(); time.sleep(120)";
        let j = job_start(&mut c, json!({"argv":["python3","-c",code]}));
        c.call(
            "job.wait",
            json!({"job": j, "contains": "child=", "timeout_ms": 10000}),
        )
        .unwrap();
        let out = c.call("job.output", json!({"job": j})).unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string();
        let child: i32 = out.trim().strip_prefix("child=").unwrap().parse().unwrap();
        c.call("job.cancel", json!({"job": j, "grace_ms": 500}))
            .unwrap();
        wait_for("cancel report", 10, || {
            c.call("job.get", json!({"job": j})).unwrap()["cancel"]["phase"] == "done"
        });
        wait_for("escaped child gone", 5, || !alive(child));
    }
}

#[test]
fn detached_jobs_keep_running_with_timestamped_bounded_logs_and_retention() {
    let rt = Runtime::new();
    let sock = serve(rt);
    let j = {
        let mut a = Client::connect(&sock).unwrap();
        job_start(
            &mut a,
            json!({"argv":["/bin/sh","-c","echo one; sleep 0.4; echo two >&2; sleep 0.4; echo three"],"retain_secs":1}),
        )
    }; // the starting client is gone: the job carries on without it
    let mut b = Client::connect(&sock).unwrap();
    let w = b
        .call("job.wait", json!({"job": j, "timeout_ms": 10000}))
        .unwrap();
    assert_eq!(w["state"], "succeeded", "{w}");
    let log = b.call("job.log", json!({"job": j})).unwrap();
    let chunks = log["chunks"].as_array().unwrap();
    let joined: String = chunks.iter().map(|c| c["text"].as_str().unwrap()).collect();
    assert_eq!(joined, "one\ntwo\nthree\n");
    assert_eq!(chunks[1]["stream"], "stderr");
    let ts: Vec<u64> = chunks
        .iter()
        .map(|c| c["ts_ms"].as_u64().unwrap())
        .collect();
    assert!(
        ts.windows(2).all(|w| w[0] <= w[1]) && ts[2] - ts[0] >= 600,
        "{ts:?}"
    );
    let after = chunks[0]["seq"].as_u64().unwrap();
    let rest = b
        .call("job.log", json!({"job": j, "after_seq": after}))
        .unwrap();
    assert_eq!(rest["chunks"].as_array().unwrap().len(), chunks.len() - 1);
    // Retention is explicit: it expires on its own.
    assert!(w["retain_secs"] == 1);
    wait_for("retention", 8, || {
        b.call("job.get", json!({"job": j})).is_err()
    });
    // Output is bounded: a flood keeps the tail and counts what it dropped.
    let big = job_start(
        &mut b,
        json!({"argv":["/bin/sh","-c","head -c 3000000 /dev/zero | tr '\\0' x"]}),
    );
    let w = b
        .call("job.wait", json!({"job": big, "timeout_ms": 20000}))
        .unwrap();
    assert!(
        w["output_bytes"].as_u64().unwrap() <= 1024 * 1024
            && w["output_dropped"].as_u64().unwrap() > 1_000_000,
        "{w}"
    );
    assert!(b.call("job.log", json!({"job": big})).unwrap()["gap"].is_boolean());
    b.call("job.purge", json!({"job": big})).unwrap();
    assert!(b.call("job.get", json!({"job": big})).is_err());
}

// ---- STATE-021: discovery ------------------------------------------------------------------

#[test]
fn socket_directories_must_be_private_and_legacy_sockets_do_not_split_the_brain() {
    use std::os::unix::fs::PermissionsExt;
    let open = tmp("open");
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o775)).unwrap();
    assert!(
        server::check_dir(&open.join("core.sock"))
            .unwrap_err()
            .to_string()
            .contains("writable")
    );
    let e = server::serve_with(Runtime::new(), &open.join("core.sock"), &[])
        .unwrap_err()
        .to_string();
    assert!(e.contains("writable"), "{e}");
    let shut = tmp("shut");
    assert!(server::check_dir(&shut.join("core.sock")).is_ok());

    // A live daemon on the "legacy" path: a second daemon refuses; discovery finds the live one.
    let legacy = serve(Runtime::new());
    let fresh = tmp("fresh").join("core.sock");
    let e = server::serve_with(Runtime::new(), &fresh, std::slice::from_ref(&legacy))
        .unwrap_err()
        .to_string();
    assert!(e.contains("already listening"), "{e}");
    let d = server::discover_in(&[fresh.clone(), legacy.clone()]);
    assert_eq!((d.live, d.socket.as_path()), (true, legacy.as_path()));
    let none = server::discover_in(std::slice::from_ref(&fresh));
    assert_eq!((none.live, none.socket), (false, fresh.clone()));
    // A sockets in an insecure directory is ignored even if something answers there.
    let wide = tmp("wide");
    let wide_sock = wide.join("core.sock");
    let _l = std::os::unix::net::UnixListener::bind(&wide_sock).unwrap();
    std::fs::set_permissions(&wide, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(!server::discover_in(&[wide_sock]).live);
    // A stale legacy socket file is migrated away (removed) when the new daemon starts.
    let stale_dir = tmp("stale");
    let stale = stale_dir.join("core.sock");
    drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
    assert!(stale.exists());
    let new = tmp("new").join("core.sock");
    let (n, st) = (new.clone(), stale.clone());
    thread::spawn(move || server::serve_with(Runtime::new(), &n, &[st]).unwrap());
    wait_for("new daemon", 5, || new.exists());
    assert!(!stale.exists());
}

// ---- STATE-022, AGT-001, CORE-008: headless defaults, arbitrary harness, key modes ---------

#[test]
fn headless_create_has_documented_defaults_and_ignores_client_appearance() {
    let rt = Runtime::new();
    let mut c = Client::connect(&serve(rt)).unwrap();
    let before = c
        .call("settings.get", json!({"key":"term.font_size"}))
        .unwrap();
    let s = c
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","echo T=$TERM C=$COLORTERM; stty size; sleep 5"],
        "font_size": 99, "theme": "light", "dark": true}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let w = c
        .call(
            "session.wait",
            json!({"session": s, "contains": "24 80", "timeout_ms": 10000}),
        )
        .unwrap();
    let t = w["text"].as_str().unwrap();
    assert!(
        t.contains("T=xterm-256color C=truecolor") && t.contains("24 80"),
        "{t}"
    );
    assert_eq!(
        c.call("settings.get", json!({"key":"term.font_size"}))
            .unwrap(),
        before
    );
    let s2 = c
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","stty size; sleep 5"],"cols":100,"rows":30}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let w = c
        .call(
            "session.wait",
            json!({"session": s2, "contains": "30 100", "timeout_ms": 10000}),
        )
        .unwrap();
    assert_eq!(w["matched"], true, "{w}");
}

#[test]
fn any_installed_program_runs_in_a_pty_without_vendor_assumptions() {
    let rt = Runtime::new();
    // Stands in for a third-party coding harness: any argv, a tty on stdin, input echoed back.
    let s = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","[ -t 0 ] && [ -t 1 ] && echo tty-ok; exec cat"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for("tty", 10, || text(&rt, &s).contains("tty-ok"));
    rt.call(
        "session.send_text",
        json!({"session": s, "text": "harness-says-hi\n"}),
    )
    .unwrap();
    wait_for("echo", 10, || {
        text(&rt, &s).matches("harness-says-hi").count() >= 2
    });
    let e = rt.call(
        "session.create",
        json!({"argv":["/definitely/not/installed"]}),
    );
    assert!(
        e.is_err(),
        "a missing program is an explicit error or an exited session, not a silent shell"
    );
}

#[test]
fn encode_key_follows_the_modes_the_program_negotiated() {
    let rt = Runtime::new();
    // `cat -v` is line buffered: a newline after each key makes it print what it received.
    let key = |s: &str, k: Value| {
        let mut p = json!({"session": s});
        p.as_object_mut()
            .unwrap()
            .extend(k.as_object().unwrap().clone());
        rt.call("session.send_key", p).unwrap();
        rt.call("session.send_text", json!({"session": s, "text": "\n"}))
            .unwrap();
    };
    let mk = |prelude: &str| -> String {
        let script = format!("printf '{prelude}'; stty raw -echo; echo ready; exec cat -v");
        let s = rt
            .call("session.create", json!({"argv":["/bin/sh","-c",script]}))
            .unwrap()["session"]
            .as_str()
            .unwrap()
            .to_string();
        wait_for("ready", 10, || text(&rt, &s).contains("ready"));
        thread::sleep(Duration::from_millis(150));
        s
    };
    // Legacy (nothing negotiated): shift+Enter uses the xterm form, never CSI-u.
    let plain = mk("");
    key(&plain, json!({"key":"Enter","shift":true}));
    wait_for("legacy", 10, || text(&rt, &plain).contains("^[[27;2;13~"));
    assert!(!text(&rt, &plain).contains("^[[13;2u"));
    // Kitty keyboard protocol (flags=1): shift+Enter is CSI 13;2 u.
    let kitty = mk("\\033[>1u");
    key(&kitty, json!({"key":"Enter","shift":true}));
    wait_for("kitty", 10, || text(&rt, &kitty).contains("^[[13;2u"));
    // modifyOtherKeys level 2: ctrl+a is CSI 27;5;97 ~, not 0x01.
    let mok = mk("\\033[>4;2m");
    key(&mok, json!({"key":"a","ctrl":true}));
    wait_for("modifyOtherKeys", 10, || {
        text(&rt, &mok).contains("^[[27;5;97~")
    });
}

// ---- STATE-023/ACT-011: context in events ---------------------------------------------------

#[test]
fn events_carry_the_client_and_origin_that_caused_them() {
    let rt = Runtime::new();
    let mut c = Client::connect(&serve(rt)).unwrap();
    let s = c
        .call("session.create", json!({"argv":["/bin/sh","-c","sleep 5"]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let ev = c.poll_events(0, 0).unwrap();
    let e = ev["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "session.created" && e["data"]["session"] == s.as_str())
        .unwrap();
    assert_eq!(e["data"]["ctx"]["origin"], "socket");
    let me = e["data"]["ctx"]["client"].as_str().unwrap().to_string();
    assert!(me.starts_with('c'));
    // In-process callers have no ctx.
    let rt2 = Runtime::new();
    rt2.call("session.create", json!({"argv":["/bin/sh","-c","sleep 5"]}))
        .unwrap();
    assert!(
        rt2.call("events.poll", json!({"after":0})).unwrap()[0]["data"]
            .get("ctx")
            .is_none()
    );
}

// ---- SEC-004/006/011/020, REMOTE-009, CORE-022 ----------------------------------------------

#[test]
fn info_states_the_tool_policy_limit_and_no_telemetry() {
    let rt = Runtime::new();
    let i = rt.call("core.info", json!({})).unwrap();
    assert_eq!(i["tool_policy"]["raw_pty"], "not_enforced");
    assert_eq!(i["telemetry"], false);
    assert_eq!(i["state_schema"], 3);
    assert!(
        i["tool_policy"]["note"]
            .as_str()
            .unwrap()
            .contains("cannot restrict")
    );
}

#[test]
fn restricted_connections_cannot_reach_other_sessions_panes_or_hosts() {
    let rt = Runtime::new();
    let (_, p1, s1) = one_tab(&rt, &["/bin/sh", "-c", "sleep 30"]);
    let t2 = rt.call("tab.create", json!({"workspace": rt.call("layout.get", json!({})).unwrap()["model"]["workspaces"][0]["id"], "argv":["/bin/sh","-c","sleep 30"]})).unwrap();
    let p2 = t2["pane"].as_str().unwrap().to_string();
    let s2 = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let sock = serve(rt);
    let mut c = Client::connect(&sock).unwrap();
    let r = c
        .call(
            "core.restrict",
            json!({"scopes":["read","input"],"target":{"sessions":[s1],"panes":[p1]}}),
        )
        .unwrap();
    assert_eq!(r["target"]["sessions"], json!([s1]));
    assert!(c.call("session.read", json!({"session": s1})).is_ok());
    for (m, p) in [
        ("session.read", json!({"session": s2})),
        ("session.send_text", json!({"session": s2, "text": "x"})),
        ("pane.title", json!({"pane": p2, "title": "x"})),
        ("host.status", json!({"host_id": "h1"})),
        ("session.list", json!({})),
    ] {
        let e = c.call(m, p).unwrap_err().to_string();
        assert!(e.starts_with("denied"), "{m}: {e}");
    }
    // narrowing again never widens
    c.call("core.restrict", json!({"target":{"sessions":[s2]}}))
        .unwrap();
    assert!(
        c.call("session.read", json!({"session": s1}))
            .unwrap_err()
            .to_string()
            .starts_with("denied")
    );
    assert!(
        c.call("session.read", json!({"session": s2}))
            .unwrap_err()
            .to_string()
            .starts_with("denied"),
        "intersection of s1 and s2 is empty"
    );
    // a connection restricted to a host sees that host only
    let mut h = Client::connect(&sock).unwrap();
    h.call(
        "core.restrict",
        json!({"scopes":["read"],"target":{"hosts":["h1"]}}),
    )
    .unwrap();
    assert!(
        !h.call("host.status", json!({"host_id": "h2"}))
            .unwrap_err()
            .to_string()
            .contains("not_found")
    );
    assert!(
        h.call("host.status", json!({"host_id": "h1"}))
            .unwrap_err()
            .to_string()
            .contains("not_found"),
        "allowed through the gate; the host just does not exist"
    );
}

#[test]
fn verb_scopes_task_control_admin_are_distinct() {
    let rt = Runtime::new();
    let sock = serve(rt);
    let mut t = Client::connect(&sock).unwrap();
    t.call("core.restrict", json!({"scopes":["read","task"]}))
        .unwrap();
    let j = job_start(&mut t, json!({"argv":["/usr/bin/true"]}));
    assert!(t.call("job.get", json!({"job": j})).is_ok());
    for m in [
        "session.create",
        "workspace.create",
        "privacy.export",
        "core.stop",
    ] {
        assert!(
            t.call(m, json!({}))
                .unwrap_err()
                .to_string()
                .starts_with("denied"),
            "{m}"
        );
    }
    let mut ctl = Client::connect(&sock).unwrap();
    ctl.call("core.restrict", json!({"scopes":["control"]}))
        .unwrap();
    assert!(
        ctl.call("job.start", json!({"argv":["/usr/bin/true"]}))
            .is_ok(),
        "control implies task"
    );
    assert!(
        ctl.call("privacy.export", json!({}))
            .unwrap_err()
            .to_string()
            .starts_with("denied"),
        "control is not admin"
    );
    let mut adm = Client::connect(&sock).unwrap();
    adm.call("core.restrict", json!({"scopes":["admin"]}))
        .unwrap();
    assert!(adm.call("privacy.export", json!({})).is_ok());
    assert!(
        adm.call("job.start", json!({"argv":["/usr/bin/true"]}))
            .unwrap_err()
            .to_string()
            .starts_with("denied")
    );
}

#[test]
fn devices_are_revoked_by_subject_and_live_connections_drop() {
    let dir = tmp("revoke");
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    let s = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let mk = |scopes: Value| {
        rt.call(
            "token.issue",
            json!({"label":"d","kind":"device","subject":"pixel","scopes":scopes,"ttl_secs":600}),
        )
        .unwrap()
    };
    let t1 = mk(json!(["read"]));
    let t2 = mk(json!(["read"]));
    let other = rt
        .call(
            "token.issue",
            json!({"label":"o","kind":"agent","subject":"bot","scopes":["read"],"ttl_secs":600}),
        )
        .unwrap();
    let sock = serve(rt.clone());
    let mut a = Client::connect(&sock).unwrap();
    a.call("core.auth", json!({"token": t1["token"]})).unwrap();
    assert!(a.call("session.list", json!({})).is_ok());
    let mut bot = Client::connect(&sock).unwrap();
    bot.call("core.auth", json!({"token": other["token"]}))
        .unwrap();
    let r = rt
        .call("token.revoke_subject", json!({"subject":"pixel"}))
        .unwrap();
    assert_eq!(r["revoked"], 2);
    assert!(
        a.call("session.list", json!({}))
            .unwrap_err()
            .to_string()
            .starts_with("auth_failed")
    );
    assert!(
        Client::connect(&sock)
            .unwrap()
            .call("core.auth", json!({"token": t2["token"]}))
            .unwrap_err()
            .to_string()
            .contains("revoked")
    );
    assert!(
        bot.call("session.list", json!({})).is_ok(),
        "other subjects are untouched"
    );
    let _ = s;
}

#[test]
fn privacy_export_redacts_delete_confirms_and_nothing_phones_home() {
    let dir = tmp("priv");
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    rt.call(
        "settings.set",
        json!({"key":"term.font_family","value":"Hunter2Mono"}),
    )
    .unwrap();
    let tok = rt
        .call(
            "token.issue",
            json!({"label":"d","kind":"device","subject":"pixel","scopes":["read"],"ttl_secs":600}),
        )
        .unwrap();
    let secret = tok["token"].as_str().unwrap().to_string();
    let plain = rt.call("privacy.export", json!({})).unwrap().to_string();
    assert!(plain.contains("Hunter2Mono"));
    assert!(
        !plain.contains(&secret),
        "the token secret is never exported"
    );
    rt.call("privacy.config", json!({"redact":["hunter2"]}))
        .unwrap();
    let masked = rt.call("privacy.export", json!({})).unwrap().to_string();
    assert!(
        !masked.to_lowercase().contains("hunter2") && masked.contains("***Mono"),
        "{masked}"
    );
    assert_eq!(rt.redact_text("my HUNTER2 pass"), "my *** pass");
    assert_eq!(rt.redact_text("password=abc"), "password= ***");
    // the configuration survives a restart
    drop(rt);
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    assert_eq!(
        rt.call("privacy.config", json!({})).unwrap()["redact"],
        json!(["hunter2"])
    );
    assert_eq!(
        rt.call("privacy.delete", json!({"what":["settings"]}))
            .unwrap_err()
            .code,
        "confirm_required"
    );
    assert_eq!(
        rt.call(
            "privacy.delete",
            json!({"what":["bogus"],"confirm":"delete"})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    rt.call(
        "privacy.delete",
        json!({"what":["settings","tokens","keybindings"],"confirm":"delete"}),
    )
    .unwrap();
    assert_eq!(
        rt.call("settings.get", json!({"key":"term.font_family"}))
            .unwrap()["value"],
        "monospace"
    );
    let list = rt.call("token.list", json!({})).unwrap();
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .all(|t| t["revoked"] == true)
    );
}

#[test]
fn clipboard_writes_from_remote_origins_are_denied_unless_enabled() {
    let rt = Runtime::new();
    assert!(rt.call("clipboard.write", json!({"text":"a"})).is_ok());
    let e = rt
        .call("clipboard.write", json!({"text":"b","origin":"remote"}))
        .unwrap_err();
    assert_eq!(e.code, "denied");
    assert!(
        rt.call("clipboard.write", json!({"text":"b","origin":"elsewhere"}))
            .is_err()
    );
    rt.call(
        "settings.set",
        json!({"key":"clipboard.remote_write","value":true}),
    )
    .unwrap();
    assert!(
        rt.call("clipboard.write", json!({"text":"b","origin":"remote"}))
            .is_ok()
    );
    let v = rt
        .call("link.validate", json!({"url":"https://example.com/x"}))
        .unwrap();
    assert_eq!(
        (v["valid"].as_bool(), v["scheme"].as_str()),
        (Some(true), Some("https"))
    );
    let v = rt
        .call("link.validate", json!({"url":"javascript:alert(1)"}))
        .unwrap();
    assert_eq!(v["valid"], false);
}

#[test]
fn a_panic_at_a_boundary_is_contained_and_reported() {
    let rt = Runtime::new();
    assert_eq!(rt.call("core.health", json!({})).unwrap()["status"], "ok");
    let s = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let out = seyal_core::runtime::state::contain(&rt, "test hook thread", || -> u8 {
        panic!("hook blew up")
    });
    assert!(out.is_none());
    // another thread panicking inside its own boundary does not matter either
    let r2 = rt.clone();
    thread::spawn(move || {
        seyal_core::runtime::state::contain(&r2, "plugin hook", || panic!("second"));
    })
    .join()
    .unwrap();
    let h = rt.call("core.health", json!({})).unwrap();
    assert_eq!(h["status"], "degraded");
    let faults = h["faults"].as_array().unwrap();
    assert!(
        faults.len() == 2
            && faults[0]["message"] == "hook blew up"
            && faults[1]["where"] == "plugin hook",
        "{h}"
    );
    // the daemon and its other sessions carry on
    assert_eq!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    rt.call(
        "session.send_text",
        json!({"session": s, "text": "echo still-here\n"}),
    )
    .unwrap();
    wait_for("session works", 10, || text(&rt, &s).contains("still-here"));
}

// ---- REMOTE-019: control stays responsive while a session floods --------------------------

#[test]
fn actions_stay_responsive_while_a_session_floods_output() {
    let rt = Runtime::new();
    let sock = serve(rt);
    let mut c = Client::connect(&sock).unwrap();
    let quiet = c
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","exec cat"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let flood = c
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","yes flood-flood-flood-flood"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let g0 = c.call("session.read", json!({"session": flood})).unwrap()["generation"]
        .as_u64()
        .unwrap();
    let flood_gen = |c: &mut Client| {
        c.call("session.read", json!({"session": flood})).unwrap()["generation"]
            .as_u64()
            .unwrap()
    };
    wait_for("flood running", 120, || flood_gen(&mut c) > g0 + 20);
    // Structural: every action is answered while the flood keeps advancing; the deadline is a failure bound.
    let g1 = flood_gen(&mut c);
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut done = 0;
    while done < 60 || flood_gen(&mut c) < g1 + 20 {
        let started = Instant::now();
        assert!(Instant::now() < deadline, "stalled after {done} actions");
        let calls = [
            ("session.list", json!({})),
            ("layout.get", json!({})),
            ("core.status", json!({})),
            ("job.list", json!({})),
            (
                "session.send_text",
                json!({"session": quiet, "text": "ping\n"}),
            ),
        ];
        let (method, params) = calls[done % 5].clone();
        c.call(method, params).unwrap();
        // a loose cap only: no latency budget is asserted (none is measured elsewhere yet)
        assert!(started.elapsed() < Duration::from_secs(30), "slow action");
        done += 1;
    }
    wait_for("quiet session answered", 120, || {
        c.call("session.read", json!({"session": quiet})).unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("ping")
    });
    // a control action aimed at the flooding session lands: Ctrl-C ends it (observed, not timed)
    c.call(
        "session.send_key",
        json!({"session": flood, "key":"c","ctrl":true}),
    )
    .unwrap();
    wait_for("the flood to end", 120, || {
        c.call("session.screen", json!({"session": flood})).unwrap()["exited"] == true
    });
}

// ---- MUX-025/016/027, ACT-013 ------------------------------------------------------------------

#[test]
fn one_client_owns_resizing_until_another_takes_over() {
    let rt = Runtime::new();
    let s = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let size = |c: &str, r: u16, client: Option<&str>| {
        let mut p = json!({"session": s, "cols": c.parse::<u16>().unwrap(), "rows": r});
        if let Some(k) = client {
            p["client"] = json!(k);
        }
        rt.call("session.resize", p)
    };
    assert!(size("90", 20, None).is_ok(), "nobody owns it yet");
    assert!(size("100", 30, Some("term-a")).is_ok());
    let e = size("120", 40, Some("phone-b")).unwrap_err();
    assert_eq!(e.code, "resize_denied");
    assert!(e.message.contains("term-a"));
    assert_eq!(
        size("120", 40, None).unwrap_err().code,
        "resize_denied",
        "an anonymous resize cannot override the owner"
    );
    wait_for("resize applied", 5, || {
        rt.call("session.read", json!({"session": s})).unwrap()["cols"] == 100
    });
    assert!(size("101", 31, Some("term-a")).is_ok());
    assert_eq!(
        rt.call("session.list", json!({})).unwrap()[0]["resize_owner"],
        "term-a"
    );
    assert_eq!(
        rt.call(
            "session.resize_owner",
            json!({"session": s, "client": "phone-b"})
        )
        .unwrap_err()
        .code,
        "resize_denied"
    );
    let r = rt
        .call(
            "session.resize_owner",
            json!({"session": s, "client": "phone-b", "takeover": true, "expected_owner":"term-a"}),
        )
        .unwrap();
    assert_eq!(
        (r["owner"].as_str(), r["previous"].as_str()),
        (Some("phone-b"), Some("term-a"))
    );
    assert!(size("120", 40, Some("phone-b")).is_ok());
    assert_eq!(
        size("100", 30, Some("term-a")).unwrap_err().code,
        "resize_denied"
    );
}

#[test]
fn session_search_returns_identity_across_sessions_tabs_and_panes() {
    let rt = Runtime::new();
    let (ws, pane, session) = one_tab(&rt, &["/bin/sh", "-c", "sleep 30"]);
    rt.call(
        "session.rename",
        json!({"session": session, "name": "Build Server"}),
    )
    .unwrap();
    rt.call("pane.title", json!({"pane": pane, "title": "logs tail"}))
        .unwrap();
    let t = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "name": "deploy", "argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let r = rt
        .call("session.search", json!({"query": "build"}))
        .unwrap();
    let hit = &r["results"][0];
    assert_eq!(
        (
            hit["kind"].as_str(),
            hit["pane"].as_str(),
            hit["session"].as_str(),
            hit["live"].as_bool()
        ),
        (
            Some("pane"),
            Some(pane.as_str()),
            Some(session.as_str()),
            Some(true)
        ),
        "{r}"
    );
    assert_eq!(hit["workspace"], ws.as_str());
    let r = rt.call("session.search", json!({"query": "LOGS"})).unwrap();
    assert_eq!(r["results"][0]["pane"], pane.as_str());
    let r = rt
        .call("session.search", json!({"query": "deploy"}))
        .unwrap();
    assert!(
        r["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["kind"] == "tab" && x["tab"] == t["tab"])
    );
    let r = rt
        .call("session.search", json!({"query": "zzzz-nothing"}))
        .unwrap();
    assert_eq!(r["total"], 0);
    assert_eq!(
        rt.call("session.search", json!({"query": " "}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
}

#[test]
fn remote_hosts_report_last_seen_and_stale() {
    let rt = Runtime::new();
    let h = rt
        .call("host.add", json!({"label":"box","host":"box.invalid"}))
        .unwrap();
    let id = h["host_id"].as_str().unwrap();
    let v = rt.call("host.status", json!({"host_id": id})).unwrap();
    assert_eq!(
        (
            v["stale"].as_bool(),
            v["last_seen"].is_null(),
            v["stale_after_secs"].as_u64()
        ),
        (Some(true), true, Some(60)),
        "{v}"
    );
    let l = rt.call("host.list", json!({})).unwrap();
    assert_eq!(l[0]["stale"], true);
}

#[test]
fn keybindings_have_defaults_conflicts_reset_and_persist() {
    let dir = tmp("keys");
    let state = dir.join("layout.json");
    let rt = Runtime::with_state(Some(state.clone()));
    let list = rt.call("keys.list", json!({})).unwrap();
    assert!(
        list["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["chord"] == "ctrl+shift+t"
                && b["action"] == "tab.create"
                && b["default"] == true)
    );
    // normalised, validated, conflict-checked
    let b = rt
        .call(
            "keys.bind",
            json!({"chord":"Shift+Ctrl+K","action":"pane.focus"}),
        )
        .unwrap();
    assert_eq!(b["chord"], "ctrl+shift+k");
    let e = rt
        .call(
            "keys.bind",
            json!({"chord":"ctrl+shift+k","action":"pane.zoom"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "conflict");
    assert!(e.message.contains("pane.focus"));
    assert!(
        rt.call(
            "keys.bind",
            json!({"chord":"ctrl+shift+k","action":"pane.zoom","replace":true})
        )
        .is_ok()
    );
    assert!(
        rt.call(
            "keys.bind",
            json!({"chord":"ctrl+shift+t","action":"tab.create"})
        )
        .is_ok(),
        "same binding again is not a conflict"
    );
    assert_eq!(
        rt.call("keys.bind", json!({"chord":"ctrl+x","action":"no.such"}))
            .unwrap_err()
            .code,
        "not_found"
    );
    assert_eq!(
        rt.call("keys.bind", json!({"chord":"x","action":"pane.zoom"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    rt.call(
        "keys.bind",
        json!({"chord":"ctrl+k ctrl+c","action":"pane.focus","params":{"pane":"p1"}}),
    )
    .unwrap();
    // contexts shadow global bindings and are reported
    let b = rt
        .call(
            "keys.bind",
            json!({"chord":"ctrl+shift+w","action":"pane.zoom","context":"copymode"}),
        )
        .unwrap();
    assert_eq!(b["shadows_global"], "pane.close");
    let c = rt.call("keys.conflicts", json!({})).unwrap();
    assert_eq!(c["conflicts"][0]["chord"], "ctrl+shift+w");
    // unbinding a default sticks until reset; the registry survives a restart
    rt.call("keys.unbind", json!({"chord":"ctrl+shift+d"}))
        .unwrap();
    drop(rt);
    let rt = Runtime::with_state(Some(state));
    let chords = |rt: &Arc<Runtime>| -> Vec<String> {
        rt.call("keys.list", json!({})).unwrap()["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                format!(
                    "{}:{}",
                    b["context"].as_str().unwrap(),
                    b["chord"].as_str().unwrap()
                )
            })
            .collect()
    };
    let now = chords(&rt);
    assert!(
        !now.contains(&"global:ctrl+shift+d".into())
            && now.contains(&"global:ctrl+shift+k".into())
            && now.contains(&"global:ctrl+k ctrl+c".into())
    );
    rt.call("keys.reset", json!({"chord":"ctrl+shift+d"}))
        .unwrap();
    assert!(chords(&rt).contains(&"global:ctrl+shift+d".into()));
    rt.call("keys.reset", json!({})).unwrap();
    assert!(!chords(&rt).contains(&"global:ctrl+shift+k".into()));
}
