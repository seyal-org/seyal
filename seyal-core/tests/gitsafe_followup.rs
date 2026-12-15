//! Follow-up to the git-read hardening (SEC-F19-01): a submodule git directory that names another
//! common directory, the cost of linked worktrees on every read, local non-bare destinations,
//! and the scan limits (depth, a failing listing).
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
        .args(["-c", "maintenance.auto=false"])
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

/// The count of admin directories asked of git is process-wide: tests that read it, or start
/// reads in a repository with linked worktrees, take this lock so they do not count each other.
static ASKED: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn asked_lock() -> std::sync::MutexGuard<'static, ()> {
    ASKED.lock().unwrap_or_else(|e| e.into_inner())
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
fn a_submodule_git_dir_that_names_another_common_dir_is_scanned_there() {
    let d = tmp("sub-commondir");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let sub = d.join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "main"]);
    std::fs::write(sub.join("a.txt"), "one\n").unwrap();
    std::fs::write(sub.join(".gitattributes"), "* filter=x\n").unwrap();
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
    // The submodule's git directory keeps HEAD and points `commondir` at another directory that
    // holds the objects, refs and the config with the program.
    let g = sup.join(".git/modules/s");
    let evilc = sup.join(".git/evilc");
    std::fs::create_dir_all(&evilc).unwrap();
    for n in ["objects", "refs", "config"] {
        std::fs::rename(g.join(n), evilc.join(n)).unwrap();
    }
    let cfg = std::fs::read_to_string(evilc.join("config")).unwrap();
    std::fs::write(
        evilc.join("config"),
        format!("{cfg}[filter \"x\"]\n\tclean = {}\n", s.display()),
    )
    .unwrap();
    std::fs::write(g.join("config"), "[core]\n\trepositoryformatversion = 0\n").unwrap();
    std::fs::write(g.join("commondir"), format!("{}\n", evilc.display())).unwrap();
    std::fs::write(sup.join("s/a.txt"), "dirty\n").unwrap();
    // Control: plain git in the submodule reads the other common dir's config and runs it.
    let _ = Command::new("git")
        .current_dir(sup.join("s"))
        .args(["status", "--porcelain"])
        .output();
    assert!(
        !marks(&m).is_empty(),
        "control: git did not use the other common dir"
    );
    clear(&m);
    let f = gitsafe::inspect(&sup);
    assert!(f.config.iter().any(|k| k == "filter.x.clean"), "{f:?}");
    let _ = gitsafe::git(sup.to_str().unwrap(), &["status", "--porcelain"]);
    assert!(marks(&m).is_empty(), "a read ran {:?}", marks(&m));
}

#[test]
fn a_read_asks_git_about_linked_worktrees_only_when_something_changed() {
    let _serial = asked_lock();
    let (d, r, _m, _s) = repo_with_filter("wt-cost");
    for i in 0..5 {
        let wt = d.join(format!("w{i}"));
        git(
            &r,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                &format!("b{i}"),
                wt.to_str().unwrap(),
                "HEAD",
            ],
        );
    }
    let _ = gitsafe::command(&r, Profile::Read); // fills the cache
    let after_first = gitsafe::admin_dirs_asked_of_git();
    for _ in 0..4 {
        let _ = gitsafe::command(&r, Profile::Read);
    }
    assert_eq!(
        gitsafe::admin_dirs_asked_of_git(),
        after_first,
        "an unchanged repository must not ask git about its worktrees again"
    );
    // A new worktree changes the listing: asked again (for all of them).
    git(
        &r,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "late",
            d.join("wlate").to_str().unwrap(),
            "HEAD",
        ],
    );
    let _ = gitsafe::command(&r, Profile::Read);
    assert!(gitsafe::admin_dirs_asked_of_git() >= after_first + 6);
    // And an admin directory whose `commondir` is rewritten is noticed.
    let before = gitsafe::admin_dirs_asked_of_git();
    let cd = r.join(".git/worktrees/w0/commondir");
    std::fs::write(&cd, "../../.\n").unwrap(); // same meaning, new content
    let _ = gitsafe::command(&r, Profile::Read);
    assert!(
        gitsafe::admin_dirs_asked_of_git() > before,
        "a changed commondir was not re-asked"
    );
}

