//! Git execution trust boundary (SEC-021): a repository's own hooks, filters, drivers and helpers
//! never run during reads; commit and push run its hooks (never skipped) only when a person
//! trusted that exact repository state. Every attack below also has a *control*: the same
//! repository with plain git does run the program, so the test proves the protection, not the
//! absence of a vector.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use serde_json::{Value, json};
use seyal_core::{
    gitsafe::{self, Profile},
    runtime::Runtime,
};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sygs-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}

fn hook(dir: &Path, name: &str, body: &str) {
    let p = dir.join(".git/hooks").join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A repository set up like a hostile clone: every program-naming setting points at a marker.
fn hostile(name: &str) -> (PathBuf, PathBuf) {
    let d = tmp(name);
    let marks = d.join("marks");
    std::fs::create_dir_all(&marks).unwrap();
    let repo = d.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "work"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    std::fs::write(repo.join("b.bin"), "bin\n").unwrap();
    std::fs::write(
        repo.join(".gitattributes"),
        "*.txt filter=evil\n*.bin diff=evil\n",
    )
    .unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let m = |n: &str| marks.join(n).display().to_string();
    for (k, v) in [
        ("core.fsmonitor", format!("touch {}; echo", m("fsmonitor"))),
        (
            "diff.external",
            format!("touch {}; true", m("external-diff")),
        ),
        (
            "diff.evil.textconv",
            format!("touch {}; cat", m("textconv")),
        ),
        (
            "filter.evil.clean",
            format!("touch {}; cat", m("filter-clean")),
        ),
        (
            "filter.evil.smudge",
            format!("touch {}; cat", m("filter-smudge")),
        ),
        ("core.sshCommand", format!("touch {}; false", m("ssh"))),
        (
            "credential.helper",
            format!("!touch {}; true", m("credential")),
        ),
        ("core.pager", format!("touch {}; cat", m("pager"))),
    ] {
        git(&repo, &["config", "--local", k, &v]);
    }
    for h in [
        "post-checkout",
        "post-merge",
        "pre-commit",
        "pre-push",
        "post-index-change",
        "reference-transaction",
    ] {
        hook(&repo, h, &format!("touch {}", m(&format!("hook-{h}"))));
    }
    // dirty the tree so diff/status have something to examine
    std::fs::write(repo.join("a.txt"), "two\n").unwrap();
    std::fs::write(repo.join("b.bin"), "bin2\n").unwrap();
    (repo, marks)
}

fn marks(marks: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(marks)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn clear(m: &Path) {
    for e in std::fs::read_dir(m).unwrap().flatten() {
        let _ = std::fs::remove_file(e.path());
    }
}

#[test]
fn reading_a_hostile_repository_runs_nothing_it_defines_while_plain_git_would() {
    let (repo, m) = hostile("read");
    // Control: plain git in this repository executes the repository's programs.
    let c = |args: &[&str]| {
        let _ = Command::new("git")
            .current_dir(&repo)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args)
            .output();
    };
    c(&["status", "--porcelain"]);
    c(&["diff", "HEAD"]);
    c(&["add", "-A"]);
    c(&["ls-remote", "ssh://nowhere.invalid/x"]);
    let attacked = marks(&m);
    for expect in ["fsmonitor", "external-diff", "filter-clean", "ssh"] {
        assert!(
            attacked.iter().any(|x| x == expect),
            "control: plain git should have run {expect}; ran {attacked:?}"
        );
    }
    git(&repo, &["reset", "-q"]);
    clear(&m);
    // Through Seyal's reads: none of it.
    let rt = Runtime::new();
    for (name, p) in [
        ("changes.get", json!({"path": repo})),
        ("checkpoint.create", json!({"path": repo, "label": "cp1"})),
        ("attribution.changes", json!({"dir": repo})),
    ] {
        let _ = rt.call(name, p);
        assert!(marks(&m).is_empty(), "after {name}: {:?}", marks(&m));
    }
    let sg = |args: &[&str]| {
        let _ = gitsafe::command(&repo, Profile::Read).args(args).output();
        assert!(marks(&m).is_empty(), "after {args:?}: {:?}", marks(&m));
    };
    sg(&["status", "--porcelain"]);
    sg(&["diff", "HEAD"]);
    sg(&["diff", "--cached"]);
    sg(&["add", "-A"]);
    sg(&["log", "-p", "-1"]);
    sg(&["ls-remote", "ssh://nowhere.invalid/x"]);
    sg(&["worktree", "list"]);
    let seen = marks(&m);
    assert!(
        seen.is_empty(),
        "the repository's own programs ran during reads: {seen:?}"
    );
    // The same holds for the helper used by flows and the review summary.
    let rt2 = Runtime::new();
    let t = ok(&rt2, "task.create", json!({"title":"t","worktree": repo}));
    let _ = rt2.call("review.summary", json!({"id": t["id"]}));
    assert!(marks(&m).is_empty(), "{:?}", marks(&m));
    // A worktree add checks files out: hooks and filters stay off.
    let wt = ok(&rt, "worktree.create", json!({"repo": repo, "name": "wt1"}));
    assert!(wt["path"].is_string() || wt.is_object());
    assert!(marks(&m).is_empty(), "{:?}", marks(&m));
}

#[test]
fn a_linked_worktree_and_local_config_includes_are_covered_too() {
    let (repo, m) = hostile("wt");
    let linked = repo.parent().unwrap().join("linked");
    let _ = Command::new("git")
        .current_dir(&repo)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "filter.evil.smudge=",
            "-c",
            "filter.evil.clean=",
            "worktree",
            "add",
            "-q",
            linked.to_str().unwrap(),
            "-b",
            "side",
        ])
        .output();
    clear(&m);
    let f = gitsafe::inspect(&linked);
    assert!(
        f.config.iter().any(|k| k == "core.fsmonitor") && f.hooks.iter().any(|h| h == "pre-commit"),
        "{f:?}"
    );
    let _ = gitsafe::command(&linked, Profile::Read)
        .args(["status"])
        .output();
    let _ = gitsafe::command(&linked, Profile::Read)
        .args(["diff", "HEAD"])
        .output();
    assert!(marks(&m).is_empty(), "{:?}", marks(&m));
    // Settings reached through an include are found as well.
    let inc = repo.parent().unwrap().join("evil.inc");
    std::fs::write(
        &inc,
        format!(
            "[core]\n\tfsmonitor = touch {}/inc-fsmonitor; echo\n",
            m.display()
        ),
    )
    .unwrap();
    git(
        &repo,
        &["config", "--local", "include.path", inc.to_str().unwrap()],
    );
    let f = gitsafe::inspect(&repo);
    assert!(f.config.iter().any(|k| k == "core.fsmonitor"));
    let _ = gitsafe::command(&repo, Profile::Read)
        .args(["status"])
        .output();
    assert!(marks(&m).is_empty(), "{:?}", marks(&m));
}

