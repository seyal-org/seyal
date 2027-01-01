//! CONN-011 (#456): `host.install_key` shows the exact command and the key's fingerprint first and
//! runs nothing without `confirm`; with it, a pane runs the user's `ssh-copy-id` (or the `sh`
//! fallback) and the call is recorded.
use super::*;
use seyal_core::access::{self, Caller};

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
    crate::common::write_program(
        &tool,
        format!(
            // Renamed into place: the marker is complete as soon as it is there.
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}.part'\nmv '{0}.part' '{0}'\nsleep 30\n",
            marker.display()
        ),
    );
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

    // The launch result is durable even though the pane command's exit is not
    // available at this call boundary.
    drop(r);
    let restarted = Runtime::with_state(Some(d.join("layout.json")));
    let persisted = ok(&restarted, "activity.remote_list", json!({}));
    assert_eq!(persisted["total"], 1, "{persisted}");
    assert_eq!(
        persisted["entries"][0]["outcome"],
        json!({"started": true, "outcome_tracked": false}),
        "{persisted}"
    );
}

#[test]
fn legacy_install_key_activity_is_normalized_and_redacted_in_list_and_export() {
    let (r, d) = rt_in("install-key-legacy");
    let path = d.join("ext/remote-activity.jsonl");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        json!({
            "time_ms": 1_900_000_000_000u64,
            "seq": 7,
            "action": "host.install_key",
            "caller": {"kind": "person", "approved_for": "legacy-approval"},
            "host_id": "legacy.example",
            "host_label": "legacy:label@label.example",
            "command": "ssh-copy-id legacy:command-secret@command.example",
            "outcome": {"ok": true}
        })
        .to_string()
            + "\n",
    )
    .unwrap();

    let listed = ok(&r, "activity.remote_list", json!({}));
    assert_eq!(listed["total"], 1, "{listed}");
    let entry = &listed["entries"][0];
    assert_eq!(
        entry["outcome"],
        json!({"started": true, "outcome_tracked": false}),
        "{entry}"
    );
    assert_eq!(entry["command"], "ssh-copy-id ***@command.example");
    assert_eq!(entry["caller"]["approved_for"], "legacy-approval");
    assert_eq!(entry["host_label"], "***@label.example");

    let exported = ok(&r, "activity.remote_export", json!({}));
    let line = exported["jsonl"].as_str().unwrap().trim();
    let exported_entry: Value = serde_json::from_str(line).unwrap();
    assert_eq!(
        exported_entry["outcome"],
        json!({"started": true, "outcome_tracked": false}),
        "{exported_entry}"
    );
    assert_eq!(exported_entry["command"], "ssh-copy-id ***@command.example");
    assert_eq!(exported_entry["caller"]["approved_for"], "legacy-approval");
    assert_eq!(exported_entry["host_label"], "***@label.example");
    assert!(!line.contains("command-secret"), "{line}");
    assert!(!line.contains("legacy:label"), "{line}");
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

#[test]
fn a_saved_host_size_refusal_preserves_the_exact_approval() {
    if !have_keygen() {
        common::skipped("no ssh-keygen: install_key approval retry verified nothing");
        return;
    }
    let (r, d) = rt_in("approved-host-sizing");
    let host = add(&r, "sizing", "approved-host-sizing.example", json!({}));
    let key = public_key(&d);
    let (tool, marker) = fake_copy_id(&d);
    set(&r, "remote.ssh_copy_id_path", &tool.to_string_lossy());
    let first = ok(&r, "pane.new", json!({"argv":["/bin/sh","-c","sleep 60"]}));
    let resize = |cols| {
        ok(
            &r,
            "session.resize",
            json!({"session":first["session"],"cols":cols,"rows":24}),
        );
    };
    resize(80);
    let caller = Caller {
        scopes: vec!["read".into(), "control".into()],
        ..Caller::full()
    };
    let call =
        |action, params| access::with_caller(Some(caller.clone()), || r.call(action, params));
    let action = "host.install_key";
    let preview = ok(&r, action, json!({"host_id":host,"public_key_file":key}));
    let params = json!({"host_id":host,"pane":first["pane"],"placement":"split",
        "confirm":true,"public_key_file":key,"fingerprint":preview["fingerprint"]});
    let approval = call("approval.request", json!({"action":action,"params":params})).unwrap();
    ok(
        &r,
        "request.answer",
        json!({"id":approval["request"],"approve":true}),
    );
    let run = json!({"approval":approval["approval"],"nonce":approval["nonce"],"action":action,"params":params});
    let refused = call("approval.run", run.clone()).unwrap();
    assert_eq!(refused["spent"], false, "{refused}");
    assert_eq!(
        refused["result"]["placement"],
        json!({"reason":"minimum_size","needed":{"columns":50,"lines":10},
            "available":{"columns":40,"lines":24},"placed":{"kind":"unplaced"}})
    );
    assert!(!marker.exists());

    resize(160);
    let ran = call("approval.run", run.clone()).unwrap();
    assert_eq!(ran["spent"], true, "{ran}");
    assert!(ran["result"]["pane"].is_string(), "{ran}");
    wait_for("the local test tool to start", || marker.exists());
    assert_eq!(call("approval.run", run).unwrap_err().code, "replay");
}
