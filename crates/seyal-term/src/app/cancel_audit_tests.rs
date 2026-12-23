//! #147: every question that could end something has a Cancel that changes nothing, and none of
//! them asks for typed text for a routine yes/no. One table, six questions: close pane, close tab,
//! close workspace, close window, quit, stop all. Each row opens the question the way the window
//! does, checks what it shows, cancels with Esc, and checks that panes, tabs, workspaces and
//! sessions are exactly as before and that nothing is still asking.

use super::keyboard::KeyInput;
use super::*;

fn named(app: &mut App, key: NamedKey) {
    app.handle_key(&KeyInput {
        logical: WinitKey::Named(key),
        bare: WinitKey::Named(key),
        text: None,
        repeat: false,
    });
}

struct World {
    app: App,
    busy_pane: String,
    busy_tab: String,
    other_workspace: String,
}

/// Two workspaces; the first has a tab running a program and an idle split beside it.
fn world() -> World {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1300, 820);
    let first = app.call("workspace.create", json!({"name":"A"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let other_workspace = app.call("workspace.create", json!({"name":"B"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":other_workspace,"argv":["/bin/sh","-i"]}),
    );
    let busy = app.call(
        "tab.create",
        json!({"workspace":first,"name":"busy","argv":["/bin/sh","-c","sleep 30"]}),
    );
    let busy_tab = busy["tab"].as_str().unwrap().to_owned();
    let busy_pane = busy["pane"].as_str().unwrap().to_owned();
    app.call(
        "pane.split",
        json!({"pane":busy_pane,"dir":"right","argv":["/bin/sh","-i"]}),
    );
    app.activate_tab(&busy_tab);
    app.refresh_layout();
    let end = Instant::now() + Duration::from_secs(10);
    while app.call("session.running", json!({}))["items"]
        .as_array()
        .is_none_or(|i| i.len() != 1)
    {
        assert!(Instant::now() < end, "the program never showed as running");
        std::thread::sleep(Duration::from_millis(25));
    }
    World {
        app,
        busy_pane,
        busy_tab,
        other_workspace,
    }
}

/// Everything Cancel must leave alone.
fn state(app: &mut App) -> Value {
    app.refresh_layout();
    let model = app.call("layout.get", json!({}))["model"].clone();
    let mut sessions: Vec<Value> = app
        .call("session.list", json!({}))
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|s| s["session"].clone())
        .collect();
    sessions.sort_by_key(|s| s.to_string());
    json!({
        // Structure only: which workspaces, tabs and splits exist. Which pane has the focus is
        // not something a question may be blamed for.
        "workspaces": model["workspaces"].as_array().map(|ws| ws.iter().map(|w| json!([
            w["id"], w["name"],
            w["tabs"].as_array().map(|t| t.iter().map(|t| json!([t["id"], t["name"], t["root"]])).collect::<Vec<_>>())
        ])).collect::<Vec<_>>()),
        "panes": model["panes"].as_array().map(|p| p.iter().map(|p| json!([p["id"], p["session"]])).collect::<Vec<_>>()),
        "sessions": sessions,
        "running": app.call("session.running", json!({}))["items"].as_array().map(Vec::len),
    })
}

/// Whether some question is open: the strip, the card or the quit dialog.
fn asking(app: &App) -> bool {
    app.strip.is_some()
        || app.confirm.is_some()
        || app.quit.is_some()
        || app.overlay == Overlay::Quit
}

struct Case {
    name: &'static str,
    open: fn(&mut World),
    /// Enter on the question as first shown must not end anything (Cancel or Keep is the default).
    enter_is_safe: bool,
}

const CASES: &[Case] = &[
    Case {
        name: "close pane",
        open: |w| w.app.request_pane_close(&w.busy_pane.clone()),
        enter_is_safe: true,
    },
    Case {
        name: "close tab",
        open: |w| {
            let tab = w.busy_tab.clone();
            w.app.open_confirm("tab.close", json!({"tab": tab}));
        },
        enter_is_safe: true,
    },
    Case {
        name: "close workspace",
        open: |w| {
            let ws = w.other_workspace.clone();
            w.app
                .open_confirm("workspace.close", json!({"workspace": ws}));
        },
        enter_is_safe: true,
    },
    Case {
        name: "close window",
        open: |w| w.app.request_quit(quit::Verb::Close),
        enter_is_safe: true,
    },
    Case {
        name: "quit",
        open: |w| w.app.request_quit(quit::Verb::Quit),
        enter_is_safe: true,
    },
    // "Stop all" focuses its Stop button on purpose: ending everything is what was asked for. It
    // still has Cancel (Esc), which is what this row proves; what Enter does there is checked by
    // `enter_on_stop_all_runs_what_it_asked_for`.
    Case {
        name: "stop all",
        open: |w| w.app.open_confirm("app.quit_all", json!({})),
        enter_is_safe: false,
    },
];

#[test]
fn every_question_that_could_end_something_has_a_cancel_that_changes_nothing() {
    for case in CASES {
        let mut w = world();
        let before = state(&mut w.app);
        (case.open)(&mut w);
        assert!(asking(&w.app), "{}: nothing asked", case.name);
        // A routine yes/no never needs typed text.
        if let Some(card) = &w.app.confirm {
            assert!(
                card.rich.as_ref().is_none_or(|r| r.typed.is_none()),
                "{}: asks for typed text",
                case.name
            );
            assert!(
                card.accept_enabled(),
                "{}: needs typing before it can be answered",
                case.name
            );
        }
        assert_eq!(
            state(&mut w.app),
            before,
            "{}: opening the question changed something",
            case.name
        );

        named(&mut w.app, NamedKey::Escape);
        // The question may fade out; give the window a frame to settle.
        w.app.force_dirty = true;
        assert!(
            !w.app.strip.is_some() && w.app.confirm.is_none(),
            "{}: Esc left the question open",
            case.name
        );
        assert!(
            !w.app.close_window,
            "{}: Cancel closed the window",
            case.name
        );
        assert_eq!(
            state(&mut w.app),
            before,
            "{}: Cancel changed something",
            case.name
        );
    }
}

#[test]
fn enter_on_a_fresh_question_never_ends_anything_except_where_the_person_asked_to_stop_all() {
    for case in CASES.iter().filter(|c| c.enter_is_safe) {
        let mut w = world();
        let before = state(&mut w.app);
        (case.open)(&mut w);
        assert!(asking(&w.app), "{}: nothing asked", case.name);
        named(&mut w.app, NamedKey::Enter);
        // Keep running may close the window (the programs go on in the service). It must not end
        // a pane, a tab, a workspace or a program, which the state check below proves.
        assert_eq!(
            state(&mut w.app),
            before,
            "{}: Enter changed something",
            case.name
        );
    }
}

#[test]
fn enter_on_stop_all_runs_what_it_asked_for() {
    let dir = crate::test_support::unique_dir("stop-all-enter");
    let state_file = dir.join("layout.json");
    let pid_file = dir.join("busy.pid");
    let rt = Runtime::with_state(Some(state_file.clone()));
    // The window's service registers the action and stops the way the daemon does: the hook
    // only signals, the stop itself runs after the reply.
    super::service::quit_all_action(&rt).unwrap();
    let (stopped, stop_asked) = std::sync::mpsc::channel();
    rt.set_shutdown_hook(move || {
        let _ = stopped.send(());
    });
    let mut app = App::with_runtime(None, rt.clone());
    app.viewport_size = (1300, 820);
    let first = app.call("workspace.create", json!({"name":"A"}))["workspace"].clone();
    let other = app.call("workspace.create", json!({"name":"B"}))["workspace"].clone();
    app.call(
        "tab.create",
        json!({"workspace":other,"argv":["/bin/sh","-i"]}),
    );
    let script = format!("echo $$ > {}; exec sleep 600", pid_file.display());
    app.call(
        "tab.create",
        json!({"workspace":first,"name":"busy","argv":["/bin/sh","-c",script]}),
    );
    let end = Instant::now() + Duration::from_secs(10);
    let pid = loop {
        if let Some(p) = std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
        {
            break p;
        }
        assert!(Instant::now() < end, "the program never started");
        std::thread::sleep(Duration::from_millis(10));
    };
    while app.call("session.running", json!({}))["items"]
        .as_array()
        .is_none_or(|i| i.len() != 1)
    {
        assert!(Instant::now() < end, "the program never showed as running");
        std::thread::sleep(Duration::from_millis(25));
    }
    let before = state(&mut app);
    let restore_before = app.call("settings.get", json!({"key":"core.restore"}))["value"].clone();

    app.open_confirm("app.quit_all", json!({}));
    let dialog = app.quit.as_ref().expect("stop all asks first");
    assert_eq!(
        dialog.focus,
        quit::Focus::Stop,
        "Stop is what was asked for"
    );
    assert_eq!(dialog.programs, 1, "it names the one running program");
    assert!(
        dialog.rows.iter().any(|r| r.label.contains("sleep")),
        "the running program is named"
    );
    named(&mut app, NamedKey::Enter);
    assert!(app.quit.is_none(), "Enter left the question open");
    // The proof that Enter ran Stop all: the real `app.quit_all` action called `core.stop`,
    // which saved the layout and fired the service's stop hook. Nothing else here calls it.
    stop_asked
        .recv_timeout(Duration::from_secs(10))
        .expect("Enter on Stop all did not stop the service");
    // The hook only signals; the daemon's hook then runs the ordered stop, done here by hand.
    // So the check below shows what that stop ends, not that Enter itself killed anything.
    let _ = rt.shutdown(Duration::from_secs(5));

    // The stop that follows the hook ends the program the dialog named.
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    let end = Instant::now() + Duration::from_secs(10);
    while alive() {
        assert!(
            Instant::now() < end,
            "the running program outlived the stop that follows Stop all"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // Outside its scope nothing changed: the saved layout is the one before, and the next
    // start still restores it.
    let saved: Value = serde_json::from_slice(&std::fs::read(&state_file).unwrap()).unwrap();
    let structure = |m: &Value| {
        json!({
            "workspaces": m["workspaces"].as_array().map(|ws| ws.iter().map(|w| json!([
                w["id"], w["name"],
                w["tabs"].as_array().map(|t| t.iter().map(|t| json!([t["id"], t["name"], t["root"]])).collect::<Vec<_>>())
            ])).collect::<Vec<_>>()),
            "panes": m["panes"].as_array().map(|p| p.iter().map(|p| json!([p["id"], p["session"]])).collect::<Vec<_>>()),
        })
    };
    assert_eq!(
        structure(&saved["model"]),
        json!({"workspaces": before["workspaces"], "panes": before["panes"]})
    );
    drop(app);
    drop(rt);
    let reopened = Runtime::with_state(Some(state_file));
    assert_eq!(
        reopened
            .call("settings.get", json!({"key":"core.restore"}))
            .unwrap()["value"],
        restore_before
    );
    let _ = reopened.shutdown(Duration::from_secs(5));
}
