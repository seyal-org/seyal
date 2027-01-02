use super::*;
use std::cell::RefCell;

/// Runs the decision against a scripted service and returns what it asked for.
fn run(layout: Value, live: Value, remote: bool) -> (Bootstrap, Vec<(String, Value)>) {
    let schema =
        json!({"methods":[{"name":"pane.restore","inputs":[{"name":"expected_missing_session"}]}]});
    run_with_schema(layout, live, remote, schema)
}

fn run_with_schema(
    layout: Value,
    live: Value,
    remote: bool,
    schema: Value,
) -> (Bootstrap, Vec<(String, Value)>) {
    run_script(remote, |name, _| {
        Ok(match name {
            "layout.get" => layout.clone(),
            "session.list" => live.clone(),
            "api.schema" => schema.clone(),
            "workspace.create" => json!({"workspace":"w1"}),
            _ => json!({}),
        })
    })
}

fn run_script(
    remote: bool,
    action: impl Fn(&str, &Value) -> backend::CallResult,
) -> (Bootstrap, Vec<(String, Value)>) {
    let calls = RefCell::new(Vec::new());
    let result = bootstrap_layout(
        &|name, params| {
            let reply = action(name, &params);
            calls.borrow_mut().push((name.to_owned(), params));
            reply
        },
        remote,
    );
    (result, calls.into_inner())
}

fn names(calls: &[(String, Value)]) -> Vec<&str> {
    calls.iter().map(|(n, _)| n.as_str()).collect()
}

#[test]
fn an_unreadable_layout_creates_nothing() {
    let (result, calls) = run(json!({"error":"io"}), json!([]), true);
    assert_eq!(result, Bootstrap::Unreadable("io".into()));
    assert_eq!(names(&calls), ["layout.get"]);
}

#[test]
fn an_empty_layout_creates_one_workspace_and_one_tab() {
    for layout in [json!({"model":{"workspaces":[]}}), json!({"model":{}})] {
        let (result, calls) = run(layout, json!([]), true);
        assert_eq!(
            result,
            Bootstrap::Ready {
                created: Some("w1".into())
            }
        );
        assert_eq!(
            names(&calls),
            ["layout.get", "workspace.create", "tab.create"]
        );
        assert_eq!(
            calls[1].1["suppress_initial_notice"],
            notices::whats_new::NOTICE_ID
        );
        assert_eq!(calls[2].1["workspace"], "w1");
    }
}

#[test]
fn an_older_service_creates_the_initial_workspace_with_its_existing_contract() {
    let (result, calls) = run_script(true, |name, params| match name {
        "layout.get" => Ok(json!({"model":{"workspaces":[]}})),
        "workspace.create" if params.get("suppress_initial_notice").is_some() => {
            Err(seyal_protocol::ErrorBody::new(
                "invalid_params",
                "workspace.create has no parameter \"suppress_initial_notice\"; it takes name, cwd, env, focus, unique_name",
            ))
        }
        "workspace.create" => Ok(json!({"workspace":"w1"})),
        "api.schema" => panic!("compatibility needs no schema call"),
        _ => Ok(json!({})),
    });
    assert_eq!(
        result,
        Bootstrap::Ready {
            created: Some("w1".into())
        }
    );
    assert_eq!(
        names(&calls),
        [
            "layout.get",
            "workspace.create",
            "notice.claim",
            "workspace.create",
            "tab.create"
        ]
    );
    assert_eq!(calls[2].1, notices::whats_new::claim_args());
    assert_eq!(calls[3].1, json!({"name":DEFAULT_WORKSPACE_NAME}));
    assert_eq!(calls[4].1["workspace"], "w1");
}

