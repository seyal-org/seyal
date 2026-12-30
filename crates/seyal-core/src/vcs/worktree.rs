//! Worktree discovery with ownership checks and provenance, change review from a recorded
//! starting state, and checkpoint diff/preview/verified restore (AGT-027..030, 048, 049).
//!
//! Everything is the git CLI plus private refs under the channel’s namespace; nothing here touches the
//! user's index, HEAD or branches except where an action says so (creating a worktree adds a
//! branch; restoring rewrites the working directory after a safety snapshot).

use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::vcs::{git, private_ref, resolve, snapshot_tree, valid};

type R<T> = Result<T, String>;

const MAX_LIST: usize = 200;
const MAX_LOG: usize = 50;
const MAX_FILES: usize = 2000;

/// Whether `path` is owned by the user running Core.
pub fn owner_ok(path: &Path) -> bool {
    owner_is(path, crate::platform::sys::euid())
}

/// Whether `path` is owned by `uid` (split out so a different owner can be tested).
pub fn owner_is(path: &Path, uid: u32) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.uid() == uid)
}

fn clean_text(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

pub(crate) fn common_dir(top: &Path) -> R<PathBuf> {
    let c = PathBuf::from(git(top, &["rev-parse", "--git-common-dir"], None)?);
    Ok(if c.is_absolute() { c } else { top.join(c) })
}

fn prov_file(common: &Path, name: &str) -> PathBuf {
    common
        .join(seyal_client::channel::DIR)
        .join("worktrees")
        .join(format!("{name}.json"))
}

fn read_prov(common: &Path, name: &str) -> Option<Value> {
    if !valid(name) {
        return None;
    }
    serde_json::from_slice(&crate::private::read_regular(
        &prov_file(common, name),
        1 << 20,
    )?)
    .ok()
}

fn top_of(repo: &Path, trust: &[PathBuf]) -> R<PathBuf> {
    if !repo.is_dir() {
        return Err(format!(
            "not_a_repository: {} is not a folder that exists",
            repo.display()
        ));
    }
    // Checked before git runs: git itself refuses a repository owned by someone else.
    if !owner_ok(repo) && !trust.iter().any(|t| t == repo) {
        return Err(format!(
            "untrusted_ownership: {} is not owned by you; pass trust:[path] for exactly that path to override",
            repo.display()
        ));
    }
    let top = match git(repo, &["rev-parse", "--show-toplevel"], None) {
        Ok(top) => PathBuf::from(top),
        // A bare repository has no working tree: its own folder stands for it.
        Err(_) if is_bare(repo) => std::fs::canonicalize(repo).map_err(|e| e.to_string())?,
        Err(e) if e.contains("not a git repository") => {
            return Err(format!(
                "not_a_repository: {} is not a Git repository",
                repo.display()
            ));
        }
        Err(e) => return Err(e),
    };
    if !owner_ok(&top) && !trust.iter().any(|t| t == &top || t == repo) {
        return Err(format!(
            "untrusted_ownership: {} is not owned by you; pass trust:[path] for exactly that path to override",
            top.display()
        ));
    }
    Ok(top)
}

pub(crate) fn is_bare(dir: &Path) -> bool {
    git(dir, &["rev-parse", "--is-bare-repository"], None).is_ok_and(|v| v == "true")
}

/// Production retains its existing checkout layout. Other channels use a
/// channel subdirectory so the same worktree name can coexist in one repository.
fn default_path(top: &Path, name: &str, bare: bool) -> Option<PathBuf> {
    let parent = if bare {
        if seyal_client::channel::RELEASE {
            return Some(top.parent()?.join(name));
        }
        top.parent()?
            .join(format!(".{}-worktrees", seyal_client::channel::DIR))
            .join(top.file_name()?)
    } else {
        let mut parent = top.join("worktrees");
        if !seyal_client::channel::RELEASE {
            parent.push(format!(".{}", seyal_client::channel::DIR));
        }
        parent
    };
    Some(parent.join(name))
}

/// Look up only a record for this checkout. Git can list several checkout paths
/// with the same basename, including paths managed by a different channel.
fn provenance_for(common: &Path, path: &Path, name: &str) -> Option<Value> {
    let prov = read_prov(common, name)?;
    (Path::new(prov["path"].as_str()?) == path).then_some(prov)
}

pub(crate) fn recorded_baseline(path: &Path) -> Option<String> {
    let roots = git(
        path,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
            "--show-toplevel",
        ],
        None,
    )
    .ok()?;
    let (common, top) = roots.split_once('\n')?;
    let top = Path::new(top);
    let name = top.file_name()?.to_str()?;
    provenance_for(Path::new(common), top, name)?;
    git(
        top,
        &["rev-parse", &private_ref(format_args!("base/{name}"))],
        None,
    )
    .ok()
}

