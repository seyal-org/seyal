//! Worktrees, change review and checkpoints on top of the git CLI (an established tool).
//! Checkpoints never touch the real index or branches: they are commits in the channel’s private Git refs.

pub(crate) mod run_refs;
pub mod worktree;

use std::{
    ffi::OsStr,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

type R<T> = Result<T, String>;

pub(crate) const MAX_DIFF: usize = 256 * 1024;

/// Cap for the small `.git` pointer/`HEAD` files read directly: they are a line or two, and a
/// repository a stranger controls must not be able to make this read hang or grow unbounded.
const GIT_META_CAP: u64 = 4096;
/// The production namespace stays at `refs/seyal/` for existing repository data.
pub(crate) fn private_ref(name: impl std::fmt::Display) -> String {
    format!("refs/{}/{name}", seyal_client::channel::DIR)
}

/// The repository a directory belongs to and its checked-out branch, read from `.git` directly:
/// nothing the repository defines is run. A detached head shows its short commit.
pub(crate) fn repo_of(dir: &Path) -> Option<(PathBuf, String)> {
    for ancestor in dir.ancestors().take(64) {
        let dot = ancestor.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&dot) else {
            continue;
        };
        let git_dir = if meta.is_dir() {
            dot
        } else if meta.is_file() {
            // A repository is a tree a stranger may control: a `.git` that is a symlink to
            // `/dev/zero` or a FIFO must never be read through (it would hang or exhaust memory).
            let text = crate::private::read_regular(&dot, GIT_META_CAP)
                .and_then(|b| String::from_utf8(b).ok())?;
            let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
            let target = Path::new(target);
            if target.is_absolute() {
                target.to_path_buf()
            } else {
                ancestor.join(target)
            }
        } else {
            continue;
        };
        let head = read_head(&git_dir.join("HEAD"))?;
        let head = head.trim();
        let branch = match head.strip_prefix("ref: ") {
            Some(r) => r.strip_prefix("refs/heads/").unwrap_or(r).to_string(),
            None => head.chars().take(8).collect(),
        };
        let branch = branch
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        return Some((ancestor.to_path_buf(), branch));
    }
    None
}

/// The text of a `HEAD` file. A symbolic-link `HEAD` (`core.preferSymlinkRefs`) is read as the
/// ref it names, never followed: any other link, a device or a pipe is refused.
fn read_head(head: &Path) -> Option<String> {
    if head.symlink_metadata().ok()?.is_symlink() {
        let to = std::fs::read_link(head).ok()?;
        let to = to.to_str().filter(|t| t.starts_with("refs/"))?;
        return Some(format!("ref: {to}"));
    }
    crate::private::read_regular(head, GIT_META_CAP).and_then(|b| String::from_utf8(b).ok())
}

pub(crate) fn git(dir: &Path, args: &[&str], index: Option<&Path>) -> R<String> {
    let args: Vec<&OsStr> = crate::gitsafe::read_args(args)
        .into_iter()
        .map(OsStr::new)
        .collect();
    let out = git_bytes(dir, &args, index)?;
    Ok(String::from_utf8_lossy(&out).trim_end().to_string())
}

/// What git printed, byte for byte: file names need not be UTF-8.
fn git_bytes(dir: &Path, args: &[&OsStr], index: Option<&Path>) -> R<Vec<u8>> {
    // Whatever the repository defines that would run (hooks, filters, drivers) stays off.
    let mut c = crate::gitsafe::command(dir, crate::gitsafe::Profile::Read);
    c.args(args);
    if let Some(i) = index {
        c.env("GIT_INDEX_FILE", i);
    }
    // Checkpoints must not depend on the user's identity or hooks.
    // Messages in one language, so a caller can tell what git said whatever the locale.
    c.env("LC_ALL", "C");
    c.env("GIT_AUTHOR_NAME", "seyal")
        .env("GIT_AUTHOR_EMAIL", "seyal@localhost")
        .env("GIT_COMMITTER_NAME", "seyal")
        .env("GIT_COMMITTER_EMAIL", "seyal@localhost");
    let o = crate::childenv::run_output(
        c,
        crate::childenv::LOCAL_TIMEOUT,
        crate::childenv::OUTPUT_CAP,
    )
    .map_err(|e| format!("git: {e}"))?;
    if o.timed_out {
        Err(format!(
            "git did not finish within {} s and was stopped",
            crate::childenv::LOCAL_TIMEOUT.as_secs()
        ))
    } else if !o.complete {
        Err("git output was incomplete; refusing to use it".into())
    } else if o.success() {
        Ok(o.stdout)
    } else {
        Err(crate::redact::sanitize_text(
            String::from_utf8_lossy(&o.stderr).trim(),
            2000,
            true,
        ))
    }
}

/// Resolves a revision to a commit id. Rejects option-looking input and never lets git treat the
/// value as a flag.
pub(crate) fn resolve(dir: &Path, rev: &str) -> R<String> {
    if rev.is_empty() || rev.starts_with('-') {
        return Err("invalid revision".into());
    }
    git(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ],
        None,
    )
}

pub(crate) fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !name.starts_with('-')
}

pub struct Worktree {
    pub name: String,
    pub path: PathBuf,
    pub branch: String,
    pub baseline: String,
}

/// Creates a worktree in the channel’s default directory and branch and records the baseline.
/// See `vcs::worktree::create` for explicit branch and path options.
pub fn worktree_create(repo: &Path, name: &str, base: Option<&str>) -> R<Worktree> {
    let m = crate::vcs::worktree::create(
        repo,
        &crate::vcs::worktree::Create {
            name,
            base,
            branch: None,
            path: None,
            group: None,
            by: None,
        },
    )?;
    Ok(Worktree {
        name: m.name,
        path: m.path,
        branch: m.branch,
        baseline: m.baseline,
    })
}

