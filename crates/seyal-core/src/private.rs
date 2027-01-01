//! Owner-only storage (SEC-001): every directory Seyal creates for its own data is 0700 and
//! every file 0600, regardless of the process umask. Writers go through here so the rule has one
//! home and one test (`tests/sec_core.rs`).

use std::{
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

/// Creates `dir` and any missing parents with mode 0700. An existing directory is left alone.
pub fn create_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// Removes group/other access from a directory we own (never one owned by someone else, and
/// never called on shared locations such as the temp dir).
pub fn tighten_dir(dir: &Path) -> std::io::Result<()> {
    let m = std::fs::metadata(dir)?;
    if m.is_dir() && m.uid() == crate::platform::sys::uid() && m.mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The largest state file read whole (a larger one is treated as unreadable and left untouched).
pub const MAX_STATE_BYTES: u64 = 64 * 1024 * 1024;

/// Refuses a state-store body the loader could not read back. A file over [`MAX_STATE_BYTES`] is
/// `InvalidData` to [`read_bounded`], so writing one would be silent data loss at the next start:
/// the store would load empty and frozen while the change that caused it is gone. Serializers of
/// a whole-file JSON store (the ones whose readers pass `MAX_STATE_BYTES`) call this before the
/// write, so instead the previous, readable file is kept, the save fails loudly
/// (`core.health.write_failures`), and memory stays the source of truth (F07) until the store is
/// small enough to persist again. The write and read caps thus stay consistent.
pub fn check_state_size(len: usize) -> std::io::Result<()> {
    if len as u64 > MAX_STATE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "state store body is {len} bytes, over the {MAX_STATE_BYTES}-byte cap the loader reads"
            ),
        ));
    }
    Ok(())
}

/// A point in an atomic write where a fault can be injected (F11). The order is the order of
/// the steps: create the temp file, write it, sync it, rename it over the target, sync the
/// directory, and remove the temp file after a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Create,
    Write,
    Sync,
    Rename,
    DirSync,
    Cleanup,
}

/// What an injected fault does at a [`Step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The step fails with this error kind (disk full, permission denied, I/O error ...). The
    /// writer cleans up as it does for a real failure. At `Write` half of the bytes are written
    /// first (a short write); at `Cleanup` the temp file is left behind.
    Fail(std::io::ErrorKind),
    /// The process dies at this step: it returns at once and leaves exactly what a real crash
    /// would leave on disk (no cleanup).
    Crash,
}

/// The seam at every persistence boundary. The default is no faults; tests pass their own.
pub trait Inject {
    /// The fault to apply at `step` of a write to `target`, if any.
    fn at(&self, step: Step, target: &Path) -> Option<Fault>;
    /// A forced temp-name suffix for creation attempt `attempt` (tests use it to collide with a
    /// planted file); `None` picks an unpredictable one.
    fn temp_suffix(&self, _attempt: u32) -> Option<String> {
        None
    }
}

/// No faults.
pub struct Healthy;

impl Inject for Healthy {
    fn at(&self, _step: Step, _target: &Path) -> Option<Fault> {
        None
    }
}

/// Writes `bytes` to `path` through a private temp file and an atomic rename, mode 0600.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_injected(path, bytes, false, &Healthy)
}

/// Like [`write`], and durable: the temp file is synced before the rename and the directory after
/// it, so a crash leaves either the old or the new content, never a lost update. A failed
/// directory sync is an error for which [`written_not_durable`] is true: the new content is
/// already in place.
pub fn write_durable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_injected(path, bytes, true, &Healthy)
}

/// Atomically publishes a complete, durable private file only when the target name is free.
pub(crate) fn write_durable_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_full(path, bytes, true, 0o600, true, &Healthy)
}

/// Temp files of writes in flight in this process (never swept as stale).
static IN_FLIGHT: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
static TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const TEMP_TAG: &str = ".tmp-";
const MAX_CREATE_ATTEMPTS: u32 = 8;