/// The main repository's root for any folder inside it or inside one of its linked worktrees,
/// so every checkout of one repository names the same root. `None` for a folder that is no
/// repository, or one owned by someone else (refused, as everywhere else here).
pub(crate) fn main_root(path: &Path) -> Option<PathBuf> {
    let top = top_of(path, &[]).ok()?;
    let common = std::fs::canonicalize(common_dir(&top).ok()?).ok()?;
    // The main checkout is the common git directory's parent.
    if common.file_name().is_some_and(|n| n == ".git") {
        return std::fs::canonicalize(common.parent()?).ok();
    }
    // The git directory lives elsewhere. A checkout that owns it is the main one.
    let own = git(&top, &["rev-parse", "--git-dir"], None).ok()?;
    let own = std::fs::canonicalize(top.join(own)).ok()?;
    if own == common {
        return std::fs::canonicalize(&top).ok();
    }
    // A linked worktree of a bare repository is named by the bare folder. With a separate git
    // directory, git does not record where the main checkout is, so such a linked worktree
    // stands as itself.
    let bare = git(&common, &["rev-parse", "--is-bare-repository"], None).ok()? == "true";
    std::fs::canonicalize(if bare { common } else { top }).ok()
}

/// Worktrees of a repository with validity, ownership and provenance. The first entry is the
/// base checkout. Entries owned by someone else are listed as untrusted and unusable unless
/// their exact path is in `trust`.
pub fn list(repo: &Path, trust: &[PathBuf]) -> R<Value> {
    let top = top_of(repo, trust)?;
    let common = common_dir(&top)?;
    let out = git(&top, &["worktree", "list", "--porcelain"], None)?;
    let mut entries: Vec<Value> = vec![];
    for (i, block) in out
        .split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .enumerate()
    {
        if i >= MAX_LIST {
            break;
        }
        let (mut path, mut head, mut branch) = (None, None, None);
        let (mut detached, mut bare, mut locked, mut prunable) = (false, false, None, None);
        for l in block.lines() {
            if let Some(v) = l.strip_prefix("worktree ") {
                path = Some(v.to_string());
            } else if let Some(v) = l.strip_prefix("HEAD ") {
                head = Some(v.to_string());
            } else if let Some(v) = l.strip_prefix("branch ") {
                branch = Some(v.strip_prefix("refs/heads/").unwrap_or(v).to_string());
            } else if l == "detached" {
                detached = true;
            } else if l == "bare" {
                bare = true;
            } else if l.starts_with("locked") {
                locked = Some(clean_text(
                    l.strip_prefix("locked").unwrap_or("").trim(),
                    200,
                ));
            } else if l.starts_with("prunable") {
                prunable = Some(clean_text(
                    l.strip_prefix("prunable").unwrap_or("").trim(),
                    200,
                ));
            }
        }
        let Some(path) = path else { continue };
        let p = PathBuf::from(&path);
        let exists = p.is_dir();
        let trusted = !exists || owner_ok(&p) || trust.iter().any(|t| t == &p);
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let prov = (i > 0).then(|| provenance_for(&common, &p, name)).flatten();
        entries.push(
            json!({"path": path, "name": name, "is_base": i == 0, "head": head, "branch": branch,
            "detached": detached, "bare": bare, "locked": locked, "prunable": prunable,
            "exists": exists, "owner_trusted": trusted,
            "valid": exists && trusted && prunable.is_none() && !bare,
            "provenance": prov}),
        );
    }
    let base = entries.first().map(|e| e["path"].clone());
    Ok(json!({"repo": top, "base": base, "worktrees": entries, "source": "observed"}))
}

