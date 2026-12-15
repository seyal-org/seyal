mod common;

use std::{path::PathBuf, sync::Arc, thread, time::Duration};

use serde_json::json;
use seyal_core::{client::Client, runtime::Runtime, server};

fn start() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sy{}", std::process::id()));
    let sock = dir.join(format!("{:x}.sock", common::unique_id()));
    let rt: Arc<Runtime> = Runtime::new();
    let s = sock.clone();
    thread::spawn(move || server::serve(rt, &s).unwrap());
    common::wait_ready(&sock);
    sock
}

#[test]
fn actions_are_self_describing() {
    let mut c = Client::connect(&start()).unwrap();
    let a = c.call("actions.list", json!({})).unwrap();
    assert!(
        a.as_array()
            .unwrap()
            .iter()
            .any(|x| x["name"] == "session.create")
    );
    assert_eq!(c.call("core.info", json!({})).unwrap()["protocol"], 1);
    let e = c.call("nope", json!({})).unwrap_err().to_string();
    assert!(e.contains("unknown_method"), "{e}");
}

#[test]
fn session_survives_client_disconnect_and_reconnect() {
    let sock = start();
    let id = {
        let mut c = Client::connect(&sock).unwrap();
        let id = c
            .call(
                "session.create",
                json!({"argv":["/bin/sh"],"cols":60,"rows":10}),
            )
            .unwrap()["session"]
            .as_str()
            .unwrap()
            .to_string();
        c.call(
            "session.send_text",
            json!({"session":id,"text":"echo seyal-$((6*7))\n"}),
        )
        .unwrap();
        let w = c
            .call(
                "session.wait",
                json!({"session":id,"contains":"seyal-42","timeout_ms":10000}),
            )
            .unwrap();
        assert_eq!(w["matched"], true, "{w}");
        id
    }; // client dropped: detached
    let mut c2 = Client::connect(&sock).unwrap();
    let list = c2.call("session.list", json!({})).unwrap();
    assert_eq!(list[0]["session"], id.as_str());
    let r = c2.call("session.read", json!({"session":id})).unwrap();
    assert!(r["text"].as_str().unwrap().contains("seyal-42"));
    // keys go through the engine
    c2.call(
        "session.send_text",
        json!({"session":id,"text":"sleep 30\n"}),
    )
    .unwrap();
    // Under load the shell may not have started `sleep` yet: interrupt until the echo appears.
    let mut w = json!({});
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(300));
        c2.call(
            "session.send_key",
            json!({"session":id,"key":"c","ctrl":true}),
        )
        .unwrap();
        w = c2
            .call(
                "session.wait",
                json!({"session":id,"contains":"^C","timeout_ms":1000}),
            )
            .unwrap();
        if w["matched"] == true {
            break;
        }
    }
    assert_eq!(w["matched"], true, "{w}");
    let ev = c2.poll_events(0, 0).unwrap();
    assert_eq!(ev["events"][0]["kind"], "session.created");
    c2.call("session.close", json!({"session":id})).unwrap();
    assert!(
        c2.call("session.read", json!({"session":id}))
            .unwrap_err()
            .to_string()
            .contains("not_found")
    );
}

