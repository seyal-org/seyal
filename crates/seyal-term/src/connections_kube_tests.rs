use super::*;
use crate::app::Overlay;
use crate::app::connections::{Action, Link, items};
use crate::app::panels::pane_rows;
use std::os::unix::fs::PermissionsExt;
use winit::keyboard::{Key, ModifiersState, NamedKey};

fn app() -> App {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    app.reduced_motion = true;
    app
}

/// A `kube.contexts` answer: two contexts, one current, one with no namespace.
fn answer() -> Value {
    json!({"current_context": "dev", "contexts": [
        {"name": "dev", "cluster": "c-dev", "user": "u-dev", "namespace": "team-a", "current": true},
        {"name": "prod", "cluster": "c-prod", "user": "u-prod", "namespace": null, "current": false},
    ], "omitted": 0})
}

fn kube_rows(app: &App) -> Vec<Item> {
    items(app)
        .into_iter()
        .filter(|item| item.section.title == SECTION)
        .collect()
}

/// A private directory with a kubectl stand-in that prints `view` for `config view` and records
/// that it ran. Core is pointed at it by setting, so no real kubectl or kubeconfig is read.
fn fake_kubectl(app: &mut App, name: &str, view: &str) -> std::path::PathBuf {
    let dir = crate::test_support::unique_dir(&format!("kube-{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("view.json"), view).unwrap();
    let tool = dir.join("kubectl");
    std::fs::write(
        &tool,
        "#!/bin/sh\nD=\"$(dirname \"$0\")\"\necho \"$*\" >> \"$D/ran.log\"\ncat \"$D/view.json\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    for (key, value) in [
        ("kube.kubectl_path", tool.display().to_string()),
        (
            "kube.kubeconfig",
            dir.join("config.yaml").display().to_string(),
        ),
    ] {
        let set = app.call("settings.set", json!({"key": key, "value": value}));
        assert!(set.get("error").is_none(), "{key}: {set}");
    }
    dir
}

fn runs(dir: &std::path::Path) -> usize {
    std::fs::read_to_string(dir.join("ran.log")).map_or(0, |log| log.lines().count())
}

#[test]
fn contexts_are_listed_after_the_hosts_with_cluster_namespace_and_current() {
    let mut app = app();
    assert!(kube_rows(&app).is_empty(), "nothing before Core answers");
    app.conn.kube.listed(&answer());
    let all = items(&app);
    assert_eq!(all[0].section.title, crate::app::connections_list::LIVE);
    let rows = kube_rows(&app);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].label, "dev");
    assert_eq!(
        rows[0].subtitle,
        "cluster c-dev \u{b7} namespace team-a \u{b7} current"
    );
    assert_eq!(rows[1].label, "prod");
    assert_eq!(rows[1].subtitle, "cluster c-prod");
    for row in &rows {
        assert_eq!(row.kind, Kind::Context);
        assert_eq!(
            row.actions(),
            [Action::OpenPane, Action::Pods],
            "open a pane or the pods, no connect"
        );
        assert_eq!(row.link, Link::Saved, "no connection state is claimed");
        assert!(!row.live());
    }
    // The contexts keep Core's order and sit in one section, last here.
    assert_eq!(all.last().unwrap().label, "prod");
}

#[test]
fn a_missing_kubectl_shows_nothing_and_an_unreadable_kubeconfig_says_so() {
    let mut app = app();
    app.conn.kube.listed(&answer());
    app.conn
        .kube
        .listed(&json!({"error": {"code": "unavailable", "message": "could not run kubectl"}}));
    assert!(kube_rows(&app).is_empty(), "no section, no notice");
    app.conn
        .kube
        .listed(&json!({"error": {"code": "invalid_state",
        "message": "kubectl could not read the kubeconfig: yaml: line 3\u{1b}[31m"}}));
    let rows = kube_rows(&app);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, Kind::Note);
    assert_eq!(rows[0].label, "Contexts cannot be listed");
    assert!(
        rows[0]
            .subtitle
            .starts_with("kubectl could not read the kubeconfig")
    );
    assert!(
        !rows[0].subtitle.contains('\u{1b}'),
        "Core's words, made plain"
    );
    assert!(rows[0].actions().is_empty());
    // Contexts beyond Core's bound are counted, not dropped silently.
    let mut many = answer();
    many["omitted"] = json!(12);
    app.conn.kube.listed(&many);
    let rows = kube_rows(&app);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].label, "12 more contexts are not listed");
}

