//! M08 core side: saved hosts, independent ssh connections with private connection reuse,
//! port discovery and forwards, an ssh bridge to a remote seyald, version negotiation,
//! verified file copy and scoped tokens. Everything is a typed action (ADR-0002).
//!
//! All ssh runs are non-interactive (BatchMode). Live ssh behaviour is verified only where a
//! server is reachable; the argv, state and failure logic is tested with a fake `ssh`
//! (`SEYAL_SSH`) and the copy logic against a local shell.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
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
use crate::security::token::{self, Tokens};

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
}

pub struct State {
    pub(crate) dir: Option<PathBuf>,
    /// Short private directory for control and forwarded sockets (unix socket paths are short).
    pub(crate) ctl: PathBuf,
    pub(crate) hosts: Mutex<Hosts>,
    pub(crate) fwd: Mutex<Forwards>,
    pub(crate) tokens: crate::lockrank::Ranked<Tokens>,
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
    /// Why saved hosts are not written (the file could not be read); `None` normally.
    pub(crate) hosts_frozen: Option<String>,
    /// A change to the hosts was dropped because the file is frozen, and whether that was
    /// reported (see `Runtime::report_dropped_changes`).
    pub(crate) hosts_drop: [std::sync::atomic::AtomicBool; 2],
    /// The last save of `hosts.json` failed (error kind only); `core.health` shows it.
    pub(crate) hosts_write_error: Mutex<Option<String>>,
}

/// What is known about one state-changing remote request, keyed by (caller, host, key).
#[derive(Clone)]
pub(crate) struct Op {
    pub(crate) state: &'static str, // started | completed | uncertain
    pub(crate) at_ms: u64,
    /// Digest of the command, so a key cannot be reused for another one.
    pub(crate) digest: String,
}

impl State {
    /// Clears poison on this module's locks; names the ones that had it.
    pub(crate) fn repair(&self) -> Vec<&'static str> {
        let mut out = vec![];
        // `hosts` stays poisoned (and so frozen: see `save_hosts`) until a restart.
        crate::unpoison!(out, "forwards" => self.fwd);
        out
    }

    pub fn new(dir: Option<PathBuf>) -> State {
        // Only a missing file means "no hosts". A file that is there but cannot be read (permission,
        // I/O error, too large) freezes saving so the next save cannot replace it; one that is
        // not valid profiles is set aside whole.
        let mut hosts_frozen = None;
        let profiles: Vec<Profile> = dir
            .as_ref()
            .and_then(|d| {
                let f = d.join("hosts.json");
                let b = match crate::private::read_bounded(&f, crate::private::MAX_STATE_BYTES) {
                    Ok(b) => b,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
                    Err(e) => {
                        hosts_frozen = Some(format!(
                            "hosts.json is unreadable ({:?}); left untouched",
                            e.kind()
                        ));
                        return None;
                    }
                };
                match serde_json::from_slice(&b) {
                    Ok(p) => Some(p),
                    Err(_) => {
                        if crate::private::set_aside(&f, "corrupt").is_err() {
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
        let next = profiles
            .iter()
            .filter_map(|p| p.id.strip_prefix('h')?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        let uid = current_uid();
        let ctl = PathBuf::from(format!(
            "/tmp/sc{uid}/{}-{}",
            std::process::id(),
            token::random_hex(3).unwrap_or_else(|_| "x".into())
        ));
        State {
            ctl,
            hosts: Mutex::new(Hosts {
                conns: Default::default(),
                profiles,
                next,
            }),
            fwd: Mutex::new(Forwards::default()),
            transfers: Mutex::new(Default::default()),
            ops: Mutex::new(Default::default()),
            reached: Mutex::new(super::grants::There::load(
                dir.as_ref().map(|d| d.join("grants-there.json")),
            )),
            telling: Default::default(),
            tokens: crate::lockrank::Ranked::new(
                crate::lockrank::rank::TOKENS,
                "grant store",
                Tokens::load(dir.as_ref().map(|d| d.join("tokens.json"))),
            ),
            hosts_frozen,
            hosts_drop: Default::default(),
            hosts_write_error: Mutex::new(None),
            dir,
        }
    }

    pub(crate) fn save_hosts(&self, h: &Hosts) {
        let Some(d) = &self.dir else { return };
        if self.hosts_frozen.is_some() || self.hosts.is_poisoned() {
            self.hosts_drop[0].store(true, std::sync::atomic::Ordering::SeqCst);
            return;
        }
        if let Ok(b) = serde_json::to_vec_pretty(&h.profiles) {
            let r = crate::private::write_durable(&d.join("hosts.json"), &b);
            *crate::sync::LockExt::locked(&self.hosts_write_error) =
                r.err().map(|e| format!("{:?}", e.kind()));
        }
    }

    /// Creates the private control directory (0700, ours) on first use.
    pub(crate) fn ctl_dir(&self) -> R<&Path> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        if !self.ctl.exists() {
            let parent = self.ctl.parent().ok_or("bad control dir")?;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)
                .map_err(|e| e.to_string())?;
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&self.ctl)
                .map_err(|e| e.to_string())?;
        }
        let m = std::fs::metadata(&self.ctl).map_err(|e| e.to_string())?;
        if m.uid() != current_uid() || m.permissions().mode() & 0o077 != 0 {
            return Err("control directory is not private to this user".into());
        }
        Ok(&self.ctl)
    }

    pub(crate) fn ctl_path(&self, p: &Profile) -> R<Option<PathBuf>> {
        if !p.managed_control {
            return Ok(None);
        }
        Ok(Some(self.ctl_dir()?.join(format!("{}.sock", p.id))))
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
        let _ = std::fs::remove_dir_all(&self.ctl);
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
            detail.lines().next().unwrap_or("")
        ),
    )
}