fn temp_prefix(path: &Path) -> std::ffi::OsString {
    let mut p = std::ffi::OsString::from(".");
    p.push(path.file_name().unwrap_or_default());
    p.push(TEMP_TAG);
    p
}

/// The temp file removes itself unless the write committed or the process "crashed".
struct Tmp<'a> {
    path: PathBuf,
    target: &'a Path,
    inject: &'a dyn Inject,
    armed: bool,
}

impl Tmp<'_> {
    /// Applies an injected fault at `step`, if any.
    fn gate(&mut self, step: Step) -> std::io::Result<()> {
        match self.inject.at(step, self.target) {
            None => Ok(()),
            Some(Fault::Fail(kind)) => Err(std::io::Error::new(
                kind,
                format!("injected fault at {step:?}"),
            )),
            Some(Fault::Crash) => {
                self.armed = false;
                Err(std::io::Error::other(format!("injected crash at {step:?}")))
            }
        }
    }
}

impl Drop for Tmp<'_> {
    fn drop(&mut self) {
        if self.armed && self.inject.at(Step::Cleanup, self.target).is_none() {
            let _ = std::fs::remove_file(&self.path);
        }
        if let Ok(mut v) = IN_FLIGHT.lock() {
            v.retain(|p| p != &self.path);
        }
    }
}

/// Creates the temp file next to `path`: exclusive (`O_EXCL`, so a planted file or symlink of the
/// same name is never opened or followed), mode 0600, an unpredictable name unique per writer.
fn create_temp<'a>(
    path: &'a Path,
    inject: &'a dyn Inject,
) -> std::io::Result<(std::fs::File, Tmp<'a>)> {
    for attempt in 0..MAX_CREATE_ATTEMPTS {
        let suffix = inject.temp_suffix(attempt).unwrap_or_else(|| {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            let seq = TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            format!("{}-{seq}-{nanos:x}", std::process::id())
        });
        let mut name = temp_prefix(path);
        name.push(suffix);
        let tmp = path.with_file_name(name);
        // Listed as in flight before it exists, so a sweep can never see it unlisted.
        if let Ok(mut v) = IN_FLIGHT.lock() {
            v.push(tmp.clone());
        }
        let opened = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp);
        if opened.is_err()
            && let Ok(mut v) = IN_FLIGHT.lock()
        {
            v.retain(|p| p != &tmp);
        }
        match opened {
            Ok(f) => {
                let t = Tmp {
                    path: tmp,
                    target: path,
                    inject,
                    armed: true,
                };
                return Ok((f, t));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no free temporary file name",
    ))
}

/// The error of a durable write whose rename landed but whose directory sync failed: the target
/// already holds the new complete content, which may or may not survive a power loss. Callers
/// tell it apart from every other failure (where the target is unchanged) with
/// [`written_not_durable`]; its `kind()` is the sync's own.
#[derive(Debug)]
struct WrittenNotDurable(String);

impl std::fmt::Display for WrittenNotDurable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "directory sync failed after the rename ({}): the new content is in place, not confirmed durable",
            self.0
        )
    }
}

impl std::error::Error for WrittenNotDurable {}

/// True when `e` is from a durable write that replaced the target but could not confirm it
/// durable (the directory sync after the rename failed). Any other write error left the target
/// with its previous content.
pub fn written_not_durable(e: &std::io::Error) -> bool {
    e.get_ref().is_some_and(|i| i.is::<WrittenNotDurable>())
}

/// The atomic write with the fault seam. On any error the target holds its previous complete
/// content, except an error from the final directory sync, after the rename: then it holds the
/// new complete content and [`written_not_durable`] is true for the error. The temp file is
/// removed. `path` is replaced as a name: a symlink there is
/// replaced, never followed.
pub fn write_injected(
    path: &Path,
    bytes: &[u8],
    durable: bool,
    inject: &dyn Inject,
) -> std::io::Result<()> {
    write_full(path, bytes, durable, 0o600, false, inject)
}

