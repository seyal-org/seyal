//! What a create that fails guarantees: it undoes only what that attempt made.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::vcs::{
    baseline_of, git,
    worktree::{Create, FAULT, Fault, create, default_path, list, prov_file, remove},
};
use seyal_client::channel::DIR;

/// Where the checkout `name` of `repo` goes by default in this channel.
fn place(repo: &Path, name: &str) -> PathBuf {
    default_path(repo, name, false).unwrap()
}

/// The same, as an argument for git.
fn at(repo: &Path, name: &str) -> String {
    place(repo, name).to_str().unwrap().to_owned()
}

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        FAULT.set(None);
        let _ = crate::test_support::remove_own(&self.0);
    }
}

fn repo(tag: &str) -> Repo {
    let d = crate::test_support::unique_dir(tag).join("repo");
    fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q", "-b", "main"], None).unwrap();
    fs::write(d.join("a.txt"), "one\n").unwrap();
    git(&d, &["add", "."], None).unwrap();
    git(&d, &["commit", "-qm", "init"], None).unwrap();
    Repo(fs::canonicalize(&d).unwrap())
}

fn want<'a>(name: &'a str) -> Create<'a> {
    Create {
        name,
        base: None,
        branch: None,
        path: None,
        group: None,
        by: None,
    }
}

fn record(r: &Path, name: &str) -> Option<Vec<u8>> {
    fs::read(prov_file(&r.join(".git"), name)).ok()
}

fn has_ref(r: &Path, name: &str) -> bool {
    git(r, &["show-ref", "--verify", "--quiet", name], None).is_ok()
}

/// Nothing of a create called `name` is left: no record, checkout, branch or baseline.
fn assert_nothing_left(r: &Path, name: &str) {
    assert_eq!(record(r, name), None, "record left behind");
    assert!(!place(r, name).exists(), "checkout left");
    assert!(
        !has_ref(r, &format!("refs/heads/{DIR}/{name}")),
        "branch left behind"
    );
    assert!(
        !has_ref(r, &format!("refs/{DIR}/base/{name}")),
        "baseline left behind"
    );
}

#[test]
fn a_second_create_leaves_the_first_checkout_and_record_as_they_were() {
    let r = repo("wt-twice");
    let made = create(&r.0, &want("feat")).unwrap();
    fs::write(made.path.join("a.txt"), "uncommitted\n").unwrap();
    fs::write(made.path.join("new.txt"), "n\n").unwrap();
    let before = record(&r.0, "feat").unwrap();
    assert!(create(&r.0, &want("feat")).is_err());
    assert_eq!(
        fs::read_to_string(made.path.join("a.txt")).ok().as_deref(),
        Some("uncommitted\n")
    );
    assert!(made.path.join("new.txt").exists());
    assert_eq!(record(&r.0, "feat"), Some(before));
}

#[test]
fn a_create_over_existing_content_leaves_it_and_no_record_or_branch() {
    let r = repo("wt-occupied");
    let mine = place(&r.0, "mine");
    fs::create_dir_all(&mine).unwrap();
    fs::write(mine.join("keep.txt"), "k\n").unwrap();
    assert!(create(&r.0, &want("mine")).is_err());
    assert_eq!(fs::read_to_string(mine.join("keep.txt")).unwrap(), "k\n");
    assert_eq!(record(&r.0, "mine"), None);
    assert!(!has_ref(&r.0, &format!("refs/heads/{DIR}/mine")));

    // A link at the default path: what it points at is untouched.
    let target = r.0.parent().unwrap().join("target");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("keep.txt"), "k\n").unwrap();
    std::os::unix::fs::symlink(&target, place(&r.0, "linked")).unwrap();
    assert!(create(&r.0, &want("linked")).is_err());
    assert_eq!(fs::read_to_string(target.join("keep.txt")).unwrap(), "k\n");
    assert!(place(&r.0, "linked").is_symlink());
    assert_eq!(record(&r.0, "linked"), None);

    // An empty folder is usable, as before.
    fs::create_dir_all(place(&r.0, "empty")).unwrap();
    create(&r.0, &want("empty")).unwrap();
}

#[test]
fn a_failed_add_keeps_an_existing_branch_and_drops_a_new_one() {
    let r = repo("wt-branches");
    let afile = r.0.parent().unwrap().join("afile");
    fs::write(&afile, "x").unwrap();
    let bad = afile.join("wt");
    git(&r.0, &["branch", "topic"], None).unwrap();
    let mut c = want("onexisting");
    c.path = bad.to_str();
    c.branch = Some("topic");
    assert!(create(&r.0, &c).is_err());
    assert!(has_ref(&r.0, "refs/heads/topic"));

    let mut c = want("fresh");
    c.path = bad.to_str();
    c.base = Some("HEAD");
    assert!(create(&r.0, &c).is_err());
    assert_nothing_left(&r.0, "fresh");
    let mut c = want("fresh");
    c.base = Some("HEAD");
    create(&r.0, &c).expect("a retry is not blocked by the failed attempt");
}

