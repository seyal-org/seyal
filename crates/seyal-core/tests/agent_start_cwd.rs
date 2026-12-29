//! `agent.start` honours `cwd` on every placement, including the headless one (no pane), and
//! `dir` is the split direction, never a folder.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::access::{Caller, with_caller};
use seyal_core::runtime::Runtime;

struct Close(Arc<Runtime>, String);
impl Drop for Close {
    fn drop(&mut self) {
        let _ = self
            .0
            .call("agent.close", json!({"agent": self.1, "confirm": true}));
    }
}

/// Starts `pwd -P > out` in the agent's directory and returns what it printed.
fn started_in(rt: &Arc<Runtime>, name: &str, extra: Value, cwd: &Path) -> PathBuf {
    let out = cwd.parent().unwrap().join(format!("{name}.pwd"));
    let script = format!("pwd -P > '{}'; sleep 30", out.display());
    let mut p = json!({"name": name, "kind": "standin", "argv": ["/bin/sh", "-c", script],
        "cwd": cwd.display().to_string()});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    let r = rt.call("agent.start", p).unwrap();
    // Closed even when an assertion below fails.
    let guard = Close(rt.clone(), name.to_string());
    let end = Instant::now() + Duration::from_secs(20);
    let got = loop {
        if let Ok(t) = std::fs::read_to_string(&out)
            && !t.is_empty()
        {
            break t;
        }
        assert!(Instant::now() < end, "the agent never ran: {r}");
        thread::sleep(Duration::from_millis(40));
    };
    drop(guard);
    PathBuf::from(got.trim())
}

#[test]
fn the_requested_cwd_is_where_the_agent_starts_with_and_without_a_pane() {
    let rt = Runtime::new();
    let base = common::unique_dir("agent-start-cwd");
    let want = base.join("work");
    std::fs::create_dir_all(&want).unwrap();
    let want = want.canonicalize().unwrap();
    // No placement asked and no pane: the headless path (the daemon's own directory by default).
    let headless = started_in(&rt, "headless", json!({}), &want);
    assert_eq!(headless, want, "headless start ignored cwd");
    let intab = started_in(&rt, "intab", json!({"placement": "tab"}), &want);
    assert_eq!(intab, want, "tab start ignored cwd");
    let _ = common::remove_own(&base);
}

#[test]
fn a_path_in_dir_is_refused_because_dir_is_the_split_direction() {
    let rt = Runtime::new();
    let e = rt
        .call(
            "agent.start",
            json!({"name": "wrongdir", "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 30"],
                "dir": "/tmp"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert!(e.message.contains("cwd"), "{}", e.message);
    let e = rt
        .call(
            "agent.start",
            json!({"name": "badcwd", "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 30"],
                "cwd": "/no/such/dir"}),
        )
        .unwrap_err();
    assert_eq!(
        e.code, "invalid_params",
        "a bad cwd is refused on the headless path too"
    );
}

#[test]
fn relative_cwd_is_refused_before_owner_or_restricted_headless_start() {
    let rt = Runtime::new();
    let current = rt
        .call("settings.get", json!({"key":"packs.teamwork"}))
        .unwrap();
    if current["value"] != "off" {
        rt.call(
            "settings.set",
            json!({"key":"packs.teamwork", "value":"off"}),
        )
        .unwrap();
    }
    assert_eq!(
        rt.call("settings.get", json!({"key":"packs.teamwork"}))
            .unwrap()["value"],
        "off",
        "Teamwork must be off for the no-pack CWD refusal assertions"
    );
    let request =
        json!({"name":"relative", "kind":"standin", "argv":["/bin/sh","-c","sleep 30"], "cwd":"."});
    let owner = rt.call("agent.start", request.clone()).unwrap_err();
    assert_eq!(owner.code, "invalid_params", "{owner:?}");
    let mut restricted = Caller::full();
    restricted.actions = Some(vec!["agent.start".into()]);
    let pane = with_caller(Some(restricted), || rt.call("agent.start", request)).unwrap_err();
    assert_eq!(pane.code, "invalid_params", "{pane:?}");
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn a_refused_start_creates_no_worktree_or_branch() {
    let rt = Runtime::new();
    let base = common::unique_dir("agent-start-refused");
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    let (trees, branches) = (git(&repo, &["worktree", "list"]), git(&repo, &["branch"]));
    let e = rt
        .call(
            "agent.start",
            json!({"name": "wt", "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 30"],
                "worktree": "feat", "cwd": repo.display().to_string(), "dir": "/tmp"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert_eq!(
        git(&repo, &["worktree", "list"]),
        trees,
        "a worktree was left behind"
    );
    assert_eq!(
        git(&repo, &["branch"]),
        branches,
        "a branch was left behind"
    );
    let _ = common::remove_own(&base);
}
