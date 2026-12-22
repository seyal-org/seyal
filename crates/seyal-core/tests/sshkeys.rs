//! SSH key overview and generation (CONN-010, #455) with the real OpenSSH tools in a private
//! environment: a temporary key folder, a private `ssh-agent`, and an `ssh` wrapper (SEYAL_SSH)
//! that adds `-F <test config>`, so nothing reads the developer's ~/.ssh or agent.
//!
//! One test function: the agent scenarios change `SSH_AUTH_SOCK`, which is process-wide, so they
//! run in sequence with nothing else in this binary.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const PASSPHRASE: &str = "canary-passphrase-7Qz";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}

fn have(tool: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {tool}")])
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn keygen(file: &Path, passphrase: &str, comment: &str) {
    let st = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", passphrase, "-C", comment, "-f"])
        .arg(file)
        .status()
        .unwrap();
    assert!(st.success());
}

/// A private `ssh-agent` on `sock`, killed on drop.
struct Agent(Child);
impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn agent(sock: &Path) -> Agent {
    let child = Command::new("ssh-agent")
        .arg("-D")
        .arg("-a")
        .arg(sock)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !sock.exists() {
        assert!(Instant::now() < end, "ssh-agent did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    Agent(child)
}
fn agent_add(sock: &Path, key: &Path) {
    let st = Command::new("ssh-add")
        .arg(key)
        .env("SSH_AUTH_SOCK", sock)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(st.success());
}

fn set_env(k: &str, v: Option<&Path>) {
    // SAFETY: this binary has one test function and no other thread reads the environment while
    // it changes (the runtime's tool runs are synchronous calls made from this thread).
    unsafe {
        match v {
            Some(v) => std::env::set_var(k, v),
            None => std::env::remove_var(k),
        }
    }
}

fn agent_named<'a>(list: &'a Value, socket: Option<&Path>) -> &'a Value {
    list["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["socket"].as_str().map(Path::new) == socket)
        .unwrap_or_else(|| panic!("no agent {socket:?} in {list}"))
}

fn key_named<'a>(list: &'a Value, file: &Path) -> &'a Value {
    list["keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["file"].as_str().map(Path::new) == Some(file))
        .unwrap_or_else(|| panic!("no key {} in {list}", file.display()))
}

fn screen(r: &Arc<Runtime>, session: &str) -> String {
    let v = ok(r, "session.read", json!({"session": session}));
    match &v["rows"] {
        Value::Array(rows) => rows
            .iter()
            .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => v.to_string(),
    }
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Every file under `dir` (state, logs) as text, for the canary.
fn all_text(dir: &Path, out: &mut String) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            all_text(&p, out);
        } else if let Ok(b) = std::fs::read(&p) {
            out.push_str(&String::from_utf8_lossy(&b));
        }
    }
}

