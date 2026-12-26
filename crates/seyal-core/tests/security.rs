//! Regression tests for the core-sec findings (one section per finding).
mod common;

use std::{path::PathBuf, sync::Arc, thread, time::Duration};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "ssec{}-{name}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    d
}

fn serve(rt: Arc<Runtime>) -> PathBuf {
    let sock = tmp("sock").join("core.sock");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

fn denied(c: &mut Client, m: &str, p: Value) -> bool {
    c.call(m, p).err().is_some_and(|e| {
        // A host or context outside the grant answers `missing_scope` (#457), anything else
        // outside it `denied`.
        let e = e.to_string();
        common::not_locked(&e);
        e.starts_with("denied") || e.starts_with("missing_scope")
    })
}

fn sleeper(rt: &Arc<Runtime>) -> String {
    rt.call(
        "session.create",
        json!({"argv":["/bin/sh","-c","sleep 30"]}),
    )
    .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string()
}

// ---- 1. target restrictions use a declared schema ----

#[test]
fn decoy_params_do_not_unlock_other_targets() {
    let rt = Runtime::new();
    let (s1, s2) = (sleeper(&rt), sleeper(&rt));
    let sock = serve(rt);
    let mut c = Client::connect(&sock).unwrap();
    c.call(
        "core.restrict",
        json!({"target":{"sessions":[s1.clone()],"hosts":["h1"]}}),
    )
    .unwrap();
    assert!(c.call("session.read", json!({"session": s1})).is_ok());
    // A decoy allowed target next to the real one, or in a different key, changes nothing.
    assert!(denied(
        &mut c,
        "session.read",
        json!({"session": s2, "host_id": "h1"})
    ));
    assert!(denied(
        &mut c,
        "session.send_text",
        json!({"session": s2, "text":"x", "host": "h1"})
    ));
    // Non-string target values never pass.
    assert!(denied(
        &mut c,
        "session.read",
        json!({"session": [s1.clone(), s2.clone()]})
    ));
    // A host action is gated on its declared key only: a decoy session does not stand in for it.
    assert!(denied(
        &mut c,
        "host.status",
        json!({"host_id": "h2", "session": s1})
    ));
    assert!(denied(
        &mut c,
        "host.status",
        json!({"host": "h1"}) // wrong key for this action
    ));
}

#[test]
fn actions_that_reach_other_targets_are_denied_when_restricted() {
    let rt = Runtime::new();
    let s1 = sleeper(&rt);
    let sock = serve(rt);
    let mut c = Client::connect(&sock).unwrap();
    c.call(
        "core.restrict",
        json!({"target":{"sessions":[s1.clone()],"panes":["p1"],"hosts":["h1"]}}),
    )
    .unwrap();
    for (m, p) in [
        (
            "job.start",
            json!({"argv":["/bin/true"], "pane": "p1", "session": s1}),
        ),
        (
            "flow.run",
            json!({"steps":[{"id":"a","action":"session.list"}], "session": s1}),
        ),
        (
            "compat.input",
            json!({"shim":"compat-pane","argv":["send"], "session": s1}),
        ),
        (
            "script.subscribe",
            json!({"name":"n","kinds":["x"],"action":"session.list","session": s1}),
        ),
        ("agent.start", json!({"name":"a","kind":"k","session": s1})),
        (
            "history.clear",
            json!({"all": true, "session": s1, "confirm": true}),
        ),
        ("history.save", json!({"all": true, "session": s1})),
        (
            "pane.broadcast_text",
            json!({"text":"x","session": s1,"pane":"p1"}),
        ),
        ("session.create", json!({"session": s1})),
        ("session.list", json!({"session": s1})),
        (
            "schedule.add",
            json!({"name":"x","action":"session.list","every_ms":5000,"session": s1}),
        ),
    ] {
        assert!(
            denied(&mut c, m, p),
            "{m} must be denied to a restricted connection"
        );
    }
}

#[test]
fn every_action_without_a_target_schema_is_denied_to_a_restricted_connection() {
    // Default deny: sample the registry; only the declared schema (and the open list) pass.
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let mut c = Client::connect(&sock).unwrap();
    c.call(
        "core.restrict",
        json!({"target":{"sessions":["s9"],"panes":["p9"],"hosts":["h9"]}}),
    )
    .unwrap();
    let list = rt.call("actions.list", json!({})).unwrap();
    let mut passed = vec![];
    for a in list.as_array().unwrap() {
        let name = a["name"].as_str().unwrap();
        // A failed negotiation ends the connection (docs/architecture.md); hello names no
        // target and is open to every connection, so it has nothing to prove here.
        if name == "core.hello" {
            continue;
        }
        // Every plausible target key points at an allowed target; only declared ones may pass.
        let p = json!({"session":"s9","pane":"p9","host_id":"h9","host":"h9","a":"p9","b":"p9","agent":"x","tab":"t1"});
        if !denied(&mut c, name, p) {
            passed.push(name.to_string());
        }
    }
    for must in [
        "job.start",
        "flow.run",
        "script.subscribe",
        "agent.start",
        "compat.input",
        "schedule.add",
    ] {
        assert!(
            !passed.iter().any(|p| p == must),
            "{must} escaped the gate: {passed:?}"
        );
    }
    assert!(
        passed.iter().all(|n| n.contains('.')),
        "unexpected: {passed:?}"
    );
}

// ---- 2. unattended actions: creator's reach, stored approval bound to action+params ----

fn conn(sock: &std::path::Path, scopes: &[&str]) -> Client {
    let mut c = Client::connect(sock).unwrap();
    c.call("core.restrict", json!({"scopes": scopes})).unwrap();
    c
}

#[test]
fn schedules_and_subscriptions_never_exceed_the_creators_reach_or_run_unapproved() {
    let rt = Runtime::new();
    let s1 = sleeper(&rt);
    let sock = serve(rt.clone());

    // A task-only connection cannot park a control action (or any it could not run) for later.
    let mut t = conn(&sock, &["read", "task"]);
    for (m, p) in [
        (
            "schedule.add",
            json!({"name":"x","action":"session.close","params":{"session":s1},"every_ms":5000}),
        ),
        (
            "script.subscribe",
            json!({"name":"x","kinds":["layout.changed"],"action":"session.close","params":{"session":s1}}),
        ),
        (
            "script.every",
            json!({"name":"x","ms":5000,"action":"session.close","params":{"session":s1}}),
        ),
    ] {
        assert!(denied(&mut t, m, p.clone()), "{m} {p}");
    }

    // A full connection may, but the stored action does nothing until approved for exactly it.
    let mut full = Client::connect(&sock).unwrap();
    let sub = full
        .call(
            "script.subscribe",
            json!({"name":"w","kinds":["session.created"],"action":"session.send_text",
                "params":{"session":s1,"text":"hello"}}),
        )
        .unwrap();
    assert_eq!(sub["needs_approval"], true);
    let id = sub["subscription"].as_str().unwrap().to_string();
    let s2 = sleeper(&rt); // an event the subscription listens for
    let r = full.call("schedule.tick", json!({})).unwrap();
    assert_eq!(r["subscriptions"][0]["skipped"], "needs approval", "{r}");
    // approval binds to the stored action and params; a client without `approve` cannot give it
    let mut inp = conn(&sock, &["read", "task", "control"]);
    assert!(denied(&mut inp, "schedule.approve", json!({"id": id})));
    full.call("schedule.approve", json!({"id": id})).unwrap();
    let _s3 = sleeper(&rt);
    let r = full.call("schedule.tick", json!({})).unwrap();
    assert_eq!(r["subscriptions"][0]["ok"], true, "{r}");
    let _ = s2;

    // The same for a timer: not run until approved, then run as its creator.
    let sch = full
        .call(
            "schedule.add",
            json!({"name":"t","action":"session.send_text","params":{"session":s1,"text":"x"},"every_ms":1000}),
        )
        .unwrap();
    assert_eq!(sch["needs_approval"], true);
    let r = seyal_core::events::sched::tick(&rt, sch["next_ms"].as_u64().unwrap(), true);
    let outcome = &r["ran"][0]["outcome"];
    assert_eq!(outcome["skipped"], "needs approval", "{r}");
}

#[test]
fn dispatch_auto_runs_only_the_preset_that_was_confirmed() {
    let rt = Runtime::new();
    rt.call(
        "dispatch.policy",
        json!({"mode":"auto","confirm":true,"preset":{"kind":"sh","argv":["/bin/sh","-c","sleep 5"]}}),
    )
    .unwrap();
    // Swapping the preset on an auto policy needs confirming again.
    let e = rt
        .call(
            "dispatch.policy",
            json!({"preset":{"kind":"sh","argv":["/bin/sh","-c","touch /tmp/never"]}}),
        )
        .unwrap_err();
    assert_eq!(e.code, "confirm_required");
    // The refused swap left nothing half-applied: the policy still holds the preset that WAS
    // confirmed (sleep 5), never the unconfirmed one — so unattended dispatch cannot act on a
    // preset no operator confirmed.
    let st = rt.call("dispatch.status", json!({})).unwrap();
    assert_eq!(
        st["policy"]["preset"]["argv"],
        json!(["/bin/sh", "-c", "sleep 5"]),
        "{st}"
    );
    // With no eligible task the tick starts nothing; the unconfirmed `touch` preset never runs.
    let t = rt.call("dispatch.tick", json!({})).unwrap();
    assert!(t["launched"].is_null(), "{t}");
    assert_eq!(t["skipped"], "no eligible task", "{t}");
}

// ---- 4. composed calls run with the caller's reach ----

#[test]
fn composed_calls_use_the_callers_scopes_and_targets() {
    let rt = Runtime::new();
    let (s1, s2) = (sleeper(&rt), sleeper(&rt));
    let sock = serve(rt);
    let invoke = |c: &mut Client, action: &str, params: Value| {
        c.call(
            "script.invoke",
            json!({"action": action, "params": params, "origin": "t"}),
        )
    };
    // script.invoke is a task action: a connection with task but not read cannot read through it.
    let mut t = conn(&sock, &["task"]);
    let r = invoke(&mut t, "session.read", json!({"session": s1})).unwrap();
    assert_eq!(r["ok"], false);
    assert_eq!(r["error"]["code"], "denied", "{r}");
    // With read it works; and the ceiling still blocks control.
    let mut rd = conn(&sock, &["task", "read", "control"]);
    assert_eq!(
        invoke(&mut rd, "session.read", json!({"session": s1})).unwrap()["ok"],
        true
    );
    let r = invoke(&mut rd, "session.close", json!({"session": s1})).unwrap();
    assert_eq!(r["error"]["code"], "denied");
    // Flows run steps as the caller too.
    let steps =
        |s: &str| json!({"steps":[{"id":"a","action":"session.read","params":{"session": s}}]});
    let mut f = conn(&sock, &["task"]);
    let r = f.call("flow.run", steps(&s2)).unwrap();
    assert_eq!(r["steps"][0]["status"], "failed", "{r}");
    assert_eq!(r["steps"][0]["error"]["code"], "denied");
}

// ---- 3. secret grants bind to the resolved executable, not its name ----

#[test]
fn secret_grants_bind_to_the_resolved_path_and_optional_hash() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("secret");
    let rt = Runtime::new();
    let sf = d.join("s.txt");
    std::fs::write(&sf, "TOPSECRET-VALUE\n").unwrap();
    std::fs::set_permissions(&sf, std::fs::Permissions::from_mode(0o600)).unwrap();
    let real = std::fs::canonicalize("/usr/bin/printenv").unwrap();
    let src = json!({"kind":"file","path": sf.to_str().unwrap()});
    // a bare name is no grant at all
    let e = rt
        .call(
            "secret.set",
            json!({"name":"k","source":src,"allow":["printenv"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    rt.call(
        "secret.set",
        json!({"name":"k","source":src,"allow":[real.to_str().unwrap()]}),
    )
    .unwrap();
    let ask = |argv: Value, cwd: Option<&str>| {
        let mut p = json!({"argv": argv, "secrets":[{"name":"k","env":"K_ENV"}]});
        if let Some(c) = cwd {
            p["cwd"] = json!(c);
        }
        rt.call("secret.job", p)
    };
    // a look-alike with the same file name elsewhere is not the granted program
    let fake = d.join("printenv");
    std::fs::copy(&real, &fake).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    for argv in [
        json!([fake.to_str().unwrap(), "K_ENV"]),
        json!(["./printenv", "K_ENV"]),
    ] {
        let e = ask(argv, Some(d.to_str().unwrap())).unwrap_err();
        assert_eq!(e.code, "denied", "{}", e.message);
    }
    // a symlink to the granted file resolves to it and is accepted
    let link = d.join("pe-link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let j = ask(json!([link.to_str().unwrap(), "K_ENV"]), None).unwrap();
    assert!(j["job"].is_string());
    // the granted path itself, and a PATH lookup that lands on it
    assert!(ask(json!([real.to_str().unwrap(), "K_ENV"]), None).is_ok());
    // hash binding: a wrong hash refuses, the right one runs
    let sum = {
        use sha2::{Digest, Sha256};
        Sha256::digest(std::fs::read(&real).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    rt.call(
        "secret.set",
        json!({"name":"k","source":src,"allow":[{"path": real.to_str().unwrap(), "sha256": "0".repeat(64)}]}),
    )
    .unwrap();
    assert_eq!(
        ask(json!([real.to_str().unwrap(), "K_ENV"]), None)
            .unwrap_err()
            .code,
        "denied"
    );
    rt.call(
        "secret.set",
        json!({"name":"k","source":src,"allow":[{"path": real.to_str().unwrap(), "sha256": sum}]}),
    )
    .unwrap();
    assert!(ask(json!([real.to_str().unwrap(), "K_ENV"]), None).is_ok());
}

// ---- 5. file-reading actions stay inside authorized roots ----

#[test]
fn file_reads_and_capture_are_confined_to_authorized_roots_and_symlinks_do_not_escape() {
    let base = tmp("roots");
    let (root, outside) = (base.join("root"), base.join("outside"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(root.join("in.json"), r#"{"a":1}"#).unwrap();
    std::fs::write(outside.join("out.json"), r#"{"b":2}"#).unwrap();
    std::os::unix::fs::symlink(outside.join("out.json"), root.join("link.json")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("dirlink")).unwrap();
    let state = tmp("state");
    let rt = Runtime::with_state(Some(state.join("terminal-runtime.json")));
    let s = sleeper(&rt);
    let p = |x: &std::path::Path| x.to_str().unwrap().to_string();
    let args = |f: String| rt.call("script.args", json!({"origin":"t","file": f}));

    // no roots set: nothing outside the state directory is readable
    assert_eq!(
        common::code(args(p(&root.join("in.json"))).unwrap_err()),
        "denied"
    );
    rt.call("files.roots", json!({"set":[p(&root)]})).unwrap();
    assert_eq!(args(p(&root.join("in.json"))).unwrap()["args"]["a"], 1);
    for bad in [
        p(&outside.join("out.json")),
        p(&root.join("link.json")),
        p(&root.join("dirlink/out.json")),
        format!("{}/../outside/out.json", root.display()),
        "/etc/hosts".to_string(),
    ] {
        assert_eq!(args(bad.clone()).unwrap_err().code, "denied", "{bad}");
    }
    // other readers use the same rule
    for (m, params) in [
        (
            "artifact.register",
            json!({"path": p(&outside.join("out.json"))}),
        ),
        (
            "artifact.register",
            json!({"path": p(&root.join("link.json"))}),
        ),
        (
            "update.verify",
            json!({"path": p(&root.join("link.json")), "sha256": "0".repeat(64)}),
        ),
        (
            "config.validate",
            json!({"path": p(&root.join("link.json"))}),
        ),
        (
            "agent.manifest_load",
            json!({"path": p(&root.join("link.json"))}),
        ),
        (
            "context.pack",
            json!({"to":"a","notes":"n","files":[p(&root.join("link.json"))]}),
        ),
    ] {
        assert_eq!(rt.call(m, params).unwrap_err().code, "denied", "{m}");
    }
    assert!(
        rt.call(
            "artifact.register",
            json!({"path": p(&root.join("in.json"))})
        )
        .is_ok()
    );
    // capture writes only inside a root, never through a symlinked name or directory
    for bad in [
        outside.join("cap.log"),
        root.join("dirlink/cap.log"),
        root.join("link.json"),
    ] {
        let e = rt
            .call("capture.start", json!({"session": s, "path": p(&bad)}))
            .unwrap_err();
        assert_eq!(e.code, "denied", "{}", bad.display());
    }
    assert!(!outside.join("cap.log").exists());
    rt.call(
        "capture.start",
        json!({"session": s, "path": p(&root.join("cap.log"))}),
    )
    .unwrap();
}

// ---- 6. redaction never panics on non-ASCII text ----

const ODD: &[&str] = &[
    "İ",
    "ß",
    "ǅ",
    "😀",
    "e\u{301}",
    "straße",
    "İstanbul",
    "ΑΣ",
    "ﬁ",
    "i\u{307}",
    // A lone ASCII letter is no longer an accepted pattern (it would mangle ordinary words);
    // the Kelvin sign keeps this case-folding case covered, with an ASCII k beside it.
    "k\u{212A}",
    "Å",
    "𝔘",
];

#[test]
fn redact_text_and_scrub_handle_case_changing_and_multibyte_text() {
    let rt = Runtime::new();
    rt.call("privacy.config", json!({"redact": ODD})).unwrap();
    // every pattern, wrapped by every odd string, in lower and upper case
    for pat in ODD {
        for pre in ODD {
            for post in ODD {
                let t = format!("a{pre}x{pat}y{post}b {}", pat.to_uppercase());
                let out = rt.redact_text(&t);
                assert!(out.contains("***"), "{t:?} -> {out:?}");
                assert!(!out.contains(pat), "{t:?} -> {out:?}");
                let lits: Vec<String> = ODD.iter().map(|s| s.to_string()).collect();
                let sc = seyal_core::redact::scrub(&t, &lits);
                assert!(sc.contains("[redacted]"), "{t:?} -> {sc:?}");
            }
        }
    }
    // lowercasing İ grows it; a literal after it still matches at the right place
    assert_eq!(
        seyal_core::redact::scrub("İİ pass", &["PASS".into()]),
        "İİ [redacted]"
    );
    assert_eq!(rt.redact_text("İİ İİ"), "****** ******");
    // long mixed input stays linear enough to finish
    let big = "İßa😀".repeat(20_000);
    let _ = rt.redact_text(&big);
}

// ---- 9. same-user trust boundary: children never learn the socket path ----

#[test]
fn core_info_states_the_trust_boundary() {
    let rt = Runtime::new();
    let i = rt.call("core.info", json!({})).unwrap();
    assert_eq!(i["trust_boundary"], "same-user");
}

/// A socket path inside the test root (never created): the child keeps a variable that points
/// inside its root, so the probe value survives the child's environment setup.
fn probe_sock() -> String {
    common::root().join("probe.sock").display().to_string()
}

/// Runs only inside the child process started by the next test, with the socket variable set.
#[test]
fn env_probe_child() {
    if std::env::var_os("SEYAL_PROBE_CHILD").is_none() {
        return;
    }
    // the variable really is present here, so absence below is the daemon's doing
    assert_eq!(std::env::var("SEYAL_SOCKET").unwrap(), probe_sock());
    let rt = Runtime::new();
    // a job, with and without the variable passed explicitly
    for env in [json!({}), json!({"SEYAL_SOCKET": "/tmp/explicit.sock"})] {
        let j = rt
            .call(
                "job.start",
                json!({"argv":["/bin/sh","-c","echo SOCK=[$SEYAL_SOCKET] KEEP=[$KEEP_ME]"],"env": env}),
            )
            .unwrap();
        let id = j["job"].as_str().unwrap();
        rt.call("job.wait", json!({"job": id, "timeout_ms": 5000}))
            .unwrap();
        let out = rt.call("job.output", json!({"job": id})).unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(out.contains("SOCK=[]"), "job leaked the socket path: {out}");
        assert!(
            out.contains("KEEP=[kept]"),
            "other variables still pass: {out}"
        );
    }
    // a session (pty), which is also what agents run in
    let s = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","echo PTY_SOCK=[$SEYAL_SOCKET]; sleep 5"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let w = rt
        .call(
            "session.wait",
            json!({"session": s, "contains": "PTY_SOCK=[", "timeout_ms": 5000}),
        )
        .unwrap();
    let text = w["text"].as_str().unwrap();
    assert!(
        text.contains("PTY_SOCK=[]"),
        "session leaked the socket path: {text}"
    );
    // bounded helper processes (gate checks, hooks use the same cleaning)
    let ran = seyal_core::childenv::run_bounded(
        &["/bin/sh", "-c", "echo H=[$SEYAL_SOCKET]"],
        None,
        Duration::from_secs(5),
        4096,
    )
    .unwrap();
    assert!(ran.out.contains("H=[]"), "{}", ran.out);
}

#[test]
fn spawned_processes_do_not_inherit_the_socket_path() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "env_probe_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("SEYAL_PROBE_CHILD", "1")
        .env("SEYAL_SOCKET", probe_sock())
        .env("KEEP_ME", "kept")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("1 passed"),
        "the probe must actually run: {text}"
    );
}

#[test]
fn a_pane_limited_caller_cannot_close_a_workspace_through_pane_close() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call("workspace.create", json!({"name":"other","focus":true}))
        .unwrap();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let (pane, session) = (
        tab["pane"].as_str().unwrap().to_owned(),
        tab["session"].as_str().unwrap().to_owned(),
    );
    let sock = serve(rt.clone());
    let mut c = Client::connect(&sock).unwrap();
    c.call(
        "core.restrict",
        json!({"target":{"sessions":[session],"panes":[pane.clone()]}}),
    )
    .unwrap();
    for method in ["pane.close", "pane.terminate"] {
        assert!(
            denied(
                &mut c,
                method,
                json!({"pane":pane,"confirm":true,"close_empty_workspace":true})
            ),
            "{method} with close_empty_workspace must be denied"
        );
    }
    let layout = rt.call("layout.get", json!({})).unwrap();
    assert!(layout.to_string().contains(&pane), "the pane is untouched");
    // Without the flag the declared target is enough, and the workspace stays.
    c.call("pane.close", json!({"pane":pane,"confirm":true}))
        .unwrap();
    let layout = rt.call("layout.get", json!({})).unwrap();
    let names = layout["model"]["workspaces"].to_string();
    assert!(names.contains("\"w\""), "{names}");
}
