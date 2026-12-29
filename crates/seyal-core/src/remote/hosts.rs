//! M08 core side: saved hosts, independent ssh connections with private connection reuse,
//! port discovery and forwards, an ssh bridge to a remote seyald, version negotiation,
//! verified file copy and scoped tokens. Everything is a typed action (ADR-0002).
//!
//! All ssh runs are non-interactive (BatchMode). Live ssh behaviour is verified only where a
//! server is reachable; the argv, state and failure logic is tested with a fake `ssh`
//! (`SEYAL_SSH`) and the copy logic against a local shell.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{proto::ErrorBody, remote::Output, runtime::err};

pub use super::specs::{SPECS, handles};

use super::ssh;
use super::{
    forward::Forwards,
    profile::Profile,
    ssh::{Fail, R},
};
use crate::security::token;

/// The version of the hosts store this build writes (`hosts.meta.json`).
const STORE_VERSION: u64 = 2;
const META_FILE: &str = "hosts.meta.json";

pub(crate) enum Conn {
    Down,
    Up(Instant),
    Failed {
        fail: Fail,
        message: String,
        attempts: u32,
    },
}

#[derive(Default)]
pub(crate) struct Hosts {
    pub(crate) profiles: Vec<Profile>,
    pub(crate) next: u64,
    pub(crate) conns: std::collections::HashMap<String, Conn>,
    pub(crate) connects: super::cancel::Connects,
}

