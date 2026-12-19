//! Submodules and subdirectories (SEC-F19-01, review round 4): a gitlink whose submodule has its own
//! config must not run a program through `diff.submodule=diff` or `status`, whether the submodule is
//! absorbed or embedded, read from the top or a subdirectory, however many files sit around it.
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
/// mode: "embedded" (s/.git is a directory), "absorbed" (.git/modules/s)
fn setup(name: &str, absorbed: bool) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let d = tmp(name);
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let sub = d.join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "w"]);
    std::fs::write(sub.join("a.txt"), "one\n").unwrap();
    std::fs::write(sub.join(".gitattributes"), "*.txt diff=ev\n").unwrap();
    git(&sub, &["add", "-A"]);
    git(&sub, &["commit", "-q", "-m", "1"]);
    let sup = d.join("sup");
    std::fs::create_dir_all(sup.join("dd")).unwrap();
    git(&sup, &["init", "-q", "-b", "w"]);
    std::fs::write(sup.join("dd/y"), "y\n").unwrap();
    git(&sup, &["add", "-A"]);
    git(&sup, &["commit", "-q", "-m", "1"]);
    if absorbed {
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
    } else {
        git(&sup, &["clone", "-q", sub.to_str().unwrap(), "s"]);
        git(&sup, &["add", "s"]);
    }
    git(&sup, &["commit", "-q", "-m", "sub"]);
    let sw = sup.join("s");
    std::fs::write(sw.join("a.txt"), "two\n").unwrap();
    git(&sw, &["commit", "-q", "-am", "2"]);
    git(&sw, &["config", "diff.external", s.to_str().unwrap()]);
    git(&sw, &["config", "diff.ev.textconv", s.to_str().unwrap()]);
    git(&sup, &["config", "diff.submodule", "diff"]);
    (d, sup, m, s)
}
fn reads(dir: &Path) {
    let ds = dir.to_str().unwrap();
    for args in [&["diff", "HEAD"][..], &["diff"][..], &["status"][..]] {
        let _ = gitsafe::git(ds, args);
        let _ = gitsafe::command(dir, Profile::Read)
            .args(gitsafe::read_args(args))
            .output();
    }
}
#[test]
fn an_embedded_submodule_with_its_own_diff_program_does_not_run_it() {
    let (_d, sup, m, _) = setup("emb", false);
    reads(&sup);
    assert!(marks(&m).is_empty(), "ran: {:?}", marks(&m));
}
#[test]
fn an_absorbed_submodule_is_covered_from_a_subdirectory_too() {
    let (_d, sup, m, _) = setup("subdir", true);
    reads(&sup);
    assert!(marks(&m).is_empty(), "top ran: {:?}", marks(&m));
    reads(&sup.join("dd"));
    assert!(marks(&m).is_empty(), "subdir ran: {:?}", marks(&m));
}
#[test]
fn a_flooded_modules_directory_does_not_hide_the_submodule_config() {
    let (_d, sup, m, _) = setup("flood", true);
    for i in 0..2000 {
        std::fs::write(sup.join(format!(".git/modules/junk{i:04}")), "").unwrap();
    }
    reads(&sup);
    assert!(marks(&m).is_empty(), "ran: {:?}", marks(&m));
}
#[test]
fn merge_tree_with_a_conflict_driver_and_commit_tree_signing_stay_inert() {
    let d = tmp("mt");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let r = d.join("r");
    std::fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q", "-b", "w"]);
    std::fs::write(r.join("a.txt"), "1\n").unwrap();
    std::fs::write(r.join(".gitattributes"), "*.txt merge=zz\n").unwrap();
    git(&r, &["add", "-A"]);
    git(&r, &["commit", "-q", "-m", "1"]);
    git(&r, &["checkout", "-q", "-b", "side"]);
    std::fs::write(r.join("a.txt"), "2\n").unwrap();
    git(&r, &["commit", "-qam", "2"]);
    git(&r, &["checkout", "-q", "w"]);
    std::fs::write(r.join("a.txt"), "3\n").unwrap();
    git(&r, &["commit", "-qam", "3"]);
    std::fs::write(r.join(".git/inc"), format!("[merge \"zz\"]\n\tdriver = {} %O %A %B\n[gpg]\n\tprogram = {}\n[commit]\n\tgpgsign = true\n", s.display(), s.display())).unwrap();
    git(&r, &["config", "include.path", "inc"]);
    let _ = Command::new("git")
        .current_dir(&r)
        .args(["merge-tree", "--write-tree", "w", "side"])
        .output();
    assert!(!marks(&m).is_empty(), "control: merge driver did not run");
    for e in std::fs::read_dir(&m).unwrap().flatten() {
        let _ = std::fs::remove_file(e.path());
    }
    let _ = gitsafe::command(&r, Profile::Read)
        .args(["merge-tree", "--write-tree", "--name-only", "w", "side"])
        .output();
    let tree = git(&r, &["write-tree"]);
    let o = gitsafe::command(&r, Profile::Read)
        .args(["commit-tree", &tree, "-m", "x"])
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    eprintln!(
        "commit-tree: {} {}",
        o.status,
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(marks(&m).is_empty(), "ran: {:?}", marks(&m));
}

#[test]
fn a_broken_config_and_a_partial_clone_submodule_are_refused_not_skipped() {
    // A config git cannot parse: the scan fails, so the read is refused rather than run unscanned.
    let (_d, sup, m, _) = setup("broken", true);
    std::fs::write(
        sup.join(".git/config"),
        std::fs::read_to_string(sup.join(".git/config")).unwrap() + "\n[broken\n",
    )
    .unwrap();
    let r = gitsafe::git(sup.to_str().unwrap(), &["status", "--porcelain"]);
    assert!(r.is_err() && marks(&m).is_empty(), "{r:?}");
    // A submodule that is a partial clone: lazy fetching cannot be switched off for its children.
    let (_d, sup, m, _) = setup("partialsub", true);
    let cfg = sup.join(".git/modules/s/config");
    std::fs::write(
        &cfg,
        std::fs::read_to_string(&cfg).unwrap() + "[extensions]\n\tpartialclone = origin\n",
    )
    .unwrap();
    let r = gitsafe::git(sup.to_str().unwrap(), &["status", "--porcelain"]);
    assert!(r.is_err() && marks(&m).is_empty(), "{r:?}");
}

#[test]
fn git_lfs_program_keys_are_neutralized_too() {
    let d = tmp("lfs");
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let s = script(&d, &m);
    let r = d.join("r");
    std::fs::create_dir_all(&r).unwrap();
    git(&r, &["init", "-q", "-b", "w"]);
    git(
        &r,
        &["config", "lfs.extension.zz.clean", s.to_str().unwrap()],
    );
    git(
        &r,
        &["config", "lfs.customtransfer.zz.path", s.to_str().unwrap()],
    );
    let f = gitsafe::inspect(&r);
    assert!(
        f.config.iter().any(|k| k == "lfs.extension.zz.clean")
            && f.config.iter().any(|k| k == "lfs.customtransfer.zz.path"),
        "{f:?}"
    );
}

// ---- the class, not the cases: every layout x location x placement x read -------------------

#[derive(Clone, Copy, Debug)]
enum Kind {
    Absorbed,
    Embedded,
    GitFile,
    LinkedWorktree,
}
#[derive(Clone, Copy, Debug)]
enum Place {
    Repo,
    Included,
    Submodule,
    /// In a file only an `includeIf "onbranch:seyal/**"` names: false here, true in the worktree
    /// that `worktree add -b seyal/..` creates.
    CondBranch,
    /// The same behind `includeIf "gitdir:**/.git/worktrees/**"`.
    CondGitdir,
}
#[derive(Clone, Copy, Debug)]
enum Loc {
    Top,
    Subdir,
    Symlink,
}

/// A signer that reads the whole payload first, as gpg does: one that exits before git has
/// written it makes git's write fail, and the signature with it, whenever git is slow.
fn fake_gpg(d: &Path, m: &Path) -> PathBuf {
    let s = d.join("fakegpg.sh");
    std::fs::write(
        &s,
        format!(
            "#!/bin/sh\ncat >/dev/null\necho \"$0 $@\" > '{}'/gpg-$$\necho '[GNUPG:] SIG_CREATED D 1 8 00 1 X' >&2\nprintf -- '-----BEGIN PGP SIGNATURE-----\\n\\nAAAA\\n-----END PGP SIGNATURE-----\\n'\n",
            m.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&s, std::fs::Permissions::from_mode(0o755)).unwrap();
    s
}

/// Builds a superproject with one submodule in the given layout; returns (base, the directory to
/// read from, marks). The program-naming keys sit where `place` says.
fn model_case(name: &str, kind: Kind, place: Place, loc: Loc) -> (PathBuf, PathBuf, PathBuf) {
    let d = tmp(name);
    let m = d.join("marks");
    std::fs::create_dir_all(&m).unwrap();
    let script = script(&d, &m);
    let gpg = fake_gpg(&d, &m);
    let sub = d.join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "w"]);
    std::fs::write(sub.join("a.txt"), "one\n").unwrap();
    std::fs::write(sub.join(".gitattributes"), "*.txt diff=zz filter=zz\n").unwrap();
    git(&sub, &["add", "-A"]);
    git(&sub, &["commit", "-q", "-m", "1"]);
    let sup = d.join("sup");
    std::fs::create_dir_all(sup.join("dd")).unwrap();
    git(&sup, &["init", "-q", "-b", "w"]);
    std::fs::write(sup.join("dd/y"), "y\n").unwrap();
    std::fs::write(sup.join(".gitattributes"), "*.txt diff=zz filter=zz\n").unwrap();
    git(&sup, &["add", "-A"]);
    git(&sup, &["commit", "-q", "-m", "1"]);
    let su = sub.to_str().unwrap();
    let mut work = sup.clone(); // where the submodule is checked out
    match kind {
        Kind::Absorbed | Kind::LinkedWorktree => {
            git(
                &sup,
                &[
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "add",
                    "-q",
                    su,
                    "s",
                ],
            );
            git(&sup, &["commit", "-q", "-m", "sub"]);
            if matches!(kind, Kind::LinkedWorktree) {
                git(&sup, &["worktree", "add", "-q", "../wt"]);
                work = d.join("wt");
                git(
                    &work,
                    &[
                        "-c",
                        "protocol.file.allow=always",
                        "submodule",
                        "update",
                        "-q",
                        "--init",
                    ],
                );
            }
        }
        Kind::Embedded | Kind::GitFile => {
            git(&sup, &["clone", "-q", su, "s"]);
            git(&sup, &["add", "s"]);
            git(&sup, &["commit", "-q", "-m", "sub"]);
            if matches!(kind, Kind::GitFile) {
                let stash = d.join("stash");
                std::fs::create_dir_all(&stash).unwrap();
                std::fs::rename(sup.join("s/.git"), stash.join("s.git")).unwrap();
                std::fs::write(sup.join("s/.git"), "gitdir: ../../stash/s.git\n").unwrap();
                git(
                    &sup.join("s"),
                    &["config", "core.worktree", sup.join("s").to_str().unwrap()],
                );
            }
        }
    }
    let sw = work.join("s");
    std::fs::write(sw.join("a.txt"), "two\n").unwrap();
    // The evil keys go where `place` says.
    let sc = script.to_str().unwrap();
    let keys: [(&str, &str); 5] = [
        ("filter.zz.clean", sc),
        ("filter.zz.smudge", sc),
        ("diff.zz.textconv", sc),
        ("diff.external", sc),
        ("gpg.program", gpg.to_str().unwrap()),
    ];
    let target: PathBuf = match place {
        Place::Repo => sup.join(".git/config"),
        Place::Included => {
            std::fs::write(sup.join(".git/inc.cfg"), "").unwrap();
            git(&sup, &["config", "include.path", "inc.cfg"]);
            sup.join(".git/inc.cfg")
        }
        Place::CondBranch | Place::CondGitdir => {
            std::fs::write(sup.join(".git/inc.cfg"), "").unwrap();
            let cond = if matches!(place, Place::CondBranch) {
                "includeIf.onbranch:seyal/**.path"
            } else {
                "includeIf.gitdir:**/.git/worktrees/**.path"
            };
            git(&sup, &["config", cond, "inc.cfg"]);
            sup.join(".git/inc.cfg")
        }
        Place::Submodule => {
            // Wherever git says the submodule's config is.
            let g = git(&sw, &["rev-parse", "--path-format=absolute", "--git-dir"]);
            PathBuf::from(g).join("config")
        }
    };
    for (k, v) in keys {
        git(&sup, &["config", "--file", target.to_str().unwrap(), k, v]);
    }
    // A config-defined hook (newer git only; ignored where git does not know it).
    for (k, v) in [
        ("hook.h.event", "reference-transaction"),
        ("hook.h.command", sc),
    ] {
        let _ = Command::new("git")
            .current_dir(&sup)
            .args(["config", "--file", target.to_str().unwrap(), k, v])
            .status();
    }
    if matches!(place, Place::Submodule) {
        git(&sw, &["config", "log.showSignature", "true"]);
    }
    // New commit in the submodule (so the superproject's gitlink differs), signed, plus a dirty file.
    git(
        &sw,
        &[
            "-c",
            &format!("gpg.program={}", gpg.display()),
            "commit",
            "-q",
            "-S",
            "-am",
            "3",
        ],
    );
    std::fs::write(sw.join("a.txt"), "dirty\n").unwrap();
    // The superproject asks for the inline submodule diff and summary.
    git(&sup, &["config", "diff.submodule", "diff"]);
    git(&sup, &["config", "status.submoduleSummary", "true"]);
    let read_from = match loc {
        Loc::Top => work.clone(),
        Loc::Subdir => work.join("dd"),
        Loc::Symlink => {
            let link = d.join("link");
            std::os::unix::fs::symlink(work.join("dd"), &link).unwrap();
            link
        }
    };
    (d, read_from, m)
}

