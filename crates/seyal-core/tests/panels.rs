//! The accessors behind the window's panels: the sidebar's pane rows and the diff pager pane.
mod common;

use serde_json::json;
use seyal_core::runtime::Runtime;
use std::process::Command;
use std::time::{Duration, Instant};

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn repo(name: &str) -> std::path::PathBuf {
    let dir = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("seyal-panels-{name}-{}", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "work"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    std::fs::write(dir.join("a.txt"), "one\ntwo \x1b[2J\n").unwrap();
    dir
}

#[test]
fn panel_state_lists_a_row_per_pane_with_folder_branch_and_agent() {
    let dir = repo("state");
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let script = format!(
        "printf '\\033]7;file://localhost{}\\007'; sleep 30",
        dir.display()
    );
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"cwd":dir,"argv":["/bin/sh","-c",script]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap().to_owned();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let state = loop {
        let state = rt.call("panel.state", json!({})).unwrap();
        if state["rows"][0]["branch"].is_string() || std::time::Instant::now() > deadline {
            break state;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let rows = state["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["pane"], pane);
    assert_eq!(rows[0]["focused"], true);
    assert_eq!(state["focused"]["pane"], pane);
    assert_eq!(rows[0]["branch"], "work");
    assert_eq!(
        rows[0]["folder"],
        dir.file_name().unwrap().to_str().unwrap()
    );
    let _ = common::remove_own(dir);
}

fn wait_for_row(
    rt: &std::sync::Arc<Runtime>,
    pane: &str,
    ready: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let state = rt.call("panel.state", json!({})).unwrap();
        let rows = state["rows"].as_array().unwrap();
        if let Some(row) = rows.iter().find(|r| r["pane"] == pane)
            && ready(row)
        {
            return row.clone();
        }
        assert!(
            Instant::now() < deadline,
            "pane {pane} never became ready: {rows:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn foreground_executables_are_visible_across_workspaces_without_inventing_activity() {
    let rt = Runtime::new();
    let create = |workspace: &str, executable: &str| {
        let workspace = rt
            .call(
                "workspace.create",
                json!({"name": workspace, "focus": true}),
            )
            .unwrap()["workspace"]
            .clone();
        rt.call(
            "tab.create",
            json!({"workspace": workspace, "argv": [executable]}),
        )
        .unwrap()
    };
    let first = create("First", "/bin/cat");
    let second = create("Second", "/bin/bash");
    let first_pane = first["pane"].as_str().unwrap();
    let second_pane = second["pane"].as_str().unwrap();
    let row = wait_for_row(&rt, first_pane, |r| r["process"] == "cat");
    assert_eq!(row["focused"], false);
    assert!(
        row.get("process_status").is_none(),
        "existence is not activity: {row}"
    );
    let row = wait_for_row(&rt, second_pane, |r| r["process"] == "bash");
    assert_eq!(row["focused"], true);

    let shell = rt.session(second["session"].as_str().unwrap()).unwrap();
    shell.write_raw(b"/bin/sleep 30\n".to_vec());
    wait_for_row(&rt, second_pane, |r| r["process"] == "sleep");
    shell.write_raw(vec![3]); // interrupt the foreground process group
    wait_for_row(&rt, second_pane, |r| r["process"] == "bash");

    let off = rt.call("panel.state", json!({"processes": false})).unwrap();
    assert!(
        off["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r.get("process").is_none())
    );
}

#[test]
fn shell_marks_distinguish_work_from_code_less_completion_and_failure() {
    let rt = Runtime::new();
    let workspace = rt
        .call("workspace.create", json!({"name": "Shell"}))
        .unwrap()["workspace"]
        .clone();
    // Advance each mark through real PTY input so every transition can be observed separately.
    let script = r#"printf '\033]133;A\007'; read -r _;
printf '\033]133;C\007'; read -r _;
printf '\033]133;D;7\007\033]133;A\007'; read -r _;
printf '\033]133;C\007'; read -r _;
printf '\033]133;D\007\033]133;A\007'; read -r _"#;
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": workspace, "argv": ["/bin/sh", "-c", script]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap();
    let shell = rt.session(tab["session"].as_str().unwrap()).unwrap();
    let status = |expected: &str| {
        let row = wait_for_row(&rt, pane, |r| r["process_status"] == expected);
        assert_eq!(row["process_status_source"], "shell_integration");
    };
    status("idle");
    for phase in ["running", "failed", "running", "completed"] {
        shell.write_raw(vec![b'\n']);
        status(phase);
    }
}

#[test]
fn pane_status_uses_agent_reports_instead_of_terminal_screen_keywords() {
    let rt = Runtime::new();
    let agent = rt
        .call(
            "agent.start",
            json!({"name": "worker", "kind": "standin", "placement": "tab",
                "argv": ["/bin/sh", "-c", "printf '%s\\n' 'allow this'; read -r _"]}),
        )
        .unwrap();
    let pane = agent["pane"].as_str().unwrap();
    let row = wait_for_row(&rt, pane, |r| r["agent"]["state"] == "blocked");
    assert!(
        row.get("process_status").is_none(),
        "screen text produced status: {row}"
    );

    for (reported, expected) in [
        ("working", "working"),
        ("blocked", "awaiting_input"),
        ("done", "completed"),
    ] {
        common::report_as(&rt, json!({"agent": "worker", "state": reported})).unwrap();
        let row = wait_for_row(&rt, pane, |r| r["process_status"] == expected);
        assert_eq!(row["process_status_source"], "agent_report");
    }
}

#[test]
fn diff_view_opens_a_pager_pane_with_clean_text() {
    let dir = repo("diff");
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "tab.create",
        json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
    )
    .unwrap();
    let opened = rt
        .call("diff.view", json!({"path":dir,"file":"a.txt"}))
        .unwrap();
    let session = opened["session"].as_str().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let text = loop {
        let text = rt
            .call("session.read", json!({"session":session}))
            .map(|v| v.to_string())
            .unwrap_or_default();
        if text.contains("two") || std::time::Instant::now() > deadline {
            break text;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(text.contains("two"), "pager shows the added line: {text}");
    let missing = rt.call("diff.view", json!({"path":dir,"file":"nope.txt"}));
    assert_eq!(missing.unwrap_err().code, "not_found");
    let _ = common::remove_own(dir);
}

#[test]
fn panel_toggle_flips_the_view_settings() {
    let rt = Runtime::new();
    let value = |key: &str| {
        rt.call("settings.get", json!({"key":key})).unwrap()["value"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(value("ui.sidebar"), "expanded");
    let off = rt.call("panel.toggle", json!({"panel":"sidebar"})).unwrap();
    assert_eq!(
        (off["shown"] == false, value("ui.sidebar").as_str()),
        (true, "hidden")
    );
    rt.call("panel.toggle", json!({"panel":"sidebar","on":true}))
        .unwrap();
    assert_eq!(value("ui.sidebar"), "expanded");
    // `compact` switches the full sidebar and the rail and never hides it.
    rt.call("panel.toggle", json!({"panel":"compact"})).unwrap();
    assert_eq!(value("ui.sidebar"), "collapsed");
    rt.call("panel.toggle", json!({"panel":"compact"})).unwrap();
    assert_eq!(value("ui.sidebar"), "expanded");
    assert_eq!(value("ui.right_panel"), "hidden", "closed until opened");
    rt.call("panel.toggle", json!({"panel":"changes"})).unwrap();
    assert_eq!(value("ui.right_panel"), "changes");
    rt.call("panel.toggle", json!({"panel":"files"})).unwrap();
    assert_eq!(value("ui.right_panel"), "files");
    rt.call("panel.toggle", json!({"panel":"activity"}))
        .unwrap();
    assert_eq!(value("ui.right_panel"), "activity");
    rt.call("panel.toggle", json!({"panel":"activity"}))
        .unwrap();
    assert_eq!(value("ui.right_panel"), "hidden");
    assert!(rt.call("panel.toggle", json!({"panel":"nope"})).is_err());
}

#[test]
fn panel_state_falls_back_to_the_process_directory_of_a_local_program() {
    let dir = repo("proc");
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let script = format!("cd {} && sleep 30", dir.display());
    rt.call(
        "tab.create",
        json!({"workspace":ws,"argv":["/bin/sh","-c",script]}),
    )
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let row = loop {
        let state = rt.call("panel.state", json!({})).unwrap();
        let row = state["rows"][0].clone();
        if row["branch"].is_string() || std::time::Instant::now() > deadline {
            break row;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(row["branch"], "work", "row: {row}");
    let _ = common::remove_own(dir);
}

/// Runs a pane whose process stays in `cwd` and claims `reported` via OSC 7; returns its sidebar
/// row once the claim has reached the screen and the process directory is shown.
fn row_claiming(cwd: &std::path::Path, reported: &std::path::Path) -> serde_json::Value {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let script = format!(
        "printf '\\033]7;file://localhost{}\\007'; sleep 30",
        reported.display()
    );
    rt.call(
        "tab.create",
        json!({"workspace":ws,"cwd":cwd,"argv":["/bin/sh","-c",script]}),
    )
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let row = rt.call("panel.state", json!({})).unwrap()["rows"][0].clone();
        let sid = row["session"].as_str().unwrap_or("").to_owned();
        // The claim must have reached the screen, so ignoring it is not just being early.
        let seen = !sid.is_empty()
            && rt
                .call("session.prompts", json!({"session": sid}))
                .is_ok_and(|v| v["cwd"].as_str() == reported.to_str());
        if seen {
            return rt.call("panel.state", json!({})).unwrap()["rows"][0].clone();
        }
        if std::time::Instant::now() > deadline {
            panic!("the claim never reached the screen: {row}");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn plain_dir(name: &str) -> std::path::PathBuf {
    let d = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("seyal-panels-{name}-{}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// SEC-F19-01: the directory a shell *reports* (OSC 7) is output a program controls. It must not
/// choose which repository the sidebar (and so the changes panel) inspects: only the process's own
/// directory does.
#[test]
fn a_reported_directory_that_is_not_the_process_directory_does_not_pick_the_repository() {
    let victim = repo("osc7-victim");
    let home = plain_dir("osc7-home");
    let row = row_claiming(&home, &victim);
    assert_eq!(row["folder"], home.file_name().unwrap().to_str().unwrap());
    assert!(
        row["repo"].is_null() && row["branch"].is_null(),
        "the reported directory chose the repository: {row}"
    );
    let _ = common::remove_own(victim);
    let _ = common::remove_own(home);
}

/// A link inside the process directory that points at another repository is not "inside" it.
#[test]
fn a_reported_symlink_out_of_the_process_directory_is_not_followed_to_a_repository() {
    let victim = repo("osc7-link-victim");
    let home = plain_dir("osc7-link-home");
    std::os::unix::fs::symlink(&victim, home.join("link")).unwrap();
    let row = row_claiming(&home, &home.join("link"));
    assert!(row["repo"].is_null(), "followed a link out: {row}");
    let _ = common::remove_own(victim);
    let _ = common::remove_own(home);
}

/// Even a subdirectory of the process directory is not taken from the output: a shell sits in
/// `$HOME`, where any clone below would otherwise be reachable by one line of output. The process
/// directory itself is what the panel shows.
#[test]
fn a_reported_subdirectory_of_the_process_directory_is_not_accepted() {
    let r = repo("osc7-sub");
    let home = plain_dir("osc7-subhome");
    let clone = home.join("downloads").join("clone");
    std::fs::create_dir_all(clone.parent().unwrap()).unwrap();
    std::fs::rename(&r, &clone).unwrap();
    let row = row_claiming(&home, &clone);
    assert!(row["repo"].is_null(), "a descendant was accepted: {row}");
    assert_eq!(row["folder"], home.file_name().unwrap().to_str().unwrap());
    let _ = common::remove_own(home);
}

#[test]
fn panel_rows_say_where_a_pane_title_came_from() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 351"]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap().to_owned();
    let source = |rt: &std::sync::Arc<Runtime>| {
        let state = rt.call("panel.state", json!({})).unwrap();
        state["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["pane"] == pane)
            .map(|r| r["title_source"].clone())
            .unwrap()
    };
    assert!(
        source(&rt).is_string(),
        "every row carries its title source"
    );
    rt.call(
        "pane.title",
        json!({"pane": pane, "title": "orch-approval"}),
    )
    .unwrap();
    assert_eq!(source(&rt), "manual");
}

#[test]
fn agent_row_title_cleans_only_the_terminal_title_substitution() {
    let dir = repo("agent-title");
    let folder = dir.file_name().unwrap().to_str().unwrap();
    let rt = Runtime::new();
    let agent = rt
        .call(
            "agent.start",
            json!({"name":"worker", "kind":"standin", "placement":"tab", "cwd":dir,
                "argv":["/bin/sh","-c",r#"while IFS= read -r title; do printf '\033]0;%s\007' "$title"; done"#]}),
        )
        .unwrap();
    let pane = agent["pane"].as_str().unwrap();
    let session = rt.session(agent["session"].as_str().unwrap()).unwrap();
    rt.call("pane.title", json!({"pane":pane})).unwrap();
    rt.call(
        "settings.set",
        json!({"key":"term.title_template","value":"✻ {tab}: {title}"}),
    )
    .unwrap();

    for (terminal_title, task) in [
        (format!("⠏ Build recovery | {folder}"), "Build recovery"),
        ("[ ! ] Build recovery".to_owned(), "Build recovery"),
        (
            "✳ Build recovery | details".to_owned(),
            "Build recovery | details",
        ),
    ] {
        session.write_raw(format!("{terminal_title}\n").into_bytes());
        let title = format!("✻ worker: {terminal_title}");
        let row = wait_for_row(&rt, pane, |row| row["title"] == title);
        assert_eq!(row["agent_title"], format!("✻ worker: {task}"));
        let titles = rt.call("pane.titles", json!({})).unwrap();
        let raw = titles
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pane"] == pane)
            .unwrap();
        assert_eq!(raw["terminal_title"], terminal_title);
        assert!(raw.get("agent_title").is_none());
    }

    rt.call(
        "pane.title",
        json!({"pane":pane,"title":format!("⠏ Manual | {folder}")}),
    )
    .unwrap();
    let row = wait_for_row(&rt, pane, |row| row["title_source"] == "manual");
    assert_eq!(row["title"], format!("⠏ Manual | {folder}"));
    // A name a person set is reported as it was typed (never cleaned), with its origin.
    assert_eq!(row["agent_title"], format!("⠏ Manual | {folder}"));
    assert_eq!(row["agent_title_source"], "manual");
    let _ = common::remove_own(dir);
}