pub struct State {
    pub(crate) dir: Option<PathBuf>,
    /// Short private directory for control and forwarded sockets (unix socket paths are short).
    pub(crate) ctl: PathBuf,
    /// The directory in use once made (`ctl`, or the fallback when `ctl`'s parent is not ours).
    pub(crate) ctl_live: std::sync::OnceLock<PathBuf>,
    ctl_init: Mutex<()>,
    pub(crate) hosts: Mutex<Hosts>,
    /// The hosts a person typed into `ssh` (`typed-hosts.json`).
    pub(crate) typed: Mutex<super::typed_hosts::TypedHosts>,
    /// The contexts `kube.open_pane` opened (`kube-recent.json`).
    pub(crate) kube_recent: Mutex<super::list_file::Raw>,
    /// How saved-host panes ended (see `ended`).
    pub(crate) ended: Mutex<super::ended::Ends>,
    pub(crate) fwd: Mutex<Forwards>,
    /// State-changing remote requests by idempotency key (see `host_calls::run_op`).
    /// Running transfers by id: the host they belong to and the flag `host.copy_cancel` sets.
    pub(crate) transfers: Mutex<
        std::collections::HashMap<String, (String, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    >,
    pub(crate) ops: Mutex<std::collections::HashMap<(String, String, String), Op>>,
    /// Where this machine's grants called others, and whether a thread is telling those of an end
    /// (see `grants`).
    pub(crate) reached: Mutex<super::grants::There>,
    pub(crate) telling: std::sync::atomic::AtomicBool,
    /// Why saved hosts are not written (the file could not be read, or belongs to a successor);
    /// `None` normally. Changed only under the `hosts` lock, which every save holds.
    pub(crate) hosts_frozen: Mutex<Option<String>>,
    /// Loaded while the files were a successor's: the hosts are read again at the thaw.
    hosts_unread: std::sync::atomic::AtomicBool,
    /// A change to the hosts was dropped because the file is frozen, and whether that was
    /// reported (see `Runtime::report_dropped_changes`).
    pub(crate) hosts_drop: [std::sync::atomic::AtomicBool; 2],
    /// The last save of `hosts.json` failed (error kind only); `core.health` shows it.
    pub(crate) hosts_write_error: Mutex<Option<String>>,
    /// How many times `hosts.json` was written (or tried): lets a caller see that a request
    /// changed the hosts, and report whether that change reached the disk (FLT-01).
    pub(crate) hosts_saves: std::sync::atomic::AtomicU64,
}

/// What is known about one state-changing remote request, keyed by (caller, host, key).
#[derive(Clone)]
pub(crate) struct Op {
    pub(crate) state: &'static str, // started | completed | uncertain
    pub(crate) at_ms: u64,
    /// Digest of the command, so a key cannot be reused for another one.
    pub(crate) digest: String,
}

/// `hosts.json` of `dir`, checked, and why it may not be written if it may not. With
/// `handed_off` the file is a successor's: it is only read.
fn read_hosts(dir: Option<&Path>, handed_off: bool) -> (Vec<Profile>, Option<String>) {
    let mut hosts_frozen = None;
    // Check the version first. A newer store can still be readable, but it must stay in place.
    if let Some(d) = dir
        && let Ok(b) =
            crate::private::read_bounded(&d.join(META_FILE), crate::private::MAX_STATE_BYTES)
        && serde_json::from_slice::<Value>(&b)
            .ok()
            .and_then(|m| m["version"].as_u64())
            .is_some_and(|v| v > STORE_VERSION)
    {
        hosts_frozen = Some("hosts.json was written by a newer version; left untouched".into());
    }

    // Only a missing file means "no hosts". A file that is there but cannot be read (permission,
    // I/O error, too large) freezes saving so the next save cannot replace it; one that is
    // not valid profiles is set aside whole.
    let profiles: Vec<Profile> = dir
        .and_then(|d| {
            let f = d.join("hosts.json");
            let b = match crate::private::read_bounded(&f, crate::private::MAX_STATE_BYTES) {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
                Err(e) => {
                    hosts_frozen.get_or_insert_with(|| {
                        format!("hosts.json is unreadable ({:?}); left untouched", e.kind())
                    });
                    return None;
                }
            };
            match serde_json::from_slice(&b) {
                Ok(p) => Some(p),
                Err(_) => {
                    // A successor's file (`handed_off`) is left where it is.
                    if !handed_off
                        && hosts_frozen.is_none()
                        && crate::private::set_aside(&f, "corrupt").is_err()
                    {
                        hosts_frozen =
                            Some("hosts.json is unreadable and could not be set aside".into());
                    }
                    None
                }
            }
        })
        .unwrap_or_default();
    let profiles: Vec<Profile> = profiles
        .into_iter()
        .filter(|p| p.validate().is_ok())
        .collect();
    (profiles, hosts_frozen)
}

/// Gives each profile without one a unique id; true if one was given.
fn assign_uids(profiles: &mut [Profile]) -> bool {
    let mut assigned = false;
    for p in profiles.iter_mut().filter(|p| p.uid.is_empty()) {
        if let Ok(uid) = token::random_hex(8) {
            p.uid = uid;
            assigned = true;
        }
    }
    assigned
}

/// The highest `h<n>` in use.
fn last_id(profiles: &[Profile]) -> u64 {
    profiles
        .iter()
        .filter_map(|p| p.id.strip_prefix('h')?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
}

impl State {
    /// Clears poison on this module's locks; names the ones that had it.
    pub(crate) fn repair(&self) -> Vec<&'static str> {
        let mut out = vec![];
        // `hosts` stays poisoned (and so frozen: see `save_hosts`) until a restart.
        crate::unpoison!(out, "forwards" => self.fwd);
        out
    }

    /// Loads the pack's files. With `handed_off` (the reason) they are a successor's already:
    /// they are read, never written, until [`State::thaw`].
    pub fn new(dir: Option<PathBuf>, handed_off: Option<&str>) -> State {
        let (mut profiles, mut hosts_frozen) = read_hosts(dir.as_deref(), handed_off.is_some());
        if let Some(why) = handed_off {
            hosts_frozen.get_or_insert_with(|| why.into());
        }
        // Profiles from before unique ids get one now; it is saved below so it stays stable.
        let assigned = assign_uids(&mut profiles);
        let next = last_id(&profiles);
        let uid = current_uid();
        let ctl = ctl_base(uid).join(format!(
            "{}-{}",
            std::process::id(),
            token::random_hex(3).unwrap_or_else(|_| "x".into())
        ));
        let st = State {
            ctl,
            ctl_live: Default::default(),
            ctl_init: Mutex::new(()),
            hosts: Mutex::new(Hosts {
                conns: Default::default(),
                connects: Default::default(),
                profiles,
                next,
            }),
            ended: Default::default(),
            typed: Mutex::new(super::typed_hosts::TypedHosts::load(
                dir.as_deref(),
                handed_off,
            )),
            kube_recent: Mutex::new(super::list_file::kube_recent(dir.as_deref(), handed_off)),
            fwd: Mutex::new(Forwards::default()),
            transfers: Mutex::new(Default::default()),
            ops: Mutex::new(Default::default()),
            reached: Mutex::new(super::grants::There::load(
                dir.as_ref().map(|d| d.join(super::grants::FILE)),
            )),
            telling: Default::default(),
            hosts_frozen: Mutex::new(hosts_frozen),
            hosts_unread: handed_off.is_some().into(),
            hosts_drop: Default::default(),
            hosts_write_error: Mutex::new(None),
            hosts_saves: Default::default(),
            dir,
        };
        if let Some(why) = handed_off {
            crate::sync::LockExt::locked(&st.reached).freeze(why);
        }
        if assigned {
            st.save_hosts(&st.hosts.lock().unwrap_or_else(|e| e.into_inner()));
        }
        st
    }

    /// The saved hosts, to change them on request: refused once the file belongs to a successor,
    /// like a settings change. A save under the same lock cannot be overtaken by a handoff.
    pub(crate) fn edit_hosts(&self) -> Result<MutexGuard<'_, Hosts>, crate::proto::ErrorBody> {
        let h = crate::sync::LockExt::locked(&self.hosts);
        crate::runtime::refuse_if_handed_off(&crate::sync::LockExt::locked(&self.hosts_frozen))?;
        Ok(h)
    }