/// Removes a worktree only when nothing would be lost, unless `force`. The branch is kept.
pub fn worktree_remove(repo: &Path, name: &str, force: bool) -> R<()> {
    crate::vcs::worktree::remove(repo, name, force).map(|_| ())
}

pub fn worktree_list(repo: &Path) -> R<Vec<String>> {
    let out = git(repo, &["worktree", "list", "--porcelain"], None)?;
    Ok(out
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(String::from)
        .collect())
}

/// Files changed against `baseline` (default: the worktree's recorded baseline, else HEAD),
/// including untracked files, plus a bounded diff.
pub struct Changes {
    pub baseline: String,
    pub files: Vec<(String, String)>,
    pub diff: String,
    pub truncated: bool,
}

/// The commit a review is measured from: the named revision, else the worktree's recorded
/// baseline, else HEAD.
pub(crate) fn baseline_of(path: &Path, baseline: Option<&str>) -> R<String> {
    match baseline {
        Some(b) => resolve(path, b),
        None => {
            if let Some(recorded) = worktree::recorded_baseline(path) {
                return Ok(recorded);
            }
            git(path, &["rev-parse", "HEAD"], None)
        }
    }
}

pub fn changes(path: &Path, baseline: Option<&str>) -> R<Changes> {
    let base = baseline_of(path, baseline)?;
    let tree = snapshot_tree(path)?;
    let names = git(path, &["diff", "--name-status", &base, &tree], None)?;
    let files = names
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(s, f)| (f.to_string(), s.to_string()))
        .collect();
    let mut diff = git(path, &["diff", "--no-color", &base, &tree], None)?;
    let truncated = diff.len() > MAX_DIFF;
    if truncated {
        let mut n = MAX_DIFF;
        while !diff.is_char_boundary(n) {
            n -= 1;
        }
        diff.truncate(n);
    }
    Ok(Changes {
        baseline: base,
        files,
        diff,
        truncated,
    })
}

/// The top level of the working tree that contains `path`, canonical. Every checkpoint step runs
/// here, so git's root-relative paths are never joined to a subdirectory.
pub(crate) fn root_of(path: &Path) -> std::io::Result<PathBuf> {
    let top = git(path, &["rev-parse", "--show-toplevel"], None).map_err(io_err)?;
    std::fs::canonicalize(&top)
}

fn io_err(e: impl Into<String>) -> std::io::Error {
    std::io::Error::other(e.into())
}

/// A private index file, removed when dropped (on every path). It lives in its own 0700
/// directory under the system temporary directory, never inside the repository: a repository
/// is not trusted with a path Seyal writes to (a planted link at that name would be followed).
struct TempIndex {
    dir: PathBuf,
    idx: PathBuf,
}

impl TempIndex {
    fn new(kind: &str) -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let rand = crate::private::random_hex(6)?;
        // `mkdir` fails if the name exists, so the directory is ours and new.
        let dir = std::env::temp_dir().join(format!("seyal-idx-{}-{n}-{rand}", std::process::id()));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let idx = dir.join(kind);
        Ok(TempIndex { dir, idx })
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Settings for every step on a private index: a full index (a split or sparse one would write
/// into the repository), and nothing assumed unchanged or left out of view.
const OWN_INDEX: [&str; 10] = [
    "-c",
    "core.splitIndex=false",
    "-c",
    "core.sparseCheckout=false",
    "-c",
    "index.sparse=false",
    "-c",
    "core.untrackedCache=false",
    "-c",
    "core.ignoreStat=false",
];

fn own_git(root: &Path, args: &[&str], index: Option<&Path>) -> R<String> {
    git(root, &[&OWN_INDEX[..], args].concat(), index)
}

fn own_bytes(root: &Path, args: &[&str], index: Option<&Path>) -> R<Vec<u8>> {
    let args: Vec<&OsStr> = OWN_INDEX.iter().chain(args).map(OsStr::new).collect();
    git_bytes(root, &args, index)
}

fn records(out: &[u8]) -> impl Iterator<Item = &[u8]> {
    out.split(|b| *b == 0).filter(|r| !r.is_empty())
}

/// Runs `args` followed by `items` (each a group of arguments), a bounded number per run.
fn batched(root: &Path, index: &Path, args: &[&str], items: &[Vec<&OsStr>]) -> R<()> {
    let head: Vec<&OsStr> = OWN_INDEX.iter().chain(args).map(OsStr::new).collect();
    let mut rest = items;
    while !rest.is_empty() {
        let mut bytes = 0;
        let n = rest
            .iter()
            .take_while(|i| {
                bytes += i.iter().map(|a| a.len() + 9).sum::<usize>();
                bytes <= 128 * 1024
            })
            .count()
            .max(1);
        let all: Vec<&OsStr> = head
            .iter()
            .copied()
            .chain(rest[..n].iter().flatten().copied())
            .collect();
        git_bytes(root, &all, Some(index))?;
        rest = &rest[n..];
    }
    Ok(())
}

/// One entry of the person's index.
pub(crate) struct Entry {
    mode: String,
    oid: String,
    path: std::ffi::OsString,
    /// Marked to be left out of the checkout.
    skip: bool,
}

fn entries(root: &Path) -> R<Vec<Entry>> {
    let out = own_bytes(root, &["ls-files", "-v", "-s", "-z"], None)?;
    Ok(records(&out)
        .filter_map(|r| {
            // `<tag> <mode> <oid> <stage>\t<path>`
            let tab = r.iter().position(|b| *b == b'\t')?;
            let mut f = std::str::from_utf8(&r[..tab]).ok()?.split(' ');
            let (tag, mode, oid) = (f.next()?, f.next()?, f.next()?);
            Some(Entry {
                skip: tag.eq_ignore_ascii_case("s"),
                mode: mode.into(),
                oid: oid.into(),
                path: std::ffi::OsString::from_vec(r[tab + 1..].to_vec()),
            })
        })
        .collect())
}

/// What is at `rel` in the working tree. `Err(true)`: nothing is there. `Err(false)`: a link or
/// a file stands where one of its folders would be.
fn on_disk(root: &Path, rel: &Path) -> Result<std::fs::Metadata, bool> {
    let mut at = root.to_path_buf();
    let mut parts = rel.components().peekable();
    loop {
        let Some(part) = parts.next() else {
            return Err(false);
        };
        at.push(part);
        let meta =
            std::fs::symlink_metadata(&at).map_err(|e| e.kind() == std::io::ErrorKind::NotFound)?;
        if parts.peek().is_none() {
            return Ok(meta);
        }
        if !meta.is_dir() {
            return Err(false);
        }
    }
}

/// Entries the working tree does not show but which are not deletions: files the checkout leaves
/// out, and submodules that were never initialised.
fn not_shown<'a>(root: &Path, entries: &'a [Entry]) -> Vec<&'a Entry> {
    entries
        .iter()
        .filter(|e| match on_disk(root, Path::new(&e.path)) {
            Err(absent) => e.skip && absent,
            Ok(m) => {
                e.mode == "160000"
                    && m.is_dir()
                    && std::fs::read_dir(root.join(&e.path)).is_ok_and(|mut d| d.next().is_none())
            }
        })
        .collect()
}

