//! Port and socket forwards.

use super::forward::Fwd;
use crate::remote::hosts::Conn;
use crate::remote::hosts::port;
use crate::remote::{forward, ssh};
use crate::runtime::CallResult;
use crate::runtime::Runtime;
use crate::runtime::err;
use crate::runtime::need;
use crate::sync::LockExt;
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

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
        let prof = self.host(need(p, "host_id")?)?;
        let reverse = match need(p, "direction")? {
            "local" => false,
            "reverse" => true,
            _ => return Err(err("invalid_params", "direction must be local or reverse")),
        };
        let expose = p["expose"].as_bool().unwrap_or(false);
        // Binding beyond loopback opens this machine to others: that is an approval, not a launch.
        if expose && !crate::access::current().has("approve") {
            return Err(err(
                "denied",
                "forward.open with expose:true needs the approve scope",
            ));
        }
        // A reverse forward hands the remote host a path to whatever this machine can reach: a
        // target other than this machine's loopback is the caller's to approve (EXT-05).
        let target_host = p["target_host"].as_str().unwrap_or("127.0.0.1");
        if reverse && !forward::is_loopback(target_host) && !crate::access::current().has("approve")
        {
            return Err(err(
                "denied",
                "a reverse forward to a target other than this machine's loopback needs the approve scope",
            ));
        }
        let req = forward::Req {
            reverse,
            listen_port: port(p, "listen_port")?,
            target_host: p["target_host"].as_str().unwrap_or("127.0.0.1").to_string(),
            target_port: port(p, "target_port")?,
            expose,
        };
        let (spec, listen, target) = forward::spec(&req).map_err(|e| err("invalid_params", e))?;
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
        let kind = if reverse { "reverse" } else { "local" };
        self.grant_kind_admit("forward")?;
        self.note_remote_activity("forward", "forward.open", &prof.id);
        {
            let f = self.rx().fwd.locked();
            if f.items.len() >= forward::MAX_FORWARDS {
                return Err(err("busy", "too many forwards"));
            }

            if f.items
                .iter()
                .any(|x| x.host_id == prof.id && x.kind == kind && x.listen == listen)
            {
                return Err(err(
                    "conflict",
                    format!("{listen} is already forwarded ({kind}) for this host"),
                ));
            }
        }
        if !reverse && std::net::TcpListener::bind(("127.0.0.1", req.listen_port)).is_err() {
            return Err(err(
                "port_in_use",
                format!("local port {} is already in use", req.listen_port),
            ));
        }
        let flag = if reverse { "-R" } else { "-L" };
        let mut cmd = crate::childenv::command(ssh::program());
        cmd.args(ssh::argv_forward(
            &prof,
            Some(&ctl),
            10,
            &["-O", "forward", flag, &spec],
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
        let id = {
            let mut f = self.rx().fwd.locked();
            f.next += 1;
            let id = format!("f{}", f.next);
            f.items.push(Fwd {
                id: id.clone(),
                host_id: prof.id.clone(),
                kind: if reverse { "reverse" } else { "local" },
                spec,
                listen: listen.clone(),
                target: target.clone(),
                exposed: expose,
                created: Instant::now(),
                socket: None,
            });
            id
        };
        self.note_owned("forward", &id, None);
        // Observation, not assumption: a local forward is checked by connecting to it.
        let observed = (!reverse).then(|| {
            std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], req.listen_port)),
                Duration::from_millis(500),
            )
            .is_ok()
        });
        self.emit(
            "forward.opened",
            json!({"forward_id": id, "host_id": prof.id}),
        );
        Ok(
            json!({"forward_id": id, "kind": kind, "listen": listen, "target": target, "exposed": expose,
            "listening_observed": observed,
            "note": if expose { "bound to all interfaces; anyone who can reach this machine can use it. Not verified secure." } else if reverse { "the listener is on the remote host's loopback; connections to it reach the target from this machine" } else { "the listener is on this machine's loopback only; the target is reached from the remote host" }}),
        )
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
            });
            id
        };
        self.note_owned("forward", &id, None);
        self.emit(
            "forward.opened",
            json!({"forward_id": id, "host_id": prof.id}),
        );
        Ok(
            json!({"forward_id": id, "socket": local, "target": remote, "note": "private socket (0600 in a 0700 directory). A connection to it holds the remote daemon's full scope; prefer host.api with forward_id, which is narrowed to your scopes"}),
        )
    }
}
