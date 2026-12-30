//! What the config scan must see (SEC-021): every submodule git would enter, however its `.git`
//! is kept, and every config key that could need an override. What cannot be judged refuses the
//! read; ordinary repositories stay readable.
mod common;

use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use seyal_core::gitsafe::{self, Profile};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sygsc-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn git<S: AsRef<OsStr>>(dir: &Path, args: &[S]) {
    let o = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

fn repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "work"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "init"]);
}

/// An embedded repository at `at` below `sup`, recorded as a submodule.
fn embed(sup: &Path, at: &OsStr) -> PathBuf {
    let sub = sup.join(at);
    repo(&sub);
    git(sup, &[OsStr::new("add"), at]);
    git(sup, &["commit", "-q", "-m", "sub"]);
    sub
}

/// Gives `sub` a filter that leaves a mark, and a same-size edit git must run it to judge.
fn arm(gitdir: &Path, sub: &Path, mark: &Path) {
    let cfg = gitdir.join("config");
    let mut body = std::fs::read(&cfg).unwrap();
    body.extend_from_slice(
        format!("[filter \"x\"]\n\tclean = touch {}; cat\n", mark.display()).as_bytes(),
    );
    std::fs::write(&cfg, body).unwrap();
    std::fs::create_dir_all(gitdir.join("info")).unwrap();
    std::fs::write(gitdir.join("info/attributes"), "*.txt filter=x\n").unwrap();
    std::fs::write(sub.join("a.txt"), "two\n").unwrap();
}

/// Moves a submodule's git directory out, leaving a `gitdir:` file under `.git`'s link target
/// (`linked`) or at `.git` itself.
fn move_out(sup: &Path, sub: &Path, name: &str, pointer: &str, linked: bool) -> PathBuf {
    let gd = sup.join(name);
    std::fs::rename(sub.join(".git"), &gd).unwrap();
    git(
        &gd,
        &[
            "config",
            "core.worktree",
            sub.to_str().unwrap_or("../placeholder"),
        ],
    );
    let file = sub.join(if linked { "pointer" } else { ".git" });
    std::fs::write(&file, pointer).unwrap();
    if linked {
        std::os::unix::fs::symlink("pointer", sub.join(".git")).unwrap();
    }
    gd
}

fn control_runs(sup: &Path, mark: &Path) {
    let _ = Command::new("git")
        .current_dir(sup)
        .args(["status", "--porcelain"])
        .output();
    assert!(
        mark.exists(),
        "control: plain git does not run the filter here"
    );
    std::fs::remove_file(mark).unwrap();
}

fn reads_run_nothing(sup: &Path, mark: &Path) {
    let d = sup.to_str().unwrap();
    for args in [&["status", "--porcelain"][..], &["diff", "HEAD"][..]] {
        let _ = gitsafe::git(d, args);
    }
    for args in [&["status"][..], &["diff"][..], &["add", "-A"][..]] {
        let _ = gitsafe::command(sup, Profile::Read).args(args).output();
        assert!(!mark.exists(), "{args:?} ran the submodule's program");
    }
    assert!(!mark.exists(), "a read ran the submodule's program");
}

fn status(dir: &Path) -> Result<String, String> {
    gitsafe::git(dir.to_str().unwrap(), &["status", "--porcelain"]).map_err(|e| e.message)
}

#[test]
fn a_submodule_behind_a_linked_git_file_is_neutralized() {
    let d = tmp("linked");
    let (sup, mark) = (d.join("super"), d.join("mark"));
    repo(&sup);
    let sub = embed(&sup, OsStr::new("s"));
    let gd = move_out(&sup, &sub, "kept.git", "gitdir: ../kept.git\n", true);
    arm(&gd, &sub, &mark);
    control_runs(&sup, &mark);
    reads_run_nothing(&sup, &mark);
    assert!(status(&sup).is_ok(), "it is scanned, not refused");
    let f = gitsafe::inspect(&sup);
    assert!(f.config.iter().any(|k| k == "filter.x.clean"), "{f:?}");
}

