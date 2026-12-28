//! Agent profiles that survive a restart: the TOML profiles loaded through `agent.manifest_load`
//! (persisted in `agent-profiles.json`, a small owner-only versioned store in the state
//! directory) and the person's own files in `<config>/agents/*.toml`, read at startup.
//!
//! Order of application over the bundled profiles: persisted loads (oldest first), then the
//! config files, so a file the person keeps on disk wins over an earlier `agent.manifest_load`.
//! A file that is corrupt, from a newer build, or cannot be written follows the other stores
//! (`store_schema`): set aside or read-only, the daemon still starts.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{manifest::Store, now_ms, profile};
use crate::store_schema::{self, StoreStatus};

/// Schema of `agent-profiles.json`.
pub(super) const STORE_SCHEMA: u32 = 1;
const FILE: &str = "agent-profiles.json";
const MAX_ENTRIES: usize = 64;

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub sha256: String,
    pub source: String,
    pub text: String,
    pub loaded_ms: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct Data {
    #[serde(default)]
    profiles: Vec<Entry>,
}

/// The persisted loads, one entry per kind.
#[derive(Default)]
pub struct Persisted {
    file: Option<PathBuf>,
    pub status: StoreStatus,
    data: Data,
}

impl Persisted {
    /// Opens the store in `state_dir` (`None`: memory only).
    pub fn open(state_dir: Option<&Path>) -> Persisted {
        let Some(dir) = state_dir else {
            return Persisted::default();
        };
        let file = dir.join(FILE);
        let (data, status) =
            store_schema::open_as::<Data>(&file, STORE_SCHEMA, &|_, payload| Some(payload));
        Persisted {
            file: Some(file),
            status,
            data: data.unwrap_or_default(),
        }
    }

    /// Reads profiles for a command preview without claiming ownership of or changing state.
    pub fn read_only(state_dir: Option<&Path>) -> Persisted {
        let data = state_dir
            .map(|dir| {
                store_schema::read_only_as::<Data>(&dir.join(FILE), STORE_SCHEMA, &|_, payload| {
                    Some(payload)
                })
                .unwrap_or_default()
            })
            .unwrap_or_default();
        Persisted {
            file: None,
            status: StoreStatus {
                schema: STORE_SCHEMA,
                ..Default::default()
            },
            data,
        }
    }

    /// Records the profile loaded as `text` (replacing an earlier load of the same kind) and
    /// writes the file. A frozen store keeps the entry in memory only and says so in its status.
    pub fn record(&mut self, id: &str, text: &str, source: &str) {
        let entry = Entry {
            id: id.into(),
            sha256: crate::work::sha256_hex(text.as_bytes()),
            source: source.into(),
            text: text.into(),
            loaded_ms: now_ms(),
        };
        self.data.profiles.retain(|e| e.id != id);
        self.data.profiles.push(entry);
        let excess = self.data.profiles.len().saturating_sub(MAX_ENTRIES);
        self.data.profiles.drain(..excess);
        self.save();
    }

    /// Forgets the load whose text has this digest (a rollback undid it).
    pub fn forget(&mut self, sha256: &str) {
        let before = self.data.profiles.len();
        self.data.profiles.retain(|e| e.sha256 != sha256);
        if self.data.profiles.len() != before {
            self.save();
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.data.profiles
    }

    fn save(&mut self) {
        let Some(file) = &self.file else { return };
        if self.status.frozen.is_some() {
            self.status.note_dropped();
            return;
        }
        let r = store_schema::write_value(file, STORE_SCHEMA, &self.data);
        self.status.note_write(&r);
    }

    /// Whether what is in memory is also what the file holds.
    pub fn durable(&self) -> bool {
        self.file.is_some() && self.status.frozen.is_none() && self.status.write_error.is_none()
    }
}

impl Store {
    /// A store holding the bundled profiles, then the persisted loads from `state_dir`, then the
    /// files in `config_agents` (normally `<config>/agents`). Anything that is not accepted is
    /// left out and listed in `problems`; startup never fails.
    pub fn with_overrides(state_dir: Option<&Path>, config_agents: Option<&Path>) -> Store {
        Self::with_persisted_overrides(Persisted::open(state_dir), config_agents)
    }

    /// A read-only profile view for previews when no runtime owns the state directory.
    pub fn with_read_only_overrides(
        state_dir: Option<&Path>,
        config_agents: Option<&Path>,
    ) -> Store {
        Self::with_persisted_overrides(Persisted::read_only(state_dir), config_agents)
    }

    fn with_persisted_overrides(persisted: Persisted, config_agents: Option<&Path>) -> Store {
        let mut store = Store {
            persisted,
            ..Store::default()
        };
        let saved: Vec<Entry> = store.persisted.entries().to_vec();
        for e in saved {
            if let Err(why) = store.load(&e.text, &e.source, None) {
                store
                    .problems
                    .push(format!("saved profile {}: {why}", e.id));
            }
        }
        if let Some(dir) = config_agents {
            let (files, problems) = profile::read_dir(dir);
            store.problems.extend(problems);
            for (name, text) in files {
                if let Err(why) = store.load(&text, &format!("file:{name}"), None) {
                    store.problems.push(format!("{name}: {why}"));
                }
            }
        }
        // Startup loads are not something to roll back to.
        store.history.clear();
        store
    }

    /// Persists `text` when it is a TOML profile loaded through the action; `source` names where it
    /// came from. Called after a successful `load`.
    pub fn persist_profile(&mut self, text: &str, source: &str) {
        if let Ok(parsed) = profile::parse(text) {
            self.persisted.record(&parsed.id, text, source);
        }
    }
}
