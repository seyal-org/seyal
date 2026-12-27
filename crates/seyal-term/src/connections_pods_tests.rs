use super::*;
use std::os::unix::fs::PermissionsExt;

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
fn rows_say_status_ready_restarts_and_age_and_controls_are_cleaned() {
    let now = unix_of("2026-12-03T10:00:00Z").unwrap();
    let answer = json!({"context": "dev", "namespace": "team-a", "omitted": 12, "pods": [
        {"name": "web-0", "status": "Running", "ready": "1/2", "restarts": 2,
         "created": "2026-12-01T10:00:00Z", "node": "node-a", "containers": ["app", "side"]},
        {"name": "db-0", "status": "Pending", "ready": "0/1", "restarts": 1, "created": null, "node": null},
        {"name": "bad\u{202e}name", "status": "Completed", "restarts": 0}]});
    let (rows, omitted) = page_rows(&answer, now);
    assert_eq!(omitted, 12);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].name, "web-0");
    assert_eq!(rows[0].rest, "1 of 2 ready \u{b7} 2 restarts \u{b7} 2 days");
    assert_eq!(rows[1].rest, "0 of 1 ready \u{b7} 1 restart");
    assert!(!rows[2].name.contains('\u{202e}'), "controls are cleaned");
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
fn every_pod_offers_shell_logs_and_forward_with_the_views_context_and_namespace() {
    let view = View {
        context: "dev".into(),
        namespace: "team-a".into(),
    };
    let row = Row {
        name: "web-0".into(),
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
fn the_forward_form_takes_ports_and_opens_the_forward_through_core() {
    let mut app = app();
    let dir = fake_kubectl(&mut app, "forward");
    let view = View {
        context: "dev".into(),
        namespace: "team-a".into(),
    };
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
    assert_eq!(app.overlay, crate::app::Overlay::None);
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
fn a_pod_name_that_was_cleaned_is_marked_unusable() {
    let answer = json!({"pods": [{"name": "web-0"}, {"name": "we\u{200b}b"}]});
    let (rows, _) = page_rows(&answer, 0);
    let usable: Vec<bool> = rows.iter().map(|r| r.usable).collect();
    assert_eq!(usable, [true, false]);
}