pub struct Create<'a> {
    pub name: &'a str,
    pub base: Option<&'a str>,
    pub branch: Option<&'a str>,
    pub path: Option<&'a str>,
    pub group: Option<&'a str>,
    pub by: Option<&'a str>,
}

pub struct Made {
    pub name: String,
    pub path: PathBuf,
    pub branch: String,
    pub baseline: String,
    pub existing_branch: bool,
}

fn ensure_excluded(top: &Path, common: &Path) -> R<()> {
    let exclude = common.join("info/exclude");
    // A link where the exclude file belongs is refused, not written through (HNC-01).
    if std::fs::symlink_metadata(&exclude).is_ok_and(|m| !m.file_type().is_file()) {
        return Err(format!(
            "{} is not a regular file; not writing through it",
            exclude.display()
        ));
    }
    let cur = crate::private::read_regular(&exclude, 1 << 20)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if !cur.lines().any(|l| l.trim() == "/worktrees/") {
        std::fs::create_dir_all(common.join("info")).map_err(|e| e.to_string())?;
        let nl = if cur.is_empty() || cur.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&exclude)
            .and_then(|mut f| f.write_all(format!("{cur}{nl}/worktrees/\n").as_bytes()))
            .map_err(|e| e.to_string())?;
    }
    let _ = top;
    Ok(())
}

/// Creates a worktree. By default it uses the channel’s checkout directory and branch, from
/// `base`. An explicit `branch` that already exists is used as it is (never reset, and `base`
/// must not be given); an explicit `path` must be a new or empty absolute directory outside
/// `.git`. Provenance is recorded next to the repository, not in the working tree.
pub fn create(repo: &Path, c: &Create<'_>) -> R<Made> {
    if !valid(c.name) {
        return Err("name must be [A-Za-z0-9_-]{1,64}".into());
    }
    let top = top_of(repo, &[])?;
    let common = common_dir(&top)?;
    let bare = is_bare(&top);
    if !bare {
        ensure_excluded(&top, &common)?;
    }
    let path = match c.path {
        None => {
            let path = default_path(&top, c.name, bare)
                .ok_or("a bare repository at the root has no folder beside it")?;
            // Beside a bare repository the folder must be new: never an existing empty folder or
            // a link someone left there.
            if bare && std::fs::symlink_metadata(&path).is_ok() {
                return Err(format!("{} already exists", path.display()));
            }
            path
        }
        Some(p) => {
            let p = PathBuf::from(p);
            if !p.is_absolute() || p.components().any(|c| c.as_os_str() == "..") {
                return Err("path must be absolute without ..".into());
            }
            let parent = p.parent().ok_or("path has no parent")?;
            let parent = std::fs::canonicalize(parent).map_err(|e| format!("parent: {e}"))?;
            let p = parent.join(p.file_name().ok_or("path has no name")?);
            let gitdir = std::fs::canonicalize(&common).unwrap_or(common.clone());
            if p.starts_with(&gitdir) {
                return Err("path must not be inside the git directory".into());
            }
            if p.exists()
                && std::fs::read_dir(&p)
                    .map_err(|e| e.to_string())?
                    .next()
                    .is_some()
            {
                return Err("path exists and is not empty".into());
            }
            p
        }
    };
    let branch = match c.branch {
        None => format!("{}/{}", seyal_client::channel::DIR, c.name),
        Some(b) => {
            if b.is_empty()
                || b.len() > 200
                || b.starts_with('-')
                || git(&top, &["check-ref-format", "--branch", b], None).is_err()
            {
                return Err("invalid branch name".into());
            }
            b.to_string()
        }
    };
    let exists = git(
        &top,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
        None,
    )
    .is_ok();
    let pstr = path.to_str().ok_or("non-utf8 path")?;
    let baseline = if exists {
        if c.base.is_some() {
            return Err(format!(
                "branch {branch} already exists and is used as it is; base cannot move it"
            ));
        }
        git(&top, &["worktree", "add", pstr, &branch], None)?;
        resolve(&top, &branch)?
    } else {
        let baseline = resolve(&top, c.base.unwrap_or("HEAD"))?;
        git(
            &top,
            &["worktree", "add", "-b", &branch, pstr, &baseline],
            None,
        )?;
        baseline
    };
    git(
        &top,
        &[
            "update-ref",
            &private_ref(format_args!("base/{}", c.name)),
            &baseline,
        ],
        None,
    )?;
    let prov = json!({"name": c.name, "path": path, "branch": branch, "existing_branch": exists,
        "base": c.base, "baseline": baseline, "group": c.group.map(|g| clean_text(g, 48)),
        "by": c.by.map(|b| clean_text(b, 48)), "created_ms": crate::platform::now_ms()});
    let pf = prov_file(&common, c.name);
    if let Some(d) = pf.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    crate::private::write_durable(&pf, prov.to_string().as_bytes()).map_err(|e| e.to_string())?;
    Ok(Made {
        name: c.name.into(),
        path,
        branch,
        baseline,
        existing_branch: exists,
    })
}

