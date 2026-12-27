//! CONN-011 (#456): `host.install_key` shows the exact command and the key's fingerprint first and
//! runs nothing without `confirm`; with it, a pane runs the user's `ssh-copy-id` (or the `sh`
//! fallback) and the call is recorded.
use super::*;
use seyal_core::access::{self, Caller};
use std::os::unix::fs::PermissionsExt;

const KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEXAMPLEEXAMPLEEXAMPLEEXAMPLEEXAMPLEEXAMPL install-test";

fn have_keygen() -> bool {
    std::process::Command::new("ssh-keygen")
        .arg("-?")
        .output()
        .is_ok()
}

fn public_key(d: &std::path::Path) -> PathBuf {
    let k = d.join("k");
    let st = std::process::Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "install-test", "-f"])
        .arg(&k)
        .status()
        .unwrap();
    assert!(st.success());
    d.join("k.pub")
}

/// A stand-in for the user's ssh-copy-id: records its argv in `marker`.
fn fake_copy_id(d: &std::path::Path) -> (PathBuf, PathBuf) {
    let marker = d.join("copy-id-ran");
    let tool = d.join("fake-ssh-copy-id");
    std::fs::write(
        &tool,
        format!(
            // Renamed into place: the marker is complete as soon as it is there.
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}.part'\nmv '{0}.part' '{0}'\nsleep 30\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    (tool, marker)
}

fn set(r: &Arc<Runtime>, key: &str, value: &str) {
    ok(r, "settings.set", json!({"key": key, "value": value}));
}

fn anchor(r: &Arc<Runtime>) -> String {
    ok(
        r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
    )["pane"]
        .as_str()
        .unwrap()
        .to_string()
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !f() {
        assert!(
            std::time::Instant::now() < end,
            "timed out waiting for {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn the_preview_runs_nothing_and_confirm_opens_the_users_tool_in_a_pane() {
    if !have_keygen() {
        common::skipped("no ssh-keygen: install_key preview verified nothing");
        return;
    }
    let (r, d) = rt_in("install-key");
    let h = add(&r, "ik", "ik.example", json!({"port": 2201}));
    let key = public_key(&d);
    let (tool, marker) = fake_copy_id(&d);
    set(&r, "remote.ssh_copy_id_path", &tool.to_string_lossy());
    let pane = anchor(&r);

    let preview = ok(
        &r,
        "host.install_key",
        json!({"host_id": h, "public_key_file": key.to_string_lossy()}),
    );
    assert_eq!(preview["confirm_required"], true);
    assert_eq!(preview["method"], "ssh-copy-id");
    assert_eq!(preview["destination"], "me@ik.example");
    let fp = preview["fingerprint"].as_str().unwrap().to_string();
    assert!(fp.starts_with("SHA256:"), "{fp}");
    let command = preview["command"].as_str().unwrap();
    assert!(
        command.contains("-i ") && command.contains("-p 2201"),
        "{command}"
    );
    assert!(command.ends_with("me@ik.example"), "{command}");
    assert!(preview["session"].is_null(), "no pane without confirm");
    assert!(!marker.exists(), "the preview started nothing");
    assert!(
        ok(&r, "activity.remote_list", json!({}))["entries"]
            .as_array()
            .unwrap()
            .is_empty(),
        "a preview contacts nothing and is not recorded"
    );
    // confirm:false is the preview too.
    let again = ok(
        &r,
        "host.install_key",
        json!({"host_id": h, "public_key_file": key.to_string_lossy(), "confirm": false, "pane": pane, "placement": "split"}),
    );
    assert_eq!(again["confirm_required"], true);
    assert!(!marker.exists());

    // Confirm needs a pane; a stale fingerprint is refused.
    for p in [
        json!({"host_id": h, "public_key_file": key.to_string_lossy(), "confirm": true, "fingerprint": fp}),
        json!({"host_id": h, "public_key_file": key.to_string_lossy(), "confirm": true, "pane": pane, "placement": "split"}),
    ] {
        assert_eq!(code(&r, "host.install_key", p), "invalid_params");
    }
    assert_eq!(
        code(
            &r,
            "host.install_key",
            json!({"host_id": h, "public_key_file": key.to_string_lossy(), "confirm": true,
                "fingerprint": "SHA256:other", "pane": pane, "placement": "split"}),
        ),
        "conflict"
    );
    assert!(!marker.exists());

    let done = ok(
        &r,
        "host.install_key",
        json!({"host_id": h, "public_key_file": key.to_string_lossy(), "confirm": true,
            "fingerprint": fp, "pane": pane, "placement": "split"}),
    );
    assert!(done["session"].is_string(), "{done}");
    wait_for("the tool to start", || marker.exists());
    let argv = std::fs::read_to_string(&marker).unwrap();
    let argv: Vec<&str> = argv.lines().collect();
    assert_eq!(argv[0], "-i");
    assert_eq!(argv[1], key.to_string_lossy());
    assert_eq!(argv.last().copied(), Some("me@ik.example"));

    // One record: the exact command and the fingerprint.
    let recs = ok(&r, "activity.remote_list", json!({}))["entries"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(recs.len(), 1, "{recs:?}");
    assert_eq!(recs[0]["action"], "host.install_key");
    assert_eq!(recs[0]["fingerprint"], fp.as_str());
    assert_eq!(recs[0]["host_id"], h.as_str());
    assert_eq!(recs[0]["command"], done["command"]);
    assert_eq!(recs[0]["caller"]["kind"], "person");
}

#[test]
fn without_ssh_copy_id_the_documented_sh_command_is_used() {
    if !have_keygen() {
        common::skipped("no ssh-keygen: install_key fallback verified nothing");
        return;
    }
    let (r, d) = rt_in("install-key-sh");
    let h = add(&r, "ikf", "ikf.example", json!({}));
    let key = public_key(&d);
    set(
        &r,
        "remote.ssh_copy_id_path",
        "/nonexistent/seyal-no-ssh-copy-id",
    );
    let v = ok(
        &r,
        "host.install_key",
        json!({"host_id": h, "public_key_file": key.to_string_lossy()}),
    );
    assert_eq!(v["method"], "sh");
    assert_eq!(v["ssh_copy_id"]["found"], false);
    let line = std::fs::read_to_string(&key).unwrap();
    let line = line.trim();
    let command = v["command"].as_str().unwrap();
    assert!(command.contains("chmod 700 ~/.ssh"), "{command}");
    assert!(
        command.contains("chmod 600 ~/.ssh/authorized_keys"),
        "{command}"
    );
    assert!(command.contains("grep -qxF"), "{command}");
    assert!(command.contains(line), "{command}");
    assert!(command.contains("-- me@ikf.example"), "{command}");
}

#[test]
fn only_a_public_key_file_of_one_line_is_accepted() {
    if !have_keygen() {
        common::skipped("no ssh-keygen: install_key validation verified nothing");
        return;
    }
    let (r, d) = rt_in("install-key-bad");
    let h = add(&r, "ikb", "ikb.example", json!({}));
    let key = public_key(&d);
    let private = d.join("k");
    let two = d.join("two.pub");
    std::fs::write(&two, format!("{KEY}\n{KEY}\n")).unwrap();
    let junk = d.join("junk.pub");
    std::fs::write(&junk, "command=\"id\" ssh-ed25519 AAAA x\n").unwrap();
    for (file, want) in [
        (private.to_string_lossy().to_string(), "invalid_params"),
        (two.to_string_lossy().to_string(), "invalid_params"),
        (junk.to_string_lossy().to_string(), "invalid_params"),
        ("rel/k.pub".to_string(), "invalid_params"),
        (
            d.join("missing.pub").to_string_lossy().to_string(),
            "not_found",
        ),
    ] {
        assert_eq!(
            code(
                &r,
                "host.install_key",
                json!({"host_id": h, "public_key_file": file})
            ),
            want,
            "{file}"
        );
    }
    assert_eq!(
        code(
            &r,
            "host.install_key",
            json!({"host_id": "h404", "public_key_file": key.to_string_lossy()})
        ),
        "not_found"
    );
}

#[test]
fn an_agent_needs_a_grant_for_the_host_and_a_pane() {
    if !have_keygen() {
        common::skipped("no ssh-keygen: install_key grants verified nothing");
        return;
    }
    let (r, d) = rt_in("install-key-grant");
    let mine = add(&r, "mine", "mine.example", json!({}));
    let other = add(&r, "other", "other.example", json!({}));
    let key = public_key(&d);
    let (tool, marker) = fake_copy_id(&d);
    set(&r, "remote.ssh_copy_id_path", &tool.to_string_lossy());
    let pane = anchor(&r);
    let fp = ok(
        &r,
        "host.install_key",
        json!({"host_id": mine, "public_key_file": key.to_string_lossy()}),
    )["fingerprint"]
        .as_str()
        .unwrap()
        .to_string();
    let ask = |host: &str, caller: Caller, confirm: bool| {
        access::with_caller(Some(caller), || {
            r.call(
                "host.install_key",
                json!({"host_id": host, "public_key_file": key.to_string_lossy(),
                    "confirm": confirm, "fingerprint": fp, "pane": pane, "placement": "split"}),
            )
        })
    };
    let mut agent = Caller::full();
    agent.hosts = Some(vec![mine.clone()]);
    agent.panes = Some(vec![pane.clone()]);
    assert_eq!(
        ask(&other, agent.clone(), false).unwrap_err().code,
        "missing_scope"
    );
    assert_eq!(
        ask(&other, agent.clone(), true).unwrap_err().code,
        "missing_scope"
    );
    assert!(!marker.exists());
    let mut read_only = agent.clone();
    read_only.scopes = vec!["read".into()];
    assert_eq!(ask(&mine, read_only, true).unwrap_err().code, "denied");
    ask(&mine, agent, true).unwrap();
    wait_for("the tool to start", || marker.exists());
    let recs = ok(&r, "activity.remote_list", json!({}))["entries"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(recs.len(), 1, "only the allowed call is recorded");
}
