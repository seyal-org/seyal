//! File evidence claims belong to a run. Core samples the exact file in a repository
//! already associated with that run. These records do not grant filesystem access.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{git, record::Source};
use crate::{access, platform::now_ms, runtime::Runtime, sync::LockExt};

pub(super) const MAX_EDITS: usize = 64;
const MAX_PATH: usize = 512;
const MAX_BYTES: u64 = 4 << 20;
const MAX_SAMPLE_BYTES: u64 = 16 << 20;
const MAX_FILES_IN_REPLY: usize = 256;
const MAX_AGENTS_IN_REPLY: usize = 16;
const MAX_REPLY_BYTES: usize = 24 << 10;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Fingerprint {
    Missing,
    Sha256(String),
}

impl Fingerprint {
    fn valid(&self) -> bool {
        match self {
            Self::Missing => true,
            Self::Sha256(hash) => hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edit {
    repo: usize,
    path: String,
    at_ms: u64,
    fingerprint: Fingerprint,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Checkout {
    directory: git::Stamp,
    marker: git::Stamp,
    pointer_changed: Option<(i64, i64)>,
}

impl Checkout {
    fn read(root: &Path) -> Option<Self> {
        let directory = git::identity(root).ok()?;
        let meta = root.join(".git").symlink_metadata().ok()?;
        if !meta.is_file() && !meta.is_dir() {
            return None;
        }
        Some(Self {
            directory,
            marker: (meta.dev(), meta.ino()),
            pointer_changed: meta.is_file().then(|| (meta.ctime(), meta.ctime_nsec())),
        })
    }

    pub(super) fn valid(&self) -> bool {
        [self.directory, self.marker]
            .iter()
            .all(|&(dev, ino)| dev != 0 && ino != 0)
    }
}

fn file_name(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_PATH
        && !path.starts_with(['/', '-'])
        && !path.chars().any(char::is_control)
        && !path.contains('\u{fffd}')
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}

impl Edit {
    pub(super) fn valid(&self, row: &super::record::Record) -> bool {
        row.repos
            .get(self.repo)
            .is_some_and(|repo| row.verified_repos.contains_key(repo))
            && file_name(&self.path)
            && self.fingerprint.valid()
    }
}

fn fingerprint(rt: &Runtime, root: &Path, rel: &str, remaining: &mut u64) -> Option<Fingerprint> {
    let full = root.join(rel);
    let mut parent = full.parent()?;
    // A deleted file may have lost empty parent directories too. Qualify the nearest
    // existing parent, then walk the original name with no links from the checkout root.
    while parent
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        parent = parent.parent()?;
    }
    if parent.canonicalize().ok()?.as_path() != parent
        || rt.authorized_checkout_root(parent).as_deref() != root.to_str()
    {
        return None;
    }
    let mut file = match rt.open_read_below(root, Path::new(rel)) {
        Ok(file) => file,
        Err(e) if e.code == "not_found" => return Some(Fingerprint::Missing),
        Err(_) => return None,
    };
    let stamp = |m: std::fs::Metadata| {
        (
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
            m.dev(),
            m.ino(),
        )
    };
    let before = stamp(file.metadata().ok()?);
    if before.0 > MAX_BYTES || before.0 > *remaining {
        return None;
    }
    *remaining -= before.0;
    let mut hash = Sha256::new();
    let mut buffer = [0; 16 * 1024];
    let mut read = 0;
    loop {
        let n = file.read(&mut buffer).ok()?;
        if n == 0 {
            break;
        }
        read += n as u64;
        if read > before.0 {
            return None;
        }
        hash.update(&buffer[..n]);
    }
    let current = rt
        .open_read_below(root, Path::new(rel))
        .ok()?
        .metadata()
        .ok()?;
    (read == before.0 && stamp(current) == before)
        .then(|| Fingerprint::Sha256(format!("{:x}", hash.finalize())))
}

/// git diff's name-status uses C quoting for some UTF-8 names. Invalid and control
/// names are omitted, as they cannot be selected or used for review actions.
fn listed_path(path: &str) -> Option<String> {
    let Some(quoted) = path.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return file_name(path).then(|| path.to_owned());
    };
    let mut bytes = quoted.bytes();
    let mut out = Vec::with_capacity(quoted.len());
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        out.push(match bytes.next()? {
            b'"' => b'"',
            b'\\' => b'\\',
            first @ b'0'..=b'3' => {
                let second = bytes.next()?.checked_sub(b'0').filter(|n| *n < 8)?;
                let third = bytes.next()?.checked_sub(b'0').filter(|n| *n < 8)?;
                (first - b'0') * 64 + second * 8 + third
            }
            _ => return None,
        });
    }
    String::from_utf8(out).ok().filter(|path| file_name(path))
}

impl Runtime {
    /// Keep the first qualified checkout at a pathname for this run. A later directory
    /// or Git-marker replacement at the same path cannot inherit that identity.
    pub(crate) fn remember_run_checkout(&self, run: &str, repo: &str) {
        if repo.len() > git::MAX_PATH || self.scrub_text(repo) != repo {
            return;
        }
        let Some(checkout) = Checkout::read(Path::new(repo)) else {
            return;
        };
        self.update_run(run, |row| {
            if row.repos.iter().any(|path| path == repo) && !row.verified_repos.contains_key(repo) {
                row.verified_repos.insert(repo.to_owned(), checkout);
                row.append(Source::Observed, "checkout_verified", json!({}));
            }
        });
    }

