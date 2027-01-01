use crate::{
    access::{Caller, with_caller},
    runtime::Runtime,
    sync::LockExt,
    test_support::{remove_own, unique_dir},
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::{Arc, mpsc},
    time::Duration,
};

const SIMPLE: &str = "name = 'Sample'\nplace = 'mac'\n[[steps]]\ncommand = 'true'\n";
const SECRET: &str = "fixture-private-value";
const TIMEOUT: Duration = Duration::from_secs(5);

#[test]
fn workflow_ssh_modes_still_require_protected_target_confirmation() {
    let rt = Runtime::new();
    rt.call(
        "host.add",
        json!({"label":"orders","host":"orders.invalid","environment":"prod"}),
    )
    .unwrap();
    for command in [
        "ssh -N orders.invalid",
        "ssh -f orders.invalid true",
        "ssh -W gateway.invalid:443 orders.invalid",
        "ssh -L 8080:localhost:80 orders.invalid",
        "ssh -R 8080:localhost:80 orders.invalid",
        "ssh -D 8080 orders.invalid",
        "ssh -T orders.invalid",
        "ssh -2 -N -p ssh orders.invalid",
        "ssh -vNfL8080:localhost:80 orders.invalid",
        "ssh -o HostName=orders.invalid -N alias",
        "ssh -O forward orders.invalid",
        "scp -r ./local operator@orders.invalid:/tmp/remote",
        "sftp -q operator@orders.invalid",
        "rsync -av orders.invalid:/tmp/remote ./local",
        "rsync -e ssh ./local orders.invalid:/tmp/remote",
        "rsync -av --delete ./local orders.invalid:/tmp/remote",
        "rsync --progress --exclude target --exclude=x ./local orders.invalid:/tmp/remote",
        "rsync -e 'ssh -p 2222' orders.invalid:/tmp/remote ./local",
        "rsync --rsh='ssh -o HostName=orders.invalid' ./local alias:/tmp/remote",
    ] {
        let source = SIMPLE.replace("'true'", &json!(command).to_string());
        rt.call("workflow.save", json!({"id":"inspect","source":source}))
            .unwrap();
        let card = rt
            .call("workflow.run", json!({"id":"inspect","shell":"/unused"}))
            .unwrap_or_else(|error| panic!("{command}: {error:?}"));
        assert_eq!(card["review"], "ask_production", "{command}");
        assert_eq!(
            card["protected_targets"][0]["target"], "orders.invalid",
            "{command}"
        );
        rt.call("workflow.delete", json!({"id":"inspect"})).unwrap();
    }
    for command in [
        "ssh -G orders.invalid",
        "scp ./orders.invalid:local ./other",
        "rsync orders.invalid::module ./local",
        "rsync rsync://orders.invalid/module ./local",
        "rsync -e rsh orders.invalid:/tmp/remote ./local",
    ] {
        assert!(rt.workflow_step_targets(command).is_empty(), "{command}");
    }
}

#[test]
fn workflow_literal_steps_require_a_person_to_confirm_named_targets() {
    let rt = Runtime::new();
    rt.call(
        "host.add",
        json!({"label":"orders","host":"orders.invalid","environment":"prod"}),
    )
    .unwrap();
    rt.sx
        .environments
        .locked()
        .entry("prod".into())
        .or_default()
        .contexts = Some(vec![
        "prod-west".into(),
        "prod-other".into(),
        "prod-east".into(),
    ]);
    rt.call(
        "settings.set",
        json!({"key":"kube.tools","value":"kubectl,helm,custom-kube"}),
    )
    .unwrap();
    let source = r#"
name = "Inspect"
place = "mac"
[[steps]]
command = "true"
[[steps]]
command = "/usr/bin/ssh -p 9999 'operator@orders.invalid' uptime"
[[steps]]
command = "custom-kube get pods --context='prod-west' # --context dev"
[[steps]]
command = """
# This step targets the second context.

kubectl --context 'prod-other' get services -- --context=dev
"""
[[steps]]
command = "helm list --kube-context prod-east --filter '--context=dev'"
"#;
    rt.call("workflow.save", json!({"id":"inspect","source":source}))
        .unwrap();

    let draft = rt
        .call("workflow.check", json!({"id":"inspect","shell":"bash"}))
        .unwrap();
    assert_eq!(draft["review"], "ask_production");
    let mut args = json!({"id":"inspect","shell":"/unused"}); // Never launch a remote command.
    let card = rt.call("workflow.run", args.clone()).unwrap();
    assert_eq!(card["review"], "ask_production");
    assert_eq!(
        card["protected_targets"],
        json!([
            {"target":"orders.invalid","environment":{"name":"prod"}},
            {"target":"prod-west","environment":{"name":"prod"}},
            {"target":"prod-other","environment":{"name":"prod"}},
            {"target":"prod-east","environment":{"name":"prod"}}
        ])
    );
    let (agent, _) = token_caller(&rt);
    assert_eq!(
        with_caller(Some(agent), || rt.call("workflow.run", args.clone()))
            .unwrap_err()
            .code,
        "approval_required"
    );
    args["confirm_target"] = card["confirm_target"].clone();
    assert_eq!(
        rt.call("workflow.run", args.clone()).unwrap_err().code,
        "unavailable"
    );
    assert_eq!(
        rt.call("workflow.run", args).unwrap()["review"],
        "ask_production"
    );
    assert_eq!(rt.call("workflow.runs", json!({})).unwrap(), json!([]));
}

