//! Hook installation and event mapping are data (#388): a fictional kind with a `hooks` profile in
//! its manifest entry installs hooks and reports normalized events with no Rust change, and the
//! profile is validated, bounded and part of what needs approval to change.
mod common;

use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    thread,
};

use serde_json::{Value, json};
use seyal_core::{runtime::Runtime, server};

const GONE: &str = "seyal-test-no-such-program-zeta";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}

/// A private directory name under the test HOME for one test's `zeta` settings file.
fn settings_dir(test: &str) -> String {
    format!(".zeta-{test}-{}", std::process::id())
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("tests/common sets HOME"))
}

fn profile(dir: &str) -> Value {
    json!({
        "settings": [dir, "hooks.json"],
        "events": [
            {"event": "Begin", "report": "working"},
            {"event": "Ask", "report": "hook"},
            {"event": "Done", "report": "hook"},
            {"event": "Sub", "report": "subagent start"},
        ],
        "rules": [
            {"event": "Ask", "when": {"field": "ask_type", "values": ["permission"]},
             "out": {"state": "blocked", "wait": "approval", "detail": "tool"}},
            {"event": "Ask", "when": {"field": "ask_type", "values": ["question"]},
             "out": {"state": "blocked", "wait": "input"}},
            {"event": "Done", "out": {"state": "idle", "background": "jobs", "reply": "final"}},
        ],
    })
}

fn load_zeta(r: &Arc<Runtime>, hooks: Value) -> Result<Value, String> {
    let m = json!({"version": 1, "kinds": {"zeta": {"command": [GONE], "hooks": hooks}}});
    r.call("agent.manifest_load", json!({"json": m.to_string()}))
        .map_err(|e| format!("{}: {}", e.code, e.message))
}

