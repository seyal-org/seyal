//! What a snapshot holds: the bytes in the working tree of every tracked file and of every
//! untracked file that is not ignored, whatever the index has been told to assume. The person's
//! index is only read.

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::{checkpoint_create, git, snapshot_tree, worktree};

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = crate::test_support::remove_own(&self.0);
    }
}

fn repo(tag: &str) -> Repo {
    let d = crate::test_support::unique_dir(tag);
    git(&d, &["init", "-q", "-b", "main"], None).unwrap();
    for f in ["a.txt", "b.txt", "in/c.txt", "out/d.txt"] {
        fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
        fs::write(d.join(f), format!("{f} one\n")).unwrap();
    }
    commit(&d);
    Repo(fs::canonicalize(&d).unwrap())
}

fn commit(d: &Path) {
    git(d, &["add", "-A"], None).unwrap();
    git(d, &["commit", "-qm", "c"], None).unwrap();
}

/// `path`'s content in a snapshot taken now, `None` when the snapshot does not hold it.
fn held(r: &Path, path: &str) -> Option<String> {
    let tree = snapshot_tree(r).unwrap();
    git(r, &["cat-file", "blob", &format!("{tree}:{path}")], None).ok()
}

fn read(r: &Path, f: &str) -> Option<String> {
    fs::read_to_string(r.join(f)).ok()
}

fn index(r: &Path) -> Vec<u8> {
    fs::read(r.join(".git/index")).unwrap()
}

fn flags(r: &Path) -> String {
    git(r, &["ls-files", "-v", "-s"], None).unwrap()
}

/// Checkpoint, change `f`, restore: `f` is back, and the person's index is as it was.
fn round_trip(r: &Path, f: &str) {
    let want = read(r, f).unwrap();
    let before = index(r);
    let cp = checkpoint_create(r, "rt").unwrap();
    fs::write(r.join(f), "changed after the checkpoint\n").unwrap();
    let (_, verified, failed) = worktree::restore_checked(r, &cp, &[]).unwrap();
    assert!(verified && failed.is_empty(), "{verified} {failed:?}");
    assert_eq!(read(r, f), Some(want));
    assert_eq!(index(r), before, "the index was written");
}

#[test]
fn edits_to_files_assumed_unchanged_are_held_and_restored() {
    let r = repo("snap-assume");
    git(
        &r.0,
        &["update-index", "--assume-unchanged", "a.txt", "b.txt"],
        None,
    )
    .unwrap();
    fs::write(r.0.join("a.txt"), "edited\n").unwrap();
    fs::remove_file(r.0.join("b.txt")).unwrap();
    let before = (index(&r.0), flags(&r.0));
    assert_eq!(held(&r.0, "a.txt").as_deref(), Some("edited"));
    assert_eq!(held(&r.0, "b.txt"), None, "a deletion is held as one");
    assert_eq!((index(&r.0), flags(&r.0)), before);
    round_trip(&r.0, "a.txt");
}

#[test]
fn skipped_files_keep_their_entry_when_absent_and_their_bytes_when_present() {
    let r = repo("snap-skip");
    git(
        &r.0,
        &["update-index", "--skip-worktree", "a.txt", "b.txt"],
        None,
    )
    .unwrap();
    fs::write(r.0.join("a.txt"), "local\n").unwrap();
    fs::remove_file(r.0.join("b.txt")).unwrap();
    assert_eq!(held(&r.0, "a.txt").as_deref(), Some("local"));
    assert_eq!(held(&r.0, "b.txt").as_deref(), Some("b.txt one"));
    round_trip(&r.0, "a.txt");
    assert_eq!(
        read(&r.0, "b.txt"),
        None,
        "restore materialised a skipped file"
    );
}

