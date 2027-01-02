//! Where file-reading actions may read, and where capture may write.
//!
//! Authorized roots are the directories an admin set with `files.roots`, plus the state
//! directory. A path is canonicalized to identify its authorized root, then that root is opened
//! from `/` by descriptor without following any component; the remaining names are walked below
//! the held root descriptor without following links. With no roots set only the state directory
//! is readable.

use std::{
    cell::RefCell,
    ffi::OsStr,
    fs::File,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::{Component, Path, PathBuf},
};

thread_local! {
    /// A single task approval may authorize its exact selected folder for the synchronous nested
    /// launch. The inode check prevents a replacement at that path from inheriting the approval.
    static TASK_APPROVED_REPO: RefCell<Option<(PathBuf, u64, u64)>> = const { RefCell::new(None) };
}

pub(crate) fn with_task_approved_repo<T>(
    path: &Path,
    expected_identity: Option<(u64, u64)>,
    f: impl FnOnce() -> T,
) -> Option<T> {
    use std::os::unix::fs::MetadataExt;
    let canonical = path.canonicalize().ok()?;
    let metadata = std::fs::symlink_metadata(&canonical).ok()?;
    if !metadata.is_dir()
        || expected_identity.is_some_and(|expected| expected != (metadata.dev(), metadata.ino()))
    {
        return None;
    }
    let prior = TASK_APPROVED_REPO
        .with(|slot| slot.replace(Some((canonical, metadata.dev(), metadata.ino()))));
    struct Restore(Option<(PathBuf, u64, u64)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TASK_APPROVED_REPO.with(|slot| {
                slot.replace(self.0.take());
            });
        }
    }
    let _restore = Restore(prior);
    Some(f())
}

fn task_approved_repo(canonical: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    TASK_APPROVED_REPO.with(|slot| {
        let current = slot.borrow();
        let Some((approved, dev, ino)) = current.as_ref() else {
            return false;
        };
        approved == canonical
            && std::fs::symlink_metadata(canonical)
                .is_ok_and(|meta| meta.is_dir() && meta.dev() == *dev && meta.ino() == *ino)
    })
}

use crate::{
    proto::ErrorBody,
    runtime::{Runtime, err},
};

/// `openat(2)` of one name below an open directory, never following a symlink in that name.
fn open_at(dir: BorrowedFd<'_>, name: &OsStr, flags: i32, mode: u32) -> std::io::Result<OwnedFd> {
    use rustix::fs::{Mode, OFlags, RawMode, openat};
    Ok(openat(
        dir,
        name,
        OFlags::from_bits_retain((flags | libc::O_NOFOLLOW | libc::O_CLOEXEC) as _),
        Mode::from_bits_truncate(mode as RawMode),
    )?)
}

/// Opens an absolute directory from a stable `/` descriptor. Every component, including the
/// configured root itself and its ancestors, is opened without following symlinks.
pub(crate) fn open_absolute_dir(path: &Path) -> std::io::Result<OwnedFd> {
    use rustix::fs::{Mode, OFlags, RawMode, open};
    if !path.is_absolute() {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    let mut cur = open(
        "/",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::from_bits_truncate(0 as RawMode),
    )?;
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(name) => {
                cur = open_at(cur.as_fd(), name, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
            }
            _ => return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput)),
        }
    }
    Ok(cur)
}

fn open_dir_below(root: &Path, rel: &Path) -> std::io::Result<File> {
    if rel.as_os_str().is_empty() {
        return open_absolute_dir(root).map(File::from);
    }
    open_below(root, rel, libc::O_RDONLY | libc::O_DIRECTORY, 0).map(File::from)
}

/// Opens `rel` below the directory `root`, one component at a time, each opened with
/// `O_NOFOLLOW`: a symlink anywhere below the root (including one swapped in after the path was
/// checked) fails the open instead of being followed out of the root. The last component is
/// opened with `last_flags`.
fn open_below(root: &Path, rel: &Path, last_flags: i32, mode: u32) -> std::io::Result<OwnedFd> {
    let comps: Vec<&OsStr> = rel
        .components()
        .map(|c| match c {
            Component::Normal(n) => Ok(n),
            _ => Err(std::io::Error::from(std::io::ErrorKind::InvalidInput)),
        })
        .collect::<Result<_, _>>()?;
    let rootfd = open_absolute_dir(root)?;
    let Some((last, dirs)) = comps.split_last() else {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    };
    let mut cur: Option<OwnedFd> = None;
    for d in dirs {
        let at = cur.as_ref().map_or(rootfd.as_fd(), |f| f.as_fd());
        cur = Some(open_at(at, d, libc::O_RDONLY | libc::O_DIRECTORY, 0)?);
    }
    let at = cur.as_ref().map_or(rootfd.as_fd(), |f| f.as_fd());
    open_at(at, last, last_flags, mode)
}