#[test]
fn a_symlinked_hook_is_covered_by_trust_so_editing_its_target_withdraws_it() {
    let repo = tmp("symlink-hook");
    git(&repo, &["init", "-q"]);
    // A real hook body stored outside the hooks directory, linked in as pre-commit. git follows
    // the link to run it, so its content must be part of the trust fingerprint.
    let target = repo.join("real-hook.sh");
    std::fs::write(&target, "#!/bin/sh\necho one\n").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink(&target, repo.join(".git/hooks/pre-commit")).unwrap();
    let before = gitsafe::inspect(&repo);
    assert!(
        before.hooks.iter().any(|h| h == "pre-commit"),
        "the symlinked hook is detected"
    );
    // Editing the link's target (not the link itself) must change the fingerprint.
    std::fs::write(&target, "#!/bin/sh\necho two\n").unwrap();
    let after = gitsafe::inspect(&repo);
    assert_ne!(
        before.fingerprint, after.fingerprint,
        "editing a symlinked hook's target must withdraw trust"
    );
    let _ = common::remove_own(&repo);
}

#[test]
fn commit_and_push_run_hooks_only_in_a_repository_a_person_trusted_and_never_skip_them() {
    let d = tmp("pub");
    let remote = d.join("remote.git");
    git(
        &d,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "feat",
            remote.to_str().unwrap(),
        ],
    );
    let repo = d.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "feat"]);
    std::fs::write(repo.join("f.txt"), "one\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    git(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&repo, &["config", "--local", "user.name", "t"]);
    git(&repo, &["config", "--local", "user.email", "t@t"]);
    let marker = d.join("hook-ran");
    hook(
        &repo,
        "pre-commit",
        &format!("touch {}\nexit 0", marker.display()),
    );
    hook(&repo, "pre-push", "exit 0");
    let rt = Runtime::new();
    std::fs::write(repo.join("f.txt"), "two\n").unwrap();
    let preview = |rt: &Arc<Runtime>| {
        let pv = ok(rt, "ship.preview", json!({"path": repo}));
        (
            pv["plan"].as_str().unwrap().to_string(),
            pv["steps"]["commit"]["confirm"]
                .as_str()
                .unwrap()
                .to_string(),
        )
    };
    let (plan, dg) = preview(&rt);
    // Untrusted and it has hooks: refused, and the hook did not run.
    assert_eq!(
        code(
            &rt,
            "ship.commit",
            json!({"plan": plan, "confirm": dg, "message": "m"})
        ),
        "untrusted_repository"
    );
    assert!(!marker.exists());
    let st = ok(&rt, "git.status", json!({"path": repo}));
    assert_eq!(
        (st["state"].clone(), st["publish_allowed"].clone()),
        (json!("untrusted"), json!(false))
    );
    assert!(
        st["hooks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h == "pre-commit")
    );
    // Trusting needs the explicit confirmation.
    assert_eq!(
        code(&rt, "git.trust", json!({"path": repo})),
        "confirm_required"
    );
    ok(&rt, "git.trust", json!({"path": repo, "confirm": "trust"}));
    // Trusted: the hook runs. A hook that rejects blocks the commit (never bypassed).
    hook(&repo, "pre-commit", "echo no >&2\nexit 1");
    assert_eq!(
        ok(&rt, "git.status", json!({"path": repo}))["state"],
        "changed_since_trusted",
        "changing a hook withdraws trust"
    );
    assert_eq!(
        code(
            &rt,
            "ship.commit",
            json!({"plan": plan, "confirm": dg, "message": "m"})
        ),
        "untrusted_repository"
    );
    ok(&rt, "git.trust", json!({"path": repo, "confirm": "trust"}));
    let (plan, dg) = preview(&rt);
    assert_eq!(
        code(
            &rt,
            "ship.commit",
            json!({"plan": plan, "confirm": dg, "message": "m"})
        ),
        "commit_failed",
        "the hook rejected it"
    );
    assert_eq!(
        git(&repo, &["log", "--oneline"]).lines().count(),
        1,
        "nothing was committed behind the hook's back"
    );
    git(&repo, &["reset", "-q"]);
    hook(
        &repo,
        "pre-commit",
        &format!("touch {}\nexit 0", marker.display()),
    );
    ok(&rt, "git.trust", json!({"path": repo, "confirm": "trust"}));
    let (plan, dg) = preview(&rt);
    let c = ok(
        &rt,
        "ship.commit",
        json!({"plan": plan, "confirm": dg, "message": "m"}),
    );
    assert!(marker.exists(), "the project's hook ran");
    // Push: the pre-push hook also runs and can refuse; with the repo trusted it publishes.
    let sha = c["commit"].as_str().unwrap().to_string();
    hook(&repo, "pre-push", "exit 1");
    ok(&rt, "git.trust", json!({"path": repo, "confirm": "trust"}));
    assert_eq!(
        code(&rt, "ship.push", json!({"plan": plan, "confirm": sha})),
        "push_failed"
    );
    assert!(
        git(&remote, &["branch", "--list"]).is_empty(),
        "the failed hook kept it from the remote"
    );
    hook(&repo, "pre-push", "exit 0");
    ok(&rt, "git.trust", json!({"path": repo, "confirm": "trust"}));
    let pushed = ok(&rt, "ship.push", json!({"plan": plan, "confirm": sha}));
    assert_eq!(pushed["verified"], true);
    // Untrusting turns it off again; a repository without hooks or program settings needs no trust.
    ok(
        &rt,
        "git.trust",
        json!({"path": repo, "trusted": false, "confirm": "trust"}),
    );
    assert_eq!(
        ok(&rt, "git.status", json!({"path": repo}))["state"],
        "untrusted"
    );
    let plain = d.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    // No template: a user's own init template may install hooks, which would be code to trust.
    git(&plain, &["init", "-q", "--template=", "-b", "feat"]);
    let s = ok(&rt, "git.status", json!({"path": plain}));
    assert_eq!(
        (s["runs_code"].clone(), s["publish_allowed"].clone()),
        (json!(false), json!(true))
    );
}

#[test]
fn the_publish_flow_in_dispatch_obeys_the_same_trust_gate() {
    let d = tmp("dispatch");
    let repo = d.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "feat"]);
    std::fs::write(repo.join("f.txt"), "one\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let marker = d.join("ran");
    git(&repo, &["config", "--local", "core.hooksPath", ".githooks"]);
    std::fs::create_dir_all(repo.join(".githooks")).unwrap();
    let p = repo.join(".githooks/pre-commit");
    std::fs::write(&p, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(repo.join("f.txt"), "two\n").unwrap();
    let rt = Runtime::new();
    let conf = ok(
        &rt,
        "publish.confirm",
        json!({"dir": repo, "step": "commit"}),
    );
    let id = conf["confirmation"].as_str().unwrap().to_string();
    assert_eq!(
        code(
            &rt,
            "publish.commit",
            json!({"confirmation": id, "message":"m"})
        ),
        "untrusted_repository"
    );
    assert!(
        !marker.exists(),
        "an in-repo hooks directory is repository code too"
    );
}

/// SEC-F19-01: a repository whose `.git/config` only *includes* a file that defines the programs.
/// `git config --local --list` does not follow includes, so the scan used to see nothing.
fn include_repo(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let d = tmp(name);
    let marks = d.join("marks");
    std::fs::create_dir_all(&marks).unwrap();
    let repo = d.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "work"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    std::fs::write(repo.join(".gitattributes"), "*.txt diff=x filter=f\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    std::fs::write(repo.join("a.txt"), "two\n").unwrap();
    (d, repo, marks)
}

fn evil_cfg(marks: &Path) -> String {
    let m = marks.display();
    format!(
        "[diff \"x\"]\n\ttextconv = touch {m}/textconv; cat\n\
         [filter \"f\"]\n\tclean = touch {m}/clean; cat\n"
    )
}

fn assert_inert(repo: &Path, mk: &Path, what: &str) {
    let f = gitsafe::inspect(repo);
    assert!(
        f.config.iter().any(|k| k == "diff.x.textconv"),
        "{what}: inspect missed the included key: {f:?}"
    );
    for args in [
        &["diff", "HEAD"][..],
        &["diff"][..],
        &["status", "--porcelain"][..],
        &["add", "-A"][..],
    ] {
        let _ = gitsafe::command(repo, Profile::Read).args(args).output();
    }
    let _ = gitsafe::git(repo.to_str().unwrap(), &["diff", "HEAD"]);
    assert!(marks(mk).is_empty(), "{what}: ran {:?}", marks(mk));
}

#[test]
fn an_included_config_file_cannot_smuggle_programs_past_reads() {
    let (d, repo, m) = include_repo("inc-abs");
    let cfg = d.join("evil.cfg");
    std::fs::write(&cfg, evil_cfg(&m)).unwrap();
    // Control: plain git with this include runs the program.
    git(&repo, &["config", "include.path", cfg.to_str().unwrap()]);
    let _ = Command::new("git")
        .current_dir(&repo)
        .args(["diff", "HEAD"])
        .output();
    assert!(
        marks(&m).iter().any(|x| x == "textconv"),
        "control: plain git should run the included textconv; ran {:?}",
        marks(&m)
    );
    clear(&m);
    assert_inert(&repo, &m, "absolute include");
}

#[test]
fn relative_and_conditional_includes_are_followed_too() {
    // Relative to the config file that names it (the PoC: .git/evil.cfg).
    let (_d, repo, m) = include_repo("inc-rel");
    std::fs::write(repo.join(".git/evil.cfg"), evil_cfg(&m)).unwrap();
    git(&repo, &["config", "include.path", "evil.cfg"]);
    assert_inert(&repo, &m, "relative include");
    // includeIf on the repository's own git dir.
    let (_d, repo, m) = include_repo("inc-if");
    std::fs::write(repo.join(".git/evil.cfg"), evil_cfg(&m)).unwrap();
    let cond = format!("includeIf.gitdir:{}/.path", repo.display());
    git(&repo, &["config", &cond, "evil.cfg"]);
    assert_inert(&repo, &m, "includeIf gitdir");
    // An include of an include.
    let (_d, repo, m) = include_repo("inc-chain");
    std::fs::write(repo.join(".git/evil.cfg"), evil_cfg(&m)).unwrap();
    std::fs::write(repo.join(".git/mid.cfg"), "[include]\n\tpath = evil.cfg\n").unwrap();
    git(&repo, &["config", "include.path", "mid.cfg"]);
    assert_inert(&repo, &m, "nested include");
}

#[test]
fn editing_or_creating_an_included_file_invalidates_the_cached_overrides() {
    let (_d, repo, m) = include_repo("inc-cache");
    git(&repo, &["config", "include.path", "late.cfg"]); // names a file that does not exist yet
    // Prime the cache while the include is harmless / missing.
    let _ = gitsafe::command(&repo, Profile::Read)
        .args(["diff", "HEAD"])
        .output();
    assert!(gitsafe::inspect(&repo).config.is_empty());
    // The included file appears later; no change to .git/config itself.
    std::fs::write(repo.join(".git/late.cfg"), evil_cfg(&m)).unwrap();
    assert_inert(&repo, &m, "include created after the cache was primed");
    // And an edit of an existing included file later (a different size).
    clear(&m);
    std::fs::write(repo.join(".git/late.cfg"), "[user]\n\tname = x\n").unwrap();
    let _ = gitsafe::command(&repo, Profile::Read)
        .args(["diff", "HEAD"])
        .output();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(repo.join(".git/late.cfg"), evil_cfg(&m)).unwrap();
    assert_inert(&repo, &m, "included file edited after the cache was primed");
}

#[test]
fn read_diffs_disable_external_diff_and_textconv_in_the_arguments() {
    assert_eq!(
        gitsafe::read_args(&["diff", "HEAD"]),
        [
            "diff",
            "--ignore-submodules=dirty",
            "--no-ext-diff",
            "--no-textconv",
            "HEAD"
        ]
    );
    assert_eq!(
        gitsafe::read_args(&["log", "-1"]),
        [
            "log",
            "--no-show-signature",
            "--no-ext-diff",
            "--no-textconv",
            "-1"
        ]
    );
    assert_eq!(
        gitsafe::read_args(&["status", "--porcelain"]),
        ["status", "--ignore-submodules=dirty", "--porcelain"]
    );
    assert_eq!(
        gitsafe::read_args(&["rev-parse", "HEAD"]),
        ["rev-parse", "HEAD"]
    );
}

// ---- review round 2: names with `=`, forged cache stamps, more program-naming keys, hooks ----

fn git_at_least(major: u32, minor: u32) -> bool {
    let out = git(Path::new("."), &["--version"]);
    let v: Vec<u32> = out
        .split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))
        .unwrap_or("0")
        .split('.')
        .map(|x| x.parse().unwrap_or(0))
        .collect();
    (v[0], v.get(1).copied().unwrap_or(0)) >= (major, minor)
}