    pub(crate) fn remembered_run_checkout(&self, run: &str, repo: &str) -> bool {
        let expected = self
            .runs
            .locked()
            .rows
            .get(run)
            .and_then(|row| row.verified_repos.get(repo))
            .copied();
        expected.is_some() && Checkout::read(Path::new(repo)) == expected
    }

    pub(crate) fn record_pane_edit(&self, pane: &str, session: &str, kind: &str, path: &str) {
        let run = self.agents.locked().values().find_map(|agent| {
            (agent.session == session && agent.pane.as_deref() == Some(pane) && agent.kind == kind)
                .then(|| (agent.run.id.clone(), agent.name.clone()))
        });
        let Some((run, name)) = run else { return };
        if self
            .st
            .meta
            .locked()
            .get(session)
            .is_some_and(|m| m.host.is_some())
        {
            return;
        }
        let cwd = self.observe_agent_dir(&name, session);
        let mut places = super::super::places::PlacesRequestCache::new();
        self.scoped_agent_places_cached_at(&name, session, &mut places, cwd.as_deref());
        places.validate_and_commit(self);
        self.record_run_file_edit(&run, session, None, cwd.as_deref(), path);
    }

    pub(crate) fn record_run_file_edit(
        &self,
        id: &str,
        session: &str,
        generation: Option<u64>,
        cwd: Option<&str>,
        raw: &str,
    ) {
        if raw.is_empty()
            || raw.len() > git::MAX_PATH
            || self.scrub_text(raw) != raw
            || Path::new(raw)
                .components()
                .any(|c| c == Component::ParentDir)
        {
            return;
        }
        let Ok(row) = self.run_record(id) else { return };
        let live = |row: &super::record::Record| {
            row.session == session
                && row.is_live()
                && generation.is_none_or(|generation| {
                    row.driver == "acp"
                        && row.submission_generation == Some(generation)
                        && !row.submission_settled
                })
        };
        if !live(&row) {
            return;
        }

        let path = Path::new(raw);
        let location = cwd.or_else(|| {
            (row.driver == "acp")
                .then(|| row.home["path"].as_str())
                .flatten()
        });
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else if let Some(location) = location {
            Path::new(location).join(path)
        } else {
            return;
        };
        let Some((repo_index, repo)) = row
            .repos
            .iter()
            .enumerate()
            .filter(|(_, repo)| row.verified_repos.contains_key(*repo) && full.starts_with(repo))
            .max_by_key(|(_, repo)| repo.len())
        else {
            return;
        };
        let repo = Path::new(repo);
        let Some(rel) = full
            .strip_prefix(repo)
            .ok()
            .and_then(Path::to_str)
            .filter(|p| file_name(p))
        else {
            return;
        };
        if repo
            .to_str()
            .is_none_or(|repo| self.scrub_text(repo) != repo)
            || self.authorized_checkout_root(repo).as_deref() != repo.to_str()
        {
            return;
        }
        let Some(checkout) = Checkout::read(repo) else {
            return;
        };
        if row.verified_repos.get(repo.to_str().unwrap_or_default()) != Some(&checkout) {
            return;
        }
        let mut remaining = MAX_BYTES;
        let Some(fingerprint) = fingerprint(self, repo, rel, &mut remaining) else {
            return;
        };
        if Checkout::read(repo) != Some(checkout) {
            return;
        }
        let edit = Edit {
            repo: repo_index,
            path: rel.into(),
            at_ms: now_ms(),
            fingerprint,
        };
        if !edit.valid(&row) {
            return;
        }
        self.update_run(id, |row| {
            if !live(row) {
                return;
            }
            row.edits
                .retain(|old| old.repo != edit.repo || old.path != edit.path);
            if row.edits.len() == MAX_EDITS {
                row.edits.pop_front();
            }
            row.edits.push_back(edit);
            row.append(Source::Reported, "file_edit", json!({}));
        });
    }

