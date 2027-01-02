//! An orchestrator running in a plain pane drives the agents it started, with its pane token only.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

const STANDIN: &str = "printf 'ID=%s\\nTOK=%s\\n' \"$SEYAL_AGENT_NAME\" \"$SEYAL_PANE_TOKEN\"; echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(40);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}
fn tmp_sock(rt: Arc<Runtime>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "sao{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = dir.join("core.sock");
    let (rt2, s2) = (rt, sock.clone());
    thread::spawn(move || server::serve_with(rt2, &s2, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}
fn standin() -> Value {
    json!(["/bin/sh", "-c", STANDIN])
}
fn call(c: &mut Client, m: &str, p: Value) -> Value {
    c.call(m, p.clone())
        .unwrap_or_else(|e| panic!("{m} {p}: {e}"))
}

/// A plain shell pane (no agent in it) and a client holding only its pane token.
fn orchestrator(rt: &Arc<Runtime>, sock: &Path) -> (Value, Client) {
    let pane = ok(
        rt,
        "pane.new",
        json!({"argv":["/bin/sh","-c","printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 600"]}),
    );
    let client = pane_caller(rt, sock, &pane);
    (pane, client)
}

fn pane_caller(rt: &Arc<Runtime>, sock: &Path, pane: &Value) -> Client {
    let token = until("pane credential is available", || {
        let t = ok(rt, "session.read", json!({"session": pane["session"]}));
        t["text"]
            .as_str()?
            .split("TOK=")
            .nth(1)
            .and_then(|x| x.split_whitespace().next())
            .filter(|x| x.starts_with("syt_"))
            .map(String::from)
    });
    let mut c = Client::connect(sock).unwrap();
    c.call("core.auth", json!({"token": token})).unwrap();
    c
}

fn known_launcher() -> Value {
    let dir = common::root().join(format!("launcher-{}", common::unique_id()));
    std::fs::create_dir(&dir).unwrap();
    let launcher = dir.join("codex");
    std::os::unix::fs::symlink("/bin/sh", &launcher).unwrap();
    json!([launcher, "-c", "sleep 600; :"])
}

fn detected_name(rt: &Arc<Runtime>, pane: &Value) -> String {
    until("pane agent is detected", || {
        ok(rt, "agent.list", json!({}))
            .as_array()?
            .iter()
            .find(|agent| agent["pane"] == pane["pane"] && agent["kind"] == "codex")
            .and_then(|agent| agent["agent"].as_str())
            .map(String::from)
    })
}

#[test]
fn an_orchestrator_in_a_plain_pane_drives_the_agent_it_started() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let (pane, mut c) = orchestrator(&rt, &sock);
    // Unrelated to the orchestrator: a sibling pane and an agent the app started.
    let stranger = ok(
        &rt,
        "agent.start",
        json!({"name":"stranger","kind":"standin","argv":standin(),"placement":"tab"}),
    );
    let kid = call(
        &mut c,
        "agent.start",
        json!({"name":"kid","kind":"standin","argv":standin(),"placement":"split","focus":false}),
    );
    let grand_pane = call(
        &mut c,
        "pane.split",
        json!({"pane":kid["pane"],"dir":"down"}),
    );
    assert!(grand_pane["pane"].is_string());
    // Placement anchors on its own panes only.
    let grandkid = call(
        &mut c,
        "agent.start",
        json!({"name":"grandkid","kind":"standin","argv":standin(),"placement":"split","anchor":kid["pane"],"dir":"right","focus":false}),
    );
    // The request's tab holds the orchestrator's agent already, so this one runs without a pane:
    // `pane` is null as for any agent not in the layout, and `held_pane` is the id its hooks use.
    assert!(
        grandkid["pane"].is_string() || grandkid["held_pane"].is_string(),
        "{grandkid}"
    );
    for (m, p) in [
        ("pane.split", json!({"pane":stranger["pane"],"dir":"down"})),
        (
            "agent.start",
            json!({"name":"x","kind":"standin","argv":standin(),"placement":"split","anchor":stranger["pane"]}),
        ),
    ] {
        let e = c.call(m, p).unwrap_err().to_string();
        assert!(e.starts_with("denied"), "{m}: {e}");
    }

    // Listings are cut to the pane and what it started.
    let agents = call(&mut c, "agent.list", json!({}));
    let names: Vec<&str> = agents
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["agent"].as_str())
        .collect();
    assert!(names.contains(&"kid"), "{names:?}");
    assert!(!names.contains(&"stranger"), "{names:?}");
    let sessions = call(&mut c, "session.list", json!({}));
    let ids: Vec<&str> = sessions
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["session"].as_str())
        .collect();
    assert!(ids.contains(&kid["session"].as_str().unwrap()), "{ids:?}");
    assert!(
        !ids.contains(&stranger["session"].as_str().unwrap()),
        "{ids:?}"
    );
    let layout = call(&mut c, "layout.get", json!({}));
    let panes: Vec<&str> = layout["panes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["pane"].as_str())
        .collect();
    assert!(panes.contains(&kid["pane"].as_str().unwrap()), "{layout}");
    assert!(
        !panes.contains(&stranger["pane"].as_str().unwrap()),
        "{layout}"
    );
    assert!(layout.get("model").is_none(), "no full model: {layout}");

    // Everything on its own agent works: wait, read, prompt, then close it.
    call(
        &mut c,
        "agent.wait",
        json!({"agents":["kid"],"timeout_ms":300}),
    );
    call(&mut c, "agent.read", json!({"agent":"kid"}));
    call(&mut c, "thread.get", json!({"agent":"kid"}));
    call(&mut c, "agent.prompt", json!({"agent":"kid","text":"hi"}));
    // Not its own: refused, with the identity that was checked in the message.
    for (m, p) in [
        ("agent.get", json!({"agent":"stranger"})),
        (
            "agent.wait",
            json!({"agents":["stranger"],"timeout_ms":100}),
        ),
        ("agent.close", json!({"agent":"stranger","confirm":true})),
        (
            "pane.terminate",
            json!({"pane":stranger["pane"],"confirm":true}),
        ),
        ("session.read", json!({"session":stranger["session"]})),
        ("agent.list", json!({"host_id":"h"})),
    ] {
        let e = c.call(m, p).unwrap_err().to_string();
        assert!(e.starts_with("denied"), "{m}: {e}");
    }
    call(&mut c, "agent.close", json!({"agent":"kid","confirm":true}));
    until("kid gone", || {
        let a = call(&mut c, "agent.list", json!({}));
        a.as_array()
            .unwrap()
            .iter()
            .all(|x| x["agent"] != "kid")
            .then_some(())
    });
    // The orchestrator's own pane survives, and the stranger is untouched.
    assert!(ok(&rt, "agent.get", json!({"agent":"stranger"}))["pane"].is_string());
    assert!(
        c.call(
            "pane.terminate",
            json!({"pane":pane["pane"],"confirm":true})
        )
        .is_err()
    );
}