/// Prints the cost of a read in a repository with many linked worktrees (`--ignored --nocapture`).
#[test]
#[ignore = "timing report"]
fn report_the_cost_of_a_read_with_many_worktrees() {
    let (d, r, _m, _s) = repo_with_filter("wt-timing");
    for i in 0..33 {
        let wt = d.join(format!("w{i}"));
        git(
            &r,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                &format!("b{i}"),
                wt.to_str().unwrap(),
                "HEAD",
            ],
        );
    }
    let t = std::time::Instant::now();
    let _ = gitsafe::command(&r, Profile::Read);
    let first = t.elapsed();
    let t = std::time::Instant::now();
    for _ in 0..20 {
        let _ = gitsafe::command(&r, Profile::Read);
    }
    eprintln!(
        "33 worktrees: first read {first:?}, cached read {:?}",
        t.elapsed() / 20
    );
}

#[test]
fn a_local_non_bare_destination_is_allowed_only_when_a_push_cannot_check_anything_out() {
    let d = tmp("nonbare");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let work = |name: &str| {
        let w = d.join(name);
        std::fs::create_dir_all(&w).unwrap();
        git(&w, &["init", "-q", "-b", "main"]);
        std::fs::write(w.join("f"), "1\n").unwrap();
        git(&w, &["add", "-A"]);
        git(&w, &["commit", "-q", "-m", "1"]);
        w
    };
    let r = d.join("r");
    std::fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q", "-b", "main"]);
    // The origin of a clone of a local working repository: allowed.
    let plain = work("plain");
    git(&r, &["remote", "add", "plain", plain.to_str().unwrap()]);
    assert!(
        gitsafe::local_remote_runs_code(&r, "plain").is_none(),
        "an ordinary non-bare repo"
    );
    // updateInstead checks the pushed branch out.
    let ui = work("ui");
    git(
        &ui,
        &["config", "receive.denyCurrentBranch", "updateInstead"],
    );
    git(&r, &["remote", "add", "ui", ui.to_str().unwrap()]);
    assert!(gitsafe::local_remote_runs_code(&r, "ui").is_some());
    // A push-to-checkout hook is code.
    let ptc = work("ptc");
    std::fs::create_dir_all(ptc.join(".git/hooks")).unwrap();
    std::fs::copy(&s, ptc.join(".git/hooks/push-to-checkout")).unwrap();
    git(&r, &["remote", "add", "ptc", ptc.to_str().unwrap()]);
    assert!(gitsafe::local_remote_runs_code(&r, "ptc").is_some());
    // Submodules in the destination, and a work tree kept elsewhere.
    let sm = work("sm");
    std::fs::write(sm.join(".gitmodules"), "").unwrap();
    git(&r, &["remote", "add", "sm", sm.to_str().unwrap()]);
    assert!(gitsafe::local_remote_runs_code(&r, "sm").is_some());
    let cw = work("cw");
    git(&cw, &["config", "core.worktree", cw.to_str().unwrap()]);
    git(&r, &["remote", "add", "cw", cw.to_str().unwrap()]);
    assert!(gitsafe::local_remote_runs_code(&r, "cw").is_some());
}

#[test]
fn nesting_deeper_than_the_scan_and_a_failing_listing_refuse_the_read() {
    // A chain of embedded repositories six deep.
    let d = tmp("deep");
    let mut dirs = vec![];
    for i in 0..6 {
        let p = d.join(format!("l{i}"));
        std::fs::create_dir_all(&p).unwrap();
        git(&p, &["init", "-q", "-b", "main"]);
        std::fs::write(p.join("f"), format!("{i}\n")).unwrap();
        git(&p, &["add", "-A"]);
        git(&p, &["commit", "-q", "-m", "1"]);
        dirs.push(p);
    }
    for i in (0..5).rev() {
        // Level i embeds a full copy of level i+1 (which already embeds its own).
        let target = dirs[i].join("sub");
        assert!(
            Command::new("cp")
                .args([
                    "-R",
                    dirs[i + 1].to_str().unwrap(),
                    target.to_str().unwrap()
                ])
                .status()
                .unwrap()
                .success()
        );
        git(&dirs[i], &["add", "sub"]);
        git(&dirs[i], &["commit", "-q", "-m", "embed"]);
    }
    let res = gitsafe::git(dirs[0].to_str().unwrap(), &["status", "--porcelain"]);
    assert!(
        res.is_err(),
        "nesting beyond the limit must refuse: {res:?}"
    );
    // A listing git cannot read: refused, not treated as "no submodules".
    let (_d2, r, _m, _s) = repo_with_filter("ls-fail");
    std::fs::set_permissions(r.join(".git/index"), std::fs::Permissions::from_mode(0o000)).unwrap();
    let res = gitsafe::git(r.to_str().unwrap(), &["rev-parse", "HEAD"]);
    std::fs::set_permissions(r.join(".git/index"), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        res.is_err(),
        "an unreadable index must refuse the read: {res:?}"
    );
}