/// Records `add` in a private index as they are in the person's index.
fn put_entries(root: &Path, index: &Path, add: &[&Entry]) -> R<()> {
    let items: Vec<Vec<&OsStr>> = add
        .iter()
        .map(|e| {
            vec![
                OsStr::new("--cacheinfo"),
                OsStr::new(&e.mode),
                OsStr::new(&e.oid),
                e.path.as_os_str(),
            ]
        })
        .collect();
    batched(root, index, &["update-index", "--add"], &items)
}

/// Writes a private index as a tree. Objects the repository never fetched (files a partial
/// checkout leaves out) are not required to be present.
fn write_tree(root: &Path, index: &Path) -> R<String> {
    own_git(root, &["write-tree", "--missing-ok"], Some(index))
}

/// A tree of the full working directory (tracked + untracked, honoring ignores), built in a
/// private index so the user's index is untouched. Every file present is read again and held
/// with the bytes it has now: nothing the person's index remembers about a file's content or
/// times is used. A file the checkout leaves out keeps its index entry.
pub(crate) fn snapshot_tree(path: &Path) -> R<String> {
    let root = root_of(path).map_err(|e| e.to_string())?;
    let idx = TempIndex::new("index").map_err(|e| e.to_string())?;
    own_git(&root, &["add", "-A"], Some(&idx.idx))?;
    // Ignore rules do not apply to files already tracked: add those by name.
    let ignored = own_bytes(
        &root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--ignored",
            "--exclude-standard",
        ],
        None,
    )?;
    let present: std::collections::BTreeSet<&[u8]> = records(&ignored)
        .filter(|p| {
            let p = Path::new(OsStr::from_bytes(p));
            // A folder is added only when it is a repository of its own (a submodule): adding
            // any other would take in every ignored file below it.
            on_disk(&root, p)
                .is_ok_and(|m| !m.is_dir() || root.join(p).join(".git").symlink_metadata().is_ok())
        })
        .collect();
    let items: Vec<Vec<&OsStr>> = present.iter().map(|p| vec![OsStr::from_bytes(p)]).collect();
    batched(&root, &idx.idx, &["update-index", "--add", "--"], &items)?;
    let theirs = entries(&root)?;
    put_entries(&root, &idx.idx, &not_shown(&root, &theirs))?;
    write_tree(&root, &idx.idx)
}

/// Loads `commit` into a private index for a restore: files the checkout leaves out keep the
/// person's entry and are marked so that they are not written. Returns the tree the working
/// directory will hold afterwards.
pub(crate) fn restore_index(root: &Path, commit: &str, index: &Path) -> R<String> {
    own_git(root, &["read-tree", commit], Some(index))?;
    let theirs = entries(root)?;
    let mut left_out = not_shown(root, &theirs);
    left_out.retain(|e| e.skip);
    if !left_out.is_empty() {
        let out = own_bytes(root, &["ls-files", "-z"], Some(index))?;
        let files: std::collections::HashSet<&Path> = records(&out)
            .map(|p| Path::new(OsStr::from_bytes(p)))
            .collect();
        // Where the commit has a file in place of a folder, the commit wins.
        left_out.retain(|e| {
            !Path::new(&e.path)
                .ancestors()
                .skip(1)
                .any(|a| files.contains(a))
        });
        put_entries(root, index, &left_out)?;
        let items: Vec<Vec<&OsStr>> = left_out.iter().map(|e| vec![e.path.as_os_str()]).collect();
        batched(
            root,
            index,
            &["update-index", "--skip-worktree", "--"],
            &items,
        )?;
    }
    write_tree(root, index)
}