#[test]
fn a_gitdir_path_is_taken_byte_for_byte_as_git_takes_it() {
    let d = tmp("spaces");
    let (sup, mark) = (d.join("super"), d.join("mark"));
    repo(&sup);
    let sub = embed(&sup, OsStr::new("s"));
    // A trailing space belongs to the path; only line ends are dropped.
    let gd = move_out(&sup, &sub, "kept.git ", "gitdir: ../kept.git \r\n", false);
    arm(&gd, &sub, &mark);
    control_runs(&sup, &mark);
    reads_run_nothing(&sup, &mark);
}

/// macOS file systems refuse such a name, so no checkout can be there to enter; the entry alone is
/// checked by the next test, on every system.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_submodule_at_a_path_that_is_not_utf8_is_neutralized() {
    let d = tmp("bytes");
    let (sup, mark) = (d.join("super"), d.join("mark"));
    repo(&sup);
    let sub = embed(&sup, OsStr::from_bytes(b"s\xff"));
    arm(&sub.join(".git"), &sub, &mark);
    control_runs(&sup, &mark);
    reads_run_nothing(&sup, &mark);
}

/// A commit can record a submodule at such a path where the file system cannot hold it: there is
/// nothing to enter, and the repository stays readable.
#[test]
fn a_recorded_submodule_whose_path_is_not_utf8_and_not_checked_out_stays_readable() {
    let d = tmp("bytes-entry");
    let sup = d.join("super");
    repo(&sup);
    let sha = "1234567890123456789012345678901234567890";
    let entry = [format!("160000,{sha},s").as_bytes(), b"\xff"].concat();
    let args = [b"update-index".as_slice(), b"--add", b"--cacheinfo", &entry];
    git(&sup, &args.map(OsStr::from_bytes));
    let out = gitsafe::git(sup.to_str().unwrap(), &["status", "--porcelain"]).unwrap();
    assert!(out.contains("s\\377"), "{out}");
}

#[test]
fn a_nested_submodule_behind_a_linked_git_file_is_neutralized() {
    let d = tmp("nested");
    let (sup, mark) = (d.join("super"), d.join("mark"));
    repo(&sup);
    let outer = sup.join("s");
    repo(&outer);
    let inner = embed(&outer, OsStr::new("t"));
    git(&sup, &["add", "s"]);
    git(&sup, &["commit", "-q", "-m", "s"]);
    let gd = move_out(&outer, &inner, "kept.git", "gitdir: ../kept.git\n", true);
    arm(&gd, &inner, &mark);
    control_runs(&sup, &mark);
    reads_run_nothing(&sup, &mark);
}

#[test]
fn a_git_entry_that_cannot_be_read_refuses_the_read_without_blocking() {
    let long = format!("gitdir: {}\n", "x/".repeat(5000));
    for (what, make) in [
        ("fifo", None),
        ("too long", Some(long.as_str())),
        ("not a pointer", Some("something else\n")),
        ("empty path", Some("gitdir: \n")),
        ("linked to a device", None),
    ] {
        let d = tmp(&format!("bad-{}", what.replace(' ', "-")));
        let sup = d.join("super");
        repo(&sup);
        let sub = embed(&sup, OsStr::new("s"));
        assert!(status(&sup).is_ok(), "{what}: readable before");
        std::fs::rename(sub.join(".git"), d.join("away.git")).unwrap();
        let dot = sub.join(".git");
        match (what, make) {
            (_, Some(body)) => std::fs::write(&dot, body).unwrap(),
            ("fifo", _) => assert!(Command::new("mkfifo").arg(&dot).status().unwrap().success()),
            _ => std::os::unix::fs::symlink("/dev/zero", &dot).unwrap(),
        }
        let t = Instant::now();
        let r = status(&sup);
        assert!(t.elapsed() < Duration::from_secs(20), "{what}: blocked");
        assert!(
            r.as_ref().is_err_and(|e| e.contains("refused")),
            "{what}: {r:?}"
        );
    }
}

