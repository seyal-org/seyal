//! Opt-in evidence of a checkout, tied to the directory identities at first sight.
//! Discovery and reported paths are display hints. Neither authorizes reading another checkout.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use super::{changes, push};
use crate::{
    runtime::Runtime,
    vcs::{self, run_refs},
};

pub(super) const MAX_LINKS: usize = 8;
pub(super) const MAX_AUTHORIZED_ROOTS: usize = 16;
pub(super) const MAX_REWRITES: usize = 32;
pub(super) const MAX_PATH: usize = 2048;
pub(super) type Stamp = (u64, u64);

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Created,
    Started,
    Observed,
    Reported,
    Candidate,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Anchor {
    pub common: PathBuf,
    identity: Stamp,
    checkout: Stamp,
    pub base: String,
    pub initial: String,
    pub head: String,
    pub end: String,
    pub known: Vec<String>,
    pub remote: push::Cursor,
    pub rewritten: Vec<String>,
    pub changes: changes::Summary,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Link {
    pub path: PathBuf,
    pub kind: Kind,
    pub anchor: Option<Anchor>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AuthorizedRoot {
    pub path: PathBuf,
    pub identity: Stamp,
    #[serde(default)]
    pub source: RootSource,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RootSource {
    Launch,
    #[default]
    OwnerConfigured,
}

impl AuthorizedRoot {
    pub(super) fn valid(&self) -> bool {
        clean(&self.path) && self.identity.0 != 0 && self.identity.1 != 0
    }
}

pub(crate) struct Prepared {
    pub(super) link: Option<io::Result<Link>>,
    pub(super) launch_roots: Vec<AuthorizedRoot>,
}

pub(super) fn identity(path: &Path) -> io::Result<Stamp> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir()
        || meta.uid() != crate::platform::sys::euid()
        || !clean(path)
        || path.canonicalize()? != path
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok((meta.dev(), meta.ino()))
}

fn clean(p: &Path) -> bool {
    p.is_absolute()
        && p.to_str()
            .is_some_and(|s| s.len() <= MAX_PATH && !s.chars().any(char::is_control))
}

pub(super) fn common_dir(root: &Path) -> io::Result<PathBuf> {
    let raw = vcs::git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        None,
    )
    .map_err(io::Error::other)?;
    Path::new(&raw).canonicalize()
}

pub(super) fn known(root: &Path) -> io::Result<Vec<PathBuf>> {
    // Use NUL records. An embedded newline in a filename cannot synthesize a second checkout.
    let out = vcs::git(root, &["worktree", "list", "--porcelain", "-z"], None)
        .map_err(io::Error::other)?;
    let dirs = out
        .split('\0')
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(PathBuf::from)
        .filter(|p| clean(p))
        .take(129)
        .collect::<Vec<_>>();
    if dirs.len() > 128 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(dirs)
}

pub(super) fn fingerprint(path: &Path) -> String {
    super::super::sha_hex(&[&path.to_string_lossy()])[..24].to_owned()
}

impl Anchor {
    pub(super) fn verify_common(&self) -> io::Result<()> {
        if identity(&self.common)? != self.identity {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }

    pub(super) fn verify_root(&self, root: &Path) -> io::Result<()> {
        self.verify_common()?;
        if identity(root)? != self.checkout
            || common_dir(root)? != self.common
            || vcs::root_of(root)? != root
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }

    pub(super) fn same_repo(&self, other: &Self) -> bool {
        self.identity == other.identity && self.common == other.common
    }

    pub(super) fn refs(&self, index: usize) -> BTreeMap<String, String> {
        let mut refs = BTreeMap::new();
        for (name, id) in [
            ("base", &self.base),
            ("initial", &self.initial),
            ("head", &self.head),
            ("end", &self.end),
        ] {
            refs.insert(leaf(index, name), id.clone());
        }
        for id in &self.rewritten {
            refs.insert(leaf(index, &format!("rewritten/{id}")), id.clone());
        }
        refs
    }

    pub(super) fn validate(&self) -> bool {
        clean(&self.common)
            && self.known.len() <= 128
            && self
                .known
                .iter()
                .all(|s| s.len() == 24 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && self.rewritten.len() <= MAX_REWRITES
            && self.remote.valid()
            && self.changes.valid()
            && [&self.base, &self.initial, &self.head, &self.end]
                .into_iter()
                .chain(&self.rewritten)
                .all(|id| run_refs::oid(id))
    }
}

pub(super) fn leaf(index: usize, name: &str) -> String {
    if index == 0 {
        name.into()
    } else {
        format!("linked/{index}/{name}")
    }
}

impl Link {
    pub(super) fn valid(&self) -> bool {
        clean(&self.path)
            && match self.kind {
                Kind::Candidate | Kind::Reported => self.anchor.is_none(),
                _ => self.anchor.as_ref().is_some_and(Anchor::validate),
            }
    }

    pub(super) fn view(&self, run: &str, index: usize) -> Value {
        let mut out = json!({"path":self.path,"worktree":index,"link_kind":self.kind,
            "earlier_changes":if matches!(self.kind,Kind::Created|Kind::Started){"excluded"}else{"untracked"},
            "exclusive_writer_verified":false,"available":self.anchor.is_some()});
        if let Some(a) = &self.anchor {
            out["base"] = json!(a.base);
            out["initial"] = json!(a.initial);
            out["head"] = json!(a.head);
            out["end"] = json!(a.end);
            out["pinned_refs"] = json!(
                a.refs(index)
                    .into_iter()
                    .map(|(leaf, id)| (
                        crate::vcs::private_ref(format_args!("runs/{run}/{leaf}")),
                        id
                    ))
                    .collect::<BTreeMap<_, _>>()
            );
            out["files"] = json!(a.changes.files);
            out["commits"] = json!(a.changes.commits);
            out["truncated"] = json!(a.changes.truncated);
            out["push_history_complete"] = json!(a.remote.complete);
        }
        out
    }
}

impl Runtime {
    pub(super) fn git_enabled(&self) -> bool {
        self.run_setting("runs.enabled")
            && self.run_setting("runs.git_evidence")
            && self.state_lock_status() == "held"
    }

    /// Snapshot from the validated launch arguments *before* starting the process. Do not
    /// publish any refs if the launch fails. Never derive a grant from a reported directory.
    pub(crate) fn prepare_run_git(&self, p: &Value) -> Option<Prepared> {
        if !self.git_enabled() {
            return None;
        }
        let dir = Path::new(p["cwd"].as_str()?);
        let launch = dir.canonicalize().ok()?;
        let kind = if p["worktree_created"].is_object() {
            Kind::Created
        } else {
            Kind::Started
        };
        let mut launch_roots = Vec::new();
        if let Ok(stamp) = identity(&launch) {
            launch_roots.push(AuthorizedRoot {
                path: launch.clone(),
                identity: stamp,
                source: RootSource::Launch,
            });
        }
        launch_roots.extend(
            self.read_roots()
                .into_iter()
                .filter_map(|path| {
                    let path = path.canonicalize().ok()?;
                    let identity = identity(&path).ok()?;
                    Some(AuthorizedRoot {
                        path,
                        identity,
                        source: RootSource::OwnerConfigured,
                    })
                })
                .take(MAX_AUTHORIZED_ROOTS.saturating_sub(launch_roots.len())),
        );
        let link = vcs::repo_of(&launch).map(|(root, _)| self.first_link(&root, kind));
        Some(Prepared { link, launch_roots })
    }

    pub(super) fn first_link(&self, dir: &Path, kind: Kind) -> io::Result<Link> {
        let path = dir.canonicalize()?;
        let checkout = identity(&path)?;
        if !self.git_enabled()
            || self.authorize_repo(&path).is_err()
            || vcs::root_of(&path)? != path
            || self.scrub_text(&path.to_string_lossy()) != path.to_string_lossy()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let common = common_dir(&path)?;
        // A nested `.git` pointer may redirect Git's object directory outside the checkout's
        // authorized root. Check that resolved directory before reading refs or objects.
        self.authorize_repo(&common)
            .map_err(|_| io::Error::from(io::ErrorKind::PermissionDenied))?;
        let common_stamp = identity(&common)?;
        if self.scrub_text(&common.to_string_lossy()) != common.to_string_lossy() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let base = vcs::resolve(&path, "HEAD").map_err(io::Error::other)?;
        let initial = vcs::snapshot_tree(&path).map_err(io::Error::other)?;
        let known = known(&path)?.iter().map(|p| fingerprint(p)).collect();
        let remote = push::Cursor::baseline(&path);
        let anchor = Anchor {
            common,
            identity: common_stamp,
            checkout,
            base: base.clone(),
            head: base,
            initial: initial.clone(),
            end: initial,
            known,
            remote,
            rewritten: Vec::new(),
            changes: changes::Summary::default(),
        };
        anchor.verify_root(&path)?;
        if vcs::resolve(&path, "HEAD").ok().as_ref() != Some(&anchor.base) || !anchor.validate() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Link {
            path,
            kind,
            anchor: Some(anchor),
        })
    }
}