#[test]
fn starting_a_distinct_child_registers_its_plain_pane_parent() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let (pane, mut c) = orchestrator(&rt, &sock);
    let parent_name = format!("pane-{}", pane["pane"].as_str().unwrap());
    let child = call(
        &mut c,
        "agent.start",
        json!({
            "name": "child",
            "parent": parent_name,
            "kind": "standin",
            "argv": standin(),
            "placement": "tab"
        }),
    );
    assert_eq!(child["agent"], "child");
    let child = ok(&rt, "agent.get", json!({"agent": "child"}));
    assert_eq!(child["parent"], parent_name);
    let parent_record = ok(&rt, "agent.get", json!({"agent": parent_name}));
    assert_eq!(parent_record["session"], pane["session"]);
    assert_eq!(parent_record["pane"], pane["pane"]);
}

#[test]
fn an_agent_program_is_found_on_the_users_own_path_and_a_refusal_says_where_it_looked() {
    use std::os::unix::fs::PermissionsExt;
    let rt = Runtime::new();
    let dir = common::root().join("agent-bin");
    std::fs::create_dir_all(&dir).unwrap();
    let tool = dir.join("orch-fake-agent");
    std::fs::write(&tool, "#!/bin/sh\necho fake-agent-up; sleep 30\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();

    let e = rt
        .call(
            "agent.start",
            json!({"name":"nf","kind":"x","argv":["orch-fake-agent"],"placement":"tab"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "not_installed");
    assert!(
        e.message.contains("searched") && e.message.contains("agents.command_path"),
        "{}",
        e.message
    );

    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.command_path","value": dir.display().to_string()}),
    );
    let r = ok(
        &rt,
        "agent.start",
        json!({"name":"found","kind":"x","argv":["orch-fake-agent"],"placement":"tab"}),
    );
    assert!(r["pane"].is_string(), "{r}");
    until("program ran", || {
        ok(&rt, "agent.get", json!({"agent":"found"}))["text"]
            .as_str()?
            .contains("fake-agent-up")
            .then_some(())
    });
}

/// The live failure: the orchestrator's pane held a record of the agent detected in it, so a
/// child started with the default parent hung under that record. wait, close and terminate must
/// still reach the child from the pane token.
#[test]
fn a_child_started_under_the_panes_detected_agent_is_reachable_by_its_starter() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    // The foreground process is named like a known kind, so the pane gets a detected agent record.
    let dir = common::root().join(format!("claude-launcher-{}", common::unique_id()));
    std::fs::create_dir(&dir).unwrap();
    let launcher = dir.join("claude");
    std::os::unix::fs::symlink("/bin/sh", &launcher).unwrap();
    let pane = ok(
        &rt,
        "pane.new",
        json!({"argv":[launcher,"-c","printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 600"]}),
    );
    let mut c = pane_caller(&rt, &sock, &pane);
    let detected = until("the pane's agent is recorded", || {
        ok(&rt, "agent.list", json!({}))
            .as_array()?
            .iter()
            .find(|a| a["pane"] == pane["pane"])
            .and_then(|a| a["agent"].as_str().map(String::from))
    });
    let kid = call(
        &mut c,
        "agent.start",
        json!({"name":"kid2","kind":"standin","argv":standin(),"placement":"split","focus":false}),
    );
    let listed = ok(&rt, "agent.get", json!({"agent":"kid2"}));
    assert_eq!(
        listed["parent"], detected,
        "default parent is the pane's agent: {listed}"
    );
    call(
        &mut c,
        "agent.wait",
        json!({"agents":["kid2"],"timeout_ms":300}),
    );
    call(&mut c, "agent.get", json!({"agent":"kid2"}));
    call(
        &mut c,
        "agent.close",
        json!({"agent":"kid2","confirm":true}),
    );
    let again = call(
        &mut c,
        "agent.start",
        json!({"name":"kid3","kind":"standin","argv":standin(),"placement":"split","focus":false}),
    );
    call(
        &mut c,
        "pane.terminate",
        json!({"pane":again["pane"],"confirm":true}),
    );
    let _ = kid;
}

#[test]
fn an_agents_pane_token_can_read_and_ack_only_its_own_mailbox() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let own = ok(
        &rt,
        "agent.start",
        json!({"name":"mailowner","kind":"standin","argv":standin(),"placement":"tab"}),
    );
    ok(
        &rt,
        "agent.start",
        json!({"name":"mailother","kind":"standin","argv":standin(),"placement":"tab"}),
    );
    let mail = ok(
        &rt,
        "agent.mail_send",
        json!({"to":"mailowner","body":"secret"}),
    );
    ok(
        &rt,
        "agent.mail_send",
        json!({"to":"mailother","body":"other secret"}),
    );
    let before_ack = ok(&rt, "agent.inbox", json!({}));
    let before_mail = before_ack["mail"].as_array().unwrap();
    assert_eq!(before_mail.len(), 2);
    assert!(before_mail.iter().any(|item| item["agent"] == "mailowner"));
    assert!(before_mail.iter().any(|item| item["agent"] == "mailother"));
    assert!(!before_ack["mail"].to_string().contains("secret"));
    assert_eq!(
        ok(&rt, "agent.get", json!({"agent":"mailowner"}))["mail_unread"],
        1
    );
    let mut owner = pane_caller(&rt, &sock, &own);
    let read = call(
        &mut owner,
        "agent.mail_read",
        json!({"agent":"mailowner","unread_only":true}),
    );
    assert_eq!(read["messages"][0]["body"], "secret");
    call(
        &mut owner,
        "agent.mail_ack",
        json!({"agent":"mailowner","ids":[mail["id"]]}),
    );
    for params in [
        json!({"agent":"mailother","unread_only":true}),
        json!({"agent":"mailother","ids":[mail["id"]]}),
    ] {
        let method = if params["ids"].is_array() {
            "agent.mail_ack"
        } else {
            "agent.mail_read"
        };
        let error = owner.call(method, params).unwrap_err().to_string();
        assert!(error.starts_with("denied"), "{method}: {error}");
    }
    let after_ack = ok(&rt, "agent.inbox", json!({}));
    let after_mail = after_ack["mail"].as_array().unwrap();
    assert_eq!(after_mail.len(), 1);
    assert_eq!(after_mail[0]["agent"], "mailother");
    assert!(!after_ack["mail"].to_string().contains("secret"));
    assert_eq!(
        ok(&rt, "agent.get", json!({"agent":"mailowner"}))["mail_unread"],
        0
    );
    let scoped_error = owner
        .call("agent.inbox", json!({}))
        .unwrap_err()
        .to_string();
    assert!(scoped_error.starts_with("denied"), "{scoped_error}");
    let mut invalid = Client::connect(&sock).unwrap();
    let error = invalid
        .call("core.auth", json!({"token":"syt_invalid"}))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("auth_failed") || error.contains("bad_token"),
        "invalid pane token: {error}"
    );
}

