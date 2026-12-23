//! SEC rows through the real socket: approvals (SEC-003), and the other core security rows.
mod common;

use std::{path::PathBuf, sync::Arc, thread, time::Duration};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "ssc{}-{name}-{:x}",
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

fn conn(sock: &std::path::Path, scopes: &[&str]) -> Client {
    let mut c = Client::connect(sock).unwrap();
    c.call("core.restrict", json!({"scopes": scopes})).unwrap();
    c
}

fn code(c: &mut Client, m: &str, p: Value) -> String {
    c.call(m, p)
        .expect_err(m)
        .to_string()
        .split(':')
        .next()
        .unwrap()
        .to_string()
}

// ------------------------------------------------------------------ SEC-003

#[test]
fn an_approval_is_bound_to_the_exact_action_and_params_and_is_single_use() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let mut agent = conn(&sock, &["read", "task"]);
    let mut human = Client::connect(&sock).unwrap();
    let act = "work.create";
    let args = json!({"objective":"delete the staging db","owner":"agent"});
    // Without approval the agent cannot do it at all.
    assert_eq!(code(&mut agent, act, args.clone()), "denied");
    // The agent asks; nothing runs until a person with `approve` says yes.
    let a = agent
        .call(
            "approval.request",
            json!({"action":act,"params":args,"requested_by":"bot","ttl_ms":60000}),
        )
        .unwrap();
    let (id, nonce, req) = (
        a["approval"].as_str().unwrap().to_string(),
        a["nonce"].as_str().unwrap().to_string(),
        a["request"].as_str().unwrap().to_string(),
    );
    let run = |c: &mut Client, n: &str, act: &str, p: Value| {
        c.call(
            "approval.run",
            json!({"approval": id, "nonce": n, "action": act, "params": p}),
        )
    };
    let state = |c: &mut Client| {
        c.call("approval.status", json!({"approval": id})).unwrap()["state"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(state(&mut agent), "pending");
    assert_eq!(
        run(&mut agent, &nonce, act, args.clone())
            .unwrap_err()
            .to_string()
            .split(':')
            .next()
            .unwrap(),
        "not_approved"
    );
    // The nonce never appears where the person looks.
    let listed = human.call("request.list", json!({})).unwrap().to_string();
    assert!(
        !listed.contains(&nonce),
        "the nonce stays with the requester"
    );
    assert!(
        listed.contains("delete the staging db"),
        "the person sees the exact params"
    );
    // The agent cannot approve its own request (no approve scope).
    assert_eq!(
        code(
            &mut agent,
            "request.answer",
            json!({"id": req, "approve": true})
        ),
        "denied"
    );
    human
        .call("request.answer", json!({"id": req, "approve": true}))
        .unwrap();
    assert_eq!(state(&mut agent), "approved");
    // Wrong nonce, other action, mutated params: all refused and none spends the grant.
    for (n, ac, p, want) in [
        ("0000", act, args.clone(), "bad_nonce"),
        (nonce.as_str(), "work.archive", args.clone(), "mutated"),
        (
            nonce.as_str(),
            act,
            json!({"objective":"delete the PRODUCTION db","owner":"agent"}),
            "mutated",
        ),
        (nonce.as_str(), act, json!({}), "mutated"),
    ] {
        let e = run(&mut agent, n, ac, p).unwrap_err().to_string();
        assert!(e.starts_with(want), "{e}");
    }
    assert_eq!(
        state(&mut agent),
        "approved",
        "a rejected attempt does not spend it"
    );
    // The exact call works once, as an elevated single call; the agent is still narrow afterwards.
    let r = run(&mut agent, &nonce, act, args.clone()).unwrap();
    assert_eq!(r["spent"], true);
    assert_eq!(r["result"]["objective"], "delete the staging db");
    assert_eq!(state(&mut agent), "used");
    assert!(
        run(&mut agent, &nonce, act, args.clone())
            .unwrap_err()
            .to_string()
            .starts_with("replay")
    );
    assert_eq!(code(&mut agent, act, args.clone()), "denied");
    // A denied request never runs; an expired one cannot be redeemed.
    let b = agent
        .call("approval.request", json!({"action":act,"params":args}))
        .unwrap();
    human
        .call(
            "request.answer",
            json!({"id": b["request"], "approve": false}),
        )
        .unwrap();
    let e = agent
        .call(
            "approval.run",
            json!({"approval": b["approval"], "nonce": b["nonce"], "action": act, "params": args}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("denied"), "{e}");
    let c = agent
        .call(
            "approval.request",
            json!({"action":act,"params":args,"ttl_ms":60}),
        )
        .unwrap();
    human
        .call(
            "request.answer",
            json!({"id": c["request"], "approve": true}),
        )
        .unwrap();
    thread::sleep(Duration::from_millis(120));
    let e = agent
        .call(
            "approval.run",
            json!({"approval": c["approval"], "nonce": c["nonce"], "action": act, "params": args}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("expired"), "{e}");
    // Privileged actions can never be approved into existence.
    for bad in [
        "core.stop",
        "token.create",
        "request.answer",
        "approval.run",
        "nope.nothing",
    ] {
        assert!(
            agent
                .call("approval.request", json!({"action": bad}))
                .is_err(),
            "{bad}"
        );
    }
}

#[test]
fn two_racing_redeemers_cannot_both_spend_one_approval() {
    let rt = Runtime::new();
    let a = rt
        .call(
            "approval.request",
            json!({"action":"work.create","params":{"objective":"o","owner":"x"}}),
        )
        .unwrap();
    rt.call(
        "request.answer",
        json!({"id": a["request"], "approve": true}),
    )
    .unwrap();
    let wins = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hs: Vec<_> = (0..8)
        .map(|_| {
            let (rt, a, wins) = (rt.clone(), a.clone(), wins.clone());
            thread::spawn(move || {
                let r = rt.call(
                    "approval.run",
                    json!({"approval": a["approval"], "nonce": a["nonce"], "action":"work.create","params":{"objective":"o","owner":"x"}}),
                );
                if r.is_ok() {
                    wins.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            })
        })
        .collect();
    for h in hs {
        h.join().unwrap();
    }
    assert_eq!(wins.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        rt.call("work.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

// ------------------------------------------------------------------ SEC-001

fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        out.push(p.clone());
        if e.file_type().unwrap().is_dir() {
            walk(&p, out);
        }
    }
}

#[test]
fn everything_seyal_stores_is_owner_only_whatever_the_umask() {
    use std::os::unix::fs::PermissionsExt;
    // A permissive umask is the worst case: nothing may depend on it.
    // SAFETY: umask has no memory-safety preconditions; restored below.
    let old = unsafe { libc::umask(0o000) };
    let base = std::env::temp_dir().join(format!("ssc-perm-{}", std::process::id()));
    let _ = common::remove_own(&base);
    let state = base.join("a/b/state");
    let rt = Runtime::with_state(Some(state.join("layout.json")));
    let work = rt
        .call("work.create", json!({"objective":"o","owner":"me"}))
        .unwrap();
    rt.call("task.create", json!({"title":"t"})).unwrap();
    rt.call(
        "attachment.put",
        json!({"name":"n","media_type":"text/plain","data":"aGVsbG8="}),
    )
    .unwrap();
    rt.call(
        "settings.set",
        json!({"key":"terminal.font_size","value": 15}),
    )
    .ok();
    rt.call("privacy.config", json!({"redact":["hunter2"]}))
        .unwrap();
    rt.call(
        "host.add",
        json!({"label":"h","host":"h.example","user":"me"}),
    )
    .unwrap();
    rt.call(
        "keys.set",
        json!({"context":"global","chord":"ctrl+shift+k","binding":{"action":"layout.get"}}),
    )
    .ok();
    rt.call("tab.create", json!({"argv":["/bin/sh","-c","sleep 5"]}))
        .ok();
    rt.call(
        "schedule.add",
        json!({"name":"s","action":"work.list","every_ms":60000}),
    )
    .unwrap();
    rt.call(
        "tool.register",
        json!({"name":"t","kind":"cli","argv":["/bin/echo"],"effect":"read"}),
    )
    .unwrap();
    let _ = work;
    let mut all = vec![];
    walk(&base, &mut all);
    assert!(all.len() >= 5, "state was written: {all:?}");
    for p in &all {
        let mode = std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode & 0o077,
            0,
            "{} is {:o}: group/other access",
            p.display(),
            mode
        );
    }
    // The directories we created are exactly 0700.
    assert_eq!(
        std::fs::metadata(&state).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(base.join("a"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    // The socket's directory is checked, not trusted: group-writable is refused.
    let loose = base.join("loose");
    std::fs::create_dir_all(&loose).unwrap();
    std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o775)).unwrap();
    assert!(server::check_dir(&loose.join("core.sock")).is_err());
    // SAFETY: umask only sets this process's file-creation mask; `old` came from the earlier call.
    unsafe { libc::umask(old) };
    let _ = common::remove_own(&base);
}

#[test]
fn the_daemon_socket_is_owner_only_and_peers_are_checked_by_uid() {
    use std::os::unix::fs::PermissionsExt;
    let rt = Runtime::new();
    let sock = serve(rt);
    let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode & 0o077, 0, "socket is {mode:o}");
    let mut c = Client::connect(&sock).unwrap();
    let info = c.call("core.info", json!({})).unwrap();
    assert_eq!(info["server_mode"]["mode"], "per-user");
    assert_eq!(info["server_mode"]["rejected_peers"], 0);
    // The refusal rule itself: another uid, and a peer that cannot be identified, are denied.
    // SAFETY: getuid has no preconditions.
    let me = unsafe { libc::getuid() };
    assert!(server::peer_allowed(Some(me), me));
    assert!(!server::peer_allowed(Some(me + 1), me));
    assert!(!server::peer_allowed(None, me));
}

// ------------------------------------------------------------------ SEC-002

#[test]
fn scopes_follow_the_privilege_of_what_an_action_does() {
    use seyal_core::runtime::ACTIONS;
    let scope = |n: &str| {
        ACTIONS
            .iter()
            .find(|a| a.name == n)
            .unwrap_or_else(|| panic!("{n}"))
            .scope
    };
    let rank = |s: &str| {
        ["read", "input", "task", "control", "admin", "approve"]
            .iter()
            .position(|x| *x == s)
            .unwrap()
    };
    // Anything that ends, removes, deletes or terminates is never an observe-only call.
    for a in ACTIONS.iter() {
        let tail = a.name.rsplit('.').next().unwrap();
        if [
            "close",
            "remove",
            "delete",
            "terminate",
            "purge",
            "kill",
            "stop",
            "uninstall",
            "revoke",
            "clear",
            "discard",
        ]
        .contains(&tail)
        {
            // A paste buffer is the one input-level thing that can be deleted.
            let floor = if a.name.starts_with("buffer.") {
                "input"
            } else {
                "task"
            };
            assert!(rank(a.scope) >= rank(floor), "{} is {}", a.name, a.scope);
        }
        // Reads never launch, send or write: nothing named like that may sit at `read`.
        if a.scope == "read" {
            assert!(
                ![
                    "start",
                    "run",
                    "send",
                    "write",
                    "kill",
                    "terminate",
                    "delete",
                    "create",
                    "install",
                    "exec"
                ]
                .contains(&tail),
                "{} is read but sounds like a change",
                a.name
            );
        }
    }
    // Capability by capability: input, launch, close, approval, forward, plugin, secrets, files.
    assert_eq!(scope("session.send_text"), "input");
    assert_eq!(scope("job.start"), "task");
    assert_eq!(scope("session.close"), "control");
    assert_eq!(scope("request.answer"), "approve");
    assert_eq!(scope("forward.open"), "control");
    assert_eq!(scope("plugin.activate"), "control");
    assert_eq!(scope("token.issue"), "approve");
    assert_eq!(scope("secret.set"), "approve");
    assert_eq!(scope("files.roots"), "admin");
    assert_eq!(
        scope("remote.read_file"),
        "control",
        "a remote read is not covered by authorized roots"
    );
    assert_eq!(scope("host.exec"), "control");
    assert_eq!(scope("tool.register"), "approve");
}

#[test]
fn a_bridge_to_another_host_never_widens_scope_and_exposed_forwards_need_approval() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let mut agent = conn(&sock, &["read", "task", "control"]);
    // Control may call the bridge, but not use it to reach an approve action on the far side.
    let h = rt
        .call(
            "host.add",
            json!({"label":"h","host":"h.example","user":"me"}),
        )
        .unwrap()["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    for m in [
        "request.answer",
        "token.issue",
        "core.stop",
        "tool.register",
    ] {
        let c = code(
            &mut agent,
            "host.api",
            json!({"host_id": h, "method": m, "params": {}}),
        );
        // Refused by the bridge (never bridged) or by the gate (needs approve): never sent.
        assert!(c == "denied" || c == "unsupported", "{m}: {c}");
    }
    // A forward beyond loopback is an approval-level act.
    assert_eq!(
        code(
            &mut agent,
            "forward.open",
            json!({"host_id": h, "direction":"local","listen_port":18080,"target_port":80,"expose":true})
        ),
        "denied"
    );
    // The same caller is also refused reading a remote file through the read-only door.
    let mut reader = conn(&sock, &["read"]);
    assert_eq!(
        code(
            &mut reader,
            "remote.read_file",
            json!({"host": h, "path":"/etc/passwd"})
        ),
        "denied"
    );
}

// ------------------------------------------------------------------ SEC-005

#[test]
fn terminal_output_cannot_plant_controls_in_metadata_or_a_command_anywhere() {
    let rt = Runtime::new();
    // A program that prints hostile OSC sequences: a title with escapes, a directory with a
    // newline-and-command, and a link with a control byte. Nothing it says is ever run.
    let marker = std::env::temp_dir().join(format!("sec5-marker-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let script = format!(
        "printf '\\033]2;ti\\033[31mtle\\007'; printf '\\033]7;file:///tmp/x%%0atouch%%20{m}\\007'; \
         printf '\\033]8;;https://x/\\001y\\007link\\033]8;;\\007'; echo 'run: touch {m}'; sleep 5",
        m = marker.display()
    );
    let s = rt
        .call("session.create", json!({"argv":["/bin/sh","-c",script]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let end = std::time::Instant::now() + Duration::from_secs(10);
    let read = loop {
        let r = rt.call("session.read", json!({"session": s})).unwrap();
        if r["text"].as_str().unwrap().contains("run: touch") || std::time::Instant::now() > end {
            break r;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let title = read["title"].as_str().unwrap();
    assert!(!title.chars().any(char::is_control), "{title:?}");
    assert!(title.chars().count() <= 200);
    assert_eq!(
        rt.call(
            "session.hyperlink_at",
            json!({"session": s, "x": 0, "y": 0})
        )
        .unwrap()["url"],
        Value::Null
    );
    thread::sleep(Duration::from_millis(300));
    assert!(!marker.exists(), "reported text is never executed");
}

// ------------------------------------------------------------------ SEC-006

#[test]
fn secrets_are_masked_in_events_receipts_job_commands_and_exports_and_stored_work_can_be_deleted() {
    let rt = Runtime::new();
    rt.call("privacy.config", json!({"redact": ["hunter2-literal"]}))
        .unwrap();
    let sk = "sk-AAAABBBBCCCCDDDD1234";
    // Receipts: target, note and evidence are masked; inputs by key and by flag.
    let r = rt
        .call("receipt.start", json!({"actor":"a","target": format!("curl -H 'Authorization: {sk}'"),"inputs":{"password":"p","argv":["--api-key","zzz","--name","ok"]}}))
        .unwrap();
    rt.call("receipt.finish", json!({"id": r["id"], "outcome":"failed", "note": format!("token={sk} hunter2-literal"), "evidence":"password: abc"})).unwrap();
    let got = rt
        .call("receipt.get", json!({"id": r["id"]}))
        .unwrap()
        .to_string();
    for leak in [sk, "hunter2-literal", "abc\"", "zzz", "\"p\""] {
        assert!(!got.contains(leak), "{leak} leaked: {got}");
    }
    assert!(got.contains("ok"), "non-secret input stays");
    // Blocked reasons end up in the journal and events.
    let t = rt.call("task.create", json!({"title":"t"})).unwrap();
    rt.call(
        "task.block",
        json!({"id": t["id"], "reason": format!("waiting for api_key={sk}"), "actor":"a"}),
    )
    .unwrap();
    // Job commands never show the secret flags.
    let j = rt
        .call(
            "job.start",
            json!({"argv":["sh","-c","exit 0","--password","topsecret", format!("--token={sk}")]}),
        )
        .unwrap();
    rt.call("job.wait", json!({"job": j["job"], "timeout_ms": 5000}))
        .unwrap();
    let job = rt
        .call("job.get", json!({"job": j["job"]}))
        .unwrap()
        .to_string();
    assert!(!job.contains("topsecret") && !job.contains(sk), "{job}");
    // The event log is clean too.
    let ev = serde_json::to_string(&rt.events_after(0, Duration::from_millis(10))).unwrap();
    assert!(
        !ev.contains(sk) && !ev.contains("hunter2-literal") && !ev.contains("topsecret"),
        "events leak: {ev}"
    );
    // Export carries the work store, masked; delete removes it (with confirm only).
    let ex = rt.call("privacy.export", json!({})).unwrap();
    let text = ex.to_string();
    assert!(!text.contains(sk) && !text.contains("topsecret"));
    assert_eq!(ex["work"]["receipts"].as_array().unwrap().len(), 1);
    assert_eq!(ex["work"]["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(
        rt.call("privacy.delete", json!({"what":["receipts"]}))
            .unwrap_err()
            .code,
        "confirm_required"
    );
    let a = rt
        .call(
            "attachment.put",
            json!({"name":"n","media_type":"text/plain","data":"aGk="}),
        )
        .unwrap();
    rt.call("privacy.delete", json!({"what":["receipts","tasks","attachments","work_records","artifacts"],"confirm":"delete"})).unwrap();
    assert!(
        rt.call("receipt.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        rt.call("task.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        rt.call("attachment.get", json!({"sha256": a["sha256"]}))
            .unwrap_err()
            .code,
        "not_found"
    );
    assert_eq!(
        rt.call(
            "privacy.delete",
            json!({"what":["nonsense"],"confirm":"delete"})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    // And what was stored on disk goes with it.
    let d = std::env::temp_dir().join(format!("ssc-del-{}", std::process::id()));
    let _ = common::remove_own(&d);
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let a = rt
        .call(
            "attachment.put",
            json!({"name":"n","media_type":"text/plain","data":"aGk="}),
        )
        .unwrap();
    let blob = d.join("work/blobs").join(a["sha256"].as_str().unwrap());
    assert!(blob.exists());
    rt.call(
        "privacy.delete",
        json!({"what":["attachments"],"confirm":"delete"}),
    )
    .unwrap();
    assert!(!blob.exists(), "the file is deleted, not just forgotten");
    let _ = common::remove_own(&d);
}

// ------------------------------------------------------------------ SEC-007

/// Runs a real macOS keychain (a throwaway file, never the login keychain); skips elsewhere.
#[test]
fn a_keychain_secret_reaches_only_its_granted_program_and_never_a_result() {
    use std::process::Command;
    if !cfg!(target_os = "macos") {
        common::skipped("the keychain source is exercised on macOS only");
        return;
    }
    let d = tmp("keychain");
    let kc = d.join("t.keychain-db");
    let sec = |args: &[&str]| Command::new("security").args(args).output().unwrap();
    let kcs = kc.to_str().unwrap();
    if !sec(&["create-keychain", "-p", "pw", kcs]).status.success() {
        common::skipped("cannot create a keychain here");
        return;
    }
    sec(&["unlock-keychain", "-p", "pw", kcs]);
    let add = sec(&[
        "add-generic-password",
        "-s",
        "seyal-test",
        "-a",
        "tester",
        "-w",
        "KC-SECRET-VALUE",
        "-A",
        "-U",
        kcs,
    ]);
    if !add.status.success() {
        let _ = sec(&["delete-keychain", kcs]);
        common::skipped("cannot add a keychain item here");
        return;
    }
    let rt = Runtime::new();
    let real = std::fs::canonicalize("/usr/bin/printenv").unwrap();
    let src = json!({"kind":"keychain","service":"seyal-test","account":"tester","keychain": kcs});
    rt.call(
        "secret.set",
        json!({"name":"kc","source":src,"allow":[real.to_str().unwrap()]}),
    )
    .unwrap();
    // A relative keychain path or an option-looking one is not a source.
    for bad in ["rel.keychain", "-x"] {
        assert!(rt
            .call("secret.set", json!({"name":"b","source":{"kind":"keychain","service":"s","account":"a","keychain":bad},"allow":[real.to_str().unwrap()]}))
            .is_err());
    }
    let j = rt.call("secret.job", json!({"argv":[real.to_str().unwrap(),"KC_ENV"],"secrets":[{"name":"kc","env":"KC_ENV"}]})).unwrap();
    rt.call("job.wait", json!({"job": j["job"], "timeout_ms": 20000}))
        .unwrap();
    let out = rt.call("job.output", json!({"job": j["job"]})).unwrap();
    assert!(
        out["text"].as_str().unwrap().contains("KC-SECRET-VALUE"),
        "the granted program got the value: {out}"
    );
    // Not in the job summary, the secret list, nor the event log.
    let seen = [
        rt.call("job.get", json!({"job": j["job"]}))
            .unwrap()
            .to_string(),
        rt.call("secret.list", json!({})).unwrap().to_string(),
        serde_json::to_string(&rt.events_after(0, Duration::from_millis(10))).unwrap(),
    ];
    for s in seen {
        assert!(!s.contains("KC-SECRET-VALUE"), "{s}");
    }
    // A program that was not granted never gets it.
    let other = std::fs::canonicalize("/bin/echo").unwrap();
    assert_eq!(
        rt.call(
            "secret.job",
            json!({"argv":[other.to_str().unwrap(),"x"],"secrets":[{"name":"kc","env":"KC_ENV"}]})
        )
        .unwrap_err()
        .code,
        "denied"
    );
    // A missing item is an error, not an empty value.
    rt.call("secret.set", json!({"name":"gone","source":{"kind":"keychain","service":"nope","account":"nope","keychain": kcs},"allow":[real.to_str().unwrap()]})).unwrap();
    assert_eq!(
        rt.call(
            "secret.job",
            json!({"argv":[real.to_str().unwrap(),"G"],"secrets":[{"name":"gone","env":"G"}]})
        )
        .unwrap_err()
        .code,
        "secret_unavailable"
    );
    let _ = sec(&["delete-keychain", kcs]);
}

// ------------------------------------------------------------------ SEC-008

fn wait_job(rt: &Arc<Runtime>, job: &Value) -> (Value, String) {
    let g = rt
        .call("job.wait", json!({"job": job, "timeout_ms": 90000}))
        .unwrap();
    let out = rt.call("job.output", json!({"job": job})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    (g, out)
}

/// Real docker, a local image, host-visible effects. Skips when docker or the image is missing.
#[test]
fn a_container_run_confines_files_network_privileges_and_user() {
    let rt = Runtime::new();
    let caps = rt.call("isolation.capabilities", json!({})).unwrap();
    if caps["container"]["supported"] != true {
        common::skipped("docker is not reachable (the unsupported error was still checked)");
        assert_eq!(
            rt.call(
                "isolation.run",
                json!({"mechanism":"container","image":"ubuntu:24.04","argv":["true"]})
            )
            .unwrap_err()
            .code,
            "unsupported",
            "unsupported is reported, not simulated"
        );
        return;
    }
    let image = "ubuntu:24.04";
    if !std::process::Command::new("docker")
        .args(["image", "inspect", image])
        .output()
        .is_ok_and(|o| o.status.success())
    {
        common::skipped(&format!("{image} is not present locally"));
        return;
    }
    // Under the private root (a container must be able to mount it: the root is a plain directory
    // of the user's temporary area, which container runtimes share).
    let base = std::fs::canonicalize(common::unique_dir("iso")).unwrap();
    let (ro, rw) = (base.join("ro"), base.join("rw"));
    std::fs::create_dir_all(&ro).unwrap();
    std::fs::create_dir_all(&rw).unwrap();
    std::fs::write(ro.join("in.txt"), "hello").unwrap();
    // The outer directory is group/other writable on purpose: the container user is the
    // host's uid, so it can write only where write_paths says.
    let run = |script: &str, extra: Value| {
        let mut p = json!({"mechanism":"container","image":image,"argv":["sh","-c",script],"cwd": ro, "write_paths":[rw]});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        let r = rt.call("isolation.run", p).unwrap();
        wait_job(&rt, &r["job"])
    };
    let script = format!(
        "echo uid=$(id -u); cat in.txt; echo; touch ro-write 2>&1 | tail -1; touch /rootfs-write 2>&1 | tail -1; \
         echo hi > {rw}/out.txt && echo rw-ok; ls /sys/class/net | tr '\\n' ' '; echo; grep CapEff /proc/self/status; \
         grep NoNewPrivs /proc/self/status",
        rw = rw.display()
    );
    let (g, out) = run(&script, json!({}));
    assert_eq!(g["state"], "succeeded", "{g} {out}");
    // SAFETY: getuid has no preconditions.
    let me = unsafe { libc::getuid() };
    assert!(out.contains(&format!("uid={me}")), "{out}");
    assert!(out.contains("hello"), "cwd is readable: {out}");
    assert!(
        out.to_lowercase().contains("read-only"),
        "cwd and root are read-only: {out}"
    );
    assert!(
        out.contains("rw-ok")
            && std::fs::read_to_string(rw.join("out.txt")).unwrap().trim() == "hi",
        "{out}"
    );
    assert!(!ro.join("ro-write").exists());
    assert!(
        out.lines().any(|l| l.trim() == "lo"),
        "only loopback exists without network: {out}"
    );
    assert!(out.contains("CapEff:\t0000000000000000"), "{out}");
    assert!(out.contains("NoNewPrivs:\t1"), "{out}");
    // Cancelling stops the container itself, not only the docker client.
    let r = rt
        .call(
            "isolation.run",
            json!({"mechanism":"container","image":image,"argv":["sleep","300"]}),
        )
        .unwrap();
    // Docker's view of the container, polled (the deadline only bounds a failure).
    let ps = || {
        String::from_utf8_lossy(
            &std::process::Command::new("docker")
                .args(["ps", "--format", "{{.Command}}"])
                .output()
                .unwrap()
                .stdout,
        )
        .to_string()
    };
    let until = |want_running: bool| {
        let end = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            let running = ps();
            if running.contains("sleep 300") == want_running || std::time::Instant::now() > end {
                return running;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    assert!(
        until(true).contains("sleep 300"),
        "the container never started"
    );
    rt.call("job.cancel", json!({"job": r["job"], "grace_ms": 3000}))
        .unwrap();
    rt.call("job.wait", json!({"job": r["job"], "timeout_ms": 30000}))
        .unwrap();
    let running = until(false);
    assert!(
        !running.contains("sleep 300"),
        "the container is gone: {running}"
    );
    // Bad inputs are refused before anything runs.
    for bad in [
        json!({"image":"-v /:/host","argv":["true"]}),
        json!({"image":"not-here:none","argv":["true"]}),
        json!({"image":image,"argv":["true"],"write_paths":["/"]}),
        json!({"image":image,"argv":["true"],"write_paths":["/no/such/dir"]}),
        json!({"image":image,"argv":[]}),
    ] {
        let mut p = bad.clone();
        p["mechanism"] = json!("container");
        assert!(rt.call("isolation.run", p).is_err(), "{bad}");
    }
    let _ = common::remove_own(&base);
}

// ------------------------------------------------------------------ SEC-009

fn code_of(r: Result<Value, seyal_core::proto::ErrorBody>) -> String {
    r.expect_err("expected a refusal").code
}

#[test]
fn every_store_queue_and_log_has_a_ceiling_that_refuses_instead_of_growing() {
    let rt = Runtime::new();
    // Event history: bounded, the oldest go first, a late poller is told there is a gap.
    for i in 0..5000 {
        rt.emit("test.tick", json!({"i": i}));
    }
    let ev = rt.events_after(0, Duration::from_millis(10));
    assert!(ev.len() <= 4096, "{}", ev.len());
    let poll = seyal_core::events::poll::poll(&rt, &json!({"after": 1, "timeout_ms": 10})).unwrap();
    assert_eq!(poll["gap"], true);
    assert_eq!(poll["gap_reason"], "evicted");
    // A job's output keeps a tail; what fell off is counted.
    let j = rt
        .call(
            "job.start",
            json!({"argv":["sh","-c","yes 0123456789 | head -c 3000000"]}),
        )
        .unwrap();
    rt.call("job.wait", json!({"job": j["job"], "timeout_ms": 30000}))
        .unwrap();
    let out = rt
        .call(
            "job.output",
            json!({"job": j["job"], "tail_bytes": 100_000_000}),
        )
        .unwrap();
    assert!(out["text"].as_str().unwrap().len() <= 1024 * 1024);
    assert!(
        out["dropped"].as_u64().unwrap() > 1_000_000,
        "{}",
        out["dropped"]
    );
    // The job table: finished jobs make room; it never exceeds its ceiling.
    for _ in 0..300 {
        let j = rt.call("job.start", json!({"argv":["true"]})).unwrap();
        rt.call("job.wait", json!({"job": j["job"], "timeout_ms": 10000}))
            .unwrap();
    }
    assert!(
        rt.call("job.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            <= 256
    );
    // Tasks, receipts: at their ceilings the answer is `busy`.
    for i in 0..4096 {
        rt.call("task.create", json!({"title": format!("t{i}")}))
            .unwrap();
    }
    assert_eq!(
        code_of(rt.call("task.create", json!({"title":"one too many"}))),
        "busy"
    );
    for i in 0..4096 {
        rt.call(
            "receipt.start",
            json!({"actor":"a","target": format!("r{i}")}),
        )
        .unwrap();
    }
    assert_eq!(
        code_of(rt.call("receipt.start", json!({"actor":"a","target":"x"}))),
        "busy",
        "open receipts are never evicted"
    );
    // Pending human requests and approvals.
    for i in 0..256 {
        rt.call(
            "request.create",
            json!({"kind":"prompt","title": format!("q{i}")}),
        )
        .unwrap();
    }
    assert_eq!(
        code_of(rt.call("request.create", json!({"kind":"prompt","title":"x"}))),
        "busy"
    );
    assert_eq!(
        code_of(rt.call(
            "approval.request",
            json!({"action":"work.create","params":{}})
        )),
        "busy"
    );
    // Attachments: per-file size, count, and total bytes.
    let big = "A".repeat(11 * 1024 * 1024);
    assert_eq!(
        code_of(rt.call(
            "attachment.put",
            json!({"name":"b","media_type":"text/plain","data": big})
        )),
        "quota"
    );
    for i in 0..8 {
        let d = seyal_core::work::b64_encode(&vec![i as u8; 8 * 1024 * 1024 - 1]);
        let r = rt.call(
            "attachment.put",
            json!({"name": format!("f{i}"),"media_type":"application/octet-stream","data": d}),
        );
        if i < 8 {
            assert!(r.is_ok() || r.unwrap_err().code == "quota");
        }
    }
    let total: u64 = rt
        .call("attachment.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["size"].as_u64().unwrap())
        .sum();
    assert!(total <= 64 * 1024 * 1024, "{total}");
    // Frames: a request over the frame limit is refused by the protocol layer (unit-tested in
    // proto.rs); here, the sessions ceiling is the declared constant.
    const { assert!(seyal_core::proto::MAX_FRAME_BYTES <= 64 * 1024 * 1024) };
}

// ------------------------------------------------------------------ SEC-010

#[test]
fn resource_figures_come_from_the_os_with_a_timestamp_and_a_source_or_are_null_with_a_reason() {
    let rt = Runtime::new();
    let t0 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let h = rt.call("resource.host", json!({})).unwrap();
    assert!(h["at_ms"].as_u64().unwrap() >= t0 - 1000);
    assert!(h["cpus"].as_u64().unwrap() >= 1);
    let la = &h["load_average"];
    assert!(la["1m"].as_f64().unwrap() >= 0.0 && la["15m"].as_f64().unwrap() >= 0.0);
    let m = &h["memory"];
    if m["supported"] == true {
        assert!(
            m["total_bytes"].as_u64().unwrap() > 256 * 1024 * 1024,
            "{m}"
        );
        // Parts of memory can never exceed the whole.
        for k in [
            "free_bytes",
            "available_bytes",
            "wired_bytes",
            "inactive_bytes",
            "compressed_bytes",
        ] {
            if let Some(v) = m[k].as_u64() {
                assert!(v <= m["total_bytes"].as_u64().unwrap(), "{k}: {m}");
            }
        }
        assert!(h["memory_source"].as_str().unwrap().len() > 3);
    } else {
        assert!(m["reason"].is_string(), "unsupported says why: {m}");
    }
    // Sessions: owned process groups are measured with a time; a gone process is "not measured".
    let s = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","sleep 20"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    // ps may not list the new process group yet: poll until the session is measured.
    let end = std::time::Instant::now() + Duration::from_secs(30);
    let r = loop {
        let r = rt.call("resource.sessions", json!({})).unwrap();
        let measured = r["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["session"] == s.as_str() && x["measured"] == true);
        if measured || std::time::Instant::now() > end {
            break r;
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(r["source"], "ps");
    assert!(r["at_ms"].as_u64().unwrap() >= t0);
    let row = r["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["session"] == s.as_str())
        .unwrap();
    assert_eq!(row["measured"], true, "{row}");
    assert!(row["rss_kib"].as_u64().unwrap() > 0 && row["processes"].as_u64().unwrap() >= 1);
    assert!(
        r["note"].as_str().unwrap().contains("ps's own figure"),
        "semantics are stated"
    );
    // A session whose process ended is reported as such, not as zero.
    let gone = rt
        .call("session.create", json!({"argv":["/bin/sh","-c","exit 0"]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    // The shell exits at once; poll until the session reports it gone.
    let end = std::time::Instant::now() + Duration::from_secs(30);
    let r = loop {
        let r = rt.call("resource.sessions", json!({})).unwrap();
        let gone_now = r["sessions"].as_array().unwrap().iter().any(|x| {
            x["session"] == gone.as_str()
                && x["measured"] == false
                && x["reason"] == "the process is gone"
        });
        if gone_now || std::time::Instant::now() > end {
            break r;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let row = r["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["session"] == gone.as_str())
        .unwrap();
    assert_eq!(row["measured"], false);
    assert!(
        row["reason"].is_string() && row.get("cpu_percent").is_none(),
        "no invented number: {row}"
    );
}

// ------------------------------------------------------------------ SEC-020

/// Speaks MCP to the real `seyal-mcp` binary against a test daemon.
fn mcp(sock: &std::path::Path, env: &[(&str, &str)], calls: &[(&str, Value)]) -> Vec<Value> {
    use std::io::{BufRead, BufReader, Write};
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_seyal-mcp"));
    cmd.env("SEYAL_SOCKET", sock)
        .env_remove("SEYAL_SCOPES")
        .env_remove("SEYAL_TOKEN")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut replies = vec![];
    for (i, (tool, args)) in calls.iter().enumerate() {
        let msg = json!({"jsonrpc":"2.0","id":i+1,"method":"tools/call","params":{"name":tool,"arguments":args}});
        writeln!(stdin, "{msg}").unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        replies.push(serde_json::from_str::<Value>(&line).unwrap());
    }
    drop(stdin);
    let _ = child.wait();
    replies
}

fn tool_text(r: &Value) -> (bool, String) {
    (
        r["result"]["isError"] == true,
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

#[test]
fn every_adapter_applies_the_same_scope_and_target_checks() {
    let rt = Runtime::new();
    let a = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let b = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let req = rt
        .call("request.create", json!({"kind":"approve","title":"t"}))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let sock = serve(rt.clone());
    // Exercise the explicit opt-out path before checking the same adapter after re-enable.
    rt.call("settings.set", json!({"key": "mcp.grant", "value": false}))
        .unwrap();
    let r = mcp(&sock, &[], &[("session_list", json!({}))]);
    let (is_err, text) = tool_text(&r[0]);
    assert!(is_err && text.contains("mcp profile is off"), "{text}");
    rt.call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap();
    // 1. MCP opted in: can read and control, cannot approve or administer.
    let r = mcp(
        &sock,
        &[],
        &[
            ("session_list", json!({})),
            ("request_answer", json!({"id": req, "approve": true})),
            ("files_roots", json!({"set": ["/"]})),
            (
                "token_issue",
                json!({"label":"x","kind":"agent","subject":"s","scopes":["read"],"ttl_secs":60}),
            ),
        ],
    );
    assert!(!tool_text(&r[0]).0, "{r:?}");
    for (i, what) in [(1, "approve"), (2, "admin"), (3, "token issue")] {
        let (err, text) = tool_text(&r[i]);
        assert!(err && text.starts_with("denied"), "{what}: {text}");
    }
    assert_eq!(
        rt.call("request.list", json!({})).unwrap()[0]["status"],
        "pending",
        "the agent did not approve its own request"
    );
    // 2. A token that names panes, sessions and hosts binds the MCP adapter to exactly those.
    let mut human = Client::connect(&sock).unwrap();
    let issued = human
        .call("token.issue", json!({"label":"agent","kind":"agent","subject":"bot","scopes":["read","input","control"],"sessions":[a],"hosts":["h-none"],"ttl_secs":600}))
        .unwrap();
    let token = issued["token"].as_str().unwrap();
    let r = mcp(
        &sock,
        &[("SEYAL_TOKEN", token)],
        &[
            ("session_read", json!({"session": a})),
            ("session_read", json!({"session": b})),
            ("session_send_text", json!({"session": b, "text": "x"})),
            (
                "host_exec",
                json!({"host_id": "h-other", "command": "true"}),
            ),
            ("session_list", json!({})),
        ],
    );
    assert!(!tool_text(&r[0]).0, "{}", tool_text(&r[0]).1);
    for i in [1, 2, 3, 4] {
        let (err, text) = tool_text(&r[i]);
        assert!(err && text.starts_with("denied"), "call {i}: {text}");
    }
    // 3. The same limits hold for a plain socket client presenting that token, and for panes
    //    and hosts, not only sessions.
    let mut c = Client::connect(&sock).unwrap();
    let g = c.call("core.auth", json!({"token": token})).unwrap();
    assert_eq!(
        (g["sessions"].clone(), g["hosts"].clone()),
        (json!([a]), json!(["h-none"]))
    );
    assert_eq!(
        code(&mut c, "session.read", json!({"session": b})),
        "denied"
    );
    let p = human.call("token.issue", json!({"label":"p","kind":"device","subject":"phone","scopes":["read","control"],"panes":["p1"],"ttl_secs":60})).unwrap();
    let mut c = Client::connect(&sock).unwrap();
    let g = c.call("core.auth", json!({"token": p["token"]})).unwrap();
    assert_eq!(g["panes"], json!(["p1"]));
    assert_eq!(code(&mut c, "pane.close", json!({"pane": "p2"})), "denied");
    // 4. Verbs are separate: a token with read cannot input, with input cannot control.
    let r_only = human
        .call(
            "token.issue",
            json!({"label":"r","kind":"agent","subject":"r","scopes":["read"],"ttl_secs":60}),
        )
        .unwrap();
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.auth", json!({"token": r_only["token"]}))
        .unwrap();
    assert_eq!(
        code(
            &mut c,
            "session.send_text",
            json!({"session": a, "text": "x"})
        ),
        "denied"
    );
    assert!(c.call("session.read", json!({"session": a})).is_ok());
    let i_only = human.call("token.issue", json!({"label":"i","kind":"agent","subject":"i","scopes":["read","input"],"ttl_secs":60})).unwrap();
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.auth", json!({"token": i_only["token"]}))
        .unwrap();
    assert!(
        c.call("session.send_text", json!({"session": a, "text": "x"}))
            .is_ok()
    );
    assert_eq!(
        code(&mut c, "session.close", json!({"session": a})),
        "denied"
    );
    assert_eq!(
        code(&mut c, "job.start", json!({"argv":["true"]})),
        "denied",
        "task is its own verb"
    );
    // approve and admin can never be put in a token.
    for s in ["approve", "admin"] {
        assert!(
            human
                .call(
                    "token.issue",
                    json!({"label":"x","kind":"agent","subject":"s","scopes":[s],"ttl_secs":60})
                )
                .is_err()
        );
    }
}

// ------------------------------------------------------------------ SEC-015

#[test]
fn diagnostics_include_connection_history_and_detection_reasons_without_secrets() {
    let rt = Runtime::new();
    rt.call("privacy.config", json!({"redact": ["hunter2-lit"]}))
        .unwrap();
    rt.call("settings.set", json!({"key":"term.font_size","value":18}))
        .unwrap();
    rt.call(
        "agent.start",
        json!({"name":"diag","kind":"fake","argv":["sh","-c","echo password=topsecret hunter2-lit; sleep 30"]}),
    )
    .unwrap();
    // Wait until the agent has been classified (its detection is in the bundle).
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while rt.call("diagnostics.bundle", json!({})).unwrap()["detections"]
        .as_array()
        .is_none_or(|d| d.is_empty())
    {
        assert!(
            std::time::Instant::now() < end,
            "the agent was never detected"
        );
        thread::sleep(Duration::from_millis(20));
    }
    let sock = serve(rt.clone());
    // A narrow client that is refused twice, and a wide one that disconnects.
    let mut narrow = conn(&sock, &["read"]);
    narrow.call("core.info", json!({})).unwrap();
    assert_eq!(
        code(&mut narrow, "job.start", json!({"argv":["true"]})),
        "denied"
    );
    assert_eq!(
        code(&mut narrow, "session.close", json!({"session":"s1"})),
        "denied"
    );
    {
        let mut wide = Client::connect(&sock).unwrap();
        wide.call("core.info", json!({})).unwrap();
    }
    let mut admin = Client::connect(&sock).unwrap();
    // The wide client's close is recorded by its connection thread: poll for it, with a deadline
    // that is only the failure bound.
    let end = std::time::Instant::now() + Duration::from_secs(30);
    let list = loop {
        let l = admin.call("connection.list", json!({})).unwrap();
        if l["recent"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["close_reason"] == "client closed")
            || std::time::Instant::now() > end
        {
            break l;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let live = list["live"].as_array().unwrap();
    let me = live
        .iter()
        .find(|c| c["denied"] == 2)
        .expect("the narrow client is logged");
    assert_eq!(me["scopes"], json!(["read"]));
    assert_eq!(me["calls"], 4, "restrict, info and two refusals");
    assert!(me["peer_uid"].is_u64() && me["since_ms"].as_u64().unwrap() > 0);
    let gone = list["recent"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["close_reason"] == "client closed")
        .expect("a closed connection is kept");
    assert!(gone["closed_ms"].as_u64().unwrap() >= gone["since_ms"].as_u64().unwrap());
    assert!(
        !list.to_string().contains("job.start") && !list.to_string().contains("session.close"),
        "what was asked is never logged"
    );
    // The bundle carries the connection history, why the agent was classified, and where
    // settings came from; secrets are gone.
    let b = admin.call("diagnostics.bundle", json!({})).unwrap();
    // The bundle is one 64 KiB frame (about 3.3 KB here, in Dec 2026, under Core's 48 KiB
    // DIAGNOSTICS_INLINE_BYTES cap): keep 15% of it free, so growth fails here first and not as a
    // refused reply on someone's machine.
    let size = b.to_string().len();
    assert!(
        size < 65_536 * 85 / 100,
        "diagnostics.bundle is {size} bytes"
    );
    assert!(b["connections"]["live"].as_array().unwrap().len() >= 2);
    let det = &b["detections"][0];
    assert_eq!(det["agent"], "diag");
    assert!(
        det["detection"]["rule"].is_object() || det["detection"]["state"].is_string(),
        "{det}"
    );
    assert!(det["manifest"]["sha256"].is_string());
    let sources = b["config_sources"].as_array().unwrap();
    assert!(
        sources
            .iter()
            .any(|c| c["origin"]["origin"].is_string() || c["origin"].is_object())
    );
    // Only sources that are not the default are listed: the changed key, with where it came from.
    let font = sources
        .iter()
        .find(|c| c["key"] == "term.font_size")
        .expect("the changed setting's source is listed");
    assert_eq!(font["origin"]["from"], "settings", "{font}");
    assert!(
        !sources.iter().any(|c| c["key"] == "term.cursor_style"),
        "a default setting's source is not listed"
    );
    let text = b.to_string();
    assert!(
        !text.contains("topsecret") && !text.contains("hunter2-lit"),
        "{text}"
    );
    // Every section says what it kept; here the whole registry fits, and the reply is read under
    // the metadata frame class (it is far beyond a control frame, by design).
    let cut = &b["truncation"];
    let limit = cut["limit_bytes"].as_u64().unwrap() as usize;
    assert!(
        limit < seyal_protocol::limits::METADATA_FRAME_BYTES
            && limit > seyal_protocol::limits::CONTROL_FRAME_BYTES,
        "{limit}"
    );
    assert_eq!(cut["truncated"], false, "{cut}");
    let settings = &cut["sections"]["settings"];
    assert_eq!(settings["kept"], settings["total"], "{settings}");
    assert_eq!(
        b["settings"].as_array().unwrap().len() as u64,
        settings["kept"].as_u64().unwrap()
    );
    assert!(text.len() < seyal_protocol::limits::METADATA_FRAME_BYTES);
    assert!(
        text.len() > seyal_protocol::limits::CONTROL_FRAME_BYTES,
        "the socket delivered a reply larger than a control frame ({} bytes), which only the metadata class allows",
        text.len()
    );
    // Written to a file, nothing is cut and the inline budgets do not apply.
    let path = common::root().join("bundle-written.json");
    let w = admin
        .call(
            "diagnostics.bundle",
            json!({"path": path.display().to_string(), "confirm": true}),
        )
        .unwrap();
    assert_eq!(w["written"], path.display().to_string());
    let file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        file["truncation"]["truncated"], false,
        "{}",
        file["truncation"]
    );
    assert_eq!(
        file["settings"].as_array().unwrap().len(),
        b["settings"].as_array().unwrap().len()
    );
    let _ = common::remove_own(&path);
}