    /// Stops both files from being written, for `reason` (a state-directory handoff). A write in
    /// progress finishes first: each file is written under the lock taken here.
    pub(crate) fn freeze(&self, reason: &str) {
        {
            let _writes = crate::sync::LockExt::locked(&self.hosts);
            crate::sync::LockExt::locked(&self.hosts_frozen).get_or_insert_with(|| reason.into());
        }
        crate::sync::LockExt::locked(&self.typed).freeze(reason);
        crate::sync::LockExt::locked(&self.kube_recent)
            .0
            .freeze(reason);
        crate::sync::LockExt::locked(&self.reached).freeze(reason);
    }

    /// Lifts [`State::freeze`] where the reason is still `reason`, and writes the hosts if a
    /// change was dropped meanwhile (the grants' rows are written by `retry_save_there`).
    pub(crate) fn thaw(&self, reason: &str) {
        use std::sync::atomic::Ordering::SeqCst;
        {
            let mut h = crate::sync::LockExt::locked(&self.hosts);
            let mut why = crate::sync::LockExt::locked(&self.hosts_frozen);
            if why.as_deref() == Some(reason) {
                *why = None;
                // Never written over unread: what is there now is loaded first (and a file that
                // is not profiles is set aside, or freezes again).
                let unread = self.hosts_unread.swap(false, SeqCst);
                if unread {
                    let (mut profiles, frozen) = read_hosts(self.dir.as_deref(), false);
                    let assigned = assign_uids(&mut profiles);
                    h.next = h.next.max(last_id(&profiles));
                    h.profiles = profiles;
                    *why = frozen;
                    self.hosts_drop[0].fetch_or(assigned, SeqCst);
                }
                drop(why);
                self.hosts_drop[1].store(false, SeqCst);
                if self.hosts_drop[0].swap(false, SeqCst) {
                    self.save_hosts(&h);
                }
            }
        }
        crate::sync::LockExt::locked(&self.typed).thaw(reason);
        {
            let mut recent = crate::sync::LockExt::locked(&self.kube_recent);
            if let Some(items) = recent.0.thaw(reason) {
                recent.1 = items;
            }
        }
        crate::sync::LockExt::locked(&self.reached).thaw(reason);
    }