const SHAPES: &[&[&str]] = &[
    &["status", "--porcelain"],
    &["status"],
    &["diff", "HEAD"],
    &["diff"],
    &["diff", "--cached"],
    &["diff", "--stat"],
    &["log", "-p", "-3"],
    &["show", "HEAD"],
    &["rev-parse", "HEAD"],
    &["branch", "-a"],
    &["for-each-ref"],
    &["worktree", "list"],
    &["ls-files", "--stage"],
    &["diff-files"],
    &["diff-index", "HEAD"],
    &["blame", "dd/y"],
];

#[test]
fn no_layout_location_or_placement_of_a_program_key_runs_during_any_read() {
    let mut controls = 0;
    for kind in [
        Kind::Absorbed,
        Kind::Embedded,
        Kind::GitFile,
        Kind::LinkedWorktree,
    ] {
        for place in [Place::Repo, Place::Included, Place::Submodule] {
            for loc in [Loc::Top, Loc::Subdir, Loc::Symlink] {
                let name = format!("model-{kind:?}-{place:?}-{loc:?}");
                let (_d, dir, m) = model_case(&name, kind, place, loc);
                // Control: plain git from the same place runs something (not required of each).
                let _ = Command::new("git")
                    .current_dir(&dir)
                    .args(["-c", "protocol.file.allow=always", "status"])
                    .output();
                let _ = Command::new("git")
                    .current_dir(&dir)
                    .args(["diff", "HEAD"])
                    .output();
                if !marks(&m).is_empty() {
                    controls += 1;
                }
                for e in std::fs::read_dir(&m).unwrap().flatten() {
                    let _ = std::fs::remove_file(e.path());
                }
                let ds = dir.to_str().unwrap();
                // The scan itself sees the program keys, wherever they were put (each layer is
                // pinned on its own: the flags below would hide a scan that missed them).
                let c = gitsafe::command(&dir, Profile::Read);
                let neutralized: Vec<String> = c
                    .get_envs()
                    .filter(|(k, _)| k.to_string_lossy().starts_with("GIT_CONFIG_KEY_"))
                    .filter_map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
                    .collect();
                assert!(
                    neutralized.iter().any(|k| k == "filter.zz.clean")
                        && neutralized.iter().any(|k| k == "gpg.program"),
                    "{name}: the scan missed the program keys: {neutralized:?}"
                );
                for args in SHAPES {
                    let _ = gitsafe::git(ds, args);
                    let _ = gitsafe::command(&dir, Profile::Read)
                        .args(gitsafe::read_args(args))
                        .output();
                    assert!(
                        marks(&m).is_empty(),
                        "{name}: {args:?} ran a program: {:?}",
                        marks(&m)
                    );
                }
            }
        }
    }
    // Creating and removing a linked worktree runs children where a conditional include holds.
    for (place, name) in [
        (Place::CondBranch, "cond-branch"),
        (Place::CondGitdir, "cond-gitdir"),
    ] {
        let (d, dir, m) = model_case(&format!("model-{name}"), Kind::Absorbed, place, Loc::Top);
        let new_wt = d.join("wt-new");
        let new_wt_s = new_wt.to_str().unwrap().to_string();
        let ds = dir.to_str().unwrap();
        // Control: plain git creating a `seyal/` worktree does run the included programs.
        let ctl = d.join("wt-ctl");
        let _ = Command::new("git")
            .current_dir(&dir)
            .args([
                "worktree",
                "add",
                "-q",
                "-b",
                "seyal/ctl",
                ctl.to_str().unwrap(),
                "HEAD",
            ])
            .output();
        assert!(
            !marks(&m).is_empty(),
            "{name}: control: plain worktree add ran nothing"
        );
        let _ = Command::new("git")
            .current_dir(&dir)
            .args(["worktree", "remove", "--force", ctl.to_str().unwrap()])
            .output();
        // The scan sees the keys although the condition is false here.
        let neutralized: Vec<String> = gitsafe::command(&dir, Profile::Read)
            .get_envs()
            .filter(|(k, _)| k.to_string_lossy().starts_with("GIT_CONFIG_KEY_"))
            .filter_map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
            .collect();
        assert!(
            neutralized.iter().any(|k| k == "filter.zz.smudge"),
            "{name}: {neutralized:?}"
        );
        for e in std::fs::read_dir(&m).unwrap().flatten() {
            let _ = std::fs::remove_file(e.path());
        }
        let _ = gitsafe::git(ds, &["worktree", "add", "-b", "seyal/x", &new_wt_s, "HEAD"]);
        assert!(
            marks(&m).is_empty(),
            "{name}: worktree add ran {:?}",
            marks(&m)
        );
        let _ = std::fs::write(new_wt.join("a.txt"), "changed\n");
        let _ = gitsafe::git(ds, &["worktree", "remove", &new_wt_s]);
        assert!(
            marks(&m).is_empty(),
            "{name}: worktree remove ran {:?}",
            marks(&m)
        );
        let _ = gitsafe::git(ds, &["worktree", "remove", "--force", &new_wt_s]);
        assert!(
            marks(&m).is_empty(),
            "{name}: forced remove ran {:?}",
            marks(&m)
        );
    }
    assert!(
        controls >= 6,
        "only {controls} cases show plain git running the programs: the setup does not attack"
    );
}

