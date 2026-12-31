//! Agent orchestration actions (agents_ext), part 2: fan-out, review, shipping, hooks, merge check
//! and wrapper discovery, through `Runtime::call` against real PTY children.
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

fn rt() -> Arc<Runtime> {
    Runtime::new()
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    common::code(r.call(m, p).expect_err(m))
}
fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("syext-it-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn repo(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = tmp(name);
    // No template: the user's own init template may install hooks, which are code to trust.
    git(&d, &["init", "-q", "--template=", "-b", "main"]);
    git(&d, &["config", "user.name", "t"]);
    git(&d, &["config", "user.email", "t@t"]);
    for (f, c) in files {
        std::fs::write(d.join(f), c).unwrap();
    }
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "init"]);
    d
}
fn until<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(40));
    }
}
fn start(r: &Arc<Runtime>, name: &str, kind: &str, script: &str) -> Value {
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": kind, "argv": ["sh", "-c", script]}),
    )
}
fn screen(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.read", json!({"agent": name, "redact": false}))["text"]
        .as_str()
        .unwrap()
        .to_string()
}
fn wait_text(r: &Arc<Runtime>, name: &str, needle: &str) {
    until(&format!("{name} shows {needle}"), 10, || {
        screen(r, name).contains(needle).then_some(())
    });
}

// ------------------------------------------------------------ AGT-045/046

#[test]
fn fan_out_runs_in_separate_worktrees_with_observed_comparison() {
    let r = rt();
    let d = repo("fan", &[("a.txt", "base\n")]);
    let script = |n: usize| format!("echo attempt{n} > out.txt; echo shared >> a.txt; sleep 60");
    let f = ok(
        &r,
        "fan.start",
        json!({"id": "fx", "repo": d, "prompt": "do it", "max_parallel": 1,
        "attempts": [{"kind": "fake", "argv": ["sh", "-c", script(0)]}, {"kind": "fake", "argv": ["sh", "-c", script(1)]}, {"kind": "fake", "argv": ["sh", "-c", script(2)]}]}),
    );
    let st: Vec<_> = f["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["status"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        st,
        ["started", "pending", "pending"],
        "concurrency limit honoured"
    );
    let base = git(&d, &["rev-parse", "HEAD"]);
    for a in f["attempts"].as_array().unwrap() {
        assert_eq!(a["baseline"], base.as_str());
    }
    assert_eq!(
        code(
            &r,
            "fan.start",
            json!({"id": "fx", "repo": d, "prompt": "p", "attempts": [{"kind": "fake", "argv": ["true"]}]})
        ),
        "conflict"
    );
    let c = until("attempt 0 diff", 10, || {
        let c = ok(&r, "fan.compare", json!({"id": "fx"}));
        (c["attempts"][0]["observed_changes"]["files"] == 2).then_some(c)
    });
    let a0 = &c["attempts"][0];
    assert_eq!(a0["observed_changes"]["source"], "observed");
    assert!(a0["observed_changes"]["insertions"].as_u64().unwrap() >= 2);
    assert!(a0["claimed_summary"].is_null());
    assert!(c["note"].as_str().unwrap().contains("nothing is merged"));
    // The second worktree is a different directory with its own baseline.
    assert_ne!(c["attempts"][0]["worktree"], c["attempts"][1]["worktree"]);
    assert_eq!(
        code(
            &r,
            "fan.select",
            json!({"id": "fx", "attempt": 9, "by": "me"})
        ),
        "not_found"
    );
    let s = ok(
        &r,
        "fan.select",
        json!({"id": "fx", "attempt": 0, "by": "me"}),
    );
    assert_eq!(
        s["retained"].as_array().unwrap().len(),
        3,
        "rejected work is kept"
    );
    for a in c["attempts"].as_array().unwrap() {
        assert!(Path::new(a["worktree"].as_str().unwrap()).exists());
    }
    assert!(
        !d.join("out.txt").exists(),
        "nothing merged into the main checkout"
    );
    assert_eq!(
        ok(&r, "fan.status", json!({"id": "fx"}))["selected"]["attempt"],
        0
    );
}