    pub(crate) fn save_hosts(&self, h: &Hosts) {
        let Some(d) = &self.dir else { return };
        if crate::sync::LockExt::locked(&self.hosts_frozen).is_some() || self.hosts.is_poisoned() {
            self.hosts_drop[0].store(true, std::sync::atomic::Ordering::SeqCst);
            return;
        }
        self.hosts_saves
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Ok(b) = serde_json::to_vec_pretty(&h.profiles) {
            // Durable (synced before the rename), like the other stores. The version marker goes
            // first: a build that cannot read it still finds `hosts.json` as it always was.
            self.write_meta(d);
            let r = crate::private::write_durable(&d.join("hosts.json"), &b);
            *crate::sync::LockExt::locked(&self.hosts_write_error) =
                r.err().map(|e| format!("{:?}", e.kind()));
        }
    }

    /// The error kind of the last failed save, while memory holds hosts the disk does not.
    pub(crate) fn unsaved(&self) -> Option<String> {
        crate::sync::LockExt::locked(&self.hosts_write_error).clone()
    }

    /// Writes again what a failed save left only in memory (the 5 s retry). A frozen or
    /// poisoned store never writes.
    pub(crate) fn retry_save(&self) {
        if self.unsaved().is_some() {
            let h = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
            self.save_hosts(&h);
        }
    }

    /// Writes `hosts.meta.json` once: the store version and which profile fields a sync may carry
    /// (`profile::SYNCABLE_FIELDS`) and which stay on this machine. Deleting it undoes nothing
    /// else: `hosts.json` keeps the full profiles in the format older builds read.
    fn write_meta(&self, d: &Path) {
        let f = d.join(META_FILE);
        if f.exists() {
            return;
        }
        let meta = serde_json::json!({
            "version": STORE_VERSION,
            "syncable": super::profile::SYNCABLE_FIELDS,
            "machine_local": super::profile::MACHINE_LOCAL_FIELDS,
        });
        if let Ok(b) = serde_json::to_vec_pretty(&meta) {
            let _ = crate::private::write_durable(&f, &b);
        }
    }

    /// Creates the private control directory (0700, ours) on first use. The shared parent
    /// (`/tmp/sc<uid>`, `/tmp/scd<uid>` in a development build, or the per-user runtime directory) is made non-recursively and checked
    /// with `symlink_metadata` (a directory of ours, mode 0700, not a link). A parent that fails
    /// the check is not used: a fresh randomly named private directory takes its place, so
    /// another user cannot block or pre-create the path. Errors name the directory.
    pub(crate) fn ctl_dir(&self) -> R<&Path> {
        if let Some(d) = self.ctl_live.get() {
            return Ok(d);
        }
        let _init = crate::sync::LockExt::locked(&self.ctl_init);
        if let Some(d) = self.ctl_live.get() {
            return Ok(d);
        }
        let made = self
            .make_ctl()
            .map_err(|e| e.to_string())
            .or_else(|first| {
                // Fallback: our own unpredictable directory (mkdir fails if the name exists).
                let alt = PathBuf::from(format!(
                    "/tmp/sc{}-{}",
                    current_uid(),
                    token::random_hex(6).map_err(|e| e.to_string())?
                ));
                make_private_dir(&alt)
                    .map(|_| alt)
                    .map_err(|e| format!("{first}; fallback {e}"))
            })?;
        reap_stale_masters(made.parent().unwrap_or(&made), &made);
        Ok(self.ctl_live.get_or_init(|| made))
    }

    fn make_ctl(&self) -> std::io::Result<PathBuf> {
        let parent = self
            .ctl
            .parent()
            .ok_or_else(|| std::io::Error::other("bad control dir"))?;
        make_private_dir(parent)?;
        make_private_dir(&self.ctl)?;
        Ok(self.ctl.clone())
    }

    pub(crate) fn ctl_path(&self, p: &Profile) -> R<Option<PathBuf>> {
        if !p.managed_control {
            return Ok(None);
        }
        Ok(Some(self.ctl_dir()?.join(format!("{}.sock", p.id))))
    }
}

/// The shared parent of the control directories: the per-user runtime directory when there is
/// one and it is short enough for a unix socket path, else `/tmp/sc<uid>` (`/tmp/scd<uid>` in a development build).
fn ctl_base(uid: u32) -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| PathBuf::from(d).join(format!("{}-ssh", seyal_client::channel::DIR)))
        .filter(|d| d.is_absolute() && d.as_os_str().len() <= 48)
        .unwrap_or_else(|| {
            let mark = if seyal_client::channel::RELEASE {
                ""
            } else {
                "d"
            };
            PathBuf::from(format!("/tmp/sc{mark}{uid}"))
        })
}