/// The tree a restore of `commit` leaves, without restoring.
pub(crate) fn restored_tree(root: &Path, commit: &str) -> R<String> {
    let idx = TempIndex::new("preview").map_err(|e| e.to_string())?;
    restore_index(root, commit, &idx.idx)
}

pub fn checkpoint_create(path: &Path, label: &str) -> R<String> {
    checkpoint_create_noted(path, label, "")
}

/// A checkpoint whose commit message also carries `note` (for example the agent and turn it was
/// taken at).
pub fn checkpoint_create_noted(path: &Path, label: &str, note: &str) -> R<String> {
    if !valid(label) {
        return Err("label must be [A-Za-z0-9_-]{1,64}".into());
    }
    let root = root_of(path).map_err(|e| e.to_string())?;
    let root_text = root.to_string_lossy().into_owned();
    let gitdir = git(&root, &["rev-parse", "--absolute-git-dir"], None)?;
    if root_text.contains('\n') || gitdir.contains('\n') {
        return Err("repository path contains a newline".into());
    }
    let tree = snapshot_tree(&root)?;
    let parent = git(&root, &["rev-parse", "HEAD"], None)?;
    let commit = git(
        &root,
        &["commit-tree", &tree, "-p", &parent, "-m", &{
            let mut m = format!("seyal checkpoint {label}\n\n");
            if !note.is_empty() {
                m.push_str(&format!("{note}\n\n"));
            }
            m.push_str(&format!("{ROOT_KEY}{root_text}\n{GITDIR_KEY}{gitdir}"));
            m
        }],
        None,
    )?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let id = format!("{label}-{stamp}");
    git(
        &root,
        &["update-ref", &private_ref(format_args!("cp/{id}")), &commit],
        None,
    )?;
    Ok(id)
}

pub fn checkpoint_list(path: &Path) -> R<Vec<String>> {
    let out = git(
        path,
        &[
            "for-each-ref",
            "--format=%(refname:strip=3)",
            &private_ref("cp/"),
        ],
        None,
    )?;
    Ok(out.lines().map(String::from).collect())
}

const ROOT_KEY: &str = "Seyal-Root: ";
const GITDIR_KEY: &str = "Seyal-Git-Dir: ";

/// Refuses a checkpoint taken in a different working tree. A checkpoint made before the root was
/// recorded is accepted only when the repository has a single working tree, which proves it.
pub(crate) fn check_same_root(root: &Path, commit: &str) -> std::io::Result<()> {
    let msg = git(root, &["log", "-1", "--format=%B", commit], None).map_err(io_err)?;
    // The trailers are the last lines; search from the end so a note cannot spoof them.
    let field = |key: &str| msg.lines().rev().find_map(|l| l.strip_prefix(key));
    let Some(recorded) = field(ROOT_KEY) else {
        let n = git(root, &["worktree", "list", "--porcelain"], None)
            .map_err(io_err)?
            .lines()
            .filter(|l| l.starts_with("worktree "))
            .count();
        return if n == 1 {
            Ok(())
        } else {
            Err(io_err(
                "checkpoint_root_unproven: this checkpoint does not record its working tree and the repository has several; refusing to restore it",
            ))
        };
    };
    let gitdir = git(root, &["rev-parse", "--absolute-git-dir"], None).map_err(io_err)?;
    if Path::new(recorded) != root
        || field(GITDIR_KEY).is_some_and(|g| Path::new(g) != Path::new(&gitdir))
    {
        return Err(io_err(format!(
            "checkpoint_root_mismatch: this checkpoint was taken in {recorded}, not {}; refusing to restore it here",
            root.display()
        )));
    }
    Ok(())
}

/// Resolves `rel` (a root-relative path from a checkpoint diff) to a path inside `root`, or
/// `None` when its directory is already gone. Refuses `..`, absolute paths and any parent that
/// resolves outside the root.
fn resolve_inside(root: &Path, rel: &str) -> std::io::Result<Option<PathBuf>> {
    use std::path::Component;
    let rel_path = Path::new(rel);
    let outside = || {
        io_err(format!(
            "refusing to remove path outside the repository: {rel}"
        ))
    };
    if rel.is_empty()
        || !rel_path
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(outside());
    }
    let full = root.join(rel_path);
    let (Some(parent), Some(name)) = (full.parent(), full.file_name()) else {
        return Err(outside());
    };
    let parent = match std::fs::canonicalize(parent) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !parent.starts_with(root) {
        return Err(outside());
    }
    Ok(Some(parent.join(name)))
}

/// Removes the files a restore must delete. Every path is validated first: one that escapes the
/// root refuses the whole call before anything is removed. A file that is already gone counts as
/// removed; any other failure is collected and returned, and the rest are still removed.
fn remove_added(root: &Path, rels: &[&str]) -> std::io::Result<Vec<String>> {
    let targets = rels
        .iter()
        .map(|rel| resolve_inside(root, rel).map(|t| (*rel, t)))
        .collect::<std::io::Result<Vec<_>>>()?;
    let mut failed = vec![];
    for (rel, target) in targets {
        let Some(target) = target else { continue };
        // Directories are never removed, and a symlink is removed itself, never followed.
        let r = match std::fs::symlink_metadata(&target) {
            Ok(m) if m.is_dir() => {
                failed.push(format!(
                    "{rel}: is a directory (for example a nested repository); left in place"
                ));
                continue;
            }
            Ok(_) => std::fs::remove_file(&target),
            Err(e) => Err(e),
        };
        match r {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => failed.push(format!("{rel}: {e}")),
        }
    }
    Ok(failed)
}