#[test]
fn ssh_keys_listing_agents_hosts_and_generation_run_only_local_tools() {
    for tool in ["ssh", "ssh-keygen", "ssh-add", "ssh-agent"] {
        if !have(tool) {
            common::skipped(&format!("{tool} is not installed"));
            return;
        }
    }
    let root = common::unique_dir("sshkeys");
    let keys = root.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    common::restrict(&keys);
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();

    // The ssh wrapper: real ssh with the test's own config, recording every argv it is given.
    let ext_sock = root.join("ext.sock");
    let config = root.join("ssh_config");
    std::fs::write(
        &config,
        format!(
            "Host external-agent.test\n  IdentityAgent {}\nHost *\n  IdentityFile {}/id_cfg\n",
            ext_sock.display(),
            keys.display()
        ),
    )
    .unwrap();
    let ssh_log = root.join("ssh.log");
    let wrapper = root.join("ssh");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\nexec ssh -F '{}' \"$@\"\n",
            ssh_log.display(),
            config.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    set_env("SEYAL_SSH", Some(&wrapper));
    set_env("SSH_AUTH_SOCK", None);

    // Keys: one with a passphrase (the canary), one without, one used by config only.
    let secret = keys.join("id_secret");
    keygen(&secret, PASSPHRASE, "canary key");
    let open = keys.join("id_open");
    keygen(&open, "", "open key");
    let cfg_key = keys.join("id_cfg");
    keygen(&cfg_key, "", "config key");
    // A public key with no private key beside it is not a pair.
    std::fs::write(
        keys.join("lonely.pub"),
        std::fs::read(open.with_extension("pub")).unwrap(),
    )
    .unwrap();
    let secret_body = std::fs::read_to_string(&secret).unwrap();
    let secret_lines: Vec<&str> = secret_body
        .lines()
        .filter(|l| !l.starts_with("-----") && l.len() > 20)
        .collect();
    assert!(!secret_lines.is_empty());

    let r = Runtime::with_state(Some(state.join("layout.json")));
    ok(
        &r,
        "settings.set",
        json!({"key": "remote.ssh_key_dir", "value": keys.to_string_lossy()}),
    );
    let direct = ok(
        &r,
        "host.add",
        json!({"label": "direct", "host": "direct.test", "user": "me",
            "identity_file": secret.to_string_lossy(), "identities_only": true}),
    );
    let direct = direct["host_id"].as_str().unwrap().to_string();
    let external = ok(
        &r,
        "host.add",
        json!({"label": "external", "host": "external-agent.test", "user": "me"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_string();

    // ---- No agent configured.
    let list = ok(&r, "sshkey.list", json!({}));
    assert_eq!(list["omitted"], 0);
    assert_eq!(list["keys"].as_array().unwrap().len(), 3, "{list}");
    let env_agent = agent_named(&list, None);
    assert_eq!(env_agent["state"], "not_configured");
    assert_eq!(env_agent["source"], "environment");
    let k = key_named(&list, &secret);
    assert_eq!(k["passphrase"], "set");
    assert_eq!(k["type"], "ED25519");
    assert_eq!(k["bits"], 256);
    assert_eq!(k["comment"], "canary key");
    assert!(k["fingerprint"].as_str().unwrap().starts_with("SHA256:"));
    assert_eq!(k["in_agent"], false);
    let via: Vec<(&str, &str)> = k["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (h["host_id"].as_str().unwrap(), h["via"].as_str().unwrap()))
        .collect();
    assert_eq!(via, vec![(direct.as_str(), "profile")]);
    assert_eq!(key_named(&list, &open)["passphrase"], "none");
    // id_cfg is offered by the config's `Host *` to every host (ssh adds it after `-i`).
    let cfg_hosts: Vec<(&str, &str)> = key_named(&list, &cfg_key)["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (h["host_id"].as_str().unwrap(), h["via"].as_str().unwrap()))
        .collect();
    assert_eq!(
        cfg_hosts,
        vec![
            (direct.as_str(), "ssh_config"),
            (external.as_str(), "ssh_config")
        ]
    );
    // ssh -G shows the profile's IdentitiesOnly choice.
    let hosts = list["hosts"].as_array().unwrap();
    let d = hosts
        .iter()
        .find(|h| h["host_id"] == direct.as_str())
        .unwrap();
    assert_eq!(d["checked"], true);
    assert_eq!(d["identities_only"], true);
    let e = hosts
        .iter()
        .find(|h| h["host_id"] == external.as_str())
        .unwrap();
    assert_eq!(e["identities_only"], false);
    assert_eq!(
        e["identity_agent"].as_str().map(Path::new),
        Some(ext_sock.as_path())
    );
    // The external agent named by config is asked even before it runs.
    let ext = agent_named(&list, Some(&ext_sock));
    assert_eq!(ext["source"], "ssh_config");
    assert_eq!(ext["state"], "unreachable");
    assert_eq!(ext["hosts"][0], external.as_str());

    // Only `ssh -G` ran: no connection, no remote command.
    let ran = std::fs::read_to_string(&ssh_log).unwrap();
    assert!(!ran.trim().is_empty());
    for line in ran.lines() {
        assert!(
            line.starts_with("-G "),
            "ssh ran something other than -G: {line}"
        );
    }

    // ---- A running agent in the environment, and the external agent.
    let env_sock = root.join("env.sock");
    let _env_agent = agent(&env_sock);
    agent_add(&env_sock, &open);
    let _ext_agent = agent(&ext_sock);
    set_env("SSH_AUTH_SOCK", Some(&env_sock));
    let list = ok(&r, "sshkey.list", json!({}));
    let env_agent = agent_named(&list, Some(&env_sock));
    assert_eq!(env_agent["state"], "running");
    assert_eq!(env_agent["keys"][0]["comment"], "open key");
    assert_eq!(key_named(&list, &open)["in_agent"], true);
    assert_eq!(key_named(&list, &secret)["in_agent"], false);
    assert_eq!(agent_named(&list, Some(&ext_sock))["state"], "empty");
    agent_add(&ext_sock, &cfg_key);
    let list = ok(&r, "sshkey.list", json!({}));
    let held = &key_named(&list, &cfg_key)["agents"];
    assert_eq!(held[0].as_str().map(Path::new), Some(ext_sock.as_path()));

    // ---- Generate: refuses an existing key, opens ssh-keygen in a pane, never overwrites.
    let anchor = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
    );
    let anchor = anchor["pane"].as_str().unwrap().to_string();
    for existing in [&secret, &open] {
        assert_eq!(
            code(
                &r,
                "sshkey.generate",
                json!({"file": existing.to_string_lossy(), "pane": anchor, "placement": "split"}),
            ),
            "conflict"
        );
    }
    let only_pub = keys.join("only_pub");
    std::fs::write(only_pub.with_extension("pub"), "x").unwrap();
    assert_eq!(
        code(
            &r,
            "sshkey.generate",
            json!({"file": only_pub.to_string_lossy(), "pane": anchor, "placement": "split"}),
        ),
        "conflict",
        "an existing .pub alone is refused too"
    );
    assert_eq!(
        code(
            &r,
            "sshkey.generate",
            json!({"type": "ed25519", "bits": 4096, "pane": anchor, "placement": "split"}),
        ),
        "invalid_params"
    );
    let made = ok(
        &r,
        "sshkey.generate",
        json!({"comment": "made in a pane", "pane": anchor, "placement": "split"}),
    );
    let new_key = PathBuf::from(made["file"].as_str().unwrap());
    assert_eq!(
        new_key,
        keys.join("id_ed25519"),
        "the first free default name"
    );
    let session = made["session"].as_str().unwrap().to_string();
    wait_for("the passphrase prompt", || {
        screen(&r, &session).contains("passphrase")
    });
    ok(
        &r,
        "session.send_text",
        json!({"session": session, "text": format!("{PASSPHRASE}\r")}),
    );
    wait_for("the confirmation prompt", || {
        screen(&r, &session).matches("passphrase").count() >= 2
    });
    ok(
        &r,
        "session.send_text",
        json!({"session": session, "text": format!("{PASSPHRASE}\r")}),
    );
    wait_for("the new key", || {
        new_key.exists() && new_key.with_extension("pub").exists()
    });
    // The key works and is protected by what the person typed.
    let check = Command::new("ssh-keygen")
        .args(["-y", "-P", PASSPHRASE, "-f"])
        .arg(&new_key)
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "the generated key opens with its passphrase"
    );
    let list = ok(&r, "sshkey.list", json!({}));
    assert_eq!(key_named(&list, &new_key)["passphrase"], "set");
    assert_eq!(key_named(&list, &new_key)["comment"], "made in a pane");
    assert_eq!(
        code(
            &r,
            "sshkey.generate",
            json!({"file": new_key.to_string_lossy(), "pane": anchor, "placement": "split"}),
        ),
        "conflict",
        "a second generate onto the new key is refused"
    );

    // ---- Add to agent: ssh-add in a pane, the person types the passphrase.
    assert_eq!(
        code(
            &r,
            "sshkey.add_to_agent",
            json!({"file": keys.join("missing").to_string_lossy(), "pane": anchor, "placement": "split"}),
        ),
        "not_found"
    );
    let added = ok(
        &r,
        "sshkey.add_to_agent",
        json!({"file": secret.to_string_lossy(), "pane": anchor, "placement": "new_tab"}),
    );
    let session = added["session"].as_str().unwrap().to_string();
    wait_for("the ssh-add prompt", || {
        screen(&r, &session).contains("passphrase")
    });
    ok(
        &r,
        "session.send_text",
        json!({"session": session, "text": format!("{PASSPHRASE}\r")}),
    );
    wait_for("the key in the agent", || {
        key_named(&ok(&r, "sshkey.list", json!({})), &secret)["in_agent"] == true
    });

    // ---- Canary: neither the passphrase nor the private key's body appears in any reply,
    // event or state file (the pane's own screen shows no echo of a passphrase either).
    let mut seen = String::new();
    seen.push_str(&ok(&r, "sshkey.list", json!({})).to_string());
    seen.push_str(&ok(&r, "events.poll", json!({"after": 0})).to_string());
    seen.push_str(&ok(&r, "host.list", json!({})).to_string());
    seen.push_str(&made.to_string());
    seen.push_str(&added.to_string());
    for s in [&made["session"], &added["session"]] {
        seen.push_str(&screen(&r, s.as_str().unwrap()));
    }
    drop(r);
    all_text(&state, &mut seen);
    all_text(&common::root().join("h"), &mut seen);
    assert!(!seen.contains(PASSPHRASE), "the passphrase leaked");
    for line in &secret_lines {
        assert!(!seen.contains(line), "private key material leaked");
    }
    set_env("SSH_AUTH_SOCK", None);
}