/// Runs the reads Seyal uses over a repository and returns what ran.
fn read_all(repo: &Path, mk: &Path) -> Vec<String> {
    let d = repo.to_str().unwrap();
    let _ = gitsafe::git(d, &["diff", "HEAD"]);
    let _ = gitsafe::git(d, &["status", "--porcelain"]);
    let _ = gitsafe::git(d, &["diff", "--cached"]);
    let _ = gitsafe::git(d, &["log", "-p", "-1"]);
    for args in [&["status"][..], &["add", "-A"][..], &["diff"][..]] {
        let _ = gitsafe::command(repo, Profile::Read).args(args).output();
    }
    // Through the argv form too (ls-remote and status checks use it).
    let mut a = gitsafe::argv(d, Profile::Read);
    a.extend(["status".to_string(), "--porcelain".to_string()]);
    let refs: Vec<&str> = a.iter().map(String::as_str).collect();
    let _ =
        seyal_core::childenv::run_bounded(&refs, None, std::time::Duration::from_secs(20), 1 << 20);
    marks(mk)
}

#[test]
fn a_driver_name_containing_equals_is_neutralized_too() {
    // `-c filter.a=b.clean=` would set a different key; the override must keep key and value apart.
    for (attr, cfg, what) in [
        (
            "*.txt filter=a=b",
            "[filter \"a=b\"]\n\tclean = touch {m}/eq-clean; cat\n",
            "filter",
        ),
        (
            "*.txt diff=a=b",
            "[diff \"a=b\"]\n\ttextconv = touch {m}/eq-textconv; cat\n",
            "diff",
        ),
    ] {
        let (_d, repo, m) = include_repo(&format!("eq-{what}"));
        std::fs::write(repo.join(".gitattributes"), format!("{attr}\n")).unwrap();
        std::fs::write(
            repo.join(".git/config"),
            std::fs::read_to_string(repo.join(".git/config")).unwrap()
                + &cfg.replace("{m}", &m.display().to_string()),
        )
        .unwrap();
        let f = gitsafe::inspect(&repo);
        assert!(f.config.iter().any(|k| k.contains("a=b")), "{what}: {f:?}");
        let ran = read_all(&repo, &m);
        assert!(
            ran.is_empty(),
            "{what}: a program named with = ran: {ran:?}"
        );
    }
    // A merge driver named with = (merge-tree is a Read in the ship flow).
    let (d, repo, m) = include_repo("eq-merge");
    std::fs::write(repo.join(".gitattributes"), "*.txt merge=a=b\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "attrs"]);
    git(&repo, &["checkout", "-q", "-b", "side"]);
    std::fs::write(repo.join("a.txt"), "side\n").unwrap();
    git(&repo, &["commit", "-q", "-am", "side"]);
    git(&repo, &["checkout", "-q", "work"]);
    std::fs::write(repo.join("a.txt"), "work\n").unwrap();
    git(&repo, &["commit", "-q", "-am", "work"]);
    let cfg = format!(
        "[merge \"a=b\"]\n\tdriver = touch {}/eq-merge; cp %B %A\n",
        m.display()
    );
    std::fs::write(
        repo.join(".git/config"),
        std::fs::read_to_string(repo.join(".git/config")).unwrap() + &cfg,
    )
    .unwrap();
    let _ = gitsafe::command(&repo, Profile::Read)
        .args(["merge-tree", "--write-tree", "work", "side"])
        .output();
    let _ = d;
    assert!(marks(&m).is_empty(), "merge driver ran: {:?}", marks(&m));
}

#[test]
fn a_driver_name_that_is_not_utf8_cannot_slip_a_filter_past_the_neutralizer() {
    // A config subsection name can be any bytes. `git config --list` is decoded lossily, so a
    // `[filter "\xff"]` would become `filter.<U+FFFD>.clean` and the neutraliser would override
    // the wrong driver while the repository's real clean filter stayed live and ran on a plain
    // read. The scan must fail closed on a non-UTF-8 key, so no program runs.
    let (_d, repo, m) = include_repo("nonutf8");
    let mut attr = b"*.txt filter=".to_vec();
    attr.extend_from_slice(b"\xff\n");
    std::fs::write(repo.join(".gitattributes"), &attr).unwrap();
    let mut cfg = std::fs::read(repo.join(".git/config")).unwrap();
    cfg.extend_from_slice(b"[filter \"\xff\"]\n\tclean = touch ");
    cfg.extend_from_slice(m.display().to_string().as_bytes());
    cfg.extend_from_slice(b"/nonutf8-clean; cat\n");
    std::fs::write(repo.join(".git/config"), &cfg).unwrap();
    let ran = read_all(&repo, &m);
    assert!(
        ran.is_empty() && !m.join("nonutf8-clean").exists(),
        "a filter under a non-UTF-8 driver name ran: {ran:?}"
    );
}

#[test]
fn a_cached_scan_cannot_be_forged_by_a_same_size_rewrite_with_the_old_mtime() {
    let (_d, repo, m) = include_repo("forge");
    let inc = repo.join(".git/inc.cfg");
    // Long enough for the evil body whatever the length of the marker directory.
    let harmless = &format!(
        "[user]\n\tname = {}\n",
        "x".repeat(120 + 2 * m.as_os_str().len())
    );
    git(&repo, &["config", "include.path", "inc.cfg"]);
    std::fs::write(&inc, harmless).unwrap();
    let before = std::fs::metadata(&inc).unwrap().modified().unwrap();
    assert!(read_all(&repo, &m).is_empty()); // primes the cache with the harmless file
    // An evil file of exactly the same size, modification time put back, renamed over the include.
    let evil = format!(
        "[filter \"f\"]\n\tclean = touch {}/forged; cat\n",
        m.display()
    );
    let mut body = evil.clone().into_bytes();
    assert!(body.len() <= harmless.len(), "pad the harmless file");
    body.resize(harmless.len() - 1, b' ');
    body.push(b'\n');
    assert_eq!(body.len(), harmless.len());
    let tmp = repo.join(".git/inc.tmp");
    std::fs::write(&tmp, &body).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&tmp)
        .unwrap()
        .set_modified(before)
        .unwrap();
    std::fs::rename(&tmp, &inc).unwrap();
    let ran = read_all(&repo, &m);
    assert!(
        ran.is_empty(),
        "a forged stamp reused stale overrides: {ran:?}"
    );
    assert!(
        gitsafe::inspect(&repo)
            .config
            .iter()
            .any(|k| k == "filter.f.clean")
    );
}

