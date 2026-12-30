//! Per-host connection state: profiles, failures, masters and forwards teardown.

use super::forward::Fwd;
use super::profile::Profile;
use super::ssh::Fail;
use super::ssh::SshTransport;
use crate::proto::ErrorBody;
use crate::remote::Output;
use crate::remote::host_calls::ssh_failure;
use crate::remote::hosts::Conn;
use crate::remote::hosts::exit_master;
use crate::remote::ssh::{self, Transport};
use crate::runtime::Runtime;
use crate::runtime::err;
use crate::sync::LockExt;
use serde_json::Value;
use serde_json::json;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

/// How long a read action waits for the local control master to answer: it replies at once when
/// it can, and no answer changes nothing.
const READ_CHECK: Duration = Duration::from_secs(2);

impl Runtime {
    pub(crate) fn host(&self, id: &str) -> Result<Profile, ErrorBody> {
        self.rx()
            .hosts
            .locked()
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| err("not_found", format!("no host {id}")))
    }

    /// The local record of what is about to leave this machine for a saved host, written to the
    /// event log before ssh starts (so it is there even if the link hangs): `kind` is
    /// `connection`, `call`, `copy` or `forward`. Called only after the request passed its checks.
    pub(crate) fn note_remote_activity(&self, kind: &str, action: &str, host_id: &str) {
        self.emit(
            "remote.activity",
            json!({"kind": kind, "action": action, "host_id": host_id}),
        );
    }

    /// Whether the host's connection is up. Never loads the remote state: no state, no connection.
    pub(crate) fn host_conn_up(&self, id: &str) -> bool {
        self.rx_if_started()
            .is_some_and(|s| matches!(s.hosts.locked().conns.get(id), Some(Conn::Up(_))))
    }

    pub(crate) fn set_conn(&self, id: &str, c: Conn) {
        if matches!(c, Conn::Up(_)) {
            self.touch_host(id);
        }
        self.rx().hosts.locked().conns.insert(id.into(), c);
    }

    /// Records an ssh failure on the host: auth failures stop further automatic attempts.
    pub(crate) fn note_fail(&self, id: &str, f: Fail, msg: &str) {
        self.record_fail(id, f, msg, None);
    }

    /// `note_fail`; with `checked`, only while the host is still on the connection made at that
    /// time, checked and applied in one step. Returns when it was applied.
    fn record_fail(
        &self,
        id: &str,
        f: Fail,
        msg: &str,
        checked: Option<Instant>,
    ) -> Option<Instant> {
        let mut h = self.rx().hosts.locked();
        if checked.is_some() && !matches!(h.conns.get(id), Some(Conn::Up(t)) if Some(*t) == checked)
        {
            return None;
        }
        let applied = Instant::now();
        // The same failure again is no news: a check may be repeated without announcing it twice.
        let (attempts, known) = match h.conns.get(id) {
            Some(Conn::Failed { attempts, fail, .. }) => (attempts + 1, *fail == f),
            _ => (1, false),
        };
        h.conns.insert(
            id.into(),
            Conn::Failed {
                fail: f,
                message: msg.lines().next().unwrap_or("").chars().take(300).collect(),
                attempts,
            },
        );
        drop(h);
        if !known {
            self.emit("host.state", json!({"host_id": id, "state": Self::state_name(&Conn::Failed{fail:f,message:String::new(),attempts})}));
        }
        Some(applied)
    }

    pub(crate) fn state_name(c: &Conn) -> &'static str {
        match c {
            Conn::Down => "disconnected",
            Conn::Up(_) => "connected",
            Conn::Failed {
                fail: Fail::Auth, ..
            } => "auth_failed",
            Conn::Failed { .. } => "failed",
        }
    }

    pub(crate) fn host_view(&self, p: &Profile) -> Value {
        // Counted before the hosts lock is taken (no lock order between the two).
        let forwards_open = self
            .rx()
            .fwd
            .locked()
            .items
            .iter()
            .filter(|x| x.host_id == p.id)
            .count();
        let ending = self.grants_ending_on(p);
        let h = self.rx().hosts.locked();
        let c = h.conns.get(&p.id).unwrap_or(&Conn::Down);
        let mut v = json!({"host_id": p.id, "label": p.label, "host": p.host, "user": p.user, "port": p.port,
            "identity_file": p.identity_file, "proxy_jump": p.proxy_jump, "forward_agent": p.forward_agent,
            "keepalive_secs": p.keepalive_secs, "managed_control": p.managed_control,
            "group": p.group, "tags": p.tags, "favorite": p.favorite, "last_opened_ms": p.last_opened_ms,
            "transport": "ssh", "state": Self::state_name(c), "grants_ending": ending,
            "forward_rules": p.forward_rules.len(), "forwards_open": forwards_open});
        // An imported host: ssh is given the alias, so settings not saved here come from that file.
        if let Some(alias) = &p.ssh_alias {
            v["ssh_alias"] = json!(alias);
            v["source"] = json!(p.source);
        }
        v["upload_dir"] = json!(p.upload_dir);
        // CONN-004: the host's own label, and the one its panes get (its own, else its group's).
        v["environment"] = json!(p.environment);
        v["environment_label"] = super::environments::for_host(
            &self.labels(),
            p.environment.as_deref(),
            p.group.as_deref(),
        )
        .map_or(Value::Null, |name| self.label_view(&name));
        if let Some(o) = self.host_freshness(&p.id).as_object() {
            for (k, x) in o {
                v[k] = x.clone();
            }
        }
        match c {
            Conn::Up(t) => v["connected_ms"] = json!(t.elapsed().as_millis() as u64),
            Conn::Failed {
                fail,
                message,
                attempts,
            } => {
                v["error"] = json!({"code": fail.code(), "message": message, "attempts": attempts,
                    "retry_safe": fail.retry_safe(), "hint": fail.hint()});
            }
            Conn::Down => {}
        }
        v
    }

    /// Refuses to touch the network again after an authentication or host-key failure until the
    /// caller says (force) that credentials were fixed: no silent retry loops.
    pub(crate) fn guard_blocked(&self, id: &str, force: bool) -> Result<(), ErrorBody> {
        if force {
            return Ok(());
        }
        let h = self.rx().hosts.locked();
        if let Some(Conn::Failed { fail, message, .. }) = h.conns.get(id)
            && matches!(fail, Fail::Auth | Fail::HostKey)
        {
            return Err(err(
                fail.code(),
                format!(
                    "{} Last error: {message}. Not retrying; pass force:true to try again.",
                    fail.hint()
                ),
            ));
        }
        Ok(())
    }

    pub(crate) fn transport(&self, p: &Profile, secs: u64) -> Result<SshTransport, ErrorBody> {
        let ctl = self.rx().ctl_path(p).map_err(|e| err("internal", e))?;
        Ok(SshTransport {
            args: ssh::argv(p, ctl.as_deref(), secs, &[]),
        })
    }

    /// One command over the host's connection, with failures classified and recorded.
    pub(crate) fn host_run(
        &self,
        p: &Profile,
        cmd: &str,
        input: Option<&[u8]>,
        to: Duration,
    ) -> Result<Output, ErrorBody> {
        // census: helper (its callers carry the action)
        let t = self.transport(p, to.as_secs())?;
        match t.run(cmd, input, to) {
            // 255 is never taken as the command's own result, also after partial output: ssh
            // uses it for a lost link too, so a keyed request must not be recorded as done.
            Ok(o) if o.status == Some(255) => {
                let (f, e) = ssh_failure(&o);
                self.note_fail(&p.id, f, &o.stderr);
                Err(e)
            }
            Ok(o) if o.status.is_none() => Err(err(
                "timeout",
                "the command was killed or passed the output limit; it may still be running remotely",
            )),
            Ok(o) => {
                self.touch_host(&p.id);
                Ok(o)
            }
            Err(e) if e == "timed out" => Err(err(
                "timeout",
                "command timed out; it may still be running remotely",
            )),
            Err(e) => Err(err("remote_failed", e)),
        }
    }

    pub(crate) fn master_alive(&self, p: &Profile) -> bool {
        self.master_state(p, Duration::from_secs(8)) == Some(true)
    }

    /// What `ssh -O check` says about the managed connection; `None` when it gave no answer
    /// (timed out or could not run), which says nothing about the connection.
    fn master_state(&self, p: &Profile, bound: Duration) -> Option<bool> {
        let Some(c) = self.rx().ctl_path(p).ok()? else {
            return Some(false);
        };
        // census: host.connect, host.status
        let mut cmd = crate::childenv::command(ssh::program());
        cmd.args(ssh::argv(p, Some(&c), 5, &["-O", "check"]));
        let out = crate::remote::run(cmd, None, bound).ok()?;
        out.status.map(|code| code == 0)
    }

    pub(crate) fn start_master(&self, p: &Profile, to: Duration) -> Result<(), (Fail, String)> {
        let ctl = self
            .rx()
            .ctl_path(p)
            .map_err(|e| (Fail::Other, e))?
            .ok_or((Fail::Other, "no control path".into()))?;
        self.open_master(p, &ctl, &format!("{}.err", p.id), "900", to)
    }

    /// The sign-in test for an unmanaged profile, which runs no remote command. When the user's
    /// own connection sharing (their ssh config's ControlMaster) is already up for the host, that
    /// is the answer: it may hold a sign-in BatchMode cannot repeat (MFA). Otherwise a master on a
    /// private control path used only for this call is opened with `-N` and closed again at once;
    /// its short ControlPersist ends it even if the close fails.
    pub(crate) fn link_test(&self, p: &Profile, to: Duration) -> Result<(), (Fail, String)> {
        // census: host.connect
        let mut users = crate::childenv::command(ssh::program());
        users.args(ssh::argv(p, None, 5, &["-O", "check"]));
        if matches!(crate::remote::run(users, None, Duration::from_secs(8)), Ok(o) if o.status == Some(0))
        {
            return Ok(());
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ctl = self
            .rx()
            .ctl_dir()
            .map_err(|e| (Fail::Other, e))?
            .join(format!("{}.t{n}.sock", p.id));
        let r = self.open_master(p, &ctl, &format!("{}.t{n}.err", p.id), "5", to);
        if r.is_ok() {
            let _ = exit_master(p, &ctl);
        }
        let _ = std::fs::remove_file(&ctl);
        r
    }

    fn open_master(
        &self,
        p: &Profile,
        ctl: &std::path::Path,
        err_name: &str,
        persist: &str,
        to: Duration,
    ) -> Result<(), (Fail, String)> {
        let _ = std::fs::remove_file(ctl); // stale socket from a dead master
        let errf = self
            .rx()
            .ctl_dir()
            .map_err(|e| (Fail::Other, e))?
            .join(err_name);
        // census: host.connect
        // A fresh file we create ourselves: a planted link or file is never followed or reused.
        let _ = std::fs::remove_file(&errf);
        let sink = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&errf)
                .map_err(|e| (Fail::Other, format!("{}: {e}", errf.display())))?
        };
        // census: host.connect
        let mut c = crate::childenv::command(ssh::program());
        // First option wins in ssh: the master request goes before the `ControlMaster=no` that
        // `base_args` puts on every other run.
        c.args(["-o", "ControlMaster=yes"])
            .args(ssh::base_args(p, Some(ctl), to.as_secs()))
            .args(["-o", &format!("ControlPersist={persist}"), "-N", "-f", "--"])
            .arg(ssh::destination(p))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(sink);
        crate::childenv::clean(&mut c);
        let mut child = c.spawn().map_err(|e| (Fail::Other, format!("ssh: {e}")))?;
        let end = Instant::now() + to + Duration::from_secs(5);
        let status = loop {
            if let Some(s) = child.try_wait().map_err(|e| (Fail::Other, e.to_string()))? {
                break s;
            }
            if Instant::now() >= end {
                let _ = child.kill();
                let _ = child.wait();
                return Err((Fail::Timeout, "timed out connecting".into()));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let msg = std::fs::read_to_string(&errf).unwrap_or_default();
        let _ = std::fs::remove_file(&errf);
        if status.success() {
            Ok(())
        } else {
            Err((ssh::classify(&msg), msg.trim().to_string()))
        }
    }

    /// Reconciles the forward listing with the managed connections behind it: a managed connection
    /// can end on its own (an idle ControlPersist timeout, or a drop nobody has observed yet) and
    /// take its forwards with it while our records still show them open. For each managed host that
    /// has forwards and is marked up, this asks the local control master whether it is still there;
    /// a gone master's forwards are dropped and the host is marked `connection_dropped`, so the
    /// listing never shows forwards that no longer exist. `ssh -O check` talks to the local socket
    /// only, so this runs nothing on the remote machine. `want` narrows it to one host.
    pub(crate) fn reconcile_forwards(&self, want: Option<&str>) {
        let Some(s) = self.rx_if_started() else {
            return;
        };
        // Gather candidate host ids under the locks, then release them before any ssh check
        // (`remote::run` requires no lock held).
        let host_ids: Vec<String> = {
            let f = s.fwd.locked();
            let mut ids: Vec<String> = f
                .items
                .iter()
                .filter(|x| want.is_none_or(|w| x.host_id == w))
                .map(|x| x.host_id.clone())
                .collect();
            ids.sort();
            ids.dedup();
            ids
        };
        for id in host_ids {
            let Ok(prof) = self.host(&id) else { continue };
            if !prof.managed_control {
                continue;
            }
            self.drop_if_gone(&prof);
        }
    }

    /// Checks a managed connection that is marked up. When ssh answers that it is gone, the host
    /// is marked `connection_dropped` and the forwards it carried are dropped (they went with it,
    /// so nothing is cancelled). The answer applies only to the connection that was checked: a
    /// reconnect during the check is left alone, and no answer changes nothing.
    pub(crate) fn drop_if_gone(&self, p: &Profile) {
        let since = match self.rx().hosts.locked().conns.get(&p.id) {
            Some(Conn::Up(t)) => *t,
            _ => return,
        };
        if self.master_state(p, READ_CHECK) != Some(false) {
            return;
        }
        let why = "the managed connection ended";
        if let Some(at) = self.record_fail(&p.id, Fail::Dropped, why, Some(since)) {
            // Only those that existed then: a later reconnect's forwards are its own.
            self.drop_forwards_where(&p.id, None, |x| x.created <= at);
        }
    }

    pub(crate) fn drop_forwards(&self, host_id: &str, p: Option<&Profile>) {
        self.drop_forwards_where(host_id, p, |_| true);
    }

    fn drop_forwards_where(
        &self,
        host_id: &str,
        p: Option<&Profile>,
        which: impl Fn(&Fwd) -> bool,
    ) {
        let gone: Vec<Fwd> = {
            let mut f = self.rx().fwd.locked();
            let (g, keep): (Vec<_>, Vec<_>) = f
                .items
                .drain(..)
                .partition(|x| x.host_id == host_id && which(x));
            f.items = keep;
            g
        };
        for x in gone {
            self.end_forward(x, p, "host_disconnected");
        }
    }

    pub(crate) fn disconnect(&self, p: &Profile) {
        // Cancel our forwards first, then end the master (which also ends anything left).
        self.drop_forwards(&p.id, Some(p));
        if let Ok(Some(c)) = self.rx().ctl_path(p) {
            let _ = exit_master(p, &c);
            let _ = std::fs::remove_file(c);
        }
        self.set_conn(&p.id, Conn::Down);
        self.emit(
            "host.state",
            json!({"host_id": p.id, "state": "disconnected"}),
        );
    }
}