#[test]
fn workflow_save_approval_rejects_misplaced_fields_without_showing_values() {
    let rt = Runtime::new();
    let before = rt.call("request.list", json!({})).unwrap();
    let misplaced = rt
        .call(
            "approval.request",
            json!({
                "action":"workflow.save",
                "params":{"id":"sample","source":SIMPLE},
                "secrets":{"credential":SECRET}
            }),
        )
        .unwrap_err();
    assert_eq!(misplaced.code, "invalid_params");
    assert!(!misplaced.message.contains(SECRET));
    assert!(!misplaced.message.contains("secrets"));
    assert_eq!(rt.call("request.list", json!({})).unwrap(), before);
    let mut cases = Vec::new();
    for field in [
        "id",
        "source",
        "project",
        "revision",
        "session",
        "cwd",
        "shell",
        "answers",
        "secrets",
        "review_revision",
        "confirm_target",
        "type_only",
        "run_id",
        "host_id",
        "forward_id",
    ] {
        let mut args = json!({"id":"sample","source":SIMPLE});
        args[field] = json!({"credential":SECRET});
        cases.push((field, args));
    }
    cases.extend([
        (
            "invalid revision",
            json!({"id":"sample","source":SIMPLE,"revision":SECRET}),
        ),
        ("invalid source", json!({"id":"sample","source":SECRET})),
        (
            "invalid id",
            json!({"id":format!("invalid/{SECRET}"),"source":SIMPLE}),
        ),
        (
            "secret prompt default",
            json!({"id":"sample","source":format!(
                "{SIMPLE}\n[[prompts]]\nname = 'credential'\nkind = 'secret'\ndefault = '{SECRET}'"
            )}),
        ),
    ]);
    for (field, args) in cases {
        let error = rt
            .call(
                "approval.request",
                json!({"action":"workflow.save","params":args}),
            )
            .expect_err(field);
        assert_eq!(error.code, "invalid_params", "{field}");
        assert!(!error.message.contains(SECRET), "{field}");
        assert!(!error.message.contains("secrets"), "{field}");
        assert_eq!(
            rt.call("request.list", json!({})).unwrap(),
            before,
            "{field}"
        );
    }
}

#[test]
fn workflow_malformed_prompt_payloads_have_fixed_errors() {
    let rt = Runtime::new();
    let source = format!("{SIMPLE}\n[[prompts]]\nname = 'key'\nkind = 'secret'");
    let workflow = rt
        .call("workflow.save", json!({"id":"sample","source":source}))
        .unwrap();
    for (method, args) in [
        ("workflow.check", json!({"id":"sample","answers":SECRET})),
        ("workflow.run", json!({"id":"sample","secrets":SECRET})),
        (
            "workflow.run",
            json!({"id":"sample","secrets":{"key":["invalid",SECRET]}}),
        ),
        (
            "workflow.run",
            json!({
                "id":"sample","shell":"bash","revision":workflow["revision"],"answers":{"key":SECRET}
            }),
        ),
        (
            "workflow.resume",
            json!({"run_id":"sample","secrets":SECRET}),
        ),
    ] {
        let error = rt.call(method, args).unwrap_err();
        assert_eq!(error.code, "invalid_params", "{method}");
        assert!(!error.message.contains(SECRET), "{method}");
        assert!(!error.message.contains("secrets"), "{method}");
    }
}

