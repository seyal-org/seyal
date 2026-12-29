//! Persistent built-in-style agents can settle managed work from fresh screen evidence.
mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(rt: &Arc<Runtime>, action: &str, params: Value) -> Value {
    rt.call(action, params)
        .unwrap_or_else(|e| panic!("{action}: {} {}", e.code, e.message))
}

fn until<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(30));
    }
}

fn state(rt: &Arc<Runtime>, name: &str) -> Value {
    ok(rt, "agent.get", json!({"agent": name}))
}

fn setup(rt: &Arc<Runtime>) {
    ok(
        rt,
        "settings.set",
        json!({"key":"agent.settle_ms", "value":200}),
    );
}

fn shell(script: String) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), script]
}

fn observed_turn_script(release_file: &Path) -> String {
    format!(
        "stty -echo; printf '\\033[2J\\033[H────────\\r\\n❯ '; \\
         IFS= read -r task || exit; \\
         printf '\\033[2J\\033[Hesc to interrupt\\r\\n'; \\
         '{}' agent report working >/dev/null 2>&1; \\
         printf 'still working\\r\\n'; \\
         while [ ! -e '{}' ]; do sleep 0.03; done; \\
         '{}' agent report idle >/dev/null 2>&1; \\
         printf '\\033[2J\\033[H────────\\r\\n❯ '; \\
         while IFS= read -r task; do :; done",
        env!("CARGO_BIN_EXE_seyalctl"),
        release_file.display(),
        env!("CARGO_BIN_EXE_seyalctl"),
    )
}

fn repository(name: &str) -> PathBuf {
    let repo = common::unique_dir(name);
    let output = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["init", "-q", "-b", "main"])
        .output()
        .unwrap();
    assert!(output.status.success(), "git init: {:?}", output.stderr);
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    for args in [
        vec!["add", "base.txt"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "base",
        ],
    ] {
        let output = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git command failed: {:?}",
            output.stderr
        );
    }
    repo
}

#[test]
fn a_persistent_built_in_style_worker_settles_its_child_group_from_the_screen() {
    let rt = Runtime::new();
    setup(&rt);
    let root = common::unique_dir("observed-child-settlement");
    let release = root.join("release-turn");
    ok(
        &rt,
        "agent.start",
        json!({"name":"parent", "kind":"generic", "argv":shell("stty -echo; printf '> '; while IFS= read -r line; do :; done".into())}),
    );
    until("parent prompt", || {
        (state(&rt, "parent")["lifecycle_state"] == "idle").then_some(())
    });
    ok(
        &rt,
        "agent.start",
        json!({
            "name":"worker", "kind":"claude", "parent":"parent",
            "argv":shell(observed_turn_script(&release)),
        }),
    );
    until("worker prompt", || {
        (state(&rt, "worker")["lifecycle_state"] == "idle").then_some(())
    });
    let after = rt.last_seq();
    let task = ok(
        &rt,
        "agent.task",
        json!({"from":"parent", "to":"worker", "task":"perform the turn"}),
    )["task"]
        .clone();
    let submission = until("managed task delivery to start a turn", || {
        let view = state(&rt, "worker");
        (!view["submission"].is_null()).then_some(view["submission"].clone())
    });
    let working = until("screen-recognized work", || {
        let view = state(&rt, "worker");
        (view["lifecycle_state"] == "working"
            && view["text"]
                .as_str()
                .is_some_and(|t| t.contains("still working")))
        .then_some(view)
    });
    assert_eq!(
        working["submission"], submission,
        "work belongs to the current submission"
    );
    assert_eq!(
        working["submission_settled"], false,
        "unstamped work hint is not completion"
    );
    assert_eq!(
        ok(&rt, "agent.children", json!({"agent":"parent"}))["all_children_settled"],
        false
    );
    let context = &working["current_task"];
    assert_eq!(context["id"], task, "{working}");
    assert_eq!(context["run_id"], working["run_id"]);
    assert_eq!(context["submission_generation"], submission["generation"]);
    assert!(!context.to_string().contains("perform the turn"));
    assert!(state(&rt, "parent")["current_task"].is_null());
    std::fs::write(&release, "go").unwrap();
    let screen_idle = until("the worker's recognized prompt to settle", || {
        let view = state(&rt, "worker");
        (view["lifecycle_state"] == "idle").then_some(view)
    });
    assert_eq!(screen_idle["process"]["exited"], false, "{screen_idle}");
    let settled = until("screen-recognized idle to settle the child group", || {
        let view = ok(&rt, "agent.children", json!({"agent":"parent"}));
        (view["all_children_settled"] == true).then_some(view)
    });
    assert_eq!(settled["children"][0]["agent"], "worker", "{settled}");
    let worker = state(&rt, "worker");
    assert_eq!(worker["submission"], submission, "{worker}");
    assert_eq!(worker["submission_settled"], true, "{worker}");
    assert_eq!(
        worker["process"]["exited"], false,
        "worker remains reusable"
    );
    let task_result = until("task driver to infer the observed turn", || {
        let view = ok(
            &rt,
            "agent.await",
            json!({"tasks":[task], "timeout_ms":100}),
        );
        view["done"].as_array()?.first().cloned()
    });
    assert_eq!(
        task_result["result"],
        Value::Null,
        "a hint is not a reported reply"
    );
    assert!(state(&rt, "worker")["current_task"].is_null());
    assert_eq!(
        task_result["inferred"]["source"], "unavailable",
        "{task_result}"
    );
    assert_eq!(task_result["inferred"]["untrusted"], true, "{task_result}");
    let events = ok(&rt, "events.poll", json!({"after":after}));
    let finished = events
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| {
            event["kind"] == "agent.state"
                && event["data"]["turn_finished"] == true
                && event["data"]["submission"] == submission
        })
        .count();
    assert_eq!(finished, 1, "{events}");

    let next = ok(
        &rt,
        "agent.prompt",
        json!({"agent":"worker", "text":"start another turn"}),
    )["submission"]
        .clone();
    assert_ne!(next, submission, "each turn gets its own generation");
    let pending = state(&rt, "worker");
    assert_eq!(pending["submission"], next, "{pending}");
    assert_eq!(pending["submission_settled"], false, "{pending}");
    assert_eq!(
        ok(&rt, "agent.children", json!({"agent":"parent"}))["all_children_settled"],
        false,
        "the new turn reopens the child group"
    );
}

