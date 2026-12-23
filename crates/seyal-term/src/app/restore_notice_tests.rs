//! The window's side of a restart (#147): a restored pane carries a strip with words, and the
//! first thing typed into it ends the strip. Facts come through the versioned client
//! (`session.list`), never from Core internals.

use super::*;

/// A window over a runtime that cold-restored one saved pane, plus that pane's session.
fn restored_window() -> (App, String) {
    let seed = Runtime::new();
    let workspace = seed.call("workspace.create", json!({"name":"W"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    seed.call(
        "tab.create",
        json!({"workspace":workspace,"argv":["/bin/sh","-c","sleep 30"]}),
    )
    .unwrap();
    let model = seed.call("layout.get", json!({})).unwrap()["model"].clone();
    // Its own directory: tests run in parallel, and the state files live beside this one.
    let path = crate::test_support::unique_dir("restore-notice").join("layout.json");
    std::fs::write(&path, serde_json::to_vec(&model).unwrap()).unwrap();
    drop(seed);
    let rt = Runtime::with_state(Some(path.clone()));
    rt.cold_restore();
    let session = rt.call("session.list", json!({})).unwrap()[0]["session"]
        .as_str()
        .unwrap()
        .to_owned();
    (App::with_runtime(None, rt), session)
}

#[test]
fn a_restored_pane_says_so_until_the_first_input() {
    let (mut app, session) = restored_window();
    let sessions = app.call("session.list", json!({}));
    assert!(app.restore_notices.update(&sessions));
    assert_eq!(
        app.restore_notices.kind(&session),
        Some(restore_notice::Kind::RestoredLayout)
    );
    let words = restore_notice::Kind::RestoredLayout.text();
    assert!(words.contains("original program ended") && words.contains("fresh shell"));

    app.terminal_input(
        "session.type_text",
        json!({"session": session, "text": "x"}),
    );
    assert_eq!(app.restore_notices.kind(&session), None);
    // The next poll does not bring it back.
    let sessions = app.call("session.list", json!({}));
    app.restore_notices.update(&sessions);
    assert_eq!(app.restore_notices.kind(&session), None);
}

#[test]
fn a_pane_started_in_this_window_has_no_restored_strip() {
    let app = App::with_runtime(None, Runtime::new());
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.call("tab.create", json!({"workspace":ws}));
    let mut app = app;
    let sessions = app.call("session.list", json!({}));
    assert!(!sessions.as_array().unwrap().is_empty());
    app.restore_notices.update(&sessions);
    for s in sessions.as_array().unwrap() {
        assert_eq!(s["continuity"], "live");
        assert_eq!(
            app.restore_notices.kind(s["session"].as_str().unwrap()),
            None
        );
    }
}

/// A window over a runtime that cold-restored a pane with an allowlisted resume record. The
/// program writes `ran` when (and only when) something starts it.
pub(super) fn window_with_resume_record() -> (App, String, std::path::PathBuf) {
    let (rt, session, ran) = runtime_with_resume_record();
    (App::with_runtime(None, rt), session, ran)
}

/// The runtime behind [`window_with_resume_record`], for tests that open several windows on it.
fn runtime_with_resume_record() -> (Arc<Runtime>, String, std::path::PathBuf) {
    let (rt, mut sessions, ran) = runtime_with_resume_records(1);
    (rt, sessions.remove(0), ran)
}

/// A runtime that cold-restored `n` panes, each with an allowlisted resume record.
fn runtime_with_resume_records(n: usize) -> (Arc<Runtime>, Vec<String>, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::test_support::unique_dir("restore-offer");
    let ran = dir.join("ran.txt");
    let prog = dir.join("prog");
    std::fs::write(
        &prog,
        format!(
            "#!/bin/sh\necho started >> {}\nexec sleep 600\n",
            ran.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (prog, cwd) = (
        prog.display().to_string(),
        std::fs::canonicalize(&dir).unwrap().display().to_string(),
    );
    let sessions = {
        let seed = Runtime::with_state(Some(dir.join("layout.json")));
        let ws = seed.call("workspace.create", json!({"name":"W"})).unwrap()["workspace"]
            .as_str()
            .unwrap()
            .to_owned();
        let sessions: Vec<String> = (0..n)
            .map(|_| {
                seed.call("tab.create", json!({"workspace":ws,"argv":["/bin/sh"]}))
                    .unwrap()["session"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        seed.call("resume.allow", json!({"set":[{"exe":prog,"flags":[]}]}))
            .unwrap();
        for session in &sessions {
            seed.call(
                "resume.report",
                json!({"session":session,"exe":prog,"cwd":cwd,"args":[]}),
            )
            .unwrap();
        }
        seed.shutdown(Duration::from_secs(5));
        sessions
    };
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    rt.cold_restore();
    (rt, sessions, ran)
}

/// What the window's poll reads, through the client.
pub(super) fn poll(app: &mut App) -> Value {
    let sessions = app.call("session.list", json!({}));
    app.restore_notices.update(&sessions);
    json!({
        "sessions": sessions,
        "summary": app.call("restore.summary", json!({})),
        "records": app.call("resume.list", json!({})),
        "card_enabled": app.call("settings.get", json!({"key":"core.restore_card"}))["value"] != false,
    })
}

#[test]
fn the_startup_card_asks_per_program_and_nothing_starts_until_resume_is_chosen() {
    let (mut app, session, ran) = window_with_resume_record();
    let data = poll(&mut app);
    app.offer_resume(&data);
    let card = app.confirm.as_ref().expect("the card is shown");
    assert_eq!(card.action, "resume.run");
    assert!(card.rich.as_ref().unwrap().lead.contains("can be resumed"));
    assert_eq!(app.overlay, Overlay::Confirm);
    assert!(!ran.exists(), "showing the question started the program");

    // Cancel: nothing runs, the questions end, the pane keeps its fresh shell.
    app.close_confirm(false);
    assert!(app.confirm.is_none() && app.restore_offer.is_none());
    assert!(!ran.exists());
    let again = poll(&mut app);
    app.offer_resume(&again);
    assert!(app.confirm.is_none(), "asked once per window");
    let listed = app.call("session.list", json!({}));
    assert_eq!(listed[0]["continuity"], "agent_unavailable");
    assert_eq!(listed[0]["session"], session);
}

#[test]
fn resume_runs_exactly_the_accepted_record_and_the_pane_becomes_a_restarted_shell() {
    let (mut app, session, ran) = window_with_resume_record();
    let data = poll(&mut app);
    app.offer_resume(&data);
    app.close_confirm(true);
    let end = Instant::now() + Duration::from_secs(10);
    while !ran.exists() {
        assert!(Instant::now() < end, "the accepted resume never started");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.restore_offer.is_none(), "the last item was answered");
    let listed = app.call("session.list", json!({}));
    let row = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["session"] == session)
        .unwrap();
    assert_eq!(row["continuity"], "restarted_shell", "{row}");
}

#[test]
fn the_card_can_be_turned_off_and_a_pane_already_typed_into_is_not_offered() {
    let (mut app, session, _) = window_with_resume_record();
    app.call(
        "settings.set",
        json!({"key":"core.restore_card","value":false}),
    );
    let data = poll(&mut app);
    app.offer_resume(&data);
    assert!(app.confirm.is_none(), "the setting is off");
    app.call(
        "settings.set",
        json!({"key":"core.restore_card","value":true}),
    );
    let data = poll(&mut app);
    app.terminal_input(
        "session.type_text",
        json!({"session": session, "text": "x"}),
    );
    app.offer_resume(&data);
    assert!(app.confirm.is_none(), "the person already took the pane");
}

#[test]
fn a_service_restart_says_shells_ended_and_claims_the_layout_only_when_panes_came_back() {
    let (mut app, _session) = restored_window();
    app.service_restarted = true;
    // Nothing read yet: the shells ended is all that is known.
    assert_eq!(
        app.restart_banner(),
        Some("Service restarted · shells ended")
    );
    let sessions = app.call("session.list", json!({}));
    app.restore_notices.update(&sessions);
    assert_eq!(
        app.restart_banner(),
        Some("Service restarted · shells ended · layout restored")
    );
    // A loss is said first; a general notice is not.
    let mut health = json!({"status": "degraded"});
    app.health.update(Instant::now(), Some(&health));
    assert!(app.restart_banner().is_some());
    health["restore_failed_panes"] = json!(1);
    app.health.update(Instant::now(), Some(&health));
    assert_eq!(app.restart_banner(), None);
    app.health
        .update(Instant::now(), Some(&json!({"status": "ok"})));
    assert!(app.restart_banner().is_some());
    app.dismiss_restart_banner();
    assert_eq!(app.restart_banner(), None);
}

#[test]
fn a_restored_ssh_pane_never_claims_the_connection_resumed() {
    let (mut app, session) = restored_window();
    // Core marks a pane whose saved location was a remote host.
    let mut sessions = app.call("session.list", json!({}));
    sessions[0]["previous_host"] = json!("build box");
    app.restore_notices.update(&sessions);
    let kind = app.restore_notices.kind(&session).unwrap();
    assert_eq!(kind, restore_notice::Kind::RestoredRemote);
    let words = kind.text();
    assert!(words.contains("connection ended") && words.contains("starts a new session"));
}

#[test]
fn only_typing_a_key_or_a_dropped_path_clears_the_strip_not_mouse_reports_wheel_or_focus() {
    let (mut app, session) = restored_window();
    let sessions = app.call("session.list", json!({}));
    app.restore_notices.update(&sessions);
    let shown = || Some(restore_notice::Kind::RestoredLayout);
    app.terminal_input(
        "session.mouse",
        json!({"session": session, "event": {"action":"Motion","button":0,"x":1,"y":1}}),
    );
    app.terminal_input("session.wheel", json!({"session": session, "lines": 1}));
    app.terminal_input("pane.focus", json!({"pane": "p1"}));
    assert_eq!(app.restore_notices.kind(&session), shown());
    app.terminal_input("session.send_key", json!({"session": session, "key": "a"}));
    assert_eq!(app.restore_notices.kind(&session), None);
}

#[test]
fn the_resume_card_says_accepting_replaces_the_shell_in_the_pane() {
    let (mut app, _s, _ran) = window_with_resume_record();
    let data = poll(&mut app);
    app.offer_resume(&data);
    let note = app
        .confirm
        .as_ref()
        .unwrap()
        .rich
        .as_ref()
        .unwrap()
        .note
        .clone()
        .unwrap();
    assert!(
        note.contains("replaces the shell") && note.contains("Cancel"),
        "{note}"
    );
}

#[test]
fn a_window_opened_after_input_is_not_offered_resume() {
    let (rt, session, ran) = runtime_with_resume_record();
    let (mut a, mut b) = (
        App::with_runtime(None, rt.clone()),
        App::with_runtime(None, rt),
    );
    let data = poll(&mut a);
    assert_eq!(data["summary"]["resumable_agents"], 1, "{data}");
    a.terminal_input(
        "session.type_text",
        json!({"session": session, "text": "x"}),
    );
    // Core dropped the record on that first input: the other window has nothing to offer.
    let data = poll(&mut b);
    assert_eq!(data["summary"]["resumable_agents"], 0, "{data}");
    assert_eq!(data["records"], json!([]), "{data}");
    b.offer_resume(&data);
    assert!(b.confirm.is_none() && b.restore_offer.is_none());
    assert!(!ran.exists(), "typing started the program");
}

#[test]
fn an_open_card_closes_when_its_program_is_typed_into_in_another_window() {
    let (rt, sessions, ran) = runtime_with_resume_records(2);
    let (mut a, mut b) = (
        App::with_runtime(None, rt.clone()),
        App::with_runtime(None, rt),
    );
    let data = poll(&mut b);
    b.offer_resume(&data);
    let card = b.confirm.as_ref().expect("B asks");
    let first = card.params["session"].as_str().unwrap().to_owned();
    let second = sessions.iter().find(|s| **s != first).unwrap().clone();
    assert_eq!(b.overlay, Overlay::Confirm);

    // The person carries on in the first program's pane, in window A.
    poll(&mut a);
    a.terminal_input("session.type_text", json!({"session": first, "text": "x"}));
    // B's next poll: the card about it closes and the other program is asked about.
    let data = poll(&mut b);
    b.offer_resume(&data);
    let card = b
        .confirm
        .as_ref()
        .expect("the other program is still offered");
    assert_eq!(card.params["session"], second.as_str());
    assert_eq!(b.restore_offer.as_ref().unwrap().0.items.len(), 1);

    // Then in the second: B's last card closes and nothing else asks.
    a.terminal_input("session.type_text", json!({"session": second, "text": "x"}));
    let data = poll(&mut b);
    b.offer_resume(&data);
    // The card is gone (its overlay may still be fading out, as after Cancel).
    assert!(b.confirm.is_none() && b.restore_offer.is_none());
    // Nothing was tried against a record that is gone: no error, nothing started.
    assert_eq!(b.notices.open_errors(), 0);
    assert!(!ran.exists());
}

#[test]
fn pruning_the_offer_never_replaces_another_question_on_screen() {
    let (rt, sessions, ran) = runtime_with_resume_records(2);
    let (mut a, mut b) = (
        App::with_runtime(None, rt.clone()),
        App::with_runtime(None, rt),
    );
    let data = poll(&mut b);
    b.offer_resume(&data);
    let first = b.confirm.as_ref().unwrap().params["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let second = sessions.iter().find(|s| **s != first).unwrap().clone();
    // Another question takes the card's place before the person answers.
    let tab = b.call("layout.get", json!({}))["model"]["workspaces"][0]["tabs"][0]["id"].clone();
    b.open_confirm("tab.close", json!({"tab": tab}));
    assert_eq!(b.confirm.as_ref().unwrap().action, "tab.close");

    // The first program is typed into in A; B's poll drops it but leaves B's question alone.
    poll(&mut a);
    a.terminal_input("session.type_text", json!({"session": first, "text": "x"}));
    let data = poll(&mut b);
    b.offer_resume(&data);
    assert_eq!(
        b.confirm.as_ref().map(|c| c.action.as_str()),
        Some("tab.close"),
        "the poll replaced the person's question"
    );
    let offer = &b.restore_offer.as_ref().unwrap().0;
    assert_eq!(offer.items.len(), 1);
    assert_eq!(offer.items[0].session, second);

    // That question is answered (Cancel) and has closed: the next poll asks about the program
    // still waiting.
    b.close_confirm(false);
    b.overlay = Overlay::None;
    b.popover_transition = None;
    let data = poll(&mut b);
    b.offer_resume(&data);
    let card = b
        .confirm
        .as_ref()
        .expect("the remaining program is asked about");
    assert_eq!(card.action, "resume.run");
    assert_eq!(card.params["session"], second.as_str());
    assert!(!ran.exists());
}

#[test]
fn pruning_the_offer_never_closes_the_quit_dialog_over_the_card() {
    let (rt, sessions, ran) = runtime_with_resume_records(2);
    let (mut a, mut b) = (
        App::with_runtime(None, rt.clone()),
        App::with_runtime(None, rt),
    );
    // Something is running, so closing the window asks first.
    let ws = b.call("layout.get", json!({}))["model"]["workspaces"][0]["id"].clone();
    b.call(
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let end = Instant::now() + Duration::from_secs(10);
    while b.call("session.running", json!({}))["items"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        assert!(Instant::now() < end, "the program never showed as running");
        std::thread::sleep(Duration::from_millis(25));
    }
    let data = poll(&mut b);
    b.offer_resume(&data);
    let first = b.confirm.as_ref().unwrap().params["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let second = sessions.iter().find(|s| **s != first).unwrap().clone();
    // The person clicks the window's close button: the quit dialog opens over the card.
    b.request_quit(quit::Verb::Close);
    assert_eq!(b.overlay, Overlay::Quit);
    assert!(b.quit.is_some());

    poll(&mut a);
    a.terminal_input("session.type_text", json!({"session": first, "text": "x"}));
    let data = poll(&mut b);
    b.offer_resume(&data);
    assert_eq!(b.overlay, Overlay::Quit, "the poll closed the quit dialog");
    assert!(b.quit.is_some(), "the poll closed the quit dialog");
    let offer = &b.restore_offer.as_ref().unwrap().0;
    assert_eq!(offer.items.len(), 1);
    assert_eq!(offer.items[0].session, second);

    // Cancel on the quit dialog, and its close has finished: the next poll asks about the program
    // still waiting, not the one typed into.
    b.finish_quit(quit::Outcome::Cancel);
    b.overlay = Overlay::None;
    b.popover_transition = None;
    let data = poll(&mut b);
    b.offer_resume(&data);
    let card = b
        .confirm
        .as_ref()
        .expect("the remaining program is asked about");
    assert_eq!(card.action, "resume.run");
    assert_eq!(card.params["session"], second.as_str());
    assert_eq!(b.overlay, Overlay::Confirm);
    assert!(!ran.exists());
}
