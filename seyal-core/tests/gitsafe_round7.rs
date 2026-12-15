//! Review round 7 (SEC-F19-01): the paths a read, a worktree add/remove, a push and a hook scan
//! still had to get wrong, each as a fast test: another worktree's own config, a symlinked hook,
//! push recursing into a submodule, `~user` includes, a submodule's `config.worktree`, the
//! environment of the argv form, a local destination's hooks, includes seen from a subdirectory.
mod common;
use seyal_core::gitsafe::{self, Profile};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("syzz-{}-{name}", std::process::id()));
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
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn marks(m: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(m)
        .unwrap()
        .flatten()
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .collect();
    v.sort();
    v
}
fn script(d: &Path, m: &Path) -> PathBuf {
    let s = d.join("run.sh");
    std::fs::write(
        &s,
        format!(
            "#!/bin/sh\necho \"$0 $@\" > '{}'/ran-$$\nexit 0\n",
            m.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&s, std::fs::Permissions::from_mode(0o755)).unwrap();
    s
}

fn repo_with_filter(name: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let d = tmp(name);
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let r = d.join("r");
    std::fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q", "-b", "main"]);
    std::fs::write(r.join("a.txt"), "hi\n").unwrap();
    std::fs::write(r.join(".gitattributes"), "* filter=x\n").unwrap();
    git(&r, &["add", "-A"]);
    git(&r, &["commit", "-q", "-m", "1"]);
    (d, r, m, s)
}

fn clear(m: &Path) {
    for e in std::fs::read_dir(m).unwrap().flatten() {
        let _ = std::fs::remove_file(e.path());
    }
}

#[test]
fn another_worktrees_own_config_is_scanned_before_worktree_remove() {
    let (d, r, m, s) = repo_with_filter("wt-config");
    git(&r, &["config", "extensions.worktreeConfig", "true"]);
    let wt = d.join("w1");
    git(
        &r,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "seyal/w1",
            wt.to_str().unwrap(),
            "HEAD",
        ],
    );
    git(
        &wt,
        &[
            "config",
            "--worktree",
            "filter.x.clean",
            s.to_str().unwrap(),
        ],
    );
    std::fs::write(wt.join("a.txt"), "changed\n").unwrap();
    // The scan sees it (the key is in another worktree's `config.worktree`).
    let f = gitsafe::inspect(&r);
    assert!(f.config.iter().any(|k| k == "filter.x.clean"), "{f:?}");
    clear(&m);
    let _ = gitsafe::git(
        r.to_str().unwrap(),
        &["worktree", "remove", wt.to_str().unwrap()],
    );
    assert!(marks(&m).is_empty(), "worktree remove ran {:?}", marks(&m));
}

#[test]
fn a_symlinked_hook_counts_as_code() {
    let d = tmp("hook-link");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let r = d.join("r");
    std::fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q", "--template=", "-b", "main"]);
    std::fs::create_dir_all(r.join(".git/hooks")).unwrap();
    std::os::unix::fs::symlink(&s, r.join(".git/hooks/pre-commit")).unwrap();
    let f = gitsafe::inspect(&r);
    assert!(
        f.runs_code() && f.hooks.iter().any(|h| h == "pre-commit"),
        "{f:?}"
    );
}

#[test]
fn a_user_form_include_refuses_the_read_instead_of_being_skipped() {
    let (_d, r, m, _s) = repo_with_filter("tilde");
    git(
        &r,
        &[
            "config",
            "includeIf.onbranch:seyal/**.path",
            "~nobody/../../x/evil.inc",
        ],
    );
    let res = gitsafe::git(r.to_str().unwrap(), &["status", "--porcelain"]);
    assert!(
        res.is_err(),
        "a ~user include cannot be resolved: the read must be refused"
    );
    assert!(marks(&m).is_empty());
    assert!(
        gitsafe::inspect(&r)
            .config
            .iter()
            .any(|k| k == "config.unreadable")
    );
}