/// Durable atomic write of a file that must end up with `mode` (a user's own file whose mode is
/// kept). The temp file is private until it has its final content and mode.
pub fn write_durable_mode(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    write_full(path, bytes, true, mode, false, &Healthy)
}

fn write_full(
    path: &Path,
    bytes: &[u8],
    durable: bool,
    mode: u32,
    create_new: bool,
    inject: &dyn Inject,
) -> std::io::Result<()> {
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        create_dir(d)?;
    }
    let mut tmp_guard_slot: Option<Tmp<'_>> = None;
    let r = (|| {
        if let Some(f) = inject.at(Step::Create, path) {
            return Err(match f {
                Fault::Fail(kind) => std::io::Error::new(kind, "injected fault at Create"),
                Fault::Crash => std::io::Error::other("injected crash at Create"),
            });
        }
        let (mut f, tmp) = create_temp(path, inject)?;
        let tmp = tmp_guard_slot.insert(tmp);
        match inject.at(Step::Write, path) {
            Some(Fault::Fail(kind)) => {
                let _ = f.write_all(&bytes[..bytes.len() / 2]);
                return Err(std::io::Error::new(kind, "injected fault at Write"));
            }
            Some(Fault::Crash) => {
                let _ = f.write_all(&bytes[..bytes.len() / 2]);
                tmp.armed = false;
                return Err(std::io::Error::other("injected crash at Write"));
            }
            None => f.write_all(bytes)?,
        }
        if mode != 0o600 {
            f.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        if durable {
            tmp.gate(Step::Sync)?;
            f.sync_all()?;
        }
        drop(f);
        tmp.gate(Step::Rename)?;
        if create_new {
            // Both names are on the same filesystem. The destination becomes visible complete,
            // and an existing name, including a symlink, makes the link fail atomically.
            std::fs::hard_link(&tmp.path, path)?;
            tmp.armed = std::fs::remove_file(&tmp.path).is_err();
        } else {
            std::fs::rename(&tmp.path, path)?;
            tmp.armed = false;
        }
        if durable {
            let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
            let synced = match inject.at(Step::DirSync, path) {
                Some(Fault::Fail(kind)) => {
                    Err(std::io::Error::new(kind, "injected fault at DirSync"))
                }
                Some(Fault::Crash) => Err(std::io::Error::other("injected crash at DirSync")),
                None => {
                    std::fs::File::open(dir.unwrap_or(Path::new("."))).and_then(|d| d.sync_all())
                }
            };
            return synced
                .map_err(|e| std::io::Error::new(e.kind(), WrittenNotDurable(e.to_string())));
        }
        Ok(())
    })();
    drop(tmp_guard_slot);
    r
}

/// Reads at most `max` bytes of `path`; a larger file is an `InvalidData` error (it is never
/// read whole), so a hostile or runaway state file cannot exhaust memory. A symlink in the last
/// place is refused (`O_NOFOLLOW`, like the writes): a store file is never a link.
pub fn read_bounded(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    read_bounded_with(path, max, libc::O_NOFOLLOW)
}

/// [`read_bounded`] for a file that belongs to the user or another tool (their own config, which
/// a dotfile manager may link into place): a symlink is followed.
pub fn read_bounded_following(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    read_bounded_with(path, max, 0)
}

fn read_bounded_with(path: &Path, max: u64, flags: i32) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)?;
    let mut buf = Vec::new();
    f.take(max.saturating_add(1)).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{} is larger than {max} bytes", path.display()),
        ));
    }
    Ok(buf)
}

/// Removes temp files a crashed writer left next to `path` (same file name, `.tmp-<pid>-...`),
/// skipping this process's writes in flight and those of a live process. Returns how many.
pub fn sweep_temps(path: &Path) -> usize {
    match path.parent() {
        Some(dir) => sweep(dir, Some(&temp_prefix(path))),
        None => 0,
    }
}