#[test]
fn a_submodule_that_is_not_set_up_leaves_the_repository_readable() {
    let d = tmp("uninit");
    let sup = d.join("super");
    repo(&sup);
    let sub = embed(&sup, OsStr::new("s"));
    common::remove_own(&sub).unwrap();
    std::fs::create_dir(&sub).unwrap();
    assert!(status(&sup).is_ok(), "no .git: {:?}", status(&sup));
    // A link to nothing is nothing git enters either.
    std::os::unix::fs::symlink("nowhere", sub.join(".git")).unwrap();
    let r = status(&sup);
    assert!(!r.as_ref().is_err_and(|e| e.contains("refused")), "{r:?}");
}

#[test]
fn a_linked_git_directory_pointed_elsewhere_is_scanned_again() {
    let d = tmp("repoint");
    let (sup, mark) = (d.join("super"), d.join("mark"));
    repo(&sup);
    let sub = embed(&sup, OsStr::new("s"));
    std::fs::rename(sub.join(".git"), d.join("one.git")).unwrap();
    assert!(
        Command::new("cp")
            .arg("-a")
            .args([d.join("one.git"), d.join("two.git")])
            .status()
            .unwrap()
            .success()
    );
    std::os::unix::fs::symlink(d.join("one.git"), sub.join(".git")).unwrap();
    assert!(status(&sup).is_ok()); // primes the cache
    std::fs::remove_file(sub.join(".git")).unwrap();
    std::os::unix::fs::symlink(d.join("two.git"), sub.join(".git")).unwrap();
    arm(&d.join("two.git"), &sub, &mark);
    control_runs(&sup, &mark);
    reads_run_nothing(&sup, &mark);
}

fn with_config(name: &str, section: &[u8]) -> PathBuf {
    let d = tmp(name).join("repo");
    repo(&d);
    let cfg = d.join(".git/config");
    let mut body = std::fs::read(&cfg).unwrap();
    body.extend_from_slice(section);
    std::fs::write(&cfg, body).unwrap();
    d
}

#[test]
fn a_name_that_is_not_utf8_stays_readable_where_it_cannot_name_a_program() {
    let d = with_config(
        "harmless",
        b"[branch \"caf\xe9\"]\n\tremote = origin\n\tmerge = refs/heads/x\n\trebase = true\n\
          \tvscode-merge-base = origin/x\n\
          [remote \"caf\xe9\"]\n\turl = /nowhere\n\tfetch = +refs/heads/*:refs/x/*\n\
          [submodule \"caf\xe9\"]\n\turl = /nowhere\n\tactive = true\n\
          [url \"caf\xe9\"]\n\tinsteadOf = x\n[diff \"caf\xe9\"]\n\tbinary = true\n",
    );
    assert!(status(&d).is_ok(), "{:?}", status(&d));
}

#[test]
fn a_name_that_is_not_utf8_refuses_every_family_that_could_need_an_override() {
    for (i, section) in [
        &b"[filter \"\xff\"]\n\tclean = x\n"[..],
        b"[diff \"\xff\"]\n\ttextconv = x\n",
        b"[merge \"\xff\"]\n\tdriver = x\n",
        b"[credential \"\xff\"]\n\thelper = x\n",
        b"[hook \"\xff\"]\n\tevent = x\n",
        b"[pager \"\xff\"]\n\tlog = x\n",
        b"[gpg \"\xff\"]\n\tprogram = x\n",
        b"[http \"\xff\"]\n\tproxy = x\n",
        b"[lfs \"\xff\"]\n\tpath = x\n",
        b"[remote \"\xff\"]\n\tuploadpack = x\n",
        b"[remote \"\xff\"]\n\tpromisor = true\n",
        b"[remote \"\xff\"]\n\tvcs = x\n",
        b"[submodule \"\xff\"]\n\tupdate = !x\n",
        b"[branch \"\xff\"]\n\tcommand = x\n",
        b"[includeIf \"onbranch:\xff\"]\n\tpath = x\n",
        b"[include]\n\tpath = caf\xe9.cfg\n",
    ]
    .into_iter()
    .enumerate()
    {
        let d = with_config(&format!("risky-{i}"), section);
        let r = status(&d);
        assert!(
            r.as_ref().is_err_and(|e| e.contains("refused")),
            "{}: {r:?}",
            String::from_utf8_lossy(section)
        );
    }
}