fn new_pane(r: &Arc<Runtime>) -> String {
    let ws = ok(r, "workspace.create", json!({"name": "w"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(
        r,
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 337"]}),
    )["pane"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn hook_report(r: &Arc<Runtime>, pane: &str, kind: &str, event: &str, fields: Value) -> Value {
    r.call(
        "pane.report",
        json!({"pane": pane, "hook": {"kind": kind, "event": event, "fields": fields}}),
    )
    .unwrap_or_else(|e| panic!("pane.report hook {kind} {event}: {} {}", e.code, e.message))
}

#[test]
fn a_kind_with_a_hooks_profile_installs_idempotently_and_uninstalls_only_its_own() {
    let r = Runtime::new();
    let dir = settings_dir("install");
    load_zeta(&r, profile(&dir)).unwrap();
    let file = home().join(&dir).join("hooks.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let theirs = json!({"theme": "x", "hooks": {"Done": [{"matcher": "example", "hooks": [{"type": "command", "command": "echo mine"}]}]}});
    let original = serde_json::to_string(&theirs).unwrap();
    for group in [json!({"matcher": "example"}), json!({"hooks": {}})] {
        let malformed = json!({"hooks": {"Done": [group]}}).to_string();
        std::fs::write(&file, &malformed).unwrap();
        let error = r
            .call("hooks.install", json!({"agent": "zeta", "confirm": true}))
            .unwrap_err();
        assert_eq!(error.code, "refused");
        assert!(error.message.contains("hooks.Done[0].hooks"), "{error:?}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), malformed);
    }
    std::fs::write(&file, &original).unwrap();
    let backup = file.with_extension("json.before-seyal");

    // A dry run shows the change and writes nothing.
    let d = ok(&r, "hooks.install", json!({"agent": "zeta"}));
    assert_eq!(
        (&d["would_change"], &d["applied"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(d["changes"][0]["action"], "added", "{d}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert!(!backup.exists());

    // Confirming writes our entries next to the user's own and backs the file up once.
    let w = ok(
        &r,
        "hooks.install",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(w["applied"], true, "{w}");
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);
    let doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(doc["theme"], "x");
    let cmd = |event: &str, at: usize| {
        doc["hooks"][event][at]["hooks"][0]["command"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    assert_eq!(cmd("Done", 0), "echo mine");
    assert!(cmd("Done", 1).contains("agent hook zeta Done"), "{doc}");
    assert!(cmd("Ask", 0).contains("agent hook zeta Ask"), "{doc}");
    assert!(cmd("Begin", 0).contains("agent report working"), "{doc}");
    assert!(cmd("Sub", 0).contains("agent subagent start"), "{doc}");
    assert!(cmd("Ask", 0).ends_with("# seyal-hook"));

    // Again: nothing to do, and the backup is still the original.
    let again = ok(
        &r,
        "hooks.install",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(
        (&again["would_change"], &again["applied"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);

    // Uninstall removes only what carries our marker.
    let u = ok(
        &r,
        "hooks.uninstall",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(u["applied"], true, "{u}");
    let back: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(back, theirs);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    let gone = ok(
        &r,
        "hooks.uninstall",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(gone["would_change"], false);
}

#[test]
fn bob_hook_snippet_and_dry_run_are_global_bounded_and_do_not_enable_approval() {
    let r = Runtime::new();
    let target = home().join(".bob/settings/settings.json");
    assert!(!target.exists(), "test home is isolated");

    let snippet = ok(&r, "integration.hook_snippet", json!({"kind": "bob"}));
    assert_eq!(snippet["target_hint"], "~/.bob/settings/settings.json");
    assert_eq!(snippet["verified"], false);
    for event in [
        "SessionStart",
        "UserPromptSubmit",
        "PreToolUse",
        "PostToolUse",
        "PreCompact",
        "PostCompact",
        "Stop",
        "SessionEnd",
    ] {
        assert!(snippet["content"]["hooks"].get(event).is_some(), "{event}");
    }
    let commands = snippet["content"].to_string();
    assert!(!commands.contains("--trust"));
    assert!(!commands.contains("--auto-approve"));
    assert!(!commands.contains("--accept-license"));

    let plan = ok(&r, "hooks.install", json!({"agent": "bob"}));
    assert_eq!(plan["would_change"], true, "{plan}");
    assert_eq!(plan["applied"], false, "{plan}");
    assert!(!target.exists(), "a dry run writes no Bob settings");
}

#[test]
fn bob_shaped_session_hooks_cannot_admit_a_prompt_or_end_a_turn() {
    let (rt, sock) = start();
    let target = ok(
        &rt,
        "agent.start",
        json!({"name":"setup", "kind":"bob", "placement":"tab",
               "argv":["/bin/sh","-c","printf 'Setup pending\\n'; while IFS= read -r line; do echo received; done"]}),
    );
    let pane = target["pane"].as_str().unwrap();
    let state = || ok(&rt, "agent.get", json!({"agent":"setup"}));
    let send = |event: &str| {
        let payload = json!({"hook_event_name":event,"session_id":"fixture-session",
            "cwd":"/untrusted","last_assistant_message":"not a turn reply",
            "tool_input":{"path":"/untrusted/receipt.rs","command":"never-retain-command"},
            "private":"never-retain-value"});
        let (status, out) = hook(&sock, pane, "bob", event, payload.to_string().as_bytes());
        assert_eq!(status, 0, "{out}");
    };
    for event in ["SessionStart", "PreCompact", "PostCompact", "SessionEnd"] {
        send(event);
        let snapshot = state();
        assert_eq!(snapshot["lifecycle_state"], "unknown", "{snapshot}");
        assert_ne!(snapshot["submission_settled"], true);
    }
    let task = ok(
        &rt,
        "agent.task",
        json!({"to":"setup", "task":"never type this",
        "access":"read", "delivery_timeout_secs":1}),
    );
    let wait = ok(
        &rt,
        "agent.await",
        json!({"tasks":[task["task"]], "timeout_ms":10_000}),
    );
    assert_eq!(wait["done"][0]["status"], "undelivered", "{wait}");
    let screen = ok(&rt, "agent.read", json!({"agent":"setup"}));
    assert!(!screen["text"].as_str().unwrap().contains("received"));
    send("PostToolUse");
    assert_eq!(state()["lifecycle_state"], "working");
    send("SessionEnd");
    assert_eq!(state()["lifecycle_state"], "working");
    assert_ne!(state()["submission_settled"], true);
    send("Undeclared");
    let timeline = ok(
        &rt,
        "run.timeline",
        json!({"run_id":target["run_id"],"limit":128}),
    );
    let receipts = timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "path_receipt" && row["source"] == "reported")
        .collect::<Vec<_>>();
    for name in ["SessionStart", "PostToolUse", "SessionEnd"] {
        let claim = receipts
            .iter()
            .find(|row| row["data"]["event"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {receipts:?}"));
        assert!(claim["data"]["generation"].is_null(), "{claim}");
        assert_eq!(claim["data"]["paths"][0]["path"], "/untrusted");
        assert_eq!(claim["data"]["paths"][1]["path"], "/untrusted/receipt.rs");
    }
    for absent in [
        "Undeclared",
        "never-retain-command",
        "never-retain-value",
        "not a turn reply",
    ] {
        assert!(!timeline.to_string().contains(absent), "{timeline}");
    }
}

#[test]
fn two_kinds_sharing_a_settings_file_keep_each_others_hooks() {
    let r = Runtime::new();
    let dir = settings_dir("shared");
    let eta = json!({
        "settings": [dir, "hooks.json"],
        "events": [{"event": "Start", "report": "working"}, {"event": "Tell", "report": "hook"}],
    });
    let m = json!({"version": 1, "kinds": {
        "zeta": {"command": [GONE], "hooks": profile(&dir)},
        "eta": {"command": [GONE], "hooks": eta},
    }});
    ok(&r, "agent.manifest_load", json!({"json": m.to_string()}));
    let file = home().join(&dir).join("hooks.json");
    let read = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
    let edit = |kind: &str, install: bool| {
        let action = if install {
            "hooks.install"
        } else {
            "hooks.uninstall"
        };
        ok(&r, action, json!({"agent": kind, "confirm": true}))
    };
    edit("zeta", true);
    edit("eta", true);
    let both = read();
    assert!(both["hooks"]["Begin"].is_array(), "{both}");
    let eta_part = |d: &Value| (d["hooks"]["Start"].clone(), d["hooks"]["Tell"].clone());
    assert!(
        eta_part(&both)
            .0
            .to_string()
            .contains("agent report working"),
        "{both}"
    );
    // Both report `working` with the same command text, on different events.
    assert_eq!(edit("zeta", true)["would_change"], false);
    assert_eq!(read(), both);
    assert_eq!(edit("zeta", false)["applied"], true);
    let after = read();
    assert_eq!(eta_part(&after), eta_part(&both));
    for event in ["Begin", "Ask", "Done", "Sub"] {
        assert!(after["hooks"].get(event).is_none(), "{event}: {after}");
    }
    assert_eq!(edit("eta", true)["would_change"], false);
    edit("eta", false);
    assert_eq!(read(), json!({}));
}

#[test]
fn two_kinds_installing_the_same_handler_share_it_until_the_last_uninstalls() {
    for (round, first_out) in ["zeta", "eta"].into_iter().enumerate() {
        let r = Runtime::new();
        let dir = settings_dir(&format!("overlap{round}"));
        // Both report `working` on `Begin`: the same command for the same event.
        let eta = json!({
            "settings": [dir, "hooks.json"],
            "events": [{"event": "Begin", "report": "working"}, {"event": "Tell", "report": "hook"}],
        });
        let m = json!({"version": 1, "kinds": {
            "zeta": {"command": [GONE], "hooks": profile(&dir)},
            "eta": {"command": [GONE], "hooks": eta},
        }});
        ok(&r, "agent.manifest_load", json!({"json": m.to_string()}));
        let file = home().join(&dir).join("hooks.json");
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
        let edit =
            |kind: &str, action: &str| ok(&r, action, json!({"agent": kind, "confirm": true}));
        let has = |v: &Value, event: &str, action: &str| {
            v["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["event"] == event && c["action"] == action)
        };
        edit("zeta", "hooks.install");
        let second = edit("eta", "hooks.install");
        assert!(has(&second, "Begin", "shared"), "{second}");
        assert!(second.get("kept_user_entries").is_none(), "{second}");
        let both = read();
        assert_eq!(
            both["hooks"]["Begin"].as_array().unwrap().len(),
            1,
            "{both}"
        );
        let last = if first_out == "zeta" { "eta" } else { "zeta" };
        let out = edit(first_out, "hooks.uninstall");
        assert!(has(&out, "Begin", "released"), "{out}");
        assert_eq!(
            read()["hooks"]["Begin"],
            both["hooks"]["Begin"],
            "{first_out} uninstalled; {last} still uses it"
        );
        assert_eq!(edit(last, "hooks.install")["would_change"], false);
        edit(last, "hooks.uninstall");
        assert_eq!(read(), json!({}));
    }
}

#[test]
fn profile_hook_install_checks_the_proposed_json_byte_limit() {
    let r = Runtime::new();
    let dir = settings_dir("output-limit");
    load_zeta(&r, profile(&dir)).unwrap();
    let file = home().join(dir).join("hooks.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let args = json!({"agent": "zeta", "confirm": true});
    let limit = 4 * 1024 * 1024_usize;
    let settings = |room| format!(r#"{{"padding":"{}"}}"#, "x".repeat(limit - room - 14));
    let too_large = settings(1);
    std::fs::write(&file, &too_large).unwrap();
    assert_eq!(code(&r, "hooks.install", args.clone()), "refused");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), too_large);
    assert!(!file.with_extension("json.before-seyal").exists());

    let fits = settings(8192);
    std::fs::write(&file, &fits).unwrap();
    assert_eq!(ok(&r, "hooks.install", args.clone())["applied"], true);
    assert!(std::fs::metadata(&file).unwrap().len() <= limit as u64);
    assert_eq!(ok(&r, "hooks.uninstall", args)["applied"], true);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), fits);
}

#[test]
fn marker_text_alone_does_not_own_a_profile_command() {
    let r = Runtime::new();
    let dir = settings_dir("marker");
    load_zeta(&r, profile(&dir)).unwrap();
    let file = home().join(&dir).join("hooks.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let theirs = json!({"type":"command","command":"echo mine # seyal-report # seyal-hook"});
    let args = json!({"agent": "zeta", "confirm": true});
    ok(&r, "hooks.install", args.clone());
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    doc["hooks"]["Done"][0]["hooks"]
        .as_array_mut()
        .unwrap()
        .push(theirs.clone());
    let mixed = doc.to_string();
    let edited_group = doc["hooks"]["Done"][0].clone();
    std::fs::write(&file, &mixed).unwrap();
    assert_eq!(ok(&r, "hooks.install", args.clone())["applied"], false);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), mixed);
    ok(&r, "hooks.uninstall", args.clone());
    let after: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(after, json!({"hooks":{"Done":[edited_group]}}));

    let malformed = r#"{"hooks":{"Foreign":false}}"#;
    std::fs::write(&file, malformed).unwrap();
    assert_eq!(code(&r, "hooks.install", args), "refused");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), malformed);
}

#[test]
fn a_kind_without_a_profile_has_no_installer() {
    let r = Runtime::new();
    // Launch-only built-in, a kind nobody declared, and a declared one with no `hooks`.
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {"zeta": {"command": [GONE]}}}).to_string()}),
    );
    for k in [seyal_core::agents::manifest::GENERIC, "nope", "zeta"] {
        assert_eq!(
            code(&r, "hooks.install", json!({"agent": k, "confirm": true})),
            "invalid_params",
            "{k}"
        );
    }
}

#[test]
fn a_hook_profile_is_validated_and_a_bad_one_never_replaces_the_active_manifest() {
    let r = Runtime::new();
    let before = ok(&r, "agent.manifest", json!({}))["sha256"].clone();
    let base = || profile(&settings_dir("bad"));
    let with = |f: &dyn Fn(&mut Value)| {
        let mut p = base();
        f(&mut p);
        p
    };
    let many: Vec<Value> = (0..33)
        .map(|i| json!({"event": format!("E{i}"), "report": "working"}))
        .collect();
    let rules: Vec<Value> = (0..65)
        .map(|_| json!({"event": "Ask", "out": {"state": "working"}}))
        .collect();
    let bad = [
        with(&|p| p["settings"] = json!([])),
        with(&|p| p["settings"] = json!(["..", "x"])),
        with(&|p| p["settings"] = json!([".zeta/x", "hooks.json"])),
        with(&|p| p["settings"] = json!(["a", "b", "c", "d", "e"])),
        with(&|p| p["events"] = json!(many.clone())),
        with(&|p| p["events"] = json!([])),
        with(&|p| p["events"][0]["report"] = json!("shell $(id)")),
        with(&|p| p["events"][1]["event"] = json!("As k; id")),
        with(&|p| p["events"][2]["event"] = json!("Ask")),
        with(&|p| p["rules"] = json!(rules.clone())),
        // A rule for an event that does not run the mapper, or for none of the declared events.
        with(&|p| p["rules"][0]["event"] = json!("Begin")),
        with(&|p| p["rules"][0]["event"] = json!("Elsewhere")),
        with(&|p| p["rules"][0]["when"]["field"] = json!("a b")),
        with(&|p| p["rules"][0]["when"]["values"] = json!([])),
        with(&|p| p["rules"][0]["out"]["detail"] = json!("x;y")),
        with(&|p| p["rules"][0]["out"]["wait"] = json!("background")),
        with(&|p| p["rules"][2]["out"] = json!({"state": "failed", "fields": []})),
    ];
    for (i, p) in bad.into_iter().enumerate() {
        let e = load_zeta(&r, p.clone()).expect_err(&format!("case {i}: {p}"));
        assert!(e.starts_with("invalid_manifest"), "case {i}: {e}");
    }
    assert_eq!(ok(&r, "agent.manifest", json!({}))["sha256"], before);
    // The good one loads.
    load_zeta(&r, base()).unwrap();
}

#[test]
fn only_an_approver_may_change_what_hooks_an_existing_kind_installs() {
    use seyal_core::access::{Caller, with_caller};
    let r = Runtime::new();
    let mut tuner = Caller::full();
    tuner.scopes.retain(|s| s != "approve");
    let load = |m: Value| {
        with_caller(Some(tuner.clone()), || {
            r.call("agent.manifest_load", json!({"json": m.to_string()}))
        })
    };
    let hooks = |dir: &str| json!({"version": 1, "kinds": {"zeta": {"command": [GONE], "hooks": profile(dir)}}});
    // Adding a kind with a hook profile needs approval like changing one.
    assert_eq!(load(hooks(&settings_dir("a"))).unwrap_err().code, "denied");
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": hooks(&settings_dir("a")).to_string()}),
    );
    // Pointing an existing kind's installer at another file, or removing it, does not.
    assert_eq!(load(hooks(&settings_dir("b"))).unwrap_err().code, "denied");
    let none = json!({"version": 1, "kinds": {"zeta": {"command": [GONE]}}});
    assert_eq!(load(none).unwrap_err().code, "denied");
    // A built-in kind's hook profile is protected the same way.
    let claude = json!({"version": 1, "kinds": {"claude": {"hooks": profile(&settings_dir("c"))}}});
    assert_eq!(load(claude.clone()).unwrap_err().code, "denied");
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": claude.to_string()}),
    );
}

#[test]
fn a_reported_hook_event_maps_by_the_kinds_profile() {
    let r = Runtime::new();
    load_zeta(&r, profile(&settings_dir("map"))).unwrap();
    let pane = new_pane(&r);
    let state = |name: &str| ok(&r, "agent.get", json!({"agent": name}));

    // A permission ask blocks with an approval wait naming the tool field.
    let rep = hook_report(
        &r,
        &pane,
        "zeta",
        "Ask",
        json!({"ask_type": "permission", "tool": "Bash", "tool_input": {"command": "dangerous-command"}}),
    );
    let name = rep["agent"].as_str().unwrap().to_owned();
    let a = state(&name);
    assert_eq!(a["state"], "blocked", "{a}");
    assert_eq!(a["wait"]["kind"], "approval");
    assert_eq!(a["wait"]["detail"], "Bash");
    assert_eq!(a["wait"]["confidence"], "high");
    // The tool input was never a field a rule names, so it is nowhere in the agent's record.
    assert!(!a.to_string().contains("dangerous-command"), "{a}");

    // A question is an input wait.
    hook_report(&r, &pane, "zeta", "Ask", json!({"ask_type": "question"}));
    assert_eq!(state(&name)["wait"]["kind"], "input");

    // A value no rule selects, and an event with no rule, change nothing.
    for (event, fields) in [
        ("Ask", json!({"ask_type": "chatter"})),
        ("Nothing", json!({})),
    ] {
        let r2 = hook_report(&r, &pane, "zeta", event, fields);
        assert_eq!(r2["mapped"], false, "{event}: {r2}");
        assert_eq!(state(&name)["wait"]["kind"], "input");
    }

    // Done is idle; the named field is what the agent said, and live background jobs are a wait.
    hook_report(
        &r,
        &pane,
        "zeta",
        "Done",
        json!({"final": "all 3 files changed", "jobs": [{"type": "build", "status": "running", "description": "make"}]}),
    );
    let a = state(&name);
    assert_eq!(a["state"], "idle", "{a}");
    assert_eq!(a["wait"]["kind"], "background");
    assert_eq!(a["wait"]["background"]["count"], 1);
    let got = ok(
        &r,
        "thread.get",
        json!({"agent": name, "role": "reply", "limit": 1}),
    );
    assert_eq!(got["entries"][0]["text"], "all 3 files changed", "{got}");

    // Plain idle once nothing runs.
    hook_report(&r, &pane, "zeta", "Done", json!({"jobs": []}));
    let a = state(&name);
    assert_eq!(a["state"], "idle");
    assert!(a["wait"].is_null(), "{a}");

    // A kind with no profile maps nothing and says so.
    for k in [seyal_core::agents::manifest::GENERIC, "nope"] {
        let e = r
            .call(
                "pane.report",
                json!({"pane": pane, "hook": {"kind": k, "event": "Done", "fields": {}}}),
            )
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{k}");
    }
}

#[test]
fn the_forwarded_fields_are_bounded() {
    let r = Runtime::new();
    load_zeta(&r, profile(&settings_dir("bound"))).unwrap();
    let pane = new_pane(&r);
    // Long text is cut, and a long task list is cut to 32 running entries.
    let jobs = vec![json!({"type": "t", "status": "running", "extra": "dropped"}); 500];
    let rep = hook_report(
        &r,
        &pane,
        "zeta",
        "Done",
        json!({"final": "y".repeat(60_000), "jobs": jobs}),
    );
    let name = rep["agent"].as_str().unwrap().to_owned();
    let got = ok(
        &r,
        "thread.get",
        json!({"agent": name, "role": "reply", "limit": 1}),
    );
    let text = got["entries"][0]["text"].as_str().unwrap();
    assert!(
        text.len() > 1000 && text.len() <= 8192 + 64,
        "bounded: {}",
        text.len()
    );
    let a = ok(&r, "agent.get", json!({"agent": name}));
    assert_eq!(a["wait"]["background"]["count"], 32, "{a}");
    // Finished jobs listed first do not hide one still running.
    let mut jobs: Vec<Value> = (0..100)
        .map(|_| json!({"type": "t", "status": "completed"}))
        .collect();
    jobs.push(json!({"type": "watch", "status": "running", "description": "watcher"}));
    hook_report(&r, &pane, "zeta", "Done", json!({"jobs": jobs}));
    let a = ok(&r, "agent.get", json!({"agent": name}));
    assert_eq!(
        (
            a["wait"]["background"]["count"].as_u64(),
            a["wait"]["detail"].as_str()
        ),
        (Some(1), Some("watcher")),
        "{a}"
    );
    // The fields a rule reads are read wherever they are, however many others come first.
    let mut many = serde_json::Map::new();
    for i in 0..100 {
        many.insert(format!("a{i:03}"), json!("x"));
    }
    many.insert("ask_type".into(), json!("permission"));
    many.insert("tool".into(), json!("Late"));
    hook_report(&r, &pane, "zeta", "Ask", Value::Object(many));
    let a = ok(&r, "agent.get", json!({"agent": name}));
    assert_eq!(
        (a["state"].as_str(), a["wait"]["detail"].as_str()),
        (Some("blocked"), Some("Late")),
        "{a}"
    );
}

fn start() -> (Arc<Runtime>, PathBuf) {
    let sock = common::unique_socket(&format!("z{:x}", std::process::id()));
    let rt = Runtime::new();
    let (r, s) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve(r, &s).unwrap());
    common::wait_ready(&sock);
    (rt, sock)
}

/// `seyalctl agent hook <kind> <event>` with `stdin`, as the agent's hook in `pane` runs it.
fn hook(sock: &PathBuf, pane: &str, kind: &str, event: &str, stdin: &[u8]) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", sock)
        .env("SEYAL_PANE", pane)
        .env("SEYAL_PANE_CHANNEL", seyal_client::channel::DIR)
        .env_remove("SEYAL_SESSION")
        .env_remove("SEYAL_PANE_TOKEN")
        .env_remove("SEYAL_TOKEN")
        .args(["agent", "hook", kind, event])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let bytes = stdin.to_vec();
    let writer = thread::spawn(move || {
        let _ = input.write_all(&bytes);
    });
    let out = child.wait_with_output().unwrap();
    let _ = writer.join();
    (
        out.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[test]
fn the_hook_command_forwards_a_manifest_kinds_event_to_the_daemon() {
    let (rt, sock) = start();
    load_zeta(&rt, profile(&settings_dir("ctl"))).unwrap();
    let pane = new_pane(&rt);
    let payload = json!({"ask_type": "permission", "tool": "Edit"}).to_string();
    let (c, out) = hook(&sock, &pane, "zeta", "Ask", payload.as_bytes());
    assert_eq!(c, 0, "{out}");
    let agents = ok(&rt, "agent.list", json!({}));
    let a = agents["items"]
        .as_array()
        .or_else(|| agents.as_array())
        .unwrap()
        .iter()
        .find(|a| a["pane"] == pane)
        .cloned()
        .unwrap();
    let a = ok(&rt, "agent.get", json!({"agent": a["agent"]}));
    assert_eq!(
        (a["state"].as_str(), a["wait"]["detail"].as_str()),
        (Some("blocked"), Some("Edit")),
        "{a}"
    );
    // An event with no rule exits 0 and changes nothing; a kind nobody declared is refused.
    assert_eq!(hook(&sock, &pane, "zeta", "Nothing", b"{}").0, 0);
    assert_ne!(hook(&sock, &pane, "nope", "Done", b"{}").0, 0);
    // A built-in kind is mapped by the daemon too, with its profile in the active manifest.
    let (c, out) = hook(&sock, &pane, "claude", "Stop", b"{}");
    assert_eq!(c, 0, "{out}");
}

#[test]
fn permission_weakening_and_defaults_require_approve_scope() {
    use seyal_core::access::{Caller, with_caller};
    let r = Runtime::new();
    let original = json!({"version": 1, "kinds": {"zeta": {
        "command": [GONE],
        "permissions": [{"name":"default", "args":[]}, {"name":"weak", "args":["--unsafe"], "weakens":true}],
        "default_permission": "default"
    }}});
    ok(
        &r,
        "agent.manifest_load",
        json!({"json":original.to_string()}),
    );
    let mut tuner = Caller::full();
    tuner.scopes.retain(|s| s != "approve");
    let mut weakening = original.clone();
    weakening["kinds"]["zeta"]["permissions"][1]["weakens"] = json!(false);
    let mut default = original;
    default["kinds"]["zeta"]["default_permission"] = json!("weak");
    for modified in [weakening, default] {
        let error = with_caller(Some(tuner.clone()), || {
            r.call("agent.manifest_load", json!({"json": modified.to_string()}))
        })
        .unwrap_err();
        assert_eq!(error.code, "denied");
    }
}

#[test]
fn legacy_hook_install_checks_the_proposed_json_and_toml_byte_limits() {
    let dir = home().join(settings_dir("legacy-limits"));
    std::fs::create_dir_all(&dir).unwrap();
    let rt = Runtime::with_state(Some(dir.join("state.json")));
    for (kind, name, limit) in [
        ("claude", "limit.json", 4 * 1024 * 1024_usize),
        ("codex", "limit.toml", 1024 * 1024),
    ] {
        let file = dir.join(name);
        let args = json!({"kind": kind, "path": file, "confirm": true});
        let settings = |room| {
            if kind == "claude" {
                format!(r#"{{"padding":"{}"}}"#, "x".repeat(limit - room - 14))
            } else {
                format!("#{}\n", "x".repeat(limit - room - 2))
            }
        };
        let too_large = settings(1);
        std::fs::write(&file, &too_large).unwrap();
        assert_eq!(
            code(&rt, "integration.hook_install", args.clone()),
            "refused"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), too_large);
        assert!(!dir.join(format!("{name}.seyal.bak")).exists());

        if kind == "claude" {
            let empty = format!("{{{}}}", " ".repeat(limit - 3));
            std::fs::write(&file, &empty).unwrap();
            assert_eq!(
                code(&rt, "integration.hook_install", args.clone()),
                "refused"
            );
            assert_eq!(std::fs::read_to_string(&file).unwrap(), empty);
            assert!(!dir.join(format!("{name}.seyal.bak")).exists());
        }

        let fits = settings(8192);
        std::fs::write(&file, &fits).unwrap();
        assert_eq!(
            rt.call("integration.hook_install", args.clone()).unwrap()["applied"],
            true
        );
        assert!(std::fs::metadata(&file).unwrap().len() <= limit as u64);
        let mut uninstall = args;
        uninstall["op"] = json!("uninstall");
        assert_eq!(
            rt.call("integration.hook_install", uninstall).unwrap()["applied"],
            true
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), fits);
    }
}

// AGT-019 (codex TOML)
#[test]
fn toml_hook_install_is_a_managed_block_and_never_shadows_user_notify() {
    let d = home().join(settings_dir("legacy-toml"));
    std::fs::create_dir_all(&d).unwrap();
    let rt = Runtime::with_state(Some(d.join("state.json")));
    let f = d.join("config.toml");
    let original = "\r\n\r\nmodel = \"x\"\r\n\r\n[tui]\r\nfoo = 1";
    std::fs::write(&f, original).unwrap();
    let args = json!({"kind": "codex", "path": f.to_str().unwrap()});
    let dry = rt.call("integration.hook_install", args.clone()).unwrap();
    assert_eq!(dry["applied"], false);
    assert_eq!(dry["would_change"], true);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), original);
    let mut go = args.clone();
    go["confirm"] = json!(true);
    rt.call("integration.hook_install", go.clone()).unwrap();
    let once = std::fs::read_to_string(&f).unwrap();
    assert!(
        once.starts_with("# seyal-managed:begin\nnotify = ["),
        "{once}"
    );
    assert!(once.ends_with(original));
    let again = rt.call("integration.hook_install", go.clone()).unwrap();
    assert_eq!(again["applied"], false, "idempotent");
    assert_eq!(once, std::fs::read_to_string(&f).unwrap());
    assert!(d.join("config.toml.seyal.bak").exists());
    let mut un = go.clone();
    un["op"] = json!("uninstall");
    rt.call("integration.hook_install", un.clone()).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), original);
    assert_eq!(
        rt.call("integration.hook_install", un.clone()).unwrap()["applied"],
        false
    );
    let embedded = format!(
        "example = '''\n{}'''\n",
        once.strip_suffix(original).unwrap()
    );
    std::fs::write(&f, &embedded).unwrap();
    assert_eq!(
        rt.call("integration.hook_install", un.clone()).unwrap()["applied"],
        false
    );
    assert_eq!(std::fs::read_to_string(&f).unwrap(), embedded);

    // A manually pasted copy matches the installer bytes but has no ownership record.
    std::fs::write(&f, &once).unwrap();
    let mut preview = un.clone();
    preview["confirm"] = json!(false);
    for request in [preview, go.clone(), un.clone()] {
        let kept = rt.call("integration.hook_install", request).unwrap();
        assert_eq!(kept["would_change"], false, "{kept}");
        assert_eq!(kept["kept_user_entries"][0]["key"], "notify", "{kept}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), once);
    }

    let edited = once.replacen("/bin/sh", "/bin/true", 1);
    std::fs::write(&f, &edited).unwrap();
    assert_eq!(code(&rt, "integration.hook_install", un), "refused");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), edited);

    // A quoted root key is still a notify entry.
    std::fs::write(&f, "\"notify\" = [\"/bin/true\"]\n").unwrap();
    assert_eq!(code(&rt, "integration.hook_install", go.clone()), "refused");
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "\"notify\" = [\"/bin/true\"]\n"
    );
    // damaged block is refused untouched; wrong extension is invalid
    std::fs::write(&f, "# seyal-managed:begin\nnotify = []\n").unwrap();
    assert_eq!(code(&rt, "integration.hook_install", go.clone()), "refused");
    let mut bad = go;
    bad["path"] = json!(d.join("c.json").to_str().unwrap());
    assert_eq!(code(&rt, "integration.hook_install", bad), "invalid_params");
}

fn agent_of(rt: &Arc<Runtime>, pane: &str) -> Value {
    let agents = ok(rt, "agent.list", json!({}));
    let a = agents["items"]
        .as_array()
        .or_else(|| agents.as_array())
        .unwrap()
        .iter()
        .find(|a| a["pane"] == pane)
        .cloned()
        .unwrap();
    ok(rt, "agent.get", json!({"agent": a["agent"]}))
}

#[test]
fn a_stock_kinds_hook_override_flows_through_install_and_report_intake() {
    let (rt, sock) = start();
    let dir = settings_dir("stock");
    // An override of a stock kind: its own settings file, an event and a field mapping the
    // shipped profile does not have.
    let hooks = json!({
        "settings": [dir, "hooks.json"],
        "events": [{"event": "Ask", "report": "hook"}],
        "rules": [{"event": "Ask", "when": {"field": "ask_type", "values": ["permission"]},
                   "out": {"state": "blocked", "wait": "approval", "detail": "tool"}}],
    });
    let m = json!({"version": 1, "kinds": {"claude": {"command": [GONE], "hooks": hooks}}});
    ok(&rt, "agent.manifest_load", json!({"json": m.to_string()}));
    let file = home().join(&dir).join("hooks.json");
    ok(
        &rt,
        "hooks.install",
        json!({"agent": "claude", "confirm": true}),
    );
    let doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert!(
        doc["hooks"]["Ask"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("agent hook claude Ask"),
        "{doc}"
    );
    // The installed hook is run by the hook command, which reads the same override.
    let pane = new_pane(&rt);
    let payload = json!({"ask_type": "permission", "tool": "Edit"}).to_string();
    let (c, out) = hook(&sock, &pane, "claude", "Ask", payload.as_bytes());
    assert_eq!(c, 0, "{out}");
    let a = agent_of(&rt, &pane);
    assert_eq!(
        (a["state"].as_str(), a["wait"]["detail"].as_str()),
        (Some("blocked"), Some("Edit")),
        "{a}"
    );
    // The shipped mapping of an event the override dropped no longer applies.
    let (c, out) = hook(&sock, &pane, "claude", "UserPromptSubmit", b"{}");
    assert_eq!(c, 0, "{out}");
    assert_eq!(agent_of(&rt, &pane)["state"], "blocked");
    ok(
        &rt,
        "hooks.uninstall",
        json!({"agent": "claude", "confirm": true}),
    );
}

#[test]
fn a_large_hook_payload_still_delivers_its_state() {
    let (rt, sock) = start();
    load_zeta(&rt, profile(&settings_dir("large"))).unwrap();
    let pane = new_pane(&rt);
    // Thirty fields of 8 KiB the rule never reads, around the two it does: far over one 64 KiB
    // control frame, so the hook process keeps what the profile reads and fills the rest.
    let mut fields = serde_json::Map::new();
    for i in 0..30 {
        fields.insert(format!("z{i:02}"), json!("q".repeat(8000)));
    }
    fields.insert("ask_type".into(), json!("permission"));
    fields.insert("tool".into(), json!("Edit"));
    let payload = Value::Object(fields).to_string();
    assert!(payload.len() > 200 * 1024);
    let (c, out) = hook(&sock, &pane, "zeta", "Ask", payload.as_bytes());
    assert_eq!(c, 0, "{out}");
    let a = agent_of(&rt, &pane);
    assert_eq!(
        (a["state"].as_str(), a["wait"]["detail"].as_str()),
        (Some("blocked"), Some("Edit")),
        "{a}"
    );
}

#[test]
fn the_hook_command_keeps_what_a_rule_reads_past_the_forwarded_caps() {
    let (rt, sock) = start();
    load_zeta(&rt, profile(&settings_dir("caps"))).unwrap();
    let pane = new_pane(&rt);
    // Forty short fields that sort before the two the rule reads.
    let mut fields = serde_json::Map::new();
    for i in 0..40 {
        fields.insert(format!("a{i:02}"), json!("x"));
    }
    fields.insert("ask_type".into(), json!("permission"));
    fields.insert("tool".into(), json!("Edit"));
    let payload = Value::Object(fields).to_string();
    let (c, out) = hook(&sock, &pane, "zeta", "Ask", payload.as_bytes());
    assert_eq!(c, 0, "{out}");
    let a = agent_of(&rt, &pane);
    assert_eq!(
        (a["state"].as_str(), a["wait"]["detail"].as_str()),
        (Some("blocked"), Some("Edit")),
        "{a}"
    );
    // A stop listing many finished jobs before a running one is still background work.
    let mut jobs: Vec<Value> = (0..100)
        .map(|i| json!({"type": "build", "status": "completed", "description": format!("old {i}")}))
        .collect();
    jobs.push(json!({"type": "watch", "status": "running", "description": "watcher"}));
    let payload = json!({"jobs": jobs}).to_string();
    let (c, out) = hook(&sock, &pane, "zeta", "Done", payload.as_bytes());
    assert_eq!(c, 0, "{out}");
    let a = agent_of(&rt, &pane);
    assert_eq!(
        (
            a["state"].as_str(),
            a["wait"]["kind"].as_str(),
            a["wait"]["background"]["count"].as_u64()
        ),
        (Some("idle"), Some("background"), Some(1)),
        "{a}"
    );
}

#[test]
fn a_cut_hook_report_keeps_every_running_task() {
    let (rt, sock) = start();
    load_zeta(&rt, profile(&settings_dir("tasks-cut"))).unwrap();
    let pane = new_pane(&rt);
    // Control characters are escaped six bytes each: the list and the reply are far over one
    // control frame together, so the report must be cut.
    let wide = "\u{1}".repeat(256);
    let jobs: Vec<Value> = (0..32)
        .map(
            |_| json!({"type": "build", "status": "running", "description": wide, "summary": wide}),
        )
        .collect();
    let payload = json!({"jobs": jobs, "final": "\u{1}".repeat(8192)}).to_string();
    let (c, out) = hook(&sock, &pane, "zeta", "Done", payload.as_bytes());
    assert_eq!(c, 0, "{out}");
    let a = agent_of(&rt, &pane);
    assert_eq!(
        (
            a["state"].as_str(),
            a["wait"]["kind"].as_str(),
            a["wait"]["background"]["count"].as_u64()
        ),
        (Some("idle"), Some("background"), Some(32)),
        "{a}"
    );
}

#[test]
fn asking_what_an_event_needs_lists_the_fields_and_applies_nothing() {
    let r = Runtime::new();
    load_zeta(&r, profile(&settings_dir("needs"))).unwrap();
    let pane = new_pane(&r);
    let got = ok(
        &r,
        "pane.report",
        json!({"pane": pane, "hook": {"kind": "zeta", "event": "Ask", "needs": true}}),
    );
    assert_eq!(got["applied"], false);
    let mut names: Vec<String> = serde_json::from_value(got["needs"].clone()).unwrap();
    names.sort();
    // The rule's field, the profile's tool field, and the fixed receipt fields a declared event
    // may carry (paths, tool names, push refs): listed fields only, never typed text.
    assert_eq!(
        names,
        [
            "ask_type",
            "cwd",
            "file",
            "push_branch",
            "push_new",
            "push_old",
            "push_remote",
            "tool",
            "tool_input.path",
            "tool_name",
            "tool_use_id"
        ]
    );
    let mut compared: Vec<String> = serde_json::from_value(got["match"].clone()).unwrap();
    compared.sort();
    assert_eq!(compared, ["ask_type"]);
    assert_eq!(got["exact"], json!([]));
    assert_eq!(
        code(
            &r,
            "pane.report",
            json!({"pane": pane, "hook": {"kind": "nope", "event": "Ask", "needs": true}})
        ),
        "invalid_params"
    );
}

#[test]
fn a_fitted_report_from_a_replaced_hook_profile_is_refused_before_it_changes_anything() {
    let r = Runtime::new();
    let dir = settings_dir("rev");
    load_zeta(&r, profile(&dir)).unwrap();
    let pane = new_pane(&r);
    let probe = |r: &Arc<Runtime>| {
        ok(
            r,
            "pane.report",
            json!({"pane": pane, "hook": {"kind": "zeta", "event": "Ask", "needs": true}}),
        )["revision"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let first = probe(&r);
    // Another kind's load leaves zeta's revision alone.
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": json!({"version": 1,
        "kinds": {"eta": {"process_names": ["eta"]}}}).to_string()}),
    );
    assert_eq!(probe(&r), first);
    // Zeta's rules change: a question now waits for an approval.
    let mut changed = profile(&dir);
    changed["rules"][1]["out"] = json!({"state": "blocked", "wait": "approval"});
    load_zeta(&r, changed).unwrap();
    let second = probe(&r);
    assert_ne!(first, second);
    let fitted = |revision: &str| {
        json!({"pane": pane, "hook": {"kind": "zeta", "event": "Ask",
        "fields": {"ask_type": "question"}, "revision": revision}})
    };
    let e = r.call("pane.report", fitted(&first)).unwrap_err();
    assert_eq!(e.code, "hook_profile_changed", "{}", e.message);
    // Refused before anything changed: no agent was registered for the pane.
    let agents = ok(&r, "agent.list", json!({}));
    let listed = agents["items"]
        .as_array()
        .or_else(|| agents.as_array())
        .unwrap();
    assert!(!listed.iter().any(|a| a["pane"] == pane), "{agents}");
    // Fitted against the profile in effect: applied with the new rule.
    let name = ok(&r, "pane.report", fitted(&second))["agent"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": name}))["wait"]["kind"],
        "approval"
    );
    // A report sent whole carries no revision and maps as before.
    hook_report(
        &r,
        &pane,
        "zeta",
        "Ask",
        json!({"ask_type": "permission", "tool": "X"}),
    );
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": name}))["wait"]["detail"],
        "X"
    );
}