/// Like [`sweep_temps`], for every file of `dir` written through this module. Only for a
/// directory that holds nothing but such files' own temps (the job spool).
pub(crate) fn sweep_temps_in(dir: &Path) -> usize {
    sweep(dir, None)
}

fn sweep(dir: &Path, prefix: Option<&std::ffi::OsStr>) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut n = 0;
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        let rest = match prefix.and_then(|p| p.to_str()) {
            Some(p) => name.strip_prefix(p),
            None => name
                .strip_prefix('.')
                .and_then(|n| n.split_once(TEMP_TAG))
                .map(|(_, rest)| rest),
        };
        let Some(rest) = rest else { continue };
        let Some(pid) = rest.split('-').next().and_then(|p| p.parse::<i32>().ok()) else {
            continue;
        };
        // Never judge pid 0 or a negative number (kill(0) / kill(-1) address groups).
        if pid <= 0 {
            continue;
        }
        let p = e.path();
        let ours = pid == std::process::id() as i32;
        if !ours && pid_alive(pid) {
            continue;
        }
        // The in-flight list is checked under its lock at the moment of removal, so a temp this
        // process creates while the directory is being listed is never taken.
        let Ok(busy) = IN_FLIGHT.lock() else { continue };
        if busy.contains(&p) {
            continue;
        }
        if std::fs::remove_file(&p).is_ok() {
            n += 1;
        }
    }
    n
}

fn pid_alive(pid: i32) -> bool {
    // Signal 0 only checks that the process exists (EPERM: it exists, owned by another user).
    crate::platform::sys::exists_any_owner(pid)
}

/// Reads at most `cap` bytes of a regular file inside a repository (or other tree a stranger
/// controls): the last name is never followed (`O_NOFOLLOW`), the open does not block on a FIFO
/// (`O_NONBLOCK`), and anything that is not a regular file (a device such as `/dev/zero`, a FIFO,
/// a directory) is refused, so a planted entry cannot hang the daemon or fill its memory.
/// `None` when it cannot be read that way.
pub fn read_regular(path: &Path, cap: u64) -> Option<Vec<u8>> {
    read_regular_if(path, cap, |_| true).ok()
}

/// Bounded read for a store that carries authority to start a process.
pub(crate) fn read_owned_regular(path: &Path, cap: u64) -> std::io::Result<Vec<u8>> {
    read_regular_if(path, cap, |m| {
        m.uid() == crate::platform::sys::euid() && m.mode() & 0o077 == 0
    })
}

pub(crate) fn read_regular_if(
    path: &Path,
    cap: u64,
    allowed: impl FnOnce(&std::fs::Metadata) -> bool,
) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = f.metadata()?;
    if !metadata.is_file() || !allowed(&metadata) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let mut buf = Vec::new();
    f.take(cap).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Whether `rest` (what follows `<file>.`) names a copy Seyal keeps beside a store file:
/// `v<N>.bak`, `corrupt-*` or `prev`. The one definition both [`remove_copies`] and
/// [`sweep_expired_copies`] use.
fn is_copy_suffix(rest: &str) -> bool {
    let backup = rest
        .strip_prefix('v')
        .and_then(|r| r.strip_suffix(".bak"))
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
    backup || rest.starts_with("corrupt-") || rest == "prev"
}

/// The name of the kept copy of the single `more.json` before the store was split.
const PRE_SPLIT_SUFFIX: &str = "pre-split";

/// How far below the state directory [`sweep_expired_copies`] looks (`ext/`, `more/`, `work/`).
const SWEEP_DEPTH: u32 = 3;

