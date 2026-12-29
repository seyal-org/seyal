//! Where an agent works: its fixed home and the repositories its process entered, read with no
//! panel attached (as the CLI and tools read them).
mod common;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A repository under the temp folder as the system names it, which on some systems is a link.
fn repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("seyal-places-{name}-{}", std::process::id()));
    let _ = common::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "work"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    dir
}

fn canon(p: &Path) -> String {
    std::fs::canonicalize(p).unwrap().display().to_string()
}

fn start(rt: &std::sync::Arc<Runtime>, cwd: &Path, script: &str) {
    let ws = rt.call("workspace.create", json!({"name":"w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "agent.start",
        json!({"kind":"worker","name":"mover","workspace":ws,"cwd":cwd,"argv":["/bin/sh","-c",script]}),
    )
    .unwrap();
}

/// Reads the agent (no `panel.state` anywhere) until `ready`.
fn until(rt: &std::sync::Arc<Runtime>, ready: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let view = rt.call("agent.get", json!({"agent": "mover"})).unwrap();
        if ready(&view) || Instant::now() > deadline {
            return view;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_headless_reader_sees_the_home_and_the_repositories_entered_once_each() {
    let (home, away, spoof) = (repo("home"), repo("away"), repo("spoof"));
    // The agent starts through a link to its folder; the folder and the link are one place.
    let link = std::env::temp_dir().join(format!("seyal-places-link-{}", std::process::id()));
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&home, &link).unwrap();
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key":"runs.git_evidence","value":false,"confirm":true}),
    )
    .unwrap();
    let script = format!(
        "echo CWD='{}'; sleep 1; cd '{}'; sleep 320",
        spoof.display(),
        away.display()
    );
    start(&rt, &link, &script);
    let away_text = canon(&away);
    let view = until(&rt, |v| {
        v["repos"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| *x == away_text))
    });
    assert_eq!(view["home"]["path"], canon(&home), "{view}");
    assert_eq!(view["home"]["repo"], canon(&home), "{view}");
    assert_eq!(view["repos"], json!([canon(&home), away_text]), "{view}");
    assert!(
        !view["repos"].to_string().contains(&canon(&spoof)),
        "screen text is not a place: {view}"
    );
    let listed = rt.call("agent.list", json!({})).unwrap();
    let listed = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["agent"] == "mover")
        .unwrap();
    assert_eq!(listed["repos"], json!([canon(&home), canon(&away)]));
    let refs = Command::new("git")
        .current_dir(&home)
        .args(["for-each-ref", &common::channel_ref("runs")])
        .output()
        .unwrap();
    assert!(refs.status.success());
    assert!(refs.stdout.is_empty(), "no run refs are needed for places");
    // A count reaches the activity view; the full list stays in the agent's own view.
    let activity = rt
        .call("activity.state", json!({"processes": false}))
        .unwrap();
    assert_eq!(activity["agents"][0]["repo_count"], 2, "{activity}");
    assert!(activity["agents"][0]["repos"].is_null());
    // One call gives the changes of every repository, the home first.
    let all = rt.call("changes.get", json!({"agent": "mover"})).unwrap();
    let repos = all["repos"].as_array().unwrap();
    assert_eq!(repos.len(), 2, "{all}");
    assert_eq!(
        (repos[0]["repo"].clone(), repos[0]["home"].clone()),
        (json!(canon(&home)), json!(true))
    );
    assert_eq!(repos[1]["home"], false);
    for r in repos {
        assert_eq!(r["changes"]["files"][0]["path"], "a.txt", "{all}");
        assert!(r["changes"]["diff"].is_null(), "no diff text: {all}");
    }
    let both = rt
        .call(
            "changes.get",
            json!({"agent": "mover", "path": canon(&home)}),
        )
        .unwrap_err();
    assert_eq!(both.code, "invalid_params");
    assert_eq!(both.message, "give path or agent, not both");
    let _ = std::fs::remove_file(&link);
    let _ = common::remove_own(&home);
    let _ = common::remove_own(&away);
    let _ = common::remove_own(&spoof);
}

#[test]
fn a_worktree_is_the_home_repository_and_the_repository_it_sits_in_is_another() {
    let main = repo("main");
    git(
        &main,
        &["worktree", "add", "-q", "-b", "fix", "worktrees/fix"],
    );
    let wt = main.join("worktrees/fix");
    let rt = Runtime::new();
    // The agent starts in its worktree and then moves up into the repository holding it.
    let script = format!("sleep 1; cd '{}'; sleep 320", main.display());
    start(&rt, &wt, &script);
    let main_text = canon(&main);
    let view = until(&rt, |v| {
        v["repos"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| *x == main_text))
    });
    assert_eq!(view["home"]["repo"], canon(&wt), "{view}");
    assert_eq!(view["repos"], json!([canon(&wt), main_text]), "{view}");
    let _ = common::remove_own(&main);
}
