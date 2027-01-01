//! Recheck automatic Review recipients at the actual send.

use std::collections::HashMap;

use super::*;

#[derive(Clone)]
pub(crate) struct ReviewRecipient {
    pub run: String,
    live: BTreeSet<String>,
    occupants: BTreeSet<String>,
    root: PathBuf,
    evidence: Option<RecipientEvidence>,
}

#[derive(Clone)]
struct RecipientEvidence {
    change: ReviewChange,
    files: Vec<(String, Fingerprint)>,
    revisions: BTreeMap<String, u64>,
}

impl ReviewRecipient {
    pub(crate) fn changed() -> crate::proto::ErrorBody {
        crate::runtime::err(
            "review_recipient_changed",
            "File attribution changed or is unknown. Choose an agent.",
        )
    }

    pub(crate) fn check_live(&self, rt: &Runtime) -> Result<(), crate::proto::ErrorBody> {
        let (live, occupants) = rt.review_live_runs(&self.root).ok_or_else(Self::changed)?;
        if live != self.live || occupants != self.occupants {
            return Err(Self::changed());
        }
        Ok(())
    }

    pub(crate) fn check_occupants(
        &self,
        agents: &HashMap<String, crate::agent::Agent>,
    ) -> Result<(), crate::proto::ErrorBody> {
        if agents.len() != self.occupants.len()
            || agents
                .values()
                .any(|agent| !self.occupants.contains(&agent.run.id))
        {
            return Err(Self::changed());
        }
        Ok(())
    }

    pub(crate) fn check_change(&self, rt: &Runtime) -> Result<(), crate::proto::ErrorBody> {
        if let Some(evidence) = &self.evidence {
            let mut remaining = MAX_SAMPLE_BYTES;
            if rt.authorized_checkout_root(&self.root).as_deref() != self.root.to_str()
                || evidence.files.iter().any(|(path, expected)| {
                    fingerprint(rt, &self.root, path, &mut remaining).as_ref() != Some(expected)
                })
                || ReviewChange::read(&self.root).as_ref() != Some(&evidence.change)
            {
                return Err(Self::changed());
            }
        }
        Ok(())
    }

    pub(crate) fn check_evidence(
        &self,
        book: &super::super::Book,
    ) -> Result<(), crate::proto::ErrorBody> {
        if let Some(evidence) = &self.evidence
            && complete_revisions(book, &self.root, &evidence.change, &self.live).as_ref()
                != Some(&evidence.revisions)
        {
            return Err(Self::changed());
        }
        Ok(())
    }
}

pub(super) fn complete_revisions(
    book: &super::super::Book,
    root: &Path,
    change: &ReviewChange,
    live: &BTreeSet<String>,
) -> Option<BTreeMap<String, u64>> {
    if book.capacity_reached || book.unreadable != 0 {
        return None;
    }
    let root = root.to_str()?;
    live.iter()
        .map(|run| {
            let row = book.rows.get(run)?;
            (row.is_live()
                && !row.evidence.incomplete
                && row.evidence.checkouts.get(root) == Some(&change.checkout))
            .then(|| (run.clone(), row.evidence.revision))
        })
        .collect()
}

pub(super) fn sole_writer<'a>(
    claims: &'a [Claim],
    live: &BTreeSet<String>,
) -> Option<(&'a str, &'a Fingerprint)> {
    let mut writers = claims.iter().filter(|(_, run, _, _)| live.contains(run));
    let (_, run, _, recorded) = writers.next()?;
    writers.next().is_none().then_some((run.as_str(), recorded))
}

impl Runtime {
    pub(super) fn edit_run_is_live(
        &self,
        run: &str,
        session: &str,
        discovered_pgid: Option<i32>,
    ) -> bool {
        self.get(session).map_or_else(
            |_| self.acp_run_is_running(run, session),
            |pty| {
                !pty.has_exited() && discovered_pgid.is_none_or(|pgid| pty.pids().1 == Some(pgid))
            },
        )
    }

    pub(super) fn review_live_runs(
        &self,
        root: &Path,
    ) -> Option<(BTreeSet<String>, BTreeSet<String>)> {
        let occupants: Vec<_> = self
            .agents
            .locked()
            .values()
            .map(|agent| {
                (
                    agent.run.id.clone(),
                    agent.name.clone(),
                    agent.session.clone(),
                    agent.discovered_pgid,
                )
            })
            .collect();
        let mut places = crate::agents::places::PlacesRequestCache::new();
        let mut live = BTreeSet::new();
        for (run, name, session, pgid) in &occupants {
            if !self.edit_run_is_live(run, session, *pgid) {
                continue;
            }
            let view = self.scoped_agent_places_cached(name, session, &mut places);
            let listed_here = view["repos"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|repo| repo.as_str().is_some_and(|repo| Path::new(repo) == root));
            let overflow = view["repos_more"].as_u64().unwrap_or_default() != 0;
            let current_here = overflow
                && !listed_here
                && view["current_dir"]
                    .as_str()
                    .and_then(|dir| self.authorized_checkout_root(Path::new(dir)))
                    .as_deref()
                    == root.to_str();
            if listed_here || current_here {
                live.insert(run.clone());
            } else if overflow {
                return None;
            }
        }
        places
            .still_current()
            .then(|| (live, occupants.into_iter().map(|(run, ..)| run).collect()))
    }

    pub(crate) fn prepare_review_recipient(
        &self,
        root: &Path,
        context: &str,
        run: &str,
        files: impl Iterator<Item = String>,
    ) -> Option<ReviewRecipient> {
        self.require_run_owner().ok()?;
        let (live, occupants) = self.review_live_runs(root)?;
        if !live.contains(run) {
            return None;
        }
        if live.len() == 1 {
            return Some(ReviewRecipient {
                run: run.to_owned(),
                live,
                occupants,
                root: root.to_path_buf(),
                evidence: None,
            });
        }
        let (root, change) = self.review_change(root)?;
        if change.context().as_deref() != Some(context) {
            return None;
        }
        let wanted: BTreeSet<_> = files.collect();
        if wanted.is_empty() || wanted.len() > MAX_FILES_IN_REPLY {
            return None;
        }
        let revisions = complete_revisions(&self.runs.locked(), &root, &change, &live)?;
        let (claims, _) = self.file_claims(&root, &change, &wanted);
        let mut files = Vec::new();
        for path in wanted {
            let (owner, recorded) = sole_writer(claims.get(&path)?, &live)?;
            if owner != run {
                return None;
            }
            files.push((path, recorded.clone()));
        }
        Some(ReviewRecipient {
            run: run.to_owned(),
            live,
            occupants,
            root,
            evidence: Some(RecipientEvidence {
                change,
                files,
                revisions,
            }),
        })
    }
}
