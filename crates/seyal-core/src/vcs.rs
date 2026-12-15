//! Worktrees, change review and checkpoints on top of the git CLI (an established tool).
//! Checkpoints never touch the real index or branches: they are commits under `refs/seyal/`.

pub mod worktree;

use std::path::{Path, PathBuf};

type R<T> = Result<T, String>;

pub(crate) const MAX_DIFF: usize = 256 * 1024;

pub(crate) fn git(dir: &Path, args: &[&str], index: Option<&Path>) -> R<String> {
    // Whatever the repository defines that would run (hooks, filters, drivers) stays off.
    let mut c = crate::gitsafe::command(dir, crate::gitsafe::Profile::Read);
    c.args(crate::gitsafe::read_args(args));
    if let Some(i) = index {
        c.env("GIT_INDEX_FILE", i);
    }
    // Checkpoints must not depend on the user's identity or hooks.
    c.env("GIT_AUTHOR_NAME", "seyal")
        .env("GIT_AUTHOR_EMAIL", "seyal@localhost")
        .env("GIT_COMMITTER_NAME", "seyal")
        .env("GIT_COMMITTER_EMAIL", "seyal@localhost");
    let o = crate::childenv::run_output(
        c,
        crate::childenv::LOCAL_TIMEOUT,
        crate::childenv::OUTPUT_CAP,
    )
    .map_err(|e| format!("git: {e}"))?;
    if o.timed_out {
        Err(format!(
            "git did not finish within {} s and was stopped",
            crate::childenv::LOCAL_TIMEOUT.as_secs()
        ))
    } else if !o.complete {
        Err("git output was incomplete; refusing to use it".into())
    } else if o.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim_end().to_string())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

/// Resolves a revision to a commit id. Rejects option-looking input and never lets git treat the
/// value as a flag.
pub(crate) fn resolve(dir: &Path, rev: &str) -> R<String> {
    if rev.is_empty() || rev.starts_with('-') {
        return Err("invalid revision".into());
    }
    git(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ],
        None,
    )
}

pub(crate) fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !name.starts_with('-')
}

pub struct Worktree {
    pub name: String,
    pub path: PathBuf,
    pub branch: String,
    pub baseline: String,
}

/// Creates `<repo>/worktrees/<name>` on branch `seyal/<name>` and records the baseline commit.
/// See `vcs::worktree::create` for explicit branch and path options.
pub fn worktree_create(repo: &Path, name: &str, base: Option<&str>) -> R<Worktree> {
    let m = crate::vcs::worktree::create(
        repo,
        &crate::vcs::worktree::Create {
            name,
            base,
            branch: None,
            path: None,
            group: None,
            by: None,
        },
    )?;
    Ok(Worktree {
        name: m.name,
        path: m.path,
        branch: m.branch,
        baseline: m.baseline,
    })
}

/// Removes a worktree only when nothing would be lost, unless `force`. The branch is kept.
pub fn worktree_remove(repo: &Path, name: &str, force: bool) -> R<()> {
    crate::vcs::worktree::remove(repo, name, force).map(|_| ())
}

pub fn worktree_list(repo: &Path) -> R<Vec<String>> {
    let out = git(repo, &["worktree", "list", "--porcelain"], None)?;
    Ok(out
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(String::from)
        .collect())
}

/// Files changed against `baseline` (default: the worktree's recorded baseline, else HEAD),
/// including untracked files, plus a bounded diff.
pub struct Changes {
    pub baseline: String,
    pub files: Vec<(String, String)>,
    pub diff: String,
    pub truncated: bool,
}

/// The commit a review is measured from: the named revision, else the worktree's recorded
/// baseline, else HEAD.
pub(crate) fn baseline_of(path: &Path, baseline: Option<&str>) -> R<String> {
    match baseline {
        Some(b) => resolve(path, b),
        None => {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            git(
                path,
                &["rev-parse", &format!("refs/seyal/base/{name}")],
                None,
            )
            .or_else(|_| git(path, &["rev-parse", "HEAD"], None))
        }
    }
}