/// Makes `dir` (one level, mode 0700) if it is missing, then requires that it is a real
/// directory, ours and private (`symlink_metadata`: a link is refused, not followed).
fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io_note(dir, e)),
    }
    let m = std::fs::symlink_metadata(dir).map_err(|e| io_note(dir, e))?;
    if !m.file_type().is_dir() || m.uid() != current_uid() || m.permissions().mode() & 0o077 != 0 {
        return Err(std::io::Error::other(format!(
            "control directory {} is not a private directory owned by this user (mode 0700, not a link)",
            dir.display()
        )));
    }
    Ok(())
}

fn io_note(dir: &Path, e: std::io::Error) -> std::io::Error {
    std::io::Error::other(format!("control directory {}: {e}", dir.display()))
}

/// Ends masters a dead daemon left behind (they run detached, `ControlPersist`): every sibling
/// `<pid>-<id>` directory of `base` whose pid is gone and that holds control sockets gets
/// `ssh -O exit` on each socket, then is removed. The request needs no destination and no
/// process id, so a reused pid cannot make it end the wrong process. Only private directories
/// of ours are touched.
fn reap_stale_masters(base: &Path, own: &Path) {
    use std::os::unix::fs::MetadataExt;
    let Ok(rd) = std::fs::read_dir(base) else {
        return;
    };
    for e in rd.flatten() {
        let path = e.path();
        if path == own {
            continue;
        }
        let Some(pid) = e
            .file_name()
            .to_str()
            .and_then(|n| n.split('-').next()?.parse::<i32>().ok())
        else {
            continue;
        };
        let Ok(m) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !m.file_type().is_dir() || m.uid() != current_uid() || crate::platform::sys::exists(pid)
        {
            continue;
        }
        for f in std::fs::read_dir(&path).into_iter().flatten().flatten() {
            let sock = f.path();
            if sock.extension().is_some_and(|x| x == "sock") {
                // census: host.disconnect (a master an earlier run left behind)
                let mut c = crate::childenv::command(ssh::program());
                c.args(["-F", "/dev/null", "-o", "BatchMode=yes", "-o"])
                    .arg(format!("ControlPath={}", sock.display()))
                    .args(["-O", "exit", "--", "seyal-stale-master"]);
                let _ = crate::remote::run(c, None, Duration::from_secs(5));
            }
        }
        let _ = std::fs::remove_dir_all(&path);
    }
}

pub(crate) fn current_uid() -> u32 {
    crate::platform::sys::uid()
}

impl Drop for State {
    fn drop(&mut self) {
        let h = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        for p in &h.profiles {
            if matches!(h.conns.get(&p.id), Some(Conn::Up(_)))
                && let Ok(Some(c)) = self.ctl_path(p)
            {
                let _ = exit_master(p, &c);
            }
        }
        let _ = std::fs::remove_dir_all(self.ctl_live.get().unwrap_or(&self.ctl));
    }
}

pub(crate) fn exit_master(p: &Profile, ctl: &Path) -> R<Output> {
    // census: host.disconnect
    let mut c = crate::childenv::command(ssh::program());
    c.args(ssh::argv(p, Some(ctl), 5, &["-O", "exit"]));
    crate::remote::run(c, None, Duration::from_secs(8))
}

pub(crate) fn dur(p: &Value, default_ms: u64) -> Duration {
    Duration::from_millis(
        p["timeout_ms"]
            .as_u64()
            .unwrap_or(default_ms)
            .clamp(500, 600_000),
    )
}

pub(crate) fn port(p: &Value, k: &str) -> Result<u16, ErrorBody> {
    p[k].as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| err("invalid_params", format!("{k} must be 1..65535")))
}

