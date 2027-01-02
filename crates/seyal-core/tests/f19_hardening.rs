//! F19 review fixes (SEC-F19-03/05/08/10): the daemon's own outbound fetch is for approvers,
//! content readers and writers never reach Seyal's own stores, a handover cannot pack what the
//! grant does not allow, and a client does not talk to a socket served by someone else.
mod common;

use std::{path::PathBuf, sync::Arc};

use serde_json::{Value, json};
use seyal_core::{
    access::{Caller, with_caller},
    runtime::Runtime,
};

fn rt(name: &str) -> (Arc<Runtime>, PathBuf) {
    let base = std::fs::canonicalize(common::unique_dir(name)).unwrap();
    let state = base.join("state");
    std::fs::create_dir_all(&state).unwrap();
    (Runtime::with_state(Some(state.join("layout.json"))), base)
}

fn code(r: Result<Value, seyal_core::proto::ErrorBody>) -> String {
    common::code(r.expect_err("expected a refusal"))
}

fn limited(drop: &[&str]) -> Caller {
    let mut c = Caller::full();
    c.scopes.retain(|s| !drop.contains(&s.as_str()));
    c
}

#[test]
fn a_manifest_url_needs_the_approve_scope_so_a_token_cannot_aim_the_daemon_at_a_local_service() {
    let (rt, _b) = rt("manifest-url");
    let params = json!({"url": "http://127.0.0.1:9/m.json", "sha256": "0".repeat(64)});
    // A grant without `approve` (control scope only, as every token is): refused before any request.
    let token = limited(&["approve", "admin"]);
    assert_eq!(
        code(with_caller(Some(token.clone()), || rt
            .call("agent.manifest_load", params.clone()))),
        "denied"
    );
    // The other forms still work for it.
    let r = with_caller(Some(token), || {
        rt.call(
            "agent.manifest_load",
            json!({"json": "{\"not\":\"a manifest\"}"}),
        )
    });
    assert_ne!(code(r), "denied");
    // A person (approve scope): the request is made (it fails to connect here, not on the scope).
    let r = with_caller(Some(Caller::full()), || {
        rt.call("agent.manifest_load", params)
    });
    assert_ne!(code(r), "denied");
}