/// Removes the checkout (never the branch). Dirty or ahead-of-baseline work needs `force`.
/// Only a worktree Seyal created, with its creation record, is ever removed: one the person
/// made themselves is refused, even with `force`.
pub fn remove(repo: &Path, name: &str, force: bool) -> R<Value> {
    if !valid(name) {
        return Err("invalid name".into());
    }
    let top = top_of(repo, &[])?;
    let common = common_dir(&top)?;
    let prov = read_prov(&common, name);
    let path = prov
        .as_ref()
        .and_then(|p| p["path"].as_str().map(PathBuf::from))
        // Only Seyal's own record names a worktree of a bare repository: its siblings are the
        // user's checkouts, never removed by a guess at their folder.
        .or_else(|| default_path(&top, name, false).filter(|_| !is_bare(&top)))
        .ok_or_else(|| {
            format!(
                "no worktree {name} recorded by Seyal in this bare repository; remove it with git"
            )
        })?;
    if !path.exists() {
        return Err(format!("no worktree {name}"));
    }
    if prov.is_none() {
        return Err(format!(
            "not_made_by_seyal: {} has no record that Seyal created it, so Seyal will not remove it; use git worktree remove",
            path.display()
        ));
    }
    if !owner_ok(&path) {
        return Err(format!(
            "untrusted_ownership: {} is not owned by you",
            path.display()
        ));
    }
    let branch = git(&path, &["rev-parse", "--abbrev-ref", "HEAD"], None).unwrap_or_default();
    if !force {
        let dirty = git(&path, &["status", "--porcelain", "--ignored=no"], None)?;
        if !dirty.is_empty() {
            return Err(format!(
                "worktree has uncommitted or untracked changes (pass force to remove the checkout):\n{dirty}"
            ));
        }
        let base = git(
            &top,
            &["rev-parse", &private_ref(format_args!("base/{name}"))],
            None,
        )
        .unwrap_or_else(|_| "HEAD".into());
        let ahead = git(
            &path,
            &["rev-list", "--count", &format!("{base}..HEAD")],
            None,
        )?;
        if ahead != "0" {
            return Err(format!(
                "branch {branch} has {ahead} commit(s) beyond its baseline; merge or pass force"
            ));
        }
    }
    let pstr = path.to_str().ok_or("non-utf8 path")?;
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(pstr);
    // Read before it is gone: the snapshot of the last send is named after it.
    let root = std::fs::canonicalize(&path).ok();
    git(&top, &args, None)?;
    let _ = std::fs::remove_file(prov_file(&common, name));
    if let Some(root) = root {
        let _ = drop_sent(&common, &root);
    }
    Ok(
        json!({"removed": path, "branch": branch, "branch_kept": true,
        "note": "only the checkout was removed; the branch and its commits are untouched"}),
    )
}

fn parse_name_status(out: &str) -> Vec<Value> {
    out.lines()
        .take(MAX_FILES)
        .filter_map(|l| {
            let mut it = l.split('\t');
            let s = it.next()?;
            let a = it.next()?;
            let (kind, status) = match s.chars().next()? {
                'A' => ("added", "A"),
                'M' => ("modified", "M"),
                'D' => ("deleted", "D"),
                'R' => ("renamed", "R"),
                'C' => ("copied", "C"),
                'T' => ("typechange", "T"),
                _ => ("other", "?"),
            };
            Some(match it.next() {
                Some(new) => json!({"path": new, "from": a, "status": status, "kind": kind}),
                None => json!({"path": a, "status": status, "kind": kind}),
            })
        })
        .collect()
}

