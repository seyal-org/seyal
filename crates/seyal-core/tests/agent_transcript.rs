//! `thread.transcript` end to end in one runtime: where the path comes from (only the agent's own
//! hook, through `pane.report`), that no reply or listing ever shows it, and what a read returns.
//! Lineage (who may read whom) is in `agent_lineage.rs`; the file checks are unit tests in
//! `agents/transcript.rs`.
mod common;

use std::{path::PathBuf, sync::Arc};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn new_agent(r: &Arc<Runtime>, name: &str, kind: &str, provider_session: &str) -> String {
    let started = ok(
        r,
        "agent.start",
        json!({"name": name, "kind": kind, "placement": "tab",
            "argv": ["/bin/sh", "-c", "sleep 337"]}),
    );
    common::report_ok(
        r,
        json!({"agent": name, "state": "working", "provider_session": provider_session}),
    );
    started["pane"].as_str().unwrap().to_owned()
}

/// A claude-like transcript with the given assistant messages under the test HOME's
/// `~/.claude/projects`, and a line of other kinds around them.
fn transcript(name: &str, messages: &[&str]) -> String {
    let home = PathBuf::from(std::env::var_os("HOME").expect("tests/common sets HOME"));
    let dir = home.join(".claude/projects/census");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.jsonl"));
    let mut body = String::new();
    body.push_str(&json!({"message": {"role": "user", "content": "USERWORDS"}}).to_string());
    body.push('\n');
    for m in messages {
        body.push_str(
            &json!({"message": {"role": "assistant", "content": [
            {"type": "tool_use", "input": {"command": "TOOLINPUT"}},
            {"type": "text", "text": m}]}})
            .to_string(),
        );
        body.push('\n');
    }
    std::fs::write(&path, body).unwrap();
    path.to_str().unwrap().to_owned()
}