pub fn changes(path: &Path, baseline: Option<&str>) -> R<Changes> {
    let base = baseline_of(path, baseline)?;
    let tree = snapshot_tree(path)?;
    let names = git(path, &["diff", "--name-status", &base, &tree], None)?;
    let files = names
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(s, f)| (f.to_string(), s.to_string()))
        .collect();
    let mut diff = git(path, &["diff", "--no-color", &base, &tree], None)?;
    let truncated = diff.len() > MAX_DIFF;
    if truncated {
        let mut n = MAX_DIFF;
        while !diff.is_char_boundary(n) {
            n -= 1;
        }
        diff.truncate(n);
    }
    Ok(Changes {
        baseline: base,
        files,
        diff,
        truncated,
    })
}

/// A tree of the full working directory (tracked + untracked, honoring ignores), built in a
/// private index so the user's index is untouched.
pub(crate) fn snapshot_tree(path: &Path) -> R<String> {
    let gitdir = PathBuf::from(git(path, &["rev-parse", "--absolute-git-dir"], None)?);
    let idx = gitdir.join(format!("seyal-index-{}", std::process::id()));
    let _ = std::fs::remove_file(&idx);
    let r =
        git(path, &["add", "-A"], Some(&idx)).and_then(|_| git(path, &["write-tree"], Some(&idx)));
    let _ = std::fs::remove_file(&idx);
    r
}

pub fn checkpoint_create(path: &Path, label: &str) -> R<String> {
    checkpoint_create_noted(path, label, "")
}

/// A checkpoint whose commit message also carries `note` (for example the agent and turn it was
/// taken at).
pub fn checkpoint_create_noted(path: &Path, label: &str, note: &str) -> R<String> {
    if !valid(label) {
        return Err("label must be [A-Za-z0-9_-]{1,64}".into());
    }
    let tree = snapshot_tree(path)?;
    let parent = git(path, &["rev-parse", "HEAD"], None)?;
    let commit = git(
        path,
        &[
            "commit-tree",
            &tree,
            "-p",
            &parent,
            "-m",
            &if note.is_empty() {
                format!("seyal checkpoint {label}")
            } else {
                format!("seyal checkpoint {label}\n\n{note}")
            },
        ],
        None,
    )?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let id = format!("{label}-{stamp}");
    git(
        path,
        &["update-ref", &format!("refs/seyal/cp/{id}"), &commit],
        None,
    )?;
    Ok(id)
}

pub fn checkpoint_list(path: &Path) -> R<Vec<String>> {
    let out = git(
        path,
        &[
            "for-each-ref",
            "--format=%(refname:strip=3)",
            "refs/seyal/cp/",
        ],
        None,
    )?;
    Ok(out.lines().map(String::from).collect())
}