/// A review start that has no name yet: an unreferenced commit of the working tree as it is now.
/// Its message keeps the head, what was already dirty, the time and the checkout it was taken in.
pub(crate) struct Start {
    pub(crate) commit: String,
    head: String,
    dirty: Vec<String>,
}

/// Bytes of dirty file names a review start keeps, as written into its message.
const MAX_DIRTY_BYTES: usize = 96 * 1024;

pub(crate) fn make_start(path: &Path) -> std::io::Result<Start> {
    let run = |args: &[&str]| git(path, args, None).map_err(std::io::Error::other);
    let root = crate::vcs::root_of(path)?;
    let tree = snapshot_tree(path).map_err(std::io::Error::other)?;
    let head = run(&["rev-parse", "HEAD"])?;
    // The message is one argument of `git commit-tree`, which has a size limit.
    let mut room = MAX_DIRTY_BYTES;
    let dirty: Vec<String> = run(&["status", "--porcelain", "--untracked-files=all"])?
        .lines()
        .take(200)
        .take_while(|line| {
            room.checked_sub(Value::from(*line).to_string().len() + 1)
                .map(|left| room = left)
                .is_some()
        })
        .map(String::from)
        .collect();
    let msg = json!({"head": head, "dirty": dirty, "at_ms": crate::platform::now_ms(),
        "root": root.to_string_lossy()})
    .to_string();
    let commit = run(&["commit-tree", &tree, "-p", &head, "-m", &msg])?;
    Ok(Start {
        commit,
        head,
        dirty,
    })
}

/// Names `start` `id`, replacing what had that name.
pub(crate) fn name_start(path: &Path, id: &str, start: &Start) -> std::io::Result<()> {
    let name = private_ref(format_args!("begin/{id}"));
    git(path, &["update-ref", &name, &start.commit], None)
        .map(drop)
        .map_err(std::io::Error::other)
}

/// Records where a review starts: the commit and the working tree as it is now (including
/// anything already dirty), under a private ref. Later `changes` against it show only what
/// happened after, and name what was dirty before.
pub fn begin(path: &Path, label: &str) -> R<Value> {
    if !valid(label) {
        return Err("label must be [A-Za-z0-9_-]{1,64}".into());
    }
    let start = make_start(path).map_err(|e| e.to_string())?;
    let stamp = crate::platform::now_ms();
    let id = format!("{label}-{stamp}");
    name_start(path, &id, &start).map_err(|e| e.to_string())?;
    Ok(json!({"id": id, "head": start.head, "dirty_at_start": start.dirty, "source": "observed"}))
}

/// The one review start a checkout keeps for what a person last sent to an agent. The name is per
/// canonical root: linked worktrees share their refs.
pub(crate) fn sent_id(root: &Path) -> String {
    let hash = Sha256::digest(root.to_string_lossy().as_bytes());
    let name: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("sent-{name}")
}

/// `{begin, at_ms}` of the last send of the checkout at `root`, when its ref still names `commit`.
pub(crate) fn sent_since(root: &Path, commit: &str) -> Option<Value> {
    let id = sent_id(root);
    let (found, meta) = begin_ref(root, &id).ok()?;
    (found == commit && meta["root"].as_str() == Some(root.to_string_lossy().as_ref()))
        .then(|| json!({"begin": id, "at_ms": meta["at_ms"]}))
}

/// Removes what is kept for the last send of the checkout at `root` from the repository whose git
/// directory is `common`. Nothing kept is not an error.
pub(crate) fn drop_sent(common: &Path, root: &Path) -> std::io::Result<()> {
    let name = private_ref(format_args!("begin/{}", sent_id(root)));
    let dir = common
        .to_str()
        .ok_or_else(|| std::io::Error::other("the repository path is not UTF-8"))?;
    git(common, &["--git-dir", dir, "update-ref", "-d", &name], None)
        .map(drop)
        .map_err(std::io::Error::other)
}

fn begin_ref(path: &Path, id: &str) -> R<(String, Value)> {
    if !valid(id) {
        return Err("invalid begin id".into());
    }
    let sha = git(
        path,
        &[
            "rev-parse",
            "--verify",
            &private_ref(format_args!("begin/{id}")),
        ],
        None,
    )
    .map_err(|_| format!("no review start {id}"))?;
    let msg = git(path, &["log", "-1", "--format=%B", &sha], None)?;
    Ok((sha, serde_json::from_str(msg.trim()).unwrap_or(json!({}))))
}

