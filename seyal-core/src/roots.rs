//! Where file-reading actions may read, and where capture may write.
//!
//! Authorized roots are the directories an admin set with `files.roots`, plus the state
//! directory. A path is canonicalized (symlinks resolved) before the check, and the canonical
//! path is what callers open, so a symlink inside a root cannot lead outside it. With no roots
//! set only the state directory is readable.

use std::{
    ffi::{CString, OsStr},
    fs::File,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::ffi::OsStrExt,
    },
    path::{Component, Path, PathBuf},
};

use crate::{
    proto::ErrorBody,
    runtime::{Runtime, err},
};

/// `openat(2)` of one name below an open directory, never following a symlink in that name.
fn open_at(dir: RawFd, name: &OsStr, flags: i32, mode: u32) -> std::io::Result<OwnedFd> {
    let c = CString::new(name.as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    // SAFETY: `dir` is an open directory descriptor that outlives the call, `c` is a valid
    // NUL-terminated string, and the flags and mode are plain integers.
    let fd = unsafe {
        libc::openat(
            dir,
            c.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            mode as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` was just returned by a successful openat, so it is open and owned by nobody
    // else.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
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
    let rootfd = File::open(root)?;
    let Some((last, dirs)) = comps.split_last() else {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    };
    let mut cur: Option<OwnedFd> = None;
    for d in dirs {
        let at = cur.as_ref().map_or(rootfd.as_raw_fd(), |f| f.as_raw_fd());
        cur = Some(open_at(at, d, libc::O_RDONLY | libc::O_DIRECTORY, 0)?);
    }
    let at = cur.as_ref().map_or(rootfd.as_raw_fd(), |f| f.as_raw_fd());
    open_at(at, last, last_flags, mode)
}

/// One directory entry as seen through a held descriptor.
pub struct DirRow {
    pub name: std::ffi::OsString,
    pub kind: &'static str, // file | dir | symlink | other
    pub size: Option<u64>,
}

/// Lists the directory `dir` is open on, reading the descriptor itself (`fdopendir` on a duplicate,
/// `fstatat` without following links), never the path: whatever the path now names, this is the
/// directory that was checked. At most `max` entries.
pub fn list_held(dir: &File, max: usize) -> std::io::Result<Vec<DirRow>> {
    // SAFETY: `dir` is an open descriptor for the duration of the call; dup returns a new
    // descriptor we own, or -1.
    let fd = unsafe { libc::dup(dir.as_raw_fd()) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is a valid directory descriptor we own; on success the DIR takes it over
    // (closedir closes it), on failure we close it ourselves below.
    let d = unsafe { libc::fdopendir(fd) };
    if d.is_null() {
        let e = std::io::Error::last_os_error();
        // SAFETY: fdopendir failed, so `fd` is still ours and open.
        unsafe { libc::close(fd) };
        return Err(e);
    }
    let dirfd = {
        // SAFETY: `d` is the valid DIR returned above.
        unsafe { libc::dirfd(d) }
    };
    let mut rows = vec![];
    loop {
        if rows.len() >= max {
            break;
        }
        // SAFETY: `d` is a valid open DIR; readdir returns null at the end or on error, else a
        // pointer valid until the next readdir/closedir call, which we copy out of at once.
        let ent = unsafe { libc::readdir(d) };
        if ent.is_null() {
            break;
        }
        // SAFETY: a non-null dirent from readdir holds a NUL-terminated d_name.
        let name = unsafe { std::ffi::CStr::from_ptr((*ent).d_name.as_ptr()) }.to_owned();
        let bytes = name.as_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        // SAFETY: an all-zero `stat` is a valid value (plain integers).
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `st` is a valid out-parameter; `dirfd` is open while `d` is; `name` is
        // NUL-terminated.
        let rc = unsafe { libc::fstatat(dirfd, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) };
        let (kind, size) = if rc != 0 {
            ("other", None)
        } else {
            match st.st_mode & libc::S_IFMT {
                libc::S_IFREG => ("file", Some(st.st_size as u64)),
                libc::S_IFDIR => ("dir", None),
                libc::S_IFLNK => ("symlink", None),
                _ => ("other", None),
            }
        };
        rows.push(DirRow {
            name: OsStr::from_bytes(bytes).to_owned(),
            kind,
            size,
        });
    }
    // SAFETY: `d` is the open DIR from fdopendir and is not used again.
    unsafe { libc::closedir(d) };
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

/// Opens a directory without following a final link.
fn open_below_dir(dir: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
}

fn denied_race() -> ErrorBody {
    err(
        "denied",
        "a symlink or special file was found below the authorized root; refused",
    )
}

/// Files and directories directly in the state directory that Seyal owns.
const STORES: &[&str] = &[
    "layout.json",
    "terminal-runtime.json",
    "settings.json",
    "privacy.json",
    "tokens.json",
    "hosts.json",
    "work.json",
    "more.json",
    "more",
    "work",
    "jobs",
    "blobs",
    "ext",
    "shell-integration",
    ".seyal-state-version",
    "history",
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
    /// Canonical authorized roots: `files.roots` plus the state directory, minus Seyal's own
    /// stores inside it (see `refuse_state`).
    pub fn read_roots(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = self
            .more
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
        if let Some(def) = Runtime::default_state_file()
            .parent()
            .and_then(|d| std::fs::canonicalize(d).ok())
            && !v.contains(&def)
        {
            v.push(def);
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
        self.refuse_store_identity(m)?;
        for dir in self.protected_dirs() {
            for name in WATCHED {
                if std::fs::symlink_metadata(dir.join(name))
                    .is_ok_and(|sm| sm.dev() == m.dev() && sm.ino() == m.ino())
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
        for dir in self.protected_dirs() {
            for name in STORES {
                if std::fs::symlink_metadata(dir.join(name))
                    .is_ok_and(|sm| sm.dev() == m.dev() && sm.ino() == m.ino())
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

    /// Removes the regular file `name` from the directory `dir` through a held descriptor (no
    /// path is joined, so a link swapped in cannot redirect it). `name` must be one plain file
    /// name; Seyal's own stores are never removed. Returns whether it is gone.
    pub(crate) fn unlink_in(&self, dir: &Path, name: &str) -> bool {
        let one_name = {
            let mut c = Path::new(name).components();
            matches!(c.next(), Some(std::path::Component::Normal(_))) && c.next().is_none()
        };
        if !one_name || name.contains('\0') {
            return false;
        }
        let Ok(canon) = std::fs::canonicalize(dir) else {
            return false;
        };
        if self.refuse_state(&canon.join(name)).is_err() {
            return false;
        }
        let Ok(held) = open_below_dir(&canon) else {
            return false;
        };
        let Ok(c) = CString::new(name.as_bytes()) else {
            return false;
        };
        // SAFETY: `held` is an open directory descriptor; `c` is NUL-terminated, a single name.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: as above; `st` is a valid out-pointer.
        let rc = unsafe {
            libc::fstatat(
                held.as_raw_fd(),
                c.as_ptr(),
                &mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc != 0 {
            return std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound;
        }
        if st.st_mode & libc::S_IFMT != libc::S_IFREG {
            return false;
        }
        // SAFETY: as above.
        unsafe { libc::unlinkat(held.as_raw_fd(), c.as_ptr(), 0) == 0 }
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
        self.refuse_state(&root.join(&rel))?;
        if rel.as_os_str().is_empty() {
            return Err(err("invalid_params", "path is not a regular file"));
        }
        let fd =
            open_below(&root, &rel, libc::O_RDONLY | libc::O_NONBLOCK, 0).map_err(|e| {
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
    /// with what it lists by path (`same_dir`): a listing of a directory swapped out from under
    /// the check is then detected and refused.
    pub fn open_dir_in(&self, path: &str, roots: &[PathBuf]) -> Result<File, ErrorBody> {
        let (root, rel) = Self::under(path, roots)?;
        self.refuse_state(&root.join(&rel))?;
        if rel.as_os_str().is_empty() {
            return File::open(&root).map_err(|e| err("io", e.to_string()));
        }
        open_below(&root, &rel, libc::O_RDONLY | libc::O_DIRECTORY, 0)
            .map(File::from)
            .map_err(|e| match e.raw_os_error() {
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

    /// Opens (creating as `how` says) a regular file for writing inside an authorized root, with
    /// the same race resistance as `open_read`: the parent is walked with `O_NOFOLLOW` below the
    /// root and the name is opened with `O_NOFOLLOW`, mode 0600. An existing hard-linked file
    /// is refused.
    pub fn open_write(&self, path: &Path, how: Create) -> Result<File, ErrorBody> {
        let full = self.authorize_write(path)?;
        self.refuse_state_write(&full)?;
        let root = self
            .read_roots()
            .into_iter()
            .filter(|r| full.starts_with(r))
            .max_by_key(|r| r.as_os_str().len())
            .ok_or_else(|| err("denied", "path is outside the authorized roots"))?;
        let rel = full.strip_prefix(&root).unwrap_or(&full);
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
        let fd = open_below(&root, rel, flags, 0o600).map_err(|e| match e.raw_os_error() {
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
        // Both ends are judged as typed, and an existing destination by what it is on disk.
        let canon_dir =
            std::fs::canonicalize(dir).map_err(|_| err("not_found", "directory does not exist"))?;
        self.refuse_state_write(&canon_dir.join(a))?;
        self.refuse_state_write(&canon_dir.join(b))?;
        // By metadata, without following a link or opening anything: a FIFO there must not block.
        if let Ok(dest) = std::fs::symlink_metadata(canon_dir.join(b)) {
            self.refuse_writable_identity(&dest)?;
        }
        let held = self.open_dir_in(&dir.to_string_lossy(), &self.read_roots())?;
        let (ca, cb) = (
            CString::new(a.as_bytes()).map_err(|_| err("invalid_params", "bad name"))?,
            CString::new(b.as_bytes()).map_err(|_| err("invalid_params", "bad name"))?,
        );
        // SAFETY: `held` is an open directory descriptor for the call; both names are valid
        // NUL-terminated strings without slashes (file names of one directory).
        let rc =
            unsafe { libc::renameat(held.as_raw_fd(), ca.as_ptr(), held.as_raw_fd(), cb.as_ptr()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(err("io", std::io::Error::last_os_error().to_string()))
        }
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