#[test]
fn a_submodules_config_worktree_is_scanned() {
    let d = tmp("sub-cw");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let sub = d.join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "main"]);
    std::fs::write(sub.join("a.txt"), "one\n").unwrap();
    git(&sub, &["add", "-A"]);
    git(&sub, &["commit", "-q", "-m", "1"]);
    let sup = d.join("sup");
    std::fs::create_dir_all(&sup).unwrap();
    git(&sup, &["init", "-q", "-b", "main"]);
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
    let sw = sup.join("s");
    git(&sw, &["config", "core.repositoryformatversion", "1"]);
    git(&sw, &["config", "extensions.worktreeConfig", "true"]);
    git(
        &sw,
        &[
            "config",
            "--worktree",
            "filter.x.smudge",
            s.to_str().unwrap(),
        ],
    );
    let f = gitsafe::inspect(&sup);
    assert!(f.config.iter().any(|k| k == "filter.x.smudge"), "{f:?}");
    // The same for an embedded submodule (its own `.git` directory), which no `modules/` walk finds.
    git(&sup, &["clone", "-q", sub.to_str().unwrap(), "e"]);
    git(&sup, &["add", "e"]);
    git(
        &sup.join("e"),
        &["config", "core.repositoryformatversion", "1"],
    );
    git(
        &sup.join("e"),
        &["config", "extensions.worktreeConfig", "true"],
    );
    git(
        &sup.join("e"),
        &[
            "config",
            "--worktree",
            "filter.e.smudge",
            s.to_str().unwrap(),
        ],
    );
    let f = gitsafe::inspect(&sup);
    assert!(
        f.config.iter().any(|k| k == "filter.e.smudge"),
        "embedded: {f:?}"
    );
    // Recursion into submodules is off on the command line, whatever the repository says.
    git(&sup, &["config", "submodule.recurse", "true"]);
    let args: Vec<String> = gitsafe::command(&sup, Profile::Read)
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(
        args.iter().any(|a| a == "submodule.recurse=false"),
        "{args:?}"
    );
}