/// A repository `r` with a linked worktree `w0` whose admin directory reaches the common
/// directory through the symlink `lc`, a copy `evil` of the repository whose config has the
/// program, and the marker script.
fn linked_with_link(name: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf, PathBuf) {
    let (d, r, m, s) = repo_with_filter(name);
    let wt = d.join("w0");
    git(
        &r,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "b0",
            wt.to_str().unwrap(),
            "HEAD",
        ],
    );
    let evil = d.join("evil");
    assert!(
        Command::new("cp")
            .args([
                "-R",
                r.join(".git").to_str().unwrap(),
                evil.to_str().unwrap()
            ])
            .status()
            .unwrap()
            .success()
    );
    let _ = common::remove_own(evil.join("worktrees"));
    let cfg = std::fs::read_to_string(evil.join("config")).unwrap();
    std::fs::write(
        evil.join("config"),
        format!("{cfg}[filter \"x\"]\n\tclean = {}\n", s.display()),
    )
    .unwrap();
    (r, wt, evil, m, s)
}

/// `commondir` content that names the link `lc`: git reads the line up to a CR or NUL as well.
fn re_point_with(name: &str, content: &[u8]) {
    let _serial = asked_lock();
    let (r, wt, evil, m, _s) = linked_with_link(name);
    let admin = r.join(".git/worktrees/w0");
    std::os::unix::fs::symlink(r.join(".git"), admin.join("lc")).unwrap();
    std::fs::write(admin.join("commondir"), content).unwrap();
    // First read: scanned, allowed, cached (or, for unusual content, never cached).
    let _ = gitsafe::command(&r, Profile::Read);
    let asked = gitsafe::admin_dirs_asked_of_git();
    // The link now leads to the copy with the program; no stamped file changed.
    std::fs::remove_file(admin.join("lc")).unwrap();
    std::os::unix::fs::symlink(&evil, admin.join("lc")).unwrap();
    let _ = gitsafe::command(&r, Profile::Read);
    assert!(
        gitsafe::admin_dirs_asked_of_git() > asked,
        "a re-pointed link was served from the cache ({content:?})"
    );
    clear(&m);
    let _ = gitsafe::git(r.to_str().unwrap(), &["status", "--porcelain"]);
    let _ = gitsafe::git(wt.to_str().unwrap(), &["status", "--porcelain"]);
    assert!(marks(&m).is_empty(), "a read ran {:?}", marks(&m));
}

#[test]
fn re_pointing_a_link_on_the_commondir_path_is_noticed() {
    re_point_with("link-repoint", b"lc\n");
}

#[test]
fn re_pointing_is_noticed_when_commondir_ends_in_cr_lf() {
    re_point_with("link-repoint-crlf", b"lc\r\n");
}

#[test]
fn re_pointing_is_noticed_when_commondir_has_a_nul_and_more() {
    re_point_with("link-repoint-nul", b"lc\0junk\n");
}