#[test]
fn a_search_finds_a_context_by_name_cluster_or_namespace_and_says_what_it_is() {
    let mut app = app();
    app.conn.kube.listed(&answer());
    for (query, found) in [("pro", "prod"), ("c-dev", "dev"), ("team", "dev")] {
        app.query = query.into();
        let all = items(&app);
        assert_eq!(all.len(), 1, "{query}");
        assert_eq!(all[0].label, found, "{query}");
        assert!(
            all[0].section.title.is_empty(),
            "search rows have no caption"
        );
        assert!(
            all[0]
                .subtitle
                .starts_with("Kubernetes context \u{b7} cluster "),
            "{}",
            all[0].subtitle
        );
    }
    app.query = "kubernetes".into();
    assert_eq!(items(&app).len(), 2);
}

#[test]
fn open_pane_asks_core_for_the_context_beside_the_pane_or_in_a_tab() {
    let mut app = app();
    app.conn.kube.listed(&answer());
    let dev = kube_rows(&app).remove(0);
    assert_eq!(
        open_call(&dev, false),
        Some(("kube.open_pane", json!({"context": "dev"})))
    );
    assert_eq!(
        open_call(&dev, true),
        Some(("kube.open_pane", json!({"context": "dev", "tab": true})))
    );
    // A host row is never opened as a context, whatever its id.
    let host = Item {
        id: Some("context/dev".into()),
        ..Item::default()
    };
    assert_eq!(open_call(&host, false), None);
}

#[test]
fn opening_the_popover_reads_the_contexts_through_core_and_enter_dispatches_open_pane() {
    let mut app = app();
    let view = r#"{"kind":"Config","current-context":"dev","contexts":[
        {"name":"dev","context":{"cluster":"c-dev","user":"u-dev","namespace":"team-a"}},
        {"name":"prod","context":{"cluster":"c-prod","user":"u-prod"}}],
        "users":[{"name":"u-dev","user":{"token":"CANARY-TOKEN"}}]}"#;
    let dir = fake_kubectl(&mut app, "open", view);
    assert_eq!(runs(&dir), 0, "nothing runs before the popover opens");
    app.toggle_connections();
    assert_eq!(app.overlay, Overlay::Connections);
    assert_eq!(runs(&dir), 1, "one local kubectl config view per open");
    let rows = kube_rows(&app);
    assert_eq!(
        rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
        ["dev", "prod"]
    );
    assert!(
        !format!("{rows:?}").contains("CANARY"),
        "names only reach the window"
    );
    assert!(app.conn.quiet.is_empty(), "the read was answered");
    assert_eq!(app.notices.recent().count(), 0);
    // The context is removed from the kubeconfig before Enter: Core is asked, checks with
    // kubectl, and refuses before any shell would start.
    std::fs::write(dir.join("view.json"), r#"{"contexts":[]}"#).unwrap();
    app.selected = items(&app)
        .iter()
        .position(|item| item.label == "prod")
        .unwrap();
    app.connections_key(&Key::Named(NamedKey::Enter), None);
    assert_eq!(app.overlay, Overlay::None, "Open Pane closes the popover");
    assert_eq!(runs(&dir), 2, "kube.open_pane reached Core");
    assert_eq!(
        app.notices
            .latest()
            .and_then(|notice| notice.detail.as_deref()),
        Some("kube.open_pane failed with code not_found")
    );
    // The list follows the kubeconfig at the next open.
    app.toggle_connections();
    assert!(kube_rows(&app).is_empty());
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn the_primary_chord_opens_a_context_in_a_tab_and_does_nothing_on_a_note() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "tab", r#"{"contexts":[]}"#);
    app.conn.kube.listed(&answer());
    app.conn.kube.problem = Some("kubectl said no".into());
    app.overlay = Overlay::Connections;
    let at = |app: &App, label: &str| {
        items(app)
            .iter()
            .position(|item| item.label == label)
            .unwrap()
    };
    app.modifiers = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    app.selected = at(&app, "Contexts cannot be listed");
    app.connections_key(&Key::Named(NamedKey::Enter), None);
    assert_eq!(app.overlay, Overlay::Connections, "a note opens nothing");
    assert_eq!(runs(&dir), 0);
    app.selected = at(&app, "dev");
    app.connections_key(&Key::Named(NamedKey::Enter), None);
    assert_eq!(app.overlay, Overlay::None);
    assert_eq!(runs(&dir), 1, "Core was asked to open the context");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_quiet_read_that_fails_is_not_reported_and_only_this_windows_reads_are_taken() {
    let mut app = app();
    let failed = json!({"error": {"code": "unavailable", "message": "could not run kubectl"}});
    assert!(
        !app.connection_read_answered("kube.contexts", &failed),
        "an answer nobody here asked for is the caller's to report"
    );
    app.conn
        .quiet
        .push(("kube.contexts".into(), std::time::Instant::now()));
    assert!(app.connection_read_answered("kube.contexts", &failed));
    assert!(app.conn.quiet.is_empty());
    assert_eq!(app.notices.recent().count(), 0);
    assert!(!app.connection_read_answered("host.list", &json!([])));
}

#[test]
fn a_read_still_on_its_way_is_not_asked_again_and_lost_reads_do_not_pile_up() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "once", r#"{"contexts":[]}"#);
    let now = std::time::Instant::now();
    // As with an event loop: the read was sent and has not answered.
    app.conn.quiet.push(("kube.contexts".into(), now));
    app.conn.quiet.push(("activity.remote_list".into(), now));
    app.ask_contexts();
    app.ask_recent_activity();
    assert_eq!(runs(&dir), 0, "opening again does not queue the same read");
    assert_eq!(app.conn.quiet.len(), 2);
    // A read that never answered is taken as lost after a while, and asked again.
    let Some(long_ago) = now.checked_sub(QUIET_WAIT * 2) else {
        return;
    };
    app.conn.quiet = vec![("kube.contexts".to_owned(), long_ago)];
    app.ask_contexts();
    assert_eq!(runs(&dir), 1);
    // The late answer of the old read still finds an entry, so it is never shown as an error.
    assert_eq!(app.conn.quiet.len(), 1);
    let failed = json!({"error": {"code": "unavailable", "message": "no kubectl"}});
    assert!(app.connection_read_answered("kube.contexts", &failed));
    assert!(app.conn.quiet.is_empty());
    // Reads that never answer are bounded.
    for _ in 0..200 {
        app.ask_quietly("kube.pane_context", json!({"pane": "nope"}));
        app.conn
            .quiet
            .push(("kube.pane_context".into(), std::time::Instant::now()));
    }
    assert!(app.conn.quiet.len() <= 65, "{}", app.conn.quiet.len());
    let _ = crate::test_support::remove_own(&dir);
}