#[test]
fn a_push_does_not_recurse_into_submodules_or_their_hooks() {
    let d = tmp("push-recurse");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let (subbare, supbare) = (d.join("sub.git"), d.join("sup.git"));
    git(
        &d,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            subbare.to_str().unwrap(),
        ],
    );
    git(
        &d,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            supbare.to_str().unwrap(),
        ],
    );
    let sub = d.join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "main"]);
    std::fs::write(sub.join("a"), "1\n").unwrap();
    git(&sub, &["add", "-A"]);
    git(&sub, &["commit", "-q", "-m", "1"]);
    git(
        &sub,
        &["remote", "add", "origin", subbare.to_str().unwrap()],
    );
    git(&sub, &["push", "-q", "origin", "main"]);
    let sup = d.join("sup");
    std::fs::create_dir_all(&sup).unwrap();
    git(&sup, &["init", "-q", "-b", "main"]);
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
            subbare.to_str().unwrap(),
            "s",
        ],
    );
    git(&sup, &["commit", "-q", "-m", "sub"]);
    git(
        &sup,
        &["remote", "add", "origin", supbare.to_str().unwrap()],
    );
    git(&sup, &["config", "push.recurseSubmodules", "on-demand"]);
    // A new commit in the submodule, the gitlink bumped, a hook in the submodule's git dir.
    std::fs::write(sup.join("s/b"), "2\n").unwrap();
    git(&sup.join("s"), &["add", "-A"]);
    git(&sup.join("s"), &["commit", "-q", "-m", "2"]);
    git(&sup, &["add", "-A"]);
    git(&sup, &["commit", "-q", "-m", "bump"]);
    let hooks = sup.join(".git/modules/s/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::copy(&s, hooks.join("pre-push")).unwrap();
    // Control: plain git recurses and runs the submodule's hook.
    let _ = Command::new("git")
        .current_dir(&sup)
        .args(["push", "origin", "HEAD:main"])
        .output();
    assert!(!marks(&m).is_empty(), "control: plain push ran nothing");
    clear(&m);
    git(&sup, &["commit", "-q", "--allow-empty", "-m", "again"]);
    let out = gitsafe::command(&sup, Profile::Publish)
        .args(["push", "--recurse-submodules=no", "origin", "HEAD:main"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Without the flag the command-line `-c` still wins over the repository's setting.
    // A new submodule commit and a gitlink bump, so that recursion would have something to push.
    std::fs::write(sup.join("s/c"), "3\n").unwrap();
    git(&sup.join("s"), &["add", "-A"]);
    git(&sup.join("s"), &["commit", "-q", "-m", "3"]);
    git(&sup, &["add", "-A"]);
    git(&sup, &["commit", "-q", "-m", "third"]);
    let _ = gitsafe::command(&sup, Profile::Publish)
        .args(["push", "origin", "HEAD:main"])
        .output();
    assert!(
        marks(&m).is_empty(),
        "a push ran the submodule's hook: {:?}",
        marks(&m)
    );
}

#[test]
fn the_argv_form_carries_the_environment_of_the_command() {
    let d = tmp("argv-env");
    git(&d, &["init", "-q", "-b", "main"]);
    let a = gitsafe::argv(d.to_str().unwrap(), Profile::Read);
    assert_eq!(a[0], "env", "{a:?}");
    let pair = |k: &str| a.windows(2).any(|w| w[0] == "-u" && w[1] == k);
    for k in ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_PREFIX"] {
        assert!(pair(k), "{k} is not removed in {a:?}");
    }
    for want in [
        "GIT_OPTIONAL_LOCKS=0",
        "GIT_TERMINAL_PROMPT=0",
        "GIT_NO_LAZY_FETCH=1",
    ] {
        assert!(a.iter().any(|x| x == want), "{want} missing in {a:?}");
    }
}

#[test]
fn a_local_destination_that_defines_hooks_is_refused() {
    let d = tmp("local-remote");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let clean = d.join("clean.git");
    let hooked = d.join("hooked.git");
    git(
        &d,
        &[
            "init",
            "-q",
            "--bare",
            "--template=",
            clean.to_str().unwrap(),
        ],
    );
    git(
        &d,
        &[
            "init",
            "-q",
            "--bare",
            "--template=",
            hooked.to_str().unwrap(),
        ],
    );
    std::fs::create_dir_all(hooked.join("hooks")).unwrap();
    std::fs::copy(&s, hooked.join("hooks/pre-receive")).unwrap();
    let r = d.join("r");
    std::fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q", "-b", "main"]);
    git(&r, &["remote", "add", "clean", clean.to_str().unwrap()]);
    git(&r, &["remote", "add", "hooked", hooked.to_str().unwrap()]);
    git(
        &r,
        &["remote", "add", "web", "https://example.invalid/x.git"],
    );
    assert!(gitsafe::local_remote_runs_code(&r, "clean").is_none());
    assert!(gitsafe::local_remote_runs_code(&r, "web").is_none());
    let h = gitsafe::local_remote_runs_code(&r, "hooked").expect("hooks found");
    assert!(h.iter().any(|x| x == "pre-receive"), "{h:?}");
}

#[test]
fn includes_are_found_from_a_subdirectory_and_behind_a_false_condition() {
    let (_d, r, m, s) = repo_with_filter("sub-include");
    std::fs::create_dir_all(r.join("sub")).unwrap();
    std::fs::write(
        r.join(".git/inc.cfg"),
        format!("[filter \"x\"]\n\tclean = {}\n", s.display()),
    )
    .unwrap();
    // Relative to the config file; read from a subdirectory.
    git(&r, &["config", "include.path", "inc.cfg"]);
    let f = gitsafe::inspect(&r.join("sub"));
    assert!(
        f.config.iter().any(|k| k == "filter.x.clean"),
        "subdir: {f:?}"
    );
    // Behind a condition that is false here (a child git may see it hold).
    git(&r, &["config", "--unset", "include.path"]);
    git(
        &r,
        &["config", "includeIf.onbranch:seyal/**.path", "inc.cfg"],
    );
    let f = gitsafe::inspect(&r);
    assert!(
        f.config.iter().any(|k| k == "filter.x.clean"),
        "false condition: {f:?}"
    );
    // And the neutralizer for a config-defined hook switches it off by name.
    std::fs::write(
        r.join(".git/inc.cfg"),
        format!(
            "[hook \"h\"]\n\tevent = reference-transaction\n\tcommand = {}\n",
            s.display()
        ),
    )
    .unwrap();
    let c = gitsafe::command(&r, Profile::Read);
    let pairs: Vec<(String, String)> = {
        let envs: std::collections::HashMap<String, String> = c
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().into_owned(),
                    v?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        (0..envs.len())
            .filter_map(|i| {
                Some((
                    envs.get(&format!("GIT_CONFIG_KEY_{i}"))?.clone(),
                    envs.get(&format!("GIT_CONFIG_VALUE_{i}"))?.clone(),
                ))
            })
            .collect()
    };
    assert!(
        pairs
            .iter()
            .any(|(k, v)| k == "hook.h.enabled" && v == "false"),
        "{pairs:?}"
    );
    let _ = m;
}

#[test]
fn a_relative_include_behind_a_false_condition_is_found_from_a_subdirectory() {
    // Only the work tree top resolves `.git/config` here: from `sub/` it names `sub/.git/config`.
    let (_d, r, _m, s) = repo_with_filter("sub-cond");
    std::fs::create_dir_all(r.join("sub")).unwrap();
    std::fs::write(
        r.join(".git/inc.cfg"),
        format!("[filter \"x\"]\n\tclean = {}\n", s.display()),
    )
    .unwrap();
    git(
        &r,
        &["config", "includeIf.onbranch:seyal/**.path", "inc.cfg"],
    );
    let f = gitsafe::inspect(&r.join("sub"));
    assert!(f.config.iter().any(|k| k == "filter.x.clean"), "{f:?}");
}

#[test]
fn a_symlinked_worktree_admin_dir_and_a_foreign_commondir_are_not_skipped() {
    let (d, r, m, s) = repo_with_filter("wt-admin");
    git(&r, &["config", "extensions.worktreeConfig", "true"]);
    let wt = d.join("w1");
    git(
        &r,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "seyal/w1",
            wt.to_str().unwrap(),
            "HEAD",
        ],
    );
    // (a) the admin directory is reached through a link: its config.worktree still counts.
    let admin = r.join(".git/worktrees/w1");
    // Kept below `.git` so its relative `commondir` (`../..`) still resolves to the repository.
    std::fs::create_dir_all(r.join(".git/real")).unwrap();
    let moved = r.join(".git/real/w1");
    std::fs::rename(&admin, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &admin).unwrap();
    std::fs::write(
        moved.join("config.worktree"),
        format!("[filter \"x\"]\n\tclean = {}\n", s.display()),
    )
    .unwrap();
    let f = gitsafe::inspect(&r);
    assert!(
        f.config.iter().any(|k| k == "filter.x.clean"),
        "symlinked admin dir: {f:?}"
    );
    // (b) commondir names another repository's config: the read is refused, not scanned wrongly.
    std::fs::remove_file(&admin).unwrap();
    std::fs::rename(&moved, &admin).unwrap();
    std::fs::write(admin.join("config.worktree"), "").unwrap();
    let evil = d.join("evil");
    std::fs::create_dir_all(&evil).unwrap();
    std::fs::write(admin.join("commondir"), format!("{}\n", evil.display())).unwrap();
    let res = gitsafe::git(r.to_str().unwrap(), &["status", "--porcelain"]);
    assert!(
        res.is_err(),
        "a foreign commondir must refuse the read: {res:?}"
    );
    assert!(
        gitsafe::inspect(&r)
            .config
            .iter()
            .any(|k| k == "config.unreadable")
    );
    assert!(marks(&m).is_empty());
}

