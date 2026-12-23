use super::*;
use crate::app::Overlay;
use crate::app::connections::items;
use crate::app::connections_list::{Action, Kind};
use std::os::unix::fs::PermissionsExt;
use winit::keyboard::{Key, ModifiersState, NamedKey};

fn app() -> App {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    app.reduced_motion = true;
    app
}

const VIEW: &str = r#"{"kind":"Config","current-context":"dev","contexts":[
 {"name":"dev","context":{"cluster":"c-dev","user":"u-dev","namespace":"team-a"}},
 {"name":"prod","context":{"cluster":"c-prod","user":"u-prod"}}]}"#;

const PODS: &str = r#"{"items":[
 {"metadata":{"name":"web-0","creationTimestamp":"2026-12-01T10:00:00Z"},
  "spec":{"nodeName":"node-a","containers":[{"name":"app"},{"name":"side"}]},
  "status":{"phase":"Running","containerStatuses":[{"ready":true,"restartCount":0,"state":{"running":{}}},{"ready":false,"restartCount":2,"state":{"running":{}}}]}},
 {"metadata":{"name":"db-0"},"spec":{"containers":[{"name":"pg"}]},
  "status":{"phase":"Pending","containerStatuses":[{"ready":false,"restartCount":4,"state":{"waiting":{"reason":"ImagePullBackOff"}}}]}}]}"#;