#[test]
fn activity_places_detected_agents_under_their_pane_creator() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let lead = ok(
        &rt,
        "agent.start",
        json!({"name":"lead", "kind":"standin", "argv":standin(), "placement":"tab"}),
    );
    let mut lead_caller = pane_caller(&rt, &sock, &lead);
    let intermediate = call(&mut lead_caller, "pane.new", json!({"argv":standin()}));
    let mut intermediate_caller = pane_caller(&rt, &sock, &intermediate);

    // The same known launcher is used in both panes. An intervening shell and the agent kind
    // say nothing about who opened either pane.
    let argv = known_launcher();
    let child = call(
        &mut intermediate_caller,
        "pane.split",
        json!({"pane":intermediate["pane"], "dir":"down", "argv":argv}),
    );
    let manual = ok(&rt, "pane.new", json!({"argv":argv}));
    let child_agent = detected_name(&rt, &child);
    let manual_agent = detected_name(&rt, &manual);
    for (action, agents_key) in [
        ("activity.state", "/agents"),
        ("panel.state", "/activity/agents"),
    ] {
        let state = ok(&rt, action, json!({"processes":false}));
        let rows = state.pointer(agents_key).unwrap().as_array().unwrap();
        let row = |name: &str| rows.iter().find(|a| a["agent"] == name).unwrap();
        assert_eq!(row(&child_agent)["parent"], "lead");
        assert!(row(&manual_agent)["parent"].is_null());
    }
    let child_record = ok(&rt, "agent.get", json!({"agent":child_agent}));
    assert!(child_record["parent"].is_null());

    ok(&rt, "agent.close", json!({"agent":"lead", "confirm":true}));
    let state = ok(&rt, "activity.state", json!({"processes":false}));
    let child_row = state["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["agent"] == child_agent)
        .unwrap();
    assert!(child_row["parent"].is_null());
}

