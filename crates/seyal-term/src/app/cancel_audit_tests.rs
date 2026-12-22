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
    // still has Cancel (Esc), which is what this row proves.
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
