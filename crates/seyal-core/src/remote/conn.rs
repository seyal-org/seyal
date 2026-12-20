//! Per-host connection state: profiles, failures, masters and forwards teardown.

use super::forward::Fwd;
use super::profile::Profile;
use super::ssh::Fail;
use super::ssh::SshTransport;
use crate::proto::ErrorBody;
use crate::remote::Output;
use crate::remote::hosts::fail_err;
use crate::remote::hosts::retire_master;
use crate::remote::hosts::try_connection;
use crate::remote::hosts::{Conn, Master};
use crate::remote::hosts::{control_master, control_master_within};
use crate::remote::ssh::{self, Transport};
use crate::runtime::Runtime;
use crate::runtime::err;
use crate::sync::LockExt;
use serde_json::Value;
use serde_json::json;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use std::time::Instant;

// The daemon holds the only write end of the watcher's stdin. EOF also happens on abrupt exit.
// The watcher leads a dedicated group so it can signal SSH and its helpers without a PID lookup.
const MASTER_LIFELINE: &str = r#"
trap '' TERM
IFS= read -r unused
kill -s TERM 0
sleep 0.2
kill -s KILL 0
"#;

fn spawn_watched_master(ssh: &mut Command) -> std::io::Result<(Child, Child)> {
    let mut watcher = crate::childenv::command("/bin/sh");
    crate::childenv::own_group(&mut watcher);
    let mut watcher = watcher
        .args(["-c", MASTER_LIFELINE])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    match ssh.process_group(watcher.id() as i32).spawn() {
        Ok(child) => Ok((child, watcher)),
        Err(error) => {
            let _ = watcher.kill();
            let _ = watcher.wait();
            Err(error)
        }
    }
}