#[test]
fn a_baseline_that_cannot_be_recorded_undoes_the_checkout_and_allows_a_retry() {
    let r = repo("wt-baseref");
    // A ref below the baseline's name makes the baseline impossible to write.
    git(
        &r.0,
        &["update-ref", &format!("refs/{DIR}/base/feat/x"), "HEAD"],
        None,
    )
    .unwrap();
    let mut c = want("feat");
    c.base = Some("HEAD");
    assert!(create(&r.0, &c).is_err());
    assert_nothing_left(&r.0, "feat");
    git(
        &r.0,
        &["update-ref", "-d", &format!("refs/{DIR}/base/feat/x")],
        None,
    )
    .unwrap();
    create(&r.0, &c).unwrap();
}

#[test]
fn a_record_that_cannot_be_written_undoes_the_checkout_and_allows_a_retry() {
    let r = repo("wt-finalrec");
    FAULT.set(Some(Fault::FinalRecord));
    assert!(create(&r.0, &want("feat")).is_err());
    assert_nothing_left(&r.0, "feat");
    FAULT.set(None);
    create(&r.0, &want("feat")).unwrap();
}

#[test]
fn a_checkout_left_by_a_stopped_add_stays_removable() {
    let r = repo("wt-stopped");
    FAULT.set(Some(Fault::AddStopped));
    assert!(create(&r.0, &want("feat")).is_err());
    FAULT.set(None);
    // Kept, with its record, until the person removes it: nothing is force-removed for them.
    let path = place(&r.0, "feat");
    assert!(path.join("a.txt").exists());
    assert!(record(&r.0, "feat").is_some());
    // As git leaves it when stopped mid-add.
    git(
        &r.0,
        &[
            "worktree",
            "lock",
            "--reason",
            "initializing",
            &at(&r.0, "feat"),
        ],
        None,
    )
    .unwrap();
    assert!(create(&r.0, &want("feat")).is_err());
    assert!(path.join("a.txt").exists());
    remove(&r.0, "feat", true).unwrap();
    assert!(!path.exists());
    create(&r.0, &want("feat")).unwrap();
}

#[test]
fn a_record_whose_checkout_is_gone_does_not_block_a_create() {
    let r = repo("wt-stale");
    let made = create(&r.0, &want("feat")).unwrap();
    git(&r.0, &["worktree", "remove", &at(&r.0, "feat")], None).unwrap();
    create(&r.0, &want("feat")).expect("the branch is used as it is");
    assert!(made.path.join("a.txt").exists());
}

#[test]
fn concurrent_creates_of_one_name_leave_exactly_one_whole_worktree() {
    for round in 0..8 {
        let r = repo("wt-race");
        let made: Vec<bool> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..4)
                .map(|_| s.spawn(|| create(&r.0, &want("feat")).is_ok()))
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(
            made.iter().filter(|ok| **ok).count(),
            1,
            "round {round}: {made:?}"
        );
        assert!(place(&r.0, "feat").join("a.txt").exists(), "round {round}");
        let rec = record(&r.0, "feat").expect("the record of the winner");
        assert!(!String::from_utf8_lossy(&rec).contains("incomplete"));
        assert!(has_ref(&r.0, &format!("refs/{DIR}/base/feat")));
    }
}

fn provenance(r: &Path, i: usize) -> serde_json::Value {
    list(r, &[]).unwrap()["worktrees"][i]["provenance"].clone()
}

#[test]
fn the_record_of_a_checkout_removed_with_git_does_not_answer_for_its_successor() {
    let r = repo("wt-successor");
    let at = r.0.parent().unwrap().join("feat");
    let mut c = want("a-old");
    c.path = at.to_str();
    create(&r.0, &c).unwrap();
    let old = record(&r.0, "a-old").unwrap();
    git(&r.0, &["worktree", "remove", at.to_str().unwrap()], None).unwrap();
    git(&r.0, &["commit", "-qm", "two", "--allow-empty"], None).unwrap();
    c.name = "feat";
    let made = create(&r.0, &c).unwrap();
    assert_eq!(provenance(&r.0, 1)["name"], "feat");
    assert_eq!(baseline_of(&at, None).unwrap(), made.baseline);
    assert_eq!(record(&r.0, "a-old"), None, "the stale record is dropped");
    // One left by an earlier version: the newest record of the path answers.
    fs::write(prov_file(&r.0.join(".git"), "a-old"), old).unwrap();
    assert_eq!(provenance(&r.0, 1)["name"], "feat");
}