fn state(rows: Value) -> Vec<PaneRow> {
    pane_rows(&json!({"rows": rows}))
}

#[test]
fn a_pane_opened_on_a_context_wears_it_and_two_panes_differ() {
    let mut app = app();
    let rows = state(json!([
        {"pane": "p1", "title": "one", "kube": {"context": "dev", "namespace": "team-a"}},
        {"pane": "p2", "title": "two", "kube": {"context": "prod", "namespace": null}},
        {"pane": "p3", "title": "three"},
        {"pane": "p4", "title": "four", "kube": {"changed": true}},
    ]));
    app.panels.replace_pane_rows(rows.clone());
    app.kube_rows_changed();
    let chip = app.header_location(Some(&rows[0])).unwrap();
    assert_eq!(chip.label, "dev \u{b7} team-a");
    assert!(chip.context && chip.link.is_none() && !chip.historical);
    assert_eq!(chip.spoken(), "Kubernetes context dev \u{b7} team-a");
    assert_eq!(app.header_location(Some(&rows[1])).unwrap().label, "prod");
    assert_eq!(
        app.header_location(Some(&rows[2])),
        None,
        "no badge, no guess"
    );
    assert!(
        app.conn.kube.seen.is_empty(),
        "nothing is asked with no tool in front"
    );
    // The sidebar's host chip stays about the machine.
    assert_eq!(app.pane_location(Some(&rows[0])), None);
}

