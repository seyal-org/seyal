use crate::{
    runtime::Runtime,
    test_support::{remove_own, unique_dir},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const SIMPLE: &str = "name = 'Build sample'\nplace = 'mac'\n[[steps]]\ncommand = 'printf sample'\n";

#[test]
fn workflow_actions_are_registered_and_buffer_actions_keep_their_contract() {
    let rt = Runtime::new();
    for action in [
        "list", "get", "check", "save", "delete", "import", "run", "stop", "resume", "runs",
    ] {
        assert!(
            crate::runtime::spec_of(&format!("workflow.{action}")).is_some(),
            "{action}"
        );
    }
    rt.call("buffer.set", json!({"name":"sample","text":"plain text"}))
        .unwrap();
    assert_eq!(
        rt.call("buffer.get", json!({"name":"sample"})).unwrap()["text"],
        "plain text"
    );
}

#[test]
fn workflow_actions_search_and_undo() {
    let rt = Runtime::new();
    rt.as_local_edit_client(|| {
        let saved = rt
            .call("workflow.save", json!({"id":"sample","source":SIMPLE}))
            .unwrap();
        assert_eq!(saved["name"], "Build sample");
        let list = rt.call("workflow.list", json!({"query":"printf"})).unwrap();
        assert_eq!(list["items"][0]["id"], "sample");
        let deleted = rt.call("workflow.delete", json!({"id":"sample"})).unwrap();
        rt.call(
            "edit.undo",
            json!({"expected_revision":deleted["undo_revision"]}),
        )
        .unwrap();
        let restored = rt.call("workflow.get", json!({"id":"sample"})).unwrap();
        assert_eq!(restored["source"], SIMPLE);
        rt.call("edit.redo", json!({})).unwrap();
        assert_eq!(
            rt.call("workflow.get", json!({"id":"sample"}))
                .unwrap_err()
                .code,
            "not_found"
        );
    });
}

#[test]
fn workflow_actions_import_three_formats_with_a_line_error() {
    let rt = Runtime::new();
    let result = rt
        .call(
            "workflow.import",
            json!({"files":[
        {"format":"toml","source":SIMPLE},
        {"format":"yaml","source":"name: sample\ncommand: printf yaml\n"},
        {"format":"json","source":r#"{"name":"sample","commands":["printf json"]}"#},
        {"format":"toml","source":"name = 'broken'\n[[steps]]\ncommand = 1\n"},
    ],"history_shell":"zsh","history":[": 42:0;printf history"]}),
        )
        .unwrap();
    assert_eq!(result["files"]["items"].as_array().unwrap().len(), 3);
    assert_eq!(result["files"]["errors"][0]["index"], 3);
    assert!(
        result["files"]["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("line")
    );
    assert_eq!(
        result["history"]["items"][0]["steps"][0]["command"],
        "printf history"
    );
    assert_eq!(
        rt.call("workflow.list", json!({})).unwrap()["items"],
        json!([])
    );
}

#[test]
fn workflow_actions_project_review_is_path_and_content_bound() {
    let dir = unique_dir("workflow-project");
    std::fs::create_dir_all(&dir).unwrap();
    let rt = Runtime::new();
    rt.call("files.roots", json!({"set":[dir]})).unwrap();
    let args = json!({"project":dir,"id":"sample","source":SIMPLE});
    rt.call("workflow.save", args).unwrap();
    let args = json!({"project":dir,"id":"sample"});
    let check = rt.call("workflow.check", args.clone()).unwrap();
    assert_eq!(check["review"], "show_commands");
    let mut run = args.clone();
    run["shell"] = json!("bash");
    run["review_revision"] = check["revision"].clone();
    let first = rt.call("workflow.run", run.clone()).unwrap();
    assert!(first["run_id"].is_string());
    wait_for(&rt, &first["run_id"], |row| row["steps"][0] == "Passed");
    let folder = dir.join(".seyal/workflows");
    std::fs::rename(folder.join("sample.toml"), folder.join("renamed.toml")).unwrap();
    run["id"] = json!("renamed");
    assert_eq!(
        rt.call("workflow.run", run.clone()).unwrap()["review"],
        "show_commands"
    );
    let renamed = rt
        .call("workflow.check", json!({"project":dir,"id":"renamed"}))
        .unwrap();
    run["review_revision"] = renamed["revision"].clone();
    let renewed = rt.call("workflow.run", run.clone()).unwrap();
    wait_for(&rt, &renewed["run_id"], |row| row["steps"][0] == "Passed");
    std::fs::write(
        folder.join("renamed.toml"),
        SIMPLE.replace("printf sample", "printf changed"),
    )
    .unwrap();
    let changed = rt
        .call("workflow.check", json!({"project":dir,"id":"renamed"}))
        .unwrap();
    assert_eq!(changed["review"], "show_commands");
    assert_ne!(changed["revision"], renamed["revision"]);
    assert_eq!(
        rt.call("workflow.run", run).unwrap()["review"],
        "show_commands"
    );
    remove_own(dir).unwrap();
}

#[test]
fn workflow_actions_fail_resume_hide_secrets_and_show_one_activity_row() {
    let dir = unique_dir("workflow-run");
    let state = unique_dir("workflow-private-records");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    let rt = Runtime::try_with_state(Some(state.join("layout.json"))).unwrap();
    let source = r#"
name = "Private sample"
place = "mac"
[[prompts]]
name = "key"
kind = "secret"
[[steps]]
command = 'test ! -f first && touch first'
[[steps]]
command = 'test -f ready'
[[steps]]
command = 'touch {{key}}'
"#;
    let saved = rt
        .call("workflow.save", json!({"id":"sample","source":source}))
        .unwrap();
    let run = rt
        .call(
            "workflow.run",
            json!({"id":"sample","cwd":dir,"shell":"bash",
                "revision":saved["revision"],"secrets":{"key":"sensitive-test-value"}
            }),
        )
        .unwrap();
    let id = &run["run_id"];
    let failed = wait_for(&rt, id, |row| row["steps"][1] == "Failed");
    assert_eq!(failed["steps"], json!(["Passed", "Failed", "NotStarted"]));
    std::fs::write(dir.join("ready"), "").unwrap();
    rt.call("workflow.resume", json!({"run_id":id})).unwrap();
    wait_for(&rt, id, |row| row["steps"][2] == "Passed");
    assert!(dir.join("sensitive-test-value").exists());
    let activity = rt
        .call("activity.state", json!({"processes":false}))
        .unwrap();
    assert_eq!(
        activity["background"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["id"] == *id)
            .count(),
        1
    );
    assert!(!activity.to_string().contains("sensitive-test-value"));
    let disk = std::fs::read_to_string(state.join("workflow-runs.json")).unwrap();
    assert!(!disk.contains("sensitive-test-value"));
    assert!(!disk.contains("touch"));
    rt.shutdown(Duration::from_secs(2));
    drop(rt);
    remove_own(state).unwrap();
    remove_own(dir).unwrap();
}

fn wait_for(rt: &std::sync::Arc<Runtime>, id: &Value, done: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        let runs = rt.call("workflow.runs", json!({})).unwrap();
        let row = runs
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["run_id"] == *id)
            .unwrap();
        if done(row) {
            return row.clone();
        }
        assert!(Instant::now() < end, "{row}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn workflow_actions_confirm_protected_server_for_each_run() {
    let rt = Runtime::new();
    rt.call(
        "host.add",
        json!({
            "label":"orders-db","host":"orders-db.invalid","environment":"prod",
        }),
    )
    .unwrap();
    let source = r#"
name = "Inspect selected server"
place = "mac"
[[prompts]]
name = "server"
kind = "server"
[[steps]]
command = 'printf "%s" {{server}}'
"#;
    let saved = rt
        .call("workflow.save", json!({"id":"inspect","source":source}))
        .unwrap();
    let args = json!({"id":"inspect","shell":"bash","revision":saved["revision"],"answers":{"server":"orders-db"}});
    let ask = rt.call("workflow.run", args.clone()).unwrap();
    assert_eq!(ask["review"], "ask_production");
    assert_eq!(ask["protected_targets"][0]["target"], "orders-db");
    assert_eq!(rt.call("workflow.runs", json!({})).unwrap(), json!([]));
    let mut approved = args;
    approved["confirm_target"] = ask["confirm_target"].clone();
    let run = rt.call("workflow.run", approved.clone()).unwrap();
    wait_for(&rt, &run["run_id"], |row| row["steps"][0] == "Passed");
    let replay = rt.call("workflow.run", approved).unwrap();
    assert_eq!(replay["review"], "ask_production");
    assert_ne!(replay["confirm_target"], ask["confirm_target"]);

    // A saved-host pane requires the same decision even with no prompt values.
    // The fixture attaches synthetic, protected metadata to a local child.
    let session = rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","exec sleep 10"]}),
        )
        .unwrap();
    let sid = session["session"].as_str().unwrap();
    {
        use crate::sync::LockExt;
        let mut table = rt.st.meta.locked();
        let metadata = table.entry(sid.into()).or_default();
        metadata.host = Some("orders-db".into());
        metadata.environment = Some("prod".into());
    }
    rt.call(
        "workflow.save",
        json!({"id":"no-questions","source":SIMPLE}),
    )
    .unwrap();
    let review = rt
        .call("workflow.run", json!({"id":"no-questions","session":sid}))
        .unwrap();
    assert_eq!(review["review"], "ask_production");
    assert_eq!(review["protected_targets"][0]["target"], "orders-db");
    assert_eq!(
        rt.call("workflow.runs", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    rt.call("session.close", json!({"session":sid})).unwrap();
}

#[test]
fn workflow_actions_reject_unattended_starts_and_restricted_agents() {
    use crate::access::{Caller, with_caller};
    let rt = Runtime::new();
    rt.call("workflow.save", json!({"id":"sample","source":SIMPLE}))
        .unwrap();
    let agent = Caller {
        scopes: vec!["read".into(), "input".into(), "control".into()],
        sessions: Some(vec!["limited-pane".into()]),
        ..Caller::full()
    };
    with_caller(Some(agent), || {
        let denied = rt
            .call(
                "workflow.run",
                json!({"id":"sample","session":"limited-pane"}),
            )
            .unwrap_err();
        assert_eq!(denied.code, "denied");
        let denied = rt
            .call("workflow.save", json!({"id":"other","source":SIMPLE}))
            .unwrap_err();
        assert_eq!(denied.code, "denied");
    });
    rt.without_edit_recording(|| {
        let denied = rt
            .call("workflow.run", json!({"id":"sample","shell":"bash"}))
            .unwrap_err();
        assert_eq!(denied.code, "denied");
    });
    let refused = rt
        .call(
            "approval.request",
            json!({
                "action":"workflow.run","params":{"id":"sample","answers":{"secret":"fixture"}},
            }),
        )
        .unwrap_err();
    assert_eq!(refused.code, "denied");
    assert!(!refused.message.contains("fixture"));
    assert_eq!(rt.call("workflow.runs", json!({})).unwrap(), json!([]));
}

#[test]
fn workflow_actions_stop_and_reload_private_records() {
    let dir = unique_dir("workflow-state");
    std::fs::create_dir_all(&dir).unwrap();
    let workspace = unique_dir("workflow-commands");
    std::fs::create_dir_all(&workspace).unwrap();
    let file = dir.join("layout.json");
    let rt = Runtime::try_with_state(Some(file.clone())).unwrap();
    let source = r#"
name = "Stop after first"
place = "mac"
[[steps]]
command = 'touch first'
[[steps]]
command = 'touch active; exec sleep 30'
[[steps]]
command = 'touch unexpected'
"#;
    rt.call("workflow.save", json!({"id":"stop","source":source}))
        .unwrap();
    let run = rt
        .call(
            "workflow.run",
            json!({"id":"stop","cwd":workspace,"shell":"bash"}),
        )
        .unwrap();
    let id = run["run_id"].clone();
    wait_for(&rt, &id, |row| {
        row["steps"][1] == "Running" && workspace.join("active").is_file()
    });
    rt.call("workflow.stop", json!({"run_id":id})).unwrap();
    let stopped = wait_for(&rt, &id, |row| row["active"] == false);
    assert_eq!(stopped["steps"], json!(["Passed", "Unknown", "NotStarted"]));
    let report = rt.shutdown(Duration::from_secs(2));
    assert_eq!(report.abandoned_threads, 0);
    drop(rt);
    let rt = Runtime::try_with_state(Some(file)).unwrap();
    assert_eq!(
        rt.call("workflow.get", json!({"id":"stop"})).unwrap()["source"],
        source
    );
    let rows = rt.call("workflow.runs", json!({})).unwrap();
    assert_eq!(rows[0]["steps"], stopped["steps"]);
    assert!(!workspace.join("unexpected").exists());
    rt.shutdown(Duration::from_secs(2));
    drop(rt);
    remove_own(workspace).unwrap();
    remove_own(dir).unwrap();
}

#[test]
fn workflow_actions_agent_save_needs_the_person_even_with_approve_scope() {
    use crate::access::{Caller, with_caller};
    let rt = Runtime::new();
    let agent = Caller {
        scopes: vec!["read".into(), "control".into(), "approve".into()],
        ..Caller::full()
    };
    let params = json!({"id":"proposal","source":SIMPLE});
    let approval = with_caller(Some(agent.clone()), || {
        assert_eq!(
            rt.call("workflow.save", params.clone()).unwrap_err().code,
            "approval_required"
        );
        let approval = rt
            .call(
                "approval.request",
                json!({
                    "action":"workflow.save","params":params,
                }),
            )
            .unwrap();
        assert_eq!(
            rt.call(
                "request.answer",
                json!({"id":approval["request"],"approve":true})
            )
            .unwrap_err()
            .code,
            "denied"
        );
        approval
    });
    rt.call(
        "request.answer",
        json!({"id":approval["request"],"approve":true}),
    )
    .unwrap();
    with_caller(Some(agent), || {
        rt.call(
            "approval.run",
            json!({
                "approval":approval["approval"],"nonce":approval["nonce"],
                "action":"workflow.save","params":params,
            }),
        )
        .unwrap();
    });
    assert_eq!(
        rt.call("workflow.get", json!({"id":"proposal"})).unwrap()["source"],
        SIMPLE
    );
    assert_eq!(rt.call("workflow.runs", json!({})).unwrap(), json!([]));
}

#[test]
fn workflow_actions_empty_preview_keeps_secret_values_out_of_replies() {
    let rt = Runtime::new();
    let source = r#"
name = "Preview"
place = "mac"
[[prompts]]
name = "label"
kind = "text"
[[prompts]]
name = "key"
kind = "secret"
[[steps]]
command = 'printf "%s %s" {{label}} {{key}}'
"#;
    let check = rt
        .call("workflow.check", json!({"source":source,"shell":"bash"}))
        .unwrap();
    assert_eq!(check["preview"]["missing"], json!(["label"]));
    let check = rt
        .call(
            "workflow.check",
            json!({
                "source":source,"shell":"bash","answers":{"label":"two words"}
            }),
        )
        .unwrap();
    assert!(
        check["preview"]["commands"][0]
            .as_str()
            .unwrap()
            .contains("'two words'")
    );
    assert!(!check.to_string().contains("private-preview-fixture"));
    assert_eq!(rt.call("workflow.runs", json!({})).unwrap(), json!([]));
}

#[cfg(test)]
mod real_shell {
    use super::*;

    #[test]
    fn workflow_actions_type_only_leaves_command_unsubmitted_in_a_real_shell() {
        let dir = unique_dir("workflow-type");
        std::fs::create_dir_all(&dir).unwrap();
        // A prompt of its own: the usual one holds the machine's name, and a long name would break
        // the typed line in the middle of the words the test looks for.
        std::fs::write(dir.join(".bash_profile"), "PS1='$ '\n").unwrap();
        let rt = Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
        let bash =
            crate::platform::find_on_path("bash").expect("bash for the shell integration test");
        let session = rt.reserve_session_id().unwrap();
        // A dedicated startup environment keeps this real login shell away from user dotfiles.
        rt.spawn_session_for_with_meta(
            &session,
            &[],
            None,
            None,
            Some(&dir),
            &[
                ("SHELL".into(), bash.to_str().unwrap().into()),
                ("HOME".into(), dir.to_str().unwrap().into()),
                ("INPUTRC".into(), "/dev/null".into()),
                ("SEYAL_SHELL_INTEGRATION".into(), "1".into()),
            ],
            crate::pane_env::PaneRef::Uncredentialed,
            Default::default(),
        )
        .unwrap();
        let pane = rt.get(&session).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !pane.shell_at_prompt() {
            assert!(Instant::now() < until, "bash did not report an idle prompt");
            std::thread::sleep(Duration::from_millis(10));
        }
        rt.call("workflow.save", json!({
        "id":"type","source":"name = 'Type sample'\nplace = 'mac'\n[[steps]]\ncommand = 'touch marker'\n",
    })).unwrap();
        assert_eq!(
            rt.call(
                "workflow.run",
                json!({"id":"type","session":session,"type_only":true})
            )
            .unwrap()["typed"],
            true,
        );
        // The shell must have received the text, with the file assertion made after the echo.
        let observed = rt
            .call(
                "session.wait",
                json!({"session":session,"contains":"touch marker","timeout_ms":20000}),
            )
            .unwrap();
        assert_eq!(observed["matched"], true);
        assert!(!dir.join("marker").exists());
        assert_eq!(rt.call("workflow.runs", json!({})).unwrap(), json!([]));
        rt.call("session.send_key", json!({"session":session,"key":"Enter"}))
            .unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !dir.join("marker").exists() {
            assert!(
                Instant::now() < until,
                "the typed command was not at the prompt"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(pane);
        rt.shutdown(Duration::from_secs(2));
        drop(rt);
        remove_own(dir).unwrap();
    }
}

#[test]
fn workflow_actions_never_render_a_stale_secret_as_plain_text() {
    let rt = Runtime::new();
    let source = r#"
name = "Change prompt"
place = "mac"
[[prompts]]
name = "value"
kind = "secret"
[[steps]]
command = 'printf "%s" {{value}}'
"#;
    let first = rt
        .call("workflow.save", json!({"id":"change","source":source}))
        .unwrap();
    let second = rt
        .call(
            "workflow.save",
            json!({
                "id":"change","source":source.replace("secret", "text"),"revision":first["revision"]
            }),
        )
        .unwrap();
    for (revision, code) in [
        (&first["revision"], "conflict"),
        (&second["revision"], "invalid_params"),
    ] {
        let error = rt.call("workflow.run", json!({
            "id":"change","revision":revision,"shell":"bash","secrets":{"value":"private-fixture"}
        })).unwrap_err();
        assert_eq!(error.code, code);
        assert!(!error.message.contains("private-fixture"));
    }
    assert_eq!(rt.call("workflow.runs", json!({})).unwrap(), json!([]));
}

#[test]
fn workflow_actions_clean_up_the_completed_steps_process_group() {
    let dir = unique_dir("workflow-group");
    std::fs::create_dir_all(&dir).unwrap();
    let rt = Runtime::new();
    let source = r#"
name = "Private process group"
place = "mac"
[[steps]]
command = '(sleep 1; touch escaped) &'
[[steps]]
command = 'sleep 2; touch completed'
"#;
    rt.call("workflow.save", json!({"id":"group","source":source}))
        .unwrap();
    let run = rt
        .call(
            "workflow.run",
            json!({"id":"group","cwd":dir,"shell":"bash"}),
        )
        .unwrap();
    wait_for(&rt, &run["run_id"], |row| row["steps"][1] == "Passed");
    assert!(dir.join("completed").exists());
    assert!(!dir.join("escaped").exists());
    remove_own(dir).unwrap();
}

#[test]
fn workflow_actions_keep_large_project_definitions_inside_metadata_frames() {
    use seyal_protocol::limits::{CONTROL_FRAME_BYTES, FrameClass, reply_class};
    let project = unique_dir("workflow-metadata");
    let library = project.join(".seyal/workflows");
    std::fs::create_dir_all(&library).unwrap();
    let command = format!("printf {}", "x".repeat(2100));
    let step = format!("[[steps]]\ncommand = '{command}'\n");
    let source = format!(
        "name = 'Long definition'\nplace = 'project'\n{}",
        step.repeat(32)
    );
    std::fs::write(library.join("large.toml"), &source).unwrap();
    let rt = Runtime::new();
    let reply = rt
        .call("workflow.get", json!({"project":project,"id":"large"}))
        .unwrap();
    assert_eq!(reply["source"], source);
    let bytes = serde_json::to_vec(&reply).unwrap().len();
    assert!(bytes > CONTROL_FRAME_BYTES && bytes < reply_class("workflow.get").limit());
    assert_eq!(reply_class("workflow.get"), FrameClass::Metadata);
    remove_own(project).unwrap();
}

#[test]
fn workflow_actions_list_names_what_each_workflow_asks_for() {
    let rt = Runtime::new();
    let source = "name = 'Asks'\nplace = 'mac'\n[[prompts]]\nname = 'version'\nkind = 'text'\n[[prompts]]\nname = 'token'\nkind = 'secret'\n[[steps]]\ncommand = 'printf {{version}}'\n";
    rt.call("workflow.save", json!({"id":"asks","source":source}))
        .unwrap();
    let list = rt.call("workflow.list", json!({})).unwrap();
    assert_eq!(list["items"][0]["prompt_count"], 2);
    assert_eq!(
        list["items"][0]["prompts"],
        json!([{"name":"version","kind":"text"},{"name":"token","kind":"secret"}])
    );
}

#[test]
fn pinning_a_workflow_changes_neither_its_revision_nor_its_trust_nor_its_last_answers() {
    let rt = Runtime::new();
    let source = "name = 'Pin me'\nplace = 'mac'\n[[prompts]]\nname = 'v'\nkind = 'text'\n[[steps]]\ncommand = 'printf {{v}}'\n";
    let saved = rt
        .call("workflow.save", json!({"id":"pin","source":source}))
        .unwrap();
    let pinned_source = source.replace("place = 'mac'\n", "place = 'mac'\npinned = true\n");
    let pinned = rt
        .call(
            "workflow.save",
            json!({"id":"pin","source":pinned_source,"revision":saved["revision"]}),
        )
        .unwrap();
    assert_eq!(
        pinned["revision"], saved["revision"],
        "a pin is not a change"
    );
    assert_eq!(
        rt.call("workflow.list", json!({})).unwrap()["items"][0]["pinned"],
        true
    );
    // A change to what it runs is one.
    let changed = rt
        .call(
            "workflow.save",
            json!({"id":"pin","source":pinned_source.replace("printf", "echo"),"revision":pinned["revision"]}),
        )
        .unwrap();
    assert_ne!(changed["revision"], saved["revision"]);
}

/// What counts as "the same file" for trust and for the last answers: everything parsed but the
/// real top-level yes-or-no `pinned`.
#[test]
fn a_pinned_line_is_only_a_pin_when_it_is_a_top_level_yes_or_no() {
    use super::{model::parse, trust::Trust};
    let q = "\"\"\"";
    let id = |source: &str| Trust::identity(&parse(source).unwrap(), "p");
    let base = "name = 'Look'\nplace = 'project'\n[[steps]]\ncommand = 'true'\n";
    let pinned =
        "name = 'Look'\nplace = 'project'\npinned = true # mine\n[[steps]]\ncommand = 'true'\n";
    let quoted =
        "name = 'Look'\nplace = 'project'\n\"pinned\" = false\n[[steps]]\ncommand = 'true'\n";
    assert_eq!(id(base), id(pinned), "a pin is not a change");
    assert_eq!(id(base), id(quoted));
    // A `pinned` that is text inside a string is part of the file.
    let inside = |line: &str| {
        format!(
            "name = 'Look'\nplace = 'project'\nx = {q}\n{line}{q}\n[[steps]]\ncommand = 'true'\n"
        )
    };
    assert_ne!(id(&inside("")), id(&inside("pinned = 1\n")));
    // One that opens a string changes how the rest reads, and the revision with it.
    let tail = |open: &str| {
        format!(
            "name = 'Look'\nplace = 'project'\nx = {q}\n{open}key = 'cmd+1'\ny = {q}\n{q}\n[[prompts]]\nname = 'token'\nkind = 'secret'\n[[steps]]\ncommand = 'true {{{{token}}}}'\n"
        )
    };
    if let (Ok(a), Ok(b)) = (parse(&tail("")), parse(&tail(&format!("pinned = {q}\n")))) {
        assert_ne!(Trust::identity(&a, "p"), Trust::identity(&b, "p"));
    }
    // A prompt that turns from secret to text is a different file.
    let prompt = |kind: &str| {
        format!(
            "name = 'Look'\nplace = 'project'\n[[prompts]]\nname = 'token'\nkind = '{kind}'\n[[steps]]\ncommand = 'true {{{{token}}}}'\n"
        )
    };
    assert_ne!(id(&prompt("secret")), id(&prompt("text")));
    // A `pinned` that is not a yes or no is no workflow at all.
    for bad in ["pinned = 'yes'\n", "pinned = 3\n"] {
        let source =
            format!("name = 'Look'\nplace = 'project'\n{bad}[[steps]]\ncommand = 'true'\n");
        assert!(parse(&source).is_err(), "{bad}");
    }
}