#[test]
fn failed_fan_preflight_keeps_references_to_worktrees_created_before_the_error() {
    let r = rt();
    let d = repo("fan-preflight", &[("base.txt", "base\n")]);
    let occupied = common::channel_worktree(&d, "preflight-1");
    std::fs::create_dir_all(&occupied).unwrap();
    std::fs::write(occupied.join("keep.txt"), "keep").unwrap();
    let error = r
        .call(
            "fan.start",
            json!({"id":"preflight", "repo":d, "prompt":"never sent", "attempts":[
                {"kind":"fake", "argv":["/bin/sh","-c","touch should-not-run"]},
                {"kind":"fake", "argv":["/bin/sh","-c","touch should-not-run"]}
            ]}),
        )
        .unwrap_err();
    if error.code == "locked" {
        assert!(
            error.message.contains("Teamwork") || error.message.contains("teamwork"),
            "expected the Teamwork pack lock, got {error:?}"
        );
        let _ = common::remove_own(&d);
        return;
    }
    assert_eq!(error.code, "git_failed");
    let status = ok(&r, "fan.status", json!({"id":"preflight"}));
    assert_eq!(status["attempts"].as_array().unwrap().len(), 1, "{status}");
    assert_eq!(status["attempts"][0]["status"], "failed", "{status}");
    let retained = PathBuf::from(status["attempts"][0]["worktree"].as_str().unwrap());
    assert!(
        retained.is_dir(),
        "the retained worktree is referenced in fan.status"
    );
    assert!(r.call("agent.get", json!({"agent":"preflight-0"})).is_err());
    let _ = common::remove_own(&d);
}

// ---------------------------------------------------------------- AGT-047

