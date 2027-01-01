//! File evidence claims belong to a run. Core samples the exact file in a repository
//! already associated with that run. These records do not grant filesystem access.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{edit_store::Evidence, git, record::Source};
use crate::{access, platform::now_ms, runtime::Runtime, sync::LockExt, vcs};

pub(super) const MAX_EDITS: usize = 64;
const MAX_PATH: usize = 512;
const MAX_BYTES: u64 = 4 << 20;
const MAX_SAMPLE_BYTES: u64 = 16 << 20;
const MAX_FILES_IN_REPLY: usize = 256;
const MAX_AGENTS_IN_REPLY: usize = 16;
const MAX_REPLY_BYTES: usize = 24 << 10;

type Claims = BTreeMap<String, Vec<(String, String, u64, Fingerprint)>>;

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
    change: ReviewChange,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Checkout {
    directory: git::Stamp,
    marker: git::Stamp,
    git_dir: git::Stamp,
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
            git_dir: git::identity(&vcs::checkout_git_dir(root)?.canonicalize().ok()?).ok()?,
            pointer_changed: meta.is_file().then(|| (meta.ctime(), meta.ctime_nsec())),
        })
    }

    pub(super) fn valid(&self) -> bool {
        [self.directory, self.marker, self.git_dir]
            .iter()
            .all(|&(dev, ino)| dev != 0 && ino != 0)
    }
}

/// Identity of the change whose writes were reported. The comparison is exact even when
/// two branches point to the same commit or a review uses a non-default base.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewChange {
    checkout: Checkout,
    head: String,
    branch: String,
    base: String,
}

fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

impl ReviewChange {
    fn read(root: &Path) -> Option<Self> {
        let checkout = Checkout::read(root)?;
        let branch = vcs::checkout_head(root)?.trim_end().to_owned();
        let head = vcs::git(root, &["rev-parse", "--verify", "HEAD"], None).ok()?;
        let base = vcs::baseline_of(root, None).ok()?;
        let change = Self {
            checkout,
            head,
            branch,
            base,
        };
        (change.valid()
            && Checkout::read(root) == Some(checkout)
            && vcs::checkout_head(root)?.trim_end() == change.branch)
            .then_some(change)
    }

    fn valid(&self) -> bool {
        self.checkout.valid()
            && oid(&self.head)
            && oid(&self.base)
            && ((self.branch.starts_with("ref: refs/heads/")
                && self.branch.len() <= MAX_PATH
                && !self.branch.chars().any(char::is_control))
                || self.branch == self.head)
    }

    fn context(&self) -> Option<String> {
        let bytes = serde_json::to_vec(self).ok()?;
        Some(format!("{:x}", Sha256::digest(bytes)))
    }
}

pub(crate) struct ReviewDiff {
    root: PathBuf,
    change: ReviewChange,
    prefix: PathBuf,
}