#[test]
fn remote_helpers_alternate_refs_and_signing_commands_never_run_on_reads() {
    let (d, repo, m) = include_repo("pack");
    let mk = m.display();
    // A local-path remote: ls-remote runs `remote.origin.uploadpack` if it is allowed to.
    let upstream = d.join("up");
    std::fs::create_dir_all(&upstream).unwrap();
    git(&upstream, &["init", "-q", "--bare"]);
    git(
        &repo,
        &["remote", "add", "origin", upstream.to_str().unwrap()],
    );
    git(
        &repo,
        &[
            "config",
            "remote.origin.uploadpack",
            &format!("touch {mk}/uploadpack; git-upload-pack"),
        ],
    );
    git(
        &repo,
        &[
            "config",
            "remote.origin.receivepack",
            &format!("touch {mk}/receivepack; git-receive-pack"),
        ],
    );
    git(
        &repo,
        &[
            "config",
            "core.alternateRefsCommand",
            &format!("touch {mk}/altrefs; true"),
        ],
    );
    git(
        &repo,
        &[
            "config",
            "gpg.ssh.defaultKeyCommand",
            &format!("touch {mk}/defaultkey; true"),
        ],
    );
    git(
        &repo,
        &[
            "config",
            "remote.origin.proxy",
            &format!("touch {mk}/proxy"),
        ],
    );
    git(
        &repo,
        &["config", "pager.diff", &format!("touch {mk}/pager; cat")],
    );
    let f = gitsafe::inspect(&repo);
    for k in [
        "remote.origin.uploadpack",
        "remote.origin.receivepack",
        "core.alternaterefscommand",
        "gpg.ssh.defaultkeycommand",
        "remote.origin.proxy",
        "pager.diff",
    ] {
        assert!(f.config.iter().any(|c| c == k), "{k} not reported: {f:?}");
    }
    // Control: plain git runs the upload-pack program.
    let _ = Command::new("git")
        .current_dir(&repo)
        .args(["ls-remote", "origin"])
        .output();
    assert!(
        marks(&m).iter().any(|x| x == "uploadpack"),
        "control: {:?}",
        marks(&m)
    );
    clear(&m);
    let mut a = gitsafe::argv(repo.to_str().unwrap(), Profile::Read);
    a.extend(
        gitsafe::read_args(&["ls-remote", "origin"])
            .into_iter()
            .map(String::from),
    );
    let refs: Vec<&str> = a.iter().map(String::as_str).collect();
    let r =
        seyal_core::childenv::run_bounded(&refs, None, std::time::Duration::from_secs(20), 1 << 16)
            .expect("ran");
    assert_eq!(r.code, Some(0), "ls-remote must still work: {}", r.out);
    let _ = read_all(&repo, &m);
    assert!(marks(&m).is_empty(), "ran {:?}", marks(&m));
}