#[test]
fn a_sparse_checkout_is_held_whole_and_restored_without_filling_it() {
    for sparse_index in ["--no-sparse-index", "--sparse-index"] {
        let r = repo("snap-sparse");
        git(
            &r.0,
            &["sparse-checkout", "set", "--cone", sparse_index, "in"],
            None,
        )
        .unwrap();
        assert!(!r.0.join("out").exists());
        fs::write(r.0.join("in/c.txt"), "edited\n").unwrap();
        fs::write(r.0.join("in/new.txt"), "new\n").unwrap();
        assert_eq!(held(&r.0, "out/d.txt").as_deref(), Some("out/d.txt one"));
        assert_eq!(held(&r.0, "in/c.txt").as_deref(), Some("edited"));
        assert_eq!(held(&r.0, "in/new.txt").as_deref(), Some("new"));
        round_trip(&r.0, "in/c.txt");
        assert!(
            !r.0.join("out").exists(),
            "{sparse_index}: restore filled it"
        );
        // A file the person put outside the checked-out folders is real work too.
        fs::create_dir_all(r.0.join("out")).unwrap();
        fs::write(r.0.join("out/d.txt"), "put back and edited\n").unwrap();
        fs::write(r.0.join("out/extra.txt"), "extra\n").unwrap();
        assert_eq!(
            held(&r.0, "out/d.txt").as_deref(),
            Some("put back and edited")
        );
        assert_eq!(held(&r.0, "out/extra.txt").as_deref(), Some("extra"));
    }
}

#[test]
fn tracked_but_ignored_files_are_held_and_restored_once_allowed() {
    let r = repo("snap-ignored");
    fs::write(r.0.join(".gitignore"), "a.txt\n").unwrap();
    commit(&r.0);
    fs::write(r.0.join("a.txt"), "edited\n").unwrap();
    assert_eq!(held(&r.0, "a.txt").as_deref(), Some("edited"));
    let cp = checkpoint_create(&r.0, "ig").unwrap();
    fs::write(r.0.join("a.txt"), "later\n").unwrap();
    assert!(worktree::restore_checked(&r.0, &cp, &[]).is_err());
    let (_, verified, _) = worktree::restore_checked(&r.0, &cp, &["a.txt".into()]).unwrap();
    assert!(verified);
    assert_eq!(read(&r.0, "a.txt").as_deref(), Some("edited\n"));
}

#[test]
fn intended_additions_and_unmerged_files_are_held_as_they_are_on_disk() {
    let r = repo("snap-ita");
    fs::write(r.0.join("later.txt"), "later\n").unwrap();
    git(&r.0, &["add", "-N", "later.txt"], None).unwrap();
    assert_eq!(held(&r.0, "later.txt").as_deref(), Some("later"));
    round_trip(&r.0, "later.txt");
    fs::remove_file(r.0.join("later.txt")).unwrap();
    assert_eq!(held(&r.0, "later.txt"), None);

    git(&r.0, &["checkout", "-qb", "side"], None).unwrap();
    fs::write(r.0.join("a.txt"), "side\n").unwrap();
    commit(&r.0);
    git(&r.0, &["checkout", "-q", "main"], None).unwrap();
    fs::write(r.0.join("a.txt"), "main\n").unwrap();
    commit(&r.0);
    assert!(git(&r.0, &["merge", "side"], None).is_err());
    let before = flags(&r.0);
    let on_disk = read(&r.0, "a.txt").unwrap();
    assert!(on_disk.contains("<<<<<<<"));
    assert_eq!(held(&r.0, "a.txt"), Some(on_disk.trim_end().to_string()));
    round_trip(&r.0, "a.txt");
    assert_eq!(flags(&r.0), before, "the conflict is still recorded");
}