fn diff_prefix(root: &Path, path: &Path) -> Option<PathBuf> {
    let canonical = path.canonicalize().ok()?;
    let prefix = canonical.strip_prefix(root).ok()?;
    if prefix.as_os_str().is_empty() {
        return Some(PathBuf::new());
    }
    // Match Git's output convention without broadening a subdirectory diff.
    match vcs::git(
        path,
        &[
            "config",
            "--type=bool",
            "--default=false",
            "--get",
            "diff.relative",
        ],
        None,
    )
    .ok()?
    .as_str()
    {
        "true" => Some(prefix.to_path_buf()),
        "false" => Some(PathBuf::new()),
        _ => None,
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
    pub(super) fn valid(&self, repos: &[String], evidence: &Evidence) -> bool {
        repos
            .get(self.repo)
            .and_then(|repo| evidence.checkouts.get(repo))
            == Some(&self.change.checkout)
            && file_name(&self.path)
            && self.fingerprint.valid()
            && self.change.valid()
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
        let (live, occupants) = rt.review_live_runs();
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

    pub(crate) fn check_evidence(&self, book: &super::Book) -> Result<(), crate::proto::ErrorBody> {
        if book.rows.values().any(|row| {
            row.evidence.incomplete && row.repos.iter().any(|repo| Path::new(repo) == self.root)
        }) || self
            .evidence
            .as_ref()
            .is_some_and(|evidence| evidence_revisions(book, &self.root) != evidence.revisions)
        {
            return Err(Self::changed());
        }
        Ok(())
    }
}

fn evidence_revisions(book: &super::Book, root: &Path) -> BTreeMap<String, u64> {
    book.rows
        .values()
        .filter(|row| row.repos.iter().any(|repo| Path::new(repo) == root))
        .map(|row| (row.run_id.clone(), row.evidence.revision))
        .collect()
}

pub(crate) struct PaneEditBinding {
    pane: String,
    agent: String,
    run: String,
    group: u32,
    start: (u64, u64),
    peer: Option<crate::runtime::state::SocketPeer>,
}

impl PaneEditBinding {
    fn foreground_matches(&self, foreground: Option<i32>) -> bool {
        use crate::platform::process::start_identity;
        foreground == i32::try_from(self.group).ok()
            && start_identity(self.group) == Some(self.start)
            && self.peer.is_none_or(|peer| {
                start_identity(peer.pid) == Some(peer.start)
                    && rustix::process::Pid::from_raw(peer.pid as i32)
                        .and_then(|pid| rustix::process::getpgid(Some(pid)).ok())
                        .is_some_and(|group| group.as_raw_nonzero().get() as u32 == self.group)
            })
    }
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
            if row.repos.iter().any(|path| path == repo)
                && !row.evidence.checkouts.contains_key(repo)
            {
                row.evidence.checkouts.insert(repo.to_owned(), checkout);
                row.append(Source::Observed, "checkout_verified", json!({}));
                row.evidence.revision = row.revision;
            }
        });
    }

    pub(crate) fn remembered_run_checkout(&self, run: &str, repo: &str) -> bool {
        let expected = self
            .runs
            .locked()
            .rows
            .get(run)
            .and_then(|row| row.evidence.checkouts.get(repo))
            .copied();
        expected.is_some() && Checkout::read(Path::new(repo)) == expected
    }

    pub(crate) fn pane_edit_binding(
        &self,
        pane: &str,
        session: &str,
        kind: &str,
    ) -> Option<PaneEditBinding> {
        let handle = self.get(session).ok()?;
        if self
            .st
            .meta
            .locked()
            .get(session)
            .is_some_and(|m| m.off_this_machine())
        {
            return None;
        }
        let agents = self.agents.locked();
        let agent = agents.values().find(|agent| {
            agent.session == session && agent.pane.as_deref() == Some(pane) && agent.kind == kind
        })?;
        let (child, foreground) = handle.pids();
        let expected = agent
            .discovered_pgid
            .or_else(|| i32::try_from(child?).ok())?;
        let group = u32::try_from(expected).ok()?;
        let binding = PaneEditBinding {
            pane: pane.to_owned(),
            agent: agent.name.clone(),
            run: agent.run.id.clone(),
            group,
            start: crate::platform::process::start_identity(group)?,
            peer: crate::runtime::state::socket_peer(),
        };
        binding.foreground_matches(foreground).then_some(binding)
    }

    pub(crate) fn record_pane_edit(&self, binding: &PaneEditBinding, session: &str, path: &str) {
        let cwd = self.observe_agent_dir(&binding.agent, session);
        let mut places = super::super::places::PlacesRequestCache::new();
        self.scoped_agent_places_cached_at(&binding.agent, session, &mut places, cwd.as_deref());
        if places.validate_and_commit(self) {
            self.record_file_edit(
                &binding.run,
                session,
                None,
                cwd.as_deref(),
                path,
                Some(binding),
            );
        }
    }

    pub(crate) fn record_run_file_edit(&self, id: &str, session: &str, generation: u64, raw: &str) {
        self.record_file_edit(id, session, Some(generation), None, raw, None);
    }

    pub(crate) fn note_acp_edit_limit(&self, run: &str, session: &str, generation: u64) {
        self.update_run(run, |row| {
            if row.session == session
                && row.driver == "acp"
                && row.submission_generation == Some(generation)
                && !row.submission_settled
                && !row.evidence.incomplete
            {
                row.evidence.incomplete = true;
                row.append(Source::Reported, "file_edit", json!({}));
                row.evidence.revision = row.revision;
            }
        });
    }

    fn record_file_edit(
        &self,
        id: &str,
        session: &str,
        generation: Option<u64>,
        cwd: Option<&str>,
        raw: &str,
        pane: Option<&PaneEditBinding>,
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
            .filter(|(_, repo)| {
                row.evidence.checkouts.contains_key(*repo) && full.starts_with(repo)
            })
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
        let Some(change) = ReviewChange::read(repo) else {
            return;
        };
        if row
            .evidence
            .checkouts
            .get(repo.to_str().unwrap_or_default())
            != Some(&change.checkout)
        {
            return;
        }
        let mut remaining = MAX_BYTES;
        let Some(fingerprint) = fingerprint(self, repo, rel, &mut remaining) else {
            return;
        };
        if ReviewChange::read(repo).as_ref() != Some(&change) {
            return;
        }
        let edit = Edit {
            repo: repo_index,
            path: rel.into(),
            at_ms: now_ms(),
            fingerprint,
            change,
        };
        if !edit.valid(&row.repos, &row.evidence) {
            return;
        }
        let handle = pane.and_then(|_| self.get(session).ok());
        // The pane binding and exact run cannot be replaced between validation and append.
        let _agents = if let Some(binding) = pane {
            let agents = self.agents.locked();
            if !agents.get(&binding.agent).is_some_and(|agent| {
                agent.run.id == binding.run
                    && agent.session == session
                    && agent.pane.as_deref() == Some(&binding.pane)
            }) {
                return;
            }
            Some(agents)
        } else {
            None
        };
        let _model = if let Some(binding) = pane {
            let model = self.model.locked();
            if !model
                .panes
                .iter()
                .any(|pane| pane.id == binding.pane && pane.session == session)
                || handle
                    .as_ref()
                    .is_none_or(|handle| !binding.foreground_matches(handle.pids().1))
            {
                return;
            }
            Some(model)
        } else {
            None
        };
        self.update_run(id, |row| {
            if !live(row) {
                return;
            }
            let edits = &mut row.evidence.edits;
            edits.retain(|old| {
                old.repo != edit.repo || old.path != edit.path || old.change != edit.change
            });
            if edits.len() == MAX_EDITS {
                return;
            }
            edits.push_back(edit);
            row.evidence.incomplete |= edits.len() == MAX_EDITS;
            row.append(Source::Reported, "file_edit", json!({}));
            row.evidence.revision = row.revision;
        });
    }

    fn edit_run_is_live(&self, run: &str, session: &str) -> bool {
        self.get(session).map_or_else(
            |_| self.acp_run_is_running(run, session),
            |pty| !pty.has_exited(),
        )
    }

    fn review_live_runs(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        let occupants: Vec<_> = self
            .agents
            .locked()
            .values()
            .map(|agent| (agent.run.id.clone(), agent.session.clone()))
            .collect();
        let live = occupants
            .iter()
            .filter(|(run, session)| self.edit_run_is_live(run, session))
            .map(|(run, _)| run.clone())
            .collect();
        (live, occupants.into_iter().map(|(run, _)| run).collect())
    }

    pub(crate) fn prepare_review_recipient(
        &self,
        root: &Path,
        context: &str,
        run: &str,
        files: impl Iterator<Item = String>,
    ) -> Option<ReviewRecipient> {
        self.require_run_owner().ok()?;
        let (live, occupants) = self.review_live_runs();
        if !live.contains(run) {
            return None;
        }
        if live.len() == 1 {
            let recipient = ReviewRecipient {
                run: run.to_owned(),
                live,
                occupants,
                root: root.to_path_buf(),
                evidence: None,
            };
            recipient.check_evidence(&self.runs.locked()).ok()?;
            return Some(recipient);
        }
        let (root, change) = self.review_change(root)?;
        if change.context().as_deref() != Some(context) {
            return None;
        }
        let wanted: BTreeSet<_> = files.collect();
        if wanted.is_empty() || wanted.len() > MAX_FILES_IN_REPLY {
            return None;
        }
        let revisions = evidence_revisions(&self.runs.locked(), &root);
        let (claims, incomplete) = self.file_claims(&root, &change, &wanted);
        if incomplete {
            return None;
        }
        let mut files = Vec::new();
        for path in wanted {
            let [(_, owner, _, recorded)] = claims.get(&path)?.as_slice() else {
                return None;
            };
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

    fn review_change(&self, path: &Path) -> Option<(PathBuf, ReviewChange)> {
        let root = PathBuf::from(self.authorized_checkout_root(path)?);
        let change = ReviewChange::read(&root)?;
        Some((root, change))
    }

    pub(crate) fn review_diff(&self, path: &Path) -> Option<ReviewDiff> {
        let (root, change) = self.review_change(path)?;
        let prefix = diff_prefix(&root, path)?;
        Some(ReviewDiff {
            root,
            change,
            prefix,
        })
    }

    /// Add metadata only for files already in this diff and runs the caller can see.
    pub(crate) fn attach_file_attribution(
        &self,
        path: &Path,
        before: Option<ReviewDiff>,
        changes: &mut Value,
        limit: usize,
    ) {
        changes["attribution_available"] = json!(true);
        let Some(ReviewDiff {
            root,
            change,
            prefix,
        }) = before
        else {
            return;
        };
        if changes["base"].as_str() != Some(change.base.as_str()) {
            return;
        }
        let named: BTreeMap<_, _> = changes["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| {
                let name = listed_path(file["path"].as_str()?)?;
                let checkout_path = prefix.join(&name).to_str()?.to_owned();
                file_name(&checkout_path).then_some((checkout_path, name))
            })
            .collect();
        let wanted = named.keys().cloned().collect();
        let (files, incomplete) = self.file_claims(&root, &change, &wanted);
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
            let Some(path) = named.get(&path) else {
                continue;
            };
            let bytes =
                serde_json::to_vec(&(&path, &entry)).map_or(usize::MAX, |bytes| bytes.len());
            if bytes > budget {
                continue;
            }
            budget -= bytes;
            attribution.insert(path.clone(), entry);
        }
        if ReviewChange::read(&root).as_ref() == Some(&change)
            && diff_prefix(&root, path).as_ref() == Some(&prefix)
            && let Some(context) = change.context()
        {
            changes["attribution_context"] = json!(context);
            if incomplete || attribution.len() != count {
                changes["attribution_truncated"] = json!(true);
            }
            if !attribution.is_empty() {
                changes["attribution"] = Value::Object(attribution);
            }
        }
    }

    fn file_claims(
        &self,
        root: &Path,
        change: &ReviewChange,
        wanted: &BTreeSet<String>,
    ) -> (Claims, bool) {
        let Some(repo) = root.to_str() else {
            return (Claims::new(), true);
        };
        let owner = self.require_run_owner().is_ok();
        let caller = access::current();
        let live = (!owner).then(|| {
            let ambient = access::ambient();
            let bindings = self
                .agents
                .locked()
                .values()
                .map(|ag| {
                    (
                        ag.run.id.clone(),
                        ag.name.clone(),
                        ag.session.clone(),
                        ag.pane.clone(),
                    )
                })
                .collect::<Vec<_>>();
            bindings
                .into_iter()
                .filter(|(run, name, session, pane)| {
                    let target = json!({"agent": name});
                    std::iter::once(&caller)
                        .chain(ambient.as_ref())
                        .all(|scope| {
                            scope
                                .sessions
                                .as_ref()
                                .is_none_or(|ids| ids.contains(session))
                                && scope.panes.as_ref().is_none_or(|ids| {
                                    pane.as_ref().is_some_and(|id| ids.contains(id))
                                })
                                && self.gate(scope, "agent.get", &target).is_ok()
                        })
                        && self.edit_run_is_live(run, session)
                })
                .map(|(run, name, session, pane)| (run, (name, session, pane)))
                .collect::<BTreeMap<_, _>>()
        });

        let mut files = Claims::new();
        let mut incomplete = false;
        let agents = live.as_ref().map(|_| self.agents.locked());
        let book = self.runs.locked();
        for row in book.rows.values() {
            if let Some(live) = &live
                && (!row.is_live()
                    || !live.get(&row.run_id).is_some_and(|(name, session, pane)| {
                        *name == row.agent
                            && *session == row.session
                            && *pane == row.pane
                            && agents
                                .as_ref()
                                .and_then(|agents| agents.get(name))
                                .is_some_and(|agent| {
                                    agent.run.id == row.run_id
                                        && agent.session == row.session
                                        && agent.pane == row.pane
                                })
                    }))
            {
                continue;
            }
            let Some(index) = row.repos.iter().position(|path| path == repo) else {
                continue;
            };
            incomplete |= row.evidence.incomplete;
            if row.evidence.checkouts.get(repo) != Some(&change.checkout) {
                continue;
            }
            for edit in &row.evidence.edits {
                if edit.repo == index && edit.change == *change && wanted.contains(&edit.path) {
                    files.entry(edit.path.clone()).or_default().push((
                        row.agent.clone(),
                        row.run_id.clone(),
                        edit.at_ms,
                        edit.fingerprint.clone(),
                    ));
                }
            }
        }
        (files, incomplete)
    }
}