#[test]
fn content_readers_and_writers_never_reach_the_state_directory_even_under_a_root() {
    let (rt, base) = rt("state-files");
    let state = base.join("state");
    // Seyal's own stores, as they are on disk.
    for (name, body) in [
        ("settings.json", r#"{"k":"v"}"#),
        ("privacy.json", r#"{"patterns":[]}"#),
        ("tokens.json", r#"{"tokens":[]}"#),
        ("hosts.json", r#"{"hosts":[]}"#),
        ("agent-profiles.json", r#"{"profiles":[]}"#),
        ("layout.json", r#"{"model":{}}"#),
    ] {
        std::fs::write(state.join(name), body).unwrap();
    }
    std::fs::create_dir_all(state.join("work")).unwrap();
    std::fs::write(base.join("ok.txt"), "fine").unwrap();
    // The root contains the state directory (a home directory would).
    rt.call("files.roots", json!({"set": [base.to_str().unwrap()]}))
        .unwrap();
    let p = |n: &str| state.join(n).to_str().unwrap().to_string();
    assert_eq!(
        rt.call("files.preview", json!({"path": base.join("ok.txt")}))
            .unwrap()["text"],
        "fine",
        "control: the root itself works"
    );
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    let session = tab["session"].as_str().unwrap().to_owned();
    for n in [
        "settings.json",
        "privacy.json",
        "tokens.json",
        "hosts.json",
        "agent-profiles.json",
        "layout.json",
    ] {
        for (m, params) in [
            ("script.args", json!({"origin": "t", "file": p(n)})),
            ("files.preview", json!({"path": p(n)})),
            ("artifact.register", json!({"path": p(n), "host": "local"})),
            ("config.validate", json!({"path": p(n)})),
            (
                "update.verify",
                json!({"path": p(n), "sha256": "0".repeat(64)}),
            ),
            (
                "capture.start",
                json!({"session": session, "path": p(n), "overwrite": true}),
            ),
            (
                "capture.start",
                json!({"session": session, "path": state.join("work/new-record.json"), "overwrite": false}),
            ),
        ] {
            assert_eq!(code(rt.call(m, params)), "denied", "{m} {n}");
        }
    }
    // Nothing was truncated or created.
    assert_eq!(
        std::fs::read_to_string(state.join("privacy.json")).unwrap(),
        r#"{"patterns":[]}"#
    );
    assert!(!state.join("work/new-record.json").exists());
    // A file a person put in the state directory is still an authorized input there.
    std::fs::write(state.join("input.txt"), "mine").unwrap();
    assert_eq!(
        rt.call("files.preview", json!({"path": state.join("input.txt")}))
            .unwrap()["text"],
        "mine"
    );
}

#[test]
fn a_handover_cannot_pack_files_or_a_recap_for_a_grant_without_context_pack() {
    let (rt, _b) = rt("handover-pack");
    for name in ["boss", "kid"] {
        rt.call(
            "agent.start",
            json!({"name": name, "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 30"], "placement": "tab"}),
        )
        .unwrap();
    }
    let mut grant = Caller::full();
    grant.actions = Some(vec!["agent.handover".into()]);
    let params = json!({"from": "boss", "to": "kid", "task": "do it", "share": true, "context": {"recap": true}});
    let refused = with_caller(Some(grant.clone()), || {
        rt.call("agent.handover", params.clone())
    })
    .expect_err("the handover must check context.pack");
    assert_eq!(refused.code, "denied", "{refused:?}");
    // Notes alone need nothing more; with context.pack listed, the recap goes through.
    let plain = json!({"from": "boss", "to": "kid", "task": "do it", "context": {"notes": "hi"}});
    assert!(with_caller(Some(grant.clone()), || rt.call("agent.handover", plain)).is_ok());
    grant.actions = Some(vec!["agent.handover".into(), "context.pack".into()]);
    with_caller(Some(grant), || rt.call("agent.handover", params))
        .unwrap_or_else(|e| panic!("{e:?}"));
}

#[test]
fn candidates_never_fall_back_to_a_shared_directory_when_home_is_unset() {
    use seyal_client::socket::{Env, candidates_in};
    for macos in [false, true] {
        let var = |_: &str| None;
        let v = candidates_in(&Env {
            var: &var,
            uid: 4242,
            macos,
            run_user_root: PathBuf::from("/run/user"),
            is_dir: &|_| false,
        });
        assert!(!v.is_empty());
        assert!(v.iter().all(|p| !p.starts_with("/tmp")), "{v:?}");
        assert_eq!(
            v[0],
            PathBuf::from(format!(
                "/run/user/4242/{}/core.sock",
                seyal_client::channel::DIR
            ))
        );
    }
}

#[test]
fn a_client_refuses_a_socket_served_by_another_user() {
    use seyal_client::socket::{connect_verified, peer_is};
    let dir = common::unique_dir("peer");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = dir.join("s.sock");
    let _l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    // SAFETY: getuid has no preconditions.
    let me = unsafe { libc::getuid() };
    let conn = connect_verified(&sock).expect("a socket served by this user connects");
    assert!(peer_is(&conn, me));
    // The same peer is "someone else" to any other uid: what a planted socket looks like.
    assert!(!peer_is(&conn, me.wrapping_add(1)));
    // A server of another uid is refused at connect, before anything is sent.
    let err = seyal_client::socket::connect_verified_as(&sock, me.wrapping_add(1)).unwrap_err();
    assert!(err.to_string().contains("another user"), "{err}");
}

fn repo_file(rel: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

#[test]
fn build_downloads_go_to_a_private_directory_not_a_predictable_path() {
    for name in ["with-zig.sh", "engine-source.sh"] {
        let script = repo_file(&format!("crates/seyal-core/scripts/{name}"));
        assert!(script.contains("curl"), "{name} no longer downloads");
        assert!(
            script.contains("mktemp -d"),
            "{name} must make a private directory"
        );
        assert!(
            !script.contains("/tmp/") && !script.contains("TMPDIR"),
            "{name}: a predictable name in a shared directory can be a planted link"
        );
    }
}

#[test]
fn ci_pins_cargo_audit_and_the_linux_fd_receive_closes_on_exec_atomically() {
    // Whichever workflow installs cargo-audit pins its version.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows");
    let mut installs = vec![];
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        if path.extension().is_some_and(|x| x == "yml" || x == "yaml") {
            let text = std::fs::read_to_string(&path).unwrap();
            for line in text.lines().filter(|l| {
                l.contains("cargo-audit") && (l.contains("tool:") || l.contains("cargo install"))
            }) {
                installs.push((path.display().to_string(), line.trim().to_owned()));
            }
        }
    }
    assert!(!installs.is_empty(), "no workflow installs cargo-audit");
    for (file, line) in &installs {
        assert!(
            line.contains("cargo-audit@") || line.contains("--version"),
            "{file} installs an unpinned cargo-audit: {line}"
        );
    }
    let live = repo_file("crates/seyal-core/src/persistence/live_wire.rs");
    assert!(
        live.contains("RecvFlags::CMSG_CLOEXEC"),
        "recvmsg must ask for close-on-exec with the receive (Linux), not only afterwards"
    );
}

#[test]
fn an_existing_zig_that_is_not_the_pinned_one_is_replaced_not_trusted() {
    use std::os::unix::fs::PermissionsExt;
    // A copy of the script in a private tree, a fake `zig` that is the wrong version, and a
    // `curl` that fails: the script must say it reinstalls, never run the fake.
    let base = common::unique_dir("zig");
    let scripts = base.join("seyal-core/scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::write(
        scripts.join("with-zig.sh"),
        repo_file("crates/seyal-core/scripts/with-zig.sh"),
    )
    .unwrap();
    let (os, arch) = (
        if cfg!(target_os = "macos") {
            "macos"
        } else {
            "linux"
        },
        if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else {
            "x86_64"
        },
    );
    let dir = base.join(format!("seyal-core/.tools/zig-{arch}-{os}-0.17.1"));
    std::fs::create_dir_all(&dir).unwrap();
    let put = |p: &std::path::Path, body: &str| {
        std::fs::write(p, body).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    put(
        &dir.join("zig"),
        "#!/bin/sh\necho 0.17.1\ntouch ../FAKE-RAN\n",
    );
    // Right version, but no recorded archive checksum: still not trusted.
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    put(&bin.join("curl"), "#!/bin/sh\nexit 7\n");
    let out = std::process::Command::new("/bin/sh")
        .arg(scripts.join("with-zig.sh"))
        .arg("true")
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .current_dir(&base)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("was not installed from the pinned Zig"),
        "{err}"
    );
    assert!(
        !out.status.success(),
        "the failed download must stop the script"
    );
    // The fake writes `../FAKE-RAN` from `seyal-core/`: that is `<base>/FAKE-RAN`.
    assert!(
        !base.join("FAKE-RAN").exists(),
        "the untrusted binary was executed"
    );
    assert!(!dir.exists(), "the untrusted install was removed");
}

#[test]
fn case_variants_and_every_entry_the_runtime_creates_in_its_state_directory_are_refused() {
    // `try_with_state` takes the one-writer lock, so `state.lock` exists like it does in a real
    // daemon and has to be classified too.
    let base = std::fs::canonicalize(common::unique_dir("state-complete")).unwrap();
    std::fs::create_dir_all(base.join("state")).unwrap();
    let rt = Runtime::try_with_state(Some(base.join("state/layout.json"))).unwrap();
    let state = base.join("state");
    rt.call("files.roots", json!({"set": [base.to_str().unwrap()]}))
        .unwrap();
    // Make the runtime create what it creates, through real actions.
    rt.call(
        "settings.set",
        json!({"key": "ui.sidebar", "value": "hidden"}),
    )
    .unwrap();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
    )
    .unwrap();
    rt.call(
        "keys.bind",
        json!({"chord": "ctrl+shift+9", "action": "pane.focus", "params": {}}),
    )
    .unwrap();
    rt.call(
        "plugin.stage",
        json!({"manifest": {"name": "pp", "version": "1", "hooks": [{"event": "job.finished", "argv": ["/usr/bin/true"]}]}}),
    )
    .unwrap();
    for must in ["keybindings.json", "session-hwm", "layout-id-hwm"] {
        assert!(
            state.join(must).exists() || must == "layout-id-hwm",
            "the runtime did not create {must}: the test no longer exercises it"
        );
    }
    // No action writes `themes/` on this build; one theme file is laid down by hand.
    std::fs::create_dir_all(state.join("themes")).unwrap();
    std::fs::write(state.join("themes/x.json"), "{}").unwrap();
    // Written only while a message waits for an agent, so it is laid down by hand too, with a copy
    // as Seyal sets a damaged one aside.
    for file in ["waiting.json", "waiting.json.corrupt-1-1"] {
        std::fs::write(state.join(file), "{}").unwrap();
        assert_eq!(
            code(rt.call(
                "script.args",
                json!({"origin": "t", "file": state.join(file).to_str().unwrap()})
            )),
            "denied",
            "{file}"
        );
    }
    let first_file = |d: &std::path::Path| -> Option<PathBuf> {
        let mut todo = vec![d.to_path_buf()];
        while let Some(x) = todo.pop() {
            for e in std::fs::read_dir(&x).ok()?.flatten() {
                let t = e.file_type().ok()?;
                if t.is_file() {
                    return Some(e.path());
                }
                if t.is_dir() {
                    todo.push(e.path());
                }
            }
        }
        None
    };
    let mut checked = 0;
    for e in std::fs::read_dir(&state).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == "input.txt" {
            continue;
        }
        let target = if e.file_type().unwrap().is_dir() {
            first_file(&e.path())
        } else {
            Some(e.path())
        };
        let Some(target) = target else { continue };
        // `more/fetched` is data a person fetched, not a store.
        if target.starts_with(state.join("more/fetched")) {
            continue;
        }
        let r = rt.call("files.preview", json!({"path": target.to_str().unwrap()}));
        assert_eq!(
            code(r),
            "denied",
            "{} (a new store must be added to STORES)",
            target.display()
        );
        checked += 1;
    }
    assert!(checked >= 4, "only {checked} entries were checked");
    // Case variants name the same file on a case-insensitive volume.
    std::fs::write(state.join("settings.json"), r#"{"k":"v"}"#).unwrap();
    // Detected, not assumed: on a case-sensitive volume (ext4) a variant names no file at all.
    let folds = state.join("SETTINGS.JSON").exists();
    for variant in ["SETTINGS.JSON", "Settings.json", "sEtTiNgS.JsOn"] {
        assert_eq!(
            code(rt.call(
                "script.args",
                json!({"origin": "t", "file": state.join(variant).to_str().unwrap()})
            )),
            if folds { "denied" } else { "not_found" },
            "{variant} (case-insensitive volume: {folds})"
        );
    }
    // A write by a case variant (this is the one that truncated `settings.json` on macOS).
    let ws = rt.call("workspace.create", json!({"name": "cap"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    let session = tab["session"].as_str().unwrap().to_owned();
    for variant in ["SETTINGS.JSON", "Settings.json"] {
        let r = rt.call(
            "capture.start",
            json!({"session": session, "path": state.join(variant).to_str().unwrap(), "overwrite": true}),
        );
        assert_eq!(code(r), "denied", "{variant}");
    }
    assert_eq!(
        std::fs::read_to_string(state.join("settings.json")).unwrap(),
        r#"{"k":"v"}"#
    );
}

#[test]
fn unicode_fold_variants_of_a_store_name_create_and_replace_nothing() {
    let (rt, base) = rt("state-fold");
    let state = base.join("state");
    rt.call("files.roots", json!({"set": [base.to_str().unwrap()]}))
        .unwrap();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let session = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    // `ſ` folds to `s` and the Kelvin sign to `k` on APFS-style volumes; composed and decomposed
    // spellings are one name there. None may create (or open) a store, present or not.
    for name in [
        "tokens.j\u{17f}on",
        "\u{17f}ettings.json",
        "\u{212A}eybindings.json",
        "pluginſ",
        "se\u{0301}ttings.json",
        "w\u{6f}rk",
    ] {
        let stem = name.replace('\u{0301}', "");
        let target = state.join(name);
        let r = rt.call(
            "capture.start",
            json!({"session": session, "path": target.to_str().unwrap(), "overwrite": true}),
        );
        if !name.is_ascii() {
            assert_eq!(code(r), "denied", "{name}");
        }
        for real in ["tokens.json", "settings.json", "keybindings.json"] {
            assert!(
                !state.join(real).exists()
                    || std::fs::metadata(state.join(real)).unwrap().len() > 0,
                "{name} created an empty {real} ({stem})"
            );
        }
    }
    // A rename onto a fold variant of a store is refused before anything moves.
    std::fs::write(state.join("x.part"), "remote bytes").unwrap();
    let r = rt.rename_within(&state.join("x.part"), &state.join("\u{17f}ettings.json"));
    assert_eq!(r.unwrap_err().code, "denied");
    assert!(state.join("x.part").exists());
    assert!(
        !state.join("settings.json").exists()
            || std::fs::read_to_string(state.join("settings.json")).unwrap() != "remote bytes"
    );
}

#[test]
fn the_capture_index_cannot_delete_files_outside_the_capture_directory_or_a_store() {
    let (rt, base) = rt("capture-index");
    let state = base.join("state");
    let cap = base.join("cap");
    std::fs::create_dir_all(&cap).unwrap();
    std::fs::write(state.join("settings.json"), "keep me").unwrap();
    let outside = base.join("outside.txt");
    std::fs::write(&outside, "keep me too").unwrap();
    std::fs::write(cap.join("old.txt"), "an old capture").unwrap();
    std::fs::write(cap.join("sub.txt"), "x").unwrap();
    // An index someone planted: absolute, `../`, a store and a separator-bearing name, plus one
    // honest entry (a control: retention must still work).
    let body = format!(
        "0 {}\n0 ../state/settings.json\n0 ./../outside.txt\n0 sub/../old.txt\n0 old.txt\n",
        outside.display()
    );
    std::fs::write(cap.join(".seyal-captures"), body).unwrap();
    rt.call("files.roots", json!({"set": [base.to_str().unwrap()]}))
        .unwrap();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let session = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "capture.start",
        json!({"session": session, "path": cap.join("new.txt").to_str().unwrap(),
               "retention": {"max_age_ms": 1}}),
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep me too");
    assert_eq!(
        std::fs::read_to_string(state.join("settings.json")).unwrap(),
        "keep me"
    );
    assert!(
        !cap.join("old.txt").exists(),
        "control: a real indexed capture is pruned"
    );
    // The index itself is never a capture target.
    let r = rt.call(
        "capture.start",
        json!({"session": session, "path": cap.join(".seyal-captures").to_str().unwrap(), "overwrite": true}),
    );
    assert_eq!(code(r), "denied");
}

#[test]
fn a_token_is_refused_verify_remote_next_to_manifest_url() {
    let (rt, base) = rt("verify-remote");
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let g = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .current_dir(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    g(&["init", "-q", "-b", "work"]);
    std::fs::write(repo.join("a"), "1").unwrap();
    g(&["add", "."]);
    g(&["commit", "-q", "-m", "1"]);
    // A restricted caller reads only a repository inside the allowed roots (AUZ-01).
    rt.call("files.roots", json!({"set": [repo.to_str().unwrap()]}))
        .unwrap();
    let params = json!({"dir": repo.to_str().unwrap(), "verify_remote": true});
    let token = limited(&["approve", "admin"]);
    assert_eq!(
        code(with_caller(Some(token), || rt.call("publish.status", params.clone()))),
        "denied"
    );
    // Without verify_remote it is the same call and works for the token.
    let plain = json!({"dir": repo.to_str().unwrap()});
    assert!(
        with_caller(Some(limited(&["approve", "admin"])), || rt
            .call("publish.status", plain))
        .is_ok()
    );
    assert!(with_caller(Some(Caller::full()), || rt.call("publish.status", params)).is_ok());
}

#[test]
fn a_named_service_layout_below_the_base_state_directory_is_protected_both_ways() {
    // seyal-term keeps a named service's stores at <base>/sessions/<name>/ and its log next to the
    // base's own files.
    let base = std::fs::canonicalize(common::unique_dir("service-layout")).unwrap();
    let state = base.join("seyal-next");
    let named = state.join("sessions/work1");
    std::fs::create_dir_all(named.join("ext")).unwrap();
    let default_rt = Runtime::with_state(Some(state.join("terminal-runtime.json")));
    let named_rt = Runtime::with_state(Some(named.join("terminal-runtime.json")));
    for (f, body) in [
        ("sessions/work1/settings.json", r#"{"v":"named"}"#),
        ("sessions/work1/ext/tokens.json", r#"{"v":"tokens"}"#),
        ("service.log", "log"),
        ("service-work1.log", "log"),
        ("settings.json", r#"{"v":"default"}"#),
    ] {
        std::fs::write(state.join(f), body).unwrap();
    }
    for rt in [&default_rt, &named_rt] {
        rt.call("files.roots", json!({"set": [base.to_str().unwrap()]}))
            .unwrap();
        for f in [
            "sessions/work1/settings.json",
            "sessions/work1/ext/tokens.json",
            "service.log",
            "service-work1.log",
            "settings.json",
        ] {
            let path = state.join(f);
            assert_eq!(
                code(rt.call("files.preview", json!({"path": path.to_str().unwrap()}))),
                "denied",
                "{f}"
            );
        }
    }
    // A write by name from the named runtime onto the default's store.
    let ws = named_rt
        .call("workspace.create", json!({"name": "w"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let session = named_rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    for f in ["settings.json", "sessions/work1/settings.json"] {
        let r = named_rt.call(
            "capture.start",
            json!({"session": session, "path": state.join(f).to_str().unwrap(), "overwrite": true}),
        );
        assert_eq!(code(r), "denied", "{f}");
    }
    assert_eq!(
        std::fs::read_to_string(state.join("settings.json")).unwrap(),
        r#"{"v":"default"}"#
    );
    assert_eq!(
        std::fs::read_to_string(named.join("settings.json")).unwrap(),
        r#"{"v":"named"}"#
    );
}

#[test]
fn a_path_through_a_firmlink_alias_does_not_get_around_the_guard() {
    // macOS reaches the same directory as /System/Volumes/Data/...; canonicalize does not resolve
    // that, so the guard recognises a state directory by identity, not by its spelling.
    let data = std::path::Path::new("/System/Volumes/Data");
    if !data.is_dir() {
        common::skipped("no /System/Volumes/Data on this platform");
        return;
    }
    let (rt, base) = rt("firmlink");
    let state = base.join("state");
    std::fs::create_dir_all(state.join("work")).unwrap();
    std::fs::write(state.join("work/work.json"), "secret").unwrap();
    std::fs::write(state.join("settings.json"), "secret").unwrap();
    rt.call("files.roots", json!({"set": [data.to_str().unwrap()]}))
        .unwrap();
    for f in ["work/work.json", "settings.json"] {
        let alias = format!("{}{}", data.display(), state.join(f).display());
        if !std::path::Path::new(&alias).exists() {
            common::skipped(&format!("{alias} is not reachable"));
            continue;
        }
        assert_eq!(
            code(rt.call("files.preview", json!({"path": alias}))),
            "denied",
            "{f}"
        );
        assert_eq!(
            code(rt.call("script.args", json!({"origin": "t", "file": alias}))),
            "denied",
            "{f}"
        );
    }
}

#[test]
fn a_rename_onto_a_fifo_does_not_block_and_a_fake_fetched_file_is_not_an_exemption() {
    let (rt, base) = rt("fifo-fetched");
    let state = base.join("state");
    rt.call("files.roots", json!({"set": [base.to_str().unwrap()]}))
        .unwrap();
    let dl = base.join("dl");
    std::fs::create_dir_all(&dl).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(dl.join("x"))
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(dl.join("x.part"), "bytes").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let (rt2, from, to) = (rt.clone(), dl.join("x.part"), dl.join("x"));
    std::thread::spawn(move || {
        let _ = tx.send(rt2.rename_within(&from, &to).is_ok());
    });
    assert!(
        rx.recv_timeout(std::time::Duration::from_secs(10)).is_ok(),
        "rename_within blocked on a FIFO destination"
    );
    // `more/fetched` is only an exemption where it is a real directory.
    std::fs::create_dir_all(state.join("more")).unwrap();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let session = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = rt.call(
        "capture.start",
        json!({"session": session, "path": state.join("more/fetched").to_str().unwrap()}),
    );
    assert_eq!(code(r), "denied");
    assert!(!state.join("more/fetched").exists());
}

#[test]
fn the_state_lock_cannot_be_replaced_pruned_or_renamed_over() {
    let base = std::fs::canonicalize(common::unique_dir("state-lock")).unwrap();
    let state = base.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let rt = Runtime::try_with_state(Some(state.join("layout.json"))).unwrap();
    assert!(
        state.join("state.lock").exists(),
        "the runtime holds the lock file"
    );
    rt.call("files.roots", json!({"set": [base.to_str().unwrap()]}))
        .unwrap();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let session = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    // Overwrite by capture, by name and by case variant.
    for name in ["state.lock", "STATE.LOCK"] {
        let r = rt.call(
            "capture.start",
            json!({"session": session, "path": state.join(name).to_str().unwrap(), "overwrite": true}),
        );
        assert_eq!(code(r), "denied", "{name}");
    }
    // A planted index that names it, then retention over the state directory.
    std::fs::write(state.join(".seyal-captures"), "0 state.lock\n").unwrap();
    let _ = rt.call(
        "capture.prune",
        json!({"dir": state.to_str().unwrap(), "keep": 0, "confirm": true}),
    );
    assert!(
        state.join("state.lock").exists(),
        "retention deleted the lock"
    );
    // A rename (what a copy finishes with) onto it.
    std::fs::write(state.join("x.part"), "bytes").unwrap();
    let r = rt.rename_within(&state.join("x.part"), &state.join("state.lock"));
    assert_eq!(r.unwrap_err().code, "denied");
    // A second runtime on the directory is still refused: the lock is still ours.
    let second = Runtime::try_with_state(Some(state.join("layout.json")));
    assert!(second.is_err(), "two writers on one state directory");
}

#[test]
fn listing_and_selecting_never_name_a_store() {
    let (rt, base) = rt("list-select");
    let state = base.join("state");
    std::fs::write(state.join("settings.json"), "{}").unwrap();
    std::fs::write(state.join("input.txt"), "mine").unwrap();
    rt.call("files.roots", json!({"set": [base.to_str().unwrap()]}))
        .unwrap();
    let listing = rt
        .call("files.list", json!({"path": state.to_str().unwrap()}))
        .unwrap();
    let names: Vec<&str> = listing["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    assert!(names.contains(&"input.txt"), "{names:?}");
    assert!(
        !names.contains(&"settings.json"),
        "a store was listed: {names:?}"
    );
    let sel = rt.call(
        "files.select",
        json!({"path": state.join("settings.json").to_str().unwrap()}),
    );
    assert_eq!(code(sel), "denied");
}
