//! A window on a service: a slow action launched off the UI thread must not hold the lock the
//! window's own calls need, or a press answers `busy`.

use std::{
    os::unix::fs::PermissionsExt,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::App;
use super::app_commands::run_action;
use super::backend::{Backend, CallResult};
use super::ui_tests::{serve_for_window_tests, window_on};
use seyal_core::runtime::Runtime;

/// Runs `name` as the window's worker runs a launched action, on its own thread.
fn launched(app: &App, name: &'static str, params: Value) -> std::thread::JoinHandle<bool> {
    let rt = app.rt.clone();
    std::thread::spawn(move || {
        if Backend::independent_action(name) {
            rt.call_background(name, params).is_ok()
        } else {
            rt.call_on_window_connection(name, params).is_ok()
        }
    })
}

#[test]
fn the_window_still_answers_while_a_slow_action_is_out() {
    let dir = crate::test_support::root().join(format!("slow{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let started = dir.join("started");
    let release = dir.join("release");
    // A kubectl that lists one context at once and takes its time over the pods.
    let kubectl = dir.join("kubectl");
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in\n  *\" config view \"*) echo '{{\"current-context\":\"dev\",\
         \"contexts\":[{{\"name\":\"dev\",\"context\":{{\"cluster\":\"c\",\"user\":\"u\"}}}}]}}' ;;\n  \
         *) : > '{}'; n=0; while [ ! -e '{}' ] && [ $n -lt 200 ]; do sleep 0.05; n=$((n+1)); done\n     \
         echo '{{\"items\":[]}}' ;;\nesac\n",
        started.display(),
        release.display()
    );
    std::fs::write(&kubectl, script).unwrap();
    std::fs::set_permissions(&kubectl, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("config"), "{}").unwrap();

    let service = Arc::clone(&Runtime::new());
    let set = |key: &str, path: &std::path::Path| {
        service
            .call("settings.set", json!({"key": key, "value": path}))
            .unwrap();
    };
    set("kube.kubectl_path", &kubectl);
    set("kube.kubeconfig", &dir.join("config"));
    // Unmanaged, so that disconnecting it runs no ssh.
    let host = service
        .call(
            "host.add",
            json!({"label": "db", "host": "db.example", "managed_control": false}),
        )
        .unwrap()["host_id"]
        .clone();
    let app = window_on(&serve_for_window_tests(service.clone()));

    let slow = launched(&app, "kube.pods", json!({"context": "dev"}));
    let end = Instant::now() + Duration::from_secs(10);
    while !started.exists() {
        assert!(Instant::now() < end, "the slow action never ran");
        std::thread::sleep(Duration::from_millis(10));
    }
    for (name, params) in [
        ("connections.show", json!({"view": "manage"})),
        ("host.disconnect", json!({"host_id": host})),
        ("host.edit", json!({"host_id": host, "label": "orders"})),
    ] {
        let said = app.rt.call(name, params);
        assert!(said.is_ok(), "{name}: {:?}", said.err().map(|e| e.code));
    }
    std::fs::write(&release, "").unwrap();
    assert!(slow.join().unwrap(), "the slow action answered");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn every_slow_action_of_the_connections_surfaces_has_its_own_connection() {
    for name in [
        "sshkey.list",
        "host.read_address",
        "host.import_ssh_config",
        "host.export_ssh_config",
        "host.check",
        "host.connect",
        "host.status",
        "host.known_hosts_path",
        "host.install_key",
        "forward.open",
        "forward.close",
        "kube.contexts",
        "kube.pods",
        "kube.open_pane",
        "kube.exec_pane",
        "kube.logs_pane",
        "kube.port_forward",
    ] {
        assert!(Backend::independent_action(name), "{name}");
    }
    for name in OFF_THE_WINDOWS_CONNECTION {
        assert!(Backend::independent_action(name), "{name}");
    }
}

#[test]
fn only_the_names_only_ssh_config_read_bypasses_the_slow_action_queue() {
    let read_queue = |params: Value| Backend::read_queue_action("host.import_ssh_config", &params);
    assert!(!Backend::read_queue_action("kube.contexts", &json!({})));
    assert!(!read_queue(json!({})), "effective dry runs stay ordered");
    assert!(!read_queue(json!({"confirm": true})), "saves stay ordered");
    assert!(!read_queue(json!({"names_only": true, "confirm": true})));
    assert!(read_queue(json!({"names_only": true})));
    assert!(read_queue(
        json!({"names_only": true, "after": "bastion", "stamp": "same"})
    ));
}

/// What the pages, a pane's card and a pane's reopen ask the worker for.
const OFF_THE_WINDOWS_CONNECTION: [&str; 7] = [
    "host.list",
    "token.list",
    "forward.rule_list",
    "forward.list",
    "connections.environments",
    "activity.remote_list",
    "remote.reopen_session",
];

/// Runs `name` as a launched action: in the queue the window puts it, with the window's call.
fn submit(app: &mut App, name: &'static str, params: Value) -> mpsc::Receiver<CallResult> {
    let rt = app.rt.clone();
    let (done, reply) = mpsc::channel();
    let queue = app.action_queue(name, &params).expect("a worker");
    assert!(queue.submit(move |worker| {
        let _ = done.send(run_action(&rt, worker, name, params, None, None, false));
    }));
    reply
}

/// A service with one saved host that refuses connections, and a window with a pane on it whose
/// ssh has ended.
fn ended_pane() -> (App, String) {
    let service = Arc::clone(&Runtime::new());
    let host = service
        .call(
            "host.add",
            json!({"label": "db", "host": "127.0.0.1", "port": 1, "managed_control": false}),
        )
        .unwrap()["host_id"]
        .clone();
    let app = window_on(&serve_for_window_tests(service.clone()));
    let opened = service
        .call(
            "remote.open_session",
            json!({"host_id": host, "pane": app.focused, "placement": "split"}),
        )
        .unwrap();
    let ended = service.call(
        "session.wait",
        json!({"session": opened["session"], "until_exit": true, "timeout_ms": 20000}),
    );
    assert!(ended.is_ok(), "{ended:?}");
    (app, opened["pane"].as_str().unwrap().to_owned())
}

#[test]
fn window_calls_are_not_refused_while_page_reads_and_a_reopen_are_out() {
    let (mut app, pane) = ended_pane();
    let mut out = Vec::new();
    for _ in 0..12 {
        for name in &OFF_THE_WINDOWS_CONNECTION[..6] {
            out.push(submit(&mut app, name, json!({})));
        }
    }
    let reopened = submit(&mut app, "remote.reopen_session", json!({"pane": pane}));
    let end = Instant::now() + Duration::from_secs(20);
    let mut answers = Vec::new();
    let reopened = loop {
        let said = app.rt.call("host.list", json!({}));
        assert!(said.is_ok(), "{:?}", said.err().map(|e| e.code));
        answers.extend(out.iter().filter_map(|r| r.try_recv().ok()));
        if let Ok(reply) = reopened.try_recv() {
            break reply;
        }
        assert!(Instant::now() < end, "never answered");
    };
    // The worker's own connection is still the person at the window to Core.
    let reopened = reopened.expect("reopened");
    for reply in answers {
        // A service that lists rules only host by host says so; nothing is refused as busy.
        let code = reply.err().map(|e| e.code);
        assert!(
            code.as_deref().is_none_or(|c| c == "invalid_params"),
            "{code:?}"
        );
    }
    app.refresh_layout();
    let session = app.last_layout.to_string();
    assert!(
        session.contains(reopened["session"].as_str().unwrap()),
        "the window's layout has the new session"
    );
}

#[test]
fn a_slow_action_does_not_delay_a_page_read_or_a_reopen() {
    let (mut app, pane) = ended_pane();
    let queue = app
        .action_queue("host.connect", &json!({}))
        .expect("a worker");
    assert!(queue.submit(|_| std::thread::sleep(Duration::from_secs(2))));
    let from = Instant::now();
    let read = submit(&mut app, "host.list", json!({}));
    let reopened = submit(&mut app, "remote.reopen_session", json!({"pane": pane}));
    let wait = Duration::from_secs(10);
    assert!(read.recv_timeout(wait).expect("read").is_ok());
    assert!(reopened.recv_timeout(wait).expect("reopened").is_ok());
    assert!(
        from.elapsed() < Duration::from_millis(1800),
        "{:?}",
        from.elapsed()
    );
}