/// Restores the working directory to a checkpoint. A safety checkpoint of the current state is
/// taken first and returned, so a restore is itself undoable.
pub fn checkpoint_restore(path: &Path, id: &str) -> R<String> {
    if !valid(id) {
        return Err("invalid id".into());
    }
    let target = git(path, &["rev-parse", &format!("refs/seyal/cp/{id}")], None)
        .map_err(|_| format!("no checkpoint {id}"))?;
    let safety = checkpoint_create(path, "pre-restore")?;
    let current = git(
        path,
        &["rev-parse", &format!("refs/seyal/cp/{safety}")],
        None,
    )?;
    // Files that exist now but not in the target are removed; everything else is rewritten.
    let added = git(
        path,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "--diff-filter=A",
            &target,
            &current,
        ],
        None,
    )?;
    for f in added.lines() {
        let _ = std::fs::remove_file(path.join(f));
    }
    let gitdir = PathBuf::from(git(path, &["rev-parse", "--absolute-git-dir"], None)?);
    let idx = gitdir.join(format!("seyal-restore-{}", std::process::id()));
    let _ = std::fs::remove_file(&idx);
    let r = git(path, &["read-tree", &target], Some(&idx))
        .and_then(|_| git(path, &["checkout-index", "-a", "-f"], Some(&idx)));
    let _ = std::fs::remove_file(&idx);
    r?;
    Ok(safety)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn repo() -> PathBuf {
        let d = crate::test_support::root().join(format!("syv{}-{}", std::process::id(), {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        }));
        let _ = crate::test_support::remove_own(&d);
        fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q", "-b", "main"], None).unwrap();
        fs::write(d.join("a.txt"), "one\n").unwrap();
        git(&d, &["add", "."], None).unwrap();
        git(
            &d,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "init",
            ],
            None,
        )
        .unwrap();
        d
    }

    #[test]
    fn worktree_changes_checkpoint_restore_and_safe_remove() {
        let r = repo();
        let w = worktree_create(&r, "feat", None).unwrap();
        assert!(w.path.exists());
        assert!(
            fs::read_to_string(r.join(".git/info/exclude"))
                .unwrap()
                .contains("/worktrees/")
        );
        assert_eq!(
            git(&r, &["status", "--porcelain"], None).unwrap(),
            "",
            "worktrees dir is ignored"
        );

        fs::write(w.path.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(w.path.join("new.txt"), "n\n").unwrap();
        let c = changes(&w.path, None).unwrap();
        let mut files = c.files.clone();
        files.sort();
        assert_eq!(
            files,
            vec![("a.txt".into(), "M".into()), ("new.txt".into(), "A".into())]
        );
        assert!(c.diff.contains("+two"));

        let cp = checkpoint_create(&w.path, "good").unwrap();
        fs::write(w.path.join("a.txt"), "broken\n").unwrap();
        fs::write(w.path.join("extra.txt"), "x\n").unwrap();
        let safety = checkpoint_restore(&w.path, &cp).unwrap();
        assert_eq!(
            fs::read_to_string(w.path.join("a.txt")).unwrap(),
            "one\ntwo\n"
        );
        assert!(w.path.join("new.txt").exists());
        assert!(
            !w.path.join("extra.txt").exists(),
            "files added after the checkpoint are removed"
        );
        assert!(
            checkpoint_list(&w.path).unwrap().contains(&safety),
            "restore is undoable"
        );
        checkpoint_restore(&w.path, &safety).unwrap();
        assert_eq!(
            fs::read_to_string(w.path.join("a.txt")).unwrap(),
            "broken\n"
        );

        let e = worktree_remove(&r, "feat", false).unwrap_err();
        assert!(e.contains("uncommitted"), "{e}");
        worktree_remove(&r, "feat", true).unwrap();
        assert!(!w.path.exists());
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn restore_removes_renamed_files() {
        let r = repo();
        let w = worktree_create(&r, "rn", None).unwrap();
        let cp = checkpoint_create(&w.path, "base").unwrap();
        git(&w.path, &["mv", "a.txt", "b.txt"], None).unwrap();
        fs::write(w.path.join("c.txt"), "x").unwrap();
        checkpoint_restore(&w.path, &cp).unwrap();
        assert!(w.path.join("a.txt").exists());
        assert!(
            !w.path.join("b.txt").exists(),
            "a renamed file must not survive restore"
        );
        assert!(!w.path.join("c.txt").exists());
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn rejects_bad_names_and_unmerged_commits() {
        let r = repo();
        assert!(worktree_create(&r, "../x", None).is_err());
        let w = worktree_create(&r, "b", None).unwrap();
        fs::write(w.path.join("c.txt"), "c").unwrap();
        git(&w.path, &["add", "."], None).unwrap();
        git(
            &w.path,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "work",
            ],
            None,
        )
        .unwrap();
        assert!(
            worktree_remove(&r, "b", false)
                .unwrap_err()
                .contains("beyond its baseline")
        );
        let _ = crate::test_support::remove_own(r);
    }
}