/// One directory entry as seen through a held descriptor.
pub struct DirRow {
    pub name: std::ffi::OsString,
    pub kind: &'static str, // file | dir | symlink | other
    pub size: Option<u64>,
}

/// Lists the directory `dir` is open on, reading the descriptor itself (a directory stream on it,
/// `fstatat` without following links), never the path: whatever the path now names, this is the
/// directory that was checked. At most `max` entries.
pub fn list_held(dir: &File, max: usize) -> std::io::Result<Vec<DirRow>> {
    use rustix::fs::{AtFlags, Dir, FileType, statat};
    let mut stream = Dir::read_from(dir)?;
    let mut rows = vec![];
    while rows.len() < max {
        // The end of the directory or an error stops the listing.
        let Some(Ok(ent)) = stream.next() else {
            break;
        };
        let name = ent.file_name();
        let bytes = name.to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        let (kind, size) = match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(_) => ("other", None),
            Ok(st) => match FileType::from_raw_mode(st.st_mode) {
                FileType::RegularFile => ("file", Some(st.st_size as u64)),
                FileType::Directory => ("dir", None),
                FileType::Symlink => ("symlink", None),
                _ => ("other", None),
            },
        };
        rows.push(DirRow {
            name: OsStr::from_bytes(bytes).to_owned(),
            kind,
            size,
        });
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}

/// What a confined write does about an existing file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Create {
    /// Fail if it exists.
    New,
    /// Create or truncate.
    Truncate,
    /// Create or append (never truncates).
    Append,
    /// Like `Append`, readable too (a resumable partial is hashed before it is extended).
    AppendRead,
}

fn denied_race() -> ErrorBody {
    err(
        "denied",
        "a symlink or special file was found below the authorized root; refused",
    )
}

/// Left by `core.stop {restore:false}` for the next start (`persistence/lifecycle.rs`).
pub(crate) const SKIP_RESTORE: &str = "skip-restore-once";

/// Files and directories directly in the state directory that Seyal owns.
const STORES: &[&str] = &[
    "layout.json",
    SKIP_RESTORE,
    "terminal-runtime.json",
    crate::pane_route::FILE,
    "settings.json",
    "privacy.json",
    "tokens.json",
    "hosts.json",
    "work.json",
    "more.json",
    // Agent profiles loaded through `agent.manifest_load` (`agents/profile_store.rs`).
    "agent-profiles.json",
    "more",
    "work",
    "jobs",
    "blobs",
    "ext",
    "shell-integration",
    "hook-ownership",
    // Agent report and control files: a token and claimed states for each running agent.
    "agent-reports",
    "runs",
    ".seyal-state-version",
    "history",
    "workflows",
    "workflow-runs.json",
    "workflow-results",
    "workflow-trust.json",
    // What a person wrote to agents and was not sent yet (`agents/waiting_store.rs`).
    "waiting.json",
    "keybindings.json",
    "session-hwm",
    "layout-id-hwm",
    "plugins",
    "themes",
    // Named services: their stores live below `sessions/<name>`, their logs next to it.
    "sessions",
    "service",
    // The one-writer lock (`statelock.rs`): replacing it lets a second runtime take the directory.
    "state.lock",
    crate::statelock::CHANNEL_FILE,
    "crashes.jsonl",
    "crashes.jsonl.tmp",
];

/// Files in a state directory that Seyal itself reads and applies without being asked (the
/// config watcher applies `config.conf` as settings and key bindings): readable through files,
/// but never written by a content writer (`capture.start`, file writers, `host.copy_from`,
/// script writers), whose intent the `OBSERVE_ONLY` profile rule for `config.`/`keys.` would
/// otherwise lose.
const WATCHED: &[&str] = &["config.conf"];