#[test]
fn wait_times_out_without_match() {
    let mut c = Client::connect(&start()).unwrap();
    let id = c
        .call("session.create", json!({"argv":["/bin/sh","-c","sleep 5"]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let w = c
        .call(
            "session.wait",
            json!({"session":id,"contains":"never","timeout_ms":300}),
        )
        .unwrap();
    assert_eq!(w["timed_out"], true);
    c.call("session.close", json!({"session":id})).unwrap();
}

#[test]
fn layout_actions_persist_and_restore_structure_only() {
    let dir = std::env::temp_dir().join(format!("syl{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("layout.json");
    let _ = std::fs::remove_file(&state);
    let sock = dir.join("a.sock");
    let rt = Runtime::with_state(Some(state.clone()));
    let s = sock.clone();
    thread::spawn(move || server::serve(rt, &s).unwrap());
    common::wait_ready(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let ws = c.call("workspace.create", json!({"name":"main"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let tab = c
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 20"]}),
        )
        .unwrap();
    let p1 = tab["pane"].as_str().unwrap();
    let p2 = c
        .call(
            "pane.split",
            json!({"pane":p1,"dir":"right","ratio":0.4,"argv":["/bin/sh","-c","sleep 20"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_string();
    let l = c.call("layout.get", json!({})).unwrap();
    assert_eq!(
        l["rects"][tab["tab"].as_str().unwrap()]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        c.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        c.call("pane.close", json!({"pane":p2}))
            .unwrap_err()
            .to_string()
            .contains("confirmation_required")
    );
    c.call("pane.terminate", json!({"pane":p2,"confirm":true}))
        .unwrap();
    assert_eq!(
        c.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1,
        "closing a pane ends its session"
    );
    // A new runtime (daemon restart) restores layout but starts no processes.
    let rt2 = Runtime::with_state(Some(state));
    let l2 = rt2.call("layout.get", json!({})).unwrap();
    assert_eq!(l2["model"]["workspaces"][0]["name"], "main");
    assert_eq!(
        rt2.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn agent_lifecycle_prompt_protection_and_group_wait() {
    let mut c = Client::connect(&start()).unwrap();
    // A stand-in agent: echoes each prompt line, shows a working marker for a moment, then a prompt.
    let script = r#"while IFS= read -r l; do printf 'working (esc to interrupt)\n'; sleep 0.3; printf '\033[2J\033[Hgot:%s\n> \n' "$l"; done"#;
    for n in ["alpha", "beta"] {
        let r = c
            .call(
                "agent.start",
                json!({"name":n,"kind":"custom","argv":["/bin/sh","-c",script],"role":"worker"}),
            )
            .unwrap();
        assert_eq!(r["agent"], n);
    }
    assert!(
        c.call(
            "agent.start",
            json!({"name":"alpha","kind":"custom","argv":["/bin/sh"]})
        )
        .unwrap_err()
        .to_string()
        .contains("conflict")
    );
    assert!(
        c.call(
            "agent.start",
            json!({"name":"Bad","kind":"custom","argv":["/bin/sh"]})
        )
        .unwrap_err()
        .to_string()
        .contains("invalid_params")
    );
    let child = c.call("agent.start", json!({"name":"kid","kind":"custom","argv":["/bin/sh","-c","sleep 20"],"parent":"alpha"})).unwrap();
    assert_eq!(child["parent"], "alpha");

    // prompt with wait: returns once the agent settles, with observed state
    let r = c
        .call(
            "agent.prompt",
            json!({"agent":"alpha","text":"hello","wait":true,"timeout_ms":15000}),
        )
        .unwrap();
    assert!(r["text"].as_str().unwrap().contains("got:hello"), "{r}");
    assert_eq!(r["source"], "observed");

    // a human typing blocks automation unless forced
    let sid = c.call("agent.get", json!({"agent":"beta"})).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    c.call("session.send_key", json!({"session":sid,"key":"x"}))
        .unwrap();
    let e = c
        .call("agent.prompt", json!({"agent":"beta","text":"nope"}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("human_active"), "{e}");

    // reports are claims; stale seq is ignored
    assert_eq!(
        c.call(
            "agent.report",
            json!({"agent":"beta","state":"working","seq":5})
        )
        .unwrap()["applied"],
        true
    );
    assert_eq!(
        c.call(
            "agent.report",
            json!({"agent":"beta","state":"idle","seq":4})
        )
        .unwrap()["applied"],
        false
    );
    let b = c.call("agent.get", json!({"agent":"beta"})).unwrap();
    assert_eq!(
        (b["state"].as_str().unwrap(), b["source"].as_str().unwrap()),
        ("working", "reported")
    );

    // group wait: any/all with timeout
    let w = c
        .call(
            "agent.wait",
            json!({"agents":["alpha","beta"],"until":["idle"],"mode":"all","timeout_ms":300}),
        )
        .unwrap();
    assert_eq!(w["satisfied"], false);
    let w = c
        .call(
            "agent.wait",
            json!({"agents":["alpha","beta"],"until":["idle"],"mode":"any","timeout_ms":3000}),
        )
        .unwrap();
    assert_eq!(w["satisfied"], true, "{w}");

    // closing a parent detaches children
    c.call("agent.close", json!({"agent":"alpha"})).unwrap();
    assert!(c.call("agent.get", json!({"agent":"kid"})).unwrap()["parent"].is_null());
    assert_eq!(
        c.call("agent.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn requests_are_answered_by_any_client_and_expire() {
    let sock = start();
    let mut agent = Client::connect(&sock).unwrap();
    let mut human = Client::connect(&sock).unwrap();
    let id = agent
        .call(
            "request.create",
            json!({"kind":"approve","title":"Run rm -rf build?","agent":"alpha"}),
        )
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        human.call("attention.list", json!({})).unwrap()[0]["id"],
        id.as_str()
    );
    let a2 = id.clone();
    let s2 = sock.clone();
    let waiter = thread::spawn(move || {
        Client::connect(&s2)
            .unwrap()
            .call("request.wait", json!({"id":a2,"timeout_ms":10000}))
            .unwrap()
    });
    thread::sleep(Duration::from_millis(100));
    assert!(
        human
            .call("request.answer", json!({"id":id}))
            .unwrap_err()
            .to_string()
            .contains("invalid_params"),
        "approve is required"
    );
    human
        .call("request.answer", json!({"id":id,"approve":true}))
        .unwrap();
    let w = waiter.join().unwrap();
    assert_eq!(
        (w["status"].as_str().unwrap(), &w["answer"]),
        ("answered", &json!(true))
    );
    assert!(
        human
            .call("request.answer", json!({"id":id,"approve":false}))
            .unwrap_err()
            .to_string()
            .contains("conflict"),
        "no re-answer"
    );
    // pick validates against options; unanswered requests expire to a safe non-answer
    let p = agent
        .call(
            "request.create",
            json!({"kind":"pick","title":"which","options":["a","b"],"timeout_ms":200}),
        )
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        human
            .call("request.answer", json!({"id":p,"value":"z"}))
            .unwrap_err()
            .to_string()
            .contains("options")
    );
    let w = agent
        .call("request.wait", json!({"id":p,"timeout_ms":5000}))
        .unwrap();
    assert_eq!(w["status"], "expired");
    assert!(w["answer"].is_null());
    assert!(
        human
            .call("attention.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn scopes_are_enforced_at_the_boundary_and_only_narrow() {
    let sock = start();
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.restrict", json!({"scopes":["read"]})).unwrap();
    assert!(
        c.call("session.create", json!({}))
            .unwrap_err()
            .to_string()
            .contains("denied")
    );
    assert!(
        c.call("request.answer", json!({"id":"r1","approve":true}))
            .unwrap_err()
            .to_string()
            .contains("denied"),
        "agents cannot approve their own requests"
    );
    c.call(
        "core.restrict",
        json!({"scopes":["read","control","approve"]}),
    )
    .unwrap();
    assert!(
        c.call("session.create", json!({}))
            .unwrap_err()
            .to_string()
            .contains("denied"),
        "cannot widen"
    );
    assert!(c.call("session.list", json!({})).is_ok());
}

#[test]
fn plugin_needs_approval_then_receives_events() {
    let sock = start();
    let mut c = Client::connect(&sock).unwrap();
    let out = std::env::temp_dir().join(format!("syp{}", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let man = json!({"name":"logger","version":"1","hooks":[{"event":"session.*","argv":["/bin/sh","-c",format!("cat >> {}", out.display())]}]});
    let r = c.call("plugin.stage", json!({"manifest":man})).unwrap();
    assert_eq!(r["active"], false);
    assert!(
        c.call("plugin.activate", json!({"name":"logger"}))
            .unwrap_err()
            .to_string()
            .contains("not_approved")
    );
    // Before approval a session is created: a staged plugin must run nothing for it. No sleep can
    // prove a negative, so the proof is ordering: the hook log, once it holds the event of a session
    // created after activation, must not hold the id of the one created before.
    let before = c
        .call("session.create", json!({"argv":["/bin/sh","-c","sleep 5"]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!out.exists(), "staged plugins run nothing");
    c.call("request.answer", json!({"id":r["request"],"approve":true}))
        .unwrap();
    c.call("plugin.activate", json!({"name":"logger"})).unwrap();
    let after = c
        .call("session.create", json!({"argv":["/bin/sh","-c","sleep 5"]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let end = std::time::Instant::now() + Duration::from_secs(120);
    let log = loop {
        let log = std::fs::read_to_string(&out).unwrap_or_default();
        if log.contains("session.created") && log.contains(&after) {
            break log;
        }
        assert!(
            std::time::Instant::now() < end,
            "the hook never logged session {after}: {log:?}"
        );
        thread::sleep(Duration::from_millis(20));
    };
    assert!(
        !log.contains(&before),
        "the plugin saw an event from before its approval: {log}"
    );
    let rel = json!({"name":"x","version":"1","hooks":[{"event":"a","argv":["sh"]}]});
    assert!(
        c.call("plugin.stage", json!({"manifest":rel}))
            .unwrap_err()
            .to_string()
            .contains("invalid_params")
    );
}

#[test]
fn background_jobs_summarize_wait_and_cancel_process_groups() {
    let mut c = Client::connect(&start()).unwrap();
    let ok = c
        .call(
            "job.start",
            json!({"argv":["/bin/sh","-c","echo hello; echo oops >&2; exit 0"]}),
        )
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    let w = c.call("job.wait", json!({"job":ok})).unwrap();
    assert_eq!(
        (w["state"].as_str().unwrap(), &w["exit"]),
        ("succeeded", &json!(0))
    );
    let o = c.call("job.output", json!({"job":ok})).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(o.contains("hello") && o.contains("oops"));
    let bad = c
        .call("job.start", json!({"argv":["/bin/sh","-c","exit 7"]}))
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        c.call("job.wait", json!({"job":bad})).unwrap()["state"],
        "failed"
    );
    // cancel kills children too, not just the shell
    let long = c
        .call(
            "job.start",
            json!({"argv":["/bin/sh","-c","echo started; sleep 60 & sleep 60"]}),
        )
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        c.call(
            "job.wait",
            json!({"job":long,"contains":"started","timeout_ms":5000})
        )
        .unwrap()["matched"],
        true
    );
    assert_eq!(
        c.call("job.cancel", json!({"job":long})).unwrap()["cancelled"],
        true
    );
    let w = c
        .call("job.wait", json!({"job":long,"timeout_ms":8000}))
        .unwrap();
    assert_eq!(w["state"], "cancelled", "{w}");
    assert!(w["elapsed_ms"].as_u64().unwrap() < 8000);
    assert!(
        c.call("job.start", json!({"argv":["/nonexistent/x"]}))
            .unwrap_err()
            .to_string()
            .contains("spawn_failed")
    );
    assert_eq!(
        c.call("job.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn review_regressions_job_scope_unregistered_methods_and_git_flags() {
    let sock = start();
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.restrict", json!({"scopes":["read"]})).unwrap();
    assert!(
        c.call("job.start", json!({"argv":["/bin/true"]}))
            .unwrap_err()
            .to_string()
            .contains("denied"),
        "read scope cannot run commands"
    );
    assert!(
        c.call("agent.interrupt", json!({"agent":"x"}))
            .unwrap_err()
            .to_string()
            .contains("denied")
    );
    assert!(
        c.call("totally.unknown", json!({}))
            .unwrap_err()
            .to_string()
            .contains("unknown_method")
    );
    let mut n = Client::connect(&sock).unwrap();
    n.call("core.restrict", json!({"scopes":["input"]}))
        .unwrap();
    assert!(
        n.poll_events(0, 0)
            .unwrap_err()
            .to_string()
            .contains("denied"),
        "events need read"
    );
    // a flag-shaped baseline is refused and writes nothing
    let target = std::env::temp_dir().join(format!("syinj{}", std::process::id()));
    let _ = std::fs::remove_file(&target);
    let repo = std::env::temp_dir().join(format!("syinjr{}", std::process::id()));
    std::fs::create_dir_all(&repo).unwrap();
    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    let mut a = Client::connect(&sock).unwrap();
    let e = a
        .call(
            "changes.get",
            json!({"path":repo,"baseline":format!("--output={}", target.display())}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("git_failed"), "{e}");
    assert!(!target.exists());
}

#[test]
fn plugin_approval_is_bound_to_the_exact_staged_revision() {
    let sock = start();
    let mut c = Client::connect(&sock).unwrap();
    let m =
        |ev: &str| json!({"name":"p","version":"1","hooks":[{"event":ev,"argv":["/bin/true"]}]});
    let r1 = c.call("plugin.stage", json!({"manifest":m("a")})).unwrap();
    c.call("request.answer", json!({"id":r1["request"],"approve":true}))
        .unwrap();
    // re-staging replaces the revision with a fresh, unapproved request
    c.call("plugin.stage", json!({"manifest":m("b")})).unwrap();
    assert!(
        c.call("plugin.activate", json!({"name":"p"}))
            .unwrap_err()
            .to_string()
            .contains("not_approved")
    );
}

#[test]
fn settings_are_validated_discoverable_and_persisted() {
    let dir = std::env::temp_dir().join(format!("sys{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("layout.json");
    let _ = std::fs::remove_file(dir.join("settings.json"));
    let rt = Runtime::with_state(Some(state.clone()));
    assert_eq!(
        rt.call("settings.get", json!({"key":"term.font_size"}))
            .unwrap()["value"],
        14
    );
    assert!(
        rt.call("settings.set", json!({"key":"term.font_size","value":1}))
            .unwrap_err()
            .message
            .contains("6..=72")
    );
    assert!(
        rt.call(
            "settings.set",
            json!({"key":"term.cursor_style","value":"star"})
        )
        .is_err()
    );
    assert!(
        rt.call("settings.set", json!({"key":"nope","value":1}))
            .is_err()
    );
    rt.call("settings.set", json!({"key":"term.theme","value":"light"}))
        .unwrap();
    rt.call(
        "settings.set",
        json!({"key":"term.font_style","value":"italic"}),
    )
    .unwrap();
    rt.call(
        "settings.set",
        json!({"key":"term.font_ligatures","value":true}),
    )
    .unwrap();
    rt.call(
        "settings.set",
        json!({"key":"term.line_height","value":125}),
    )
    .unwrap();
    assert!(
        rt.call(
            "settings.set",
            json!({"key":"term.line_height","value":201})
        )
        .is_err()
    );
    assert!(
        rt.call("settings.set", json!({"key":"term.theme","value":"sepia"}))
            .is_err()
    );
    rt.call("settings.set", json!({"key":"term.font_size","value":18}))
        .unwrap();
    let rt2 = Runtime::with_state(Some(state));
    assert_eq!(
        rt2.call("settings.get", json!({"key":"term.font_size"}))
            .unwrap()["value"],
        18
    );
    rt2.call("settings.reset", json!({"key":"term.font_size"}))
        .unwrap();
    assert_eq!(
        rt2.call("settings.get", json!({"key":"term.font_size"}))
            .unwrap()["value"],
        14
    );
    assert!(
        rt2.call("settings.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            >= 8
    );
}
