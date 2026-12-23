//! CONN-011 (#456) against a real sshd (docker; local only, not in CI) that accepts passwords only:
//! `host.install_key` without confirm touches nothing; with confirm a pane runs the install and the
//! password typed there is what lets it in; afterwards key-only login works, and a second run
//! leaves one line.
mod common;
#[path = "common/live_sshd.rs"]
mod live_sshd;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const LIVE_LOGIN: &str = "live-test-pw-91";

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

fn wait_screen(r: &Arc<Runtime>, session: &str, needle: &str) {
    let end = Instant::now() + Duration::from_secs(40);
    while !screen(r, session).contains(needle) {
        assert!(
            Instant::now() < end,
            "timed out waiting for {needle:?}; the pane shows:\n{}",
            screen(r, session)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn the_key_is_installed_once_after_the_command_is_shown_and_confirmed() {
    let Some(l) = live_sshd::start(
        &[
            "PasswordAuthentication=yes",
            "KbdInteractiveAuthentication=yes",
        ],
        true,
    ) else {
        common::skipped("docker/sshd unavailable: this live ssh test verified nothing");
        return;
    };
    // Password-only server: the harness key is removed and tester gets a password.
    l.remote(&format!(
        "echo 'tester:{LIVE_LOGIN}' | chpasswd && : > /home/tester/.ssh/authorized_keys"
    ));
    let d = common::unique_dir("live-install-key");
    let r = Runtime::with_state(Some(d.join("layout.json")));
    ok(
        &r,
        "settings.set",
        json!({"key": "remote.ssh_copy_id_path", "value": "/nonexistent/no-ssh-copy-id"}),
    );
    let key = l.dir.join("other");
    let public = l.dir.join("other.pub");
    let host = ok(
        &r,
        "host.add",
        json!({"label": "pw box", "host": "127.0.0.1", "port": l.port, "user": "tester",
            "identity_file": key.to_string_lossy(), "identities_only": true}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    let refused = r
        .call("host.connect", json!({"host_id": host}))
        .expect_err("the key is not installed yet");
    assert_eq!(refused.code, "auth_failed", "{}", refused.message);

    let anchor = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 300"]}),
    )["pane"]
        .clone();
    let log_before = l.sshd_log().len();
    let sessions_before = l.exec_log().len();
    let preview = ok(
        &r,
        "host.install_key",
        json!({"host_id": host, "public_key_file": public.to_string_lossy()}),
    );
    assert_eq!(preview["confirm_required"], true);
    assert_eq!(preview["method"], "sh");
    let fp = preview["fingerprint"].as_str().unwrap().to_string();
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(
        l.sshd_log().len(),
        log_before,
        "the preview made no connection (sshd log unchanged)"
    );
    assert_eq!(l.exec_log().len(), sessions_before);

    let run = |r: &Arc<Runtime>, first_login: bool| {
        let v = ok(
            r,
            "host.install_key",
            json!({"host_id": host, "public_key_file": public.to_string_lossy(),
                "confirm": true, "fingerprint": fp, "pane": anchor, "placement": "split"}),
        );
        let session = v["session"].as_str().unwrap().to_string();
        if first_login {
            wait_screen(r, &session, "assword");
            ok(
                r,
                "session.send_text",
                json!({"session": session, "text": format!("{LIVE_LOGIN}\r")}),
            );
        }
        session
    };
    let s1 = run(&r, true);
    wait_screen(&r, &s1, "key installed");
    let line = std::fs::read_to_string(&public).unwrap();
    let blob = line.split_whitespace().nth(1).unwrap().to_string();
    let count = || {
        l.remote(&format!(
            "grep -c -F '{blob}' /home/tester/.ssh/authorized_keys"
        ))
    };
    assert_eq!(count(), "1");
    assert_eq!(
        l.remote("stat -c '%a' /home/tester/.ssh /home/tester/.ssh/authorized_keys")
            .replace('\n', " "),
        "700 600"
    );

    // Key-only login now works, with no password.
    let c = ok(&r, "host.connect", json!({"host_id": host, "force": true}));
    assert_eq!(c["state"], "connected");
    let o = ok(
        &r,
        "host.exec",
        json!({"host_id": host, "command": "id -un"}),
    );
    assert_eq!(o["stdout"].as_str().map(str::trim), Some("tester"), "{o}");
    ok(&r, "host.disconnect", json!({"host_id": host}));

    // A second run adds nothing (the key now logs in, so no password is asked).
    let s2 = run(&r, false);
    wait_screen(&r, &s2, "already in authorized_keys");
    assert_eq!(count(), "1", "no duplicate line");

    // The record holds both confirmed runs with the command and fingerprint, and no preview.
    let recs = ok(&r, "activity.remote_list", json!({"host_id": host}))["entries"].clone();
    let installs: Vec<&Value> = recs
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "host.install_key")
        .collect();
    assert_eq!(installs.len(), 2, "{recs}");
    assert_eq!(installs[0]["fingerprint"], fp.as_str());
    assert!(
        installs[0]["command"]
            .as_str()
            .unwrap()
            .contains("authorized_keys")
    );
}