/// Whether `first` (and `second`) below a protected directory name a store.
fn store_name_refused(root: &Path, first: &str, second: Option<&str>, write: bool) -> bool {
    // `more/fetched` holds files a person asked to bring from a remote host: data, not a store
    // (only where that directory really exists, so it cannot be a file created in its place).
    if first == "more"
        && second == Some("fetched")
        && std::fs::metadata(root.join("more/fetched")).is_ok_and(|m| m.is_dir())
    {
        return false;
    }
    // Not by spelling at all once it is not ASCII: volumes fold Unicode (`ſ` is `s`, the Kelvin
    // sign is `k`, composed and decomposed forms are one name), so `tokens.jſon` can be
    // `tokens.json`. No store has a non-ASCII name and nothing has a reason to name one there.
    if !first.is_ascii() {
        return true;
    }
    // Case-insensitively: on such a volume `SETTINGS.JSON` opens `settings.json`.
    let first = first.to_ascii_lowercase();
    if write && WATCHED.contains(&first.as_str()) {
        return true;
    }
    // `service.log` and `service-<name>.log` (a named service's log) all begin with `service`.
    if first.starts_with("service") || first.starts_with(".service") {
        return true;
    }
    STORES.iter().any(|s| {
        first == *s || first.starts_with(&format!("{s}.")) || first.starts_with(&format!(".{s}"))
    })
}