#[test]
fn a_split_index_and_cached_states_are_read_without_changing_the_repository() {
    let r = repo("snap-split");
    git(&r.0, &["config", "core.splitIndex", "true"], None).unwrap();
    git(&r.0, &["config", "core.untrackedCache", "true"], None).unwrap();
    git(&r.0, &["config", "core.ignoreStat", "true"], None).unwrap();
    git(&r.0, &["update-index", "--split-index"], None).unwrap();
    git(&r.0, &["status"], None).unwrap();
    let shared = || {
        let mut v: Vec<_> = fs::read_dir(r.0.join(".git"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with("sharedindex."))
            .collect();
        v.sort();
        v
    };
    assert!(!shared().is_empty());
    let before = (index(&r.0), shared());
    fs::write(r.0.join("a.txt"), "edited\n").unwrap();
    fs::write(r.0.join("in/new.txt"), "new\n").unwrap();
    assert_eq!(held(&r.0, "a.txt").as_deref(), Some("edited"));
    assert_eq!(held(&r.0, "in/new.txt").as_deref(), Some("new"));
    assert_eq!((index(&r.0), shared()), before);
}

/// A same-size edit within the timestamp granularity of the last index write is still seen.
#[test]
fn an_edit_as_old_as_the_index_is_still_seen() {
    let r = repo("snap-racy");
    git(&r.0, &["config", "core.trustctime", "false"], None).unwrap();
    git(&r.0, &["config", "core.checkStat", "minimal"], None).unwrap();
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let stamp = |p: &Path| {
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap()
    };
    fs::write(r.0.join("a.txt"), "first\n").unwrap();
    stamp(&r.0.join("a.txt"));
    git(&r.0, &["add", "a.txt"], None).unwrap();
    stamp(&r.0.join(".git/index"));
    fs::write(r.0.join("a.txt"), "other\n").unwrap();
    stamp(&r.0.join("a.txt"));
    assert_eq!(held(&r.0, "a.txt").as_deref(), Some("other"));
}

/// A repository's own content filter is not run, so what is held, and what a restore writes back,
/// is the text of the file as it stands in the working tree.
#[test]
fn files_under_a_local_filter_are_held_and_restored_as_they_are() {
    let r = repo("snap-filter");
    for k in ["clean", "smudge"] {
        git(
            &r.0,
            &["config", &format!("filter.rot.{k}"), "tr a-z n-za-m"],
            None,
        )
        .unwrap();
    }
    fs::write(r.0.join(".gitattributes"), "*.sec filter=rot\n").unwrap();
    // As the person's own git would have committed it: the filtered form.
    fs::write(r.0.join("k.sec"), "uryyb\n").unwrap();
    commit(&r.0);
    fs::write(r.0.join("k.sec"), "hello\n").unwrap();
    assert_eq!(held(&r.0, "k.sec").as_deref(), Some("hello"));
    round_trip(&r.0, "k.sec");
}

#[test]
fn unusual_names_and_ignored_tracked_entries_are_held_literally() {
    let r = repo("snap-names");
    let names = [":colon", "st*r", "[br]", "-dash", "sp ace", "new\nline"];
    for n in names {
        fs::write(r.0.join(n), "one\n").unwrap();
    }
    commit(&r.0);
    fs::write(r.0.join(".gitignore"), "*\n").unwrap();
    for n in names {
        fs::write(r.0.join(n), "two\n").unwrap();
    }
    for n in names {
        assert_eq!(held(&r.0, n).as_deref(), Some("two"), "{n:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_utf8_is_held() {
    use std::os::unix::ffi::OsStrExt;
    let r = repo("snap-bytes");
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
    fs::write(r.0.join(name), "one\n").unwrap();
    commit(&r.0);
    fs::write(r.0.join(".gitignore"), "caf*\n").unwrap();
    let before = snapshot_tree(&r.0).unwrap();
    fs::write(r.0.join(name), "two, longer\n").unwrap();
    let after = snapshot_tree(&r.0).unwrap();
    assert_ne!(before, after);
    let listed = git(&r.0, &["ls-tree", "--name-only", &after], None).unwrap();
    assert!(listed.contains(r"caf\351.txt"), "{listed}");
}

/// Entries that are tracked and ignored, but no longer what they were: nothing else below an
/// ignored folder comes in with them, and nothing is read through a link.
#[test]
fn replaced_ignored_entries_bring_nothing_else_with_them() {
    let r = repo("snap-replaced");
    fs::write(r.0.join(".gitignore"), "a.txt\nin\n").unwrap();
    commit(&r.0);
    let elsewhere = crate::test_support::unique_dir("snap-elsewhere");
    fs::write(elsewhere.join("c.txt"), "not ours\n").unwrap();
    fs::remove_file(r.0.join("a.txt")).unwrap();
    fs::create_dir(r.0.join("a.txt")).unwrap();
    fs::write(r.0.join("a.txt/inside"), "ignored\n").unwrap();
    fs::remove_dir_all(r.0.join("in")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, r.0.join("in")).unwrap();
    assert_eq!(held(&r.0, "a.txt/inside"), None);
    assert_eq!(held(&r.0, "in/c.txt"), None);
    let _ = crate::test_support::remove_own(&elsewhere);
}

#[test]
fn a_submodule_is_held_whether_or_not_it_is_initialised() {
    let r = repo("snap-sub");
    let sub = r.0.join("sub");
    fs::create_dir(&sub).unwrap();
    git(&sub, &["init", "-q"], None).unwrap();
    fs::write(sub.join("s"), "s\n").unwrap();
    commit(&sub);
    commit(&r.0);
    let entry = |r: &Path| {
        let tree = snapshot_tree(r).unwrap();
        git(r, &["ls-tree", &tree, "sub"], None).unwrap()
    };
    let initialised = entry(&r.0);
    assert!(initialised.starts_with("160000"), "{initialised}");
    fs::remove_dir_all(&sub).unwrap();
    fs::create_dir(&sub).unwrap();
    assert_eq!(entry(&r.0), initialised, "not initialised is not deleted");
    fs::remove_dir(&sub).unwrap();
    assert_eq!(entry(&r.0), "", "removed is deleted");
}

/// A file the checkout leaves out stays out, even where the checkpoint holds other content.
#[test]
fn a_restore_never_writes_a_file_the_checkout_leaves_out() {
    let r = repo("snap-outside");
    let cp = checkpoint_create(&r.0, "before").unwrap();
    fs::write(r.0.join("out/d.txt"), "committed later\n").unwrap();
    commit(&r.0);
    git(&r.0, &["sparse-checkout", "set", "--cone", "in"], None).unwrap();
    fs::write(r.0.join("in/c.txt"), "edited\n").unwrap();
    let pv = worktree::restore_preview(&r.0, &cp).unwrap();
    assert_eq!(
        (pv.write, pv.remove),
        (vec!["in/c.txt".to_string()], vec![])
    );
    let (_, verified, failed) = worktree::restore_checked(&r.0, &cp, &[]).unwrap();
    assert!(verified && failed.is_empty(), "{verified} {failed:?}");
    assert!(!r.0.join("out").exists());
    assert_eq!(read(&r.0, "in/c.txt").as_deref(), Some("in/c.txt one\n"));
}

/// Every changed file is examined and restored, however many there are; one ignored file among
/// them is still found.
#[test]
fn a_restore_of_very_many_files_examines_all_of_them() {
    let r = repo("snap-many");
    fs::create_dir(r.0.join("d")).unwrap();
    for i in 0..2300 {
        fs::write(r.0.join(format!("d/{i:04}")), "one\n").unwrap();
    }
    commit(&r.0);
    let cp = checkpoint_create(&r.0, "many").unwrap();
    for i in 0..2300 {
        fs::write(r.0.join(format!("d/{i:04}")), "changed content\n").unwrap();
    }
    git(&r.0, &["rm", "-q", "--cached", "d/2222"], None).unwrap();
    fs::write(r.0.join(".gitignore"), "d/2222\n").unwrap();
    let pv = worktree::restore_preview(&r.0, &cp).unwrap();
    assert_eq!(pv.excluded_conflicts, ["d/2222"]);
    // The ignored file ends up untracked, so only the writes are checked, not the tree.
    let (_, _, failed) = worktree::restore_checked(&r.0, &cp, &["d/2222".into()]).unwrap();
    assert!(failed.is_empty(), "{failed:?}");
    for i in [0, 1999, 2000, 2299] {
        assert_eq!(read(&r.0, &format!("d/{i:04}")).as_deref(), Some("one\n"));
    }
}

#[test]
fn a_symbolic_link_head_names_its_branch() {
    let r = repo("snap-head");
    let head = r.0.join(".git/HEAD");
    fs::remove_file(&head).unwrap();
    std::os::unix::fs::symlink("refs/heads/main", &head).unwrap();
    assert_eq!(
        super::repo_of(&r.0).map(|(_, b)| b).as_deref(),
        Some("main")
    );
    fs::remove_file(&head).unwrap();
    std::os::unix::fs::symlink("/dev/zero", &head).unwrap();
    assert_eq!(super::repo_of(&r.0), None);
}