#[test]
fn the_submodule_summary_flag_stands_on_its_own_for_a_gitfile_submodule() {
    // The scan is not what is tested here: `status.submoduleSummary=true` with a log-time
    // signature check in a submodule kept behind a `.git` file.
    let (_d, dir, m) = model_case("pin-summary", Kind::GitFile, Place::Submodule, Loc::Subdir);
    // Setup signed a commit through the fake gpg: start clean.
    for e in std::fs::read_dir(&m).unwrap().flatten() {
        let _ = std::fs::remove_file(e.path());
    }
    let _ = gitsafe::git(dir.to_str().unwrap(), &["status"]);
    assert!(marks(&m).is_empty(), "{:?}", marks(&m));
}

#[test]
fn a_gitlink_whose_git_appears_after_the_scan_is_scanned_next_time() {
    let (_d, sup, m, _s) = setup("late", false);
    // Move the embedded repository away, read (the scan caches), put it back.
    let s_git = sup.join("s/.git");
    let away = sup.parent().unwrap().join("saved.git");
    std::fs::rename(&s_git, &away).unwrap();
    let _ = gitsafe::git(sup.to_str().unwrap(), &["status", "--porcelain"]);
    std::fs::rename(&away, &s_git).unwrap();
    reads(&sup);
    assert!(marks(&m).is_empty(), "stale scan: {:?}", marks(&m));
}

#[test]
fn every_read_command_forces_the_submodule_switches_on_the_command_line() {
    // The scan can miss a layout; these switches do not depend on it (a command-line `-c`
    // beats the repository's value and reaches the children git spawns).
    let d = tmp("flags");
    git(&d, &["init", "-q", "-b", "w"]);
    let c = gitsafe::command(&d, Profile::Read);
    let args: Vec<String> = c
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    for want in [
        "diff.submodule=short",
        "status.submoduleSummary=false",
        "core.hooksPath=/dev/null",
    ] {
        assert!(
            args.iter().any(|a| a == want),
            "{want} missing from {args:?}"
        );
    }
    assert!(
        c.get_envs()
            .any(|(k, v)| k == "GIT_NO_LAZY_FETCH" && v.is_some_and(|v| v == "1"))
    );
    assert_eq!(
        gitsafe::read_args(&["fetch", "origin"]),
        [
            "fetch",
            "--no-recurse-submodules",
            "--upload-pack=git-upload-pack",
            "origin"
        ]
    );
}
