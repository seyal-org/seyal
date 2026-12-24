//! Port and socket forwards: open, close, conflicts and the record that lets the next start close
//! what a crashed run left open (CONN-005).

use super::forward::{Fwd, Kind};
use super::profile::Profile;
use crate::remote::hosts::Conn;
use crate::remote::hosts::port;
use crate::remote::{forward, ports, ssh};
use crate::runtime::CallResult;
use crate::runtime::Runtime;
use crate::runtime::err;
use crate::runtime::need;
use crate::sync::LockExt;

/// Orders writes of [`OPEN_FILE`].
static SAVE_ORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

/// The file (in the remote state directory) that lists the forwards open now, so a run that
/// starts after a crash can cancel them on the old control connection.
const OPEN_FILE: &str = "forwards.json";

/// One TCP forward to open.
pub(crate) struct Open<'a> {
    pub kind: Kind,
    pub listen_port: u16,
    pub target_host: &'a str,
    pub target_port: u16,
    pub expose: bool,
    pub rule_id: Option<&'a str>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Runtime {
    /// Whether forward `id` is open. Never loads the remote state: no state, no forward.
    pub(crate) fn forward_exists(&self, id: &str) -> bool {
        self.rx_if_started()
            .is_some_and(|s| s.fwd.locked().items.iter().any(|f| f.id == id))
    }

    /// Whether any forward is open on host `host_id` (never loads the remote state).
    pub(crate) fn host_has_forwards(&self, host_id: &str) -> bool {
        self.rx_if_started()
            .is_some_and(|s| s.fwd.locked().items.iter().any(|f| f.host_id == host_id))
    }

    pub(crate) fn forward_open(self: &Arc<Self>, p: &Value) -> CallResult {
        if p.get("rule_id").is_some_and(|v| !v.is_null()) {
            return self.forward_open_rule(p);
        }
        let prof = self.host(need(p, "host_id")?)?;
        let kind = Kind::parse(need(p, "direction")?).ok_or_else(|| {
            err(
                "invalid_params",
                "direction must be local, reverse or dynamic",
            )
        })?;
        let target_port = if kind == Kind::Dynamic {
            0
        } else {
            port(p, "target_port")?
        };
        self.open_tcp(
            &prof,
            &Open {
                kind,
                listen_port: port(p, "listen_port")?,
                target_host: p["target_host"].as_str().unwrap_or("127.0.0.1"),
                target_port,
                expose: p["expose"].as_bool().unwrap_or(false),
                rule_id: None,
            },
        )
    }

    /// Opens one TCP forward on the host's managed connection. Nothing is recorded unless ssh
    /// accepted it, so a refusal leaves nothing half-open.
    pub(crate) fn open_tcp(self: &Arc<Self>, prof: &Profile, o: &Open) -> CallResult {
        let r = self.open_tcp_inner(prof, o);
        if let Err(e) = &r {
            let mut f = self.rx().fwd.locked();
            if let Some(rule) = o.rule_id {
                f.rule_errors
                    .insert((prof.id.clone(), rule.into()), e.message.clone());
            }
            f.remember(
                json!({"host_id": prof.id, "kind": o.kind.word(), "rule_id": o.rule_id,
                "state": "failed", "error": e.code, "last_error": e.message, "ended_ms": now_ms()}),
            );
        }
        r
    }

    fn open_tcp_inner(self: &Arc<Self>, prof: &Profile, o: &Open) -> CallResult {
        // Binding beyond loopback opens this machine to others: that is an approval, not a launch.
        if o.expose && !crate::access::current().has("approve") {
            return Err(err(
                "denied",
                "forward.open with expose:true needs the approve scope",
            ));
        }
        // A reverse forward hands the remote host a path to whatever this machine can reach: a
        // target other than this machine's loopback is the caller's to approve (EXT-05).
        if o.kind == Kind::Reverse
            && !forward::is_loopback(o.target_host)
            && !crate::access::current().has("approve")
        {
            return Err(err(
                "denied",
                "a reverse forward to a target other than this machine's loopback needs the approve scope",
            ));
        }
        let req = forward::Req {
            kind: o.kind,
            listen_port: o.listen_port,
            target_host: o.target_host.to_string(),
            target_port: o.target_port,
            expose: o.expose,
        };
        let (spec, listen, target) = forward::spec(&req).map_err(|e| err("invalid_params", e))?;
        let ctl = self
            .rx()
            .ctl_path(prof)
            .map_err(|e| err("internal", e))?
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    "forwards need managed_control on this host",
                )
            })?;
        if !matches!(
            self.rx().hosts.locked().conns.get(&prof.id),
            Some(Conn::Up(_))
        ) {
            return Err(err(
                "not_connected",
                "connect the host first (host.connect)",
            ));
        }
        let kind = o.kind.word();
        self.grant_kind_admit("forward")?;
        self.note_remote_activity("forward", "forward.open", &prof.id);
        {
            let f = self.rx().fwd.locked();
            if f.items.len() >= forward::MAX_FORWARDS {
                return Err(err("busy", "too many forwards"));
            }
            if let Some(x) = f
                .items
                .iter()
                .find(|x| x.host_id == prof.id && x.kind == kind && x.listen == listen)
            {
                return Err(err(
                    "conflict",
                    format!(
                        "{listen} is already forwarded ({kind}) for this host by {}",
                        x.id
                    ),
                ));
            }
            // Another of Seyal's own forwards holds the local port: name it.
            if o.kind.listens_here()
                && let Some(x) = f.items.iter().find(|x| {
                    x.kind != "reverse"
                        && x.kind != "socket"
                        && x.listen.rsplit_once(':').map(|(_, p)| p)
                            == Some(&o.listen_port.to_string())
                })
            {
                return Err(err(
                    "port_in_use",
                    format!(
                        "local port {} is held by Seyal forward {} ({} on host {})",
                        o.listen_port, x.id, x.kind, x.host_id
                    ),
                ));
            }
        }
        if o.kind.listens_here() {
            let bind = if o.expose { "0.0.0.0" } else { "127.0.0.1" };
            if ports::local_port_taken(bind, o.listen_port) {
                let by = ports::local_holder(o.listen_port)
                    .map(|h| format!(" by {h}"))
                    .unwrap_or_default();
                return Err(err(
                    "port_in_use",
                    format!("local port {} is already in use{by}", o.listen_port),
                ));
            }
        }
        let flag = forward::flag(kind);
        // census: forward.open, host.connect
        let mut cmd = crate::childenv::command(ssh::program());
        cmd.args(ssh::argv_forward(
            prof,
            Some(&ctl),
            10,
            &["-O", "forward", flag, &spec],
        ));
        let out = match crate::remote::run(cmd, None, Duration::from_secs(15)) {
            Ok(out) => out,
            Err(e) => {
                // A timeout may come after ssh set the listener up: cancel it so nothing stays
                // half-open. Best effort, through the same local control socket.
                // census: forward.close
                let mut cancel = crate::childenv::command(ssh::program());
                cancel.args(ssh::argv_forward(
                    prof,
                    Some(&ctl),
                    10,
                    &["-O", "cancel", flag, &spec],
                ));
                let _ = crate::remote::run(cancel, None, Duration::from_secs(5));
                return Err(err("remote_failed", e));
            }
        };
        if out.status != Some(0) {
            return Err(err(
                "forward_failed",
                if out.stderr.is_empty() {
                    "ssh refused the forward".into()
                } else {
                    out.stderr.trim().to_string()
                },
            ));
        }
        let id = {
            let mut f = self.rx().fwd.locked();
            f.next += 1;
            let id = format!("f{}", f.next);
            f.items.push(Fwd {
                id: id.clone(),
                host_id: prof.id.clone(),
                kind,
                spec,
                listen: listen.clone(),
                target: target.clone(),
                exposed: o.expose,
                created: Instant::now(),
                socket: None,
                rule_id: o.rule_id.map(Into::into),
                opened_by: Self::grant_token().unwrap_or_else(|| "person".into()),
            });
            if let Some(rule) = o.rule_id {
                f.rule_errors.remove(&(prof.id.clone(), rule.to_string()));
            }
            id
        };
        self.save_open_forwards();
        self.note_owned("forward", &id, None);
        // Observation, not assumption: a forward that listens here is checked by connecting to it.
        let observed = o.kind.listens_here().then(|| {
            std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], o.listen_port)),
                Duration::from_millis(500),
            )
            .is_ok()
        });
        self.emit(
            "forward.opened",
            json!({"forward_id": id, "host_id": prof.id, "rule_id": o.rule_id}),
        );
        Ok(
            json!({"forward_id": id, "kind": kind, "listen": listen, "target": target, "exposed": o.expose,
            "rule_id": o.rule_id, "listening_observed": observed,
            "note": if o.expose { "bound to all interfaces; anyone who can reach this machine can use it. Not verified secure." } else if o.kind == Kind::Reverse { "the listener is on the remote host's loopback; connections to it reach the target from this machine" } else if o.kind == Kind::Dynamic { "a SOCKS proxy on this machine's loopback only; connections leave from the remote host" } else { "the listener is on this machine's loopback only; the target is reached from the remote host" }}),
        )
    }

    /// Ends one forward that is already out of the list: cancels it on the connection when `prof`
    /// is given (a connection that died took it along), removes its socket, remembers why it
    /// ended and reports it.
    pub(crate) fn end_forward(&self, x: Fwd, prof: Option<&Profile>, reason: &str) {
        if let Some(p) = prof
            && let Ok(Some(c)) = self.rx().ctl_path(p)
        {
            // census: forward.close, host.disconnect
            let mut cmd = crate::childenv::command(ssh::program());
            cmd.args(ssh::argv_forward(
                p,
                Some(&c),
                5,
                &["-O", "cancel", x.flag(), &x.spec],
            ));
            let _ = crate::remote::run(cmd, None, Duration::from_secs(8));
        }
        if let Some(s) = &x.socket {
            let _ = std::fs::remove_file(s);
        }
        {
            let mut v = x.view();
            v["state"] = json!("closed");
            v["reason"] = json!(reason);
            v["ended_ms"] = json!(now_ms());
            if let Some(o) = v.as_object_mut() {
                o.remove("age_ms");
            }
            if x.socket.is_some() {
                v["socket"] = Value::Null;
                v["listen"] = json!("socket");
            }
            self.rx().fwd.locked().remember(v);
        }
        self.save_open_forwards();
        self.emit(
            "forward.closed",
            json!({"forward_id": x.id, "host_id": x.host_id, "rule_id": x.rule_id, "reason": reason}),
        );
    }

    /// Writes the list of open forwards (with their control path) to [`OPEN_FILE`]. Best effort:
    /// the list is only used to clean up after a crash.
    pub(crate) fn save_open_forwards(&self) {
        let Some(d) = &self.rx().dir else { return };
        // One writer at a time, so an older list never lands after a newer one.
        let _order = SAVE_ORDER.lock().unwrap_or_else(|p| p.into_inner());
        let open: Vec<Value> = self
            .rx()
            .fwd
            .locked()
            .items
            .iter()
            .map(|x| {
                json!({"forward_id": x.id, "host_id": x.host_id, "kind": x.kind, "spec": x.spec,
                    "rule_id": x.rule_id,
                    "ctl": self.rx().ctl.join(format!("{}.sock", x.host_id)),
                    "socket": x.socket})
            })
            .collect();
        let path = d.join(OPEN_FILE);
        if open.is_empty() {
            let _ = std::fs::remove_file(path);
            return;
        }
        let body = json!({"pid": std::process::id(), "run": self.rx().ctl, "open": open});
        if let Ok(b) = serde_json::to_vec(&body) {
            let _ = std::fs::create_dir_all(d);
            let _ = crate::private::write(&path, &b);
        }
    }

    /// At start: forwards a run that ended without closing them (a crash) may still listen on
    /// that run's ssh connection. Each is cancelled through the old control socket, which is local
    /// and runs nothing on the remote machine, and reported as ended (`stale_after_restart`). The
    /// file is only read; nothing runs when it is absent.
    pub(crate) fn reap_stale_forwards(self: &Arc<Self>) {
        // Reads the pack's directory without loading its state: an unused pack stays unloaded.
        let Some(d) = self.rx_dir() else {
            return;
        };
        let path = d.join(OPEN_FILE);
        let Ok(b) = crate::private::read_bounded(&path, 256 * 1024) else {
            return;
        };
        let Ok(rec) = serde_json::from_slice::<Value>(&b) else {
            let _ = std::fs::remove_file(&path);
            return;
        };
        if rec["run"].as_str() == self.rx().ctl.to_str() {
            return;
        }
        let pid = rec["pid"].as_u64().unwrap_or(0) as i32;
        // While this runtime holds the state lock no other runtime can own the directory, so a
        // live pid is a recycled one and the record is still ours to clean. Without the lock, a
        // live writer may be another runtime: leave its record alone.
        let held = matches!(
            *self.state_lock.locked(),
            Some(crate::statelock::Claim::Held(_))
        );
        if !held && pid as u32 != std::process::id() && crate::childenv::pid_alive(pid) {
            return;
        }
        let _ = std::fs::remove_file(&path);
        let entries: Vec<Value> = rec["open"]
            .as_array()
            .map(|a| a.iter().take(forward::MAX_FORWARDS).cloned().collect())
            .unwrap_or_default();
        if entries.is_empty() {
            return;
        }
        let me = Arc::downgrade(self);
        self.life.spawn("seyal-stale-forwards", move |_| {
            let Some(rt) = me.upgrade() else { return };
            for e in entries {
                rt.reap_one(&e);
            }
        });
    }

    fn reap_one(&self, e: &Value) {
        let host_id = e["host_id"].as_str().unwrap_or_default();
        let kind = e["kind"].as_str().unwrap_or("local");
        let spec = e["spec"].as_str().unwrap_or_default();
        let ctl = std::path::PathBuf::from(e["ctl"].as_str().unwrap_or_default());
        let prof = self.host(host_id).ok();
        let mut cancelled = false;
        // The spec is ours: written by an earlier run, it must still be a forward spec we build.
        let spec_ok = !spec.is_empty() && !spec.starts_with('-') && spec.len() <= 512;
        if let Some(p) = &prof
            && spec_ok
            && ctl.is_absolute()
            && ctl.exists()
        {
            // census: forward.close
            let mut cmd = crate::childenv::command(ssh::program());
            cmd.args(ssh::argv_forward(
                p,
                Some(&ctl),
                5,
                &["-O", "cancel", forward::flag(kind), spec],
            ));
            cancelled = matches!(crate::remote::run(cmd, None, Duration::from_secs(8)), Ok(o) if o.status == Some(0));
        }
        if let Some(s) = e["socket"].as_str() {
            let _ = std::fs::remove_file(s);
        }
        let v = json!({"forward_id": e["forward_id"], "host_id": host_id, "kind": kind,
            "rule_id": e["rule_id"], "state": "closed", "reason": "stale_after_restart",
            "cancelled": cancelled, "ended_ms": now_ms(),
            "last_error": (!cancelled).then_some("the earlier connection was already gone")});
        self.rx().fwd.locked().remember(v);
        self.emit(
            "forward.closed",
            json!({"forward_id": e["forward_id"], "host_id": host_id, "reason": "stale_after_restart"}),
        );
    }

    pub(crate) fn forward_socket(self: &Arc<Self>, p: &Value) -> CallResult {
        let prof = self.host(need(p, "host_id")?)?;
        let remote = need(p, "remote_socket")?;
        if !forward::socket_ok(remote) {
            return Err(err(
                "invalid_params",
                "remote_socket must be a plain absolute path",
            ));
        }
        let ctl = self
            .rx()
            .ctl_path(&prof)
            .map_err(|e| err("internal", e))?
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    "forwards need managed_control on this host",
                )
            })?;
        if !matches!(
            self.rx().hosts.locked().conns.get(&prof.id),
            Some(Conn::Up(_))
        ) {
            return Err(err(
                "not_connected",
                "connect the host first (host.connect)",
            ));
        }
        // The socket is the remote daemon's own, where a new connection holds every scope: only an
        // admin-equivalent caller may open one. It is not the way to attach a remote client (F21:
        // a gateway that binds a device grant is).
        if !super::calls::holds_every_scope() {
            return Err(err(
                "denied",
                "forward.socket reaches the remote daemon at its full scope: it needs every scope and no target or action limit",
            ));
        }
        self.grant_kind_admit("forward")?;
        self.note_remote_activity("forward", "forward.socket", &prof.id);
        let n = { self.rx().fwd.locked().next + 1 };
        let local = self
            .rx()
            .ctl_dir()
            .map_err(|e| err("internal", e))?
            .join(format!("f{n}.sock"));
        let spec = format!("{}:{remote}", local.display());
        // census: forward.socket
        let mut cmd = crate::childenv::command(ssh::program());
        cmd.args(ssh::argv_forward(
            &prof,
            Some(&ctl),
            10,
            &["-O", "forward", "-L", &spec],
        ));
        let o = crate::remote::run(cmd, None, Duration::from_secs(15))
            .map_err(|e| err("remote_failed", e))?;
        if o.status != Some(0) {
            return Err(err(
                "forward_failed",
                if o.stderr.is_empty() {
                    "ssh refused the forward".into()
                } else {
                    o.stderr
                },
            ));
        }
        {
            use std::os::unix::fs::PermissionsExt;
            // The directory is already 0700; tighten the socket too.
            let _ = std::fs::set_permissions(&local, std::fs::Permissions::from_mode(0o600));
        }
        let id = {
            let mut f = self.rx().fwd.locked();
            f.next += 1;
            let id = format!("f{}", f.next);
            f.items.push(Fwd {
                id: id.clone(),
                host_id: prof.id.clone(),
                kind: "socket",
                spec,
                listen: local.display().to_string(),
                target: remote.into(),
                exposed: false,
                created: Instant::now(),
                socket: Some(local.clone()),
                rule_id: None,
                opened_by: Self::grant_token().unwrap_or_else(|| "person".into()),
            });
            id
        };
        self.save_open_forwards();
        self.note_owned("forward", &id, None);
        self.emit(
            "forward.opened",
            json!({"forward_id": id, "host_id": prof.id}),
        );
        self.tell_host(&prof.id);
        Ok(
            json!({"forward_id": id, "socket": local, "target": remote, "note": "private socket (0600 in a 0700 directory). A connection to it holds the remote daemon's full scope; prefer host.api with forward_id, which is narrowed to your scopes"}),
        )
    }
}
