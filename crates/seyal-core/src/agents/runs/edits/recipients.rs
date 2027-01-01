//! Recheck automatic Review recipients at the actual send.

use std::collections::HashMap;

use super::*;

#[derive(Clone)]
pub(crate) struct ReviewRecipient {
    pub run: String,
    live: BTreeSet<String>,
    occupants: BTreeSet<String>,
    root: PathBuf,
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

    /// An automatic recipient exists only for the one live agent of this checkout.
    /// With two or more the person always chooses.
    pub(crate) fn prepare_review_recipient(
        &self,
        root: &Path,
        run: &str,
    ) -> Option<ReviewRecipient> {
        self.require_run_owner().ok()?;
        let (live, occupants) = self.review_live_runs(root)?;
        (live.len() == 1 && live.contains(run)).then(|| ReviewRecipient {
            run: run.to_owned(),
            live,
            occupants,
            root: root.to_path_buf(),
        })
    }
}
