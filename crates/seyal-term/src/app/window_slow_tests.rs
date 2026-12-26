//! A window on a service: a slow action launched off the UI thread must not hold the lock the
//! window's own calls need, or a press answers `busy`.

use std::{
    os::unix::fs::PermissionsExt,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::App;
use super::backend::Backend;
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
}