pub(crate) fn fail_err(f: Fail, detail: &str) -> ErrorBody {
    err(
        f.code(),
        format!(
            "{} [retry_safe={}] ({})",
            f.hint(),
            f.retry_safe(),
            crate::redact::sanitize_text(detail.lines().next().unwrap_or(""), 300, false)
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn root(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("syh-{}-{name}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_newer_incompatible_host_store_is_preserved_in_place() {
        let dir = root("future-host-store");
        let hosts = dir.join("hosts.json");
        let marker = dir.join(META_FILE);
        let future_payload = br#"{"profiles":[]}"#;
        let future_marker = serde_json::json!({"version": STORE_VERSION + 1}).to_string();
        std::fs::write(&hosts, future_payload).unwrap();
        std::fs::write(&marker, &future_marker).unwrap();

        let state = State::new(Some(dir.clone()), None);
        let current = crate::sync::LockExt::locked(&state.hosts);
        assert!(current.profiles.is_empty());
        state.save_hosts(&current);
        assert_eq!(
            crate::sync::LockExt::locked(&state.hosts_frozen).as_deref(),
            Some("hosts.json was written by a newer version; left untouched")
        );
        assert_eq!(std::fs::read(&hosts).unwrap(), future_payload);
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), future_marker);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        drop(current);
        drop(state);
        crate::test_support::remove_own(&dir).unwrap();
    }

    #[test]
    fn a_corrupt_current_host_store_is_set_aside() {
        let dir = root("corrupt-host-store");
        let hosts = dir.join("hosts.json");
        let marker = dir.join(META_FILE);
        let current_marker = serde_json::json!({"version": STORE_VERSION}).to_string();
        let corrupt_payload = b"[{";
        std::fs::write(&hosts, corrupt_payload).unwrap();
        std::fs::write(&marker, &current_marker).unwrap();

        let (profiles, frozen) = read_hosts(Some(&dir), false);
        assert!(profiles.is_empty());
        assert!(frozen.is_none());
        assert!(!hosts.exists());
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), current_marker);
        let quarantine = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .as_encoded_bytes()
                    .starts_with(b"hosts.json.corrupt-")
            })
            .unwrap();
        assert_eq!(std::fs::read(quarantine).unwrap(), corrupt_payload);
        crate::test_support::remove_own(&dir).unwrap();
    }

    /// SEC-01 / LNX-04: a parent that is another mode or a link is not used, and nothing
    /// is created through it; the fallback is a fresh private directory.
    #[test]
    fn an_unsafe_shared_parent_is_replaced_by_a_private_directory_and_named_in_errors() {
        let r = root("parent");
        let loose = r.join("loose");
        std::fs::create_dir(&loose).unwrap();
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o777)).unwrap();
        let e = make_private_dir(&loose).unwrap_err().to_string();
        assert!(e.contains(&loose.display().to_string()), "{e}");
        let target = r.join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = r.join("link");
        symlink(&target, &link).unwrap();
        assert!(
            make_private_dir(&link).is_err(),
            "a symlink is never followed"
        );

        let mut st = State::new(None, None);
        st.ctl = loose.join("1-x");
        let d = st.ctl_dir().unwrap().to_path_buf();
        assert_ne!(d, st.ctl);
        assert!(!st.ctl.exists(), "nothing was made under the unsafe parent");
        let m = std::fs::symlink_metadata(&d).unwrap();
        assert!(m.is_dir() && m.permissions().mode() & 0o077 == 0, "{d:?}");
        drop(st);
        assert!(!d.exists(), "the fallback is removed with the state");
        let _ = crate::test_support::remove_own(&r);
    }

    /// EXT-04: masters a dead daemon left behind are asked to exit and their directory goes;
    /// a live process's directory is left alone.
    #[test]
    fn directories_of_dead_daemons_are_swept_and_live_ones_kept() {
        let base = root("sweep");
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).unwrap();
        let dead = base.join("999999999-abc");
        let live = base.join(format!("{}-abc", std::process::id()));
        for d in [&dead, &live] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("h1.sock"), b"").unwrap();
        }
        reap_stale_masters(&base, &base.join("own"));
        assert!(!dead.exists());
        assert!(live.exists());
        let _ = crate::test_support::remove_own(&base);
    }
}