#[test]
fn a_destination_is_classified_from_every_url_and_suffix() {
    let d = tmp("dest-urls");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let mk = |name: &str, hooked: bool| {
        let p = d.join(name);
        git(
            &d,
            &["init", "-q", "--bare", "--template=", p.to_str().unwrap()],
        );
        if hooked {
            std::fs::create_dir_all(p.join("hooks")).unwrap();
            std::fs::copy(&s, p.join("hooks/pre-receive")).unwrap();
        }
        p
    };
    let clean = mk("clean.git", false);
    let hooked = mk("hooked.git", true);
    let r = d.join("r");
    std::fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q", "-b", "main"]);
    let runs = |remote: &str| gitsafe::local_remote_runs_code(&r, remote);
    // A web fetch URL with a hooked local push URL.
    git(&r, &["remote", "add", "a", "https://example.invalid/x.git"]);
    git(
        &r,
        &["config", "remote.a.pushurl", hooked.to_str().unwrap()],
    );
    assert!(runs("a").is_some(), "pushurl");
    // Two urls: a clean local one first, the hooked one second.
    git(&r, &["remote", "add", "b", clean.to_str().unwrap()]);
    git(
        &r,
        &["config", "--add", "remote.b.url", hooked.to_str().unwrap()],
    );
    assert!(runs("b").is_some(), "second url");
    // pushInsteadOf rewriting a web URL to the hooked path.
    git(&r, &["remote", "add", "c", "https://example.invalid/y.git"]);
    git(
        &r,
        &[
            "config",
            &format!("url.{}.pushInsteadOf", hooked.display()),
            "https://example.invalid/y.git",
        ],
    );
    assert!(runs("c").is_some(), "pushInsteadOf");
    // A bare relative path.
    git(&r, &["remote", "add", "d", "../hooked.git"]);
    assert!(runs("d").is_some(), "relative");
    // A path without the `.git` suffix git would add.
    git(
        &r,
        &[
            "remote",
            "add",
            "e",
            hooked.to_str().unwrap().trim_end_matches(".git"),
        ],
    );
    assert!(runs("e").is_some(), "suffix");
    // A local destination that is not there cannot be classified: refused.
    git(&r, &["remote", "add", "f", "/nonexistent/dest.git"]);
    assert!(runs("f").is_some(), "unclassified");
    // Clean and remote ones pass.
    git(&r, &["remote", "add", "g", clean.to_str().unwrap()]);
    git(&r, &["remote", "add", "h", "git@example.invalid:x/y.git"]);
    assert!(runs("g").is_none() && runs("h").is_none());
}

