//! What the window asks when something is opened, searched or browsed starts no `ssh` that reads
//! a configuration: an `ssh` config can run commands of its own (`Match exec`). The one run left
//! is the look at a connection Seyal holds itself, which reads none (`-F /dev/null`).
mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

#[test]
fn opening_and_browsing_read_no_ssh_config() {
    let d = common::root().join("opening-census");
    std::fs::create_dir_all(&d).unwrap();
    let ssh = d.join("ssh");
    let log = d.join("starts");
    let body = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$1\" in -G) printf 'hostname one.example\\nuser ops\\nport 22\\n';; esac\n",
        log.display()
    );
    common::write_program(&ssh, body);
    common::use_ssh(&ssh);
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(
        home.join(".ssh/config"),
        "Host alias-one\n  HostName one.example\n  User ops\nMatch exec \"true\"\n  Port 2200\n",
    )
    .unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let saved = ok(&r, "host.add", json!({"label": "up", "host": "up.example"}));
    let host = saved["host_id"].as_str().unwrap().to_owned();
    let imported = ok(
        &r,
        "host.import_ssh_config",
        json!({"confirm": true, "select": ["alias-one"]}),
    );
    let imported = imported["imported"][0]["host_id"]
        .as_str()
        .unwrap()
        .to_owned();
    for id in [&host, &imported] {
        ok(&r, "host.connect", json!({"host_id": id}));
    }
    std::fs::write(&log, "").unwrap();

    for (action, params) in [
        ("host.list", json!({})),
        ("host.status", json!({"host_id": host})),
        ("host.status", json!({"host_id": imported})),
        ("host.typed_list", json!({})),
        ("host.import_ssh_config", json!({"names_only": true})),
        ("sshkey.list", json!({"usage": false})),
        ("token.list", json!({})),
        ("settings.get", json!({"key": "connections.remember_typed"})),
        ("connections.environments", json!({})),
        ("forward.list", json!({})),
        ("forward.rule_list", json!({})),
        ("activity.remote_list", json!({})),
        ("panel.state", json!({})),
        ("palette.scopes", json!({})),
        ("connections.show", json!({"view": "quick"})),
        ("host.read_address", json!({"text": "ssh alias-one"})),
    ] {
        ok(&r, action, params);
    }
    // Lists what kubectl says, where there is one; no ssh either way.
    let _ = r.call("kube.contexts", json!({}));
    let started = std::fs::read_to_string(&log).unwrap();
    assert!(
        started
            .lines()
            .all(|l| l.starts_with("-F /dev/null ") && l.contains(" -O check ")),
        "{started}"
    );
    assert!(started.lines().count() <= 2, "{started}");
}