#[test]
fn workflow_tokenless_scope_narrowed_caller_cannot_start_an_unfindable_run() {
    let rt = Runtime::new();
    rt.call("workflow.save", json!({"id":"sample","source":SIMPLE}))
        .unwrap();
    let caller = Caller {
        scopes: vec!["read".into(), "control".into()],
        ..Caller::full()
    };
    let dir = unique_dir("workflow-narrowed-caller");
    rt.call("files.roots", json!({"set":[dir]})).unwrap();
    let denied = with_caller(Some(caller), || {
        rt.call(
            "workflow.run",
            json!({"id":"sample","shell":"bash","cwd":dir}),
        )
    });
    remove_own(dir).unwrap();
    assert_eq!(denied.unwrap_err().code, "denied");
    assert_eq!(rt.call("workflow.runs", json!({})).unwrap(), json!([]));
}

#[test]
fn workflow_file_libraries_refuse_creates_and_report_manual_overflow() {
    let state = unique_dir("workflow-overflow-state");
    let project = unique_dir("workflow-overflow-project");
    let rt = Runtime::try_with_state(Some(state.join("layout.json"))).unwrap();
    for (path, project_arg) in [
        (state.join("workflows"), Value::Null),
        (project.join(".seyal/workflows"), json!(project)),
    ] {
        std::fs::create_dir_all(&path).unwrap();
        for index in 0..super::library::MAX_ITEMS {
            std::fs::write(path.join(format!("sample-{index:03}.toml")), SIMPLE).unwrap();
        }
        let args = json!({"id":"new","source":SIMPLE,"project":project_arg});
        assert_eq!(rt.call("workflow.save", args).unwrap_err().code, "busy");
        assert!(!path.join("new.toml").exists());
        let saved = rt
            .call(
                "workflow.get",
                json!({"id":"sample-000","project":project_arg}),
            )
            .unwrap();
        rt.call(
            "workflow.save",
            json!({
                "id":"sample-000","source":SIMPLE,"project":project_arg,"revision":saved["revision"]
            }),
        )
        .unwrap();
        std::fs::write(path.join("excess.toml"), SIMPLE).unwrap();
        let listed = rt
            .call("workflow.list", json!({"project":project_arg}))
            .unwrap();
        assert!(listed["errors"].as_array().unwrap().iter().any(|error| {
            error["project"] == project_arg && error["message"].as_str().unwrap().contains("128")
        }));
        rt.as_local_edit_client(|| {
            let deleted = rt
                .call(
                    "workflow.delete",
                    json!({"id":"excess","project":project_arg}),
                )
                .unwrap();
            rt.call(
                "edit.undo",
                json!({"expected_revision":deleted["undo_revision"]}),
            )
            .unwrap();
            assert_eq!(
                std::fs::read_to_string(path.join("excess.toml")).unwrap(),
                SIMPLE
            );
            rt.call("edit.redo", json!({})).unwrap();
            assert!(!path.join("excess.toml").exists());
            let replacement = SIMPLE.replace("Sample", "Replacement");
            std::fs::write(path.join("excess.toml"), &replacement).unwrap();
            assert_eq!(
                rt.call("edit.undo", json!({})).unwrap_err().code,
                "conflict"
            );
            assert_eq!(
                std::fs::read_to_string(path.join("excess.toml")).unwrap(),
                replacement
            );
        });
    }
    rt.shutdown(TIMEOUT);
    drop(rt);
    remove_own(state).unwrap();
    remove_own(project).unwrap();
}