#[test]
fn a_nested_checkout_that_is_gone_does_not_block_removing_the_outer_one() {
    let r = repo("wt-nested");
    let outer = create(&r.0, &want("outer")).unwrap();
    let inner = create(&outer.path, &want("inner")).unwrap();
    assert!(remove(&r.0, "outer", true).is_err(), "it is still there");
    crate::test_support::remove_own(&inner.path).unwrap();
    remove(&r.0, "outer", true).unwrap();
}

/// A folder below the checkout asks for the same baseline as the checkout itself.
#[test]
fn a_baseline_asked_from_a_folder_inside_is_the_checkouts() {
    let r = repo("wt-inside");
    let made = create(&r.0, &want("feat")).unwrap();
    fs::create_dir(made.path.join("src")).unwrap();
    fs::write(made.path.join("src/new.rs"), "n\n").unwrap();
    git(&made.path, &["add", "."], None).unwrap();
    git(&made.path, &["commit", "-qm", "work"], None).unwrap();
    let from = made.path.join("src");
    assert_eq!(baseline_of(&from, None).unwrap(), made.baseline);
}

/// A checkout the person made on a branch Seyal once used is theirs.
#[test]
fn a_persons_own_checkout_of_a_former_branch_takes_no_record() {
    let r = repo("wt-theirs");
    let made = create(&r.0, &want("feat")).unwrap();
    crate::test_support::remove_own(&made.path).unwrap();
    git(&r.0, &["worktree", "prune"], None).unwrap();
    git(&r.0, &["worktree", "add", "-q", "mine", &made.branch], None).unwrap();
    assert!(provenance(&r.0, 1).is_null());
}

fn nest_foreign_checkout(outer: &Path, foreign: &Path) -> PathBuf {
    let inner = outer.join("worktrees/foreign");
    fs::create_dir_all(inner.parent().unwrap()).unwrap();
    git(
        foreign,
        &["worktree", "add", "--detach", inner.to_str().unwrap()],
        None,
    )
    .unwrap();
    fs::write(inner.join("saved.txt"), "unfinished work").unwrap();
    inner
}

#[test]
fn worktree_remove_protects_a_nested_checkout_from_another_repository() {
    let outer = repo("wt-remove-outer");
    let foreign = repo("wt-remove-foreign");
    let made = create(&outer.0, &want("outer")).unwrap();
    let inner = nest_foreign_checkout(&made.path, &foreign.0);
    for force in [false, true] {
        let error = remove(&outer.0, "outer", force).unwrap_err();
        assert!(error.starts_with("nested_worktree:"), "{error}");
        assert_eq!(
            fs::read_to_string(inner.join("saved.txt")).unwrap(),
            "unfinished work"
        );
    }
    git(
        &foreign.0,
        &["worktree", "remove", "--force", inner.to_str().unwrap()],
        None,
    )
    .unwrap();
    remove(&outer.0, "outer", false).unwrap();
    assert!(!made.path.exists());
}

#[test]
fn rollback_keeps_an_unfinished_checkout_containing_another_repositories_worktree() {
    let outer = repo("wt-undo-outer");
    let foreign = repo("wt-undo-foreign");
    let made = create(&outer.0, &want("outer")).unwrap();
    let inner = nest_foreign_checkout(&made.path, &foreign.0);
    let record_path = prov_file(&outer.0.join(".git"), "outer");
    let before = fs::read(&record_path).unwrap();
    let attempt = super::Attempt {
        top: &outer.0,
        path: &made.path,
        branch: &made.branch,
        record: record_path.clone(),
        base_ref: format!("refs/{DIR}/base/outer"),
        previous_record: None,
        previous_base: None,
        was_registered: false,
        was_empty_dir: false,
        new_branch: Some(made.baseline.clone()),
        added: true,
        new_base: Some(made.baseline),
    };
    let reason = attempt.undo("outer", "create failed".into());
    assert!(reason.contains("nested_worktree"), "{reason}");
    assert_eq!(
        fs::read_to_string(inner.join("saved.txt")).unwrap(),
        "unfinished work"
    );
    assert_eq!(fs::read(record_path).unwrap(), before);
    assert!(has_ref(&outer.0, &format!("refs/heads/{DIR}/outer")));
}