#[test]
fn the_environment_cannot_turn_the_scan_off_or_find_a_planted_git() {
    let d = tmp("env-path");
    git(&d, &["init", "-q", "-b", "main"]);
    let c = gitsafe::command(&d, Profile::Read);
    for k in ["GIT_CONFIG", "GIT_INDEX_FILE", "GIT_DIR"] {
        assert!(
            c.get_envs().any(|(n, v)| n == k && v.is_none()),
            "{k} is not removed"
        );
    }
    assert!(
        std::path::Path::new(c.get_program()).is_absolute() || c.get_program() == "git",
        "git is found by an absolute path when PATH has one: {:?}",
        c.get_program()
    );
    let a = gitsafe::argv(d.to_str().unwrap(), Profile::Read);
    assert!(
        a.windows(2).any(|w| w[0] == "-u" && w[1] == "GIT_CONFIG"),
        "{a:?}"
    );
}

#[test]
fn a_submodules_hooks_path_does_not_replace_the_superprojects() {
    let d = tmp("hookspath");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let sub = d.join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "main"]);
    std::fs::write(sub.join("a"), "1\n").unwrap();
    git(&sub, &["add", "-A"]);
    git(&sub, &["commit", "-q", "-m", "1"]);
    let sup = d.join("sup");
    std::fs::create_dir_all(&sup).unwrap();
    git(&sup, &["init", "-q", "-b", "main"]);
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
    std::fs::copy(&s, sup.join(".git/hooks/pre-commit")).unwrap();
    std::fs::set_permissions(
        sup.join(".git/hooks/pre-commit"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let before = gitsafe::inspect(&sup);
    assert!(before.hooks.iter().any(|h| h == "pre-commit"));
    let empty = d.join("empty-hooks");
    std::fs::create_dir_all(&empty).unwrap();
    git(
        &sup.join("s"),
        &["config", "core.hooksPath", empty.to_str().unwrap()],
    );
    let after = gitsafe::inspect(&sup);
    assert!(
        after.hooks.iter().any(|h| h == "pre-commit"),
        "a submodule's hooksPath hid the superproject's hook: {after:?}"
    );
    // Editing the hook changes the fingerprint (trust lapses).
    std::fs::write(sup.join(".git/hooks/pre-commit"), "#!/bin/sh\nexit 1\n").unwrap();
    assert_ne!(gitsafe::inspect(&sup).fingerprint, after.fingerprint);
}

fn worktree_with_admin(name: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf, PathBuf) {
    let (d, r, m, s) = repo_with_filter(name);
    let wt = d.join("w1");
    git(
        &r,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "seyal/w1",
            wt.to_str().unwrap(),
            "HEAD",
        ],
    );
    std::fs::write(wt.join("a.txt"), "changed\n").unwrap();
    (d, r, m, s, wt)
}

fn evil_admin_config(s: &Path) -> String {
    format!(
        "[core]\n\trepositoryformatversion = 0\n\tbare = false\n[filter \"x\"]\n\tclean = {}\n",
        s.display()
    )
}

