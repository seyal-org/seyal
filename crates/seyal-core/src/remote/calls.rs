//! The host, token, port and copy action table.

use super::profile::MAX_PROFILES;
use super::profile::Profile;
use super::ssh::Fail;
use crate::remote::Output;
use crate::remote::hosts::Conn;
use crate::remote::hosts::dur;
use crate::remote::hosts::fail_err;
use crate::remote::ssh::Transport;
use crate::remote::{copy, ports, profile, ssh, version};
use crate::runtime::CallResult;
use crate::runtime::Runtime;
use crate::runtime::err;
use crate::runtime::need;
use crate::security::token;
use crate::sync::LockExt;
use serde_json::Value;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

/// Whether the current caller is admin-equivalent: every scope and no target or action limit.
pub(crate) fn holds_every_scope() -> bool {
    let c = crate::access::current();
    crate::access::ALL_SCOPES
        .iter()
        .all(|s| c.scopes.iter().any(|x| x == s))
        && c.sessions.is_none()
        && c.panes.is_none()
        && c.hosts.is_none()
        && c.actions.is_none()
}

impl Runtime {
    pub(crate) fn remote_ext_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        let connection = if matches!(
            m,
            "host.edit" | "host.remove" | "host.connect" | "host.disconnect" | "host.status"
        ) {
            Some(self.rx.connection_lock(need(&p, "host_id")?))
        } else {
            None
        };
        // Callbacks may re-enter a host action. Dispatch them after releasing the host lock.
        let _events = connection.as_ref().map(|_| self.defer_dispatch());
        let connection_guard = connection.as_ref().map(|lock| lock.locked());
        match m {
            "host.add" => {
                let mut prof = Profile {
                    id: String::new(),
                    label: String::new(),
                    host: String::new(),
                    user: None,
                    port: None,
                    identity_file: None,
                    proxy_jump: None,
                    forward_agent: false,
                    keepalive_secs: Some(15),
                    managed_control: true,
                };
                profile::patch(&mut prof, &p).map_err(|e| err("invalid_params", e))?;
                let mut h = self.rx.hosts.locked();
                if h.profiles.len() >= MAX_PROFILES {
                    return Err(err("busy", "too many host profiles"));
                }
                if h.profiles.iter().any(|x| x.label == prof.label) {
                    return Err(err(
                        "conflict",
                        format!("label {} is already used", prof.label),
                    ));
                }
                // An id is a grant target. Use a fresh identity independent of the saved list,
                // so deleting a profile cannot make its old id available after a restart.
                prof.id = format!(
                    "h{}",
                    token::random_hex(16).map_err(|e| err("internal", e.to_string()))?
                );
                if h.profiles.iter().any(|p| p.id == prof.id) {
                    return Err(err("conflict", "generated host id is already in use"));
                }
                h.profiles.push(prof.clone());
                self.rx.save_hosts(&h);
                drop(h);
                self.emit("host.added", json!({"host_id": prof.id}));
                let mut v = self.host_view(&prof);
                if prof.forward_agent {
                    v["warning"] = json!(
                        "agent forwarding lets this host's root users use your keys while connected"
                    );
                }
                Ok(v)
            }
            "host.edit" => {
                let old = self.host(need(&p, "host_id")?)?;
                let mut new = old.clone();
                profile::patch(&mut new, &p).map_err(|e| err("invalid_params", e))?;
                let dropped = {
                    let mut h = self.rx.hosts.locked();
                    if h.profiles
                        .iter()
                        .any(|x| x.label == new.label && x.id != new.id)
                    {
                        return Err(err(
                            "conflict",
                            format!("label {} is already used", new.label),
                        ));
                    }
                    if let Some(x) = h.profiles.iter_mut().find(|x| x.id == new.id) {
                        *x = new.clone();
                    }
                    let dropped = if profile::connection_changed(&old, &new) {
                        let was_up = matches!(h.conns.remove(&old.id), Some(Conn::Up(_)));
                        was_up || h.masters.contains_key(&old.id)
                    } else {
                        false
                    };
                    self.rx.save_hosts(&h);
                    dropped
                };
                if dropped {
                    self.disconnect(&old);
                }
                self.emit("host.edited", json!({"host_id": new.id}));
                let mut v = self.host_view(&new);
                v["disconnected_for_edit"] = json!(dropped);
                Ok(v)
            }
            "host.remove" => {
                let prof = self.host(need(&p, "host_id")?)?;
                self.disconnect(&prof);
                let mut h = self.rx.hosts.locked();
                h.profiles.retain(|x| x.id != prof.id);
                h.conns.remove(&prof.id);
                self.rx.save_hosts(&h);
                Ok(Value::Null)
            }
            "host.list" => {
                let ps = self.rx.hosts.locked().profiles.clone();
                Ok(json!(
                    ps.iter().map(|x| self.host_view(x)).collect::<Vec<_>>()
                ))
            }
            "host.connect" => {
                let prof = self.host(need(&p, "host_id")?)?;
                self.guard_blocked(&prof.id, p["force"].as_bool().unwrap_or(false))?;
                let to = dur(&p, 20_000);
                if prof.managed_control && self.master_alive(&prof) {
                    self.set_conn(&prof.id, Conn::Up(Instant::now()));
                    return Ok(self.host_view(&prof));
                }
                self.grant_kind_admit("host")?;
                let result = if prof.managed_control {
                    let master =
                        token::random_hex(16).map_err(|e| err("internal", e.to_string()))?;
                    self.rx.hosts.locked().masters.remove(&prof.id);
                    self.start_master(&prof, to).map(|()| Some(master))
                } else {
                    // Unmanaged: no shared connection; this is only a link test.
                    let t = self.transport(&prof, to.as_secs())?;
                    match t.run("true", None, to) {
                        Ok(o) if o.status == Some(0) => Ok(None),
                        Ok(o) => Err((ssh::classify(&o.stderr), o.stderr)),
                        Err(e) => Err((Fail::Timeout, e)),
                    }
                };
                match result {
                    Ok(master) => {
                        let owner = if let Some(master) = master {
                            self.publish_master(&prof.id, &master);
                            self.record_owned("host", &prof.id, Some(master))
                        } else {
                            self.set_conn(&prof.id, Conn::Up(Instant::now()));
                            None
                        };
                        self.emit(
                            "host.state",
                            json!({"host_id": prof.id, "state": "connected"}),
                        );
                        let mut v = self.host_view(&prof);
                        // Revocation cleanup may need this same host lock. A concurrently revoked
                        // grant either saw the ownership record or is caught by this recheck.
                        drop(connection_guard);
                        if self.stop_if_grant_ended(owner) {
                            return Err(err(
                                "denied",
                                "the grant ended while the host was connecting",
                            ));
                        }
                        if prof.forward_agent {
                            v["warning"] = json!("agent forwarding is on for this host");
                        }
                        Ok(v)
                    }
                    Err((f, msg)) => {
                        self.note_fail(&prof.id, f, &msg);
                        Err(fail_err(f, &msg))
                    }
                }
            }
            "host.disconnect" => {
                let prof = self.host(need(&p, "host_id")?)?;
                self.disconnect(&prof);
                Ok(self.host_view(&prof))
            }
            "host.status" => {
                let prof = self.host(need(&p, "host_id")?)?;
                let was_up = matches!(
                    self.rx.hosts.locked().conns.get(&prof.id),
                    Some(Conn::Up(_))
                );
                if prof.managed_control && was_up && !self.master_alive(&prof) {
                    self.rx.hosts.locked().masters.remove(&prof.id);
                    // The connection died under us: forwards are gone with it; close our records.
                    self.drop_forwards(&prof.id, None);
                    // A connection that was up and is gone is a lost transport, not a clean
                    // disconnect: it stays a typed failure (`connection_dropped`) until the
                    // person reconnects, so a client cannot show it as merely saved.
                    self.note_fail(&prof.id, Fail::Dropped, "the managed connection ended");
                }
                Ok(self.host_view(&prof))
            }
            "host.exec" => {
                let prof = self.host(need(&p, "host_id")?)?;
                self.guard_blocked(&prof.id, p["force"].as_bool().unwrap_or(false))?;
                let (o, key) = self.run_op(&prof, &p, need(&p, "command")?, dur(&p, 30_000))?;
                Ok(
                    json!({"status": o.status, "stdout": String::from_utf8_lossy(&o.stdout), "stderr": o.stderr, "operation_key": key}),
                )
            }
            "host.check" => self.host_check(&p),
            "host.api" => self.host_api(&p),
            "host.ports" => {
                let prof = self.host(need(&p, "host_id")?)?;
                self.guard_blocked(&prof.id, p["force"].as_bool().unwrap_or(false))?;
                let o = self.host_run(&prof, ports::DISCOVER_CMD, None, dur(&p, 15_000))?;
                Self::ports_result(&o)
            }
            "port.discover" => {
                let o = ssh::LocalTransport
                    .run(ports::DISCOVER_CMD, None, Duration::from_secs(15))
                    .map_err(|e| err("remote_failed", e))?;
                Self::ports_result(&o)
            }
            "forward.open" => self.forward_open(&p),
            "forward.socket" => self.forward_socket(&p),
            "forward.list" => {
                let f = self.rx.fwd.locked();
                let want = p["host_id"].as_str();
                Ok(json!(
                    f.items
                        .iter()
                        .filter(|x| want.is_none_or(|w| x.host_id == w))
                        .map(|x| {
                            let mut v = x.view();
                            // The path of a socket forward reaches the remote daemon at full scope:
                            // only a caller that holds every scope sees it (see forward.socket).
                            if x.socket.is_some() && !holds_every_scope() {
                                v["socket"] = Value::Null;
                                v["listen"] = json!("withheld: use host.api with this forward_id");
                            }
                            v
                        })
                        .collect::<Vec<_>>()
                ))
            }
            "forward.close" => {
                let id = need(&p, "forward_id")?;
                let x = {
                    let mut f = self.rx.fwd.locked();
                    let i = f
                        .items
                        .iter()
                        .position(|x| x.id == id)
                        .ok_or_else(|| err("not_found", format!("no forward {id}")))?;
                    f.items.remove(i)
                };
                let prof = self.host(&x.host_id)?;
                if let Ok(Some(c)) = self.rx.ctl_path(&prof) {
                    let mut cmd = crate::childenv::command(ssh::program());
                    cmd.args(ssh::argv_forward(
                        &prof,
                        Some(&c),
                        5,
                        &["-O", "cancel", x.flag(), &x.spec],
                    ));
                    let _ = crate::remote::run(cmd, None, Duration::from_secs(8));
                }
                if let Some(s) = &x.socket {
                    let _ = std::fs::remove_file(s);
                }
                self.emit(
                    "forward.closed",
                    json!({"forward_id": x.id, "host_id": x.host_id, "reason": "closed"}),
                );
                Ok(Value::Null)
            }
            "host.copy_to" | "host.copy_from" => {
                let prof = self.host(need(&p, "host_id")?)?;
                self.guard_blocked(&prof.id, p["force"].as_bool().unwrap_or(false))?;
                let to = dur(&p, 120_000);
                let t = self.transport(&prof, 20)?;
                let o = copy::Opts {
                    overwrite: p["overwrite"].as_bool().unwrap_or(false),
                    max_bytes: p["max_bytes"].as_u64(),
                    timeout: to,
                };
                let local = need(&p, "local_path")?;
                // Local side confined to authorized roots: an upload reads, a download writes.
                // Opened below the root without following links, so a swap after the check cannot
                // lead outside; the transfer then works on that open file.
                let r = if m == "host.copy_to" {
                    let f = self.open_read(local)?;
                    copy::upload_file(&t, f, need(&p, "remote_path")?, &o)
                } else {
                    let local = self.authorize_write(Path::new(local))?;
                    let parent_path = local
                        .parent()
                        .ok_or_else(|| err("invalid_params", "local_path must name a file"))?;
                    let parent = self.hold_write_parent(parent_path)?;
                    let target = local
                        .file_name()
                        .ok_or_else(|| err("invalid_params", "local_path must name a file"))?
                        .to_string_lossy()
                        .into_owned();
                    let part_path = copy::part_path(&local);
                    let part_os = part_path
                        .file_name()
                        .ok_or_else(|| err("invalid_params", "local_path must name a file"))?;
                    let part = self.open_write_held(
                        &parent,
                        parent_path,
                        part_os,
                        crate::roots::Create::AppendRead,
                    )?;
                    use std::os::unix::fs::MetadataExt;
                    let meta = part.metadata().map_err(|e| err("io", e.to_string()))?;
                    let identity = (meta.dev(), meta.ino());
                    let part_name = part_os.to_string_lossy().into_owned();
                    let parent_for_exists = &parent;
                    let exists = || {
                        rustix::fs::statat(
                            parent_for_exists,
                            target.as_str(),
                            rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
                        )
                        .is_ok()
                    };
                    let discard = || self.unlink_held(&parent, &part_name, identity);
                    let finish = |_: &std::path::Path, _: &std::path::Path| {
                        self.publish_held(&parent, &part_name, &target, identity, o.overwrite)
                            .map_err(|e| std::io::Error::other(e.message))
                    };
                    let ops = copy::DownloadOps {
                        exists: &exists,
                        discard: &discard,
                        finish: &finish,
                    };
                    copy::download_with_ops(&t, need(&p, "remote_path")?, &local, part, &o, &ops)
                        .map_err(|e| e.to_string())
                };
                r.map_err(|e| {
                    let f = ssh::classify(&e);
                    if matches!(f, Fail::Auth | Fail::HostKey) {
                        self.note_fail(&prof.id, f, &e);
                        fail_err(f, &e)
                    } else {
                        err("copy_failed", e)
                    }
                })
            }
            "core.hello" => {
                // Typed and strict: a missing or ill-typed field is `invalid_params`, never a default.
                let hello = seyal_protocol::Hello::from_params(&p)?;
                let v = seyal_protocol::version::negotiate(&version::OFFER, &hello)
                    .map_err(|e| err(e.code.as_str(), e.message))?;
                let mut info = version::info();
                info["negotiated"] = json!(v);
                Ok(info)
            }
            "core.auth" => {
                // Present a grant: checked, and a single-use one consumed, in one locked step.
                let g = self
                    .tokens()
                    .present(need(&p, "token")?, p["subject"].as_str())
                    .map_err(|(c, m)| err(&c, m))?;
                Ok(g.view())
            }
            "token.issue" => {
                let strs = |k: &str| -> Option<Vec<String>> {
                    p[k].as_array().map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                };
                let mut scopes = strs("scopes").unwrap_or_default();
                let ttl = p["ttl_secs"].as_u64().unwrap_or(0);
                let mut extras = token::Extras {
                    single_use: p["single_use"].as_bool().unwrap_or(false),
                    ..Default::default()
                };
                if let Some(name) = p["profile"].as_str() {
                    let prof = crate::profiles::find(name)
                        .ok_or_else(|| err("invalid_params", format!("no profile {name}")))?;
                    if scopes.is_empty() {
                        scopes = prof.scopes.iter().map(|s| s.to_string()).collect();
                    }
                    if let Some(s) = scopes.iter().find(|s| !prof.scopes.contains(&s.as_str())) {
                        return Err(err(
                            "denied",
                            format!("scope {s} is outside the {name} profile"),
                        ));
                    }
                    if ttl > prof.max_ttl_secs {
                        return Err(err(
                            "invalid_params",
                            format!("ttl_secs over the {name} profile's {} s", prof.max_ttl_secs),
                        ));
                    }
                    let named_hosts = strs("hosts").is_some_and(|h| !h.is_empty());
                    if named_hosts && name != "mcp" {
                        return Err(err(
                            "invalid_params",
                            format!("the {name} profile never reaches remote hosts"),
                        ));
                    }
                    if prof.needs_targets
                        && !strs("sessions").is_some_and(|v| v.iter().any(|x| !x.is_empty()))
                        && !strs("panes").is_some_and(|v| v.iter().any(|x| !x.is_empty()))
                    {
                        return Err(err(
                            "invalid_params",
                            format!(
                                "the {name} profile needs sessions or panes: name what it may reach"
                            ),
                        ));
                    }
                    let clipboard = strs("clipboard").unwrap_or_default();
                    if clipboard.iter().any(|d| d != "read" && d != "write") {
                        return Err(err("invalid_params", "clipboard lists read and/or write"));
                    }
                    if !clipboard.is_empty() && name != "mcp" {
                        return Err(err(
                            "invalid_params",
                            format!("the {name} profile never reaches the clipboard"),
                        ));
                    }
                    let mut actions = prof.actions_for(named_hosts);
                    // Only the profile's scopes' actions: an explicit narrower scope list shrinks it.
                    actions.retain(|a| {
                        a == crate::access::DYNAMIC
                            || self.action_scope(a).is_some_and(|sc| {
                                scopes.contains(&sc)
                                    || (sc == "task" && scopes.iter().any(|x| x == "control"))
                            })
                    });
                    // Clipboard directions are an explicit extra, shown in the preview and digest.
                    if !clipboard.is_empty() {
                        actions.push("clipboard.request".into());
                        if clipboard.iter().any(|d| d == "write") {
                            actions.push("clipboard.write".into());
                        }
                        for d in &clipboard {
                            actions.push(format!("clipboard.request:{d}"));
                        }
                        actions.sort();
                        actions.dedup();
                    }
                    // Review before saving: without `confirm` nothing is issued, and `confirm` must
                    // carry the digest of what was shown (scopes, targets, lifetime, actions).
                    let digest = {
                        let basis = json!([
                            name,
                            &scopes,
                            &actions,
                            ttl,
                            p["sessions"],
                            p["panes"],
                            p["hosts"],
                            p["subject"],
                            p["single_use"],
                            p["kind"],
                            p["label"],
                            &clipboard
                        ]);
                        token::hash(&basis.to_string())
                    };
                    if p["confirm"] != true {
                        return Ok(
                            json!({"saved": false, "profile": prof.view(false), "scopes": scopes,
                            "actions": actions, "ttl_secs": ttl, "digest": digest,
                            "single_use": p["single_use"], "kind": p["kind"], "label": p["label"], "subject": p["subject"],
                            "sessions": p["sessions"], "panes": p["panes"], "hosts": p["hosts"],
                            "dynamic": "@dynamic admits actions plugins or extensions register later (by scope)",
                            "note": "nothing was issued; repeat with confirm:true and this digest to grant exactly this"}),
                        );
                    }
                    if p["digest"].as_str() != Some(digest.as_str()) {
                        return Err(err(
                            "invalid_params",
                            "confirm needs the digest of the preview you reviewed (the grant changed or none was given)",
                        ));
                    }
                    extras.profile = Some(name.to_string());
                    extras.actions = Some(actions);
                }
                let (id, secret) = self
                    .tokens()
                    .issue_with(
                        need(&p, "label")?,
                        need(&p, "kind")?,
                        need(&p, "subject")?,
                        scopes,
                        (strs("sessions"), strs("panes"), strs("hosts")),
                        ttl,
                        extras,
                    )
                    .map_err(|(c, m)| err(&c, m))?;
                self.emit("token.issued", json!({"token_id": id}));
                Ok(
                    json!({"saved": true, "token_id": id, "token": secret, "note": "shown once; only its hash is stored"}),
                )
            }
            "token.list" => Ok(json!(
                self.tokens()
                    .items
                    .iter()
                    .map(|g| g.view())
                    .collect::<Vec<_>>()
            )),
            "token.revoke" => {
                let id = need(&p, "token_id")?;
                if !self.tokens().revoke(id) {
                    return Err(err("not_found", format!("no token {id}")));
                }
                let stopped = self.stop_work_of(&[id.to_string()]);
                let persisted = self.tokens().durable();
                self.emit("token.revoked", json!({"token_id": id, "stopped": stopped}));
                // `persisted: false`: revoked now, but the disk still lists it as valid, so a
                // restart before the next good save would bring it back. The save is retried every
                // 5 s and at shutdown; until it succeeds, treat the token as possibly valid after
                // a restart (docs/security.md, residual risk).
                let mut out = json!({"revoked": id, "stopped": stopped, "persisted": persisted});
                if !persisted {
                    out["warning"] = json!(
                        "revoked in memory only; the save is retried every 5 s and at shutdown, and a restart before it succeeds can bring the token back"
                    );
                }
                Ok(out)
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    /// Whether a token is still valid (not revoked, not expired).
    pub(crate) fn token_active(&self, id: &str) -> bool {
        let at = token::now();
        self.tokens().items.iter().any(|g| {
            g.id == id
                && g.active(at)
                && g.policy_revision
                    .is_none_or(|r| r == crate::policy::POLICY_REVISION)
        })
    }

    pub(crate) fn ports_result(o: &Output) -> CallResult {
        if o.status != Some(0) {
            return Err(err(
                "remote_failed",
                if o.stderr.is_empty() {
                    "port listing failed".into()
                } else {
                    o.stderr.clone()
                },
            ));
        }
        match ports::parse(&String::from_utf8_lossy(&o.stdout)) {
            Some(ports::Discovery::Ports(v)) => Ok(
                json!({"supported": true, "ports": v.iter().map(|l| l.json()).collect::<Vec<_>>()}),
            ),
            Some(ports::Discovery::Unsupported) => Ok(
                json!({"supported": false, "ports": [], "reason": "neither ss nor lsof is installed"}),
            ),
            None => Err(err("remote_failed", "unrecognised port listing")),
        }
    }
}