/// Removes, under `dir` (the state directory), the older copies Seyal keeps beside its store files
/// once they are more than `days` old at `now`: `<store>.json.v<N>.bak`, `.corrupt-*`, `.prev` and
/// `.pre-split`. The single owner of expiry; `privacy.delete` removes them at once with
/// [`remove_copies`]. `days` 0 means never. Only regular files named after a `.json` store are
/// touched, never the store itself and never a copy that is younger. A copy's age is its
/// modification time, except `.corrupt-<secs>-<n>`, which carries the time it was set aside (the
/// file keeps the time of its content). Returns how many were removed; a failure to remove one
/// leaves it for the next sweep.
pub fn sweep_expired_copies(dir: &Path, days: u64, now: std::time::SystemTime) -> usize {
    if days == 0 {
        return 0;
    }
    let Some(max_age) = days.checked_mul(86_400).map(std::time::Duration::from_secs) else {
        return 0;
    };
    sweep_level(dir, max_age, now, SWEEP_DEPTH)
}

fn sweep_level(
    dir: &Path,
    max_age: std::time::Duration,
    now: std::time::SystemTime,
    depth: u32,
) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for e in entries.flatten().take(4096) {
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        if meta.is_dir() {
            if depth > 0 {
                removed += sweep_level(&e.path(), max_age, now, depth - 1);
            }
            continue;
        }
        let Some(name) = e.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !meta.is_file() || !is_expirable_copy(&name) {
            continue;
        }
        let aside = name
            .rsplit_once(".corrupt-")
            .and_then(|(_, r)| r.split('-').next())
            .and_then(|secs| secs.parse::<u64>().ok())
            .map(|secs| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs));
        let Some(stamp) = aside.or_else(|| meta.modified().ok()) else {
            continue;
        };
        // A stamp in the future (a clock set back) is young, never expired.
        if now.duration_since(stamp).is_ok_and(|age| age > max_age)
            && std::fs::remove_file(e.path()).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

/// `<base>.json.<copy suffix>` with a non-empty base.
fn is_expirable_copy(name: &str) -> bool {
    name.match_indices('.').any(|(i, _)| {
        let (base, rest) = (&name[..i], &name[i + 1..]);
        base.len() > ".json".len()
            && base.ends_with(".json")
            && (is_copy_suffix(rest) || rest == PRE_SPLIT_SUFFIX)
    })
}

/// Removes the copies Seyal keeps beside a store file: schema backups (`<file>.v<N>.bak`), files
/// set aside as corrupt (`<file>.corrupt-*`) and the last-good snapshot (`<file>.prev`), for a
/// deletion that must not leave the old content behind. Returns the first failure, after trying
/// them all.
pub fn remove_copies(path: &Path) -> std::io::Result<usize> {
    let (Some(dir), Some(name)) = (
        path.parent(),
        path.file_name().and_then(|n| n.to_str()).map(str::to_owned),
    ) else {
        return Ok(0);
    };
    let (mut n, mut first) = (0, None);
    for e in std::fs::read_dir(dir)?.flatten() {
        let f = e.file_name();
        let Some(rest) = f
            .to_str()
            .and_then(|f| f.strip_prefix(&name))
            .and_then(|r| r.strip_prefix('.'))
        else {
            continue;
        };
        if is_copy_suffix(rest) {
            match std::fs::remove_file(e.path()) {
                Ok(()) => n += 1,
                Err(err) => first = first.or(Some(err)),
            }
        }
    }
    first.map_or(Ok(n), Err)
}

/// Sets `path` aside under a unique `<path>.<tag>-<secs>-<n>` name, never replacing an existing
/// file, so earlier quarantined copies are kept. A failure leaves the original where it was.
pub fn set_aside(path: &Path, tag: &str) -> std::io::Result<PathBuf> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    for n in 0..1000u32 {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{tag}-{stamp}-{n}"));
        let to = PathBuf::from(name);
        // Single owner of the state directory: a name that is free now stays free until the
        // rename. rename(2) moves a symlink as a name and never follows it.
        if std::fs::symlink_metadata(&to).is_err() {
            std::fs::rename(path, &to)?;
            return Ok(to);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no free quarantine name",
    ))
}