#[test]
fn review_comments_anchor_to_checkpoint_lines_and_go_outdated() {
    let r = rt();
    let d = repo("rev", &[("f.txt", "one\ntwo\nthree\n")]);
    let cp = ok(&r, "checkpoint.create", json!({"path": d, "label": "c1"}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let c1 = ok(
        &r,
        "review.comment",
        json!({"path": d, "checkpoint": cp, "file": "f.txt", "line": 2, "text": "why two?", "author": "alice"}),
    );
    ok(
        &r,
        "review.comment",
        json!({"path": d, "checkpoint": cp, "file": "f.txt", "line": 3, "text": "three is odd"}),
    );
    assert_eq!(
        code(
            &r,
            "review.comment",
            json!({"path": d, "checkpoint": cp, "file": "../etc/passwd", "line": 1, "text": "x"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "review.comment",
            json!({"path": d, "checkpoint": cp, "file": "f.txt", "line": 99, "text": "x"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "review.comment",
            json!({"path": d, "checkpoint": cp, "file": "nope.txt", "line": 1, "text": "x"})
        ),
        "not_found"
    );
    assert_eq!(
        code(
            &r,
            "review.list",
            json!({"path": d, "checkpoint": "missing"})
        ),
        "not_found"
    );
    let l = ok(&r, "review.list", json!({"path": d, "checkpoint": cp}));
    assert!(
        l["comments"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["outdated"] == false && c["revision"].as_str().unwrap().len() == 40)
    );
    // mutate line 2 only: its comment goes outdated, the other stays current
    std::fs::write(d.join("f.txt"), "one\nTWO\nthree\n").unwrap();
    let l = ok(&r, "review.list", json!({"path": d, "checkpoint": cp}));
    let by = |id: &Value| {
        l["comments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == *id)
            .unwrap()
            .clone()
    };
    assert_eq!(by(&c1["id"])["outdated"], true);
    assert_eq!(
        l["comments"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["outdated"] == false)
            .count(),
        1
    );
    start(&r, "rv", "fake", "while read l; do echo FB:$l; done");
    let s = ok(
        &r,
        "review.send",
        json!({"path": d, "checkpoint": cp, "agent": "rv"}),
    );
    assert_eq!(s["sent"], 1);
    assert_eq!(s["skipped_outdated"].as_array().unwrap().len(), 1);
    wait_text(&r, "rv", "three is odd");
    assert!(
        !screen(&r, "rv").contains("why two"),
        "outdated comments are not sent"
    );
}

// ------------------------------------------------------------ AGT-050/051

#[test]
fn shipping_is_three_confirmed_steps_bound_to_exact_revisions() {
    let r = rt();
    let d = repo("ship", &[("f.txt", "one\n")]);
    let bare = tmp("ship-remote");
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git(&d, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&d, &["push", "-q", "origin", "main"]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(d.join("f.txt"), "one\ntwo\n").unwrap();
    let p = ok(&r, "ship.preview", json!({"path": d}));
    let plan = p["plan"].as_str().unwrap().to_string();
    assert_eq!(p["branch"], "feature");
    assert_eq!(p["remote"]["url"], bare.to_str().unwrap());
    assert!(p["blocked"].is_null());
    let dg = p["steps"]["commit"]["confirm"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        code(
            &r,
            "ship.commit",
            json!({"plan": plan, "confirm": "wrong", "message": "m"})
        ),
        "confirmation_mismatch"
    );
    // changes made after the preview invalidate it
    std::fs::write(d.join("g.txt"), "late\n").unwrap();
    assert_eq!(
        code(
            &r,
            "ship.commit",
            json!({"plan": plan, "confirm": dg, "message": "m"})
        ),
        "stale_plan"
    );
    std::fs::remove_file(d.join("g.txt")).unwrap();
    let c = ok(
        &r,
        "ship.commit",
        json!({"plan": plan, "confirm": dg, "message": "add two"}),
    );
    let head = c["commit"].as_str().unwrap().to_string();
    assert_eq!(git(&d, &["rev-parse", "HEAD"]), head);
    // PR needs a pushed commit; push needs the exact commit
    assert_eq!(
        code(
            &r,
            "ship.pr",
            json!({"plan": plan, "confirm": head, "title": "t", "dry_run": true})
        ),
        "not_pushed"
    );
    assert_eq!(
        code(
            &r,
            "ship.push",
            json!({"plan": plan, "confirm": "deadbeef"})
        ),
        "stale_plan"
    );
    let pu = ok(&r, "ship.push", json!({"plan": plan, "confirm": head}));
    assert_eq!(pu["verified"], true);
    assert_eq!(pu["remote_sha"], head.as_str());
    assert_eq!(git(&bare, &["rev-parse", "refs/heads/feature"]), head);
    assert_eq!(
        code(
            &r,
            "ship.pr",
            json!({"plan": plan, "confirm": "other", "title": "t", "dry_run": true})
        ),
        "confirmation_mismatch"
    );
    let pr = ok(
        &r,
        "ship.pr",
        json!({"plan": plan, "confirm": head, "title": "t", "dry_run": true}),
    );
    assert_eq!(pr["dry_run"], true);
    assert!(!pr["command"].to_string().contains("merge"));
    // protected branch: push refused
    git(&d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("f.txt"), "x\n").unwrap();
    let p2 = ok(&r, "ship.preview", json!({"path": d}));
    assert!(p2["blocked"].as_str().unwrap().contains("protected"));
    let plan2 = p2["plan"].as_str().unwrap();
    let c2 = ok(
        &r,
        "ship.commit",
        json!({"plan": plan2, "confirm": p2["steps"]["commit"]["confirm"], "message": "m"}),
    );
    assert_eq!(
        code(
            &r,
            "ship.push",
            json!({"plan": plan2, "confirm": c2["commit"]})
        ),
        "protected"
    );
}

#[test]
fn ship_commit_refuses_a_stale_plan_when_an_already_modified_file_changes() {
    let r = rt();
    let original = repo("ship-content", &[("f.txt", "one\n")]);
    let d = original.join("checkout ");
    std::fs::create_dir(&d).unwrap();
    for name in [".git", "f.txt"] {
        std::fs::rename(original.join(name), d.join(name)).unwrap();
    }
    git(&d, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(d.join("f.txt"), "one\ntwo\n").unwrap();
    let p = ok(&r, "ship.preview", json!({"path": d}));
    let plan = p["plan"].as_str().unwrap().to_string();
    let dg = p["steps"]["commit"]["confirm"]
        .as_str()
        .unwrap()
        .to_string();
    // Change the SAME already-modified file: `git status --porcelain` is unchanged (still ` M f.txt`),
    // so a digest of only the porcelain would commit the new content unseen. The content digest
    // catches it as a stale plan.
    std::fs::write(d.join("f.txt"), "one\nTWO is different\n").unwrap();
    assert_eq!(
        code(
            &r,
            "ship.commit",
            json!({"plan": plan, "confirm": dg, "message": "m"})
        ),
        "stale_plan"
    );
}

fn big(p: &Path) {
    std::fs::write(p, vec![b'x'; 9 << 20]).unwrap();
}

#[test]
fn a_large_untracked_file_is_previewed_and_an_edit_to_it_is_still_caught() {
    let r = rt();
    let d = repo("big", &[("f.txt", "1\n")]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    big(&d.join("model.bin"));
    let p = ok(&r, "ship.preview", json!({"path": d}));
    std::fs::write(d.join("model.bin"), vec![b'y'; 9 << 20]).unwrap();
    let confirm = &p["steps"]["commit"]["confirm"];
    let args = json!({"plan": p["plan"], "confirm": confirm, "message": "m"});
    assert_eq!(code(&r, "ship.commit", args), "stale_plan");
}

#[test]
fn a_commit_that_was_made_is_never_reported_as_failed() {
    use std::os::unix::fs::PermissionsExt;
    let r = rt();
    let d = repo("hookbig", &[("f.txt", "1\n")]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(d.join("f.txt"), "2\n").unwrap();
    std::fs::create_dir_all(d.join(".git/hooks")).unwrap();
    let hook = d.join(".git/hooks/post-commit");
    std::fs::write(&hook, "#!/bin/sh\nhead -c 9437184 /dev/zero > bundle.out\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    ok(&r, "git.trust", json!({"path": d, "confirm": "trust"}));
    let p = ok(&r, "ship.preview", json!({"path": d}));
    let c = ok(
        &r,
        "ship.commit",
        json!({"plan": p["plan"], "confirm": p["steps"]["commit"]["confirm"], "message": "m"}),
    );
    assert_eq!(c["commit"], git(&d, &["rev-parse", "HEAD"]));
}

#[test]
fn a_verification_of_a_tree_that_cannot_be_fingerprinted_is_never_current() {
    let r = rt();
    let d = repo("fanbig", &[("a.txt", "base\n")]);
    let f = ok(
        &r,
        "fan.start",
        json!({"id": "fb", "repo": d, "prompt": "do it",
            "attempts": [{"kind": "fake", "argv": ["sh", "-c", "sleep 60"]}]}),
    );
    big(&PathBuf::from(f["attempts"][0]["worktree"].as_str().unwrap()).join("model.bin"));
    let v = ok(
        &r,
        "fan.verify",
        json!({"id": "fb", "argv": ["sh", "-c", "echo changed > a.txt"]}),
    );
    assert!(v["results"][0]["verification"]["void"].is_string(), "{v}");
    let s = ok(&r, "fan.status", json!({"id": "fb"}));
    assert_eq!(s["attempts"][0]["verification"]["stale"], true, "{s}");
}

#[test]
fn ship_binds_the_push_destination_not_the_fetch_url() {
    let r = rt();
    let d = repo("pushurl", &[("f.txt", "1\n")]);
    git(
        &d,
        &["remote", "add", "origin", "https://fetch.example/o/r.git"],
    );
    git(
        &d,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "https://push.example/o/r.git",
        ],
    );
    // ship.preview shows the effective push URL (where ship.push actually sends), not the fetch URL.
    let p = ok(&r, "ship.preview", json!({"path": d}));
    assert_eq!(p["remote"]["url"], "https://push.example/o/r.git", "{p}");
    // publish.confirm binds the same push destination.
    let head = git(&d, &["rev-parse", "HEAD"]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    let c = ok(
        &r,
        "publish.confirm",
        json!({"dir": d, "step": "push", "revision": head, "remote": "origin", "branch": "feature"}),
    );
    assert_eq!(c["remote_url"], "https://push.example/o/r.git", "{c}");
    // With several push destinations the preview names every one.
    git(
        &d,
        &[
            "remote",
            "set-url",
            "--add",
            "--push",
            "origin",
            "https://two.example/o/r.git",
        ],
    );
    let p = ok(&r, "ship.preview", json!({"path": d}));
    assert_eq!(
        p["remote"]["url"], "https://push.example/o/r.git, https://two.example/o/r.git",
        "{p}"
    );
    let c = ok(
        &r,
        "publish.confirm",
        json!({"dir": d, "step": "push", "revision": head, "remote": "origin", "branch": "feature"}),
    );
    assert_eq!(c["remote_url"], p["remote"]["url"], "{c}");
    git(
        &d,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "https://replacement.example/o/r.git",
            "https://two.example/o/r.git",
        ],
    );
    assert_eq!(
        code(&r, "ship.push", json!({"plan": p["plan"], "confirm": head})),
        "stale_plan"
    );
    assert_eq!(
        code(
            &r,
            "publish.push",
            json!({"confirmation": c["confirmation"]})
        ),
        "stale"
    );
}

#[test]
fn ship_verifies_the_destinations_it_pushed_to() {
    let r = rt();
    let d = repo("push-to-mirrors", &[("f.txt", "1\n")]);
    let fetch = tmp("push-fetch");
    let mirror_a = tmp("push-mirror-a");
    let mirror_b = tmp("push-mirror-b");
    for remote in [&fetch, &mirror_a, &mirror_b] {
        git(remote, &["init", "-q", "--bare", "--template="]);
    }
    git(&d, &["checkout", "-q", "-b", "feature"]);
    git(&d, &["remote", "add", "origin", fetch.to_str().unwrap()]);
    for remote in [&mirror_a, &mirror_b] {
        git(
            &d,
            &[
                "remote",
                "set-url",
                "--add",
                "--push",
                "origin",
                remote.to_str().unwrap(),
            ],
        );
    }
    let p = ok(&r, "ship.preview", json!({"path": d}));
    let pushed = ok(
        &r,
        "ship.push",
        json!({"plan": p["plan"], "confirm": p["head"]}),
    );
    assert_eq!(pushed["verified"], true, "{pushed}");
    for mirror in [&mirror_a, &mirror_b] {
        assert_eq!(p["head"], git(mirror, &["rev-parse", "refs/heads/feature"]));
    }
    assert_eq!(git(&fetch, &["for-each-ref"]), "");
}

#[test]
fn publishing_reports_partial_pushes_and_checks_the_push_mirrors() {
    let r = rt();
    let d = repo("partial-push", &[("f.txt", "approved\n")]);
    let fetch_only = tmp("partial-fetch");
    let accepting = tmp("partial-accept");
    let diverged = tmp("partial-diverged");
    for remote in [&fetch_only, &accepting, &diverged] {
        git(remote, &["init", "-q", "--bare", "--template="]);
    }
    git(&d, &["checkout", "-qb", "feature"]);
    let approved = git(&d, &["rev-parse", "HEAD"]);
    let other = repo("partial-other", &[("other.txt", "unrelated\n")]);
    let other_head = git(&other, &["rev-parse", "HEAD"]);
    git(
        &other,
        &[
            "push",
            diverged.to_str().unwrap(),
            "HEAD:refs/heads/feature",
        ],
    );
    git(
        &d,
        &["remote", "add", "origin", fetch_only.to_str().unwrap()],
    );
    for remote in [&accepting, &diverged] {
        git(
            &d,
            &[
                "remote",
                "set-url",
                "--add",
                "--push",
                "origin",
                remote.to_str().unwrap(),
            ],
        );
    }

    let preview = ok(&r, "ship.preview", json!({"path": d}));
    let error = r
        .call(
            "ship.push",
            json!({"plan": preview["plan"], "confirm": approved}),
        )
        .unwrap_err();
    assert_eq!(error.code, "push_failed", "{error:?}");
    assert!(
        error.message.contains("1 of 2 push destinations confirmed"),
        "{error:?}"
    );
    assert!(error.message.contains("before retrying"), "{error:?}");
    assert_eq!(
        git(&accepting, &["rev-parse", "refs/heads/feature"]),
        approved
    );
    assert_eq!(
        git(&diverged, &["rev-parse", "refs/heads/feature"]),
        other_head
    );
    assert_eq!(git(&fetch_only, &["for-each-ref"]), "");

    let confirmation = ok(
        &r,
        "publish.confirm",
        json!({"dir": d, "step": "push", "revision": approved,
        "remote": "origin", "branch": "feature"}),
    );
    let pushed = ok(
        &r,
        "publish.push",
        json!({"confirmation": confirmation["confirmation"]}),
    );
    assert_ne!(pushed["push_exit"], 0, "{pushed}");
    assert!(pushed["recovery"].is_string(), "{pushed}");
    let status = ok(
        &r,
        "publish.status",
        json!({"dir": d, "verify_remote": true}),
    );
    for observed in [&pushed["remote_observed"], &status["remote_observed"]] {
        assert_eq!(observed["has_revision"], false, "{observed}");
        assert_eq!(
            observed["destinations"][0]["has_revision"], true,
            "{observed}"
        );
        assert_eq!(
            observed["destinations"][1]["has_revision"], false,
            "{observed}"
        );
    }
}

#[test]
fn publish_review_limits_are_distinct_from_a_missing_remote() {
    let r = rt();
    let d = repo("push-limit", &[("file.txt", "approved\n")]);
    git(&d, &["checkout", "-qb", "feature"]);
    let head = git(&d, &["rev-parse", "HEAD"]);
    let confirm = || json!({"dir": d, "step": "push", "revision": head, "remote": "origin", "branch": "feature"});
    let preview = || ok(&r, "ship.preview", json!({"path": d}));
    assert_eq!(code(&r, "publish.confirm", confirm()), "not_found");
    assert!(preview()["remote"].get("error").is_none());

    git(
        &d,
        &["remote", "add", "origin", "https://fetch.example/repo"],
    );
    for i in 0..17 {
        let url = format!("https://push.example/{i}");
        git(&d, &["config", "--add", "remote.origin.pushurl", &url]);
    }
    assert_eq!(code(&r, "publish.confirm", confirm()), "too_large");
    let p = preview();
    assert_eq!(p["remote"]["error"]["code"], "too_large", "{p}");
    assert_eq!(
        code(&r, "ship.push", json!({"plan": p["plan"], "confirm": head})),
        "too_large"
    );

    git(&d, &["config", "--unset-all", "remote.origin.pushurl"]);
    let large = format!("https://push.example/{}", "x".repeat(32 * 1024));
    git(&d, &["config", "--add", "remote.origin.pushurl", &large]);
    let e = r.call("publish.confirm", confirm()).unwrap_err();
    assert_eq!(e.code, "too_large", "{e:?}");
    assert!(e.message.contains("32 KiB"), "{e:?}");
}

/// Makes every commit in `d` fail.
fn no_identity(d: &Path) {
    git(d, &["config", "user.useConfigOnly", "true"]);
    git(d, &["config", "user.email", ""]);
    git(d, &["config", "user.name", ""]);
}

/// A tracked folder replaced by a file is a change like any other.
#[test]
fn a_folder_replaced_by_a_file_can_be_previewed() {
    let r = rt();
    let d = repo("dirfile", &[("f.txt", "1\n")]);
    std::fs::create_dir(d.join("dd")).unwrap();
    std::fs::write(d.join("dd/x"), "1\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "folder"]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    std::fs::rename(d.join("dd"), d.join("old")).unwrap();
    std::fs::write(d.join("dd"), "now a file\n").unwrap();
    ok(&r, "ship.preview", json!({"path": d}));
}

#[test]
fn ship_merge_leaves_the_base_as_it_was_when_the_commit_fails() {
    let r = rt();
    let d = repo("merge-hooks", &[("f.txt", "base\n")]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(d.join("g.txt"), "g\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "feature"]);
    git(&d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("h.txt"), "h\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "main-advances"]);
    let base_head = git(&d, &["rev-parse", "HEAD"]);
    // Without an identity git makes the merge and then cannot commit it.
    no_identity(&d);
    let c = ok(
        &r,
        "ship.merge_check",
        json!({"repo": d, "branch": "feature", "base": "main"}),
    );
    assert_eq!(c["clean"], true);
    let confirm = c["confirm"].as_str().unwrap().to_string();
    let merge = || {
        r.call(
            "ship.merge",
            json!({"repo": d, "branch": "feature", "base": "main", "strategy": "merge", "message": "merge it", "confirm": confirm}),
        )
    };
    // The commit fails; the base is left exactly as it was,
    // without a `reset --hard` that would wipe unrelated working-tree edits.
    let e = merge().unwrap_err();
    assert_eq!(e.code, "merge_failed", "{}", e.message);
    assert!(e.message.contains(&base_head), "{}", e.message);
    assert_eq!(
        git(&d, &["rev-parse", "HEAD"]),
        base_head,
        "base HEAD unchanged"
    );
    assert_eq!(
        git(&d, &["status", "--porcelain"]),
        "",
        "no merge left in progress"
    );
}

#[test]
fn ship_squash_merge_leaves_no_dirty_tree_when_the_commit_fails() {
    let r = rt();
    let d = repo("squash-hooks", &[("f.txt", "base\n")]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    // The branch both modifies a tracked file and adds a new one, so a mixed reset would leave
    // both staged/working (the bug); only a hard reset restores a clean tree.
    std::fs::write(d.join("f.txt"), "base\nmore\n").unwrap();
    std::fs::write(d.join("g.txt"), "g\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "feature"]);
    git(&d, &["checkout", "-q", "main"]);
    let base_head = git(&d, &["rev-parse", "HEAD"]);
    // Without an identity git makes the merge and then cannot commit it.
    no_identity(&d);
    let c = ok(
        &r,
        "ship.merge_check",
        json!({"repo": d, "branch": "feature", "base": "main"}),
    );
    let confirm = c["confirm"].as_str().unwrap().to_string();
    ok(&r, "git.trust", json!({"path": d, "confirm": "trust"}));
    let e = r
        .call(
            "ship.merge",
            json!({"repo": d, "branch": "feature", "base": "main", "strategy": "squash", "message": "squash it", "confirm": confirm}),
        )
        .unwrap_err();
    assert_eq!(e.code, "merge_failed", "{}", e.message);
    assert_eq!(
        git(&d, &["rev-parse", "HEAD"]),
        base_head,
        "base HEAD unchanged"
    );
    // The squash staged content (modified f.txt + new g.txt) must be fully discarded, not left
    // dirty in the index/working tree for a later ship.preview/commit to pick up.
    assert_eq!(
        git(&d, &["status", "--porcelain"]),
        "",
        "the failed squash left a dirty tree"
    );
}

#[test]
fn ship_preview_rejects_malformed_run_identity_before_path_access() {
    let r = rt();
    let first = r
        .call(
            "ship.preview",
            json!({"path":"/path/that/must/not/be/read", "run_id": 7}),
        )
        .expect_err("malformed run identity must be refused");
    if first.code == "locked" {
        assert!(
            first.message.contains("packs.review"),
            "expected the Review pack lock, got {first:?}"
        );
        return;
    }
    assert_eq!(first.code, "invalid_params", "{first:?}");
    assert_eq!(
        code(
            &r,
            "ship.preview",
            json!({"path":"/path/that/must/not/be/read", "run_id": ""})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "ship.preview",
            json!({"path":"/path/that/must/not/be/read", "run_id": null}),
        ),
        "invalid_params"
    );
}

#[test]
fn repo_hooks_are_listed_and_never_bypassed() {
    let r = rt();
    let d = repo("hook", &[("f.txt", "one\n")]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    let hook = d.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(d.join(".git/hooks")).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho blocked-by-policy >&2\nexit 1\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(d.join("f.txt"), "two\n").unwrap();
    let p = ok(&r, "ship.preview", json!({"path": d}));
    assert_eq!(p["hooks"]["will_run"], json!(["pre-commit"]));
    // The repository's own hook runs on commit, so a person has to trust the repository first.
    let commit = || {
        r.call(
            "ship.commit",
            json!({"plan": p["plan"], "confirm": p["steps"]["commit"]["confirm"], "message": "m"}),
        )
        .unwrap_err()
    };
    assert_eq!(commit().code, "untrusted_repository");
    ok(&r, "git.trust", json!({"path": d, "confirm": "trust"}));
    let e = commit();
    assert_eq!(e.code, "commit_failed");
    assert!(e.message.contains("blocked-by-policy"));
    assert_eq!(git(&d, &["rev-list", "--count", "HEAD"]), "1");
}

#[test]
fn merge_check_reports_conflicts_without_touching_anything() {
    let r = rt();
    let d = repo("mc", &[("f.txt", "base\n")]);
    git(&d, &["checkout", "-q", "-b", "left"]);
    std::fs::write(d.join("f.txt"), "left\n").unwrap();
    git(&d, &["commit", "-qam", "left"]);
    git(&d, &["checkout", "-q", "main"]);
    git(&d, &["checkout", "-q", "-b", "ff"]);
    std::fs::write(d.join("new.txt"), "n\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "ff"]);
    git(&d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("f.txt"), "main\n").unwrap();
    git(&d, &["commit", "-qam", "main"]);
    let head = git(&d, &["rev-parse", "HEAD"]);
    let c = ok(
        &r,
        "ship.merge_check",
        json!({"repo": d, "branch": "left", "base": "main"}),
    );
    assert_eq!(c["clean"], false);
    assert_eq!(c["conflicts"], json!(["f.txt"]));
    assert_eq!(c["modified_anything"], false);
    assert_eq!(git(&d, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&d, &["status", "--porcelain"]), "");
    assert_eq!(
        code(
            &r,
            "ship.merge_check",
            json!({"repo": d, "branch": "left", "base": "develop"})
        ),
        "base_mismatch"
    );
    assert_eq!(
        code(
            &r,
            "ship.merge_check",
            json!({"repo": d, "branch": "--bad"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "ship.merge_check",
            json!({"repo": d, "branch": "nonexistent"})
        ),
        "not_found"
    );
    std::fs::write(d.join("dirty.txt"), "d").unwrap();
    assert_eq!(
        code(&r, "ship.merge_check", json!({"repo": d, "branch": "left"})),
        "dirty_base"
    );
}

#[test]
fn agent_discover_with_user_defined_wrappers() {
    let r = rt();
    ok(
        &r,
        "settings.set",
        json!({"key": "agents.wrappers", "value": "custom-wrapper"}),
    );

    let presets = ok(&r, "agent.presets", json!({"verify": false}));
    assert!(presets.is_array());
}

#[test]
fn agent_discover_wrappers_from_comma_separated_string() {
    let r = rt();
    ok(
        &r,
        "settings.set",
        json!({"key": "agents.wrappers", "value": "wrapper1, wrapper2, wrapper3"}),
    );

    let presets = ok(&r, "agent.presets", json!({"verify": false}));
    assert!(presets.is_array());
}

#[test]
fn agent_discover_wrappers_from_json_array() {
    let r = rt();
    ok(
        &r,
        "settings.set",
        json!({"key": "agents.wrappers", "value": "[\"wrapper1\", \"wrapper2\"]"}),
    );

    let presets = ok(&r, "agent.presets", json!({"verify": false}));
    assert!(presets.is_array());
}

#[test]
fn agent_auto_detect_from_foreground_process() {
    let r = rt();

    // Auto-detect agents from current foreground processes
    let result = ok(&r, "agent.auto_detect", json!({}));

    // Should return a detected array (might be empty if no agents are running)
    assert!(result.get("detected").is_some());
    assert!(result["detected"].is_array());
}

#[test]
fn ship_preview_never_shows_remote_credentials_and_keeps_a_bounded_plan_store() {
    let r = rt();
    let d = repo("creds", &[("a.txt", "1\n")]);
    git(
        &d,
        &[
            "remote",
            "add",
            "origin",
            "https://alice:ghp_SUPERSECRET123@github.com/o/r.git",
        ],
    );
    let p = ok(&r, "ship.preview", json!({"path": d}));
    let shown = p.to_string();
    assert!(
        !shown.contains("ghp_SUPERSECRET123") && !shown.contains("alice:"),
        "{shown}"
    );
    assert!(shown.contains("github.com/o/r.git"), "{shown}");
    // Every preview records a plan; the store keeps the newest 64, not all of them.
    let first = p["plan"].as_str().unwrap().to_string();
    let mut last = String::new();
    for _ in 0..70 {
        last = ok(&r, "ship.preview", json!({"path": d}))["plan"]
            .as_str()
            .unwrap()
            .to_string();
    }
    assert_eq!(
        code(
            &r,
            "ship.commit",
            json!({"plan": first, "confirm": "x", "message": "m"})
        ),
        "not_found"
    );
    assert_ne!(
        code(
            &r,
            "ship.commit",
            json!({"plan": last, "confirm": "x", "message": "m"})
        ),
        "not_found"
    );
    // The publish steps show the same remote without its credentials.
    let head = git(&d, &["rev-parse", "HEAD"]);
    git(&d, &["checkout", "-q", "-b", "feature"]);
    let c = ok(
        &r,
        "publish.confirm",
        json!({"dir": d, "step": "push", "revision": head, "remote": "origin", "branch": "feature"}),
    );
    assert!(!c.to_string().contains("ghp_SUPERSECRET123"), "{c}");
    assert!(c.to_string().contains("github.com/o/r.git"), "{c}");
}

/// `ship.merge` runs the repository's hooks, so it asks for trust first and a refusing hook stops
/// it with the base as it was.
#[test]
fn ship_merge_runs_hooks_of_a_trusted_repository_only() {
    use std::os::unix::fs::PermissionsExt;
    let r = rt();
    for strategy in ["merge", "squash"] {
        let d = repo(&format!("hooks-{strategy}"), &[("f.txt", "base\n")]);
        git(&d, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(d.join("g.txt"), "g\n").unwrap();
        git(&d, &["add", "."]);
        git(&d, &["commit", "-qm", "feature"]);
        git(&d, &["checkout", "-q", "main"]);
        let head = git(&d, &["rev-parse", "HEAD"]);
        std::fs::create_dir_all(d.join(".git/hooks")).unwrap();
        let hook = d.join(".git/hooks/commit-msg");
        let set = |body: &str| {
            std::fs::write(&hook, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        set("echo rejected-by-hook >&2; exit 1");
        let merge = || {
            let c = ok(
                &r,
                "ship.merge_check",
                json!({"repo": d, "branch": "feature", "base": "main"}),
            );
            r.call(
                "ship.merge",
                json!({"repo": d, "branch": "feature", "base": "main", "strategy": strategy,
                    "message": "m", "confirm": c["confirm"]}),
            )
        };
        let trust = || {
            ok(&r, "git.trust", json!({"path": d, "confirm": "trust"}));
        };
        assert_eq!(merge().unwrap_err().code, "untrusted_repository");
        trust();
        let e = merge().unwrap_err();
        assert_eq!(e.code, "merge_failed", "{}", e.message);
        assert!(e.message.contains("rejected-by-hook"), "{}", e.message);
        assert_eq!(git(&d, &["rev-parse", "HEAD"]), head);
        assert_eq!(git(&d, &["status", "--porcelain"]), "");
        set("touch \"$(git rev-parse --git-dir)/ran\"");
        trust();
        assert_eq!(merge().unwrap()["merged"], true);
        assert!(
            d.join(".git/ran").exists(),
            "{strategy}: the hook did not run"
        );
    }
}
