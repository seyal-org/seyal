//! Local Git fixtures. All pushes target a private bare repository in the isolated test root.
use super::{call, close, common};
use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

fn git(path: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(path)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}
fn repo(dir: &Path, name: &str) -> PathBuf {
    let repo = dir.join(name);
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("tracked"), "base\n").unwrap();
    git(&repo, &["add", "tracked"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    repo
}
fn service(dir: &Path) -> Arc<Runtime> {
    let rt = Runtime::try_with_state(Some(dir.join("state").join("layout.json"))).unwrap();
    call(
        &rt,
        "settings.set",
        json!({"key":"runs.git_evidence","value":true}),
    );
    rt
}
fn launch(rt: &Arc<Runtime>, cwd: &Path, name: &str) -> Value {
    call(
        rt,
        "agent.start",
        json!({"kind":"generic","argv":["/bin/cat"],"name":name,"cwd":cwd}),
    )["run_id"]
        .clone()
}
fn list_refs(dir: &Path) -> String {
    git(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname)",
            &common::channel_ref("runs/"),
        ],
    )
}

#[test]
fn baseline_and_final_tree_survive_branch_move_removal_and_service_restart() {
    let dir = common::unique_dir("run-git");
    let main = repo(&dir, "repository");
    let work = dir.join("worktrees/edit");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "edit",
            work.to_str().unwrap(),
        ],
    );
    let base = git(&work, &["rev-parse", "HEAD"]);
    fs::write(work.join("before"), "preexisting change\n").unwrap();
    fs::write(work.join("index-only"), "staged\n").unwrap();
    git(&work, &["add", "index-only"]);
    let index = git(&work, &["write-tree"]);
    let rt = service(&dir);
    let id = launch(&rt, &work, "edit");
    assert_eq!(git(&work, &["write-tree"]), index);
    assert_eq!(git(&work, &["rev-parse", "HEAD"]), base);
    fs::write(work.join("tracked"), "worker result\n").unwrap();
    git(
        &work,
        &[
            "commit",
            "-q",
            "-m",
            "isolated modification",
            "--",
            "tracked",
        ],
    );
    let head = git(&work, &["rev-parse", "HEAD"]);
    fs::write(work.join("new file"), "new work\n").unwrap();
    let index = git(&work, &["write-tree"]);
    let scan = call(&rt, "run.scan", json!({"run_id":id}));
    assert_eq!(scan["worktrees"][0]["head"], head, "{scan}");
    fs::write(work.join("last"), "at close\n").unwrap();
    close(&rt, "edit");
    assert_eq!(git(&work, &["write-tree"]), index);
    assert_eq!(git(&work, &["rev-parse", "HEAD"]), head);
    let refs = list_refs(&main);
    for leaf in ["base", "initial", "end", "head"] {
        assert!(
            refs.contains(&common::channel_ref(format_args!(
                "runs/{}/{leaf}",
                id.as_str().unwrap()
            ))),
            "{refs}"
        );
    }
    git(
        &main,
        &["worktree", "remove", "--force", work.to_str().unwrap()],
    );
    git(&main, &["branch", "-f", "edit", "main"]);
    let _ = rt.shutdown(std::time::Duration::from_secs(3));
    drop(rt);
    let rt = service(&dir);
    let diff = call(&rt, "run.changes", json!({"run_id":id}));
    assert_eq!(diff["base"], base);
    assert_eq!(diff["head"], head);
    assert_eq!(diff["commits"][0]["id"], head);
    assert_eq!(diff["exclusive_writer_verified"], false);
    let patch = diff["diff"].as_str().unwrap();
    for text in ["worker result", "new work", "at close"] {
        assert!(patch.contains(text), "{patch}");
    }
    assert!(!patch.contains("preexisting change"));
    assert!(!patch.contains("index-only"));
    let preview = call(&rt, "run.prune", json!({"run_id":id}));
    call(
        &rt,
        "run.prune",
        json!({"run_id":id,"digest":preview["digest"]}),
    );
    assert!(list_refs(&main).is_empty());
    assert_eq!(git(&main, &["rev-parse", "refs/heads/edit"]), base);
    assert_eq!(git(&main, &["rev-parse", "refs/heads/main"]), base);
}

#[test]
fn a_new_checkout_is_a_candidate_for_every_concurrent_run_in_the_repository() {
    let dir = common::unique_dir("run-ambiguity");
    let main = repo(&dir, "main-repo");
    let rt = service(&dir);
    let a = launch(&rt, &main, "reviewer");
    let b = launch(&rt, &main, "reader");
    let extra = dir.join("worktrees/extra");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "extra",
            extra.to_str().unwrap(),
        ],
    );
    call(&rt, "run.scan", json!({"run_id":a}));
    for id in [a, b] {
        let view = call(&rt, "run.get", json!({"run_id":id}));
        let links = view["worktrees"].as_array().unwrap();
        let other = links
            .iter()
            .find(|w| w["path"] == json!(extra))
            .expect("ambiguous worktree link");
        assert_eq!(other["link_kind"], "candidate");
        assert_eq!(other["earlier_changes"], "untracked");
        assert_eq!(other["exclusive_writer_verified"], false);
    }
    close(&rt, "reviewer");
    close(&rt, "reader");
}

