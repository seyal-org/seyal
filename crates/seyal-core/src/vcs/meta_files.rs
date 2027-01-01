//! Git facts read from the repository's files, with no program started. A report from an agent
//! is handled on a thread that must not run Git; these are the bounded readers it may use.

use std::path::{Path, PathBuf};

/// A ref file and a pointer are a line; `packed-refs` lists every ref, so it gets more room.
const REF_CAP: u64 = 4096;
const PACKED_CAP: u64 = 4 << 20;

fn oid_text(text: &str) -> Option<String> {
    let text = text.trim();
    (matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| text.to_owned())
}

fn ref_name(name: &str) -> bool {
    name.starts_with("refs/")
        && name.len() <= 512
        && name
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.chars().any(char::is_control))
}

/// The directory that holds the refs: the git directory itself, or the common one of a linked
/// worktree.
pub(crate) fn common_git_dir(git_dir: &Path) -> Option<PathBuf> {
    match crate::private::read_regular(&git_dir.join("commondir"), REF_CAP) {
        Some(bytes) => Some(git_dir.join(String::from_utf8(bytes).ok()?.trim_end())),
        None => Some(git_dir.to_path_buf()),
    }
}

/// The object a ref names, from its loose file or from `packed-refs`. `None` for a symbolic ref
/// or anything unreadable.
pub(crate) fn resolve_ref(common: &Path, name: &str) -> Option<String> {
    if !ref_name(name) {
        return None;
    }
    if let Some(bytes) = crate::private::read_regular(&common.join(name), REF_CAP) {
        return oid_text(&String::from_utf8(bytes).ok()?);
    }
    let packed = String::from_utf8(crate::private::read_regular(
        &common.join("packed-refs"),
        PACKED_CAP,
    )?)
    .ok()?;
    packed
        .lines()
        .filter(|line| !line.starts_with(['#', '^']))
        .filter_map(|line| line.split_once(' '))
        .find(|(_, refname)| *refname == name)
        .and_then(|(oid, _)| oid_text(oid))
}

/// The commit `HEAD` of a checkout names.
pub(crate) fn head_oid(root: &Path) -> Option<String> {
    let git_dir = super::checkout_git_dir(root)?;
    let head = super::read_head(&git_dir.join("HEAD"))?;
    match head.trim().strip_prefix("ref: ") {
        Some(name) => resolve_ref(&common_git_dir(&git_dir)?, name),
        None => oid_text(&head),
    }
}

/// The baseline a review compares against: the one recorded for a worktree Seyal made, else
/// `HEAD`. Same answer as `vcs::baseline_of` without a baseline argument.
pub(crate) fn baseline(root: &Path) -> Option<String> {
    super::worktree::recorded_baseline_files(root).or_else(|| head_oid(root))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn head_and_baseline_match_git_for_loose_packed_and_linked_checkouts() {
        let dir = crate::test_support::unique_dir("meta-files")
            .canonicalize()
            .unwrap();
        git(&dir, &["init", "-q"]);
        git(&dir, &["commit", "-qm", "one", "--allow-empty"]);
        let head = git(&dir, &["rev-parse", "HEAD"]);
        assert_eq!(head_oid(&dir), Some(head.clone()));
        assert_eq!(baseline(&dir), Some(head.clone()));
        git(&dir, &["pack-refs", "--all"]);
        assert_eq!(head_oid(&dir), Some(head.clone()));
        let linked = dir.join("linked");
        git(
            &dir,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "topic",
                linked.to_str().unwrap(),
            ],
        );
        git(&linked, &["commit", "-qm", "two", "--allow-empty"]);
        assert_eq!(
            head_oid(&linked),
            Some(git(&linked, &["rev-parse", "HEAD"]))
        );
        assert_ne!(head_oid(&linked), head_oid(&dir));
        assert_eq!(resolve_ref(&dir.join(".git"), "refs/heads/../x"), None);
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/nothing\n").unwrap();
        assert_eq!(head_oid(&dir), None);
    }
}
