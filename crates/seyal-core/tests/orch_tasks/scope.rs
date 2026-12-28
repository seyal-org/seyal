//! Admission, approval and delivery must agree on the physical target.
use super::*;

fn launch(rt: &Arc<Runtime>, name: &str, cwd: &Path) {
    let mut spec = tab_child(name);
    spec["cwd"] = json!(cwd);
    ok(rt, "agent.start", spec);
    idle(rt, name);
}

#[test]
fn conflicting_or_unapproved_worktree_roots_are_rejected_before_creation() {
    let rt = Runtime::new();
    let here = git_repo("scope-origin");
    let other = git_repo("scope-target");
    launch(&rt, "scope-owner", &here);
    let mut spec = new_child("never-created");
    spec["cwd"] = json!(here);
    spec["worktree"] = json!({"repo":other,"name":"denied-worktree"});
    let task = |spec: &Value| {
        let error = rt
            .call(
                "agent.task",
                json!({
                    "from":"scope-owner","new":spec,"task":"sensitive selection"
                }),
            )
            .unwrap_err();
        common::not_locked(&format!("{}: {}", error.code, error.message));
        error
    };
    let first = task(&spec);
    assert_eq!(
        (first.code.as_str(), first.message.as_str()),
        (
            "invalid_params",
            "worktree:false conflicts with new.worktree"
        )
    );
    spec["cwd"] = Value::Null;
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.cross_workspace","value":false,"confirm":true}),
    );
    let denied = task(&spec);
    assert_eq!(
        (denied.code.as_str(), denied.message.as_str()),
        (
            "cross_workspace_disabled",
            "agents.cross_workspace is off; this hand-off did not start an agent or send content"
        )
    );
    assert!(
        rt.call("agent.get", json!({"agent":"never-created"}))
            .is_err()
    );
    assert!(!other.join("worktrees").exists());
    assert!(!here.join("worktrees").exists());
}

#[test]
fn existing_workers_and_threads_cannot_bypass_cross_folder_policy() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    launch(&rt, "source", &common::unique_dir("scope-from"));
    launch(&rt, "target", &common::unique_dir("scope-to"));
    let original = ok(
        &rt,
        "agent.task",
        json!({
            "from":"source", "to":"target", "task":"allowed first turn"
        }),
    );
    let task = original["task"].as_str().unwrap();
    until("initial authorized handoff", || {
        screen(&rt, "target")
            .contains("got: allowed first turn")
            .then_some(())
    });
    report(&rt, &sock, "target", task, "finished first turn");
    let result = await_rt(&rt, task, 15000);
    assert_eq!(result["status"], "done", "{result}");
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.cross_workspace","value":false,"confirm":true}),
    );
    for mut selector in [json!({"to":"target"}), json!({"thread":original["task"]})] {
        selector["from"] = json!("source");
        selector["task"] = json!("do not disclose");
        selector["access"] = json!("read");
        let error = rt.call("agent.task", selector).unwrap_err();
        assert_eq!(error.code, "cross_workspace_disabled", "{error}");
    }
    assert!(!screen(&rt, "target").contains("do not disclose"));
}

#[test]
fn a_queued_task_never_types_after_the_worker_changes_directory() {
    let rt = Runtime::new();
    let here = common::unique_dir("delivery-original");
    let other = common::unique_dir("delivery-shifted");
    let gate = here.join("release");
    let script = format!(
        r#"echo starting
while [ ! -f "$1" ]; do sleep 0.05; done
cd "$2" || exit 2
{STANDIN}"#
    );
    let started = ok(
        &rt,
        "agent.task",
        json!({
            "new":{"name":"drifting", "kind":"standin", "placement":"tab",
                   "cwd":here, "argv":["/bin/sh","-c",script,"fixture",gate,other]},
            "task":"private handoff","delivery_timeout_secs":20
        }),
    );
    let id = started["task"].as_str().unwrap();
    until("waiting for the ready prompt", || {
        let v = ok(&rt, "agent.await", json!({"tasks":[id],"timeout_ms":1}));
        (v["pending"][0]["status"] == "queued" && screen(&rt, "drifting").contains("starting"))
            .then_some(())
    });
    std::fs::write(&gate, b"release").unwrap();
    let result = await_rt(&rt, id, 15000);
    assert_eq!(result["status"], "undelivered", "{result}");
    assert_eq!(result["delivery"], "target_scope_changed", "{result}");
    assert!(!screen(&rt, "drifting").contains("private handoff"));
}

#[test]
fn delegation_reports_an_undelivered_prompt_when_the_target_moves() {
    let rt = Runtime::new();
    let here = common::unique_dir("delegate-origin");
    let other = common::unique_dir("delegate-target");
    launch(&rt, "parent", &here);
    let script = format!("cd \"$1\" || exit 2\n{STANDIN}");
    let result = ok(
        &rt,
        "agent.delegate",
        json!({
            "parent":"parent","name":"moved","kind":"standin","cwd":here,"access":"read",
            "argv":["/bin/sh","-c",script,"fixture",other],"prompt":"do not type"
        }),
    );
    assert_eq!(result["prompt_submitted"], false, "{result}");
    let receipt = ok(&rt, "agent.delegation", json!({"task":result["task"]}));
    assert_eq!(receipt["status"], "undelivered", "{receipt}");
    assert!(!screen(&rt, "moved").contains("do not type"));
}