#[test]
fn activity_does_not_assign_panes_to_a_later_agent_in_the_creating_session() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let (source, mut caller) = orchestrator(&rt, &sock);
    let argv = known_launcher();
    let early = call(&mut caller, "pane.new", json!({"argv":argv}));
    let early_agent = detected_name(&rt, &early);

    // A claim registers an agent in the source pane after the first child was opened.
    let reported = call(
        &mut caller,
        "pane.subagent",
        json!({"pane":source["pane"], "event":"start", "id":"review"}),
    );
    let late = call(&mut caller, "pane.new", json!({"argv":argv}));
    let late_agent = detected_name(&rt, &late);

    let state = ok(&rt, "activity.state", json!({"processes":false}));
    let rows = state["agents"].as_array().unwrap();
    let row = |name: &str| rows.iter().find(|item| item["agent"] == name).unwrap();
    assert!(row(&early_agent)["parent"].is_null());
    assert_eq!(row(&late_agent)["parent"], reported["agent"]);
}

#[test]
fn a_launcher_script_finds_its_interpreter_on_the_command_path_too() {
    use std::os::unix::fs::PermissionsExt;
    let rt = Runtime::new();
    let dir = common::root().join("agent-bin-env");
    std::fs::create_dir_all(&dir).unwrap();
    // The interpreter exists only in the command_path directory; the launcher names it via env.
    let interp = dir.join("orch-fake-interp");
    std::fs::write(&interp, "#!/bin/sh\nshift\necho interp-ran\nsleep 30\n").unwrap();
    let launcher = dir.join("orch-env-agent");
    std::fs::write(&launcher, "#!/usr/bin/env orch-fake-interp\nignored\n").unwrap();
    for f in [&interp, &launcher] {
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.command_path","value": dir.display().to_string()}),
    );
    ok(
        &rt,
        "agent.start",
        json!({"name":"envagent","kind":"x","argv":["orch-env-agent"],"placement":"tab"}),
    );
    until("interpreter ran", || {
        let t = ok(&rt, "agent.get", json!({"agent":"envagent"}));
        let text = t["text"].as_str()?;
        assert!(!text.contains("No such file"), "{text}");
        text.contains("interp-ran").then_some(())
    });
}