/// A claude `Stop` hook from `pane` carrying `path`; returns the pane's agent name.
fn stop_hook(r: &Arc<Runtime>, pane: &str, path: &str) -> String {
    ok(
        r,
        "pane.report",
        json!({"pane": pane, "hook": {"kind": "claude", "event": "Stop",
            "fields": {"transcript_path": path}}}),
    )["agent"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn export_runs_on_demand_in_the_bound_pane_directory() {
    use seyal_core::access::{Caller, with_caller};

    let runtime = Runtime::new();
    let work = common::unique_dir("transcript-export");
    let cli = work.join("export-fixture");
    common::write_program(
        &cli,
        br#"#!/bin/sh
test "$#" -eq 2 && test "$1" = export && test "$2" = observed-id || exit 3
test -z "${SEYAL_PANE_TOKEN+x}" || exit 4
test -f here || exit 5
printf x >> ran
cat result.json
"#,
    );
    std::fs::write(work.join("here"), "").unwrap();
    std::fs::write(
        work.join("result.json"),
        json!({"info": {"id": "observed-id"}, "messages": [
            {"role": "user", "content": "not the user prompt"},
            {"role": "assistant", "content": [
                {"type": "text", "text": "first"},
                {"type": "thinking", "text": "not thinking"},
                {"type": "tool_use", "text": "not tool data"}]},
            {"role": "assistant", "content": "second"}
        ]})
        .to_string(),
    )
    .unwrap();
    let manifest = json!({"version":1, "kinds": {"exportfixture": {
        "command":[cli], "hooks":{
            "settings":[".fixture","hooks.json"], "session_field":"sessionId",
            "events":[{"event":"Finished","report":"hook"}],
            "rules":[{"event":"Finished","out":{"state":"idle"}}]},
        "transcript": {
            "command":[cli,"export","{session}"], "messages_path":["messages"],
            "session_path":["info","id"],
            "select":{"path":["role"],"equals":"assistant"},
            "text":{"path":["content"],"item_types":["text"],"field":"text"}
        }
    }}});
    ok(
        &runtime,
        "agent.manifest_load",
        json!({"json":manifest.to_string()}),
    );
    let started = ok(
        &runtime,
        "agent.start",
        json!({"name":"export","kind":"exportfixture","placement":"tab","cwd":work,
               "argv":["sh","-c","exec sleep 60"]}),
    );
    let caller = Caller {
        scopes: vec!["read".into(), "input".into()],
        sessions: Some(vec![started["session"].as_str().unwrap().to_owned()]),
        panes: Some(vec![started["pane"].as_str().unwrap().to_owned()]),
        ..Caller::full()
    };
    let bind = |provider| {
        with_caller(Some(caller.clone()), || {
            ok(
                &runtime,
                "pane.report",
                json!({"pane":started["pane"],"hook":{
                "kind":"exportfixture","event":"Finished","fields":{"sessionId":provider}}}),
            )
        });
    };
    let read = |limit| {
        ok(
            &runtime,
            "thread.transcript",
            json!({"agent":"export","limit":limit}),
        )
    };
    common::report_ok(
        &runtime,
        json!({"agent":"export","state":"idle","provider_session":"observed-id"}),
    );
    assert_eq!(read(2)["available"], false);
    bind("--invalid");
    assert_eq!(read(2)["available"], false);
    bind("observed-id");
    assert!(!work.join("ran").exists());
    assert_eq!(
        read(2)["entries"],
        json!([{"text":"first"},{"text":"second"}])
    );
    common::report_ok(
        &runtime,
        json!({"agent":"export","state":"idle","provider_session":"observed-id"}),
    );
    assert_eq!(read(1)["entries"], json!([{"text":"second"}]));
    bind("--invalid");
    assert_eq!(read(1)["available"], false);
    bind("observed-id");
    bind("different-session");
    assert_eq!(read(1)["available"], false);
    assert_eq!(std::fs::read_to_string(work.join("ran")).unwrap(), "xx");
    ok(
        &runtime,
        "agent.close",
        json!({"agent":"export","confirm":true}),
    );
}

#[test]
fn a_hook_names_the_transcript_and_a_read_returns_assistant_text_without_the_path() {
    let r = Runtime::new();
    let pane = new_agent(&r, "hook", "claude", "hook");
    let path = transcript("hook", &["first", "second", "third"]);
    let agent = stop_hook(&r, &pane, &path);

    let got = ok(&r, "thread.transcript", json!({"agent": agent}));
    assert_eq!(got["available"], true, "{got}");
    assert_eq!(got["entries"], json!([{"text": "third"}]), "{got}");
    assert_eq!(got["source"], "transcript");
    assert_eq!(got["truncated"], false);
    let got = ok(
        &r,
        "thread.transcript",
        json!({"agent": agent, "limit": 20}),
    );
    assert_eq!(
        got["entries"],
        json!([{"text": "first"}, {"text": "second"}, {"text": "third"}])
    );
    // A limit past the maximum is clamped, not refused; a non-number is refused.
    ok(
        &r,
        "thread.transcript",
        json!({"agent": agent, "limit": 500}),
    );
    assert_eq!(
        r.call("thread.transcript", json!({"agent": agent, "limit": "x"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    // Only assistant text, and no path in any reply, listing or event.
    for v in [
        got,
        ok(&r, "agent.get", json!({"agent": agent})),
        ok(&r, "agent.list", json!({})),
        ok(&r, "thread.get", json!({"agent": agent})),
        ok(&r, "pane.report", json!({"pane": pane, "state": "idle"})),
    ] {
        let text = v.to_string();
        for banned in [
            "USERWORDS",
            "TOOLINPUT",
            ".jsonl",
            "transcript_path",
            "census",
        ] {
            assert!(!text.contains(banned), "{banned} in {text}");
        }
    }
    // An unknown agent is an error, not an empty answer.
    assert_eq!(
        r.call("thread.transcript", json!({"agent": "nobody"}))
            .unwrap_err()
            .code,
        "not_found"
    );
}

#[test]
fn only_the_agents_own_hook_can_name_a_transcript() {
    let r = Runtime::new();
    let pane = new_agent(&r, "only", "claude", "only");
    let path = transcript("only", &["mine"]);
    // A first report registers the pane's agent without any path.
    let agent = ok(&r, "pane.report", json!({"pane": pane, "state": "working"}))["agent"]
        .as_str()
        .unwrap()
        .to_owned();
    let none = |r: &Arc<Runtime>| {
        let got = ok(r, "thread.transcript", json!({"agent": agent}));
        assert_eq!(got["available"], false, "{got}");
        assert!(got.get("entries").is_none());
    };
    none(&r);
    // `agent.report` takes no path, whatever it is sent (an unknown field is ignored or refused).
    let _ = common::report_as(
        &r,
        json!({"agent": agent, "state": "idle", "transcript_path": path, "transcript": path}),
    );
    none(&r);
    // Neither does a caller's own parameter on the read.
    let refused = r
        .call(
            "thread.transcript",
            json!({"agent": agent, "path": path, "transcript_path": path}),
        )
        .expect_err("a path parameter");
    assert_eq!(refused.code, "invalid_params");
    let got = ok(&r, "thread.transcript", json!({"agent": agent}));
    assert_eq!(got["available"], false, "{got}");
    // A hook for a kind with no `transcript_field` (a launch-only kind) names nothing.
    let refusal = r
        .call(
            "pane.report",
            json!({"pane": pane, "hook": {"kind": seyal_core::agents::manifest::GENERIC,
            "event": "Stop", "fields": {"transcript_path": path}}}),
        )
        .unwrap_err();
    assert_eq!(refusal.code, "invalid_params");
    assert!(refusal.message.contains("no hook profile"));
    none(&r);
    // A path beside the state is no parameter of `pane.report` at all, for any kind.
    for kind in ["gemini", "claude"] {
        let refused = r
            .call(
                "pane.report",
                json!({"pane": pane, "state": "idle", "transcript": {"kind": kind, "path": path}}),
            )
            .expect_err("a top-level transcript");
        assert_eq!(refused.code, "invalid_params", "{kind}");
    }
    none(&r);
    // Only the agent's own hook payload names it.
    assert_eq!(stop_hook(&r, &pane, &path), agent);
    let got = ok(&r, "thread.transcript", json!({"agent": agent}));
    assert_eq!(got["entries"], json!([{"text": "mine"}]), "{got}");
}

#[test]
fn foreign_sessions_and_rejected_reports_cannot_replace_the_transcript() {
    let r = Runtime::new();
    let pane = new_agent(&r, "one", "claude", "one");
    let other = new_agent(&r, "two", "claude", "two");
    let own = transcript("one", &["from one"]);
    let foreign = transcript("two", &["from two"]);
    stop_hook(&r, &other, &foreign);

    let report = |path: &str, seq: u64, event: &str| {
        ok(
            &r,
            "pane.report",
            json!({"pane": pane, "seq": seq,
            "hook": {"kind": "claude", "event": event, "fields": {"transcript_path": path}}}),
        )
    };
    let read = || ok(&r, "thread.transcript", json!({"agent": "one"}));
    assert_eq!(report(&foreign, 1, "Stop")["applied"], true);
    assert_eq!(read()["available"], false);
    assert_eq!(report(&own, 2, "Stop")["applied"], true);

    // A distinct, otherwise eligible path for the same provider session makes an
    // accidental replacement observable even if session validation is correct.
    let alternate = PathBuf::from(&own)
        .parent()
        .unwrap()
        .join("alternate/one.jsonl");
    std::fs::create_dir_all(alternate.parent().unwrap()).unwrap();
    std::fs::copy(&foreign, &alternate).unwrap();
    let alternate = alternate.to_str().unwrap();
    assert_eq!(report(alternate, 1, "Stop")["applied"], false);
    assert_eq!(report(alternate, 3, "NoSuchEvent")["applied"], false);
    assert_eq!(read()["entries"], json!([{"text": "from one"}]));
    assert_eq!(report(alternate, 3, "Stop")["applied"], true);
    assert_eq!(read()["entries"], json!([{"text": "from two"}]));
}

#[test]
fn an_own_session_filename_outside_the_manifest_roots_is_unavailable() {
    let r = Runtime::new();
    let pane = new_agent(&r, "outside", "claude", "outside");
    let path = PathBuf::from(std::env::var_os("HOME").unwrap()).join("outside.jsonl");
    std::fs::write(
        &path,
        json!({"message": {"role": "assistant", "content": "outside"}}).to_string(),
    )
    .unwrap();
    let agent = stop_hook(&r, &pane, path.to_str().unwrap());
    let got = ok(&r, "thread.transcript", json!({"agent": agent}));
    assert_eq!(got["available"], false);
    assert!(got.get("entries").is_none());
}

#[test]
fn closing_the_agent_forgets_the_path_and_a_manifest_kind_can_name_its_own_field() {
    let r = Runtime::new();
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let dir = home.join("zeta-logs");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.jsonl");
    std::fs::write(
        &file,
        json!({"who": "bot", "body": [{"type": "say", "words": "zeta says hi"},
            {"type": "call", "words": "TOOLCALL"}]})
        .to_string(),
    )
    .unwrap();
    let m = json!({"version": 1, "kinds": {"zeta": {
        "command": ["seyal-test-no-such-program-zeta"],
        "hooks": {"settings": [".zeta", "hooks.json"],
            "events": [{"event": "Done", "report": "hook"}],
            "rules": [{"event": "Done", "out": {"state": "idle"}}],
            "transcript_field": "log_file"},
        "transcript": {"roots": ["~/zeta-logs"],
            "select": {"path": ["who"], "equals": "bot"},
            "text": {"path": ["body"], "item_types": ["say"], "field": "words"}}}}});
    ok(&r, "agent.manifest_load", json!({"json": m.to_string()}));
    let pane = new_agent(&r, "custom", "zeta", "t");
    let agent = ok(
        &r,
        "pane.report",
        json!({"pane": pane, "hook": {"kind": "zeta", "event": "Done",
            "fields": {"log_file": file.to_str().unwrap()}}}),
    )["agent"]
        .as_str()
        .unwrap()
        .to_owned();
    let got = ok(&r, "thread.transcript", json!({"agent": agent}));
    assert_eq!(got["entries"], json!([{"text": "zeta says hi"}]), "{got}");
    ok(&r, "agent.close", json!({"agent": agent, "confirm": true}));
    assert_eq!(
        r.call("thread.transcript", json!({"agent": agent}))
            .unwrap_err()
            .code,
        "not_found"
    );
}

#[test]
fn an_own_hook_binds_a_fresh_pane_to_the_first_transcript_record() {
    use seyal_core::access::{Caller, with_caller};

    let runtime = Runtime::new();
    let profile = r#"
id = "headerfixture"
version = "1"
engine = 1
display = "Header fixture"

[launch]
command = ["sh"]
resume = ["sh", "-c", "sleep 60", "fixture", "{session}"]

[integration.hooks]
settings = [".fixture", "hooks.json"]
session_field = "session_id"
transcript_field = "transcript_path"

[[integration.hooks.events]]
event = "Settled"
report = "hook"

[[integration.hooks.rules]]
event = "Settled"
out = { state = "idle" }

[transcript]
roots = ["~/.fixture"]
session_path = ["session", "id"]

[transcript.select]
path = ["role"]
equals = "assistant"

[transcript.text]
path = ["text"]
item_types = ["text"]
field = "text"
"#;
    ok(&runtime, "agent.manifest_load", json!({"json": profile}));
    let started = ok(
        &runtime,
        "agent.start",
        json!({"name":"header", "kind":"headerfixture", "placement":"tab",
            "argv":["sh", "-c", "sleep 60"]}),
    );
    let root = PathBuf::from(std::env::var_os("HOME").unwrap()).join(".fixture");
    std::fs::create_dir_all(&root).unwrap();
    let own = root.join("dated-short-id.jsonl");
    let other = root.join("other-dated-short-id.jsonl");
    let body = |id: &str, text: &str| {
        format!(
            "{}\n{}\n",
            json!({"session":{"id": id}}),
            json!({"role":"assistant", "text":text})
        )
    };
    std::fs::write(&other, body("other-session", "foreign reply")).unwrap();

    let caller = Caller {
        scopes: vec!["read".into(), "input".into()],
        sessions: Some(vec![started["session"].as_str().unwrap().to_owned()]),
        panes: Some(vec![started["pane"].as_str().unwrap().to_owned()]),
        ..Caller::full()
    };
    let report = |file: &std::path::Path, id: Option<&str>| {
        json!({
            "pane": started["pane"],
            "hook": {"kind":"headerfixture","event":"Settled","fields":{
                "session_id":id, "transcript_path":file
            }}
        })
    };
    let own_report = |file, id| {
        with_caller(Some(caller.clone()), || {
            ok(&runtime, "pane.report", report(file, id))
        })
    };
    let read = || ok(&runtime, "thread.transcript", json!({"agent":"header"}));
    let view = || ok(&runtime, "agent.get", json!({"agent":"header"}));
    let identity = || view()["observed_provider_session"].clone();

    assert!(identity().is_null());
    ok(&runtime, "pane.report", report(&own, Some("test-session")));
    assert!(
        identity().is_null(),
        "a control report cannot establish hook identity"
    );
    own_report(&own, None);
    assert_eq!(read()["available"], false);
    own_report(&own, Some("test-session"));
    assert_eq!(identity(), "test-session");
    assert_eq!(read()["available"], false);
    std::fs::write(&own, body("test-session", "own reply")).unwrap();
    assert_eq!(read()["entries"], json!([{"text":"own reply"}]));
    assert!(view()["provider_session"].is_null());
    assert!(
        ok(&runtime, "run.get", json!({"run_id":started["run_id"]}))["provider_session"].is_null()
    );
    let foreign = Caller {
        sessions: Some(vec!["foreign-session".into()]),
        panes: Some(vec!["foreign-pane".into()]),
        ..caller.clone()
    };
    let refused = with_caller(Some(foreign), || {
        runtime.call("pane.report", report(&other, Some("other-session")))
    });
    assert!(refused.is_err());
    assert_eq!(identity(), "test-session");

    own_report(&other, Some("other-session"));
    assert_eq!(identity(), "other-session");
    assert_eq!(read()["entries"], json!([{"text":"foreign reply"}]));
    own_report(&other, Some("test-session"));
    assert_eq!(identity(), "test-session");
    assert_eq!(read()["available"], false);
    own_report(&own, Some("test-session"));
    common::report_ok(
        &runtime,
        json!({"agent":"header","state":"idle","provider_session":"test-session"}),
    );
    own_report(&own, Some("test-session"));
    own_report(&other, Some("other-session"));
    assert!(identity().is_null());
    assert_eq!(view()["provider_session"], "test-session");
    assert_eq!(read()["available"], false);
    own_report(&own, Some("test-session"));
    assert_eq!(read()["entries"], json!([{"text":"own reply"}]));

    std::fs::rename(&other, &own).unwrap();
    assert_eq!(read()["available"], false);
    std::fs::write(&own, body("test-session", "own reply")).unwrap();
    let legacy = profile.replace("session_path = [\"session\", \"id\"]", "");
    ok(&runtime, "agent.manifest_load", json!({"json": legacy}));
    assert_eq!(
        read()["available"],
        false,
        "a dated pointer is not a legacy name"
    );
    ok(&runtime, "agent.close", json!({"agent":"header"}));
    ok(
        &runtime,
        "agent.start",
        json!({"name":"header","kind":"headerfixture","placement":"tab",
        "argv":["sh","-c","sleep 60"]}),
    );
    let late = with_caller(Some(caller), || {
        runtime.call("pane.report", report(&own, Some("test-session")))
    });
    assert!(late.is_err());
    assert!(view()["provider_session"].is_null() && identity().is_null());
    assert_eq!(read()["available"], false);
    ok(&runtime, "agent.close", json!({"agent":"header"}));
    ok(
        &runtime,
        "agent.start",
        json!({"name":"header", "kind":"headerfixture",
        "placement":"tab", "resume":"resume-pin"}),
    );
    assert_eq!(view()["provider_session"], "resume-pin");
    assert!(identity().is_null());
    ok(&runtime, "agent.close", json!({"agent":"header"}));
}