#[test]
fn a_settled_observed_fan_attempt_frees_its_slot_for_the_next_attempt() {
    let rt = Runtime::new();
    setup(&rt);
    let repo = repository("observed-fan-settlement");
    let first_worktree = || {
        let status = ok(&rt, "fan.status", json!({"id":"observed-fan"}));
        status["attempts"][0]["worktree"]
            .as_str()
            .map(PathBuf::from)
    };
    let worker = "stty -echo; printf 'started:%s\\n' \"$SEYAL_AGENT_NAME\" > fan-started; printf '\\033[2J\\033[H────────\\r\\n❯ '; IFS= read -r task || exit; printf '\\033[2J\\033[Hesc to interrupt\\r\\n'; '{ctl}' agent report working >/dev/null 2>&1; printf 'still working\\r\\n'; if [ \"$SEYAL_AGENT_NAME\" = observed-fan-0 ]; then while [ ! -e release-turn ]; do sleep 0.03; done; '{ctl}' agent report idle >/dev/null 2>&1; printf '\\033[2J\\033[H────────\\r\\n❯ '; fi; while IFS= read -r task; do :; done";
    let worker = worker.replace("{ctl}", env!("CARGO_BIN_EXE_seyalctl"));
    let started = ok(
        &rt,
        "fan.start",
        json!({
            "id":"observed-fan", "repo":repo, "prompt":"perform the turn", "max_parallel":1,
            "attempts":[
                {"kind":"claude", "argv":["/bin/sh", "-c", worker]},
                {"kind":"claude", "argv":["/bin/sh", "-c", worker]},
            ]
        }),
    );
    assert_eq!(started["attempts"][0]["status"], "started", "{started}");
    assert_eq!(started["attempts"][1]["status"], "pending", "{started}");
    let worktree = until("first attempt worktree", first_worktree);
    until("the fan worker to show fresh work", || {
        state(&rt, "observed-fan-0")["text"]
            .as_str()
            .is_some_and(|text| text.contains("still working"))
            .then_some(())
    });
    let busy = ok(&rt, "fan.status", json!({"id":"observed-fan"}));
    assert_eq!(busy["attempts"][1]["status"], "pending", "{busy}");
    std::fs::write(worktree.join("release-turn"), "go").unwrap();
    let idle = until("the fan worker's recognized prompt to settle", || {
        let view = state(&rt, "observed-fan-0");
        (view["lifecycle_state"] == "idle").then_some(view)
    });
    assert_eq!(idle["process"]["exited"], false, "{idle}");
    assert_eq!(idle["submission_settled"], true, "{idle}");
    let advanced = until("fan to launch the next attempt", || {
        let status = ok(&rt, "fan.status", json!({"id":"observed-fan"}));
        (status["attempts"][1]["status"] == "started").then_some(status)
    });
    assert_eq!(advanced["attempts"][0]["status"], "started", "{advanced}");
    assert_eq!(advanced["attempts"][1]["status"], "started", "{advanced}");
    assert!(
        worktree.join("fan-started").is_file(),
        "first worker stayed alive"
    );
    until("the second persistent worker to start", || {
        state(&rt, "observed-fan-1")["process"]["exited"]
            .as_bool()
            .map(|exited| !exited)
    });
}
