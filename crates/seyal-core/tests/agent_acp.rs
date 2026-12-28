//! Exercise structured execution through public Core actions and an actual stdio child.
//! The fixture has no provider accounts, external network calls or shared configuration.
mod common;
use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const ADAPTER: &str = include_str!("fixtures/acp-adapter.sh");

fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    rt.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn service(dir: &Path) -> Arc<Runtime> {
    Runtime::try_with_state(Some(dir.join("state/layout.json"))).unwrap()
}
fn fixture_profile(dir: &Path, command: &str) -> String {
    fixture_profile_options(dir, command, None, false)
}
fn fixture_profile_traced(dir: &Path, command: &str, trace: Option<&Path>) -> String {
    fixture_profile_options(dir, command, trace, false)
}
fn fixture_profile_options(
    dir: &Path,
    command: &str,
    trace: Option<&Path>,
    delay_initialize: bool,
) -> String {
    let adapter = dir.join("adapter.sh");
    let takeover = dir.join("takeover.sh");
    let mut argv = vec![command.to_owned(), adapter.to_string_lossy().into_owned()];
    if let Some(trace) = trace {
        argv.push("--trace".into());
        argv.push(trace.to_string_lossy().into_owned());
    }
    if delay_initialize {
        argv.push("--delay-initialize".into());
    }
    let command = serde_json::to_string(&argv).unwrap();
    format!(
        r#"id="fixture"
version="1"
engine=1
[launch]
command=["/bin/cat"]
[drivers.acp]
command={command}
takeover=["/bin/sh","{}","{{session}}"]
"#,
        takeover.display()
    )
}
fn fixture() -> (Arc<Runtime>, PathBuf) {
    let dir = common::unique_dir("acp-service");
    let adapter = dir.join("adapter.sh");
    fs::write(&adapter, ADAPTER).unwrap();
    let takeover = dir.join("takeover.sh");
    fs::write(
        &takeover,
        "test \"$1\" = test-session || exit 17\necho takeover >> requests\nsleep 0.25\nexec /bin/cat\n",
    )
    .unwrap();
    let profile = fixture_profile(&dir, "/bin/sh");
    let rt = service(&dir);
    call(&rt, "agent.manifest_load", json!({"json":profile}));
    (rt, dir)
}
fn init_repo(dir: &Path) {
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(["-C", dir.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&["commit", "--allow-empty", "-m", "baseline"]);
}
fn start(rt: &Arc<Runtime>, dir: &Path) -> Value {
    let reply = call(
        rt,
        "agent.start",
        json!({"name":"structured","kind":"fixture","driver":"acp","cwd":dir,"wait_ready":true}),
    );
    assert_eq!(reply["driver"], "acp", "{reply}");
    assert_eq!(reply["state"], "idle");
    assert!(reply["pane"].is_null());
    assert_eq!(reply["ready"]["ready"], true);
    reply
}
fn wait(rt: &Arc<Runtime>, state: &str) -> Value {
    let r = call(
        rt,
        "agent.wait",
        json!({"agents":["structured"],"until":[state],"timeout_ms":5000}),
    );
    assert_eq!(r["satisfied"], true, "{r}");
    assert_eq!(r["agents"][0]["source"], "acp");
    call(rt, "agent.get", json!({"agent":"structured"}))
}
fn wait_saved(rt: &Arc<Runtime>, run_id: &Value) -> Value {
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        let run = call(rt, "run.get", json!({"run_id":run_id}));
        if run["save_pending"] == false {
            return run;
        }
        assert!(
            Instant::now() < end,
            "run did not reach a clean durable save: {run}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn submit(rt: &Arc<Runtime>, text: &str) -> Value {
    call(
        rt,
        "agent.prompt",
        json!({"agent":"structured","text":text}),
    )
}
fn close(rt: &Arc<Runtime>) {
    close_named(rt, "structured");
}
fn close_named(rt: &Arc<Runtime>, name: &str) {
    call(rt, "agent.close", json!({"agent":name,"confirm":true}));
}
fn count(dir: &Path, action: &str) -> usize {
    fs::read_to_string(dir.join("requests"))
        .unwrap_or_default()
        .lines()
        .filter(|s| *s == action)
        .count()
}
fn writer_stops(rt: &Arc<Runtime>, run_id: &Value) -> usize {
    call(rt, "run.timeline", json!({"run_id":run_id}))["items"]
        .as_array()
        .map_or(0, |items| {
            items
                .iter()
                .filter(|event| event["kind"] == "writer_stopped")
                .count()
        })
}
fn deadline(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    while !done() {
        assert!(Instant::now() < end, "timeout waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_profile_drives_two_structured_turns_with_the_same_run_evidence_and_no_pty() {
    let (rt, dir) = fixture();
    let first = start(&rt, &dir);
    let mut last = None;
    for text in ["one", "two"] {
        let receipt = submit(&rt, text);
        assert_eq!(receipt["sent"], true);
        let view = wait(&rt, "idle");
        assert_eq!(view["run_id"], first["run_id"]);
        assert_eq!(view["submission"], receipt["submission"]);
        assert_eq!(view["submission_settled"], true);
        assert_ne!(last, Some(view["submission"].clone()));
        last = Some(view["submission"].clone());
        assert_eq!(view["reply"]["source"], "acp");
        assert_eq!(view["reply"]["text"], "verified fixture");
    }
    assert_eq!(count(&dir, "new"), 1);
    assert_eq!(count(&dir, "prompt"), 2);
    let row = call(&rt, "run.get", json!({"run_id":first["run_id"]}));
    assert_eq!(row["driver"], "acp");
    assert_eq!(row["turns"], 2);
    assert_eq!(row["tools"], 2);
    assert_eq!(row["plan"]["completed"], 1);
    assert_eq!(row["usage"]["used"], 12);
    assert_eq!(row["provider_session"], "test-session");
    let export = call(&rt, "run.export", json!({"run_id":first["run_id"]}));
    assert!(
        !export.to_string().contains("verified fixture"),
        "reply retention is off by default"
    );
    close(&rt);
    assert_eq!(count(&dir, "close"), 1);
}

#[test]
fn fixture_wire_trace_is_opt_in_and_keeps_protocol_output_separate() {
    let (rt, dir) = fixture();
    let trace = dir.join("wire.ndjson");
    call(
        &rt,
        "agent.manifest_load",
        json!({"json":fixture_profile_traced(&dir, "/bin/sh", Some(&trace))}),
    );
    start(&rt, &dir);
    let receipt = submit(&rt, "trace-fixture");
    assert_eq!(receipt["sent"], true);
    let view = wait(&rt, "idle");
    assert_eq!(view["reply"]["text"], "verified fixture");
    close(&rt);

    let frames = fs::read_to_string(trace).unwrap();
    assert!(
        frames
            .lines()
            .any(|line| line.starts_with("client {") && line.contains("initialize"))
    );
    assert!(
        frames
            .lines()
            .any(|line| line.starts_with("agent {") && line.contains("session/update"))
    );
    assert!(
        frames
            .lines()
            .any(|line| line.starts_with("client {") && line.contains("session/prompt"))
    );
    assert!(
        frames
            .lines()
            .any(|line| line.starts_with("agent {") && line.contains("end_turn"))
    );
    assert!(
        frames.contains("trace-fixture"),
        "trace captures exact synthetic fixture bytes"
    );
}

#[test]
fn structured_worker_uses_task_identity_and_a_bounded_untrusted_reply() {
    let (rt, dir) = fixture();
    let args = json!({"new":{"name":"structured","kind":"fixture","cwd":dir,"driver":"acp"},
        "task":"inspect fixture","request_id":"structured-one","reply":"turn"});
    let admitted = call(&rt, "agent.task", args.clone());
    assert_eq!(admitted["driver"], "acp");
    let replay = call(&rt, "agent.task", args);
    assert_eq!(replay["task"], admitted["task"]);
    let reply = call(
        &rt,
        "agent.await",
        json!({"tasks":[admitted["task"]],"timeout_ms":8000}),
    );
    let task = &reply["done"][0];
    assert_eq!(task["status"], "done", "{reply}");
    assert_eq!(task["result"]["source"], "acp");
    assert_eq!(task["result"]["untrusted"], true);
    assert_eq!(task["result"]["text"], "verified fixture");
    assert_eq!(count(&dir, "prompt"), 1);
    close(&rt);
}

#[test]
fn correlated_prompt_error_settles_failed_without_reply_or_stopping_writer() {
    let (rt, dir) = fixture();
    let admitted = call(
        &rt,
        "agent.task",
        json!({
            "new":{"name":"structured","kind":"fixture","cwd":dir,"driver":"acp"},
            "task":"provider-error-fixture",
            "request_id":"prompt-error-task",
            "reply":"turn"
        }),
    );
    let failed = call(
        &rt,
        "agent.wait",
        json!({"agents":["structured"],"until":["failed"],"timeout_ms":5000}),
    );
    assert_eq!(failed["satisfied"], true, "{failed}");
    let view = call(&rt, "agent.get", json!({"agent":"structured"}));
    assert_eq!(view["state"], "failed", "{view}");
    assert_eq!(view["lifecycle_state"], "failed", "{view}");
    assert_eq!(view["submission_settled"], true, "{view}");
    assert_eq!(view["stop_reason"], "prompt_error", "{view}");
    assert_eq!(
        view["process"]["exited"], true,
        "bounded teardown should stop the failed writer"
    );
    assert!(view.get("reply").is_none(), "partial reply leaked: {view}");
    assert!(
        !view.to_string().contains("provider diagnostic secret"),
        "provider error content leaked: {view}"
    );

    let awaited = call(
        &rt,
        "agent.await",
        json!({"tasks":[admitted["task"]],"timeout_ms":5000}),
    );
    assert_eq!(awaited["done"][0]["status"], "failed", "{awaited}");
    assert!(
        awaited["done"][0].get("result").is_none_or(Value::is_null),
        "{awaited}"
    );

    assert!(
        rt.call("run.resume", json!({"run_id":view["run_id"]}))
            .is_err()
    );
    let timeline = call(&rt, "run.timeline", json!({"run_id":view["run_id"]}));
    assert!(
        timeline["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| {
                item["kind"] == "turn_ended"
                    && item["data"]["stop_reason"] == "prompt_error"
                    && item["data"]["state"] == "failed"
                    && item["data"]["settled"] == true
            })),
        "{timeline}"
    );
    assert!(
        timeline["items"]
            .as_array()
            .is_some_and(|items| { items.iter().any(|item| item["kind"] == "writer_stopped") }),
        "failed-turn settlement must be followed by independent stop confirmation: {timeline}"
    );
    assert!(!timeline.to_string().contains("provider diagnostic secret"));
    let stop_count = writer_stops(&rt, &view["run_id"]);
    assert_eq!(stop_count, 1);
    close(&rt);
    assert_eq!(writer_stops(&rt, &view["run_id"]), stop_count);
}

#[test]
fn wrong_id_and_malformed_prompt_errors_remain_unknown_and_unsettled() {
    for prompt in ["provider-wrong-error-id", "provider-malformed-error"] {
        let (rt, dir) = fixture();
        start(&rt, &dir);
        submit(&rt, prompt);
        let end = Instant::now() + Duration::from_secs(3);
        let view = loop {
            let view = call(&rt, "agent.get", json!({"agent":"structured"}));
            if view["process"]["exited"] == true {
                break view;
            }
            assert!(
                Instant::now() < end,
                "adapter did not exit after {prompt}: {view}"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(view["lifecycle_state"], "unknown", "{prompt}: {view}");
        assert_eq!(view["submission_settled"], false, "{prompt}: {view}");
        assert!(view.get("reply").is_none(), "{prompt}: {view}");
        let wait = call(
            &rt,
            "agent.wait",
            json!({"agents":["structured"],"until":["failed"],"timeout_ms":100}),
        );
        assert_eq!(wait["satisfied"], false, "{prompt}: {wait}");
        close(&rt);
    }
}

#[test]
fn cancelling_while_acp_start_is_blocked_never_resurrects_or_delivers_the_task() {
    let dir = common::unique_dir("acp-task-cancel-race");
    let adapter = dir.join("adapter.sh");
    fs::write(
        &adapter,
        r#"#!/bin/sh
set -eu
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$1"; }
while IFS= read -r line; do
    id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
    case "$line" in
      *'"method":"initialize"'*) touch initialize-started; echo initialize >> requests
        while [ ! -e release-initialize ]; do sleep 0.01; done
        reply '{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"close":{}}}}' ;;
      *'"method":"session/new"'*) reply '{"sessionId":"cancel-race-session"}' ;;
      *'"method":"session/prompt"'*) echo prompt >> requests; reply '{"stopReason":"end_turn"}' ;;
      *'"method":"session/close"'*) echo close >> requests; reply '{}' ;;
      *) exit 11 ;;
    esac
done
"#,
    )
    .unwrap();
    let takeover = dir.join("takeover.sh");
    fs::write(&takeover, "exec /bin/cat\n").unwrap();
    let rt = service(&dir);
    call(
        &rt,
        "agent.manifest_load",
        json!({"json":format!(r#"id="fixture"
version="1"
engine=1
[launch]
command=["/bin/cat"]
[drivers.acp]
command=["/bin/sh","{}"]
takeover=["/bin/sh","{}","{{session}}"]
"#, adapter.display(), takeover.display())}),
    );

    let task_rt = rt.clone();
    let task_dir = dir.clone();
    let request = json!({"new":{"name":"cancel-race","kind":"fixture","cwd":dir,"driver":"acp"},
        "task":"must never be delivered","request_id":"cancel-during-init"});
    let task_request = request.clone();
    let task = std::thread::spawn(move || {
        let mut request = task_request;
        request["new"]["cwd"] = json!(task_dir);
        task_rt.call("agent.task", request)
    });
    let init = dir.join("initialize-started");
    let end = Instant::now() + Duration::from_secs(5);
    while !init.exists() {
        if task.is_finished() {
            let response = task.join().expect("task worker panicked");
            panic!("task returned before ACP initialize barrier: {response:?}");
        }
        assert!(Instant::now() < end, "ACP initialize was not reached");
        std::thread::sleep(Duration::from_millis(10));
    }
    // A fresh service starts task numbering at t1. The pending admission is visible before the
    // child launch can return, which lets this test cancel at the exact adapter barrier.
    let canceled = call(&rt, "agent.task_cancel", json!({"task":"t1"}));
    assert_eq!(canceled["status"], "cancelled", "{canceled}");
    assert_eq!(canceled["confirmed"], false, "{canceled}");
    assert_eq!(canceled["cleanup_pending"], true, "{canceled}");
    let mut competing = request.clone();
    competing["new"]["name"] = json!("cancel-race-competitor");
    competing["request_id"] = json!("competing-write");
    let blocked = rt.call("agent.task", competing.clone()).unwrap_err();
    assert_eq!(blocked.code, "shared_writer", "{}", blocked.message);
    assert_eq!(
        count(&dir, "initialize"),
        1,
        "the blocked writer had no effect"
    );
    fs::write(dir.join("release-initialize"), "go").unwrap();

    let response = task.join().unwrap();
    let error = response.unwrap_err();
    assert_eq!(error.code, "cancelled", "{}", error.message);
    let settled = call(&rt, "agent.await", json!({"tasks":["t1"],"timeout_ms":100}));
    assert_eq!(settled["done"][0]["status"], "cancelled", "{settled}");
    assert_eq!(settled["done"][0]["delivery"], "not_sent", "{settled}");
    assert_eq!(settled["done"][0]["cancel"]["confirmed"], true, "{settled}");
    let erased = call(
        &rt,
        "privacy.delete",
        json!({"what": [], "confirm": "delete", "agent_tasks": true}),
    );
    assert_eq!(erased["deleted"], json!(["agent_tasks"]), "{erased}");
    let accepted = call(&rt, "agent.task", competing);
    assert_eq!(accepted["status"], "queued", "{accepted}");
    assert_eq!(
        count(&dir, "initialize"),
        2,
        "the writer can launch after cleanup proof"
    );
    let delivery_end = Instant::now() + Duration::from_secs(3);
    while count(&dir, "prompt") == 0 && Instant::now() < delivery_end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        count(&dir, "prompt"),
        1,
        "only the later task was delivered"
    );
    let replay = call(&rt, "agent.task", request.clone());
    assert_eq!(replay["task"], "t1", "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(
        count(&dir, "prompt"),
        1,
        "the cancelled task never writes a prompt; the later task does"
    );
    assert_eq!(
        count(&dir, "initialize"),
        2,
        "a replay cannot launch another child"
    );
    assert!(
        call(&rt, "agent.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .all(|agent| agent["agent"] != "cancel-race")
    );
    drop(rt);
    let restored = service(&dir);
    let after_restart = call(&restored, "agent.task", request);
    assert_eq!(after_restart["task"], "t1", "{after_restart}");
    assert_eq!(after_restart["replayed"], true, "{after_restart}");
    assert_eq!(
        count(&dir, "initialize"),
        2,
        "restart replay cannot launch a child"
    );
}

#[test]
fn exact_pane_token_can_deliver_one_task_to_a_qualified_acp_child() {
    let (rt, dir) = fixture();
    let parent = call(
        &rt,
        "agent.start",
        json!({
            "name":"pane_parent",
            "kind":"fixture",
            "cwd":dir,
            "argv":["/bin/sh","-c","printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 60"],
            "placement":"tab",
            "focus":false
        }),
    );
    let session = parent["session"].as_str().expect("pane session");
    let end = Instant::now() + Duration::from_secs(10);
    let token = loop {
        let view = call(&rt, "session.read", json!({"session":session}));
        if let Some(token) = view["text"]
            .as_str()
            .and_then(|text| text.split("TOK=").nth(1))
            .and_then(|text| text.split_whitespace().next())
            .filter(|token| token.starts_with("syt_"))
        {
            break token.to_owned();
        }
        assert!(Instant::now() < end, "pane token did not appear: {view}");
        std::thread::sleep(Duration::from_millis(50));
    };
    let socket = dir.join("pane-task.sock");
    let (server_rt, server_socket) = (rt.clone(), socket.clone());
    std::thread::spawn(move || server::serve_with(server_rt, &server_socket, &[]).unwrap());
    common::wait_ready(&socket);
    let mut pane = Client::connect(&socket).unwrap();
    let auth = pane.call("core.auth", json!({"token":token})).unwrap();
    pane.call("core.restrict", json!({"profile":"mcp"}))
        .unwrap();

    let spoof = pane.call(
        "agent.task",
        json!({
            "from":"pane_parent",
            "new":{"name":"spoofed_child","kind":"fixture","cwd":dir,"driver":"acp","from":"other"},
            "task":"inspect fixture",
            "request_id":"pane-acp-spoof"
        }),
    );
    let spoof_error = spoof.unwrap_err().to_string();
    assert!(
        spoof_error.starts_with("denied"),
        "the public `new.from` field must stay unsupported: {spoof_error}"
    );
    assert_eq!(
        rt.call("agent.get", json!({"agent":"spoofed_child"}))
            .unwrap_err()
            .code,
        "not_found"
    );

    let malformed = json!({
        "from":"pane_parent",
        "new":{"name":"pane_acp_child","kind":"fixture","cwd":7,"driver":"acp"},
        "task":"inspect fixture",
        "request_id":"pane-acp-task-one"
    });
    assert!(
        pane.call("agent.task", malformed)
            .unwrap_err()
            .to_string()
            .starts_with("invalid_params")
    );
    let malformed_context = json!({
        "from":"pane_parent",
        "new":{"name":"pane_acp_child","kind":"fixture","cwd":dir,"driver":"acp"},
        "task":"inspect fixture",
        "request_id":"pane-acp-task-one",
        "context":{"recap":1}
    });
    assert!(
        pane.call("agent.task", malformed_context)
            .unwrap_err()
            .to_string()
            .starts_with("invalid_params")
    );
    assert_eq!(
        rt.call("agent.get", json!({"agent":"pane_acp_child"}))
            .unwrap_err()
            .code,
        "not_found",
        "invalid calls must not reserve or publish a child"
    );

    let task = pane
        .call(
            "agent.task",
            json!({
                "from":"pane_parent",
                "new":{"name":"pane_acp_child","kind":"fixture","cwd":dir,"driver":"acp"},
                "task":"inspect fixture",
                "request_id":"pane-acp-task-one",
                "reply":"turn"
            }),
        )
        .unwrap_or_else(|error| panic!("pane agent.task failed: {error}"));
    let retried = pane
        .call(
            "agent.task",
            json!({
                "from":"pane_parent",
                "new":{"name":"pane_acp_child","kind":"fixture","cwd":dir,"driver":"acp"},
                "task":"inspect fixture",
                "request_id":"pane-acp-task-one",
                "reply":"turn"
            }),
        )
        .unwrap_or_else(|error| panic!("pane agent.task retry failed: {error}"));
    assert_eq!(retried["task"], task["task"]);
    assert_eq!(task["driver"], "acp", "{task}");
    let child = call(&rt, "agent.get", json!({"agent":"pane_acp_child"}));
    assert_eq!(child["driver"], "acp", "{child}");
    assert_eq!(child["parent_run_id"], parent["run_id"], "{child}");
    let awaited = pane
        .call(
            "agent.await",
            json!({"tasks":[task["task"]],"timeout_ms":8000}),
        )
        .unwrap_or_else(|error| panic!("pane agent.await failed: {error}"));
    assert_eq!(awaited["done"][0]["status"], "done", "{awaited}");
    assert_eq!(awaited["done"][0]["result"]["source"], "acp", "{awaited}");
    assert_eq!(count(&dir, "prompt"), 1);
    assert!(
        rt.call("run.takeover", json!({"run_id":child["run_id"]}))
            .is_err()
    );
    assert_eq!(count(&dir, "close"), 0);
    assert_eq!(count(&dir, "takeover"), 0);
    call(
        &rt,
        "agent.close",
        json!({"agent":"pane_acp_child","confirm":true}),
    );
    wait_saved(&rt, &child["run_id"]);
    let recovered = call(&rt, "run.takeover", json!({"run_id":child["run_id"]}));
    assert_eq!(recovered["driver"], "pty", "{recovered}");
    assert_eq!(recovered["run_id"], child["run_id"], "{recovered}");
    assert!(
        pane.call(
            "session.write",
            json!({"session":recovered["session"],"text":"old grant must not reach recovered PTY"}),
        )
        .is_err(),
        "the original pane grant cannot use the fresh owner PTY"
    );
    let revoked = call(&rt, "token.revoke", json!({"token_id":auth["token_id"]}));
    assert!(
        !revoked["stopped"].to_string().contains("pane_acp_child"),
        "{revoked}"
    );
    let owner_view = call(&rt, "agent.get", json!({"agent":"pane_acp_child"}));
    assert_eq!(owner_view["run_id"], child["run_id"], "{owner_view}");
    assert_eq!(owner_view["session"], recovered["session"], "{owner_view}");
    assert_eq!(owner_view["pane"], recovered["pane"], "{owner_view}");
    call(
        &rt,
        "agent.close",
        json!({"agent":"pane_acp_child","confirm":true}),
    );
    close_named(&rt, "pane_parent");
    rt.shutdown(Duration::from_secs(2));
}

#[test]
fn revoking_pane_authority_with_an_acp_permission_pending_stops_the_child() {
    let (rt, dir) = fixture();
    let parent = call(
        &rt,
        "agent.start",
        json!({
            "name":"permission_parent",
            "kind":"fixture",
            "cwd":dir,
            "argv":["/bin/sh","-c","printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 60"],
            "placement":"tab",
            "focus":false
        }),
    );
    let session = parent["session"].as_str().expect("pane session");
    let end = Instant::now() + Duration::from_secs(10);
    let token = loop {
        let view = call(&rt, "session.read", json!({"session":session}));
        if let Some(token) = view["text"]
            .as_str()
            .and_then(|text| text.split("TOK=").nth(1))
            .and_then(|text| text.split_whitespace().next())
            .filter(|token| token.starts_with("syt_"))
        {
            break token.to_owned();
        }
        assert!(Instant::now() < end, "pane token did not appear: {view}");
        std::thread::sleep(Duration::from_millis(50));
    };
    let socket = dir.join("permission-pane-task.sock");
    let (server_rt, server_socket) = (rt.clone(), socket.clone());
    std::thread::spawn(move || server::serve_with(server_rt, &server_socket, &[]).unwrap());
    common::wait_ready(&socket);
    let mut pane = Client::connect(&socket).unwrap();
    let auth = pane.call("core.auth", json!({"token":token})).unwrap();
    let task = pane
        .call(
            "agent.task",
            json!({
                "from":"permission_parent",
                "new":{"name":"permission_child","kind":"fixture","cwd":dir,"driver":"acp"},
                "task":"permission-fixture",
                "request_id":"pane-acp-permission"
            }),
        )
        .unwrap_or_else(|error| panic!("pane agent.task failed: {error}"));
    let mut request = Value::Null;
    deadline("pane ACP permission", || {
        request = call(&rt, "request.list", json!({}))
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| {
                item["agent"] == "permission_child" && item["review"]["kind"] == "acp_permission"
            })
            .cloned()
            .unwrap_or_default();
        !request.is_null()
    });
    let revoked = call(&rt, "token.revoke", json!({"token_id":auth["token_id"]}));
    assert!(
        revoked["stopped"].to_string().contains("permission_child"),
        "{revoked}"
    );
    deadline("revoked ACP child and withdrawn request", || {
        let gone = rt
            .call("agent.get", json!({"agent":"permission_child"}))
            .is_err();
        let pending = call(&rt, "request.list", json!({"status":"pending"}))
            .as_array()
            .into_iter()
            .flatten()
            .any(|item| item["id"] == request["id"]);
        gone && !pending
    });
    assert_eq!(task["driver"], "acp", "{task}");
    close_named(&rt, "permission_parent");
    rt.shutdown(Duration::from_secs(2));
}

#[test]
fn revoking_pane_authority_during_acp_initialize_stops_the_unpublished_child() {
    let (rt, dir) = fixture();
    call(
        &rt,
        "agent.manifest_load",
        json!({"json":fixture_profile_options(&dir, "/bin/sh", None, true)}),
    );
    let parent = call(
        &rt,
        "agent.start",
        json!({
            "name":"initializing_parent",
            "kind":"fixture",
            "cwd":dir,
            "argv":["/bin/sh","-c","printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 60"],
            "placement":"tab",
            "focus":false
        }),
    );
    let session = parent["session"].as_str().expect("pane session");
    let end = Instant::now() + Duration::from_secs(10);
    let token = loop {
        let view = call(&rt, "session.read", json!({"session":session}));
        if let Some(token) = view["text"]
            .as_str()
            .and_then(|text| text.split("TOK=").nth(1))
            .and_then(|text| text.split_whitespace().next())
            .filter(|token| token.starts_with("syt_"))
        {
            break token.to_owned();
        }
        assert!(Instant::now() < end, "pane token did not appear: {view}");
        std::thread::sleep(Duration::from_millis(50));
    };
    let socket = dir.join("initialize-pane-task.sock");
    let (server_rt, server_socket) = (rt.clone(), socket.clone());
    std::thread::spawn(move || server::serve_with(server_rt, &server_socket, &[]).unwrap());
    common::wait_ready(&socket);

    let task_socket = socket.clone();
    let task_token = token.clone();
    let task_dir = dir.clone();
    let (auth_tx, auth_rx) = std::sync::mpsc::sync_channel(1);
    let task = std::thread::spawn(move || {
        let mut pane = Client::connect(&task_socket).unwrap();
        let auth = pane.call("core.auth", json!({"token":task_token}))?;
        let _ = auth_tx.send(auth["token_id"].clone());
        pane.call("core.restrict", json!({"profile":"mcp"}))?;
        pane.call(
            "agent.task",
            json!({
                "from":"initializing_parent",
                "new":{"name":"initializing_child","kind":"fixture","cwd":task_dir,"driver":"acp"},
                "task":"inspect fixture",
                "request_id":"pane-acp-initialize"
            }),
        )
    });
    let initialize = dir.join("initialize-received");
    let initialize_end = Instant::now() + Duration::from_secs(5);
    while !initialize.is_file() {
        if task.is_finished() {
            let response = task.join().expect("pane task worker panicked");
            panic!("pane agent.task returned before initialize barrier: {response:?}");
        }
        assert!(
            Instant::now() < initialize_end,
            "ACP adapter did not enter initialize"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let token_id = auth_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("pane auth did not complete");
    let revoked = call(&rt, "token.revoke", json!({"token_id":token_id}));
    assert!(
        revoked.to_string().contains("initializing_child"),
        "{revoked}"
    );
    let result = task.join().expect("pane task worker panicked");
    assert!(
        result.is_err(),
        "revoked startup must not report success: {result:?}"
    );
    assert_eq!(
        count(&dir, "new"),
        0,
        "session/new must not run after revocation"
    );
    assert_eq!(
        rt.call("agent.get", json!({"agent":"initializing_child"}))
            .unwrap_err()
            .code,
        "not_found"
    );
    close_named(&rt, "initializing_parent");
    rt.shutdown(Duration::from_secs(2));
}

#[test]
fn an_active_permission_cannot_be_answered_by_typing_or_replayed_after_a_decision() {
    let (rt, dir) = fixture();
    let started = start(&rt, &dir);
    submit(&rt, "permission-fixture");
    let view = wait(&rt, "blocked");
    assert_eq!(view["wait"]["kind"], "approval");
    assert!(
        rt.call(
            "agent.prompt",
            json!({"agent":"structured","text":"y","force":true})
        )
        .is_err()
    );
    let mut request = Value::Null;
    deadline("Core permission", || {
        let items = call(&rt, "request.list", json!({}));
        request = items
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["review"]["kind"] == "acp_permission")
            .cloned()
            .unwrap_or_default();
        !request.is_null()
    });
    let id = request["id"].clone();
    assert_eq!(request["review"]["run_id"], started["run_id"]);
    assert!(
        rt.call("request.answer", json!({"id":id,"value":"made-up"}))
            .is_err()
    );
    call(&rt, "request.answer", json!({"id":id,"value":"no"}));
    assert!(
        rt.call("request.answer", json!({"id":id,"value":"yes"}))
            .is_err()
    );
    wait(&rt, "idle");
    assert_eq!(count(&dir, "rejected"), 1);
    let history = call(&rt, "run.timeline", json!({"run_id":started["run_id"]}));
    assert!(
        history["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "approval" && e["data"]["choice"] == "no")
    );
    close(&rt);
}

#[test]
fn permission_answer_racing_cancel_cannot_restore_working_after_cancel() {
    let (rt, dir) = fixture();
    let trace = dir.join("permission-race.ndjson");
    call(
        &rt,
        "agent.manifest_load",
        json!({"json":fixture_profile_traced(&dir, "/bin/sh", Some(&trace))}),
    );
    start(&rt, &dir);
    submit(&rt, "permission-fixture");
    let view = wait(&rt, "blocked");
    let mut request = Value::Null;
    deadline("Core permission for answer/cancel race", || {
        request = call(&rt, "request.list", json!({}))
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["review"]["kind"] == "acp_permission")
            .cloned()
            .unwrap_or_default();
        !request.is_null()
    });
    let id = request["id"].clone();
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let answer_rt = rt.clone();
    let answer_barrier = barrier.clone();
    let answer = std::thread::spawn(move || {
        answer_barrier.wait();
        answer_rt.call("request.answer", json!({"id":id,"value":"no"}))
    });
    let cancel_rt = rt.clone();
    let cancel_barrier = barrier.clone();
    let cancel = std::thread::spawn(move || {
        cancel_barrier.wait();
        cancel_rt.call("agent.cancel", json!({"agent":"structured","wait_ms":0}))
    });
    barrier.wait();
    let answer = answer.join().expect("answer worker panicked");
    let cancelled = cancel.join().expect("cancel worker panicked");
    assert!(
        answer.is_ok() || cancelled.is_ok(),
        "answer={answer:?}; cancel={cancelled:?}"
    );
    let end = Instant::now() + Duration::from_secs(5);
    let settled = loop {
        let current = call(&rt, "agent.get", json!({"agent":"structured"}));
        if current["submission_settled"] == true {
            break current;
        }
        assert!(
            Instant::now() < end,
            "ACP turn did not settle after race: {current}; wire={}",
            fs::read_to_string(&trace).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_ne!(settled["state"], "working", "{settled}");
    assert_ne!(settled["state"], "blocked", "{settled}");
    assert_eq!(view["submission"], settled["submission"]);
    close(&rt);
}

#[test]
fn cancellation_reaches_the_active_turn_and_foreign_updates_cannot_finish_another() {
    let (rt, dir) = fixture();
    start(&rt, &dir);
    submit(&rt, "slow-fixture");
    wait(&rt, "working");
    assert!(
        rt.call(
            "agent.prompt",
            json!({"agent":"structured","text":"duplicate"})
        )
        .is_err()
    );
    let cancel = call(
        &rt,
        "agent.cancel",
        json!({"agent":"structured","wait_ms":0}),
    );
    assert_eq!(cancel["requested"], true);
    let stopped = wait(&rt, "idle");
    assert_eq!(stopped["stop_reason"], "cancelled");
    submit(&rt, "foreign-fixture");
    deadline("failed adapter", || {
        let v = call(&rt, "agent.get", json!({"agent":"structured"}));
        assert_ne!(v["reply"]["text"], "wrong reply");
        v["process"]["exited"] == true && v["submission_settled"] == false
    });
    let other = call(
        &rt,
        "agent.start",
        json!({"name":"other","kind":"generic","argv":["/bin/cat"]}),
    );
    assert_eq!(other["driver"], "pty");
    call(&rt, "agent.close", json!({"agent":"other","confirm":true}));
}

#[test]
fn cancel_write_failure_forces_a_confirmed_exact_stop() {
    let (rt, dir) = fixture();
    let started = start(&rt, &dir);
    submit(&rt, "cancel-write-failure");
    wait(&rt, "working");
    let deadline = Instant::now() + Duration::from_secs(2);
    while !fs::read_to_string(dir.join("requests"))
        .unwrap_or_default()
        .contains("cancel-write-closed")
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    let cancelled = rt.call("agent.cancel", json!({"agent":"structured","wait_ms":0}));
    assert!(cancelled.is_err());
    let deadline = Instant::now() + Duration::from_secs(1);
    let state = loop {
        let state = call(&rt, "agent.get", json!({"agent":"structured"}));
        if state["diagnostics"]["stderr"]
            .as_str()
            .is_some_and(|text| text.contains("[redacted]"))
            || Instant::now() >= deadline
        {
            break state;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(state["state"], "idle", "{state}");
    assert_eq!(state["submission_settled"], true, "{state}");
    let saved = call(&rt, "run.get", json!({"run_id":started["run_id"]}));
    assert_eq!(saved["submission_settled"], true);
    let timeline = call(&rt, "run.timeline", json!({"run_id":started["run_id"]}));
    let ended = timeline["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["kind"] == "turn_ended")
        .unwrap();
    assert_eq!(ended["data"]["stop_reason"], "cancelled");
    assert!(
        timeline["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["kind"] == "writer_stopped")
    );
    assert!(!timeline.to_string().contains("diagnostic-secret"));
    let stop_count = writer_stops(&rt, &started["run_id"]);
    assert_eq!(stop_count, 1);
    close(&rt);
    assert_eq!(writer_stops(&rt, &started["run_id"]), stop_count);
}

#[test]
fn explicit_resume_requires_a_confirmed_stop_and_never_replays_an_old_prompt() {
    let (rt, dir) = fixture();
    init_repo(&dir);
    call(
        &rt,
        "settings.set",
        json!({"key":"runs.git_evidence","value":true}),
    );
    let first = start(&rt, &dir);
    submit(&rt, "one");
    wait(&rt, "idle");
    let args = json!({"run_id":first["run_id"]});
    assert!(rt.call("run.resume", args.clone()).is_err());
    close(&rt);
    let _ = rt.shutdown(Duration::from_secs(3));
    drop(rt);
    let rt = service(&dir);
    let second = call(&rt, "run.resume", args.clone());
    assert_eq!(second["resumed_from"], first["run_id"]);
    assert_ne!(first["run_id"], second["run_id"]);
    assert_eq!(second["parent_run_id"], first["run_id"]);
    let resumed = call(&rt, "run.get", json!({"run_id":second["run_id"]}));
    assert_eq!(resumed["git_final"], false);
    assert_eq!(
        call(&rt, "run.scan", json!({"run_id":second["run_id"]}))["git_final"],
        false
    );
    assert!(rt.call("run.resume", args).is_err());
    assert_eq!(count(&dir, "prompt"), 1);
    assert_eq!(count(&dir, "resume"), 1);
    submit(&rt, "second");
    wait(&rt, "idle");
    assert_eq!(count(&dir, "prompt"), 2);
    close(&rt);
}

#[test]
fn occupied_resume_name_does_not_consume_the_saved_claim() {
    let (rt, dir) = fixture();
    let first = start(&rt, &dir);
    submit(&rt, "one");
    wait(&rt, "idle");
    close(&rt);

    let args = json!({"run_id":first["run_id"]});
    let occupant = start(&rt, &dir);
    assert_ne!(occupant["run_id"], first["run_id"]);
    let denied = rt.call("run.resume", args.clone()).unwrap_err();
    assert_eq!(denied.code, "conflict");

    close(&rt);
    let resumed = call(&rt, "run.resume", args);
    assert_eq!(resumed["resumed_from"], first["run_id"]);
    assert_eq!(count(&dir, "resume"), 1);
    close(&rt);
}

#[test]
fn changed_trusted_profile_does_not_consume_the_saved_resume_claim() {
    let (rt, dir) = fixture();
    let first = start(&rt, &dir);
    submit(&rt, "one");
    wait(&rt, "idle");
    close(&rt);
    let args = json!({"run_id":first["run_id"]});

    call(
        &rt,
        "agent.manifest_load",
        json!({"json":fixture_profile(&dir, "/bin/false")}),
    );
    let denied = rt.call("run.resume", args.clone()).unwrap_err();
    assert_eq!(denied.code, "conflict");

    call(
        &rt,
        "agent.manifest_load",
        json!({"json":fixture_profile(&dir, "/bin/sh")}),
    );
    let resumed = call(&rt, "run.resume", args);
    assert_eq!(resumed["resumed_from"], first["run_id"]);
    assert_eq!(count(&dir, "resume"), 1);
    close(&rt);
}

#[test]
fn unresolved_git_journal_blocks_resume_after_restart() {
    let (rt, dir) = fixture();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(["-C", dir.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };
    fs::create_dir_all(&dir).unwrap();
    git(&["init", "-q"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&["commit", "--allow-empty", "-m", "baseline"]);
    call(
        &rt,
        "settings.set",
        json!({"key":"runs.git_evidence","value":true}),
    );
    let first = start(&rt, &dir);
    submit(&rt, "one");
    wait(&rt, "idle");
    close(&rt);
    let run_id = first["run_id"].as_str().unwrap();
    let record_path = dir.join("state/runs").join(run_id).join("run.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
    let old_head = record["worktrees"][0]["anchor"]["head"]
        .as_str()
        .unwrap()
        .to_owned();
    let reference = format!("refs/seyal/runs/{run_id}/head");
    git(&["commit", "--allow-empty", "-m", "displaced"]);
    let displaced = git(&["rev-parse", "HEAD"]);
    git(&["update-ref", &reference, &displaced, &old_head]);
    record["pending_git"] = json!([]);
    fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
    let _ = rt.shutdown(Duration::from_secs(3));
    drop(rt);

    let restarted = service(&dir);
    let args = json!({"run_id":run_id});
    assert!(restarted.call("run.resume", args).is_err());
    assert_eq!(
        call(&restarted, "run.get", json!({"run_id":run_id}))["git_transaction_pending"],
        true
    );
    let _ = restarted.shutdown(Duration::from_secs(3));
}

#[test]
fn explicit_takeover_keeps_run_identity_and_attaches_only_after_stopping_acp() {
    let (rt, dir) = fixture();
    init_repo(&dir);
    call(
        &rt,
        "settings.set",
        json!({"key":"runs.git_evidence","value":true}),
    );
    let first = start(&rt, &dir);
    submit(&rt, "slow-fixture");
    wait(&rt, "working");
    let takeover = json!({"run_id":first["run_id"],"agent":"structured"});
    assert!(rt.call("run.takeover", takeover.clone()).is_err());
    assert_eq!(count(&dir, "takeover"), 0);
    let cancel = call(
        &rt,
        "agent.cancel",
        json!({"agent":"structured","wait_ms":0}),
    );
    assert_eq!(cancel["requested"], true);
    wait(&rt, "idle");
    let before_takeover = wait_saved(&rt, &first["run_id"]);
    assert!(
        rt.call(
            "run.takeover",
            json!({"run_id":first["run_id"],"agent":"other"}),
        )
        .is_err()
    );
    assert_eq!(count(&dir, "close"), 0);

    assert_eq!(
        before_takeover["submission_settled"], true,
        "{before_takeover}"
    );
    let resumed = call(&rt, "run.takeover", takeover.clone());
    assert_eq!(resumed["driver"], "pty");
    assert_eq!(resumed["run_id"], first["run_id"]);
    assert_ne!(resumed["session"], first["session"]);
    assert!(resumed["pane"].is_string(), "{resumed}");
    assert_eq!(resumed["attached"], true, "{resumed}");
    assert!(resumed["argv"].is_null());
    assert_eq!(count(&dir, "close"), 1);
    assert_eq!(count(&dir, "takeover"), 1);
    assert!(rt.call("run.takeover", takeover).is_err());
    let saved = call(&rt, "run.get", json!({"run_id":first["run_id"]}));
    assert_eq!(saved["driver"], "pty");
    assert_eq!(saved["session"], resumed["session"]);
    let occupant = call(&rt, "agent.get", json!({"agent":"structured"}));
    assert_eq!(occupant["run_id"], first["run_id"]);
    assert_eq!(occupant["session"], resumed["session"]);
    assert_eq!(occupant["pane"], resumed["pane"]);
    assert_eq!(saved["root_run_id"], first["root_run_id"]);
    assert_eq!(saved["parent_run_id"], first["parent_run_id"]);
    assert_eq!(saved["git_final"], false);
    assert_eq!(
        call(&rt, "run.scan", json!({"run_id":first["run_id"]}))["git_final"],
        false
    );
    let timeline = call(&rt, "run.timeline", json!({"run_id":first["run_id"]}));
    let events = timeline["items"].as_array().unwrap();
    let position = |kind: &str| {
        events
            .iter()
            .position(|event| event["kind"] == kind)
            .unwrap()
    };
    assert!(position("writer_stopped") < position("takeover_claimed"));
    assert!(position("takeover_claimed") < position("driver_changed"));
    assert_eq!(count(&dir, "prompt"), 1);
    close(&rt);
}

#[test]
fn grant_owned_live_takeover_is_refused_then_revocation_allows_replacement() {
    let (rt, dir) = fixture();
    let adapter = dir.join("adapter.sh");
    let script = ADAPTER.replace(
        "*'\"method\":\"session/close\"'*) echo close >> requests; if [ \"$fail_close\" = 1 ]; then exit 13; fi; reply '{}' ;;",
        "*'\"method\":\"session/close\"'*) echo close >> requests; touch close-started; while [ ! -e release-close ]; do sleep 0.01; done; reply '{}' ;;",
    );
    assert_ne!(script, ADAPTER, "the fixture close branch must be replaced");
    fs::write(adapter, script).unwrap();

    let parent = call(
        &rt,
        "agent.start",
        json!({
            "name":"takeover-parent", "kind":"fixture", "cwd":dir,
            "argv":["/bin/sh","-c","printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 60"],
            "placement":"tab", "focus":false
        }),
    );
    let parent_session = parent["session"].as_str().unwrap();
    let token_end = Instant::now() + Duration::from_secs(5);
    let token = loop {
        let view = call(&rt, "session.read", json!({"session":parent_session}));
        if let Some(token) = view["text"]
            .as_str()
            .and_then(|text| text.split("TOK=").nth(1))
            .and_then(|text| text.split_whitespace().next())
            .filter(|token| token.starts_with("syt_"))
        {
            break token.to_owned();
        }
        assert!(
            Instant::now() < token_end,
            "pane token did not appear: {view}"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let socket = dir.join("takeover-revoke.sock");
    let (server_rt, server_socket) = (rt.clone(), socket.clone());
    std::thread::spawn(move || server::serve_with(server_rt, &server_socket, &[]).unwrap());
    common::wait_ready(&socket);
    let mut pane = Client::connect(&socket).unwrap();
    let auth = pane.call("core.auth", json!({"token":token})).unwrap();
    let task = pane
        .call(
            "agent.task",
            json!({
                "from":"takeover-parent",
                "new":{"name":"revoked-takeover-child","kind":"fixture","cwd":dir,"driver":"acp"},
                "task":"settle before takeover", "request_id":"takeover-revoke-race"
            }),
        )
        .unwrap();
    let awaited = pane
        .call(
            "agent.await",
            json!({"tasks":[task["task"]],"timeout_ms":5000}),
        )
        .unwrap();
    assert_eq!(awaited["done"][0]["status"], "done", "{awaited}");
    let child = call(&rt, "agent.get", json!({"agent":"revoked-takeover-child"}));
    let run_id = child["run_id"].as_str().unwrap().to_owned();
    wait_saved(&rt, &child["run_id"]);

    let refusal = rt
        .call(
            "run.takeover",
            json!({"run_id":run_id,"agent":"revoked-takeover-child"}),
        )
        .unwrap_err();
    assert_eq!(refusal.code, "unsupported_capability", "{refusal}");
    assert_eq!(count(&dir, "close"), 0);
    assert_eq!(count(&dir, "takeover"), 0);
    let revoked = call(&rt, "token.revoke", json!({"token_id":auth["token_id"]}));
    assert!(
        revoked["stopped"]
            .to_string()
            .contains("revoked-takeover-child"),
        "{revoked}"
    );
    let replacement = call(
        &rt,
        "agent.start",
        json!({
            "name":"revoked-takeover-child", "kind":"fixture", "cwd":dir,
            "driver":"acp", "wait_ready":true
        }),
    );
    let replacement_run = replacement["run_id"].as_str().unwrap().to_owned();
    assert_ne!(replacement_run, child["run_id"]);
    let current = call(&rt, "agent.get", json!({"agent":"revoked-takeover-child"}));
    assert_eq!(current["run_id"], replacement_run, "{current}");
    fs::write(dir.join("release-close"), "go").unwrap();
    close_named(&rt, "revoked-takeover-child");
    rt.shutdown(Duration::from_secs(2));
}

#[test]
fn takeover_uses_confirmed_group_stop_when_session_close_fails() {
    let (rt, dir) = fixture();
    let first = start(&rt, &dir);
    submit(&rt, "close-failure");
    wait(&rt, "idle");
    wait_saved(&rt, &first["run_id"]);
    let resumed = call(
        &rt,
        "run.takeover",
        json!({"run_id":first["run_id"],"agent":"structured"}),
    );
    assert_eq!(resumed["driver"], "pty");
    assert_eq!(resumed["run_id"], first["run_id"]);
    assert_eq!(count(&dir, "close"), 1);
    assert_eq!(count(&dir, "takeover"), 1);
    close(&rt);
}

#[test]
fn takeover_accepts_a_fresh_idle_run_and_a_preclosed_durable_source() {
    let (rt, dir) = fixture();
    let first = start(&rt, &dir);
    let agent = call(
        &rt,
        "agent.close",
        json!({"agent":"structured","confirm":true}),
    );
    assert_eq!(agent["closed"], true);
    wait_saved(&rt, &first["run_id"]);
    let resumed = call(
        &rt,
        "run.takeover",
        json!({"run_id":first["run_id"],"agent":"structured"}),
    );
    assert_eq!(resumed["run_id"], first["run_id"]);
    assert_eq!(resumed["attached"], true);
    assert_eq!(resumed["continuity_confirmed"], false);
    let saved = call(&rt, "run.get", json!({"run_id":first["run_id"]}));
    assert_eq!(saved["driver"], "pty");
    assert_eq!(saved["state"], "unknown");
    close(&rt);
}

#[test]
fn nested_takeover_preserves_parent_and_root_lineage() {
    let (rt, dir) = fixture();
    let parent = start(&rt, &dir);
    let child = call(
        &rt,
        "agent.start",
        json!({"name":"nested","kind":"fixture","driver":"acp","cwd":dir,"parent":"structured","wait_ready":true}),
    );
    assert_eq!(child["parent_run_id"], parent["run_id"]);
    assert_eq!(child["root_run_id"], parent["root_run_id"]);
    close_named(&rt, "nested");
    wait_saved(&rt, &child["run_id"]);
    let resumed = call(
        &rt,
        "run.takeover",
        json!({"run_id":child["run_id"],"agent":"nested"}),
    );
    let saved = call(&rt, "run.get", json!({"run_id":child["run_id"]}));
    assert_eq!(resumed["driver"], "pty");
    assert_eq!(saved["parent_run_id"], parent["run_id"]);
    assert_eq!(saved["root_run_id"], parent["root_run_id"]);
    let child = call(&rt, "agent.get", json!({"agent":"nested"}));
    assert_eq!(child["parent"], "structured", "{child}");
    assert_eq!(child["parent_run_id"], parent["run_id"], "{child}");
    assert_eq!(child["run_id"], resumed["run_id"]);
    close_named(&rt, "nested");
    close(&rt);
}

#[test]
fn claimed_takeover_is_not_prunable_while_pty_is_starting() {
    let (rt, dir) = fixture();
    let first = start(&rt, &dir);
    close(&rt);
    wait_saved(&rt, &first["run_id"]);
    let run_id = first["run_id"].as_str().unwrap().to_owned();
    let owner = rt.clone();
    let takeover = std::thread::spawn(move || {
        call(
            &owner,
            "run.takeover",
            json!({"run_id":run_id,"agent":"structured"}),
        )
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    while count(&dir, "takeover") == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(count(&dir, "takeover"), 1);
    let plan = call(&rt, "run.prune", json!({"all":true}));
    assert!(
        !plan["run_ids"]
            .as_array()
            .unwrap()
            .contains(&first["run_id"])
    );
    let resumed = takeover.join().unwrap();
    assert_eq!(resumed["attached"], true);
    close(&rt);
}

#[test]
fn an_unavailable_adapter_cannot_fall_through_to_a_pty_after_launch() {
    let (rt, dir) = fixture();
    let override_result = rt.call(
        "agent.start",
        json!({"name":"override","kind":"fixture","driver":"acp","cwd":dir,"mode":"unsafe"}),
    );
    assert!(override_result.is_err());
    assert_eq!(count(&dir, "new"), 0);
    let missing = rt
        .call(
            "agent.start",
            json!({"name":"absent","kind":"generic","driver":"acp","cwd":dir}),
        )
        .unwrap_err();
    assert_eq!(missing.code, "unsupported_driver");
    let bad = dir.join("bad.sh");
    fs::write(&bad, "echo started >> launches\nexit 4\n").unwrap();
    let profile = format!(
        "id=\"bad\"\nversion=\"1\"\nengine=1\n[launch]\ncommand=[\"/bin/cat\"]\n[drivers.acp]\ncommand=[\"/bin/sh\",\"{}\"]\n",
        bad.display()
    );
    call(&rt, "agent.manifest_load", json!({"json":profile}));
    assert!(
        rt.call(
            "agent.start",
            json!({"name":"bad","kind":"bad","driver":"auto","cwd":dir})
        )
        .is_err()
    );
    assert_eq!(
        fs::read_to_string(dir.join("launches")).unwrap(),
        "started\n"
    );
    assert!(rt.call("agent.get", json!({"agent":"bad"})).is_err());
}
