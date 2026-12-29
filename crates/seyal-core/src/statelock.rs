//! One writer per state directory (ARCH-F19-03). The runtime that owns a state directory holds an
//! exclusive `flock` on `state.lock` inside it for as long as it lives; a second runtime on the
//! same directory (a `--local` window beside the service, two services) is refused instead of
//! racing it for the same files. The lock belongs to the open file, so the operating system
//! releases it when the process ends, however it ends: a stale lock file never blocks anyone.
//! A separate durable marker binds the directory to its Seyal channel even between runs.

use std::{
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use crate::proto::ErrorBody;

const NAME: &str = "state.lock";
pub(crate) const CHANNEL_FILE: &str = ".seyal-channel";
const MANAGED_DIRS: [(&str, &str); 3] = [
    ("seyal", "seyal-next"),
    ("seyal-beta", "seyal-beta-next"),
    ("seyal-dev", "seyal-dev-next"),
];
/// How long a lock that looks taken is retried before the directory is declared in use.
const RETRY: std::time::Duration = std::time::Duration::from_secs(1);

/// The held lock. Dropping it (or the process ending) releases the directory.
#[derive(Debug)]
pub struct StateLock {
    _file: fs::File,
}

/// What `acquire` came to.
#[derive(Debug)]
pub enum Claim {
    /// The directory is ours.
    Held(StateLock),
    /// The lock could not be taken for a reason other than another owner (no file could be
    /// created, or the filesystem has no locks): the runtime starts as before, unprotected, and
    /// says so (stderr and `core.health.state_lock`).
    Unavailable(String),
    /// Another process took the directory while this runtime had let go of it for a live handoff
    /// that did not happen: its files are the other process's, and this runtime writes none of them.
    Lost,
}

/// Environment variable that lets a runtime start without the lock when `state.lock` is not a
/// regular file (a link or a directory put there). Off by default: such a start would let a
/// second writer run beside this one and lose acknowledged writes.
pub const OVERRIDE_ENV: &str = "SEYAL_STATE_LOCK_OPTIONAL";

/// Takes the lock for `dir`; `Err` when another live process holds it, or when `state.lock` is
/// something other than a regular file (unless `SEYAL_STATE_LOCK_OPTIONAL` is set).
pub fn acquire(dir: &Path) -> Result<Claim, ErrorBody> {
    acquire_with(
        dir,
        std::env::var_os(OVERRIDE_ENV).is_some_and(|v| v == "1"),
    )
}

/// [`acquire`] with the override given (FLT-04).
pub fn acquire_with(dir: &Path, allow_unprotected: bool) -> Result<Claim, ErrorBody> {
    acquire_for_channel(dir, allow_unprotected, seyal_client::channel::DIR)
}

fn channel_error(path: &Path, why: &str) -> ErrorBody {
    ErrorBody::new(
        "state_channel_mismatch",
        format!(
            "cannot use state in {}: {why}; choose a separate state directory for this Seyal channel",
            path.display()
        ),
    )
}

fn check_channel(path: &Path, channel: &str) -> Result<bool, ErrorBody> {
    match crate::private::read_owned_regular(path, 64) {
        Ok(owner) if owner == channel.as_bytes() => Ok(true),
        Ok(_) => Err(channel_error(path, "the state belongs to another channel")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(channel_error(path, "the channel marker cannot be read")),
    }
}

pub(crate) fn managed_state_roots() -> impl Iterator<Item = (&'static str, PathBuf)> {
    [
        Some(crate::runtime::Runtime::default_state_parent()),
        crate::runtime::Runtime::home_state_parent(),
    ]
    .into_iter()
    .flatten()
    .flat_map(|parent| {
        MANAGED_DIRS
            .into_iter()
            .map(move |(owner, name)| (owner, parent.join(name)))
    })
}

/// Resolve an existing alias and retain any final components that have yet to be created.
fn resolve(path: &Path) -> std::io::Result<PathBuf> {
    let path = std::path::absolute(if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    })?;
    let mut ancestor = path.as_path();
    let mut missing = Vec::new();
    loop {
        match fs::canonicalize(ancestor) {
            Ok(mut resolved) => {
                resolved.extend(missing.into_iter().rev());
                return Ok(resolved);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // A broken symlink or '..' below a missing parent cannot be resolved safely.
                if fs::symlink_metadata(ancestor).is_ok() {
                    return Err(e);
                }
                missing.push(ancestor.file_name().ok_or_else(|| {
                    std::io::Error::other("state path has an unresolved parent")
                })?);
                ancestor = ancestor.parent().ok_or(e)?;
            }
            Err(e) => return Err(e),
        }
    }
}

fn within_managed(dir: &Path, root: &Path) -> bool {
    if resolve(root).is_ok_and(|resolved| dir.starts_with(resolved)) {
        return true;
    }
    // macOS can expose the same inode through both a firmlink and its backing volume path.
    fs::metadata(root).is_ok_and(|root| {
        dir.ancestors().any(|ancestor| {
            fs::metadata(ancestor).is_ok_and(|m| m.dev() == root.dev() && m.ino() == root.ino())
        })
    })
}

fn check_location(dir: &Path, channel: &str) -> Result<bool, ErrorBody> {
    let resolved =
        resolve(dir).map_err(|_| channel_error(dir, "the state directory cannot be resolved"))?;
    let mut managed = false;
    for (owner, root) in managed_state_roots() {
        if within_managed(&resolved, &root) {
            if owner != channel {
                return Err(channel_error(dir, "this is another channel's managed state directory"));
            }
            managed = true;
        }
    }
    // Check both sides of an alias: entering a marked profile through a symlink, or
    // reaching a named session through a symlink inside that profile, retains its owner.
    let spelled = (dir != resolved)
        .then_some(dir)
        .into_iter()
        .flat_map(|path| path.ancestors().skip(1));
    for ancestor in resolved.ancestors().skip(1).chain(spelled) {
        check_channel(&ancestor.join(CHANNEL_FILE), channel)?;
    }
    Ok(managed)
}

fn check_profile(dir: &Path, channel: &str) -> Result<(), ErrorBody> {
    let managed = check_location(dir, channel)?;
    if check_channel(&dir.join(CHANNEL_FILE), channel)? || managed {
        return Ok(());
    }
    Err(channel_error(dir, "this custom profile has no channel marker"))
}

pub(crate) fn check_profile_channel(dir: &Path) -> Result<(), ErrorBody> {
    check_profile(dir, seyal_client::channel::DIR)
}

pub(crate) fn claim_profile_channel(dir: &Path) -> Result<(), ErrorBody> {
    let channel = seyal_client::channel::DIR;
    check_location(dir, channel)?;
    let marker = dir.join(CHANNEL_FILE);
    if check_channel(&marker, channel)? {
        // A named service may share its root with a running default instance of this channel.
        return Ok(());
    }
    match acquire(dir) {
        Ok(Claim::Held(_)) => Ok(()),
        Ok(_) => Err(channel_error(dir, "cannot claim the profile channel without its state lock")),
        Err(error) => {
            // A same-channel default runtime may have claimed the profile while we waited.
            if check_channel(&marker, channel)? {
                Ok(())
            } else {
                Err(error)
            }
        }
    }
}

fn allow_unavailable_state(
    dir: &Path,
    marker: &Path,
    channel: &str,
    managed: bool,
) -> Result<(), ErrorBody> {
    if check_channel(marker, channel)? || (channel == "seyal" && managed) {
        return Ok(());
    }
    Err(channel_error(dir, "cannot verify an unmarked state's channel without its state lock"))
}

fn acquire_for_channel(
    dir: &Path,
    allow_unprotected: bool,
    channel: &str,
) -> Result<Claim, ErrorBody> {
    // Resolve legacy aliases before creating any directories, including named session children
    // that do not exist yet. Then check any durable marker even for read-only or optional locks.
    let mut managed = check_location(dir, channel)?;
    let channel_path = dir.join(CHANNEL_FILE);
    check_channel(&channel_path, channel)?;
    if !dir.is_dir() {
        let _ = crate::private::create_dir(dir);
        // Resolve the actual directory after creation, including on case-insensitive volumes.
        managed = check_location(dir, channel)?;
    }
    let path = dir.join(NAME);
    let mut file = match fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) => {
            // Something that is not a regular file stands where the lock file belongs (a link
            // is refused by O_NOFOLLOW): nothing can stop a second writer, so refuse to start.
            // An unwritable directory or a read-only filesystem keeps the unprotected start.
            let planted = fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_file());
            if planted && !allow_unprotected {
                return Err(ErrorBody {
                    code: "busy".into(),
                    message: format!(
                        "cannot take the state lock: {} is not a regular file ({:?}); remove it, or set {OVERRIDE_ENV}=1 to start without the one-writer protection",
                        path.display(),
                        e.kind()
                    ),
                });
            }
            allow_unavailable_state(dir, &channel_path, channel, managed)?;
            let why = format!("unavailable: cannot open {NAME} ({:?})", e.kind());
            eprintln!("seyal: state directory is not protected against a second writer: {why}");
            return Ok(Claim::Unavailable(why));
        }
    };
    // A child forked by this process a moment ago can still hold a copy of the descriptor until it
    // execs (the copy shares the lock), so a refusal is confirmed for a second before it stands.
    let end = std::time::Instant::now() + RETRY;
    let locked = loop {
        match file.try_lock() {
            Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() < end => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            other => break other,
        }
    };
    match locked {
        Ok(()) => {
            // Recheck under the lock in case another channel initialized the directory while
            // we were waiting. Old unmarked directories are claimed by the first lock holder.
            if !check_channel(&channel_path, channel)? {
                crate::private::write_durable(&channel_path, channel.as_bytes())
                    .map_err(|_| channel_error(&channel_path, "cannot record the channel marker"))?;
            }
            // For the message a later refused process shows; the lock, not this text, is the truth.
            let _ = file.set_len(0);
            let _ = write!(file, "{}", std::process::id());
            Ok(Claim::Held(StateLock { _file: file }))
        }
        Err(fs::TryLockError::WouldBlock) => {
            let owner = fs::read_to_string(&path)
                .ok()
                .and_then(|t| t.trim().parse::<u32>().ok());
            Err(ErrorBody {
                code: "busy".into(),
                message: format!(
                    "the state directory {} is in use by another Seyal process{}; use that one or stop it (how to use a separate directory depends on the program: the caller says)",
                    dir.display(),
                    owner.map(|p| format!(" (pid {p})")).unwrap_or_default()
                ),
            })
        }
        // A filesystem without locks: run as before rather than refuse to start, and say so.
        Err(fs::TryLockError::Error(e)) => {
            allow_unavailable_state(dir, &channel_path, channel, managed)?;
            let why = format!(
                "unavailable: the filesystem refused the lock ({:?})",
                e.kind()
            );
            eprintln!("seyal: state directory is not protected against a second writer: {why}");
            Ok(Claim::Unavailable(why))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_holder_is_refused_until_the_first_lets_go() {
        let d = crate::test_support::unique_dir("f19-statelock");
        let Claim::Held(first) = acquire(&d).unwrap() else {
            panic!("lock not taken")
        };
        let e = acquire(&d).unwrap_err();
        assert_eq!(e.code, "busy");
        assert!(
            e.message.contains("in use by another Seyal process"),
            "{e:?}"
        );
        assert!(e.message.contains(&std::process::id().to_string()), "{e:?}");
        drop(first);
        assert!(
            matches!(acquire(&d).unwrap(), Claim::Held(_)),
            "released lock is free"
        );
    }

    #[test]
    fn root_check_reads_only_and_a_marked_root_needs_no_idle_runtime() {
        let dir = crate::test_support::unique_dir("profile-channel");
        assert_eq!(check_profile_channel(&dir).unwrap_err().code, "state_channel_mismatch");
        assert!(!dir.join(NAME).exists());
        claim_profile_channel(&dir).unwrap();
        let _held = acquire(&dir).unwrap();
        check_profile_channel(&dir).unwrap();
        claim_profile_channel(&dir).unwrap();
        let foreign = check_profile(&dir, "foreign").unwrap_err();
        assert_eq!(foreign.code, "state_channel_mismatch");
    }

    #[test]
    fn a_custom_profile_owner_applies_to_new_descendants_through_aliases() {
        let root = crate::test_support::unique_dir("profile-ancestor-channel");
        let profile = root.join("custom");
        let _held = acquire_for_channel(&profile, false, "seyal").unwrap();
        let alias = root.join("alias");
        std::os::unix::fs::symlink(&profile, &alias).unwrap();
        let child = alias.join("sessions").join("named");
        let refusal = acquire_for_channel(&child, false, "seyal-beta").unwrap_err();
        assert_eq!(refusal.code, "state_channel_mismatch");
        assert!(!alias.join("sessions").exists());
        assert!(matches!(
            acquire_for_channel(&child, false, "seyal").unwrap(),
            Claim::Held(_)
        ));
    }

    #[test]
    fn a_named_path_keeps_its_owner_when_a_child_links_out_of_the_profile() {
        let root = crate::test_support::unique_dir("profile-child-channel");
        let profile = root.join("custom");
        let _held = acquire_for_channel(&profile, false, "seyal").unwrap();
        let external = root.join("external");
        fs::create_dir(&external).unwrap();
        std::os::unix::fs::symlink(&external, profile.join("sessions")).unwrap();
        let child = profile.join("sessions").join("named");
        let refusal = acquire_for_channel(&child, false, "seyal-beta").unwrap_err();
        assert_eq!(refusal.code, "state_channel_mismatch");
        assert!(!external.join("named").exists());
        assert!(matches!(
            acquire_for_channel(&child, false, "seyal").unwrap(),
            Claim::Held(_)
        ));
    }

    #[test]
    fn a_claim_binds_legacy_state_to_its_channel_across_restarts() {
        let dir = crate::test_support::unique_dir("state-channel");
        assert!(matches!(
            acquire_for_channel(&dir, false, "seyal").unwrap(),
            Claim::Held(_)
        ));
        assert_eq!(
            fs::read(dir.join(CHANNEL_FILE)).unwrap(),
            b"seyal"
        );
        let refused = acquire_for_channel(&dir, true, "seyal-beta").unwrap_err();
        assert_eq!(refused.code, "state_channel_mismatch");
        assert!(matches!(
            acquire_for_channel(&dir, false, "seyal").unwrap(),
            Claim::Held(_)
        ));
    }

    #[test]
    fn a_managed_legacy_directory_keeps_its_owner_through_aliases() {
        let root = crate::test_support::unique_dir("managed-state-channel");
        let state = root.join("seyal-next").join("sessions").join("test");
        fs::create_dir_all(&state).unwrap();
        let alias = root.join("alias");
        std::os::unix::fs::symlink(&state, &alias).unwrap();
        let managed = root.join("seyal-next");
        let pending = resolve(&alias.join("missing")).unwrap();
        assert!(within_managed(&pending, &managed));
        assert!(!alias.join("missing").exists());

        // A user can move a default profile onto a different volume with a symlink. The
        // physical destination is still owned by that default, even without its own alias.
        let moved = crate::test_support::unique_dir("moved-state-channel");
        std::os::unix::fs::symlink(&moved, root.join("seyal-beta-next")).unwrap();
        assert!(within_managed(&moved, &root.join("seyal-beta-next")));
        assert!(!within_managed(&root, &root.join("seyal-beta-next")));
    }

    #[test]
    fn an_untrusted_channel_marker_is_refused_even_without_a_lock() {
        let dir = crate::test_support::unique_dir("state-channel-marker");
        let target = dir.join("other");
        fs::write(&target, "seyal").unwrap();
        std::os::unix::fs::symlink(&target, dir.join(CHANNEL_FILE)).unwrap();
        let refused = acquire_for_channel(&dir, true, "seyal").unwrap_err();
        assert_eq!(refused.code, "state_channel_mismatch");
        assert!(!dir.join(NAME).exists());
    }

    /// A leftover file from a process that is gone does not block (the lock is on the open file).
    #[test]
    fn a_stale_lock_file_does_not_block() {
        let d = crate::test_support::unique_dir("f19-statelock-stale");
        std::fs::write(d.join(NAME), "999999").unwrap();
        assert!(matches!(acquire(&d).unwrap(), Claim::Held(_)));
    }

    /// FLT-04: a link where the lock file belongs is refused, naming the path, unless overridden.
    #[test]
    fn a_planted_lock_file_refuses_the_start_unless_overridden() {
        let d = crate::test_support::unique_dir("flt04-statelock");
        let other = d.join("elsewhere");
        std::fs::write(&other, "x").unwrap();
        std::os::unix::fs::symlink(&other, d.join(NAME)).unwrap();
        let e = acquire_with(&d, false).unwrap_err();
        assert!(
            e.message.contains(NAME) && e.message.contains(OVERRIDE_ENV),
            "{e:?}"
        );
        let unmarked = acquire_with(&d, true).unwrap_err();
        assert_eq!(unmarked.code, "state_channel_mismatch");
        crate::private::write(&d.join(CHANNEL_FILE), seyal_client::channel::DIR.as_bytes()).unwrap();
        assert!(matches!(acquire_with(&d, true).unwrap(), Claim::Unavailable(_)));
    }

    #[test]
    fn an_unwritable_directory_runs_without_a_lock() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::test_support::unique_dir("f19-statelock-ro");
        crate::private::write(&d.join(CHANNEL_FILE), seyal_client::channel::DIR.as_bytes()).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
        let r = acquire(&d);
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(r.unwrap(), Claim::Unavailable(_)));
    }

    /// SEC-001: a state directory the lock creates is private.
    #[test]
    fn a_directory_created_for_the_lock_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::test_support::unique_dir("f19-statelock-mode").join("fresh");
        assert!(matches!(acquire(&d).unwrap(), Claim::Held(_)));
        assert_eq!(
            std::fs::metadata(&d).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(d.join(NAME))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}