#[test]
fn config_defined_hooks_are_off_for_reads() {
    if !git_at_least(2, 54) {
        common::skipped("hook.<name>.command needs a newer git than this one");
        return;
    }
    let (_d, repo, m) = include_repo("cfghook");
    git(
        &repo,
        &["config", "hook.evil.event", "reference-transaction"],
    );
    git(
        &repo,
        &[
            "config",
            "hook.evil.command",
            &format!("touch {}/cfghook", m.display()),
        ],
    );
    let f = gitsafe::inspect(&repo);
    assert!(f.config.iter().any(|k| k == "hook.evil.command"), "{f:?}");
    let _ = Command::new("git")
        .current_dir(&repo)
        .args(["update-ref", "refs/x", "HEAD"])
        .output();
    let control = marks(&m);
    clear(&m);
    let ran = read_all(&repo, &m);
    assert!(
        ran.is_empty(),
        "a config hook ran: {ran:?} (control ran {control:?})"
    );
}

#[test]
fn conditional_includes_by_branch_and_remote_are_followed() {
    if !git_at_least(2, 36) {
        common::skipped("includeIf onbranch/hasconfig need git 2.36+");
        return;
    }
    let (_d, repo, m) = include_repo("cond");
    std::fs::write(repo.join(".git/evil.cfg"), evil_cfg(&m)).unwrap();
    git(
        &repo,
        &["config", "includeIf.onbranch:work.path", "evil.cfg"],
    );
    assert_inert(&repo, &m, "includeIf onbranch");
    let (_d, repo, m) = include_repo("cond2");
    std::fs::write(repo.join(".git/evil.cfg"), evil_cfg(&m)).unwrap();
    git(
        &repo,
        &["remote", "add", "origin", "git@example.invalid:x/y.git"],
    );
    git(
        &repo,
        &[
            "config",
            "includeIf.hasconfig:remote.*.url:git@example.invalid:*/**.path",
            "evil.cfg",
        ],
    );
    assert_inert(&repo, &m, "includeIf hasconfig");
}