#[test]
fn workflow_delete_and_redo_publish_undo_when_directory_sync_fails() {
    let state = unique_dir("workflow-unlink-state");
    let rt = Runtime::try_with_state(Some(state.join("layout.json"))).unwrap();
    rt.as_local_edit_client(|| {
        rt.call("workflow.save", json!({"id":"sample","source":SIMPLE}))
            .unwrap();
        super::library::FAIL_DELETE_SYNC.set(true);
        let deleted = rt.call("workflow.delete", json!({"id":"sample"}));
        super::library::FAIL_DELETE_SYNC.set(false);
        let deleted = deleted.unwrap();
        assert!(deleted["durability_warning"].is_string());
        assert!(!state.join("workflows/sample.toml").exists());
        rt.call(
            "edit.undo",
            json!({"expected_revision":deleted["undo_revision"]}),
        )
        .unwrap();
        assert!(state.join("workflows/sample.toml").exists());
        super::library::FAIL_DELETE_SYNC.set(true);
        let redone = rt.call("edit.redo", json!({}));
        super::library::FAIL_DELETE_SYNC.set(false);
        assert!(redone.unwrap()["durability_warning"].is_string());
        assert!(!state.join("workflows/sample.toml").exists());
        rt.call("edit.undo", json!({})).unwrap();
        assert!(state.join("workflows/sample.toml").exists());
    });
    rt.shutdown(TIMEOUT);
    drop(rt);
    remove_own(state).unwrap();
}

fn token_caller(rt: &Arc<Runtime>) -> (Caller, String) {
    let scopes = vec!["read".into(), "task".into(), "control".into()];
    let token = rt
        .call(
            "token.issue",
            json!({
                "label":"workflow fixture","kind":"agent","subject":"workflow fixture",
                "scopes":scopes,"ttl_secs":600
            }),
        )
        .unwrap();
    let id = token["token_id"].as_str().unwrap().to_owned();
    (
        Caller {
            scopes,
            token: Some(id.clone()),
            ..Caller::full()
        },
        id,
    )
}

#[test]
fn workflow_stop_and_grant_revocation_return_during_a_stalled_exec() {
    for revoke in [false, true] {
        let rt = Runtime::new();
        let dir = unique_dir("workflow-stalled-exec");
        rt.call("files.roots", json!({"set":[dir]})).unwrap();
        let (caller, grant) = token_caller(&rt);
        rt.call(
            "workflow.save",
            json!({"id":"sample","source":
            SIMPLE.replace("command = 'true'", "command = 'touch dispatched'")}),
        )
        .unwrap();
        let (mut parent, child) = UnixStream::pair().unwrap();
        parent.set_read_timeout(Some(TIMEOUT)).unwrap();
        *rt.workflows.test_exec_gate.locked() = Some(child);
        let run = with_caller(Some(caller), || {
            rt.call(
                "workflow.run",
                json!({"id":"sample","cwd":dir,"shell":"bash"}),
            )
        })
        .unwrap();
        let id = run["run_id"].clone();
        let mut entered = [0];
        parent.read_exact(&mut entered).unwrap();
        assert_eq!(entered, [1]);
        let mut outside = std::process::Command::new("/bin/sh")
            .args(["-c", "read -r unused"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let peer = outside.id();
        let (done, outcome) = mpsc::channel();
        let cancel = {
            let rt = rt.clone();
            let id = id.clone();
            std::thread::spawn(move || {
                let origin = rt.classify_socket_peer(Some(peer));
                let result = if origin.is_some() {
                    Err(crate::runtime::err(
                        "denied",
                        "the outside peer lost its scopes",
                    ))
                } else if revoke {
                    rt.call("token.revoke", json!({"token_id":grant}))
                } else {
                    rt.call("workflow.stop", json!({"run_id":id}))
                };
                done.send(result).unwrap();
            })
        };
        let returned = outcome.recv_timeout(TIMEOUT + Duration::from_secs(2));
        parent.write_all(&[1]).unwrap();
        cancel.join().unwrap();
        drop(outside.stdin.take());
        outside.wait().unwrap();
        let end = std::time::Instant::now() + TIMEOUT;
        loop {
            let rows = rt.call("workflow.runs", json!({})).unwrap();
            if rows[0]["active"] == false {
                assert_eq!(rows[0]["steps"], json!(["Unknown"]));
                break;
            }
            assert!(std::time::Instant::now() < end, "{rows}");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(rt.shutdown(TIMEOUT).abandoned_threads, 0);
        let launched = dir.join("dispatched").exists();
        remove_own(dir).unwrap();
        returned
            .expect("cancellation waited for child launch")
            .unwrap();
        assert!(!launched);
    }
}