impl Runtime {
    pub(crate) fn unlink_held(&self, dir: &File, name: &str, expected: (u64, u64)) -> bool {
        let mut c = Path::new(name).components();
        if !matches!(c.next(), Some(Component::Normal(_))) || c.next().is_some() {
            return false;
        }
        use rustix::fs::{AtFlags, FileType, statat, unlinkat};
        let Ok(st) = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) else {
            return false;
        };
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
            return false;
        }
        let Ok(fd) = open_at(
            dir.as_fd(),
            OsStr::new(name),
            libc::O_RDONLY | libc::O_NONBLOCK,
            0,
        ) else {
            return false;
        };
        let file = File::from(fd);
        use std::os::unix::fs::MetadataExt;
        let Ok(m) = file.metadata() else { return false };
        if (m.dev(), m.ino()) != expected || self.refuse_writable_file(&file).is_err() {
            return false;
        }
        unlinkat(dir, name, AtFlags::empty()).is_ok()
    }

    pub(crate) fn read_named_held(
        &self,
        dir: &File,
        path: &Path,
        name: &str,
    ) -> Result<File, ErrorBody> {
        self.refuse_state(path)?;
        let fd = open_at(
            dir.as_fd(),
            OsStr::new(name),
            libc::O_RDONLY | libc::O_NONBLOCK,
            0,
        )
        .map_err(|e| err("io", e.to_string()))?;
        let file = File::from(fd);
        let metadata = file.metadata().map_err(|e| err("io", e.to_string()))?;
        if !metadata.is_file() {
            return Err(denied_race());
        }
        if std::os::unix::fs::MetadataExt::nlink(&metadata) > 1 {
            return Err(err("denied", "the file has more than one hard link"));
        }
        self.refuse_store_file(&file)?;
        Ok(file)
    }

    pub(crate) fn unlink_named_held(&self, dir: &File, path: &Path, name: &str) -> bool {
        if self.refuse_state_write(path).is_err() {
            return false;
        }
        use rustix::fs::{AtFlags, FileType, statat, unlinkat};
        let Ok(st) = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) else {
            return false;
        };
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
            return false;
        }
        let Ok(file) = self.read_named_held(dir, path, name) else {
            return false;
        };
        self.refuse_writable_file(&file).is_ok() && unlinkat(dir, name, AtFlags::empty()).is_ok()
    }

    pub(crate) fn publish_held(
        &self,
        dir: &File,
        part: &str,
        target: &str,
        identity: (u64, u64),
        overwrite: bool,
    ) -> Result<(), ErrorBody> {
        use rustix::fs::{AtFlags, FileType, RenameFlags, renameat_with, statat};
        fn valid(name: &str) -> bool {
            let mut c = Path::new(name).components();
            matches!(c.next(), Some(Component::Normal(_))) && c.next().is_none()
        }
        if !valid(part) || !valid(target) {
            return Err(err("invalid_params", "names must be plain file names"));
        }
        let st = statat(dir, part, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| err("denied", e.to_string()))?;
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
            return Err(denied_race());
        }
        let fd = open_at(
            dir.as_fd(),
            OsStr::new(part),
            libc::O_RDONLY | libc::O_NONBLOCK,
            0,
        )
        .map_err(|e| err("denied", e.to_string()))?;
        let file = File::from(fd);
        use std::os::unix::fs::MetadataExt;
        let m = file.metadata().map_err(|e| err("io", e.to_string()))?;
        if (m.dev(), m.ino()) != identity {
            return Err(err("denied", "partial file changed during transfer"));
        }
        self.refuse_writable_file(&file)?;
        match statat(dir, target, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(dst) => {
                if FileType::from_raw_mode(dst.st_mode) != FileType::RegularFile {
                    return Err(denied_race());
                }
                if !overwrite {
                    return Err(err("conflict", "the destination already exists"));
                }
                // `st_dev` is `u64` on Linux and `i32` on macOS: the cast is needed on one.
                #[allow(clippy::unnecessary_cast)]
                let dev = dst.st_dev as u64;
                self.refuse_writable_inode((dev, dst.st_ino))?;
            }
            Err(e) if std::io::Error::from(e).kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(err("denied", e.to_string())),
        }
        if overwrite {
            renameat_with(dir, part, dir, target, RenameFlags::empty())
        } else {
            renameat_with(dir, part, dir, target, RenameFlags::NOREPLACE)
        }
        .map_err(|e| err("io", std::io::Error::from(e).to_string()))
    }

    /// Canonical authorized roots: `files.roots` plus the state directory, minus Seyal's own
    /// stores inside it (see `refuse_state`).
    pub fn read_roots(&self) -> Vec<PathBuf> {
        let confirmed = CONFIRMED_DIR.with(|c| c.borrow().clone());
        let mut v: Vec<PathBuf> = self
            .more
            .core
            .d
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .flow
            .roots
            .iter()
            .map(PathBuf::from)
            .collect();
        v.extend(
            self.st
                .dir
                .as_ref()
                .and_then(|d| std::fs::canonicalize(d).ok()),
        );
        v.extend(confirmed);
        v
    }

    /// The directories whose stores are off limits: this runtime's state directory, the base
    /// state directory a named service lives in (`<base>/sessions/<name>` keeps its stores below
    /// the base, next to `service*.log`), and the default one (a named runtime must not read the
    /// default runtime's stores either).
    fn protected_dirs(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = vec![];
        if let Some(d) = self
            .st
            .dir
            .as_ref()
            .and_then(|d| std::fs::canonicalize(d).ok())
        {
            if d.parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == "sessions")
                && let Some(base) = d.parent().and_then(Path::parent)
            {
                v.push(base.to_path_buf());
            }
            v.push(d);
        }
        for dir in std::iter::once(Runtime::default_state_dir())
            .chain(crate::statelock::managed_state_roots().map(|(_, root)| root))
        {
            if let Ok(root) = std::fs::canonicalize(dir)
                && !v.contains(&root)
            {
                v.push(root);
            }
        }
        v
    }

    /// Seyal's own stores (settings, tokens, hosts, privacy, layout, work records, job spools,
    /// attachments, the sessions of named services, the logs...) live in the state directories; a
    /// content reader or writer must never reach them, whatever `files.roots` says (a root such as
    /// the home directory contains them). Refuses the named stores, their temporary and set-aside
    /// copies, and everything inside the store directories (SEC-F19-05). Other files there (an
    /// input a person put in it) stay readable.
    ///
    /// A state directory is recognised by identity (device and inode of each ancestor of the
    /// path), not by spelling its path: on macOS the same directory is also reachable as
    /// `/System/Volumes/Data/...`, which `canonicalize` does not resolve.
    pub(crate) fn refuse_state(&self, canon: &Path) -> Result<(), ErrorBody> {
        self.refuse_state_for(canon, false)
    }

    /// The same for a writer: also refuses the files Seyal applies by itself (`WATCHED`).
    pub(crate) fn refuse_state_write(&self, canon: &Path) -> Result<(), ErrorBody> {
        self.refuse_state_for(canon, true)
    }

    fn refuse_state_for(&self, canon: &Path, write: bool) -> Result<(), ErrorBody> {
        use std::os::unix::fs::MetadataExt;
        let dirs = self.protected_dirs();
        let ids: Vec<((u64, u64), PathBuf)> = dirs
            .iter()
            .filter_map(|d| {
                let m = std::fs::metadata(d).ok()?;
                Some(((m.dev(), m.ino()), d.clone()))
            })
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let comps: Vec<_> = canon.components().collect();
        let mut cur = PathBuf::new();
        for (i, c) in comps.iter().enumerate() {
            cur.push(c);
            let Ok(m) = std::fs::metadata(&cur) else {
                break;
            };
            let Some((_, root)) = ids.iter().find(|(id, _)| *id == (m.dev(), m.ino())) else {
                continue;
            };
            let name = |k: usize| {
                comps
                    .get(i + 1 + k)
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
            };
            if let Some(first) = name(0)
                && store_name_refused(root, &first, name(1).as_deref(), write)
            {
                return Err(err(
                    "denied",
                    "that is one of Seyal's own stores; it is never readable or writable through files",
                ));
            }
        }
        Ok(())
    }

    /// Refuses an opened file that is one of Seyal's stores, whatever name it was reached by.
    pub(crate) fn refuse_store_file(&self, f: &File) -> Result<(), ErrorBody> {
        match f.metadata() {
            Ok(m) => self.refuse_store_identity(&m),
            Err(_) => Ok(()),
        }
    }

    /// For a writer: a store, or a file Seyal applies by itself, whatever name it was reached by.
    pub(crate) fn refuse_writable_file(&self, f: &File) -> Result<(), ErrorBody> {
        match f.metadata() {
            Ok(m) => self.refuse_writable_identity(&m),
            Err(_) => Ok(()),
        }
    }

    pub(crate) fn refuse_writable_identity(&self, m: &std::fs::Metadata) -> Result<(), ErrorBody> {
        use std::os::unix::fs::MetadataExt;
        self.refuse_writable_inode((m.dev(), m.ino()))
    }

    pub(crate) fn refuse_writable_inode(&self, identity: (u64, u64)) -> Result<(), ErrorBody> {
        use std::os::unix::fs::MetadataExt;
        self.refuse_store_inode(identity)?;
        for dir in self.protected_dirs() {
            for name in WATCHED {
                if std::fs::symlink_metadata(dir.join(name))
                    .is_ok_and(|sm| (sm.dev(), sm.ino()) == identity)
                {
                    return Err(err(
                        "denied",
                        "that file is applied by Seyal itself; it is readable but never writable through files",
                    ));
                }
            }
        }
        Ok(())
    }

    /// The same by metadata (a destination looked at without opening or following it).
    pub(crate) fn refuse_store_identity(&self, m: &std::fs::Metadata) -> Result<(), ErrorBody> {
        use std::os::unix::fs::MetadataExt;
        self.refuse_store_inode((m.dev(), m.ino()))
    }

    fn refuse_store_inode(&self, identity: (u64, u64)) -> Result<(), ErrorBody> {
        use std::os::unix::fs::MetadataExt;
        for dir in self.protected_dirs() {
            for name in STORES {
                if std::fs::symlink_metadata(dir.join(name))
                    .is_ok_and(|sm| (sm.dev(), sm.ino()) == identity)
                {
                    return Err(err(
                        "denied",
                        "that is one of Seyal's own stores; it is never readable or writable through files",
                    ));
                }
            }
        }
        Ok(())
    }

    /// The canonical `path` of a repository a caller may act on (AUZ-01, HNC-02). A person's own
    /// connection (every scope, no limits, no grant) may use any repository, as before. A grant or
    /// restricted caller needs the repository to lie inside `files.roots` (or the state directory), or
    /// to hold or contain the verified working directory of a session it may reach: the places an
    /// agent was started in. One check for every action that reads or writes a repository.
    pub(crate) fn authorize_repo(&self, path: &Path) -> Result<PathBuf, ErrorBody> {
        let caller = crate::access::current();
        if caller.unlimited() {
            return Ok(path.to_path_buf());
        }
        let canon =
            std::fs::canonicalize(path).map_err(|_| err("not_found", "path does not exist"))?;
        self.refuse_state(&canon)?;
        if task_approved_repo(&canon) {
            return Ok(canon);
        }
        if self.read_roots().iter().any(|r| canon.starts_with(r)) {
            return Ok(canon);
        }
        let cwds: Vec<PathBuf> = self
            .sessions
            .locked()
            .iter()
            .filter(|(id, _)| {
                caller
                    .sessions
                    .as_ref()
                    .is_none_or(|l| l.iter().any(|s| s == *id))
            })
            .filter_map(|(_, s)| crate::runtime::state::verified_cwd(s))
            .map(PathBuf::from)
            .collect();
        if cwds
            .iter()
            .any(|c| c.starts_with(&canon) || canon.starts_with(c))
        {
            return Ok(canon);
        }
        Err(err(
            "denied",
            "that repository is outside the authorized roots (files.roots) and is not the working directory of a session this caller may reach",
        ))
    }

    /// The canonical path of an existing `path` that lies inside an authorized root.
    pub fn authorize_read(&self, path: &str) -> Result<PathBuf, ErrorBody> {
        let c = std::fs::canonicalize(path).map_err(|_| err("not_found", "path does not exist"))?;
        self.refuse_state(&c)?;
        if self.read_roots().iter().any(|r| c.starts_with(r)) {
            Ok(c)
        } else {
            Err(err(
                "denied",
                "path is outside the authorized roots (set them with files.roots)",
            ))
        }
    }

    /// Opens an existing regular file for reading inside an authorized root, race-resistantly:
    /// `path` is canonicalized only to find its root and the components below it, then the file
    /// is opened component by component with `O_NOFOLLOW` below that root, so a link swapped in
    /// between the check and the open cannot lead outside. A file with more than one hard link
    /// is refused (its bytes may live outside the root), as is anything not a regular file.
    pub fn open_read(&self, path: &str) -> Result<File, ErrorBody> {
        self.open_read_in(path, &self.read_roots())
    }

    /// `open_read` against an explicit set of roots (the file browser's own, without the state
    /// directory).
    pub fn open_read_in(&self, path: &str, roots: &[PathBuf]) -> Result<File, ErrorBody> {
        let (root, rel) = Self::under(path, roots)?;
        self.open_read_below(&root, &rel)
    }

    /// Open an exact relative name below an already authorized, canonical root. Do not
    /// resolve any symlink in the requested name, even one pointing inside that root.
    pub(crate) fn open_read_below(&self, root: &Path, rel: &Path) -> Result<File, ErrorBody> {
        self.refuse_state(&root.join(rel))?;
        if rel.as_os_str().is_empty() {
            return Err(err("invalid_params", "path is not a regular file"));
        }
        let fd =
            open_below(root, rel, libc::O_RDONLY | libc::O_NONBLOCK, 0).map_err(|e| {
                match e.raw_os_error() {
                    Some(libc::ELOOP | libc::ENOTDIR | libc::EMLINK) => denied_race(),
                    Some(libc::EISDIR) => err("invalid_params", "path is not a regular file"),
                    _ if e.kind() == std::io::ErrorKind::NotFound => {
                        err("not_found", "path does not exist")
                    }
                    _ => err("io", e.to_string()),
                }
            })?;
        let f = File::from(fd);
        self.refuse_store_file(&f)?;
        let m = f.metadata().map_err(|e| err("io", e.to_string()))?;
        if m.is_dir() {
            return Err(err("invalid_params", "path is not a regular file"));
        }
        if !m.is_file() {
            return Err(denied_race());
        }
        if std::os::unix::fs::MetadataExt::nlink(&m) > 1 {
            return Err(err(
                "denied",
                "the file has more than one hard link; its bytes may live outside the root",
            ));
        }
        Ok(f)
    }

    /// Opens a directory below one of `roots` without following links, for the caller to compare
    /// with what it lists by path: a listing of a directory swapped out from under
    /// the check is then detected and refused.
    pub fn open_dir_in(&self, path: &str, roots: &[PathBuf]) -> Result<File, ErrorBody> {
        let (root, rel) = Self::under(path, roots)?;
        self.refuse_state(&root.join(&rel))?;
        open_dir_below(&root, &rel).map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP | libc::ENOTDIR | libc::EMLINK) => denied_race(),
            _ => err("io", e.to_string()),
        })
    }

    /// The root `path` lies under and its remainder, from the canonical path.
    fn under(path: &str, roots: &[PathBuf]) -> Result<(PathBuf, PathBuf), ErrorBody> {
        let canon =
            std::fs::canonicalize(path).map_err(|_| err("not_found", "path does not exist"))?;
        let root = roots
            .iter()
            .filter(|r| canon.starts_with(r))
            .max_by_key(|r| r.as_os_str().len())
            .ok_or_else(|| {
                err(
                    "denied",
                    "path is outside the authorized roots (set them with files.roots)",
                )
            })?;
        let rel = canon.strip_prefix(root).unwrap_or(&canon).to_path_buf();
        Ok((root.clone(), rel))
    }

    /// Holds the canonical parent returned by `authorize_write`. Resolving the path again
    /// here could change the directory whose protected names were checked.
    pub(crate) fn hold_write_parent(&self, parent: &Path) -> Result<File, ErrorBody> {
        self.refuse_state(parent)?;
        if !self
            .read_roots()
            .iter()
            .any(|root| parent.starts_with(root))
        {
            return Err(err("denied", "path is outside the authorized roots"));
        }
        open_absolute_dir(parent)
            .map(File::from)
            .map_err(|e| match e.raw_os_error() {
                Some(libc::ELOOP | libc::ENOTDIR | libc::EMLINK) => denied_race(),
                _ => err("io", e.to_string()),
            })
    }

    /// Opens (creating as `how` says) a regular file for writing inside an authorized root, with
    /// the same race resistance as `open_read`: the parent is walked with `O_NOFOLLOW` below the
    /// root and the name is opened with `O_NOFOLLOW`, mode 0600. An existing hard-linked file
    /// is refused.
    pub fn open_write(&self, path: &Path, how: Create) -> Result<File, ErrorBody> {
        let full = self.authorize_write(path)?;
        let parent = full
            .parent()
            .ok_or_else(|| err("invalid_params", "path must name a file"))?;
        let held = self.hold_write_parent(parent)?;
        self.open_write_held(&held, parent, full.file_name().unwrap_or_default(), how)
    }

    pub(crate) fn open_write_held(
        &self,
        held: &File,
        parent: &Path,
        name: &OsStr,
        how: Create,
    ) -> Result<File, ErrorBody> {
        let path = parent.join(name);
        self.refuse_state_write(&path)?;
        let flags = libc::O_CREAT
            | libc::O_NONBLOCK
            | match how {
                Create::New => libc::O_WRONLY | libc::O_EXCL,
                // Truncated only after the file is checked: truncating on open would destroy a
                // hard-linked file's other name before it could be refused.
                Create::Truncate => libc::O_WRONLY,
                Create::Append => libc::O_WRONLY | libc::O_APPEND,
                Create::AppendRead => libc::O_RDWR | libc::O_APPEND,
            };
        let fd = open_at(held.as_fd(), name, flags, 0o600).map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP | libc::ENOTDIR | libc::EMLINK) => denied_race(),
            _ if e.kind() == std::io::ErrorKind::AlreadyExists => {
                err("conflict", "the file already exists")
            }
            _ => err("io", e.to_string()),
        })?;
        let f = File::from(fd);
        self.refuse_writable_file(&f)?;
        let m = f.metadata().map_err(|e| err("io", e.to_string()))?;
        if !m.is_file() {
            return Err(denied_race());
        }
        if std::os::unix::fs::MetadataExt::nlink(&m) > 1 {
            return Err(err("denied", "the file has more than one hard link"));
        }
        if how == Create::Truncate {
            f.set_len(0).map_err(|e| err("io", e.to_string()))?;
        }
        Ok(f)
    }

    /// Renames `from` to `to` (same directory, inside an authorized root) through the held
    /// directory: the directory is opened below the root without following links and the rename
    /// is `renameat` on that descriptor, so a swap of the directory path cannot redirect it.
    pub fn rename_within(&self, from: &Path, to: &Path) -> Result<(), ErrorBody> {
        let (Some(dir), Some(a), Some(b)) = (to.parent(), from.file_name(), to.file_name()) else {
            return Err(err("invalid_params", "paths must name files"));
        };
        if from.parent() != Some(dir) {
            return Err(err("invalid_params", "rename stays within one directory"));
        }
        // Open and hold the authorized parent before checking either entry. All entry checks and
        // the rename then refer to this same directory, even if its path is replaced meanwhile.
        let (root, rel) = Self::under(&dir.to_string_lossy(), &self.read_roots())?;
        let canon_dir = root.join(&rel);
        self.refuse_state_write(&canon_dir.join(a))?;
        self.refuse_state_write(&canon_dir.join(b))?;
        let held = open_dir_below(&root, &rel).map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP | libc::ENOTDIR | libc::EMLINK) => denied_race(),
            _ => err("io", e.to_string()),
        })?;
        // Inspect an existing destination relative to the held parent. Nonblocking open avoids
        // hanging on a FIFO; O_NOFOLLOW means a link is never traversed. Errors other than a
        // missing destination are refusals, never permission to replace an unchecked entry.
        use rustix::fs::{AtFlags, FileType, statat};
        match statat(&held, b, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) if FileType::from_raw_mode(st.st_mode) == FileType::RegularFile => {
                // `st_dev` is `u64` on Linux and `i32` on macOS: the cast is needed on one.
                #[allow(clippy::unnecessary_cast)]
                let dev = st.st_dev as u64;
                self.refuse_writable_inode((dev, st.st_ino))?;
            }
            Ok(_) => return Err(denied_race()),
            Err(e) if std::io::Error::from(e).kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(err("denied", format!("rename destination refused: {e}"))),
        }
        rustix::fs::renameat(&held, a, &held, b)
            .map_err(|e| err("io", std::io::Error::from(e).to_string()))
    }

    pub(crate) fn atomic_write_held(
        &self,
        held: &File,
        dir: &Path,
        temp: &str,
        target: &str,
        bytes: &[u8],
    ) -> Result<(), ErrorBody> {
        self.refuse_state_write(&dir.join(temp))?;
        self.refuse_state_write(&dir.join(target))?;
        let fd = open_at(
            held.as_fd(),
            OsStr::new(temp),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            0o600,
        )
        .map_err(|e| err("io", e.to_string()))?;
        let mut file = File::from(fd);
        let result = (|| {
            std::io::Write::write_all(&mut file, bytes).map_err(|e| err("io", e.to_string()))?;
            file.sync_all().map_err(|e| err("io", e.to_string()))?;
            rustix::fs::renameat(held, temp, held, target)
                .map_err(|e| err("io", std::io::Error::from(e).to_string()))
        })();
        if result.is_err() {
            let _ = rustix::fs::unlinkat(held, temp, rustix::fs::AtFlags::empty());
        }
        result
    }

    /// The path to create for `path`: its directory must exist inside an authorized root and the
    /// final name must not be a symlink.
    pub fn authorize_write(&self, path: &Path) -> Result<PathBuf, ErrorBody> {
        let name = path
            .file_name()
            .ok_or_else(|| err("invalid_params", "path must name a file"))?;
        let dir = path
            .parent()
            .and_then(|d| std::fs::canonicalize(d).ok())
            .ok_or_else(|| err("not_found", "directory does not exist"))?;
        self.refuse_state(&dir)?;
        if !self.read_roots().iter().any(|r| dir.starts_with(r)) {
            return Err(err(
                "denied",
                "path is outside the authorized roots (set them with files.roots)",
            ));
        }
        let full = dir.join(name);
        // The leaf as typed, before anything is created: refusing after `O_CREAT` would leave a
        // new (empty) store behind.
        self.refuse_state_write(&full)?;
        if std::fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(err("denied", "the target is a symlink"));
        }
        Ok(full)
    }
}

