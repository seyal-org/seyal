//! Run-scoped scan serialization. A checkout's position never changes. Ref mutations use
//! expected object ids, one atomic transaction per common Git directory. No scan can create
//! a worktree, change the user's index, contact a remote, or grant write authority.
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use super::{
    Prepared,
    git::{self, Kind, Link, MAX_LINKS},
    record::{Disposition, Record, Source},
};
use crate::{
    platform::now_ms,
    proto::ErrorBody,
    runs_io,
    runtime::{CallResult, Runtime, err, params},
    sync::LockExt,
    vcs,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scan {
    run_id: String,
    #[serde(default)]
    candidate: Option<String>,
}

struct Projection {
    links: Vec<Link>,
    authorized_roots: Vec<git::AuthorizedRoot>,
    events: Vec<(Source, &'static str, Value)>,
    final_scan: bool,
    discovered: Vec<(usize, Vec<PathBuf>)>,
}

impl Projection {
    fn install(&self, row: &mut Record) {
        row.worktrees.clone_from(&self.links);
        for root in &self.authorized_roots {
            if !row
                .launch_roots
                .iter()
                .any(|known| known.path == root.path && known.identity == root.identity)
                && row.launch_roots.len() < git::MAX_AUTHORIZED_ROOTS
            {
                row.launch_roots.push(root.clone());
            }
        }
        row.git_final = self.final_scan;
        row.git_error = None;
        row.scan_due = now_ms().saturating_add(30_000);
        for (source, kind, event) in &self.events {
            row.append(*source, kind, event.clone());
        }
        row.append(
            Source::Observed,
            "scanned",
            json!({"worktrees":row.worktrees.len(),"final":self.final_scan}),
        );
    }
}

impl Runtime {
    fn authorized_root_for<'a>(
        &self,
        row: &'a Record,
        candidate: &Path,
    ) -> Option<&'a git::AuthorizedRoot> {
        let current = self.read_roots();
        row.launch_roots.iter().find(|root| {
            candidate.starts_with(&root.path)
                && (matches!(root.source, git::RootSource::Launch)
                    || current.iter().any(|path| path == &root.path))
                && git::identity(&root.path).ok() == Some(root.identity)
        })
    }

    /// Fence the lexical candidate before canonicalization or Git. Then verify its resolved
    /// checkout still lives under the same launch or currently configured owner root.
    fn authorized_checkout(&self, row: &Record, candidate: &Path) -> io::Result<PathBuf> {
        let root = self
            .authorized_root_for(row, candidate)
            .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))?;
        let canonical = candidate.canonicalize()?;
        if !canonical.starts_with(&root.path)
            || git::identity(&root.path).ok() != Some(root.identity)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let (checkout, _) =
            vcs::repo_of(&canonical).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let checkout = checkout.canonicalize()?;
        if !checkout.starts_with(&root.path)
            || git::identity(&root.path).ok() != Some(root.identity)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.verify_checkout_authority(row, &checkout)?;
        Ok(checkout)
    }

    /// Resolve and authorize checkout and common-directory identities before snapshots.
    fn verify_checkout_authority(&self, row: &Record, checkout: &Path) -> io::Result<()> {
        if self.authorized_root_for(row, checkout).is_none()
            || self.authorize_repo(checkout).is_err()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let common = git::common_dir(checkout)?;
        if self.authorized_root_for(row, &common).is_none()
            || self.authorize_repo(&common).is_err()
            || git::identity(&common).is_err()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }

    fn owner_approved_checkout(
        &self,
        candidate: &Path,
    ) -> io::Result<(PathBuf, git::AuthorizedRoot)> {
        let root = self
            .read_roots()
            .into_iter()
            .find(|root| candidate.starts_with(root))
            .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))?;
        let stamp = git::identity(&root)?;
        let canonical = candidate.canonicalize()?;
        if !canonical.starts_with(&root) || git::identity(&root).ok() != Some(stamp) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let (checkout, _) =
            vcs::repo_of(&canonical).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let checkout = checkout.canonicalize()?;
        if !checkout.starts_with(&root) || git::identity(&root).ok() != Some(stamp) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let common = git::common_dir(&checkout)?;
        if !common.starts_with(&root)
            || self.authorize_repo(&checkout).is_err()
            || self.authorize_repo(&common).is_err()
            || git::identity(&common).is_err()
            || git::identity(&root).ok() != Some(stamp)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok((
            checkout,
            git::AuthorizedRoot {
                path: root,
                identity: stamp,
                source: git::RootSource::OwnerConfigured,
            },
        ))
    }

    fn publish_evidence(&self, id: &str, project: &Projection) -> Result<(), ErrorBody> {
        if project.links.len() > MAX_LINKS || !project.links.iter().all(Link::valid) {
            return Err(err("limit", "Git evidence exceeded its bound"));
        }
        runs_io::exclusive(|| {
            if !self.git_enabled() {
                return Err(err("denied", "this service cannot retain Git evidence"));
            }
            let row = self.run_record(id)?;
            if row.pruning || row.pending_git.is_some() || !row.persistent || row.git_final {
                return Err(err("conflict", "run no longer accepts Git evidence"));
            }
            let root = self
                .run_dir()
                .ok_or_else(|| err("io", "run directory is unavailable"))?;
            let mut proposed = row.clone();
            project.install(&mut proposed);
            if super::record::encoded_size(&proposed) > super::record::MAX_FILE_BYTES {
                return Err(err("limit", "Git evidence would exceed the run size bound"));
            }
            let committed = match super::git_journal::publish(&root, &row, &proposed)
                .map_err(|_| err("persistence_unavailable", "could not journal the Git scan"))?
            {
                super::git_journal::PublishState::Committed(row) => row,
                super::git_journal::PublishState::CommittedUncertain(row, problem) => {
                    let mut book = self.runs.locked();
                    if let Some(latest) = book.rows.get_mut(id) {
                        if latest.revision == row.revision {
                            *latest = row;
                        } else {
                            // Keep lifecycle events observed while the Git transaction was
                            // committed, just as the durable branch does.
                            project.install(latest);
                        }
                        latest.problem = Some(problem);
                        latest.dirty = true;
                    }
                    return Err(err(
                        "persistence_unavailable",
                        "Git scan was written but directory durability is uncertain",
                    ));
                }
                super::git_journal::PublishState::Unresolved(problem) => {
                    if let Some(latest) = self.runs.locked().rows.get_mut(id) {
                        latest.pending_git = Some(proposed.worktrees.clone());
                        latest.problem = Some(problem);
                    }
                    return Err(err("persistence_unavailable", "Git scan needs recovery"));
                }
            };
            let mut book = self.runs.locked();
            if let Some(latest) = book.rows.get_mut(id) {
                if latest.revision == row.revision {
                    let mut committed = committed;
                    committed.dirty = false;
                    committed.problem = None;
                    *latest = committed;
                } else {
                    // Keep lifecycle events received while Git and the store were busy.
                    project.install(latest);
                }
            }
            Ok(())
        })
    }

    fn git_problem(&self, id: &str, description: &str) {
        if let Some(row) = self
            .runs
            .locked()
            .rows
            .get_mut(id)
            .filter(|r| !r.pruning && !r.git_final)
        {
            row.git_error = Some(description.into());
            row.scan_due = now_ms().saturating_add(30_000);
            row.append(
                Source::Seyal,
                "git_unavailable",
                json!({"reason":description}),
            );
        }
        self.flush_run(id);
    }

    pub(crate) fn install_run_git(&self, id: &str, initial: Option<Prepared>) {
        let Some(Prepared {
            link: initial,
            launch_roots,
        }) = initial
        else {
            return;
        };
        self.update_run(id, |row| {
            row.launch_roots = launch_roots;
            if row.worktrees.is_empty() {
                row.scan_due = now_ms().saturating_add(1_000);
            }
        });
        self.flush_run(id);
        let Ok(row) = self.run_record(id) else {
            return;
        };
        let _guard = row.git_scan.locked();
        let Some(initial) = initial else {
            return;
        };
        let Ok(link) = initial else {
            self.git_problem(id, "no verified launch baseline was available");
            return;
        };
        let event = json!({"worktree":0,"path":link.path,"link_kind":link.kind});
        let project = Projection {
            links: vec![link],
            authorized_roots: Vec::new(),
            events: vec![(Source::Seyal, "worktree", event)],
            final_scan: false,
            discovered: Vec::new(),
        };
        if let Err(error) = self.publish_evidence(id, &project) {
            self.git_problem(id, &error.message);
        }
    }

    /// Propagate an ambiguous newly discovered checkout to all live runs sharing this
    /// repository. A candidate is never treated as an authorized working directory.
    fn share_candidates(&self, run: &str, anchor: &git::Anchor, dirs: &[PathBuf]) {
        // Collect peers under the book lock. Wait for a concurrent scan only AFTER
        // releasing both the book and our own scan lock. No two runs wait on each
        // other, and a can't-lock-now observation is never silently lost.
        let peers = {
            let book = self.runs.locked();
            book.rows
                .values()
                .filter(|r| {
                    r.is_live()
                        && r.run_id != run
                        && !r.pruning
                        && r.worktrees
                            .iter()
                            .filter_map(|l| l.anchor.as_ref())
                            .any(|a| a.same_repo(anchor))
                })
                .map(|r| (r.run_id.clone(), r.git_scan.clone()))
                .collect::<Vec<_>>()
        };
        for (peer, lock) in peers {
            let _guard = lock.locked();
            let mut book = self.runs.locked();
            let Some(other) = book.rows.get_mut(&peer).filter(|r| !r.pruning) else {
                continue;
            };
            let before = other.worktrees.len();
            for path in dirs {
                if other.worktrees.len() >= MAX_LINKS
                    || other.worktrees.iter().any(|l| l.path == *path)
                {
                    continue;
                }
                other.worktrees.push(Link {
                    path: path.clone(),
                    kind: Kind::Candidate,
                    anchor: None,
                });
                other.append(
                    Source::Observed,
                    "worktree",
                    json!({"path":path,"link_kind":"candidate"}),
                );
            }
            if other.worktrees.len() != before {
                drop(book);
                self.flush_run(&peer);
            }
        }
    }

    fn scan_projection(
        &self,
        row: &Record,
        final_scan: bool,
        _allow_new_links: bool,
        approved: Option<&Path>,
    ) -> io::Result<Projection> {
        let mut links = row.worktrees.clone();
        let mut events = Vec::new();
        let mut discovered = Vec::new();
        let mut authorized_roots = Vec::new();
        if row.is_live() {
            self.observe_agent_dir(&row.agent, &row.session);
            self.observe_agent_descendants(&row.agent, &row.session);
            for place in self.observed_agent_dirs(&row.agent, &row.session) {
                let path = Path::new(&place);
                let pinned = links.iter().any(|link| {
                    link.anchor.as_ref().is_some_and(|anchor| {
                        path.starts_with(&link.path) && anchor.verify_root(&link.path).is_ok()
                    })
                });
                // Raw hook/ACP/OSC path receipts never enter observed_agent_dirs. Check the
                // lexical launch-root fence before canonicalization and repository discovery.
                if !pinned && self.authorized_root_for(row, path).is_none() {
                    continue;
                }
                let canonical = match self.authorized_checkout(row, path) {
                    Ok(canonical) => canonical,
                    Err(_) if pinned => {
                        // A pinned checkout may contain a newly entered nested worktree. Its
                        // parent identity was checked above; resolve only after that fence.
                        let Some((checkout, _)) = vcs::repo_of(path) else {
                            continue;
                        };
                        checkout
                    }
                    Err(_) => continue,
                };
                let path = canonical.as_path();
                let prior = links.iter().position(|l| l.path == path);
                if prior.is_some_and(|i| links[i].anchor.is_some())
                    || (prior.is_none() && links.len() >= MAX_LINKS)
                {
                    continue;
                }
                let Ok(link) = self.first_link(path, Kind::Observed) else {
                    continue;
                };
                if !pinned && self.authorized_root_for(row, path).is_none() {
                    continue;
                }
                events.push((
                    Source::Observed,
                    "worktree",
                    json!({"link_kind":"observed","path":path,"earlier_changes":"untracked"}),
                ));
                if let Some(i) = prior {
                    links[i] = link;
                } else {
                    links.push(link);
                }
            }
        }
        if let Some(path) = approved {
            if !path.is_absolute() || !path.to_str().is_some_and(|s| s.len() <= git::MAX_PATH) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let already_bound = row
                .launch_roots
                .iter()
                .any(|root| path.starts_with(&root.path));
            let (root, approved_root) = if already_bound {
                (self.authorized_checkout(row, path)?, None)
            } else {
                let (root, authorized) = self.owner_approved_checkout(path)?;
                (root, Some(authorized))
            };
            if approved_root.is_some()
                && row.launch_roots.len() + authorized_roots.len() >= git::MAX_AUTHORIZED_ROOTS
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if let Some(root) = approved_root {
                authorized_roots.push(root.clone());
            }
            if !links
                .iter()
                .any(|link| link.path == root && link.anchor.is_some())
            {
                if links.len() >= MAX_LINKS {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let link = self.first_link(&root, Kind::Observed)?;
                let authorized = authorized_roots
                    .iter()
                    .find(|candidate| candidate.path == root);
                let stable = if let Some(authorized) = authorized {
                    self.read_roots()
                        .iter()
                        .any(|path| path == &authorized.path)
                        && git::identity(&authorized.path).ok() == Some(authorized.identity)
                } else {
                    self.authorized_root_for(row, &root).is_some()
                };
                if !stable {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                events.push((Source::Reported, "worktree", json!({"link_kind":"observed","source":"reported","path":root,"earlier_changes":"untracked","approved":true})));
                links.push(link);
            }
        }
        let mut scanned = std::collections::BTreeSet::new();
        for (index, link) in links.iter_mut().enumerate() {
            let Some(a) = &mut link.anchor else {
                continue;
            };
            let path = &link.path;
            let pinned_launch_checkout = matches!(link.kind, Kind::Created | Kind::Started)
                && row
                    .worktrees
                    .iter()
                    .any(|original| original.anchor.is_some() && original.path == *path);
            if !pinned_launch_checkout && self.authorized_root_for(row, path).is_none() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if !pinned_launch_checkout
                && (self.authorized_root_for(row, &a.common).is_none()
                    || self.authorize_repo(&a.common).is_err())
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            a.verify_root(path)?;
            let head = vcs::resolve(path, "HEAD").map_err(io::Error::other)?;
            let tree = vcs::snapshot_tree(path).map_err(io::Error::other)?;
            a.verify_root(path)?;
            if vcs::resolve(path, "HEAD").ok().as_ref() != Some(&head) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if a.head != head || a.end != tree {
                let previous = std::mem::replace(&mut a.head, head);
                a.end = tree;
                a.changes = self.summarize_changes(a)?;
                if a.head != previous {
                    events.push((
                        Source::Observed,
                        "commit",
                        json!({"worktree":index,"from":previous,"head":a.head}),
                    ));
                }
            }
            if scanned.insert(a.common.clone()) {
                for event in self.collect_pushes(&row.run_id, index, path, a)? {
                    events.push((Source::Observed, "pushed", event));
                }
                let dirs = git::known(path)?;
                let fresh = dirs
                    .iter()
                    .filter(|d| {
                        !a.known.contains(&git::fingerprint(d))
                            && self.scrub_text(&d.to_string_lossy()) == d.to_string_lossy()
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                a.known = dirs.iter().map(|d| git::fingerprint(d)).collect();
                if !fresh.is_empty() {
                    discovered.push((index, fresh));
                }
            }
        }
        for (_, dirs) in &discovered {
            for path in dirs.iter().cloned() {
                if links.len() >= MAX_LINKS || links.iter().any(|l| l.path == path) {
                    continue;
                }
                events.push((
                    Source::Observed,
                    "worktree",
                    json!({"path":path,"link_kind":"candidate"}),
                ));
                links.push(Link {
                    path,
                    kind: Kind::Candidate,
                    anchor: None,
                });
            }
        }
        Ok(Projection {
            links,
            authorized_roots,
            events,
            final_scan,
            discovered,
        })
    }

    fn refresh_evidence(
        &self,
        id: &str,
        final_scan: bool,
        allow_new_links: bool,
        approved: Option<&Path>,
    ) -> Result<(), ErrorBody> {
        if approved.is_some() {
            self.require_run_owner()?;
        }
        let row = self.run_record(id)?;
        if !self.git_enabled() {
            return Err(err(
                "unavailable",
                "Git evidence requires opt-in and the service state lock",
            ));
        }
        let guard = if final_scan {
            row.git_scan.locked()
        } else {
            row.git_scan
                .try_lock()
                .map_err(|_| err("busy", "a scan is already in progress"))?
        };
        let current = self.run_record(id)?;
        if current.git_final
            || current.pruning
            || current.pending_git.is_some()
            || current.is_live() == final_scan
            || current.disposition == Disposition::Orphaned
        {
            return Err(err("conflict", "run is no longer eligible for this scan"));
        }
        let result = self
            .scan_projection(&current, final_scan, allow_new_links, approved)
            .map_err(|_| {
                err(
                    "evidence_unavailable",
                    "could not obtain a consistent snapshot of the verified checkout",
                )
            })
            .and_then(|projection| {
                self.publish_evidence(id, &projection)?;
                drop(guard);
                for (index, dirs) in &projection.discovered {
                    if let Some(anchor) = projection.links[*index].anchor.as_ref() {
                        self.share_candidates(id, anchor, dirs);
                    }
                }
                Ok(())
            });
        if let Err(error) = &result {
            self.git_problem(id, &error.message);
        }
        result
    }

    pub(crate) fn finish_run_git(&self, id: &str) {
        if self
            .runs
            .locked()
            .rows
            .get(id)
            .is_some_and(|r| !r.worktrees.is_empty() && !r.git_final)
        {
            let _ = self.refresh_evidence(id, true, false, None);
        }
    }

    pub(super) fn scan_action(&self, p: &Value, quiet: u64) -> CallResult {
        let a: Scan = params(p.clone())?;
        if let Some(candidate) = a.candidate.as_deref() {
            let path = Path::new(candidate);
            let roots = self.read_roots();
            let Some(root) = roots.iter().find(|root| path.starts_with(root)) else {
                return Err(err(
                    "denied",
                    "candidate is outside the owner's configured roots",
                ));
            };
            let root_identity = git::identity(root)
                .map_err(|_| err("denied", "candidate root is no longer available"))?;
            if !path.is_absolute() {
                return Err(err("invalid_params", "candidate must be an absolute path"));
            }
            let canonical = path
                .canonicalize()
                .map_err(|_| err("evidence_unavailable", "candidate path is unavailable"))?;
            if !canonical.starts_with(root) || git::identity(root).ok() != Some(root_identity) {
                return Err(err(
                    "denied",
                    "candidate resolved outside its authorized root",
                ));
            }
            self.refresh_evidence(&a.run_id, false, false, Some(&canonical))?;
        } else {
            self.refresh_evidence(&a.run_id, false, true, None)?;
        }
        let saved = self.run_record(&a.run_id)?;
        Ok(self.redact_value(&saved.view(quiet)))
    }

    /// One bounded checkout at a time, off the supervisor. No periodic Git I/O by default.
    pub(crate) fn scan_due_run(self: &Arc<Self>) {
        if !self.git_enabled() {
            return;
        }
        let now = now_ms();
        let next = {
            let mut book = self.runs.locked();
            if book.scanner.upgrade().is_some() {
                return;
            }
            let next = book
                .rows
                .values()
                .filter(|r| {
                    r.persistent
                        && !r.pruning
                        && !r.git_final
                        && r.scan_due != 0
                        && r.scan_due <= now
                        && r.disposition != Disposition::Orphaned
                        && (!r.worktrees.is_empty() || !r.launch_roots.is_empty())
                })
                .min_by_key(|r| r.scan_due)
                .map(|r| (r.run_id.clone(), !r.is_live()));
            let Some((id, final_scan)) = next else {
                return;
            };
            let ticket = Arc::new(());
            book.scanner = Arc::downgrade(&ticket);
            (id, final_scan, ticket)
        };
        let rt = self.clone();
        self.life.spawn("run-git", move |life| {
            let (id, final_scan, _ticket) = next;
            let Ok(admission) = life.admit() else {
                return;
            };
            let _scope = admission.enter();
            let _ = rt.refresh_evidence(&id, final_scan, true, None);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_busy_peer_cannot_lose_an_ambiguous_checkout() {
        let dir = crate::test_support::unique_dir("busy-git-peer");
        let repo = dir.join("repo");
        std::fs::create_dir(&repo).unwrap();
        vcs::git(&repo, &["init", "-q"], None).unwrap();
        vcs::git(&repo, &["commit", "--allow-empty", "-m", "base"], None).unwrap();
        let rt = Runtime::try_with_state(Some(dir.join("data/layout.json"))).unwrap();
        rt.call(
            "settings.set",
            json!({"key":"runs.git_evidence","value":true}),
        )
        .unwrap();
        let launch = |name: &str| {
            rt.call(
                "agent.start",
                json!({"kind":"generic","argv":["/bin/cat"],"name":name,"cwd":repo}),
            )
            .unwrap()["run_id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let source = launch("one");
        let peer = launch("two");
        let extra = dir.join("worktrees/new");
        vcs::git(
            &repo,
            &[
                "worktree",
                "add",
                "--detach",
                extra.to_str().unwrap(),
                "HEAD",
            ],
            None,
        )
        .unwrap();
        let lock = rt.run_record(&peer).unwrap().git_scan;
        let guard = lock.locked();
        std::thread::scope(|threads| {
            let scan = threads.spawn(|| rt.refresh_evidence(&source, false, false, None));
            let end = Instant::now() + Duration::from_secs(20);
            while !rt
                .run_record(&source)
                .unwrap()
                .worktrees
                .iter()
                .any(|l| l.path == extra)
            {
                if scan.is_finished() || Instant::now() >= end {
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            drop(guard);
            scan.join().unwrap().unwrap();
        });
        let target = rt.run_record(&peer).unwrap();
        assert_eq!(
            target
                .worktrees
                .iter()
                .filter(|l| l.path == extra && l.kind == Kind::Candidate && l.anchor.is_none())
                .count(),
            1
        );
        for name in ["one", "two"] {
            rt.call("agent.close", json!({"agent":name,"confirm":true}))
                .unwrap();
        }
    }

    #[test]
    fn reported_path_is_inert_but_an_authorized_os_observation_is_anchored() {
        let dir = crate::test_support::unique_dir("verified-run-paths");
        let first = dir.join("first");
        let second = dir.join("second");
        for repo in [&first, &second] {
            std::fs::create_dir(repo).unwrap();
            vcs::git(repo, &["init", "-q"], None).unwrap();
            vcs::git(repo, &["commit", "--allow-empty", "-m", "base"], None).unwrap();
        }
        let rt = Runtime::try_with_state(Some(dir.join("data/layout.json"))).unwrap();
        rt.call(
            "settings.set",
            json!({"key":"runs.git_evidence","value":true}),
        )
        .unwrap();
        rt.call("files.roots", json!({"set":[dir]})).unwrap();
        let run = rt.call("agent.start", json!({"kind":"generic","argv":["/bin/sh","-c",format!("cd '{}' && sleep 30", second.display())],"name":"paths","cwd":first}))
            .unwrap()["run_id"].as_str().unwrap().to_owned();
        rt.refresh_evidence(&run, false, false, Some(&second))
            .unwrap();
        let before = rt.run_record(&run).unwrap().worktrees.len();

        // A path receipt is inert and cannot make a baseline from an untrusted absolute hint.
        let receipt = rt.run_record(&run).unwrap();
        super::super::paths::append_hook(
            &rt,
            &run,
            &receipt.session,
            "metadata",
            &json!({"cwd":second}),
        );
        let after_receipt = rt.run_record(&run).unwrap();
        assert_eq!(after_receipt.worktrees.len(), before);
        assert!(after_receipt.events.iter().any(|event| {
            event.kind == "path_receipt"
                && event.data["event"] == "metadata"
                && event.data["paths"][0]["path"] == second.to_str().unwrap()
        }));

        // A live descendant in a second repository is observed through its actual OS cwd, but
        // the background scanner cannot attach a new repository using its ambient authority.
        rt.observe_agent_descendants("paths", &receipt.session);
        assert!(
            rt.observed_agent_dirs("paths", &receipt.session)
                .iter()
                .any(|p| p == second.to_str().unwrap())
        );
        rt.refresh_evidence(&run, false, false, None).unwrap();
        assert!(
            rt.run_record(&run)
                .unwrap()
                .worktrees
                .iter()
                .any(|l| l.path == second)
        );
        rt.call("agent.close", json!({"agent":"paths","confirm":true}))
            .unwrap();
    }

    #[test]
    fn candidate_approval_checks_owner_root_before_following_a_symlink() {
        let dir = crate::test_support::unique_dir("candidate-root-symlink");
        let allowed = dir.join("allowed");
        let outside = dir.join("outside");
        let launch = dir.join("launch");
        for repo in [&allowed, &outside, &launch] {
            std::fs::create_dir(repo).unwrap();
            vcs::git(repo, &["init", "-q"], None).unwrap();
            vcs::git(repo, &["commit", "--allow-empty", "-m", "base"], None).unwrap();
        }
        let link = allowed.join("escape");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let rt = Runtime::try_with_state(Some(dir.join("data/layout.json"))).unwrap();
        rt.call(
            "settings.set",
            json!({"key":"runs.git_evidence","value":true}),
        )
        .unwrap();
        rt.call("files.roots", json!({"set":[allowed,launch]}))
            .unwrap();
        let run = rt
            .call(
                "agent.start",
                json!({"kind":"generic","argv":["/bin/cat"],"name":"candidate","cwd":launch}),
            )
            .unwrap()["run_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let denied = rt
            .call("run.scan", json!({"run_id":run,"candidate":outside}))
            .unwrap_err();
        assert_eq!(denied.code, "denied");
        let escaped = rt
            .call("run.scan", json!({"run_id":run,"candidate":link}))
            .unwrap_err();
        assert_eq!(escaped.code, "denied");
        assert!(
            rt.run_record(&run)
                .unwrap()
                .worktrees
                .iter()
                .all(|worktree| worktree.path != outside)
        );
        rt.call("run.scan", json!({"run_id":run,"candidate":allowed}))
            .unwrap();
        rt.call("files.roots", json!({"set":[launch]})).unwrap();
        let revoked = rt
            .call("run.scan", json!({"run_id":run,"candidate":allowed}))
            .unwrap_err();
        assert_eq!(revoked.code, "denied");

        let moved = dir.join("allowed-original");
        std::fs::rename(&allowed, &moved).unwrap();
        std::fs::create_dir(&allowed).unwrap();
        vcs::git(&allowed, &["init", "-q"], None).unwrap();
        vcs::git(
            &allowed,
            &["commit", "--allow-empty", "-m", "replacement"],
            None,
        )
        .unwrap();
        rt.call("files.roots", json!({"set":[launch,allowed]}))
            .unwrap();
        let replaced = rt
            .call("run.scan", json!({"run_id":run,"candidate":allowed}))
            .unwrap_err();
        assert!(matches!(
            replaced.code.as_str(),
            "denied" | "evidence_unavailable"
        ));

        rt.call("agent.close", json!({"agent":"candidate","confirm":true}))
            .unwrap();
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn a_non_git_launch_can_later_link_an_os_observed_repo_under_its_stable_root() {
        let dir = crate::test_support::unique_dir("non-git-launch-root");
        let workspace = dir.join("workspace");
        let repo = workspace.join("nested-repo");
        std::fs::create_dir_all(&repo).unwrap();
        vcs::git(&repo, &["init", "-q"], None).unwrap();
        vcs::git(&repo, &["commit", "--allow-empty", "-m", "base"], None).unwrap();

        let rt = Runtime::try_with_state(Some(dir.join("data/layout.json"))).unwrap();
        rt.call(
            "settings.set",
            json!({"key":"runs.git_evidence","value":true}),
        )
        .unwrap();
        rt.call("files.roots", json!({"set":[workspace]})).unwrap();
        let run = rt
            .call(
                "agent.start",
                json!({
                    "kind":"generic", "name":"non-git", "cwd":workspace,
                    "argv":["/bin/sh","-c",format!("sleep 1; cd '{}' && sleep 30", repo.display())]
                }),
            )
            .unwrap()["run_id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(rt.run_record(&run).unwrap().worktrees.is_empty());
        std::thread::sleep(Duration::from_millis(1200));
        rt.scan_due_run();
        let end = Instant::now() + Duration::from_secs(10);
        while rt.run_record(&run).unwrap().worktrees.is_empty() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            rt.run_record(&run)
                .unwrap()
                .worktrees
                .iter()
                .any(|link| link.path == repo && link.anchor.is_some())
        );
        rt.call("agent.close", json!({"agent":"non-git","confirm":true}))
            .unwrap();
        let _ = crate::test_support::remove_own(&dir);
    }
}