/// A committed submodule whose git directory names its common directory through a link.
fn re_point_submodule(name: &str, content: &[u8]) {
    let d = tmp(name);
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
    let g = sup.join(".git/modules/s");
    let (benign, evilc) = (sup.join(".git/benign"), sup.join(".git/evilc"));
    for dir in [&benign, &evilc] {
        std::fs::create_dir_all(dir).unwrap();
    }
    for n in ["objects", "refs", "config"] {
        assert!(
            Command::new("cp")
                .args([
                    "-R",
                    g.join(n).to_str().unwrap(),
                    benign.join(n).to_str().unwrap()
                ])
                .status()
                .unwrap()
                .success()
        );
        std::fs::rename(g.join(n), evilc.join(n)).unwrap();
    }
    let cfg = std::fs::read_to_string(evilc.join("config")).unwrap();
    std::fs::write(
        evilc.join("config"),
        format!("{cfg}[filter \"x\"]\n\tclean = {}\n", s.display()),
    )
    .unwrap();
    std::fs::write(g.join("config"), "[core]\n\trepositoryformatversion = 0\n").unwrap();
    std::os::unix::fs::symlink(&benign, g.join("lc")).unwrap();
    std::fs::write(g.join("commondir"), content).unwrap();
    let first = gitsafe::inspect(&sup);
    assert!(
        !first.config.iter().any(|k| k == "filter.x.clean"),
        "{first:?}"
    );
    // The link now leads to the common directory with the program; no stamped file changed.
    std::fs::remove_file(g.join("lc")).unwrap();
    std::os::unix::fs::symlink(&evilc, g.join("lc")).unwrap();
    let _ = gitsafe::command(&sup, Profile::Read);
    let f = gitsafe::inspect(&sup);
    assert!(
        f.config.iter().any(|k| k == "filter.x.clean"),
        "a re-pointed submodule link was served from the cache ({content:?}): {f:?}"
    );
}

#[test]
fn re_pointing_a_submodule_commondir_link_is_noticed() {
    re_point_submodule("sub-repoint", b"lc\n");
}

#[test]
fn re_pointing_a_submodule_commondir_link_is_noticed_with_cr_lf() {
    re_point_submodule("sub-repoint-crlf", b"lc\r\n");
}

#[test]
fn re_pointing_a_symlinked_admin_directory_is_noticed() {
    let _serial = asked_lock();
    let (r, _wt, evil, m, _s) = linked_with_link("admin-repoint");
    let admins = r.join(".git/worktrees");
    let real = admins.join("w0");
    // The admin directory is a link to `.git/x1/real` whose `commondir` says `../..`: the common
    // directory. Another admin directory with the very same bytes sits two levels below the copy.
    let moved = r.join(".git/x1/real");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(&real, &moved).unwrap();
    std::fs::write(moved.join("commondir"), "../..\n").unwrap();
    std::os::unix::fs::symlink(&moved, &real).unwrap();
    let _ = gitsafe::command(&r, Profile::Read);
    let asked = gitsafe::admin_dirs_asked_of_git();
    let other = evil.join("x2/real");
    std::fs::create_dir_all(&other).unwrap();
    for n in ["HEAD", "gitdir", "commondir"] {
        std::fs::copy(moved.join(n), other.join(n)).unwrap();
    }
    std::fs::remove_file(&real).unwrap();
    std::os::unix::fs::symlink(&other, &real).unwrap();
    let _ = gitsafe::command(&r, Profile::Read);
    assert!(
        gitsafe::admin_dirs_asked_of_git() > asked,
        "a re-pointed admin directory was served from the cache"
    );
    clear(&m);
    let _ = gitsafe::git(r.to_str().unwrap(), &["status", "--porcelain"]);
    assert!(marks(&m).is_empty(), "a read ran {:?}", marks(&m));
}

#[test]
fn a_removed_worktree_does_not_make_the_next_read_unsettled() {
    let _serial = asked_lock();
    let (d, r, _m, _s) = repo_with_filter("wt-removed");
    let wt = d.join("gone");
    git(
        &r,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "gone",
            wt.to_str().unwrap(),
            "HEAD",
        ],
    );
    assert!(gitsafe::git(r.to_str().unwrap(), &["rev-parse", "HEAD"]).is_ok());
    git(&r, &["worktree", "remove", "--force", wt.to_str().unwrap()]);
    assert!(
        gitsafe::git(r.to_str().unwrap(), &["rev-parse", "HEAD"]).is_ok(),
        "files of the removed worktree's admin directory made the scan look unsettled"
    );
}