impl Runtime {
    pub(crate) fn host(&self, id: &str) -> Result<Profile, ErrorBody> {
        self.rx
            .hosts
            .locked()
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| err("not_found", format!("no host {id}")))
    }

    pub(crate) fn set_conn(&self, id: &str, c: Conn) {
        if matches!(c, Conn::Up(_)) {
            self.touch_host(id);
        }
        self.rx.hosts.locked().conns.insert(id.into(), c);
    }

    pub(crate) fn publish_master(&self, id: &str, generation: &str) -> Result<(), ErrorBody> {
        let mut hosts = self.rx.hosts.locked();
        if hosts.stopping || self.life.stopping() {
            return Err(err("shutting_down", "the runtime is shutting down"));
        }
        if !hosts
            .masters
            .get(id)
            .is_some_and(|master| master.generation == generation)
        {
            return Err(err(
                "remote_failed",
                "the SSH master ended before publication",
            ));
        }
        self.touch_host(id);
        hosts.conns.insert(id.into(), Conn::Up(Instant::now()));
        Ok(())
    }

    /// Records an ssh failure on the host: auth failures stop further automatic attempts.
    pub(crate) fn note_fail(&self, profile: &Profile, f: Fail, msg: &str) {
        let mut h = self.rx.hosts.locked();
        let id = &profile.id;
        if !h.is_current(profile) {
            return;
        }
        let attempts = match h.conns.get(id) {
            Some(Conn::Failed { attempts, .. }) => attempts + 1,
            _ => 1,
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
        self.emit("host.state", json!({"host_id": id, "state": Self::state_name(&Conn::Failed{fail:f,message:String::new(),attempts})}));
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
        let h = self.rx.hosts.locked();
        let c = h.conns.get(&p.id).unwrap_or(&Conn::Down);
        let mut v = json!({"host_id": p.id, "label": p.label, "host": p.host, "user": p.user, "port": p.port,
            "identity_file": p.identity_file, "proxy_jump": p.proxy_jump, "forward_agent": p.forward_agent,
            "keepalive_secs": p.keepalive_secs, "managed_control": p.managed_control,
            "transport": "ssh", "state": Self::state_name(c), "host_connection": p.connection_key()});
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
    pub(crate) fn guard_blocked(&self, profile: &Profile, force: bool) -> Result<(), ErrorBody> {
        let h = self.rx.hosts.locked();
        if !h.is_current(profile) {
            return Err(err("conflict", "the saved host settings changed; retry"));
        }
        if force {
            return Ok(());
        }
        if let Some(Conn::Failed { fail, message, .. }) = h.conns.get(&profile.id)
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
        let ctl = self.rx.ctl_path(p).map_err(|e| err("internal", e))?;
        Ok(SshTransport {
            program: ssh::program(),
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
        let t = self.transport(p, to.as_secs())?;
        match t.run(cmd, input, to) {
            Ok(o) if o.status == Some(255) => {
                let f = ssh::classify(&o.stderr);
                self.note_fail(p, f, &o.stderr);
                Err(fail_err(f, &o.stderr))
            }
            Ok(o) => {
                let h = self.rx.hosts.locked();
                if h.is_current(p) {
                    self.touch_host(&p.id);
                }
                Ok(o)
            }
            Err(e) if e == "timed out" => Err(err(
                "timeout",
                "command timed out; it may still be running remotely",
            )),
            Err(e) => Err(err("remote_failed", e)),
        }
    }

    pub(crate) fn master_alive(&self, p: &Profile) -> Result<bool, ErrorBody> {
        let Some(c) = self.rx.ctl_path(p).map_err(|e| err("internal", e))? else {
            return Ok(false);
        };
        let tracked = {
            let mut hosts = self.rx.hosts.locked();
            if let Some(master) = hosts.masters.get_mut(&p.id) {
                if master
                    .exited()
                    .map_err(|e| err("remote_failed", e.to_string()))?
                    .is_some()
                {
                    return Ok(false);
                }
                true
            } else {
                false
            }
        };
        let alive = control_master(p, &c, "check")?;
        if alive && !tracked {
            return Err(err(
                "remote_failed",
                "the SSH control socket has an unowned listener",
            ));
        }
        Ok(alive)
    }

    pub(crate) fn forget_master(&self, id: &str) -> bool {
        let master = {
            let mut hosts = self.rx.hosts.locked();
            hosts.masters.remove(id).map(|mut master| {
                // Even if the daemon begins shutdown now, the child already has its stop signal.
                master.signal_stop();
                master
            })
        };
        master.is_some()
    }

    /// Starts a master only after the caller has established that no listener owns the path.
    pub(crate) fn start_master(
        &self,
        p: &Profile,
        to: Duration,
        generation: &str,
    ) -> Result<(), (Fail, String)> {
        let ctl = self
            .rx
            .ctl_path(p)
            .map_err(|e| (Fail::Other, e))?
            .ok_or((Fail::Other, "no control path".into()))?;
        if let Err(e) = std::fs::remove_file(&ctl)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err((Fail::Other, e.to_string()));
        }
        let mut c = crate::childenv::command(ssh::program());
        c.args(ssh::master_args(p, &ctl, to.as_secs()))
            .args([
                "-o",
                "ControlMaster=yes",
                "-o",
                "ControlPersist=no",
                "-o",
                "LogLevel=ERROR",
                "-N",
                "--",
            ])
            .arg(ssh::destination(p))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        {
            let mut hosts = self.rx.hosts.locked();
            if hosts.stopping || hosts.handing_off || self.life.stopping() {
                return Err((Fail::Other, "SSH master startup is closed".into()));
            }
            let (child, watcher) =
                spawn_watched_master(&mut c).map_err(|e| (Fail::Other, format!("ssh: {e}")))?;
            let mut master = Master {
                generation: generation.into(),
                child,
                watcher,
                socket: ctl.clone(),
                stderr: None,
            };
            master.stderr = Some(crate::childenv::Capture::drain(
                master.child.stderr.take(),
                16 * 1024,
            ));
            hosts.masters.insert(p.id.clone(), master);
        }
        let end = Instant::now() + to + Duration::from_secs(5);
        let result = loop {
            if self.life.stopping() {
                break Err((Fail::Other, "the runtime is shutting down".into()));
            }
            let status = {
                let mut hosts = self.rx.hosts.locked();
                hosts.masters.get_mut(&p.id).map(Master::exited)
            };
            match status {
                Some(Ok(None)) => {}
                Some(Ok(Some(_))) => {
                    let capture = self
                        .rx
                        .hosts
                        .locked()
                        .masters
                        .get_mut(&p.id)
                        .and_then(|m| m.stderr.take());
                    let bytes =
                        capture.map_or_else(Vec::new, |c| c.finish(Duration::from_millis(100)));
                    let msg = String::from_utf8_lossy(&bytes);
                    break Err((ssh::classify(&msg), msg.trim().to_owned()));
                }
                Some(Err(e)) => break Err((Fail::Other, e.to_string())),
                None => break Err((Fail::Other, "SSH master startup was cancelled".into())),
            }
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break Err((Fail::Timeout, "timed out connecting".into()));
            }
            if ctl.exists()
                && control_master_within(
                    p,
                    &ctl,
                    "check",
                    remaining.min(Duration::from_millis(500)),
                )
                .unwrap_or(false)
            {
                break Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if result.is_err() {
            self.forget_master(&p.id);
        }
        result
    }

    pub(crate) fn drop_forwards(&self, host_id: &str) {
        let gone: Vec<Fwd> = {
            let mut f = self.rx.fwd.locked();
            let (g, keep): (Vec<_>, Vec<_>) = f.items.drain(..).partition(|x| x.host_id == host_id);
            f.items = keep;
            g
        };
        for x in gone {
            self.forward_closed(x, "host_disconnected");
        }
    }

    pub(crate) fn master_exited(&self, host_id: &str) -> Result<bool, ErrorBody> {
        let mut hosts = self.rx.hosts.locked();
        hosts.masters.get_mut(host_id).map_or(Ok(true), |m| {
            m.exited()
                .map(|status| status.is_some())
                .map_err(|e| err("remote_failed", e.to_string()))
        })
    }

    pub(crate) fn owns_ssh_master(&self, host_id: &str, generation: Option<&str>) -> bool {
        self.rx
            .hosts
            .locked()
            .masters
            .get(host_id)
            .is_some_and(|master| Some(master.generation.as_str()) == generation)
    }

    /// Retires only the generation started by the revoked grant. An error leaves it queued for
    /// retry by grant cleanup. Forwards still using the master must close first.
    pub(crate) fn retire_owned_master(
        &self,
        host_id: &str,
        generation: Option<&str>,
    ) -> Result<bool, ErrorBody> {
        let lock = self.rx.connection_lock(host_id);
        let _events = self.defer_dispatch();
        let _connection = try_connection(&lock)?;
        if !self.owns_ssh_master(host_id, generation) {
            return Ok(false);
        }
        if self
            .rx
            .fwd
            .locked()
            .items
            .iter()
            .any(|f| f.host_id == host_id)
        {
            return Err(err("busy", "forwards are still using this SSH master"));
        }
        let Ok(profile) = self.host(host_id) else {
            return Ok(false);
        };
        self.disconnect(&profile)?;
        Ok(true)
    }

    pub(crate) fn reap_ssh_masters(&self) {
        let ids: Vec<_> = self.rx.hosts.locked().masters.keys().cloned().collect();
        for id in ids {
            if !self.master_exited(&id).unwrap_or(false) {
                continue;
            }
            let lock = self.rx.connection_lock(&id);
            let _events = self.defer_dispatch();
            let Ok(_connection) = lock.try_lock() else {
                continue;
            };
            if self.master_exited(&id).unwrap_or(false) && self.forget_master(&id) {
                self.drop_forwards(&id);
                if let Ok(profile) = self.host(&id) {
                    self.note_fail(&profile, Fail::Dropped, "the managed connection ended");
                }
            }
        }
    }

    pub(crate) fn cancel_forward(p: &Profile, ctl: &Path, forward: &Fwd) -> bool {
        let mut cmd = crate::childenv::command(ssh::program());
        cmd.args(ssh::argv_forward(
            p,
            Some(ctl),
            5,
            &["-O", "cancel", forward.flag(), &forward.spec],
        ));
        cmd.env("LC_ALL", "C");
        matches!(crate::remote::run(cmd, None, Duration::from_secs(8)), Ok(o)
            if (o.status == Some(0) && o.stderr.is_empty()) || Self::cancel_reports_absent(&o.stderr))
    }

    fn cancel_reports_absent(stderr: &str) -> bool {
        // The caller issued this cancellation to the same profile control socket with the exact
        // forward spec. OpenSSH reports these mux errors only when that requested forward is gone.
        stderr.lines().any(|line| {
            let line = line.strip_prefix("mux_client_forward: ").unwrap_or(line);
            line == "forwarding request failed: port not forwarded"
        })
    }

    pub(crate) fn forward_closed(&self, forward: Fwd, reason: &str) {
        if let Some(path) = forward.socket {
            let _ = std::fs::remove_file(path);
        }
        self.emit(
            "forward.closed",
            json!({"forward_id": forward.id, "host_id": forward.host_id, "reason": reason}),
        );
    }

    pub(crate) fn disconnect(&self, p: &Profile) -> Result<(), ErrorBody> {
        if let Some(c) = self.rx.ctl_path(p).map_err(|e| err("internal", e))? {
            retire_master(p, &c)?;
            self.forget_master(&p.id);
            let _ = std::fs::remove_file(c);
        }
        // Once the master is gone, all of its remote forwards are gone with it.
        self.drop_forwards(&p.id);
        {
            let mut hosts = self.rx.hosts.locked();
            hosts.conns.insert(p.id.clone(), Conn::Down);
        }
        self.emit(
            "host.state",
            json!({"host_id": p.id, "state": "disconnected"}),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_forward_is_confirmed_from_the_mux_negative_reply() {
        assert!(Runtime::cancel_reports_absent(
            "mux_client_forward: forwarding request failed: port not forwarded\n"
        ));
        assert!(!Runtime::cancel_reports_absent(
            "mux_client_forward: forwarding request failed: port not in permitted opens\n"
        ));
        assert!(!Runtime::cancel_reports_absent(
            "mux_client_forward: forwarding request failed: port not found\n"
        ));
        assert!(!Runtime::cancel_reports_absent("Permission denied\n"));
    }
}
