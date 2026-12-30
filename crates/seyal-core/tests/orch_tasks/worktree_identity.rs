//! Approved source identity stays distinct from the generated worktree identity.
use super::*;

#[test]
fn a_confirmed_worktree_task_binds_the_source_not_the_generated_directory() {
    use std::os::unix::fs::MetadataExt;

    let rt = Runtime::new();
    let repo = git_repo("confirmed-worktree-source");
    for args in [
        vec!["config", "user.name", "Test"],
        vec!["config", "user.email", "test@example.invalid"],
        vec!["commit", "--allow-empty", "-m", "baseline"],
    ] {
        let result = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .status()
            .unwrap();
        assert!(result.success());
    }
    ok(
        &rt,
        "agent.start",
        json!({"name":"worktree-lead", "argv":standin(),
        "cwd":repo, "placement":"tab"}),
    );
    let source = std::fs::metadata(&repo).unwrap();
    let mut child = tab_child("confirmed-worktree-child");
    child["cwd"] = json!(repo);
    child["worktree"] = json!({"repo":repo, "name":"confirmed-child-worktree"});
    let started = ok(
        &rt,
        "agent.task",
        json!({"from":"worktree-lead", "new":child,
        "task":"work in the approved source's new worktree",
        "expected_target_identity":[source.dev(), source.ino()]}),
    );
    assert_eq!(started["status"], "queued", "{started}");
    let home = ok(
        &rt,
        "agent.get",
        json!({"agent":"confirmed-worktree-child"}),
    )["home"]["path"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(home, repo.to_string_lossy());
    assert!(home.contains("confirmed-child-worktree"), "{home}");
    assert_eq!(std::fs::metadata(&repo).unwrap().ino(), source.ino());

    let moved = repo.with_file_name("confirmed-worktree-source-old");
    std::fs::rename(&repo, &moved).unwrap();
    let replacement = git_repo("confirmed-worktree-source");
    assert_ne!(std::fs::metadata(&replacement).unwrap().ino(), source.ino());
    let stale = rt
        .call(
            "agent.task",
            json!({"from":"worktree-lead",
        "new":{"name":"stale-worktree-child","kind":"standin","argv":standin(),
            "cwd":replacement,"worktree":{"repo":replacement,"name":"must-not-create"}},
        "task":"refuse the replaced source",
        "expected_target_identity":[source.dev(), source.ino()]}),
        )
        .unwrap_err();
    assert_eq!(stale.code, "target_changed", "{stale}");
    assert!(!checkouts(&replacement).join("must-not-create").exists());
    assert!(
        rt.call("agent.get", json!({"agent":"stale-worktree-child"}))
            .is_err()
    );
}

#[test]
fn a_replaced_confirmed_worktree_source_closes_only_the_launched_child() {
    use std::os::unix::fs::MetadataExt;

    let rt = Runtime::new();
    let repo = git_repo("confirmed-worktree-race-source");
    for args in [
        vec!["config", "user.name", "Test"],
        vec!["config", "user.email", "test@example.invalid"],
        vec!["commit", "--allow-empty", "-m", "baseline"],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    ok(
        &rt,
        "agent.start",
        json!({"name":"worktree-race-lead", "argv":standin(),
        "cwd":repo, "placement":"tab"}),
    );
    let source = std::fs::metadata(&repo).unwrap();
    let moved = repo.with_file_name("confirmed-worktree-race-source-old");
    let mut child = tab_child("worktree-race-child");
    child["argv"] = json!([
        "/bin/sh",
        "-c",
        "mv \"$1\" \"$2\"; mkdir \"$1\"; echo ready; while :; do sleep 1; done",
        "sh",
        repo,
        moved
    ]);
    child["cwd"] = json!(repo);
    child["worktree"] = json!({"repo":repo, "name":"preserve-this-worktree"});
    child["wait_ready"] = json!(true);
    let error = rt
        .call(
            "agent.task",
            json!({"from":"worktree-race-lead", "new":child,
        "task":"must be refused after source replacement",
        "expected_target_identity":[source.dev(), source.ino()]}),
        )
        .unwrap_err();
    assert_eq!(error.code, "target_changed", "{error}");
    assert!(
        rt.call("agent.get", json!({"agent":"worktree-race-child"}))
            .is_err()
    );
    assert!(
        checkouts(&moved)
            .join("preserve-this-worktree")
            .join(".git")
            .is_file(),
        "the created checkout is preserved after exact child cleanup"
    );
    assert!(std::fs::metadata(&repo).unwrap().is_dir());
}

/// Where this build keeps a repository's checkouts: a channel subdirectory unless it is release.
fn checkouts(repo: &std::path::Path) -> std::path::PathBuf {
    let parent = repo.join("worktrees");
    if seyal_client::channel::RELEASE {
        parent
    } else {
        parent.join(format!(".{}", seyal_client::channel::DIR))
    }
}