    /// Add metadata only for files already in this diff and runs the caller is entitled to see.
    pub(crate) fn attach_file_attribution(&self, path: &Path, changes: &mut Value, limit: usize) {
        let Some(root) = self.authorized_checkout_root(path).map(PathBuf::from) else {
            return;
        };
        let Some(checkout) = Checkout::read(&root) else {
            return;
        };
        let Some(repo) = root.to_str() else { return };
        let wanted: BTreeSet<String> = changes["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| listed_path(file["path"].as_str()?))
            .collect();
        let caller = access::current();
        // Repo permission does not include permission to read agents' identities. Require
        // the grant's existing agent read privilege as well as any target limits below.
        if !access::acts_for_person(&caller)
            && (!caller.allows_action("agent.get")
                || (!caller.restricted()
                    && caller.authorize("agent.get", "read", &Value::Null).is_err()))
        {
            return;
        }

        let mut files = BTreeMap::<String, Vec<_>>::new();
        {
            let book = self.runs.locked();
            for row in book.rows.values() {
                if caller
                    .sessions
                    .as_ref()
                    .is_some_and(|sessions| !sessions.contains(&row.session))
                    || caller.panes.as_ref().is_some_and(|panes| {
                        row.pane.as_ref().is_none_or(|pane| !panes.contains(pane))
                    })
                {
                    continue;
                }
                if row.verified_repos.get(repo) != Some(&checkout) {
                    continue;
                }
                let Some(index) = row.repos.iter().position(|path| path == repo) else {
                    continue;
                };
                for edit in &row.edits {
                    if edit.repo == index && wanted.contains(&edit.path) {
                        files.entry(edit.path.clone()).or_default().push((
                            row.agent.clone(),
                            row.run_id.clone(),
                            edit.at_ms,
                            edit.fingerprint.clone(),
                        ));
                    }
                }
            }
        }
        if files.is_empty() {
            return;
        }
        let capacity = seyal_protocol::limits::METADATA_FRAME_BYTES.saturating_sub(
            serde_json::to_vec(changes)
                .map_or(usize::MAX, |bytes| bytes.len())
                .saturating_add(2048),
        );
        let mut budget = limit.min(capacity).min(MAX_REPLY_BYTES);
        let mut sample_bytes = MAX_SAMPLE_BYTES;
        let count = files.len();
        let mut attribution = serde_json::Map::new();
        for (path, mut evidence) in files.into_iter().take(MAX_FILES_IN_REPLY) {
            let current = fingerprint(self, &root, &path, &mut sample_bytes);
            let changed = current
                .as_ref()
                .map(|now| !evidence.iter().any(|(_, _, _, recorded)| now == recorded));
            evidence.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
            let more = evidence.len() > MAX_AGENTS_IN_REPLY;
            let agents: Vec<_> = evidence.into_iter().take(MAX_AGENTS_IN_REPLY)
                .map(|(agent, run_id, at_ms, _)| json!({ "agent":agent, "run_id":run_id, "at_ms":at_ms }))
                .collect();
            let entry = json!({"agents":agents,"changed_since":changed,"more":more});
            let bytes =
                serde_json::to_vec(&(&path, &entry)).map_or(usize::MAX, |bytes| bytes.len());
            if bytes > budget {
                continue;
            }
            budget -= bytes;
            attribution.insert(path, entry);
        }
        if Checkout::read(&root) == Some(checkout) {
            if attribution.len() != count {
                changes["attribution_truncated"] = json!(true);
            }
            if !attribution.is_empty() {
                changes["attribution"] = Value::Object(attribution);
            }
        }
    }
}
