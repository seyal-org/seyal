//! CONN-010 (#455): a key made by `sshkey.generate` (the user's ssh-keygen in a pane) works. A real
//! sshd (docker; local only, not in CI) refuses the key until its public half is installed, then
//! accepts it for a saved host that offers only that key (`identities_only`).
mod common;
#[path = "common/live_sshd.rs"]
mod live_sshd;

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn screen(r: &Arc<Runtime>, session: &str) -> String {
    ok(r, "session.read", json!({"session": session}))["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_generated_key_authenticates_once_installed() {
    let Some(l) = live_sshd::start(&[], false) else {
        common::skipped("docker/sshd unavailable: this live ssh test verified nothing");
        return;
    };
    let d = common::unique_dir("live-sshkeys");
    let keys = d.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    common::restrict(&keys);
    let r = Runtime::with_state(Some(d.join("layout.json")));
    ok(
        &r,
        "settings.set",
        json!({"key": "remote.ssh_key_dir", "value": keys.to_string_lossy()}),
    );
    let anchor = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
    );
    let made = ok(
        &r,
        "sshkey.generate",
        json!({"comment": "live test key", "pane": anchor["pane"], "placement": "split"}),
    );
    let key = PathBuf::from(made["file"].as_str().unwrap());
    let session = made["session"].as_str().unwrap().to_string();
    // No passphrase here, so the connection below needs no agent: Enter at both prompts.
    wait_for("the passphrase prompt", || {
        screen(&r, &session).contains("passphrase")
    });
    ok(
        &r,
        "session.send_text",
        json!({"session": session, "text": "\r"}),
    );
    wait_for("the confirmation prompt", || {
        screen(&r, &session).contains("again")
    });
    ok(
        &r,
        "session.send_text",
        json!({"session": session, "text": "\r"}),
    );
    wait_for("the new key", || {
        key.exists() && key.with_extension("pub").exists()
    });

    // `Host 127.0.0.1` in the harness config names no key: the profile's key is the only one.
    let host = ok(
        &r,
        "host.add",
        json!({"label": "live key", "host": "127.0.0.1", "port": l.port, "user": "tester",
            "identity_file": key.to_string_lossy(), "identities_only": true}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    let refused = r
        .call("host.connect", json!({"host_id": host}))
        .expect_err("the key is not installed yet");
    assert_eq!(refused.code, "auth_failed", "{}", refused.message);

    // Install the public key with a test fixture (CONN-011 will offer this as an action).
    let public = std::fs::read_to_string(key.with_extension("pub")).unwrap();
    assert!(!public.contains('\'') && public.starts_with("ssh-ed25519 "));
    l.remote(&format!(
        "printf '%s\\n' '{}' >> /home/tester/.ssh/authorized_keys",
        public.trim()
    ));
    let c = ok(&r, "host.connect", json!({"host_id": host, "force": true}));
    assert_eq!(c["state"], "connected");
    let o = ok(
        &r,
        "host.exec",
        json!({"host_id": host, "command": "id -un"}),
    );
    assert_eq!(o["stdout"].as_str().map(str::trim), Some("tester"), "{o}");
    ok(&r, "host.disconnect", json!({"host_id": host}));
}
