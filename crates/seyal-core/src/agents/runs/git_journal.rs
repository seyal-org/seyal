//! Durable intent for multi-repository private run-ref updates. Git can transact one common
//! directory at a time, so the private run record carries the original projection and bounded
//! proposal until every ref update and the final projection are durable.

use std::{collections::BTreeMap, io, path::PathBuf};

use super::{git::Link, record::Record};
use crate::{runs_io, runtime::Runtime, sync::LockExt, vcs::run_refs};

type Refs = BTreeMap<String, String>;
type Groups = BTreeMap<PathBuf, Refs>;

fn groups(links: &[Link]) -> io::Result<Groups> {
    let mut groups = Groups::new();
    for (i, link) in links.iter().enumerate() {
        let Some(anchor) = &link.anchor else { continue };
        // The checkout may legitimately be gone after archival. Its private common Git
        // directory identity is the authority for these refs; live scans separately verify
        // each checkout before deriving a proposal.
        anchor.verify_common()?;
        groups
            .entry(anchor.common.clone())
            .or_default()
            .extend(anchor.refs(i));
    }
    Ok(groups)
}

fn change(id: &str, before: &[Link], after: &[Link]) -> io::Result<()> {
    let old = groups(before)?;
    let new = groups(after)?;
    let empty = Refs::new();
    for path in old
        .keys()
        .chain(new.keys().filter(|key| !old.contains_key(*key)))
    {
        run_refs::change(
            path,
            id,
            old.get(path).unwrap_or(&empty),
            new.get(path).unwrap_or(&empty),
        )?;
    }
    Ok(())
}