#[test]
fn workspace_creation_failure_never_starts_the_tab_or_retries() {
    for reply in [
        Err(seyal_protocol::ErrorBody::new(
            "invalid_params",
            "unrelated validation error",
        )),
        Err(seyal_protocol::ErrorBody::new(
            "unavailable",
            "connection lost",
        )),
        Ok(json!({})),
        Ok(json!({"workspace":""})),
    ] {
        let (result, calls) = run_script(true, |name, _| match name {
            "layout.get" => Ok(json!({"model":{"workspaces":[]}})),
            "workspace.create" => reply.clone(),
            _ => panic!("unexpected action {name}"),
        });
        assert!(matches!(result, Bootstrap::CreateFailed(_)), "{result:?}");
        assert_eq!(names(&calls), ["layout.get", "workspace.create"]);
    }
}

#[test]
fn a_fresh_install_suppresses_the_shortcut_update_even_if_notice_storage_fails() {
    let dir = crate::test_support::unique_dir("fresh-shortcuts");
    let state = dir.join("terminal-runtime.json");
    let notices = dir.join("notices");
    std::fs::write(
        &notices,
        b"prevent the notices directory from being created",
    )
    .unwrap();
    let rt = Runtime::with_state(Some(state.clone()));
    assert!(
        rt.call("notice.claim", notices::whats_new::claim_args())
            .is_err()
    );
    let mut first = App::with_runtime(None, rt);
    assert!(matches!(
        first.take_bootstrap(),
        Bootstrap::Ready { created: Some(_) }
    ));
    drop(first);
    std::fs::remove_file(notices).unwrap();

    let rt = Runtime::with_state(Some(state));
    let mut second = App::with_runtime(None, rt.clone());
    assert_eq!(second.take_bootstrap(), Bootstrap::Ready { created: None });
    assert_eq!(
        rt.call("notice.claim", notices::whats_new::claim_args())
            .unwrap(),
        json!({"first":false,"kept":true})
    );
    second.window_focused = true;
    second.begin_whats_new();
    second.whats_new_tick(Instant::now() + Duration::from_secs(1));
    assert!(second.notices.recent().next().is_none());
}

#[test]
fn an_existing_layout_restores_only_panes_without_a_live_shell() {
    let layout = json!({"model":{"workspaces":[{"id":"w"}],"panes":[
        {"id":"p1","session":"s1"},{"id":"p2","session":"gone"},{"id":"p3"}]}});
    let live = json!([{"session":"s1"}]);
    let (result, calls) = run(layout.clone(), live, true);
    assert_eq!(result, Bootstrap::Ready { created: None });
    let restored: Vec<_> = calls
        .iter()
        .filter(|(n, _)| n == "pane.restore")
        .map(|(_, p)| {
            (
                p["pane"].as_str().unwrap().to_owned(),
                p["cols"].clone(),
                p["rows"].clone(),
                p["expected_missing_session"].clone(),
            )
        })
        .collect();
    assert_eq!(
        restored,
        [("p2".into(), json!(80), json!(24), json!("gone"))]
    );
    assert!(!names(&calls).contains(&"workspace.create"));
    // Without a service every pane is restored, and nothing asks which shells are live.
    let (_, calls) = run(layout, json!([]), false);
    assert!(!names(&calls).contains(&"session.list"));
    assert_eq!(
        names(&calls)
            .iter()
            .filter(|n| **n == "pane.restore")
            .count(),
        2
    );
}

#[test]
fn failed_and_malformed_session_inventory_never_attempt_a_restore() {
    let layout = json!({"model":{"workspaces":[{"id":"w"}],"panes":[
        {"id":"p1","session":"live-shell"}
    ]}});
    for inventory in [json!({"error":"link broken"}), json!([{"session":0}])] {
        let (result, calls) = run(layout.clone(), inventory, true);
        assert_eq!(result, Bootstrap::Ready { created: None });
        assert_eq!(names(&calls), ["layout.get", "session.list"]);
    }
}

#[test]
fn an_older_service_without_the_restore_guard_never_gets_an_automatic_restore() {
    let layout = json!({"model":{"workspaces":[{"id":"w"}],"panes":[
        {"id":"p1","session":"missing"}
    ]}});
    let schema = json!({"methods":[{"name":"pane.restore","inputs":[{"name":"pane"}]}]});
    let (_, calls) = run_with_schema(layout, json!([]), true, schema);
    assert_eq!(names(&calls), ["layout.get", "session.list", "api.schema"]);
}