/// A kubectl stand-in in a private directory: it logs every run, prints the fixtures for
/// `config view` and `get pods`, and ends at once for `exec`, `logs` and `port-forward`.
fn fake_kubectl(app: &mut App, name: &str) -> std::path::PathBuf {
    let dir = crate::test_support::unique_dir(&format!("pods-{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("view.json"), VIEW).unwrap();
    std::fs::write(dir.join("pods.json"), PODS).unwrap();
    let tool = dir.join("kubectl");
    std::fs::write(
        &tool,
        "#!/bin/sh\nD=\"$(dirname \"$0\")\"\necho \"$*\" >> \"$D/ran.log\"\ncase \" $* \" in\n  *\" config view \"*) cat \"$D/view.json\";;\n  *\" get pods \"*) cat \"$D/pods.json\";;\nesac\n",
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

fn log(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("ran.log"))
        .map(|log| log.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// The panes run kubectl in their own process: waits (bounded) until a run matching `needle` is
/// logged.
fn ran_with(dir: &std::path::Path, needle: &str) -> Option<String> {
    for _ in 0..60 {
        if let Some(line) = log(dir).into_iter().find(|l| l.contains(needle)) {
            return Some(line);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    None
}

fn pod_reads(dir: &std::path::Path) -> usize {
    log(dir).iter().filter(|l| l.contains(" get pods")).count()
}

fn key(app: &mut App, named: NamedKey) {
    app.pods_key(&Key::Named(named));
}

#[test]
fn age_is_the_largest_whole_unit_from_an_rfc_3339_utc_stamp() {
    let at = unix_of("2026-12-20T10:30:00Z").unwrap();
    assert_eq!(unix_of("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(unix_of("2000-03-01T00:00:00Z"), Some(951_868_800));
    assert_eq!(age("2026-12-20T10:30:00Z", at + 7), Some("7s".into()));
    assert_eq!(age("2026-12-20T10:30:00Z", at + 59), Some("59s".into()));
    assert_eq!(age("2026-12-20T10:30:00Z", at + 60), Some("1m".into()));
    assert_eq!(age("2026-12-20T10:30:00Z", at + 3599), Some("59m".into()));
    assert_eq!(
        age("2026-12-20T10:30:00Z", at + 3600 * 5 + 9),
        Some("5h".into())
    );
    assert_eq!(
        age("2026-12-20T10:30:00Z", at + 86_400 * 3),
        Some("3d".into())
    );
    assert_eq!(
        age("2026-12-20T10:30:00Z", at - 30),
        Some("0s".into()),
        "a clock ahead"
    );
    for bad in [
        "",
        "yesterday",
        "2026-12-20 10:30:00Z",
        "2026-13-20T10:30:00Z",
        "2026-12-20T10:30:00+01:00",
    ] {
        assert_eq!(unix_of(bad), None, "{bad}");
    }
}

#[test]
fn rows_say_status_ready_restarts_age_and_node_and_the_omitted_note() {
    let now = unix_of("2026-12-03T10:00:00Z").unwrap();
    let answer = json!({"context": "dev", "namespace": "team-a", "omitted": 12, "pods": [
        {"name": "web-0", "status": "Running", "ready": "1/2", "restarts": 2,
         "created": "2026-12-01T10:00:00Z", "node": "node-a", "containers": ["app", "side"]},
        {"name": "db-0", "status": "Pending", "ready": "0/1", "restarts": 1, "created": null, "node": null},
        {"name": "bad\u{202e}name", "status": "Completed", "restarts": 0}]});
    let (rows, omitted) = parse_rows(&answer, now);
    assert_eq!(omitted, 12);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].name, "web-0");
    assert_eq!(
        rows[0].detail,
        "Running \u{b7} 1/2 ready \u{b7} 2 restarts \u{b7} 2d \u{b7} node-a"
    );
    assert_eq!(rows[1].detail, "Pending \u{b7} 0/1 ready \u{b7} 1 restart");
    assert!(!rows[2].name.contains('\u{202e}'), "controls are cleaned");
    let mut view = View::default();
    view.listed(&answer, now);
    assert_eq!(
        view.note().as_deref(),
        Some("12 more pods; narrow with a selector from the CLI")
    );
    // A failure shows one line with Core's words and no rows.
    view.listed(
        &json!({"error": {"code": "timeout", "message": "kubectl took too long"}}),
        now,
    );
    assert!(view.rows.is_empty());
    assert_eq!(view.note().as_deref(), Some("kubectl took too long"));
}

#[test]
fn status_colours_never_stand_alone_and_follow_the_status_tokens() {
    for calm in ["Running", "Succeeded", "Completed"] {
        assert_eq!(status_of(calm), Status::Succeeded, "{calm}");
    }
    for wait in [
        "Pending",
        "ContainerCreating",
        "PodInitializing",
        "Init:0/2",
        "Terminating",
    ] {
        assert_eq!(status_of(wait), Status::AwaitingInput, "{wait}");
    }
    for bad in [
        "CrashLoopBackOff",
        "Error",
        "ImagePullBackOff",
        "Init:Error",
        "Init:CrashLoopBackOff",
        "Unknown",
    ] {
        assert_eq!(status_of(bad), Status::Failed, "{bad}");
    }
}

#[test]
fn a_namespace_is_a_dns_label() {
    for ok in ["default", "team-a", "a", "0x", &"a".repeat(63)] {
        assert!(namespace_ok(ok), "{ok}");
    }
    for bad in ["", "Team", "-a", "a-", "a_b", "a.b", "a b", &"a".repeat(64)] {
        assert!(!namespace_ok(bad), "{bad}");
    }
}

#[test]
fn context_rows_offer_pods_after_open_pane() {
    let mut app = app();
    app.conn.kube.listed(&json!({"contexts": [
        {"name": "dev", "cluster": "c", "namespace": "team-a", "current": true}], "omitted": 0}));
    let row = items(&app)
        .into_iter()
        .find(|i| i.kind == Kind::Context)
        .unwrap();
    assert_eq!(row.actions(), [Action::OpenPane, Action::Pods]);
    assert_eq!(Action::Pods.label(), "Pods\u{2026}");
}

#[test]
fn every_pod_row_offers_shell_logs_and_forward_with_the_views_context_and_namespace() {
    let view = View {
        context: "dev".into(),
        namespace: "team-a".into(),
        ..View::default()
    };
    let row = Row {
        name: "web-0".into(),
        ..Row::default()
    };
    assert_eq!(ACTS.map(Act::label), ["Shell", "Logs", "Forward\u{2026}"]);
    let (name, params) = pane_call(&view, &row, Act::Shell, false).unwrap();
    assert_eq!(name, "kube.exec_pane");
    assert_eq!(
        params,
        json!({"context": "dev", "namespace": "team-a", "pod": "web-0"})
    );
    let (name, params) = pane_call(&view, &row, Act::Logs, true).unwrap();
    assert_eq!(name, "kube.logs_pane");
    assert_eq!(params["follow"], true);
    assert_eq!(params["tab"], true);
    assert_eq!(params["pod"], "web-0");
    assert!(
        params.get("container").is_none(),
        "kubectl picks the container"
    );
    assert!(pane_call(&view, &row, Act::Forward, false).is_none());
    let form = forward_form(&view, "web-0");
    let preset = form.values();
    assert_eq!(preset["target"], "pod/web-0");
    assert_eq!(preset["context"], "dev");
    assert_eq!(preset["namespace"], "team-a");
}

#[test]
fn opening_the_view_asks_once_and_refresh_asks_again_and_nothing_else_does() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "once");
    app.toggle_connections();
    assert_eq!(pod_reads(&dir), 0, "the popover alone asks no cluster");
    app.run_connection_target(crate::app::connections::Target::Run {
        id: Some("context/dev".into()),
        action: Action::Pods,
    });
    let view = app.conn.pods.clone().expect("the Pods view is shown");
    assert_eq!(view.namespace, "team-a", "the context's own namespace");
    assert_eq!(pod_reads(&dir), 1);
    let ran = log(&dir)
        .into_iter()
        .find(|l| l.contains(" get pods"))
        .unwrap();
    assert!(
        ran.contains("--context dev") && ran.contains("--namespace team-a"),
        "explicit context and namespace: {ran}"
    );
    assert_eq!(view.rows.len(), 2);
    assert_eq!(view.rows[0].name, "web-0");
    assert!(!view.loading);
    // Redraws, moves and hovers read nothing.
    key(&mut app, NamedKey::ArrowDown);
    key(&mut app, NamedKey::ArrowRight);
    key(&mut app, NamedKey::ArrowUp);
    app.pods_hover();
    assert_eq!(pod_reads(&dir), 1);
    // Refresh (the second row below the pods) asks again.
    for _ in 0..3 {
        key(&mut app, NamedKey::ArrowDown);
    }
    assert_eq!(app.conn.pods.as_ref().unwrap().selected, 3);
    key(&mut app, NamedKey::Enter);
    assert_eq!(pod_reads(&dir), 2);
    // Esc returns to the list.
    key(&mut app, NamedKey::Escape);
    assert!(app.conn.pods.is_none());
    assert_eq!(app.overlay, Overlay::Connections);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_context_without_a_namespace_starts_in_default() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "default");
    app.conn
        .kube
        .listed(&json!({"contexts": [{"name": "prod"}], "omitted": 0}));
    app.open_pods("prod");
    assert_eq!(app.conn.pods.as_ref().unwrap().namespace, "default");
    assert!(log(&dir).iter().any(|l| l.contains("--namespace default")));
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn no_read_is_queued_while_one_is_on_its_way_and_a_stale_answer_asks_for_the_shown_namespace() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "pending");
    app.conn.pods = Some(View {
        context: "dev".into(),
        namespace: "team-a".into(),
        ..View::default()
    });
    // As with an event loop: the read was sent and has not answered.
    app.conn
        .quiet
        .push(("kube.pods".into(), std::time::Instant::now()));
    app.conn.pods.as_mut().unwrap().asked = Some("team-a".into());
    app.ask_pods();
    app.run_pods_target(Target::Refresh);
    assert_eq!(pod_reads(&dir), 0, "nothing is queued behind the read");
    assert!(app.conn.pods.as_ref().unwrap().loading);
    // The namespace changes while it is out: its answer is for another namespace, so it is not
    // shown and the shown one is asked for, once.
    app.conn.pods.as_mut().unwrap().namespace = "team-b".into();
    app.conn.quiet.clear();
    app.conn
        .quiet
        .push(("kube.pods".into(), std::time::Instant::now()));
    app.pods_answered(&json!({"context": "dev", "namespace": "team-a", "pods": [], "omitted": 0}));
    assert!(app.conn.pods.as_ref().unwrap().rows.is_empty());
    assert_eq!(
        pod_reads(&dir),
        0,
        "the quiet entry of the answered read is gone, so a read is asked"
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_failed_read_shows_one_line_and_no_notice() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "failed");
    std::fs::write(dir.join("pods.json"), "not json").unwrap();
    app.toggle_connections();
    app.open_pods("dev");
    let view = app.conn.pods.clone().unwrap();
    assert!(view.rows.is_empty());
    assert!(view.problem.is_some(), "{view:?}");
    assert_eq!(
        app.notices.recent().count(),
        0,
        "a quiet read reports nothing"
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn the_namespace_form_checks_the_name_before_anything_is_asked() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "ns");
    app.toggle_connections();
    app.open_pods("dev");
    assert_eq!(pod_reads(&dir), 1);
    // Namespace… is the first row below the pods.
    app.run_pods_target(Target::Namespace);
    let mut form = app.form.clone().expect("the form opens");
    assert_eq!(form.kind, crate::app::form::Kind::Pods);
    assert_eq!(form.fields[0].text, "team-a");
    form.fields[0].text = "Team B".into();
    app.form = Some(form.clone());
    app.pods_form_run(form.clone());
    assert!(app.form.as_ref().unwrap().fields[0].error.is_some());
    assert_eq!(pod_reads(&dir), 1, "an invalid name asks nothing");
    form.fields[0].text = "team-b".into();
    app.form = Some(form.clone());
    app.pods_form_run(form);
    assert!(app.form.is_none());
    assert_eq!(app.overlay, Overlay::Connections);
    assert_eq!(app.conn.pods.as_ref().unwrap().namespace, "team-b");
    assert_eq!(pod_reads(&dir), 2);
    assert!(log(&dir).last().unwrap().contains("--namespace team-b"));
    // Cancel returns to the view.
    app.run_pods_target(Target::Namespace);
    assert!(app.leave_pods_form());
    assert_eq!(app.overlay, Overlay::Connections);
    assert!(app.conn.pods.is_some());
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn the_forward_form_takes_ports_and_opens_the_forward_through_core() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "forward");
    app.toggle_connections();
    app.open_pods("dev");
    let view = app.conn.pods.clone().unwrap();
    let mut form = forward_form(&view, "web-0");
    for bad in ["", "abc", "80:", "0", "70000", "8080:80:1", "+80"] {
        form.fields[0].text = bad.into();
        app.form = Some(form.clone());
        app.pods_form_run(form.clone());
        assert!(
            app.form.as_ref().unwrap().fields[0].error.is_some(),
            "{bad:?}"
        );
    }
    assert!(ports_ok(&["8080:80", "5432"]));
    form.fields[0].text = "18080:80 5432".into();
    app.form = Some(form.clone());
    app.pods_form_run(form);
    assert!(app.form.is_none());
    assert_eq!(
        app.overlay,
        Overlay::None,
        "the popover closes after the open"
    );
    let forward = ran_with(&dir, " port-forward ").expect("a forward pane ran kubectl");
    assert!(
        forward.contains("--context dev")
            && forward.contains("--namespace team-a")
            && forward.contains("pod/web-0")
            && forward.contains("18080:80")
            && forward.contains("5432"),
        "{forward}"
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn shell_and_logs_open_panes_and_the_primary_chord_opens_a_tab() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "panes");
    app.toggle_connections();
    app.open_pods("dev");
    app.overlay = Overlay::Connections;
    // Enter runs the first action (Shell) beside the focused pane and closes the popover.
    key(&mut app, NamedKey::Enter);
    assert_eq!(app.overlay, Overlay::None);
    // Right, Right is Forward…: its form, not a pane.
    app.overlay = Overlay::Connections;
    key(&mut app, NamedKey::ArrowRight);
    key(&mut app, NamedKey::ArrowRight);
    key(&mut app, NamedKey::ArrowRight);
    assert_eq!(
        app.conn.pods.as_ref().unwrap().action,
        2,
        "the last action holds"
    );
    key(&mut app, NamedKey::Enter);
    assert_eq!(
        app.form.as_ref().map(|f| f.action.as_str()),
        Some("kube.port_forward")
    );
    assert!(app.leave_pods_form());
    // Logs in a new tab.
    key(&mut app, NamedKey::ArrowLeft);
    app.modifiers = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    key(&mut app, NamedKey::Enter);
    assert!(ran_with(&dir, " exec -it pod/web-0").is_some());
    let logs = ran_with(&dir, " logs ");
    assert!(
        logs.as_ref()
            .is_some_and(|l| l.contains("-f") && l.contains("pod/web-0")),
        "{logs:?} {:?}",
        app.notices
            .latest()
            .map(|n| (n.text.clone(), n.detail.clone()))
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn the_view_is_one_accessible_panel_with_every_action() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "a11y");
    app.toggle_connections();
    app.open_pods("dev");
    let view = app.conn.pods.clone().unwrap();
    let panel = app.accessible_pods(&view);
    assert_eq!(panel.label, "Pods on dev, namespace team-a");
    let names: Vec<&str> = panel.rows.iter().map(|r| r.1.as_str()).collect();
    assert!(
        names.iter().any(|n| n.starts_with("web-0, Running")),
        "{names:?}"
    );
    for want in [
        "Shell: web-0",
        "Logs: web-0",
        "Forward: web-0",
        "Refresh",
        "All Contexts",
        "Change Namespace, now team-a",
    ] {
        assert!(names.contains(&want), "{want}: {names:?}");
    }
    let forward = panel
        .rows
        .iter()
        .find(|r| r.1 == "Forward: web-0")
        .unwrap()
        .0;
    app.overlay = Overlay::Connections;
    assert!(app.accessible_pods_click(accesskit::NodeId(forward)));
    assert_eq!(
        app.form.as_ref().map(|f| f.title.as_str()),
        Some("Forward web-0")
    );
    let _ = crate::test_support::remove_own(&dir);
}