fn rollback(id: &str, original: &[Link], proposed: &[Link]) -> io::Result<()> {
    let old = groups(original)?;
    let next = groups(proposed)?;
    let empty = Refs::new();
    let mut first_error = None;
    for path in old
        .keys()
        .chain(next.keys().filter(|key| !old.contains_key(*key)))
    {
        let before = old.get(path).unwrap_or(&empty);
        let after = next.get(path).unwrap_or(&empty);
        // Within a repository update-ref is atomic. A no-op CAS verifies that this whole
        // repository is still at the original state; otherwise only the exact proposal may
        // be rolled back. Missing or displaced refs fail closed and remain journaled.
        let absent = after
            .iter()
            .filter(|(name, _)| !before.contains_key(*name))
            .map(|(name, oid)| (name.clone(), oid.len()))
            .collect::<RefsAbsent>();
        let original_still_present = run_refs::verify(path, id, before, &absent).is_ok();
        if !original_still_present
            && let Err(error) = run_refs::change(path, id, after, before)
            && first_error.is_none()
        {
            first_error = Some(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Confirm every expected private link before evidence is presented as final.
pub(super) fn verify(row: &Record) -> io::Result<()> {
    for (common, refs) in groups(&row.worktrees)? {
        run_refs::verify(&common, &row.run_id, &refs, &RefsAbsent::new())?;
    }
    Ok(())
}

type RefsAbsent = BTreeMap<String, usize>;

/// Commit one proposal while the caller holds the shared runs writer fence.
pub(super) fn publish(
    root: &std::path::Path,
    original: &Record,
    proposed: &Record,
) -> io::Result<PublishState> {
    let mut intent = original.clone();
    intent.pending_git = Some(proposed.worktrees.clone());
    if let Err(error) = super::store::save(root, &intent) {
        if crate::private::written_not_durable(&error) {
            return Ok(PublishState::Unresolved(
                "Git transaction journal durability is uncertain".into(),
            ));
        }
        return Err(error);
    }

    if let Err(cause) = change(&original.run_id, &original.worktrees, &proposed.worktrees) {
        if rollback(&original.run_id, &original.worktrees, &proposed.worktrees).is_ok() {
            let mut cleared = original.clone();
            cleared.pending_git = None;
            if super::store::save(root, &cleared).is_err() {
                return Ok(PublishState::Unresolved(
                    "Git transaction journal could not be cleared".into(),
                ));
            }
            return Err(cause);
        }
        return Ok(PublishState::Unresolved(
            "Git ref update needs recovery".into(),
        ));
    }

    let mut committed = proposed.clone();
    committed.pending_git = None;
    match super::store::save(root, &committed) {
        Ok(()) => Ok(PublishState::Committed(committed)),
        Err(error) if crate::private::written_not_durable(&error) => {
            // The proposed record has already replaced the journal. Its matching refs are in
            // place; rolling them back would split the two durable representations.
            Ok(PublishState::CommittedUncertain(
                committed,
                error.to_string(),
            ))
        }
        Err(error) => {
            if rollback(&original.run_id, &original.worktrees, &proposed.worktrees).is_ok() {
                let mut cleared = original.clone();
                cleared.pending_git = None;
                if super::store::save(root, &cleared).is_err() {
                    return Ok(PublishState::Unresolved(
                        "Git transaction journal could not be cleared".into(),
                    ));
                }
                Err(error)
            } else {
                Ok(PublishState::Unresolved(
                    "Git ref rollback needs recovery".into(),
                ))
            }
        }
    }
}

pub(super) enum PublishState {
    Committed(Record),
    CommittedUncertain(Record, String),
    Unresolved(String),
}

/// Persist deletion intent before removing refs. The caller removes the record after this
/// returns; a crash in between is recovered by restoring the original refs.
pub(super) fn prepare_delete(root: &std::path::Path, row: &Record) -> io::Result<()> {
    let mut intent = row.clone();
    intent.pending_git = Some(Vec::new());
    super::store::save(root, &intent)
}

pub(super) fn delete_refs(row: &Record) -> io::Result<()> {
    match change(&row.run_id, &row.worktrees, &[]) {
        Ok(()) => Ok(()),
        Err(error) => {
            if rollback(&row.run_id, &row.worktrees, &[]).is_err() {
                return Err(io::Error::other(
                    "private refs need recovery after deletion failed",
                ));
            }
            Err(error)
        }
    }
}

/// Roll a pending operation back before the row enters the in-memory registry. No registry
/// lock is held here. An unresolved record remains blocked and visible for explicit recovery.
pub(super) fn recover(root: &std::path::Path, row: &mut Record) -> io::Result<bool> {
    let Some(proposed) = row.pending_git.clone() else {
        return Ok(false);
    };
    rollback(&row.run_id, &row.worktrees, &proposed)?;
    let mut cleared = row.clone();
    cleared.pending_git = None;
    cleared.problem = None;
    cleared.dirty = false;
    super::store::save(root, &cleared)?;
    *row = cleared;
    Ok(true)
}

impl Runtime {
    pub(super) fn recover_pending_runs(&self) {
        self.recover_pending_runs_inner(false);
    }

    pub(crate) fn recover_committed_pending_runs(&self) {
        self.recover_pending_runs_inner(true);
    }

    fn recover_pending_runs_inner(&self, committed: bool) {
        if (!committed
            && self
                .adoption_pending
                .load(std::sync::atomic::Ordering::Acquire))
            || !self.owns_state_dir()
        {
            return;
        }
        let Some(root) = self.run_dir() else { return };
        runs_io::exclusive(|| {
            if (!committed
                && self
                    .adoption_pending
                    .load(std::sync::atomic::Ordering::Acquire))
                || !self.owns_state_dir()
            {
                return;
            }
            let pending = self
                .runs
                .locked()
                .rows
                .iter()
                .filter(|(_, row)| row.pending_git.is_some())
                .map(|(id, row)| (id.clone(), row.clone()))
                .collect::<Vec<_>>();
            for (id, mut row) in pending {
                match recover(&root, &mut row) {
                    Ok(_) => {
                        if let Some(current) = self.runs.locked().rows.get_mut(&id) {
                            *current = row;
                        }
                    }
                    Err(error) => {
                        if let Some(current) = self.runs.locked().rows.get_mut(&id) {
                            current.problem = Some(format!("Git transaction recovery: {error}"));
                        }
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::runs::git::Kind;
    use serde_json::json;

    fn repo(path: &std::path::Path) {
        std::fs::create_dir_all(path).unwrap();
        crate::vcs::git(path, &["init", "-q"], None).unwrap();
        crate::vcs::git(path, &["config", "user.name", "Test"], None).unwrap();
        crate::vcs::git(
            path,
            &["config", "user.email", "test@example.invalid"],
            None,
        )
        .unwrap();
        crate::vcs::git(path, &["commit", "--allow-empty", "-m", "one"], None).unwrap();
    }

    #[test]
    fn recovery_rolls_back_only_the_proposal_and_preserves_a_displaced_ref() {
        let dir = crate::test_support::unique_dir("run-git-journal");
        let one = dir.join("one");
        let two = dir.join("two");
        repo(&one);
        repo(&two);
        let rt = Runtime::try_with_state(Some(dir.join("data/layout.json"))).unwrap();
        rt.call(
            "settings.set",
            json!({"key":"runs.git_evidence","value":true}),
        )
        .unwrap();
        let original = vec![
            rt.first_link(&one, Kind::Started).unwrap(),
            rt.first_link(&two, Kind::Started).unwrap(),
        ];
        let mut proposed = original.clone();
        let mut foreign = original.clone();
        for (i, path) in [&one, &two].into_iter().enumerate() {
            crate::vcs::git(path, &["commit", "--allow-empty", "-m", "two"], None).unwrap();
            let next = crate::vcs::git(path, &["rev-parse", "HEAD"], None).unwrap();
            let next_anchor = proposed[i].anchor.as_mut().unwrap();
            next_anchor.head = next.clone();
            next_anchor.end = next_anchor.initial.clone();
            if i == 0 {
                foreign[i].anchor.as_mut().unwrap().head = next;
                crate::vcs::git(path, &["commit", "--allow-empty", "-m", "foreign"], None).unwrap();
                foreign[i].anchor.as_mut().unwrap().head =
                    crate::vcs::git(path, &["rev-parse", "HEAD"], None).unwrap();
            }
        }
        let id = "b".repeat(32);
        let old = groups(&original).unwrap();
        let next = groups(&proposed).unwrap();
        for (path, refs) in &old {
            run_refs::change(path, &id, &BTreeMap::new(), refs).unwrap();
        }
        let path = old.keys().next().unwrap();
        run_refs::change(path, &id, old.get(path).unwrap(), next.get(path).unwrap()).unwrap();
        // Another writer moves one expected proposed ref. Recovery must keep it intact.
        let displaced = groups(&foreign).unwrap();
        run_refs::change(
            path,
            &id,
            next.get(path).unwrap(),
            displaced.get(path).unwrap(),
        )
        .unwrap();
        assert!(rollback(&id, &original, &proposed).is_err());
        run_refs::verify(path, &id, displaced.get(path).unwrap(), &BTreeMap::new()).unwrap();
        drop(rt);
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn rollback_recovers_a_partially_published_cross_repository_update() {
        let dir = crate::test_support::unique_dir("run-git-journal-partial");
        let one = dir.join("one");
        let two = dir.join("two");
        repo(&one);
        repo(&two);
        let rt = Runtime::try_with_state(Some(dir.join("data/layout.json"))).unwrap();
        rt.call(
            "settings.set",
            json!({"key":"runs.git_evidence","value":true}),
        )
        .unwrap();
        let original = vec![
            rt.first_link(&one, Kind::Started).unwrap(),
            rt.first_link(&two, Kind::Started).unwrap(),
        ];
        let mut proposed = original.clone();
        for (i, path) in [&one, &two].into_iter().enumerate() {
            crate::vcs::git(path, &["commit", "--allow-empty", "-m", "two"], None).unwrap();
            proposed[i].anchor.as_mut().unwrap().head =
                crate::vcs::git(path, &["rev-parse", "HEAD"], None).unwrap();
        }
        let id = "c".repeat(32);
        let old = groups(&original).unwrap();
        let next = groups(&proposed).unwrap();
        for (path, refs) in &old {
            run_refs::change(path, &id, &BTreeMap::new(), refs).unwrap();
        }
        let first = old.keys().next().unwrap();
        run_refs::change(
            first,
            &id,
            old.get(first).unwrap(),
            next.get(first).unwrap(),
        )
        .unwrap();
        rollback(&id, &original, &proposed).unwrap();
        for path in old.keys() {
            run_refs::verify(path, &id, old.get(path).unwrap(), &BTreeMap::new()).unwrap();
        }
        drop(rt);
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn restart_rolls_back_a_durable_pending_projection_before_exposing_the_run() {
        let dir = crate::test_support::unique_dir("run-git-journal-restart");
        let repo_path = dir.join("repo");
        let state = dir.join("data/layout.json");
        repo(&repo_path);
        let rt = Runtime::try_with_state(Some(state.clone())).unwrap();
        rt.call(
            "settings.set",
            json!({"key":"runs.git_evidence","value":true}),
        )
        .unwrap();
        let id = rt
            .call(
                "agent.start",
                json!({"kind":"generic","argv":["/bin/cat"],"name":"journal","cwd":repo_path}),
            )
            .unwrap()["run_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut original = rt.run_record(&id).unwrap();
        if original.worktrees.is_empty() {
            original
                .worktrees
                .push(rt.first_link(&repo_path, Kind::Started).unwrap());
            let initial = groups(&original.worktrees).unwrap();
            for (path, refs) in &initial {
                run_refs::change(path, &id, &BTreeMap::new(), refs).unwrap();
            }
        }
        let mut proposed = original.clone();
        crate::vcs::git(&repo_path, &["commit", "--allow-empty", "-m", "next"], None).unwrap();
        let head = crate::vcs::git(&repo_path, &["rev-parse", "HEAD"], None).unwrap();
        proposed.worktrees[0].anchor.as_mut().unwrap().head = head;
        proposed.pending_git = None;
        original.pending_git = Some(proposed.worktrees.clone());
        let root = rt.run_dir().unwrap();
        super::super::store::save(&root, &original).unwrap();
        change(&id, &original.worktrees, &proposed.worktrees).unwrap();
        let before = groups(&original.worktrees).unwrap();
        drop(rt);

        let restarted = Runtime::try_with_state(Some(state)).unwrap();
        let saved = restarted.run_record(&id).unwrap();
        assert!(saved.pending_git.is_none());
        assert!(saved.problem.is_none());
        for (path, refs) in before {
            run_refs::verify(&path, &id, &refs, &BTreeMap::new()).unwrap();
        }
        drop(restarted);
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn failed_journal_clear_keeps_the_pending_fence_and_problem() {
        let dir = crate::test_support::unique_dir("run-git-journal-clear-failure");
        let rt = Runtime::try_with_state(Some(dir.join("data/layout.json"))).unwrap();
        let id = rt
            .call(
                "agent.start",
                json!({"kind":"generic","argv":["/bin/cat"],"name":"journal-clear"}),
            )
            .unwrap()["run_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let root_file = dir.join("not-a-directory");
        std::fs::write(&root_file, b"occupied").unwrap();
        let mut row = rt.run_record(&id).unwrap();
        row.pending_git = Some(Vec::new());
        row.problem = Some("previous recovery problem".into());
        let before = row.clone();

        assert!(recover(&root_file, &mut row).is_err());
        assert!(row.pending_git.is_some());
        assert_eq!(row.worktrees.len(), before.worktrees.len());
        assert_eq!(row.problem, before.problem);

        drop(rt);
        let _ = crate::test_support::remove_own(&dir);
    }
}