#[test]
fn an_admin_dir_without_commondir_or_with_a_padded_one_refuses_the_read() {
    // (a) no commondir: git then takes the admin directory itself as the common one.
    let (_d, r, m, s, wt) = worktree_with_admin("cd-missing");
    let admin = r.join(".git/worktrees/w1");
    std::fs::remove_file(admin.join("commondir")).unwrap();
    std::fs::write(admin.join("config"), evil_admin_config(&s)).unwrap();
    let _ = std::os::unix::fs::symlink(r.join(".git/objects"), admin.join("objects"));
    let _ = std::os::unix::fs::symlink(r.join(".git/refs"), admin.join("refs"));
    clear(&m);
    let res = gitsafe::git(
        r.to_str().unwrap(),
        &["worktree", "remove", wt.to_str().unwrap()],
    );
    assert!(
        res.is_err() && marks(&m).is_empty(),
        "missing commondir: {res:?} {:?}",
        marks(&m)
    );
    assert!(
        gitsafe::inspect(&r)
            .config
            .iter()
            .any(|k| k == "config.unreadable")
    );
    // (b) `../..` followed by a tab: git keeps the tab, so it names `worktrees/..<TAB>`.
    let (_d, r, m, s, wt) = worktree_with_admin("cd-tab");
    let wts = r.join(".git/worktrees");
    let alt = wts.join("..\t");
    std::fs::create_dir_all(&alt).unwrap();
    std::fs::write(alt.join("config"), evil_admin_config(&s)).unwrap();
    std::os::unix::fs::symlink(r.join(".git/objects"), alt.join("objects")).unwrap();
    std::os::unix::fs::symlink(r.join(".git/refs"), alt.join("refs")).unwrap();
    std::fs::write(wts.join("w1/commondir"), "../..\t\n").unwrap();
    clear(&m);
    let res = gitsafe::git(
        r.to_str().unwrap(),
        &["worktree", "remove", wt.to_str().unwrap()],
    );
    assert!(
        res.is_err() && marks(&m).is_empty(),
        "padded commondir: {res:?} {:?}",
        marks(&m)
    );
}

#[test]
fn a_destination_is_what_git_finds_in_its_order_and_only_a_plain_bare_repository() {
    let d = tmp("dest-order");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let hooked = |name: &str| {
        let p = d.join(name);
        git(
            &d,
            &["init", "-q", "--bare", "--template=", p.to_str().unwrap()],
        );
        std::fs::create_dir_all(p.join("hooks")).unwrap();
        std::fs::copy(&s, p.join("hooks/pre-receive")).unwrap();
        p
    };
    let r = d.join("r");
    std::fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q", "-b", "main"]);
    // A: URL X names a plain directory X and a bare repository X.git with a hook.
    hooked("X.git");
    std::fs::create_dir_all(d.join("X")).unwrap();
    git(&r, &["remote", "add", "a", d.join("X").to_str().unwrap()]);
    assert!(
        gitsafe::local_remote_runs_code(&r, "a").is_some(),
        "plain dir shadowing X.git"
    );
    // B: Y is a file `gitdir: <hooked>` beside a clean Y.git.
    let h2 = hooked("H2.git");
    std::fs::write(d.join("Y"), format!("gitdir: {}\n", h2.display())).unwrap();
    git(
        &d,
        &[
            "init",
            "-q",
            "--bare",
            "--template=",
            d.join("Y.git").to_str().unwrap(),
        ],
    );
    git(&r, &["remote", "add", "b", d.join("Y").to_str().unwrap()]);
    assert!(
        gitsafe::local_remote_runs_code(&r, "b").is_some(),
        "gitdir file"
    );
    // C: a non-bare destination, named through its `.git`, that checks the pushed branch out.
    let nb = d.join("D");
    std::fs::create_dir_all(&nb).unwrap();
    git(&nb, &["init", "-q", "-b", "main"]);
    git(
        &nb,
        &["config", "receive.denyCurrentBranch", "updateInstead"],
    );
    git(
        &r,
        &["remote", "add", "c", nb.join(".git").to_str().unwrap()],
    );
    assert!(
        gitsafe::local_remote_runs_code(&r, "c").is_some(),
        "non-bare destination"
    );
    // A clean bare one, by any spelling, is fine; findings are listed once.
    git(
        &d,
        &[
            "init",
            "-q",
            "--bare",
            "--template=",
            d.join("clean.git").to_str().unwrap(),
        ],
    );
    git(
        &r,
        &["remote", "add", "ok", d.join("clean.git").to_str().unwrap()],
    );
    git(
        &r,
        &["remote", "add", "ok2", d.join("clean").to_str().unwrap()],
    );
    assert!(gitsafe::local_remote_runs_code(&r, "ok").is_none());
    assert!(gitsafe::local_remote_runs_code(&r, "ok2").is_none());
    let twice = gitsafe::local_remote_runs_code(&r, "a").unwrap();
    assert_eq!(
        twice.len(),
        twice.iter().collect::<std::collections::HashSet<_>>().len(),
        "{twice:?}"
    );
}