#[test]
fn push_reflog_distinguishes_rewrites_and_pins_the_displaced_commit_once() {
    let dir = common::unique_dir("run-push");
    let main = repo(&dir, "main-repo");
    let remote = dir.join("private.git");
    git(&dir, &["init", "--bare", remote.to_str().unwrap()]);
    git(
        &main,
        &["remote", "add", "fixture", remote.to_str().unwrap()],
    );
    git(&main, &["push", "-q", "fixture", "main"]);
    let rt = service(&dir);
    let id = launch(&rt, &main, "worker");
    fs::write(main.join("tracked"), "first\n").unwrap();
    git(&main, &["commit", "-qam", "first"]);
    let old = git(&main, &["rev-parse", "HEAD"]);
    git(&main, &["push", "-q", "fixture", "main"]);
    call(&rt, "run.scan", json!({"run_id":id}));
    fs::write(main.join("tracked"), "replaced\n").unwrap();
    git(&main, &["commit", "--amend", "-qam", "replacement"]);
    let new = git(&main, &["rev-parse", "HEAD"]);
    git(
        &main,
        &["push", "-q", "--force-with-lease", "fixture", "main"],
    );
    for _ in 0..2 {
        call(&rt, "run.scan", json!({"run_id":id}));
    }
    let events = call(&rt, "run.timeline", json!({"run_id":id,"limit":128}));
    let pushes = events["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "pushed")
        .collect::<Vec<_>>();
    assert_eq!(pushes.len(), 2, "{events}");
    assert_eq!(pushes[0]["data"]["rewritten"], false);
    assert_eq!(pushes[1]["data"]["rewritten"], true);
    assert_eq!(pushes[1]["data"]["old"], old);
    assert_eq!(pushes[1]["data"]["new"], new);
    let pin = pushes[1]["data"]["pinned_ref"].as_str().unwrap();
    assert_eq!(git(&main, &["rev-parse", pin]), old);
    close(&rt, "worker");
}

#[test]
fn default_history_never_takes_a_git_snapshot_or_follows_a_claimed_checkout() {
    let dir = common::unique_dir("run-no-scan");
    let repo = repo(&dir, "main-repo");
    let rt = Runtime::try_with_state(Some(dir.join("state").join("layout.json"))).unwrap();
    let id = launch(&rt, &repo, "plain");
    assert_eq!(
        call(&rt, "run.get", json!({"run_id":id}))["worktrees"],
        json!([])
    );
    assert_eq!(
        rt.call("run.scan", json!({"run_id":id})).unwrap_err().code,
        "unavailable"
    );
    close(&rt, "plain");
    assert!(list_refs(&repo).is_empty());
    assert_eq!(
        rt.call(
            "agent.start",
            json!({"name":"other","kind":"generic","argv":["/bin/cat"],
        "worktree_created":{"path":repo,"name":"untrusted","repo":repo}})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    assert!(repo.join("tracked").exists());
}

#[test]
fn a_displaced_private_ref_invalidates_cleanup_and_preserves_the_whole_record() {
    let dir = common::unique_dir("run-ref-change");
    let repo = repo(&dir, "main-repo");
    let rt = service(&dir);
    let id = launch(&rt, &repo, "edit");
    close(&rt, "edit");
    let preview = call(&rt, "run.prune", json!({"run_id":id}));
    fs::write(repo.join("tracked"), "after closing\n").unwrap();
    git(&repo, &["commit", "-qam", "later"]);
    let private = common::channel_ref(format_args!("runs/{}/base", id.as_str().unwrap()));
    git(&repo, &["update-ref", &private, "HEAD"]);
    let apply = rt
        .call("run.prune", json!({"run_id":id,"digest":preview["digest"]}))
        .unwrap_err();
    assert_eq!(apply.code, "stale_plan");
    assert_eq!(list_refs(&repo).lines().count(), 4);
    assert_eq!(
        call(&rt, "run.get", json!({"run_id":id}))["disposition"],
        "closed"
    );
    assert!(rt.call("run.scan", json!({"run_id":id})).is_err());
    let stale = rt.call("run.changes", json!({"run_id":id})).unwrap_err();
    assert_eq!(stale.code, "evidence_unavailable");
    assert_eq!(
        git(&repo, &["rev-parse", &private]),
        git(&repo, &["rev-parse", "HEAD"])
    );
}