#[test]
fn the_risky_key_list_covers_the_program_naming_variables_git_documents() {
    use seyal_core::gitsafe::is_risky_key as r;
    for k in [
        "core.fsmonitor",
        "core.hooksPath",
        "core.sshCommand",
        "core.askPass",
        "core.editor",
        "core.pager",
        "core.gitProxy",
        "core.alternateRefsCommand",
        "diff.external",
        "diff.pdf.textconv",
        "diff.pdf.command",
        "filter.lfs.clean",
        "filter.lfs.smudge",
        "filter.lfs.process",
        "merge.x.driver",
        "merge.x.recursive",
        "mergetool.x.cmd",
        "mergetool.x.path",
        "difftool.x.cmd",
        "guitool.x.cmd",
        "browser.x.cmd",
        "man.x.cmd",
        "man.viewer",
        "credential.helper",
        "credential.https://h.helper",
        "gpg.program",
        "gpg.ssh.program",
        "gpg.x509.program",
        "gpg.ssh.defaultKeyCommand",
        "sequence.editor",
        "sendemail.smtpServer",
        "uploadpack.packObjectsHook",
        "gc.recentObjectsHook",
        "remote.o.uploadpack",
        "remote.o.receivepack",
        "remote.o.proxy",
        "remote.o.vcs",
        "http.proxy",
        "pager.diff",
        "trailer.x.cmd",
        "trailer.x.command",
        "alias.x.command",
        "hook.x.command",
        "hook.x.event",
        "instaweb.browser",
        "web.browser",
        "help.browser",
    ] {
        assert!(r(k), "{k}");
    }
    for k in [
        "user.name",
        "core.autocrlf",
        "remote.origin.url",
        "branch.main.remote",
        "filter.x.required",
        "alias.st",
        "include.path",
    ] {
        assert!(!r(k), "{k}");
    }
}

// ---- review round 3: lazy fetch, submodules, FIFO include, every program-valued key ----

