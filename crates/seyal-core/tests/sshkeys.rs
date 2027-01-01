//! SSH key overview and generation (CONN-010, #455) with the real OpenSSH tools in a private
//! environment: a temporary key folder, a private `ssh-agent`, and an `ssh` wrapper (SEYAL_SSH)
//! that adds `-F <test config>`, so nothing reads the developer's ~/.ssh or agent.
//!
//! The agent scenarios need their own `SSH_AUTH_SOCK` (process-wide), so the test re-runs itself
//! as a child process per scenario with that environment (`PHASE`); the parent prepares the keys,
//! the ssh config and the agents.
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

#[test]
fn copy_public_key_refuses_a_public_symlink_before_running_keygen() {
    copy_public_key_refuses_a_public_link(
        |private, public| std::os::unix::fs::symlink(private, public),
        "symbolic link",
    );
}

#[test]
fn copy_public_key_refuses_a_public_hard_link_before_running_keygen() {
    copy_public_key_refuses_a_public_link(
        |private, public| std::fs::hard_link(private, public),
        "more than one hard link",
    );
}

fn copy_public_key_refuses_a_public_link(
    link: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    why: &str,
) {
    let dir = common::unique_dir("sshkeys-public-link");
    let private = dir.join("id_only_fixture");
    let public = private.with_extension("pub");
    std::fs::write(&private, "ssh-ed25519 AAAA mock-key\n").unwrap();
    link(&private, &public).unwrap();
    let fake = dir.join("keygen");
    common::write_program(
        &fake,
        "#!/bin/sh\n: > \"${0%/*}/keygen-ran\"\nprintf '256 SHA256:fake mock-key (ED25519)\\n'\n",
    );
    let runtime = Runtime::with_state(Some(dir.join("layout.json")));
    for (key, value) in [
        ("remote.ssh_key_dir", &dir),
        ("remote.ssh_keygen_path", &fake),
    ] {
        ok(
            &runtime,
            "settings.set",
            json!({"key": key, "value": value}),
        );
    }
    let refusal = runtime.call("sshkey.public_key", json!({"file": private}));
    assert!(
        refusal.is_err(),
        "copy must refuse a .pub link to the private half"
    );
    assert!(refusal.unwrap_err().message.contains(why));
    assert!(!dir.join("keygen-ran").exists());
    let _ = common::remove_own(&dir);
}

#[test]
fn copy_public_key_returns_a_passphrase_protected_keys_public_half() {
    let dir = common::unique_dir("sshkeys-public-copy");
    let private = dir.join("id_locked_fixture");
    let public = private.with_extension("pub");
    keygen(&private, PASSPHRASE, "copy fixture");
    let runtime = Runtime::with_state(Some(dir.join("layout.json")));
    ok(
        &runtime,
        "settings.set",
        json!({"key": "remote.ssh_key_dir", "value": dir}),
    );
    let copied = ok(&runtime, "sshkey.public_key", json!({"file": private}));
    assert_eq!(
        copied["public_key"],
        std::fs::read_to_string(&public).unwrap().trim()
    );
    assert_eq!(copied["public_file"], public.to_str().unwrap());
    assert!(
        copied["fingerprint"]
            .as_str()
            .unwrap()
            .starts_with("SHA256:")
    );
    let _ = common::remove_own(&dir);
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

fn agent_named<'a>(list: &'a Value, socket: Option<&Path>) -> &'a Value {
    list["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["socket"].as_str().map(Path::new) == socket)
        .unwrap_or_else(|| panic!("no agent {socket:?} in the sshkey.list result"))
}

fn key_named<'a>(list: &'a Value, file: &Path) -> &'a Value {
    list["keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["file"].as_str().map(Path::new) == Some(file))
        .unwrap_or_else(|| panic!("no key {} in the sshkey.list result", file.display()))
}