/// Observed changes against a baseline (default: the worktree's recorded baseline, else HEAD) or
/// against a recorded review start: tracked, untracked, deleted and renamed files, commits made
/// since, and what was already dirty at the start.
pub fn changes(path: &Path, baseline: Option<&str>, started: Option<&str>) -> R<Value> {
    let (base, base_commit, dirty_at_start) = if let Some(id) = started {
        let (sha, meta) = begin_ref(path, id)?;
        let head = meta["head"].as_str().unwrap_or("").to_string();
        (sha, head, meta["dirty"].clone())
    } else {
        let b = crate::vcs::baseline_of(path, baseline)?;
        (b.clone(), b, Value::Null)
    };
    let tree = snapshot_tree(path)?;
    let names = git(path, &["diff", "--name-status", "-M", &base, &tree], None)?;
    let mut files = parse_name_status(&names);
    let untracked: std::collections::HashSet<String> =
        git(path, &["ls-files", "--others", "--exclude-standard"], None)?
            .lines()
            .map(String::from)
            .collect();
    for f in &mut files {
        let u = f["path"].as_str().is_some_and(|p| untracked.contains(p));
        f["untracked"] = json!(u);
    }
    let mut diff = git(path, &["diff", "--no-color", "-M", &base, &tree], None)?;
    let truncated = diff.len() > crate::vcs::MAX_DIFF;
    if truncated {
        let mut n = crate::vcs::MAX_DIFF;
        while !diff.is_char_boundary(n) {
            n -= 1;
        }
        diff.truncate(n);
    }
    let committed: Vec<Value> = if base_commit.is_empty() {
        vec![]
    } else {
        git(
            path,
            &[
                "log",
                &format!("-{MAX_LOG}"),
                "--format=%H%x09%s",
                &format!("{base_commit}..HEAD"),
            ],
            None,
        )
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(h, s)| json!({"commit": h, "subject": clean_text(s, 200)}))
        .collect()
    };
    let uncommitted = git(
        path,
        &["status", "--porcelain", "--untracked-files=all"],
        None,
    )?
    .lines()
    .count();
    Ok(
        json!({"observed": true, "baseline": if base_commit.is_empty() { base.clone() } else { base_commit },
        "files": files, "diff": diff, "truncated": truncated, "committed": committed,
        "uncommitted_paths": uncommitted, "baseline_dirty": dirty_at_start,
        "tree": tree, "base": base,
        "started_from": started}),
    )
}

/// Paths the snapshot leaves out because git ignores them (disclosed, bounded).
pub fn excluded(path: &Path) -> Value {
    let out = git(
        path,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ],
        None,
    )
    .unwrap_or_default();
    let all: Vec<&str> = out.lines().collect();
    json!({"ignored_count": all.len(), "ignored_sample": all.iter().take(20).collect::<Vec<_>>(),
        "reason": "ignored by .gitignore or .git/info/exclude; never snapshotted and never overwritten by a restore unless allowed"})
}

fn cp_commit(path: &Path, id: &str) -> R<String> {
    if !valid(id) {
        return Err("invalid id".into());
    }
    git(
        path,
        &[
            "rev-parse",
            "--verify",
            &private_ref(format_args!("cp/{id}^{{commit}}")),
        ],
        None,
    )
    .map_err(|_| format!("no checkpoint {id}"))
}

/// Differences between two checkpoints, or a checkpoint and the working tree (`b` absent).
pub fn checkpoint_diff(path: &Path, a: &str, b: Option<&str>) -> R<Value> {
    let ca = cp_commit(path, a)?;
    let (tb, label) = match b {
        Some(b) => (cp_commit(path, b)?, b.to_string()),
        None => (snapshot_tree(path)?, "working tree".to_string()),
    };
    let files = parse_name_status(&git(
        path,
        &["diff", "--name-status", "-M", &ca, &tb],
        None,
    )?);
    let mut diff = git(path, &["diff", "--no-color", "-M", &ca, &tb], None)?;
    let truncated = diff.len() > crate::vcs::MAX_DIFF;
    if truncated {
        let mut n = crate::vcs::MAX_DIFF;
        while !diff.is_char_boundary(n) {
            n -= 1;
        }
        diff.truncate(n);
    }
    Ok(
        json!({"from": a, "to": label, "files": files, "diff": diff, "truncated": truncated, "source": "observed"}),
    )
}

