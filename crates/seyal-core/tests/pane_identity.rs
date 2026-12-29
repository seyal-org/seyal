//! #144: a pane's `identity` in `panel.state`, checked against real processes. Fixtures: a shell
//! at its prompt, a nested command, a build-like job, a wrapper (a copy of `sleep` named `ssh`,
//! and a user-listed one), a changed directory, a program that exits with failure, a pane whose
//! process was not read, and two panes of one tab.
mod common;

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use seyal_core::{access, runtime::Runtime};

fn pane_row_when(rt: &Arc<Runtime>, pane: &str, ok: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let state = rt.call("panel.state", json!({})).unwrap();
        let rows = state["rows"].as_array().unwrap();
        if let Some(row) = rows.iter().find(|r| r["pane"] == pane)
            && ok(row)
        {
            return row.clone();
        }
        assert!(
            Instant::now() < deadline,
            "pane {pane} never matched: {rows:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn row_when(rt: &Arc<Runtime>, pane: &str, ok: impl Fn(&Value) -> bool) -> Value {
    pane_row_when(rt, pane, |row| ok(&row["identity"]))["identity"].clone()
}

fn shell(rt: &Arc<Runtime>, dir: Option<&std::path::Path>) -> (String, String) {
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"].clone();
    let mut p = json!({"workspace": ws, "argv": ["/bin/sh"]});
    if let Some(d) = dir {
        p["cwd"] = json!(d);
    }
    let tab = rt.call("tab.create", p).unwrap();
    (
        tab["pane"].as_str().unwrap().to_owned(),
        tab["session"].as_str().unwrap().to_owned(),
    )
}

fn type_line(rt: &Arc<Runtime>, session: &str, line: &str) {
    rt.session(session)
        .unwrap()
        .write_raw(format!("{line}\n").into_bytes());
}

fn stand_in(name: &str) -> std::path::PathBuf {
    let dir = common::root().join(format!("identity-bin-{}", common::unique_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::copy("/bin/sleep", &path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A copied system binary loses its signature, and macOS kills it: sign the copy ad hoc.
    if cfg!(target_os = "macos") {
        let signed = std::process::Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        assert!(signed, "could not sign the stand-in program");
    }
    path
}

#[test]
fn shell_prompt_then_a_job_then_the_prompt_again() {
    let rt = Runtime::new();
    let (pane, session) = shell(&rt, None);
    let id = row_when(&rt, &pane, |i| i["connection_basis"] == "shell_prompt");
    assert_eq!(
        (id["connection"].as_str(), id["confidence"].as_str()),
        (Some("local"), Some("high"))
    );
    assert!(id["program"].is_null(), "a prompt names no program: {id}");
    assert_eq!(id["stale"], false);
    let state = rt.call("panel.state", json!({"processes":true})).unwrap();
    let shell_row = state["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["pane"] == pane)
        .unwrap();
    assert!(shell_row["process_argv"].is_null(), "{shell_row}");

    // A long-running job in front of the shell.
    type_line(&rt, &session, "sleep 30");
    let id = row_when(&rt, &pane, |i| i["program"] == "sleep");
    assert_eq!(id["connection"], "local");
    assert_eq!(id["confidence"], "medium");
    assert_eq!(id["program_source"], "process_table");

    rt.session(&session).unwrap().write_raw(vec![3]);
    row_when(&rt, &pane, |i| {
        i["connection_basis"] == "shell_prompt" && i["program"].is_null()
    });
}

#[test]
fn a_direct_foreground_tool_keeps_its_executable_name_and_arguments() {
    let rt = Runtime::new();
    let long = common::root().join(format!(
        "long-process-path-{}-{}",
        common::unique_id(),
        "a".repeat(70)
    ));
    std::fs::create_dir(&long).unwrap();
    let cargo = long.join("cargo");
    std::fs::rename(stand_in("cargo"), &cargo).unwrap();
    let workspace = rt
        .call("workspace.create", json!({"name":"icon audit"}))
        .unwrap();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": workspace["workspace"], "argv": [cargo, "30"]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap();
    let row = pane_row_when(&rt, pane, |row| row["process_argv"].is_array());
    assert_eq!(row["process"], "cargo", "{row}");
    assert_eq!(row["process_argv"], json!(["cargo", "30"]));

    let mut reader = access::Caller::full();
    reader.scopes = vec!["read".into()];
    let scoped = access::with_caller(Some(reader.clone()), || {
        rt.call("panel.state", json!({"processes":true})).unwrap()
    });
    let row = scoped["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["pane"] == pane)
        .unwrap();
    assert_eq!(row["process"], "cargo", "{row}");
    assert!(row["process_argv"].is_null(), "{row}");

    rt.call(
        "agent.start",
        json!({"name": "registered-tool", "kind": "shell", "placement": "tab", "argv": [cargo, "30"]}),
    )
    .unwrap();
    let managed = rt
        .call("agent.get", json!({"agent": "registered-tool"}))
        .unwrap();
    let pane = managed["pane"].as_str().unwrap();
    let row = pane_row_when(&rt, pane, |row| {
        row["process"] == "cargo" && row["agent"]["kind"] == "shell"
    });
    assert!(row["process_argv"].is_null(), "{row}");

    let (pane, session) = shell(&rt, None);
    type_line(&rt, &session, "sleep 30");
    let row = access::with_caller(Some(reader), || {
        pane_row_when(&rt, &pane, |row| row["process_argv"].is_array())
    });
    assert_eq!(row["process"], "sleep", "{row}");
    assert_eq!(row["process_argv"], json!(["sleep", "30"]));
}

#[test]
fn a_wrapper_is_remote_only_when_the_list_names_it() {
    let rt = Runtime::new();
    let ssh = stand_in("ssh");
    let (pane, session) = shell(&rt, None);
    type_line(&rt, &session, &format!("{} 30", ssh.display()));
    let id = row_when(&rt, &pane, |i| i["program"] == "ssh");
    assert_eq!(id["connection"], "remote", "{id}");
    assert_eq!(id["connection_basis"], "program_name");
    assert_eq!(id["confidence"], "medium");

    // The list is data: an empty one lists nothing.
    rt.call(
        "settings.set",
        json!({"key": "ui.remote_programs", "value": ""}),
    )
    .unwrap();
    let id = row_when(&rt, &pane, |i| i["connection"] == "local");
    assert_eq!(id["program"], "ssh");
    // A user adds a launcher of their own.
    rt.call(
        "settings.set",
        json!({"key": "ui.remote_programs", "value": "[\"ssh\"]"}),
    )
    .unwrap();
    row_when(&rt, &pane, |i| i["connection"] == "remote");
    rt.session(&session).unwrap().write_raw(vec![3]);
}

#[test]
fn an_unlisted_launcher_is_not_called_remote() {
    let rt = Runtime::new();
    let mytool = stand_in("mytool");
    let (pane, session) = shell(&rt, None);
    type_line(&rt, &session, &format!("{} 30", mytool.display()));
    let id = row_when(&rt, &pane, |i| i["program"] == "mytool");
    assert_eq!(id["connection"], "local", "not in the default list: {id}");
    rt.call(
        "settings.set",
        json!({"key": "ui.remote_programs", "value": "ssh,mytool"}),
    )
    .unwrap();
    row_when(&rt, &pane, |i| i["connection"] == "remote");
    rt.session(&session).unwrap().write_raw(vec![3]);
}

#[test]
fn without_a_process_read_the_connection_stays_unknown() {
    let rt = Runtime::new();
    let (pane, session) = shell(&rt, None);
    row_when(&rt, &pane, |i| i["connection"] == "local");
    type_line(&rt, &session, "sleep 30");
    row_when(&rt, &pane, |i| i["program"] == "sleep");
    let state = rt.call("panel.state", json!({"processes": false})).unwrap();
    let id = &state["rows"][0]["identity"];
    assert_eq!(id["connection"], "unknown", "{id}");
    assert_eq!(id["confidence"], "none");
    assert!(id["program"].is_null() && id["connection_basis"].is_null());
    rt.session(&session).unwrap().write_raw(vec![3]);
}

#[test]
fn a_changed_directory_is_followed_and_vouched_for_by_the_process() {
    let rt = Runtime::new();
    let a = std::fs::canonicalize(common::root())
        .unwrap()
        .join(format!("id-a-{}", common::unique_id()));
    let b = std::fs::canonicalize(common::root())
        .unwrap()
        .join(format!("id-b-{}", common::unique_id()));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let (pane, session) = shell(&rt, Some(&a));
    let id = row_when(&rt, &pane, |i| i["cwd"] == a.to_str().unwrap());
    assert_eq!(id["cwd_source"], "process");
    type_line(&rt, &session, &format!("cd '{}'", b.display()));
    let id = row_when(&rt, &pane, |i| i["cwd"] == b.to_str().unwrap());
    assert_eq!(id["cwd_source"], "process");
}

#[test]
fn two_panes_of_one_tab_keep_their_own_directory_and_program() {
    let rt = Runtime::new();
    let root = std::fs::canonicalize(common::root()).unwrap();
    let a = root.join(format!("id-left-{}", common::unique_id()));
    let b = root.join(format!("id-right-{}", common::unique_id()));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let (p1, s1) = shell(&rt, Some(&a));
    let second = rt
        .call("pane.new", json!({"argv": ["/bin/sh"], "dir": "right"}))
        .unwrap();
    let (p2, s2) = (
        second["pane"].as_str().unwrap().to_owned(),
        second["session"].as_str().unwrap().to_owned(),
    );
    type_line(&rt, &s2, &format!("cd '{}'; sleep 30", b.display()));
    let right = row_when(&rt, &p2, |i| {
        i["program"] == "sleep" && i["cwd"] == b.to_str().unwrap()
    });
    assert_eq!(right["connection"], "local");
    let left = row_when(&rt, &p1, |i| i["cwd"] == a.to_str().unwrap());
    assert!(
        left["program"].is_null(),
        "the left pane runs nothing: {left}"
    );
    assert_eq!(left["connection_basis"], "shell_prompt");
    rt.session(&s2).unwrap().write_raw(vec![3]);
    let _ = (s1, &p1);
}

#[test]
fn an_exited_pane_is_stale_and_claims_no_program() {
    let rt = Runtime::new();
    let pane = rt
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "exit 3"]}))
        .unwrap();
    let pane = pane["pane"].as_str().unwrap().to_owned();
    let id = row_when(&rt, &pane, |i| i["stale"] == true);
    assert!(id["program"].is_null(), "{id}");
    assert_eq!(id["connection"], "local");
}

#[test]
fn a_pane_started_with_a_wrapper_as_its_own_command_is_not_at_a_prompt() {
    let rt = Runtime::new();
    let ssh = stand_in("ssh");
    let pane = rt.call("pane.new", json!({"argv": [ssh, "30"]})).unwrap();
    let id = row_when(&rt, pane["pane"].as_str().unwrap(), |i| {
        i["program"] == "ssh"
    });
    assert_eq!(id["connection"], "remote", "{id}");
    assert_ne!(id["connection_basis"], "shell_prompt");
}