#[test]
fn a_pane_token_must_say_what_a_new_pane_runs() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    for (m, p) in [("pane.new", json!({})), ("session.create", json!({}))] {
        let e = c.call(m, p).unwrap_err().to_string();
        assert!(
            e.starts_with("denied") && e.contains("login shell"),
            "{m}: {e}"
        );
    }
    let made = call(
        &mut c,
        "pane.new",
        json!({"argv":["/bin/sh","-c","sleep 5"],"dir":"down"}),
    );
    assert_eq!(made["placed"]["split"], "down", "{made}");
    assert_eq!(made["runs"][0], "/bin/sh", "{made}");
    // The person and the app keep the old behaviour: no parameters open a login shell.
    assert!(rt.call("pane.new", json!({})).is_ok());
}

#[test]
fn the_orchestration_guide_is_placed_per_kind_profile_diff_first_and_idempotent() {
    let rt = Runtime::new();
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    // Every kind with a profile: nothing is written until confirmed.
    for (kind, rel, marker) in [
        (
            "claude",
            ".claude/skills/seyal-orchestrator/SKILL.md",
            "seyal-skill:generated",
        ),
        ("codex", ".codex/AGENTS.md", "seyal-orchestration:begin"),
    ] {
        let shown = ok(&rt, "skill.install", json!({"kind": kind}));
        assert_eq!(shown["written"], false, "{shown}");
        assert!(shown["diff"].as_str().unwrap().contains(marker));
        assert!(!home.join(rel).exists(), "{kind}: written without confirm");
        // Confirm without the preview's digest is refused.
        let e = rt
            .call("skill.install", json!({"kind": kind, "confirm": true}))
            .unwrap_err();
        assert_eq!(e.code, "stale", "{kind}");
        let confirm = json!({"kind": kind, "confirm": true, "digest": shown["digest"]});
        ok(&rt, "skill.install", confirm.clone());
        let first = std::fs::read_to_string(home.join(rel)).unwrap();
        let again = ok(&rt, "skill.install", json!({"kind": kind}));
        assert_eq!(again["diff"], "", "{kind}: nothing left to change");
        ok(
            &rt,
            "skill.install",
            json!({"kind": kind, "confirm": true, "digest": again["digest"]}),
        );
        assert_eq!(
            first,
            std::fs::read_to_string(home.join(rel)).unwrap(),
            "{kind}: idempotent"
        );
        assert!(first.contains("agent.start"));
    }
    // A user's file keeps its mode and its other text; a changed file is refused at confirm; a
    // link and an unreadable file are never replaced.
    use std::os::unix::fs::PermissionsExt;
    let agents = home.join(".codex/AGENTS.md");
    std::fs::write(&agents, "# mine\nkeep me\n").unwrap();
    std::fs::set_permissions(&agents, std::fs::Permissions::from_mode(0o640)).unwrap();
    let shown = ok(&rt, "skill.install", json!({"kind": "codex"}));
    assert!(
        shown["diff"]
            .as_str()
            .unwrap()
            .contains("+ <!-- seyal-orchestration:begin")
    );
    assert!(
        !shown["diff"].as_str().unwrap().contains("- keep me"),
        "the user's text is not removed"
    );
    std::fs::write(&agents, "# mine\nchanged meanwhile\n").unwrap();
    let e = rt
        .call(
            "skill.install",
            json!({"kind": "codex", "confirm": true, "digest": shown["digest"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, "stale");
    let shown = ok(&rt, "skill.install", json!({"kind": "codex"}));
    ok(
        &rt,
        "skill.install",
        json!({"kind": "codex", "confirm": true, "digest": shown["digest"]}),
    );
    let text = std::fs::read_to_string(&agents).unwrap();
    assert!(text.contains("changed meanwhile") && text.contains("seyal-orchestration:begin"));
    assert_eq!(
        std::fs::metadata(&agents).unwrap().permissions().mode() & 0o777,
        0o640
    );
    std::fs::remove_file(&agents).unwrap();
    let real = home.join("real-agents.md");
    std::fs::write(&real, "real").unwrap();
    std::os::unix::fs::symlink(&real, &agents).unwrap();
    let e = rt
        .call("skill.install", json!({"kind": "codex"}))
        .unwrap_err();
    assert!(e.message.contains("symbolic link"), "{}", e.message);
    std::fs::remove_file(&agents).unwrap();
    std::fs::create_dir(&agents).unwrap();
    assert!(rt.call("skill.install", json!({"kind": "codex"})).is_err());
    std::fs::remove_dir(&agents).unwrap();
    // A kind with no profile says so; the guide itself is always available.
    let e = rt
        .call("skill.install", json!({"kind": "gemini"}))
        .unwrap_err();
    assert_eq!(e.code, "unsupported");
    let g = ok(&rt, "skill.get", json!({"topic": "orchestrate"}));
    assert!(g["text"].as_str().unwrap().len() < 8 * 1024);
}

#[test]
fn the_same_orchestration_works_for_every_kind() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    // Stand-ins (a shell script as the program), not the real programs. This proves the pane-token
    // orchestration path (start, prompt, wait, read, close) is the same whatever kind is named; it
    // does not prove per-kind state detection (agent_screens.rs and the recorded fixtures do that
    // where a screen was recorded). The last kind is loaded from a manifest at run time.
    ok(
        &rt,
        "agent.manifest_load",
        json!({"json": json!({"version":1,"kinds":{"manifest-only-kind":{"command":["manifest-only-kind"]}}}).to_string()}),
    );
    for kind in [
        "claude",
        "codex",
        "gemini",
        "opencode",
        "amp",
        "pi",
        "droid",
        "copilot",
        "bob",
        "manifest-only-kind",
    ] {
        let name = format!("w-{kind}");
        let started = call(
            &mut c,
            "agent.start",
            json!({"name":name,"kind":kind,"argv":standin(),"placement":"split","focus":false}),
        );
        assert!(started["pane"].is_string(), "{kind}: {started}");
        until("screen shows", || {
            call(&mut c, "agent.read", json!({"agent":name}))["text"]
                .as_str()?
                .contains("standin-ready")
                .then_some(())
        });
        call(&mut c, "agent.prompt", json!({"agent":name,"text":"ping"}));
        until("echoed", || {
            call(&mut c, "agent.read", json!({"agent":name}))["text"]
                .as_str()?
                .contains("got: ping")
                .then_some(())
        });
        let w = call(
            &mut c,
            "agent.wait",
            json!({"agents":[name],"timeout_ms":200}),
        );
        assert!(w["agents"][0]["state"].is_string(), "{kind}: {w}");
        // Honest: a stand-in with no recorded screen is never claimed idle or done.
        assert_ne!(w["agents"][0]["state"], "done", "{kind}: {w}");
        call(&mut c, "agent.close", json!({"agent":name,"confirm":true}));
        until("closed", || {
            let l = call(&mut c, "agent.list", json!({}));
            l.as_array()?
                .iter()
                .all(|a| a["agent"] != name.as_str())
                .then_some(())
        });
    }
}

#[test]
fn the_guide_action_previews_placement_and_registration_from_each_kinds_manifest() {
    let rt = Runtime::new();
    let plain = ok(&rt, "agent.guide", json!({}));
    assert!(plain["text"].as_str().unwrap().contains("agent.start"));
    for (kind, mode) in [("claude", "skill_dir"), ("codex", "managed_block")] {
        let g = ok(&rt, "agent.guide", json!({"kind": kind}));
        assert_eq!(g["placement"]["mode"], mode, "{kind}: {g}");
        assert_eq!(
            g["placement"]["verified"], false,
            "{kind}: unverified until a manifest says so"
        );
        assert_eq!(g["mcp"]["declared"], true, "{kind}: {g}");
        assert_eq!(g["mcp"]["command"][0], kind, "{kind}: {g}");
    }
    // A kind with no placement or registration says so instead of guessing.
    ok(
        &rt,
        "agent.manifest_load",
        json!({"json": json!({"version":1,"kinds":{"fixture-guide":{}}}).to_string()}),
    );
    let g = ok(&rt, "agent.guide", json!({"kind": "fixture-guide"}));
    assert!(g["placement"]["unavailable"].is_string(), "{g}");
    assert_eq!(g["mcp"]["declared"], false, "{g}");
    // Nothing is written without confirm; the preview carries the exact text and the command.
    let d = ok(&rt, "skill.install", json!({"kind": "codex", "mcp": true}));
    assert_eq!(d["written"], false);
    assert!(
        d["diff"]
            .as_str()
            .unwrap()
            .contains("seyal-orchestration:begin")
    );
    assert!(d["mcp"]["command"].is_array(), "{d}");
}

#[test]
fn guide_install_binds_mcp_consent_before_writing_the_skill_file() {
    let rt = Runtime::new();
    let leaf = format!(".seyal-guide-consent-{}", std::process::id());
    let kind = format!("guide-consent-{}", std::process::id());
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    let target = home.join(&leaf).join("SKILL.md");
    let _ = common::remove_own(home.join(&leaf));
    ok(
        &rt,
        "agent.manifest_load",
        json!({"json": json!({"version":1,"kinds":{
        kind.clone(): {"command":["guide-consent-tool"], "mcp_list":["--list"], "mcp_add":["--add","{name}"],
            "instructions":{"mode":"skill_dir","path":[leaf.clone()],"verified":true}}
    }}).to_string()}),
    );
    ok(
        &rt,
        "settings.set",
        json!({"key":"mcp.grant","value":false}),
    );
    let preview = ok(&rt, "skill.install", json!({"kind":kind,"mcp":true}));
    let confirm = json!({"kind":kind,"mcp":true,"confirm":true,"digest":preview["digest"]});
    assert_eq!(
        rt.call("skill.install", confirm.clone()).unwrap_err().code,
        "denied"
    );
    assert!(
        !target.exists(),
        "missing MCP consent must refuse before writing the guide"
    );

    ok(&rt, "settings.set", json!({"key":"mcp.grant","value":true}));
    assert_eq!(rt.call("skill.install", confirm).unwrap_err().code, "stale");
    assert!(
        !target.exists(),
        "consent drift invalidates the reviewed digest before writes"
    );
    common::remove_own(home.join(&leaf)).unwrap();
}

#[test]
fn worker_guide_is_bounded_private_and_requires_a_live_teamwork_lead() {
    let rt = Runtime::new();
    let owner = ok(&rt, "agent.guide", json!({"workers":true}));
    assert!(owner["workers"].as_array().unwrap().len() <= 64);
    assert!(
        owner["workers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["kind"] == "codex")
    );
    let data = owner.to_string();
    for forbidden in ["command", "argv", "path", "permission", "model_args"] {
        assert!(
            !data.contains(forbidden),
            "worker projection leaked {forbidden}"
        );
    }
    let worker = &owner["workers"][0];
    assert_eq!(worker["qualified"], false);
    assert!(worker["negotiated"]["pty"].is_null());

    let lead = ok(
        &rt,
        "agent.start",
        json!({"name":"worker-lead","kind":"generic","placement":"tab","argv":["/bin/sh","-c",STANDIN]}),
    );
    ok(
        &rt,
        "settings.set",
        json!({"key":"packs.teamwork","value":"on"}),
    );
    let mut caller = seyal_core::access::Caller::full();
    caller.panes = Some(vec![lead["pane"].as_str().unwrap().into()]);
    caller.sessions = Some(vec![lead["session"].as_str().unwrap().into()]);
    caller.actions = Some(vec!["agent.guide".into(), "agent.task".into()]);
    caller.scopes = vec![
        "read".into(),
        "input".into(),
        seyal_core::access::SPAWN_SCOPE.into(),
    ];
    caller.token = Some("pane-issued-test-token".into());
    let projection = seyal_core::access::with_caller(Some(caller.clone()), || {
        rt.call("agent.guide", json!({"workers":true}))
    })
    .unwrap();
    assert_eq!(projection["workers"], owner["workers"]);
    assert!(
        seyal_core::access::with_caller(Some(caller.clone()), || {
            rt.call("agent.guide", json!({}))
        })
        .unwrap()["text"]
            .is_string()
    );
    assert_eq!(
        seyal_core::access::with_caller(Some(caller.clone()), || {
            rt.call("agent.guide", json!({"kind":"codex"}))
        })
        .unwrap_err()
        .code,
        "denied"
    );
    for invalid in [
        json!({"workers":"true"}),
        json!({"workers":true,"kind":"codex"}),
    ] {
        assert_eq!(
            rt.call("agent.guide", invalid).unwrap_err().code,
            "invalid_params"
        );
    }

    ok(
        &rt,
        "settings.set",
        json!({"key":"packs.teamwork","value":"off"}),
    );
    let disabled = seyal_core::access::with_caller(Some(caller.clone()), || {
        rt.call("agent.guide", json!({"workers":true}))
    })
    .unwrap_err();
    assert_eq!(disabled.code, "disabled");
    ok(
        &rt,
        "settings.set",
        json!({"key":"packs.teamwork","value":"on"}),
    );

    let mut foreign = caller.clone();
    foreign.actions = Some(vec!["agent.guide".into()]);
    assert_eq!(
        seyal_core::access::with_caller(Some(foreign), || {
            rt.call("agent.guide", json!({"workers":true}))
        })
        .unwrap_err()
        .code,
        "denied"
    );
    ok(
        &rt,
        "agent.close",
        json!({"agent":"worker-lead","confirm":true}),
    );
    assert_eq!(
        seyal_core::access::with_caller(Some(caller), || {
            rt.call("agent.guide", json!({"workers":true}))
        })
        .unwrap_err()
        .code,
        "denied"
    );
}

#[test]
fn a_paged_listing_from_a_pane_token_is_cut_before_it_is_paged() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    // Many agents that are not the orchestrator's come first.
    for i in 0..4 {
        ok(
            &rt,
            "agent.start",
            json!({"name":format!("other{i}"),"kind":"standin","argv":standin(),"placement":"tab"}),
        );
    }
    let (_pane, mut c) = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.start",
        json!({"name":"mine","kind":"standin","argv":standin(),"placement":"split","focus":false}),
    );
    for m in ["agent.list", "session.list"] {
        let page = call(&mut c, m, json!({"limit": 1}));
        let items = page["items"]
            .as_array()
            .unwrap_or_else(|| panic!("{m}: {page}"));
        assert_eq!(items.len(), 1, "{m}: {page}");
        assert!(page["total"].as_u64().unwrap() >= 1, "{m}: {page}");
        let all = call(&mut c, m, json!({"limit": 50}));
        assert_eq!(all["more"], false, "{m}: {all}");
        assert!(
            all["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| !r["agent"].as_str().is_some_and(|a| a.starts_with("other"))),
            "{m}: {all}"
        );
    }
    let first = call(&mut c, "agent.list", json!({"limit": 1}));
    assert_eq!(first["items"][0]["agent"], "mine", "{first}");
}

#[test]
fn an_empty_title_dir_or_argv_is_not_intent_for_a_new_pane() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let (_pane, mut c) = orchestrator(&rt, &sock);
    for p in [
        json!({"argv":[]}),
        json!({"title":"x"}),
        json!({"dir":"right"}),
        json!({"tab":true}),
    ] {
        let e = c.call("pane.new", p.clone()).unwrap_err().to_string();
        assert!(e.starts_with("denied"), "{p}: {e}");
    }
}