#[cfg(test)]
thread_local! {
    /// Test hook: while set on this thread, `random_hex` fails as if the system source did.
    pub(crate) static FAIL_RANDOM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether two secrets (or their hashes) are equal, in time that depends only on their length.
/// Use it for every comparison of a presented secret with a stored one.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// `bytes` random bytes from the OS, as lowercase hex. An error means there is no randomness: the
/// caller must refuse, never fall back to something guessable.
pub fn random_hex(bytes: usize) -> std::io::Result<String> {
    use std::io::Read;
    #[cfg(test)]
    if FAIL_RANDOM.with(std::cell::Cell::get) {
        return Err(std::io::Error::other("injected: no system randomness"));
    }
    let mut b = vec![0u8; bytes];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

#[cfg(test)]
mod secret_tests {
    use serde_json::json;

    #[test]
    fn secrets_are_compared_in_constant_time_and_a_lookup_checks_every_grant() {
        use crate::private::ct_eq;
        assert!(ct_eq(b"", b""));
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(!ct_eq(b"abc", b"abcd"));
    }

    #[test]
    fn without_system_randomness_no_token_is_issued_and_none_is_accepted_empty() {
        crate::private::FAIL_RANDOM.with(|f| f.set(true));
        let rt = crate::runtime::Runtime::new();
        let e = rt
            .call(
                "token.issue",
                json!({"label": "x", "kind": "agent", "subject": "x", "scopes": ["read"], "ttl_secs": 60}),
            )
            .unwrap_err();
        assert_eq!(e.code, "internal", "{}", e.message);
        assert!(crate::agents::random_token().is_err());
        // A record that has no token matches nothing, not even an empty presentation.
        assert!(!crate::agents::token_matches("", ""));
        let started = rt.call(
            "agent.start",
            json!({"name": "norand", "argv": ["/bin/sh", "-c", "sleep 5"]}),
        );
        crate::private::FAIL_RANDOM.with(|f| f.set(false));
        let e = started.unwrap_err();
        assert_eq!(e.code, "internal", "{}", e.message);
        assert!(e.message.contains("randomness"), "{}", e.message);
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }
}

#[cfg(test)]
mod expiry_tests {
    use std::time::{Duration, SystemTime};

    const DAY: u64 = 86_400;

    /// A file whose modification time is `age_days` before `now`.
    fn aged(dir: &std::path::Path, name: &str, now: SystemTime, age_days: u64) {
        let f = std::fs::File::create(dir.join(name)).unwrap();
        f.set_modified(now - Duration::from_secs(age_days * DAY))
            .unwrap();
    }

    fn names(dir: &std::path::Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn expired_copies_go_young_ones_and_the_live_files_stay() {
        let d = crate::test_support::unique_dir("expiry");
        let now = SystemTime::now();
        for (n, age) in [
            ("layout.json", 400),
            ("layout.json.v0.bak", 91),
            ("layout.json.prev", 91),
            ("more.json.pre-split", 91),
            ("keybindings.json.v2.bak", 89),
            ("more.json.pre-split.keep", 400),
            ("notes.txt.prev", 400),
            ("settings.json.v1.bak", 10),
        ] {
            aged(&d, n, now, age);
        }
        // Set aside 100 days ago, content older still; and one set aside just now.
        let old = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 100 * DAY;
        aged(&d, &format!("layout.json.corrupt-{old}-0"), now, 400);
        let new = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        aged(&d, &format!("layout.json.corrupt-{new}-0"), now, 400);
        let removed = super::sweep_expired_copies(&d, 90, now);
        assert_eq!(removed, 4, "{:?}", names(&d));
        let left = names(&d);
        assert!(
            left.contains(&"layout.json".to_owned()),
            "live store: {left:?}"
        );
        assert!(
            left.contains(&"keybindings.json.v2.bak".to_owned()),
            "{left:?}"
        );
        assert!(
            left.contains(&"settings.json.v1.bak".to_owned()),
            "{left:?}"
        );
        assert!(
            left.contains(&"notes.txt.prev".to_owned()),
            "not a store: {left:?}"
        );
        assert!(
            left.contains(&"more.json.pre-split.keep".to_owned()),
            "{left:?}"
        );
        assert!(
            left.contains(&format!("layout.json.corrupt-{new}-0")),
            "{left:?}"
        );
        assert!(
            !left.contains(&format!("layout.json.corrupt-{old}-0")),
            "{left:?}"
        );
        assert!(
            !left.contains(&"more.json.pre-split".to_owned()),
            "{left:?}"
        );
    }

    #[test]
    fn a_younger_pre_split_copy_is_kept_and_zero_days_keeps_everything() {
        let d = crate::test_support::unique_dir("expiry");
        let now = SystemTime::now();
        aged(&d, "more.json.pre-split", now, 30);
        aged(&d, "layout.json.v0.bak", now, 3000);
        assert_eq!(super::sweep_expired_copies(&d, 90, now), 1);
        assert!(d.join("more.json.pre-split").exists());
        aged(&d, "layout.json.v0.bak", now, 3000);
        assert_eq!(super::sweep_expired_copies(&d, 0, now), 0);
        assert!(d.join("layout.json.v0.bak").exists());
    }

    #[test]
    fn subdirectories_are_swept_and_a_symlink_is_never_followed() {
        let d = crate::test_support::unique_dir("expiry");
        let now = SystemTime::now();
        std::fs::create_dir(d.join("ext")).unwrap();
        aged(&d.join("ext"), "tokens.json.prev", now, 200);
        let outside = crate::test_support::unique_dir("expiry-outside");
        aged(&outside, "x.json.prev", now, 200);
        std::os::unix::fs::symlink(&outside, d.join("link")).unwrap();
        std::os::unix::fs::symlink(outside.join("x.json.prev"), d.join("y.json.prev")).unwrap();
        assert_eq!(super::sweep_expired_copies(&d, 90, now), 1);
        assert!(outside.join("x.json.prev").exists());
        assert!(d.join("y.json.prev").symlink_metadata().is_ok());
    }

    #[test]
    fn the_runtime_sweeps_at_start_by_state_backup_days_and_zero_keeps_all() {
        let d = crate::test_support::unique_dir("expiry-runtime");
        let now = SystemTime::now();
        aged(&d, "layout.json.v0.bak", now, 100);
        aged(&d, "layout.json.prev", now, 20);
        aged(&d, "more.json.pre-split", now, 100);
        let rt = crate::runtime::Runtime::try_with_state(Some(d.join("layout.json"))).unwrap();
        let left = names(&d);
        assert!(!left.contains(&"layout.json.v0.bak".to_owned()), "{left:?}");
        assert!(
            !left.contains(&"more.json.pre-split".to_owned()),
            "{left:?}"
        );
        assert!(left.contains(&"layout.json.prev".to_owned()), "{left:?}");
        // 1 day: the 20 day old copy goes. 0: nothing ever goes.
        aged(&d, "layout.json.v1.bak", now, 3000);
        rt.call(
            "settings.set",
            serde_json::json!({"key": "state.backup_days", "value": 0}),
        )
        .unwrap();
        assert_eq!(rt.sweep_expired_copies(), 0);
        assert!(d.join("layout.json.v1.bak").exists());
        rt.call(
            "settings.set",
            serde_json::json!({"key": "state.backup_days", "value": 1}),
        )
        .unwrap();
        assert_eq!(rt.sweep_expired_copies(), 2, "{:?}", names(&d));
        let _ = rt.shutdown(Duration::from_secs(1));
    }
}