fn screen(r: &Arc<Runtime>, session: &str) -> String {
    ok(r, "session.read", json!({"session": session}))["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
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

const PHASE: &str = "SEYAL_SSHKEYS_PHASE";
const ROOT: &str = "SEYAL_SSHKEYS_ROOT";
const TEST: &str = "ssh_keys_listing_agents_hosts_and_generation_run_only_local_tools";

/// The test's paths under its root (the parent makes them; each phase reads them).
struct Paths {
    root: PathBuf,
    keys: PathBuf,
    ext_sock: PathBuf,
    env_sock: PathBuf,
    ssh_log: PathBuf,
    wrapper: PathBuf,
    locked: PathBuf,
    open: PathBuf,
    cfg_key: PathBuf,
}

impl Paths {
    fn at(root: PathBuf) -> Self {
        let keys = root.join("keys");
        Self {
            ext_sock: root.join("ext.sock"),
            env_sock: root.join("env.sock"),
            ssh_log: root.join("ssh.log"),
            wrapper: root.join("ssh"),
            locked: keys.join("id_secret"),
            open: keys.join("id_open"),
            cfg_key: keys.join("id_cfg"),
            keys,
            root,
        }
    }
}

/// Runs this test again as a child with `phase` and the given agent socket (None: no agent).
fn run_phase(p: &Paths, phase: &str, agent_sock: Option<&Path>) {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", TEST, "--nocapture", "--test-threads=1"])
        .env(PHASE, phase)
        .env(ROOT, &p.root)
        .env("SEYAL_SSH", &p.wrapper);
    match agent_sock {
        Some(s) => c.env("SSH_AUTH_SOCK", s),
        None => c.env_remove("SSH_AUTH_SOCK"),
    };
    let out = c.output().unwrap();
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains("1 passed"),
        "phase {phase} failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn ssh_keys_listing_agents_hosts_and_generation_run_only_local_tools() {
    if let Ok(phase) = std::env::var(PHASE) {
        let p = Paths::at(PathBuf::from(std::env::var(ROOT).unwrap()));
        match phase.as_str() {
            "no_agent" => phase_no_agent(&p),
            "agents" => phase_agents(&p),
            other => panic!("unknown phase {other}"),
        }
        return;
    }
    for tool in ["ssh", "ssh-keygen", "ssh-add", "ssh-agent"] {
        if !have(tool) {
            common::skipped(&format!("{tool} is not installed"));
            return;
        }
    }
    let p = Paths::at(common::unique_dir("sshkeys"));
    let root = p.root.clone();
    let keys = root.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    common::restrict(&keys);

    // The ssh wrapper: real ssh with the test's own config, recording every argv it is given.
    let linked_keys = root.join("linked-keys");
    std::os::unix::fs::symlink(&keys, &linked_keys).unwrap();
    let ext_sock = p.ext_sock.clone();
    let config = root.join("ssh_config");
    std::fs::write(
        &config,
        format!(
            "Host external-agent.test\n  IdentityAgent {}\nMatch exec \"touch {}/match-exec-ran\"\nHost *\n  IdentityFile {}/id_cfg\n",
            ext_sock.display(),
            root.display(),
            linked_keys.display()
        ),
    )
    .unwrap();
    let (ssh_log, wrapper) = (p.ssh_log.clone(), p.wrapper.clone());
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

    // Keys: one with a passphrase (the canary), one without, one used by config only.
    let locked = p.locked.clone();
    keygen(&locked, PASSPHRASE, "canary key");
    let open = p.open.clone();
    keygen(&open, "", "open key");
    let cfg_key = p.cfg_key.clone();
    keygen(&cfg_key, "", "config key");
    // A public key with no private key beside it is not a pair.
    std::fs::write(
        keys.join("lonely.pub"),
        std::fs::read(open.with_extension("pub")).unwrap(),
    )
    .unwrap();

    run_phase(&p, "no_agent", None);
    let _env_agent = agent(&p.env_sock);
    agent_add(&p.env_sock, &p.open);
    let _ext_agent = agent(&p.ext_sock);
    run_phase(&p, "agents", Some(&p.env_sock));
}

/// A runtime with its own state folder, the key folder setting and the two saved hosts.
fn runtime(p: &Paths, name: &str) -> (Arc<Runtime>, PathBuf, String, String) {
    let state = p.root.join(format!("state-{name}"));
    std::fs::create_dir_all(&state).unwrap();
    let r = Runtime::with_state(Some(state.join("layout.json")));
    ok(
        &r,
        "settings.set",
        json!({"key": "remote.ssh_key_dir", "value": p.keys.to_string_lossy()}),
    );
    let direct = ok(
        &r,
        "host.add",
        json!({"label": "direct", "host": "direct.test", "user": "me",
            "identity_file": p.locked.to_string_lossy(), "identities_only": true}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    let external = ok(
        &r,
        "host.add",
        json!({"label": "external", "host": "external-agent.test", "user": "me"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    (r, state, direct, external)
}

fn phase_no_agent(p: &Paths) {
    let (r, _state, direct, external) = runtime(p, "no_agent");
    let (locked, open, cfg_key) = (p.locked.clone(), p.open.clone(), p.cfg_key.clone());
    let (ext_sock, ssh_log) = (p.ext_sock.clone(), p.ssh_log.clone());
    // ---- No agent configured.
    let list = ok(&r, "sshkey.list", json!({}));
    assert_eq!(list["omitted"], 0);
    assert_eq!(list["incomplete"], false);
    // Documented: ssh -G still runs the user's own `Match exec` lines (locally).
    assert!(p.root.join("match-exec-ran").exists());
    assert_eq!(list["keys"].as_array().unwrap().len(), 3, "{list}");
    let env_agent = agent_named(&list, None);
    assert_eq!(env_agent["state"], "not_configured");
    assert_eq!(env_agent["source"], "environment");
    let k = key_named(&list, &locked);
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
}

fn phase_agents(p: &Paths) {
    let (r, state, _direct, _external) = runtime(p, "agents");
    let (locked, open, cfg_key) = (p.locked.clone(), p.open.clone(), p.cfg_key.clone());
    let (ext_sock, env_sock, keys) = (p.ext_sock.clone(), p.env_sock.clone(), p.keys.clone());
    let locked_body = std::fs::read_to_string(&locked).unwrap();
    let key_lines: Vec<&str> = locked_body
        .lines()
        .filter(|l| !l.starts_with("-----") && l.len() > 20)
        .collect();
    assert!(!key_lines.is_empty());
    // ---- A running agent in the environment, and the external agent.
    let list = ok(&r, "sshkey.list", json!({}));
    let env_agent = agent_named(&list, Some(&env_sock));
    assert_eq!(env_agent["state"], "running");
    assert_eq!(env_agent["keys"][0]["comment"], "open key");
    assert_eq!(key_named(&list, &open)["in_agent"], true);
    assert_eq!(key_named(&list, &locked)["in_agent"], false);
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
    for existing in [&locked, &open] {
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
        screen(&r, &session).contains("again")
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
        json!({"file": locked.to_string_lossy(), "pane": anchor, "placement": "new_tab"}),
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
        key_named(&ok(&r, "sshkey.list", json!({})), &locked)["in_agent"] == true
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
    for line in &key_lines {
        assert!(!seen.contains(line), "private key material leaked");
    }
}