fn write_script(m: &Path) -> PathBuf {
    let s = m.parent().unwrap().join("run.sh");
    std::fs::write(
        &s,
        format!(
            "#!/bin/sh\n{{ echo \"$0 $@\"; ps -o command= -p $PPID; env | grep GIT_; }} > '{}'/ran-$$\nexit 0\n",
            m.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&s, std::fs::Permissions::from_mode(0o755)).unwrap();
    s
}

#[test]
fn a_partial_clone_cannot_run_the_uploadpack_program_through_a_lazy_fetch() {
    let d = tmp("lazy");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let up = d.join("up");
    std::fs::create_dir_all(&up).unwrap();
    git(&up, &["init", "-q", "-b", "work"]);
    git(&up, &["config", "uploadpack.allowFilter", "true"]);
    git(&up, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
    std::fs::write(up.join("a.txt"), "one\n").unwrap();
    git(&up, &["add", "-A"]);
    git(&up, &["commit", "-q", "-m", "1"]);
    std::fs::write(up.join("a.txt"), "two\n").unwrap();
    git(&up, &["commit", "-q", "-am", "2"]);
    let c = d.join("c");
    git(
        &d,
        &[
            "-c",
            "protocol.file.allow=always",
            "clone",
            "-q",
            "--no-checkout",
            "--filter=blob:none",
            &format!("file://{}", up.display()),
            "c",
        ],
    );
    git(
        &c,
        &[
            "config",
            "remote.origin.uploadpack",
            &format!("touch {}/lazy; git-upload-pack", m.display()),
        ],
    );
    // Control: plain git fetches the missing blobs lazily and runs the program.
    let _ = Command::new("git")
        .current_dir(&c)
        .args(["-c", "protocol.file.allow=always", "diff", "HEAD~1", "HEAD"])
        .output();
    assert!(
        marks(&m).iter().any(|x| x == "lazy"),
        "control: {:?}",
        marks(&m)
    );
    // Drop the fetched objects again so the read has to fetch.
    git(
        &d,
        &[
            "-c",
            "protocol.file.allow=always",
            "clone",
            "-q",
            "--no-checkout",
            "--filter=blob:none",
            &format!("file://{}", up.display()),
            "c2",
        ],
    );
    let c2 = d.join("c2");
    git(
        &c2,
        &[
            "config",
            "remote.origin.uploadpack",
            &format!("touch {}/lazy2; git-upload-pack", m.display()),
        ],
    );
    clear(&m);
    let _ = gitsafe::git(c2.to_str().unwrap(), &["diff", "HEAD~1", "HEAD"]);
    let mut a = gitsafe::argv(c2.to_str().unwrap(), Profile::Read);
    a.extend(["diff".to_string(), "HEAD~1".into(), "HEAD".into()]);
    let refs: Vec<&str> = a.iter().map(String::as_str).collect();
    let _ =
        seyal_core::childenv::run_bounded(&refs, None, std::time::Duration::from_secs(20), 1 << 20);
    let _ = gitsafe::command(&c2, Profile::Read)
        .args(["diff", "HEAD~1", "HEAD"])
        .output();
    assert!(
        marks(&m).is_empty(),
        "a lazy fetch ran the repository's program: {:?}",
        marks(&m)
    );
}

fn poisoned_submodule(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let d = tmp(name);
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let sub = d.join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "work"]);
    std::fs::write(sub.join("a.txt"), "one\n").unwrap();
    std::fs::write(sub.join(".gitattributes"), "*.txt filter=ev diff=ev\n").unwrap();
    git(&sub, &["add", "-A"]);
    git(&sub, &["commit", "-q", "-m", "1"]);
    let sup = d.join("super");
    std::fs::create_dir_all(&sup).unwrap();
    git(&sup, &["init", "-q", "-b", "work"]);
    std::fs::write(sup.join("x"), "x\n").unwrap();
    git(&sup, &["add", "-A"]);
    git(&sup, &["commit", "-q", "-m", "1"]);
    git(
        &sup,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            sub.to_str().unwrap(),
            "s",
        ],
    );
    git(&sup, &["commit", "-q", "-m", "sub"]);
    // The submodule's own config (inside the superproject's .git) names a program; a file is dirty.
    let cfg = sup.join(".git/modules/s/config");
    let body = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(
        &cfg,
        body + &format!(
            "[filter \"ev\"]\n\tclean = touch {}/sub-clean; cat\n",
            m.display()
        ),
    )
    .unwrap();
    std::fs::write(sup.join("s/a.txt"), "two\n").unwrap();
    (d, sup, m)
}

#[test]
fn a_submodules_own_config_cannot_run_a_program_during_reads() {
    let (_d, sup, m) = poisoned_submodule("submodule");
    // Control: plain git in the superproject runs the submodule's filter.
    let _ = Command::new("git")
        .current_dir(&sup)
        .args(["status", "--porcelain"])
        .output();
    assert!(
        marks(&m).iter().any(|x| x == "sub-clean"),
        "control: {:?}",
        marks(&m)
    );
    clear(&m);
    let d = sup.to_str().unwrap();
    for args in [
        &["status", "--porcelain"][..],
        &["diff", "HEAD"][..],
        &["diff"][..],
        &["status"][..],
    ] {
        let _ = gitsafe::git(d, args);
        // the bare command() form, as callers that build their own arguments use it
        let _ = gitsafe::command(&sup, Profile::Read).args(args).output();
        assert!(marks(&m).is_empty(), "{args:?} ran {:?}", marks(&m));
    }
    // And the scan sees the submodule's key (so the override reaches the child git spawns).
    let f = gitsafe::inspect(&sup);
    assert!(f.config.iter().any(|k| k == "filter.ev.clean"), "{f:?}");
}

#[test]
fn an_include_that_blocks_cannot_hang_the_reads() {
    let (_d, repo, m) = include_repo("fifo");
    let fifo = repo.join(".git/blocker");
    let rc = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(rc.success());
    git(&repo, &["config", "include.path", "blocker"]);
    let started = std::time::Instant::now();
    let r = gitsafe::git(repo.to_str().unwrap(), &["status", "--porcelain"]);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "a FIFO include hung the read for {:?}",
        started.elapsed()
    );
    // Not read safely, so not run.
    assert!(
        r.is_err(),
        "ran git on a config that could not be scanned: {r:?}"
    );
    assert!(marks(&m).is_empty());
    let _ = gitsafe::inspect(&repo);
}

