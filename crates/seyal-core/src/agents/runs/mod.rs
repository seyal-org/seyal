//! A Core run is one occupancy. Names, foreground groups and provider handles may all be reused.
//! Only Core creates this identity. Supplying it to a report narrows its target, never its checks.

use serde::{Deserialize, Serialize};

mod task_projection;
pub(crate) use task_projection::InterruptedTask;

impl crate::runtime::Runtime {
    pub(crate) fn run_identity_has_driver(
        &self,
        run_id: &str,
        agent: &str,
        session: &str,
        driver: &str,
    ) -> bool {
        self.run_record(run_id)
            .is_ok_and(|run| run.agent == agent && run.session == session && run.driver == driver)
    }

    /// A task watcher may observe generation N only after generation N+1 began. The bounded run
    /// ledger is the sole carry-forward proof: never borrow the later live agent view.
    pub(crate) fn successful_turn_receipt(
        &self,
        run_id: &str,
        session: &str,
        generation: u64,
    ) -> bool {
        let Ok(row) = self.run_record(run_id) else {
            return false;
        };
        if row.session != session || row.driver != "pty" {
            return false;
        }
        let Some(ended) = row.events.iter().rev().find(|event| {
            event.kind == "turn_ended"
                && event.data["generation"].as_u64() == Some(generation)
                && matches!(event.data["state"].as_str(), Some("idle" | "done"))
        }) else {
            return false;
        };
        row.events.iter().any(|event| {
            event.kind == "state"
                && event.seq < ended.seq
                && event.data["generation"].as_u64() == Some(generation)
                && event.data["settled"] == true
                && matches!(event.data["state"].as_str(), Some("idle" | "done"))
        })
    }

    /// Launch scope only. Repositories entered by subprocesses are evidence, never consent
    /// for a later cross-folder transfer.
    pub(crate) fn run_folders(&self, run_id: &str) -> Vec<String> {
        use crate::sync::LockExt;
        let book = self.runs.locked();
        let Some(row) = book.rows.get(run_id) else {
            return Vec::new();
        };
        let mut paths = Vec::new();
        if let Some(path) = row.home["path"].as_str() {
            paths.push(path.to_owned());
        }
        if let Some(repo) = row.home["repo"].as_str() {
            paths.push(repo.to_owned());
        }
        paths
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    pub id: String,
    pub parent: Option<String>,
    pub root: String,
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl Identity {
    pub(crate) fn new(id: String, parent: Option<&Self>) -> Self {
        Self {
            parent: parent.map(|p| p.id.clone()),
            root: parent.map_or_else(|| id.clone(), |p| p.root.clone()),
            id,
        }
    }

    /// An observed or pane-reported occupancy may already be live when randomness fails.
    /// Still protect its approvals. This fallback is an identifier, never an access token.
    pub(crate) fn observed() -> Self {
        let id = crate::private::random_hex(16).unwrap_or_else(|_| {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
            super::sha_hex(&[&format!("{}-{now}-{nonce}", std::process::id())])[..32].to_owned()
        });
        Self::new(id, None)
    }

    pub(crate) fn valid(&self) -> bool {
        valid_id(&self.id)
            && valid_id(&self.root)
            && match &self.parent {
                None => self.root == self.id,
                Some(parent) => valid_id(parent) && *parent != self.id && self.root != self.id,
            }
    }
}

/// Only the scoped Core launch environment supplies this id, never a field from an action.
pub(crate) fn launching_id() -> Result<String, crate::proto::ErrorBody> {
    if let Some((_, id)) = super::spawn_env()
        .into_iter()
        .find(|(key, _)| key == "SEYAL_RUN")
    {
        return Ok(id);
    }
    fresh_id()
}

pub(crate) fn launching_identity() -> Result<Option<Identity>, crate::proto::ErrorBody> {
    let env = super::spawn_env();
    let get = |key: &str| {
        env.iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
    };
    let Some(root) = get("SEYAL_ROOT_RUN") else {
        return Ok(None);
    };
    let id = get("SEYAL_RUN")
        .ok_or_else(|| crate::runtime::err("invalid_state", "launch run id is missing"))?;
    let parent = get("SEYAL_PARENT_RUN").filter(|s| !s.is_empty());
    let identity = Identity { id, root, parent };
    if identity.valid() {
        Ok(Some(identity))
    } else {
        Err(crate::runtime::err(
            "invalid_state",
            "launch lineage is invalid",
        ))
    }
}

pub(crate) fn fresh_id() -> Result<String, crate::proto::ErrorBody> {
    crate::private::random_hex(16)
        .map_err(|_| crate::runtime::err("internal", "cannot reserve a run identity"))
}

mod acp;
mod actions;
mod capture;
mod changes;
mod edit_store;
pub(crate) mod edits;
mod git;
mod git_journal;
mod git_scan;
mod paths;
mod push;
mod record;
mod reply;
mod retention;
mod store;
mod title_store;

pub(crate) use git::Prepared;
pub(crate) use record::Book;
