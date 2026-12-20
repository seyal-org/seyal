//! Port and socket forwards.

use super::forward::{Forwards, Fwd};
use super::profile::Profile;
use crate::proto::ErrorBody;
use crate::remote::hosts::Conn;
use crate::remote::hosts::port;
use crate::remote::hosts::try_connection;
use crate::remote::{forward, ssh};
use crate::runtime::CallResult;
use crate::runtime::Runtime;
use crate::runtime::err;
use crate::runtime::need;
use crate::sync::LockExt;
use serde_json::Value;
use serde_json::json;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::time::Instant;

fn forward_refused(stderr: &str) -> bool {
    // These messages require a definitive reply to this request from the mux server.
    stderr.lines().any(|line| {
        let line = line.strip_prefix("mux_client_forward: ").unwrap_or(line);
        line.starts_with("Master refused forwarding request:")
            || line.starts_with("forwarding request failed:")
    })
}

struct ForwardSlot<'a> {
    store: &'a Mutex<Forwards>,
    number: u64,
}

impl Drop for ForwardSlot<'_> {
    fn drop(&mut self) {
        self.store.locked().pending -= 1;
    }
}

impl Runtime {
    fn reserve_forward(&self) -> Result<ForwardSlot<'_>, ErrorBody> {
        let mut f = self.rx.fwd.locked();
        if f.items.len() + f.pending >= forward::MAX_FORWARDS {
            return Err(err("busy", "too many forwards"));
        }
        f.next = f
            .next
            .checked_add(1)
            .ok_or_else(|| err("busy", "no forward IDs remain"))?;
        f.pending += 1;
        Ok(ForwardSlot {
            store: &self.rx.fwd,
            number: f.next,
        })
    }

    /// A lost control reply can leave a forward installed. Track it unless its cancellation or
    /// the master's exit was confirmed so revoke, disconnect, and the user can still clean up.
    fn issue_forward(
        &self,
        profile: &Profile,
        ctl: &Path,
        fwd: Fwd,
    ) -> Result<Option<ErrorBody>, ErrorBody> {
        let mut cmd = crate::childenv::command(ssh::program());
        cmd.env("LC_ALL", "C");
        cmd.args(ssh::argv_forward(
            profile,
            Some(ctl),
            10,
            &["-O", "forward", fwd.flag(), &fwd.spec],
        ));
        let uncertainty = match crate::remote::run(cmd, None, Duration::from_secs(15)) {
            Ok(o) if o.status == Some(0) => None,
            Ok(o) if o.status == Some(255) && forward_refused(&o.stderr) => {
                return Err(err("forward_failed", o.stderr));
            }
            _ if Self::cancel_forward(profile, ctl, &fwd)
                || self.master_exited(&profile.id).unwrap_or(false) =>
            {
                if let Some(socket) = fwd.socket {
                    let _ = std::fs::remove_file(socket);
                }
                return Err(err(
                    "remote_failed",
                    "the SSH forward did not receive a reply",
                ));
            }
            _ => Some(err(
                "outcome_uncertain",
                format!("SSH did not confirm forward {}; check forward.list", fwd.id),
            )),
        };
        if let Some(socket) = &fwd.socket {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600));
        }
        let hosts = self.rx.hosts.locked();
        if hosts.stopping {
            return Err(err("shutting_down", "the runtime is shutting down"));
        }
        self.rx.fwd.locked().items.push(fwd);
        Ok(uncertainty)
    }

    pub(crate) fn forward_open(self: &Arc<Self>, p: &Value) -> CallResult {
        let host_id = need(p, "host_id")?;
        let lock = self.rx.connection_lock(host_id);
        let _events = self.defer_dispatch();
        let connection = try_connection(&lock)?;
        let prof = self.host(host_id)?;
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
        let req = forward::Req {
            reverse,
            listen_port: port(p, "listen_port")?,
            target_host: p["target_host"].as_str().unwrap_or("127.0.0.1").to_string(),
            target_port: port(p, "target_port")?,
            expose,
        };
        let (spec, listen, target) = forward::spec(&req).map_err(|e| err("invalid_params", e))?;
        let ctl = self
            .rx
            .ctl_path(&prof)
            .map_err(|e| err("internal", e))?
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    "forwards need managed_control on this host",
                )
            })?;
        if !matches!(
            self.rx.hosts.locked().conns.get(&prof.id),
            Some(Conn::Up(_))
        ) {
            return Err(err(
                "not_connected",
                "connect the host first (host.connect)",
            ));
        }
        let kind = if reverse { "reverse" } else { "local" };
        self.grant_kind_admit("forward")?;
        {
            let f = self.rx.fwd.locked();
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
        let slot = self.reserve_forward()?;
        let id = format!("f{}", slot.number);
        let uncertain = self.issue_forward(
            &prof,
            &ctl,
            Fwd {
                id: id.clone(),
                host_id: prof.id.clone(),
                kind,
                spec,
                listen: listen.clone(),
                target: target.clone(),
                exposed: expose,
                created: Instant::now(),
                socket: None,
            },
        )?;
        drop(slot);
        let owner = self.record_owned("forward", &id, None);
        drop(connection);
        if self.stop_if_grant_ended(owner) {
            return Err(err(
                "denied",
                "the grant ended while the forward was opening",
            ));
        }
        if let Some(error) = uncertain {
            return Err(error);
        }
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
            "note": if expose { "bound to all interfaces; anyone who can reach this machine can use it. Not verified secure." } else { "loopback only" }}),
        )
    }

    pub(crate) fn forward_socket(self: &Arc<Self>, p: &Value) -> CallResult {
        let host_id = need(p, "host_id")?;
        let lock = self.rx.connection_lock(host_id);
        let _events = self.defer_dispatch();
        let connection = try_connection(&lock)?;
        let prof = self.host(host_id)?;
        let remote = need(p, "remote_socket")?;
        if !forward::socket_ok(remote) {
            return Err(err(
                "invalid_params",
                "remote_socket must be a plain absolute path",
            ));
        }
        let ctl = self
            .rx
            .ctl_path(&prof)
            .map_err(|e| err("internal", e))?
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    "forwards need managed_control on this host",
                )
            })?;
        if !matches!(
            self.rx.hosts.locked().conns.get(&prof.id),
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
        let slot = self.reserve_forward()?;
        let id = format!("f{}", slot.number);
        let local = self
            .rx
            .ctl_dir()
            .map_err(|e| err("internal", e))?
            .join(format!("{id}.sock"));
        let spec = format!("{}:{remote}", local.display());
        let uncertain = self.issue_forward(
            &prof,
            &ctl,
            Fwd {
                id: id.clone(),
                host_id: prof.id.clone(),
                kind: "socket",
                spec,
                listen: local.display().to_string(),
                target: remote.into(),
                exposed: false,
                created: Instant::now(),
                socket: Some(local.clone()),
            },
        )?;
        drop(slot);
        let owner = self.record_owned("forward", &id, None);
        drop(connection);
        if self.stop_if_grant_ended(owner) {
            return Err(err(
                "denied",
                "the grant ended while the forward was opening",
            ));
        }
        if let Some(error) = uncertain {
            return Err(error);
        }
        self.emit(
            "forward.opened",
            json!({"forward_id": id, "host_id": prof.id}),
        );
        Ok(
            json!({"forward_id": id, "socket": local, "target": remote, "note": "private socket (0600 in a 0700 directory). A connection to it holds the remote daemon's full scope; prefer host.api with forward_id, which is narrowed to your scopes"}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::forward_refused;

    #[test]
    fn only_a_master_rejection_confirms_that_the_forward_was_refused() {
        for stderr in [
            "Master refused forwarding request: denied",
            "mux_client_forward: Master refused forwarding request: denied",
            "mux_client_forward: forwarding request failed: port already in use",
        ] {
            assert!(forward_refused(stderr));
        }
        assert!(!forward_refused(
            "mux_client_forward: read from master failed: Broken pipe"
        ));
        assert!(!forward_refused("muxclient: master forward request failed"));
    }
}