#[test]
fn setup_layout_takes_the_background_result_and_creates_nothing_itself() {
    let rt = Runtime::new();
    let mut app = App::with_runtime(None, rt.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Bootstrap::Ready {
        created: Some("from-thread".into()),
    })
    .unwrap();
    app.layout_boot = Some(Pending(rx));
    app.setup_layout();
    assert!(app.layout_boot.is_none());
    // The thread's creation was the only one: setup_layout made no workspace of its own.
    let layout = rt.call("layout.get", json!({})).unwrap();
    assert!(
        layout["model"]["workspaces"]
            .as_array()
            .is_none_or(|w| w.is_empty())
    );
}

#[test]
fn without_a_background_bootstrap_setup_layout_creates_exactly_one_workspace() {
    let rt = Runtime::new();
    let mut app = App::with_runtime(None, rt.clone());
    app.setup_layout();
    let layout = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(layout["model"]["workspaces"].as_array().unwrap().len(), 1);
    assert!(!app.workspace.is_empty());
}

#[test]
fn a_background_unreadable_layout_becomes_the_notice_and_creates_nothing() {
    let rt = Runtime::new();
    let mut app = App::with_runtime(None, rt.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Bootstrap::Unreadable("io".into())).unwrap();
    app.layout_boot = Some(Pending(rx));
    app.workspace = "keep".into();
    app.setup_layout();
    assert_eq!(app.workspace, "keep");
    assert!(
        app.layout_notice
            .clone()
            .unwrap()
            .contains("Could not read the layout (io)")
    );
}

#[test]
fn waiting_is_bounded_and_a_dead_thread_is_an_error() {
    let (tx, rx) = std::sync::mpsc::channel::<Bootstrap>();
    let started = Instant::now();
    let result = Pending(rx).wait(Duration::from_millis(30));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(result, Bootstrap::Slow);
    drop(tx);
    let (tx, rx) = std::sync::mpsc::channel::<Bootstrap>();
    drop(tx);
    let result = Pending(rx).wait(Duration::from_secs(1));
    assert!(matches!(result, Bootstrap::Unreadable(ref m) if m.contains("failed")));
}

#[test]
fn a_started_bootstrap_creates_exactly_one_workspace_even_with_setup_layout_after_it() {
    let rt = Runtime::new();
    let boot = Pending::start(Backend::Local(rt.clone())).expect("thread starts");
    let result = boot.wait(Duration::from_secs(30));
    assert!(
        matches!(result, Bootstrap::Ready { created: Some(_) }),
        "{result:?}"
    );
    let layout = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(layout["model"]["workspaces"].as_array().unwrap().len(), 1);
    // A window that then runs setup_layout without a pending bootstrap sees a layout with a
    // workspace and so creates none.
    let mut app = App::with_runtime(None, rt.clone());
    app.setup_layout();
    let layout = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(layout["model"]["workspaces"].as_array().unwrap().len(), 1);
}

#[test]
fn a_slow_service_says_so_without_layout_advice() {
    // The refresh after a slow wait fails here too, so the notice stays to be read.
    let rt = Runtime::new();
    let mut app = App::with_runtime(None, rt.clone());
    rt.shutdown(Duration::from_secs(2));
    app.apply_bootstrap(Bootstrap::Slow);
    let notice = app.layout_notice.clone().expect("a notice");
    assert!(notice.contains("slow to start"), "{notice}");
    assert!(!notice.contains("layout.json"), "{notice}");
}

#[test]
fn a_layout_that_reads_clears_either_notice() {
    let rt = Runtime::new();
    let mut app = App::with_runtime(None, rt.clone());
    for notice in ["slow to start", "Could not read the layout (io)"] {
        app.layout_notice = Some(notice.into());
        app.refresh_layout();
        assert_eq!(app.layout_notice, None);
    }
}