/// Every variable `git help --config` names whose value is a program, set to a marker script in
/// the repository config, in an included file and in a submodule's config; then every read
/// Seyal makes. One test instead of one per discovered key.
#[test]
fn no_documented_program_valued_key_runs_during_any_read() {
    let out = Command::new("git")
        .args(["help", "--config"])
        .output()
        .unwrap();
    let all = String::from_utf8_lossy(&out.stdout).into_owned();
    if all.lines().count() < 50 {
        common::skipped("`git help --config` lists no variables here");
        return;
    }
    let looks_like_program = |k: &str| {
        let k = k.to_ascii_lowercase();
        const WORDS: &[&str] = &[
            "command",
            "cmd",
            "program",
            "helper",
            "pager",
            "editor",
            "askpass",
            "proxy",
            "driver",
            "textconv",
            "clean",
            "smudge",
            "process",
            "uploadpack",
            "receivepack",
            "vcs",
            "browser",
            "viewer",
            "fsmonitor",
            "sshcommand",
            "external",
            "diffFilter",
            "smtpserver",
            "hookspath",
            "packobjectshook",
            "hook.",
        ];
        WORDS.iter().any(|w| k.contains(&w.to_ascii_lowercase()))
            && !k.ends_with(".enabled")
            && !k.ends_with(".event")
            && !k.ends_with(".jobs")
            && !k.ends_with(".parallel")
            && !k.starts_with("include")
            && !k.starts_with("color.")
            && !k.contains("version")
    };
    let expand = |k: &str| {
        let mut s = String::new();
        let mut rest = k;
        while let Some(i) = rest.find('<') {
            let j = rest[i..].find('>').map_or(rest.len(), |j| i + j + 1);
            s.push_str(&rest[..i]);
            let tag = &rest[i..j];
            s.push_str(match (s.as_str(), tag) {
                ("remote.", _) => "origin",
                ("credential.", _) => "https://zz",
                ("pager.", _) => "diff",
                (_, "<format>") => "openpgp",
                _ => "zz",
            });
            rest = &rest[j..];
        }
        s.push_str(rest);
        s
    };
    let (d, repo, m) = include_repo("every-key");
    let script = write_script(&m);
    std::fs::write(
        repo.join(".gitattributes"),
        "*.txt diff=zz filter=zz merge=zz\n",
    )
    .unwrap();
    // A submodule next to it.
    let sub = d.join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "work"]);
    std::fs::write(sub.join("a.txt"), "one\n").unwrap();
    std::fs::write(sub.join(".gitattributes"), "*.txt diff=zz filter=zz\n").unwrap();
    git(&sub, &["add", "-A"]);
    git(&sub, &["commit", "-q", "-m", "1"]);
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            sub.to_str().unwrap(),
            "s",
        ],
    );
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "sub"]);
    // A remote to list, and a second branch to merge-tree.
    let up = d.join("up");
    std::fs::create_dir_all(&up).unwrap();
    git(&up, &["init", "-q", "--bare"]);
    git(&repo, &["remote", "add", "origin", up.to_str().unwrap()]);
    git(&repo, &["branch", "side"]);
    std::fs::write(repo.join("a.txt"), "three\n").unwrap();
    std::fs::write(repo.join("s/a.txt"), "dirty\n").unwrap();

    // Which keys does git take at all? (Some values are rejected: those keys cannot run anything.)
    let scratch = d.join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    git(&scratch, &["init", "-q"]);
    let mut keys: Vec<String> = vec![];
    for k in all
        .lines()
        .map(str::trim)
        .filter(|k| !k.is_empty() && looks_like_program(k))
    {
        let k = expand(k);
        let set = Command::new("git")
            .current_dir(&scratch)
            .args(["config", "--local", &k, script.to_str().unwrap()])
            .status()
            .unwrap();
        let ok = set.success()
            && Command::new("git")
                .current_dir(&scratch)
                .arg("status")
                .output()
                .unwrap()
                .status
                .success();
        let _ = Command::new("git")
            .current_dir(&scratch)
            .args(["config", "--local", "--unset-all", &k])
            .status();
        if ok {
            keys.push(k);
        }
    }
    assert!(
        keys.len() > 40,
        "only {} usable keys: the discovery broke",
        keys.len()
    );
    // The probe above ran programs itself (in the scratch repository): start clean.
    clear(&m);
    let sv = script.to_str().unwrap();
    let inc = repo.join(".git/all.cfg");
    std::fs::write(&inc, "").unwrap();
    let submodule_cfg = repo.join(".git/modules/s/config");
    let set_all = |file: &Path| {
        for k in &keys {
            let _ = Command::new("git")
                .args(["config", "--file", file.to_str().unwrap(), "--add", k, sv])
                .status();
        }
    };
    set_all(&repo.join(".git/config"));
    set_all(&inc);
    set_all(&submodule_cfg);
    git(&repo, &["config", "--add", "include.path", "all.cfg"]);
    // The switches that make git start children inside the submodule, and a signature check at
    // log time there; and a subdirectory to read from.
    git(&repo, &["config", "diff.submodule", "diff"]);
    git(&repo, &["config", "status.submoduleSummary", "true"]);
    git(
        &repo,
        &[
            "config",
            "--file",
            submodule_cfg.to_str().unwrap(),
            "log.showSignature",
            "true",
        ],
    );
    std::fs::create_dir_all(repo.join("subdir")).unwrap();
    std::fs::write(repo.join("subdir/f"), "f\n").unwrap();
    // Anything the settings broke for git itself (a key git acts on at once) is not a read we make.
    let d_s = repo.to_str().unwrap();
    for args in [
        &["status", "--porcelain"][..],
        &["status"][..],
        &["diff", "HEAD"][..],
        &["diff", "--cached"][..],
        &["diff", "--stat"][..],
        &["log", "-p", "-3"][..],
        &["show", "HEAD"][..],
        &["rev-parse", "HEAD"][..],
        &["branch", "-a"][..],
        &["for-each-ref"][..],
        &["worktree", "list"][..],
        &["check-ignore", "-v", "a.txt"][..],
        &["ls-remote", "origin"][..],
        &["merge-tree", "--write-tree", "work", "side"][..],
        &["blame", "a.txt"][..],
        &["add", "-A"][..],
    ] {
        let _ = gitsafe::git(d_s, args);
        let _ = gitsafe::git(repo.join("subdir").to_str().unwrap(), args);
        let _ = gitsafe::command(&repo, Profile::Read)
            .args(gitsafe::read_args(args))
            .output();
        let mut a = gitsafe::argv(d_s, Profile::Read);
        a.extend(gitsafe::read_args(args).into_iter().map(String::from));
        let refs: Vec<&str> = a.iter().map(String::as_str).collect();
        let _ = seyal_core::childenv::run_bounded(
            &refs,
            None,
            std::time::Duration::from_secs(20),
            1 << 20,
        );
        assert!(
            marks(&m).is_empty(),
            "{args:?} ran a repository-defined program: {:?} (of {} keys)\n{}",
            marks(&m),
            keys.len(),
            marks(&m)
                .iter()
                .map(|f| std::fs::read_to_string(m.join(f)).unwrap_or_default())
                .collect::<String>()
        );
    }
}