/// Restores the working directory to a checkpoint. A safety checkpoint of the current state is
/// taken first and returned, so a restore is itself undoable.
pub fn checkpoint_restore(path: &Path, id: &str) -> R<String> {
    checkpoint_restore_report(path, id)
        .map(|(safety, _)| safety)
        .map_err(|e| e.to_string())
}

/// As `checkpoint_restore`, also returning the files that could not be removed (`path: reason`).
/// Those do not stop the restore; every error after the safety checkpoint names it for undo.
pub fn checkpoint_restore_report(path: &Path, id: &str) -> std::io::Result<(String, Vec<String>)> {
    if !valid(id) {
        return Err(io_err("invalid id"));
    }
    let root = root_of(path)?;
    let target = git(
        &root,
        &["rev-parse", &private_ref(format_args!("cp/{id}"))],
        None,
    )
    .map_err(|_| io_err(format!("no checkpoint {id}")))?;
    check_same_root(&root, &target)?;
    let safety = checkpoint_create(&root, "pre-restore").map_err(io_err)?;
    let after = |e: String| {
        io_err(format!(
            "{e} (state before the restore: checkpoint {safety})"
        ))
    };
    let current = git(
        &root,
        &["rev-parse", &private_ref(format_args!("cp/{safety}"))],
        None,
    )
    .map_err(after)?;
    // Files that exist now but not in the target are removed; everything else is rewritten.
    let added = git(
        &root,
        &[
            "diff",
            "-z",
            "--name-only",
            "--no-renames",
            "--diff-filter=A",
            &target,
            &current,
        ],
        None,
    )
    .map_err(after)?;
    let names: Vec<&str> = added.split('\0').filter(|f| !f.is_empty()).collect();
    let failed = remove_added(&root, &names)
        .map_err(|e| after(format!("{e}; nothing was removed or restored")))?;
    let idx = TempIndex::new("restore").map_err(|e| after(e.to_string()))?;
    restore_index(&root, &target, &idx.idx).map_err(after)?;
    own_git(&root, &["checkout-index", "-a", "-f"], Some(&idx.idx)).map_err(|e| {
        if failed.is_empty() {
            after(e)
        } else {
            after(format!("{e}; could not remove: {failed:?}"))
        }
    })?;
    Ok((safety, failed))
}