pub struct Preview {
    pub target_tree: String,
    pub write: Vec<String>,
    pub remove: Vec<String>,
    pub excluded_conflicts: Vec<String>,
}

/// What restoring `id` would do, without doing it: files written, files removed, and ignored
/// files that exist now and would be overwritten.
pub fn restore_preview(path: &Path, id: &str) -> R<Preview> {
    let root = crate::vcs::root_of(path).map_err(|e| e.to_string())?;
    let target = cp_commit(&root, id)?;
    crate::vcs::check_same_root(&root, &target).map_err(|e| e.to_string())?;
    let target_tree = git(&root, &["rev-parse", &format!("{target}^{{tree}}")], None)?;
    let current = snapshot_tree(&root)?;
    let out = git(
        &root,
        &[
            "diff",
            "--name-status",
            "--no-renames",
            &current,
            &target_tree,
        ],
        None,
    )?;
    let (mut write, mut remove) = (vec![], vec![]);
    for l in out.lines().take(MAX_FILES) {
        if let Some((s, f)) = l.split_once('\t') {
            if s.starts_with('D') {
                remove.push(f.to_string());
            } else {
                write.push(f.to_string());
            }
        }
    }
    let excluded_conflicts: Vec<String> = write
        .iter()
        .filter(|f| root.join(f).exists())
        .filter(|f| git(&root, &["check-ignore", "-q", "--no-index", f], None).is_ok())
        .cloned()
        .collect();
    Ok(Preview {
        target_tree,
        write,
        remove,
        excluded_conflicts,
    })
}

fn matches_tree(now: R<String>, want: &str) -> bool {
    now.is_ok_and(|t| t == want)
}

/// Restores after refusing unresolved overwrites of ignored files, then verifies the working
/// tree equals the checkpoint. Returns (safety checkpoint, verified, files that could not be removed).
pub fn restore_checked(
    path: &Path,
    id: &str,
    allow_excluded: &[String],
) -> R<(String, bool, Vec<String>)> {
    let pv = restore_preview(path, id)?;
    let open: Vec<&String> = pv
        .excluded_conflicts
        .iter()
        .filter(|f| !allow_excluded.contains(f))
        .collect();
    if !open.is_empty() {
        return Err(format!(
            "excluded_overwrite: restoring would overwrite ignored files {open:?}; list them in allow_excluded to proceed"
        ));
    }
    let (safety, failed) =
        crate::vcs::checkpoint_restore_report(path, id).map_err(|e| e.to_string())?;
    // The tree has already changed: a failed check is reported as not verified, never as an error
    // that would hide the safety checkpoint.
    Ok((
        safety,
        matches_tree(snapshot_tree(path), &pv.target_tree),
        failed,
    ))
}

#[cfg(test)]
mod tests {
    /// HNC-01: `info/exclude` that is a link is refused, never written through.
    #[test]
    fn a_linked_exclude_file_is_not_written_through() {
        let d = crate::test_support::unique_dir("hnc01-exclude");
        let common = d.join("git");
        std::fs::create_dir_all(common.join("info")).unwrap();
        let victim = d.join("victim");
        std::fs::write(&victim, "keep").unwrap();
        std::os::unix::fs::symlink(&victim, common.join("info/exclude")).unwrap();
        assert!(super::ensure_excluded(&d, &common).is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        std::fs::remove_file(common.join("info/exclude")).unwrap();
        super::ensure_excluded(&d, &common).unwrap();
        assert!(
            std::fs::read_to_string(common.join("info/exclude"))
                .unwrap()
                .contains("/worktrees/")
        );
    }

    use super::matches_tree;

    #[test]
    fn a_failed_verification_counts_as_not_verified() {
        assert!(matches_tree(Ok("t".into()), "t"));
        assert!(!matches_tree(Ok("u".into()), "t"));
        assert!(!matches_tree(Err("git failed".into()), "t"));
    }
}