#[test]
fn a_tool_in_front_is_asked_about_once_and_unknown_is_said_not_guessed() {
    let mut app = app();
    let with_tool = state(json!([
        {"pane": "p1", "title": "one", "process": "k9s", "kube_tool": true,
         "kube": {"context": "dev", "namespace": "team-a"}},
        {"pane": "p2", "title": "two", "process": "kubectl", "kube_tool": true},
    ]));
    app.panels.replace_pane_rows(with_tool.clone());
    app.kube_rows_changed();
    // Core has no such panes here, so nothing is known yet: no badge, not even the launch record
    // (the tool may be using another kubeconfig).
    assert_eq!(app.conn.kube.seen.len(), 2);
    assert_eq!(app.header_location(Some(&with_tool[0])), None);
    assert!(app.conn.quiet.is_empty());
    assert_eq!(app.notices.recent().count(), 0, "a failed ask is silent");
    app.conn.kube.resolved(
        &json!({"pane": "p1", "context": "prod", "namespace": "payments",
        "source": "process_environment", "program": "k9s"}),
    );
    app.conn
        .kube
        .resolved(&json!({"pane": "p2", "context": null, "namespace": null,
        "source": "unknown", "reason": "the program's environment cannot be read"}));
    app.conn
        .kube
        .resolved(&json!({"pane": "gone", "context": "x", "source": "open_pane"}));
    assert_eq!(
        app.header_location(Some(&with_tool[0])).unwrap().label,
        "prod \u{b7} payments",
        "what the tool uses, not what the pane was opened on"
    );
    let unknown = app.header_location(Some(&with_tool[1])).unwrap();
    assert_eq!(unknown.label, UNKNOWN);
    assert_eq!(unknown.spoken(), "Kubernetes context unknown");
    // The same rows again ask nothing more and keep the answers.
    app.kube_rows_changed();
    assert_eq!(
        app.header_location(Some(&with_tool[0])).unwrap().label,
        "prod \u{b7} payments"
    );
    // Another tool in the same pane is a new question; a tool that left takes its answer along.
    let after = state(json!([
        {"pane": "p1", "title": "one", "process": "helm", "kube_tool": true,
         "kube": {"context": "dev", "namespace": "team-a"}},
        {"pane": "p2", "title": "two", "process": "zsh"},
    ]));
    app.panels.replace_pane_rows(after.clone());
    app.kube_rows_changed();
    assert_eq!(app.header_location(Some(&after[0])), None);
    assert_eq!(app.header_location(Some(&after[1])), None);
    assert_eq!(app.conn.kube.seen.len(), 1);
    // With the tool gone, a pane opened on a context shows that again.
    let rest = state(json!([
        {"pane": "p1", "title": "one", "process": "zsh",
         "kube": {"context": "dev", "namespace": "team-a"}},
    ]));
    app.panels.replace_pane_rows(rest.clone());
    app.kube_rows_changed();
    assert_eq!(
        app.header_location(Some(&rest[0])).unwrap().label,
        "dev \u{b7} team-a"
    );
    assert!(app.conn.kube.seen.is_empty());
}

#[test]
fn a_host_location_comes_before_a_context_and_hostile_names_are_made_plain() {
    let app = app();
    let rows = state(json!([
        {"pane": "p1", "title": "one", "host": "me@alpha.example",
         "kube": {"context": "dev", "namespace": "team-a"}},
        {"pane": "p2", "title": "two",
         "kube": {"context": "dev\u{1b}[2J\u{202e}", "namespace": ""}},
    ]));
    let chip = app.header_location(Some(&rows[0])).unwrap();
    assert!(!chip.context);
    assert_eq!(chip.label, "me@alpha.example");
    let chip = app.header_location(Some(&rows[1])).unwrap();
    assert!(!chip.label.contains('\u{1b}') && !chip.label.contains('\u{202e}'));
    assert!(chip.label.starts_with("dev"));
    assert!(!chip.label.contains('\u{b7}'), "an empty namespace is none");
}

#[test]
fn the_screen_reader_gets_each_context_and_its_open_pane_action() {
    let mut app = app();
    app.conn.kube.listed(&answer());
    let panel = app.accessible_connections();
    let labels: Vec<&str> = panel
        .rows
        .iter()
        .map(|(_, label, _)| label.as_str())
        .collect();
    assert!(
        labels.contains(
            &"Kubernetes context dev, cluster c-dev \u{b7} namespace team-a \u{b7} current, in Kubernetes"
        ),
        "{labels:?}"
    );
    assert!(labels.contains(&"Open Pane: prod"));
    assert!(
        !labels.iter().any(|l| l.ends_with("Favorites: dev")),
        "a context is not a favorite"
    );
}