#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn repo() -> PathBuf {
        let d = crate::test_support::root().join(format!("syv{}-{}", std::process::id(), {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        }));
        let _ = crate::test_support::remove_own(&d);
        fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q", "-b", "main"], None).unwrap();
        fs::write(d.join("a.txt"), "one\n").unwrap();
        git(&d, &["add", "."], None).unwrap();
        git(
            &d,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "init",
            ],
            None,
        )
        .unwrap();
        d
    }

    /// SEC-021 residual: a repository a stranger controls must not make `repo_of` hang or grow
    /// unbounded. A `.git/HEAD` that is a symlink to `/dev/zero`, or a FIFO, is refused (read
    /// bounded, never followed into a device, never blocking on a pipe).
    #[test]
    fn repo_of_never_reads_a_volatile_head_through() {
        let d = crate::test_support::root().join(format!("syvhead{}-{}", std::process::id(), {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        }));
        let _ = crate::test_support::remove_own(&d);
        let git = d.join(".git");
        fs::create_dir_all(&git).unwrap();
        // HEAD -> /dev/zero: following it would read without end; O_NOFOLLOW refuses the link.
        std::os::unix::fs::symlink("/dev/zero", git.join("HEAD")).unwrap();
        assert_eq!(repo_of(&d), None, "a /dev/zero HEAD link was read through");
        // HEAD a FIFO: opening it blocks with no writer; O_NONBLOCK and the regular-file check
        // refuse it. (Skipped where the platform cannot make a FIFO.)
        fs::remove_file(git.join("HEAD")).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(git.join("HEAD"))
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if made {
            assert_eq!(repo_of(&d), None, "a FIFO HEAD was opened");
        }
        let _ = crate::test_support::remove_own(&d);
    }

    #[test]
    fn worktree_changes_checkpoint_restore_and_safe_remove() {
        let r = repo();
        let w = worktree_create(&r, "feat", None).unwrap();
        assert!(w.path.exists());
        assert!(
            fs::read_to_string(r.join(".git/info/exclude"))
                .unwrap()
                .contains("/worktrees/")
        );
        assert_eq!(
            git(&r, &["status", "--porcelain"], None).unwrap(),
            "",
            "worktrees dir is ignored"
        );

        fs::write(w.path.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(w.path.join("new.txt"), "n\n").unwrap();
        let c = changes(&w.path, None).unwrap();
        let mut files = c.files.clone();
        files.sort();
        assert_eq!(
            files,
            vec![("a.txt".into(), "M".into()), ("new.txt".into(), "A".into())]
        );
        assert!(c.diff.contains("+two"));

        let cp = checkpoint_create(&w.path, "good").unwrap();
        fs::write(w.path.join("a.txt"), "broken\n").unwrap();
        fs::write(w.path.join("extra.txt"), "x\n").unwrap();
        let safety = checkpoint_restore(&w.path, &cp).unwrap();
        assert_eq!(
            fs::read_to_string(w.path.join("a.txt")).unwrap(),
            "one\ntwo\n"
        );
        assert!(w.path.join("new.txt").exists());
        assert!(
            !w.path.join("extra.txt").exists(),
            "files added after the checkpoint are removed"
        );
        assert!(
            checkpoint_list(&w.path).unwrap().contains(&safety),
            "restore is undoable"
        );
        checkpoint_restore(&w.path, &safety).unwrap();
        assert_eq!(
            fs::read_to_string(w.path.join("a.txt")).unwrap(),
            "broken\n"
        );

        let e = worktree_remove(&r, "feat", false).unwrap_err();
        assert!(e.contains("uncommitted"), "{e}");
        worktree_remove(&r, "feat", true).unwrap();
        assert!(!w.path.exists());
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn restore_removes_renamed_files() {
        let r = repo();
        let w = worktree_create(&r, "rn", None).unwrap();
        let cp = checkpoint_create(&w.path, "base").unwrap();
        git(&w.path, &["mv", "a.txt", "b.txt"], None).unwrap();
        fs::write(w.path.join("c.txt"), "x").unwrap();
        checkpoint_restore(&w.path, &cp).unwrap();
        assert!(w.path.join("a.txt").exists());
        assert!(
            !w.path.join("b.txt").exists(),
            "a renamed file must not survive restore"
        );
        assert!(!w.path.join("c.txt").exists());
        let _ = crate::test_support::remove_own(r);
    }

    fn commit_all(d: &Path) {
        git(d, &["add", "-A"], None).unwrap();
        git(
            d,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "more",
            ],
            None,
        )
        .unwrap();
    }

    #[test]
    fn restore_from_subdirectory_deletes_only_what_the_checkpoint_added() {
        let r = repo();
        fs::create_dir_all(r.join("sub")).unwrap();
        fs::write(r.join("sub/x.txt"), "x\n").unwrap();
        fs::write(r.join(".gitignore"), "sub/secret.env\n").unwrap();
        commit_all(&r);
        let cp = checkpoint_create(&r, "base").unwrap();
        fs::write(r.join("secret.env"), "agent\n").unwrap();
        fs::write(r.join("sub/secret.env"), "mine\n").unwrap();
        checkpoint_restore(&r.join("sub"), &cp).unwrap();
        assert!(
            r.join("sub/secret.env").exists(),
            "an ignored file in the subdirectory must survive"
        );
        assert!(
            !r.join("secret.env").exists(),
            "the file the agent added at the root is removed"
        );
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn a_tracked_file_that_matches_gitignore_is_still_snapshotted() {
        let r = repo();
        // Track a file, then add an ignore rule that matches it: it stays tracked, so every
        // snapshot must keep it (an empty private index would drop it as "ignored").
        fs::write(r.join("build.log"), "one\n").unwrap();
        git(&r, &["add", "build.log"], None).unwrap();
        fs::write(r.join(".gitignore"), "*.log\n").unwrap();
        commit_all(&r);
        // A review against HEAD must not report it deleted, and the snapshot tree must contain it.
        let c = changes(&r, Some("HEAD")).unwrap();
        assert!(
            !c.files
                .iter()
                .any(|(f, s)| f == "build.log" && s.starts_with('D')),
            "tracked-but-ignored file wrongly shown deleted: {:?}",
            c.files
        );
        let tree = snapshot_tree(&r).unwrap();
        assert!(
            git(&r, &["ls-tree", "-r", "--name-only", &tree], None)
                .unwrap()
                .lines()
                .any(|l| l == "build.log"),
            "snapshot tree is missing the tracked-but-ignored file"
        );
        // A checkpoint/restore round-trip keeps its content rather than treating it as deleted.
        let cp = checkpoint_create(&r, "withlog").unwrap();
        fs::write(r.join("build.log"), "two\n").unwrap();
        checkpoint_restore(&r, &cp).unwrap();
        assert_eq!(fs::read_to_string(r.join("build.log")).unwrap(), "one\n");
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn snapshot_keeps_dirty_tracked_and_staged_files_even_when_ignored() {
        let r = repo();
        fs::write(r.join("staged.txt"), "staged\n").unwrap();
        git(&r, &["add", "staged.txt"], None).unwrap();
        fs::write(r.join(".gitignore"), "*.txt\n").unwrap();
        fs::write(r.join("a.txt"), "dirty tracked\n").unwrap();
        fs::write(r.join("staged.txt"), "dirty staged\n").unwrap();
        fs::write(r.join("private.txt"), "ignored\n").unwrap();
        let original = fs::read(r.join(".git/index")).unwrap();
        let tree = snapshot_tree(&r).unwrap();
        assert_eq!(fs::read(r.join(".git/index")).unwrap(), original);
        for (path, expected) in [("a.txt", "dirty tracked"), ("staged.txt", "dirty staged")] {
            assert_eq!(
                git(&r, &["show", &format!("{tree}:{path}")], None).unwrap(),
                expected
            );
        }
        assert!(git(&r, &["show", &format!("{tree}:private.txt")], None).is_err());
        fs::remove_file(r.join("a.txt")).unwrap();
        let deleted = snapshot_tree(&r).unwrap();
        assert!(git(&r, &["show", &format!("{deleted}:a.txt")], None).is_err());
        let _ = crate::test_support::remove_own(&r);
    }

    #[test]
    fn parallel_snapshots_each_produce_a_complete_tree() {
        let r = repo();
        for i in 0..300 {
            fs::write(r.join(format!("f{i}.txt")), format!("{i}\n")).unwrap();
        }
        let want = snapshot_tree(&r).unwrap();
        let trees: Vec<R<String>> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..8)
                .map(|_| s.spawn(|| (0..4).map(|_| snapshot_tree(&r)).collect::<Vec<_>>()))
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        for t in trees {
            assert_eq!(t.unwrap(), want);
        }
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn restore_refuses_a_checkpoint_from_another_worktree() {
        let r = repo();
        let w = worktree_create(&r, "other", None).unwrap();
        fs::write(w.path.join("only-in-w.txt"), "w\n").unwrap();
        let cp = checkpoint_create(&w.path, "inw").unwrap();
        let e = checkpoint_restore(&r, &cp).unwrap_err();
        assert!(e.starts_with("checkpoint_root_mismatch"), "{e}");
        assert!(!r.join("only-in-w.txt").exists());
        let e = worktree::restore_preview(&r, &cp).err().unwrap();
        assert!(e.starts_with("checkpoint_root_mismatch"), "{e}");
        // The same worktree still restores.
        checkpoint_restore(&w.path, &cp).unwrap();
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn checkpoint_without_a_recorded_root_needs_a_single_worktree() {
        let r = repo();
        let legacy = |d: &Path| {
            let tree = snapshot_tree(d).unwrap();
            let head = git(d, &["rev-parse", "HEAD"], None).unwrap();
            let c = git(
                d,
                &[
                    "commit-tree",
                    &tree,
                    "-p",
                    &head,
                    "-m",
                    "seyal checkpoint old",
                ],
                None,
            )
            .unwrap();
            git(d, &["update-ref", &private_ref("cp/old-1"), &c], None).unwrap();
        };
        legacy(&r);
        checkpoint_restore(&r, "old-1").unwrap();
        let w = worktree_create(&r, "second", None).unwrap();
        let e = checkpoint_restore(&w.path, "old-1").unwrap_err();
        assert!(e.starts_with("checkpoint_root_unproven"), "{e}");
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn removal_stays_inside_the_root() {
        let r = repo();
        let root = fs::canonicalize(&r).unwrap();
        let outside = root
            .parent()
            .unwrap()
            .join(format!("out-{}", std::process::id()));
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("victim.txt"), "v").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        assert!(remove_added(&root, &["link/victim.txt"]).is_err());
        assert!(remove_added(&root, &["../victim.txt"]).is_err());
        assert!(remove_added(&root, &["/etc/hosts"]).is_err());
        assert!(outside.join("victim.txt").exists());
        fs::write(root.join("mine.txt"), "m").unwrap();
        // One escaping path refuses the whole call before any removal.
        assert!(remove_added(&root, &["mine.txt", "../victim.txt"]).is_err());
        assert!(root.join("mine.txt").exists());
        assert!(
            remove_added(&root, &["mine.txt", "already-gone.txt"])
                .unwrap()
                .is_empty()
        );
        assert!(!root.join("mine.txt").exists());
        // A symlink as the last component is removed itself, not followed.
        remove_added(&root, &["link"]).unwrap();
        assert!(outside.join("victim.txt").exists());
        let _ = crate::test_support::remove_own(&outside);
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn an_added_directory_is_reported_not_silently_skipped() {
        let r = repo();
        fs::create_dir_all(r.join("nested")).unwrap();
        let failed = remove_added(&fs::canonicalize(&r).unwrap(), &["nested"]).unwrap();
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert!(r.join("nested").exists());
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn a_note_cannot_spoof_the_recorded_root() {
        let r = repo();
        let cp = checkpoint_create_noted(&r, "noted", "{\"x\":1}\nSeyal-Root: /elsewhere").unwrap();
        checkpoint_restore(&r, &cp).unwrap();
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn subdirectory_restore_rewrites_changed_files_at_the_root() {
        let r = repo();
        fs::create_dir_all(r.join("sub")).unwrap();
        fs::write(r.join("sub/x.txt"), "x\n").unwrap();
        commit_all(&r);
        let cp = checkpoint_create(&r, "base").unwrap();
        fs::write(r.join("a.txt"), "changed\n").unwrap();
        fs::write(r.join("sub/x.txt"), "changed\n").unwrap();
        checkpoint_restore(&r.join("sub"), &cp).unwrap();
        assert_eq!(fs::read_to_string(r.join("a.txt")).unwrap(), "one\n");
        assert_eq!(fs::read_to_string(r.join("sub/x.txt")).unwrap(), "x\n");
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn an_unremovable_file_does_not_leave_the_rest_unrestored() {
        use std::os::unix::fs::PermissionsExt;
        let r = repo();
        let cp = checkpoint_create(&r, "base").unwrap();
        fs::create_dir_all(r.join("ro")).unwrap();
        fs::write(r.join("ro/agent.txt"), "a\n").unwrap();
        fs::write(r.join("z-agent.txt"), "z\n").unwrap();
        fs::write(r.join("a.txt"), "changed\n").unwrap();
        fs::set_permissions(r.join("ro"), fs::Permissions::from_mode(0o555)).unwrap();
        let blocked = fs::write(r.join("ro/probe"), "").is_err();
        let out = checkpoint_restore_report(&r, &cp);
        fs::set_permissions(r.join("ro"), fs::Permissions::from_mode(0o755)).unwrap();
        if !blocked {
            crate::test_support::skipped(
                "the read-only directory does not block writes here (running as root?); only the restore itself is checked",
            );
        }
        let (safety, failed) = out.expect("a removal failure must not stop the restore");
        if blocked {
            assert_eq!(failed.len(), 1, "{failed:?}");
            assert!(failed[0].starts_with("ro/agent.txt"));
        }
        assert!(safety.starts_with("pre-restore"));
        assert_eq!(fs::read_to_string(r.join("a.txt")).unwrap(), "one\n");
        assert!(!r.join("z-agent.txt").exists());
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn restore_preview_flags_a_non_ascii_ignored_file_it_would_overwrite() {
        let r = repo();
        let name = "café.conf";
        fs::write(r.join(name), "tracked\n").unwrap();
        git(&r, &["add", name], None).unwrap();
        commit_all(&r);
        let cp = checkpoint_create(&r, "base").unwrap();
        // Untrack and ignore it; the working copy now holds the user's own content.
        git(&r, &["rm", "--cached", name], None).unwrap();
        fs::write(r.join(".gitignore"), format!("{name}\n")).unwrap();
        fs::write(r.join(name), "user edits\n").unwrap();
        commit_all(&r);
        let pv = worktree::restore_preview(&r, &cp).unwrap();
        assert!(
            pv.excluded_conflicts.iter().any(|f| f == name),
            "a non-ASCII ignored file a restore would overwrite must be reported (got {:?}); without -z its quoted name never matches the file on disk",
            pv.excluded_conflicts
        );
        let e = worktree::restore_checked(&r, &cp, &[]).unwrap_err();
        assert!(e.starts_with("excluded_overwrite"), "{e}");
        assert_eq!(fs::read_to_string(r.join(name)).unwrap(), "user edits\n");
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn restore_preview_flags_an_ignored_parent_file_a_write_would_replace() {
        let r = repo();
        fs::create_dir_all(r.join("d")).unwrap();
        fs::write(r.join("d/x.txt"), "x\n").unwrap();
        commit_all(&r);
        let cp = checkpoint_create(&r, "base").unwrap();
        // Replace the directory with an ignored file of the same name holding the user's data.
        crate::test_support::remove_own(r.join("d")).unwrap();
        fs::write(r.join("d"), "user file\n").unwrap();
        fs::write(r.join(".gitignore"), "/d\n").unwrap();
        commit_all(&r);
        let pv = worktree::restore_preview(&r, &cp).unwrap();
        assert!(
            pv.excluded_conflicts.iter().any(|f| f == "d/x.txt"),
            "a write whose parent is an ignored file that would be replaced must be flagged (got {:?})",
            pv.excluded_conflicts
        );
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn list_matches_provenance_by_path_not_basename() {
        let r = repo();
        let custom = r
            .parent()
            .unwrap()
            .join(format!("wt-custom-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&custom);
        let made = worktree::create(
            &r,
            &worktree::Create {
                name: "feat",
                base: None,
                branch: None,
                path: Some(custom.to_str().unwrap()),
                group: None,
                by: None,
            },
        )
        .unwrap();
        // The folder basename ("wt-custom-<pid>") differs from the worktree name ("feat").
        let listing = worktree::list(&r, &[]).unwrap();
        let entry = listing["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| {
                e["path"].as_str().and_then(|p| fs::canonicalize(p).ok())
                    == fs::canonicalize(&made.path).ok()
            })
            .expect("the custom-path worktree is listed")
            .clone();
        assert_eq!(
            entry["provenance"]["name"], "feat",
            "provenance must be matched by path, not the folder basename: {entry}"
        );
        // The recorded baseline must also resolve by path, even after the branch advances past it.
        fs::write(made.path.join("a.txt"), "two\n").unwrap();
        git(&made.path, &["add", "."], None).unwrap();
        git(
            &made.path,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "adv",
            ],
            None,
        )
        .unwrap();
        let base = baseline_of(&made.path, None).unwrap();
        assert_eq!(
            base, made.baseline,
            "baseline must come from the path-matched record, not the advanced HEAD"
        );
        assert_ne!(
            base,
            git(&made.path, &["rev-parse", "HEAD"], None).unwrap(),
            "the branch advanced, so the baseline differs from HEAD"
        );
        worktree::remove(&r, "feat", true).unwrap();
        let _ = crate::test_support::remove_own(&custom);
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn a_failed_create_cleans_up_and_leaves_no_half_record() {
        let r = repo();
        // A file sits where the new worktree's parent directory should be, so `worktree add`
        // cannot create the checkout under it and create fails after writing its intent record.
        let afile = r
            .parent()
            .unwrap()
            .join(format!("afile-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&afile);
        fs::write(&afile, "x").unwrap();
        let bad = afile.join("wt");
        let made = worktree::create(
            &r,
            &worktree::Create {
                name: "halfmade",
                base: None,
                branch: None,
                path: Some(bad.to_str().unwrap()),
                group: None,
                by: None,
            },
        );
        assert!(made.is_err(), "create must fail for an unusable path");
        let cr = fs::canonicalize(&r).unwrap();
        assert!(
            !cr.join(".git")
                .join(seyal_client::channel::DIR)
                .join("worktrees/halfmade.json")
                .exists(),
            "a failed create must not leave its intent record behind"
        );
        assert!(!bad.exists(), "no checkout directory should remain");
        let _ = fs::remove_file(&afile);
        let _ = crate::test_support::remove_own(r);
    }

    #[test]
    fn rejects_bad_names_and_unmerged_commits() {
        let r = repo();
        assert!(worktree_create(&r, "../x", None).is_err());
        let w = worktree_create(&r, "b", None).unwrap();
        fs::write(w.path.join("c.txt"), "c").unwrap();
        git(&w.path, &["add", "."], None).unwrap();
        git(
            &w.path,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "work",
            ],
            None,
        )
        .unwrap();
        assert!(
            worktree_remove(&r, "b", false)
                .unwrap_err()
                .contains("beyond its baseline")
        );
        let _ = crate::test_support::remove_own(r);
    }
}