// ------------------------------------------------------------------ flat layout and plugin files

fn flat_profile(dir: &str) -> Value {
    let mut p = profile(dir);
    p["shape"] = json!("flat");
    p
}

#[test]
fn a_flat_hook_layout_installs_idempotently_next_to_the_users_entries_and_uninstalls_only_its_own()
{
    let r = Runtime::new();
    let dir = settings_dir("flat");
    load_zeta(&r, flat_profile(&dir)).unwrap();
    let file = home().join(&dir).join("hooks.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let theirs = json!({"version": 1, "hooks": {"Done": [{"type": "command", "bash": "echo mine", "timeoutSec": 5}]}});
    let original = serde_json::to_string(&theirs).unwrap();
    std::fs::write(&file, &original).unwrap();
    let backup = file.with_extension("json.before-seyal");

    // A dry run shows the change and writes nothing.
    let d = ok(&r, "hooks.install", json!({"agent": "zeta"}));
    assert_eq!(
        (&d["would_change"], &d["applied"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert!(!backup.exists());

    let w = ok(
        &r,
        "hooks.install",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(w["applied"], true, "{w}");
    assert_eq!(
        std::fs::read_to_string(&backup).unwrap(),
        original,
        "backup on first edit"
    );
    let doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(doc["version"], 1);
    let bash = |event: &str, at: usize| {
        doc["hooks"][event][at]["bash"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    assert_eq!(bash("Done", 0), "echo mine");
    assert_eq!(doc["hooks"]["Done"][0]["timeoutSec"], 5);
    assert!(bash("Done", 1).contains("agent hook zeta Done"), "{doc}");
    assert!(bash("Begin", 0).contains("agent report working"), "{doc}");
    assert_eq!(doc["hooks"]["Begin"][0]["type"], "command");
    assert!(
        doc["hooks"]["Begin"][0].get("hooks").is_none(),
        "an entry is the handler: {doc}"
    );

    // Again: nothing to do.
    let again = ok(
        &r,
        "hooks.install",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(
        (&again["would_change"], &again["applied"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);

    // Uninstalling removes our entries and the events we created; the user's stay.
    let un = ok(
        &r,
        "hooks.uninstall",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(un["applied"], true, "{un}");
    let after: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(after, theirs);

    // A symlink in place of the file is refused, and nothing is written through it.
    let target = home().join(&dir).join("elsewhere.json");
    std::fs::write(&target, "{}").unwrap();
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&target, &file).unwrap();
    assert_eq!(
        code(
            &r,
            "hooks.install",
            json!({"agent": "zeta", "confirm": true})
        ),
        "refused"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "{}");
    std::fs::remove_file(&file).unwrap();

    // A handler whose command is not text is refused, as in the nested layout.
    std::fs::write(&file, r#"{"hooks":{"Done":[{"type":"command","bash":5}]}}"#).unwrap();
    assert_eq!(
        code(
            &r,
            "hooks.install",
            json!({"agent": "zeta", "confirm": true})
        ),
        "refused"
    );
}

fn plugin_profile(dir: &str, text: &str) -> Value {
    json!({
        "events": [{"event": "Begin", "report": "working"}, {"event": "Done", "report": "hook"}],
        "rules": [{"event": "Done", "out": {"state": "idle"}}],
        "plugin": {"path": [dir, "seyal.js"], "text": text},
    })
}

#[test]
fn a_plugin_file_is_owned_whole_installed_idempotently_and_never_taken_over() {
    let r = Runtime::new();
    let dir = settings_dir("plugin");
    let text = "// installed by seyal\nexport default () => ({});\n";
    load_zeta(&r, plugin_profile(&dir, text)).unwrap();
    let file = home().join(&dir).join("seyal.js");
    let backup = file.with_extension("js.before-seyal");

    // A dry run shows the file and writes nothing, not even its folder.
    let d = ok(&r, "hooks.install", json!({"agent": "zeta"}));
    assert_eq!(
        (&d["would_change"], &d["applied"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(d["changes"][0]["action"], "added", "{d}");
    assert!(!file.exists() && !file.parent().unwrap().exists());

    let w = ok(
        &r,
        "hooks.install",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(w["applied"], true, "{w}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    let again = ok(
        &r,
        "hooks.install",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(
        (&again["would_change"], &again["applied"]),
        (&json!(false), &json!(false))
    );

    // A new text of ours replaces the old one, which is kept once as the backup.
    load_zeta(&r, plugin_profile(&dir, "// version two\n")).unwrap();
    let up = ok(
        &r,
        "hooks.install",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(
        (up["changes"][0]["action"].as_str(), up["applied"].as_bool()),
        (Some("updated"), Some(true)),
        "{up}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "// version two\n");
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), text);

    // Uninstalling deletes the file; doing it again changes nothing.
    let un = ok(
        &r,
        "hooks.uninstall",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(
        (un["changes"][0]["action"].as_str(), un["applied"].as_bool()),
        (Some("removed"), Some(true)),
        "{un}"
    );
    assert!(!file.exists());
    let none = ok(
        &r,
        "hooks.uninstall",
        json!({"agent": "zeta", "confirm": true}),
    );
    assert_eq!(none["would_change"], false);

    // A file whose content is not ours is neither overwritten nor deleted.
    std::fs::write(&file, "// my own plugin\n").unwrap();
    for (m, shown) in [
        ("hooks.install", "overwrite"),
        ("hooks.uninstall", "delete"),
    ] {
        let e = r
            .call(m, json!({"agent": "zeta", "confirm": true}))
            .unwrap_err();
        assert_eq!(e.code, "refused", "{m}");
        assert!(e.message.contains(shown), "{}", e.message);
        assert_eq!(
            code(&r, m, json!({"agent": "zeta"})),
            "refused",
            "{m} dry run"
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "// my own plugin\n"
        );
    }

    // The file we installed and then edited by hand is theirs now too.
    std::fs::remove_file(&file).unwrap();
    load_zeta(&r, plugin_profile(&dir, text)).unwrap();
    ok(
        &r,
        "hooks.install",
        json!({"agent": "zeta", "confirm": true}),
    );
    std::fs::write(&file, format!("{text}// edited\n")).unwrap();
    assert_eq!(
        code(
            &r,
            "hooks.uninstall",
            json!({"agent": "zeta", "confirm": true})
        ),
        "refused"
    );
    assert!(file.exists());
    std::fs::remove_file(&file).unwrap();

    // A symlink in the file's place is refused and its target is never written.
    let target = home().join(&dir).join("target.js");
    std::fs::write(&target, "// target\n").unwrap();
    std::os::unix::fs::symlink(&target, &file).unwrap();
    assert_eq!(
        code(
            &r,
            "hooks.install",
            json!({"agent": "zeta", "confirm": true})
        ),
        "refused"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "// target\n");
}

#[test]
fn a_plugin_profile_is_validated_and_changing_its_text_needs_approval() {
    use seyal_core::access::{Caller, with_caller};
    let r = Runtime::new();
    let dir = settings_dir("plugin-rules");
    let bad = [
        // Neither a settings file nor a plugin, or both, or a plugin with no path or text.
        json!({"events": [{"event": "Begin", "report": "working"}]}),
        {
            let mut p = plugin_profile(&dir, "x");
            p["settings"] = json!([&dir, "hooks.json"]);
            p
        },
        plugin_profile(&dir, ""),
        plugin_profile(&dir, &"x".repeat(12 * 1024 + 1)),
        {
            let mut p = plugin_profile(&dir, "x");
            p["plugin"]["path"] = json!(["..", "x.js"]);
            p
        },
    ];
    for (i, p) in bad.into_iter().enumerate() {
        let e = load_zeta(&r, p.clone()).expect_err(&format!("case {i}: {p}"));
        assert!(e.starts_with("invalid_manifest"), "case {i}: {e}");
    }
    load_zeta(&r, plugin_profile(&dir, "one")).unwrap();
    let mut tuner = Caller::full();
    tuner.scopes.retain(|s| s != "approve");
    let m = |text: &str| json!({"version": 1, "kinds": {"zeta": {"command": [GONE], "hooks": plugin_profile(&dir, text)}}});
    let denied = with_caller(Some(tuner), || {
        r.call("agent.manifest_load", json!({"json": m("two").to_string()}))
    });
    assert_eq!(
        denied.unwrap_err().code,
        "denied",
        "a new plugin text runs in the agent: approve"
    );
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": m("two").to_string()}),
    );
}

#[path = "agent_hooks_profile/background_native.rs"]
mod background_native;
#[path = "agent_hooks_profile/bundled.rs"]
mod bundled;