#[cfg(test)]
mod fs_confinement_tests {
    use super::{open_absolute_dir, task_approved_repo, with_task_approved_repo};
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn absolute_root_walk_rejects_symlink_ancestors_and_opens_real_roots() {
        let base =
            fs::canonicalize(crate::test_support::unique_dir("fs-confinement-root")).unwrap();
        let actual = base.join("actual");
        let alias = base.join("alias");
        fs::create_dir_all(actual.join("child")).unwrap();
        symlink(&actual, &alias).unwrap();

        assert!(open_absolute_dir(&actual).is_ok());
        assert!(open_absolute_dir(&alias.join("child")).is_err());

        crate::test_support::remove_own(&base).unwrap();
    }

    #[test]
    fn task_folder_approval_is_exact_scoped_and_bound_to_inode() {
        let base = crate::test_support::unique_dir("task-approved-root");
        let approved = base.join("approved");
        let sibling = base.join("sibling");
        fs::create_dir_all(&approved).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        use std::os::unix::fs::MetadataExt;
        let original = fs::symlink_metadata(&approved).unwrap();
        let original_identity = (original.dev(), original.ino());
        assert!(
            with_task_approved_repo(&approved, None, || {
                assert!(task_approved_repo(&approved.canonicalize().unwrap()));
                assert!(!task_approved_repo(&sibling.canonicalize().unwrap()));
                let old = base.join("old-approved");
                fs::rename(&approved, &old).unwrap();
                fs::create_dir(&approved).unwrap();
                assert!(!task_approved_repo(&approved.canonicalize().unwrap()));
            })
            .is_some()
        );
        assert!(!task_approved_repo(&approved.canonicalize().unwrap()));
        assert!(with_task_approved_repo(&approved, Some(original_identity), || ()).is_none());
        crate::test_support::remove_own(&base).unwrap();
    }
}

thread_local! {
    /// The one folder a person confirmed for the transfer running on this thread (see
    /// [`ConfirmedDir`]); never stored, never set from the wire.
    static CONFIRMED_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// A person's confirmation of one local folder for the call in progress (CONN-013): the transfer
/// card names the exact file, so its folder counts as authorized until this guard drops. Seyal's
/// own stores stay refused (`refuse_state`). Only an unrestricted caller may open one.
pub(crate) struct ConfirmedDir;

impl ConfirmedDir {
    pub(crate) fn open(dir: &Path) -> Option<ConfirmedDir> {
        let canon = std::fs::canonicalize(dir).ok()?;
        CONFIRMED_DIR.with(|c| *c.borrow_mut() = Some(canon));
        Some(ConfirmedDir)
    }
}

impl Drop for ConfirmedDir {
    fn drop(&mut self) {
        CONFIRMED_DIR.with(|c| *c.borrow_mut() = None);
    }
}
