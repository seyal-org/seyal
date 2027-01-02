//! The host, token, port and copy action table.

use super::profile::MAX_PROFILES;
use super::profile::Profile;
use super::ssh::Fail;
use crate::remote::Output;
use crate::remote::cancel::Attempt;
use crate::remote::hosts::Conn;
use crate::remote::hosts::dur;
use crate::remote::hosts::exit_master;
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

/// Whether the current caller is admin-equivalent: every scope and no target or action limit.
pub(crate) fn holds_every_scope() -> bool {
    crate::access::acts_for_person(&crate::access::current())
}

/// A scoped grant must not reconfigure a host's identity or label through `host.edit` (CONN-004):
/// changing the environment/label, or repointing host/user/port/proxy/agent-forwarding, would
/// strip a protected label or aim the host at another machine and so escape the protected-target
/// gate that otherwise refuses the grant. Only a person (or an admin-equivalent caller) may change
/// these; a grant may still edit benign fields (tags, favorite, keepalive).
fn reject_grant_host_reconfig(old: &Profile, new: &Profile) -> Result<(), crate::proto::ErrorBody> {
    if crate::access::current().is_grant() {
        // Compare the resulting profile field-by-field, not the raw params. A locked field sent
        // as JSON null clears its value in `patch` (e.g. environment -> None strips a protected
        // label; proxy_jump/user -> None repoints the connection), which a "key present and
        // non-null" check would wave through. Only a field whose value actually changed is a
        // reconfiguration; echoing a locked field back unchanged stays allowed.
        let mut touched: Vec<&str> = Vec::new();
        if new.host != old.host {
            touched.push("host");
        }
        if new.user != old.user {
            touched.push("user");
        }
        if new.port != old.port {
            touched.push("port");
        }
        if new.ssh_alias != old.ssh_alias {
            touched.push("ssh_alias");
        }
        if new.proxy_jump != old.proxy_jump {
            touched.push("proxy_jump");
        }
        if new.environment != old.environment {
            touched.push("environment");
        }
        if new.group != old.group {
            touched.push("group");
        }
        if !touched.is_empty() {
            return Err(err(
                "denied",
                format!(
                    "a grant cannot change host connection or label fields ({}); a person must",
                    touched.join(", ")
                ),
            ));
        }
    }
    Ok(())
}

/// What `remote.open_session` asks of a grant besides the gate: one issued for that single action,
/// naming this saved host and this pane. `token.list` asks the same.
pub(crate) fn opens_saved_host(grant: &token::Grant, host_id: &str, pane: &str) -> bool {
    let holds = |list: &Option<Vec<String>>, one: &str| {
        list.as_ref().is_some_and(|l| l.iter().any(|x| x == one))
    };
    grant.authenticatable(token::now())
        && grant.profile.is_none()
        && grant.policy_revision == Some(crate::policy::POLICY_REVISION)
        && grant.origin == Some(token::Origin::User)
        && grant
            .actions
            .as_ref()
            .is_some_and(|a| a.len() == 1 && a[0] == "remote.open_session")
        && grant.scopes.iter().any(|scope| scope == "read")
        && grant.scopes.iter().any(|scope| scope == "control")
        && holds(&grant.hosts, host_id)
        && holds(&grant.panes, pane)
}

impl Runtime {
    /// The host, token, port and copy actions; a remote action writes its one record of remote
    /// activity (`remote::audit`) when it finishes.
    pub(crate) fn remote_ext_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        if !super::audit::recorded_call(m, &p) {
            return self.remote_ext_dispatch(m, p);
        }
        let host = self.audit_host(m, &p);
        let r = self.remote_ext_dispatch(m, p.clone());
        self.audit_remote(m, &p, host, &r);
        r
    }

    fn remote_ext_dispatch(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "activity.remote_list" => self.activity_remote_list(&p),
            "activity.remote_export" => self.activity_remote_export(&p),
            "remote.open_session" => self.remote_open_session(p),
            "remote.open_typed" => self.remote_open_typed(p),
            "remote.reopen_session" => self.remote_reopen_session(p),
            "host.known_hosts_path" => self.host_known_hosts_path(p),
            "host.read_address" => self.host_read_address(p),
            "host.rename_group" => self.host_rename_group(p),
            "connections.show" => self.connections_show(p),
            "host.typed_list" => self.host_typed_list(p),
            "host.typed_remove" => self.host_typed_remove(p),
            "host.import_ssh_config" => self.host_import_ssh_config(p),
            "host.export_ssh_config" => self.host_export_ssh_config(p),
            "host.install_key" => self.host_install_key(p),
            m if m.starts_with("sshkey.") => self.sshkey_call(m, p),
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
                    uid: token::random_hex(8).map_err(|e| err("internal", e.to_string()))?,
                    extra: Default::default(),
                    ssh_alias: None,
                    source: None,
                    ..Profile::default()
                };
                profile::patch(&mut prof, &p).map_err(|e| err("invalid_params", e))?;
                let mut h = self.rx().edit_hosts()?;
                self.apply_saved_host_history(None, Some(&mut prof))?;
                if h.profiles.len() >= MAX_PROFILES {
                    return Err(err("busy", "too many host profiles"));
                }
                if h.profiles.iter().any(|x| x.label == prof.label) {
                    return Err(err(
                        "conflict",
                        format!("label {} is already used", prof.label),
                    ));
                }
                h.next = h
                    .next
                    .checked_add(1)
                    .ok_or_else(|| err("invalid_state", "no host id is left to give"))?;
                prof.id = format!("h{}", h.next);
                h.profiles.push(prof.clone());
                self.rx().save_hosts(&h);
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
                let id = need(&p, "host_id")?;
                // Read, patched, checked and written under one lock: a check against an earlier
                // copy would let a whole-profile write put back what someone else just changed.
                let (old, new, dropped, close_only) = {
                    let mut h = self.rx().edit_hosts()?;
                    if h.closing.contains(id) {
                        return Err(err(
                            "busy",
                            "The previous connection is closing. Try this host again shortly.",
                        ));
                    }
                    let at = h
                        .profiles
                        .iter()
                        .position(|x| x.id == id)
                        .ok_or_else(|| err("not_found", format!("no host {id}")))?;
                    let old = h.profiles[at].clone();
                    let mut new = old.clone();
                    profile::patch(&mut new, &p).map_err(|e| err("invalid_params", e))?;
                    self.apply_saved_host_history(Some(&old), Some(&mut new))?;
                    reject_grant_host_reconfig(&old, &new)?;
                    if h.profiles
                        .iter()
                        .any(|x| x.label == new.label && x.id != new.id)
                    {
                        return Err(err(
                            "conflict",
                            format!("label {} is already used", new.label),
                        ));
                    }
                    h.profiles[at] = new.clone();
                    // Cancel in-flight connects and reserve the old socket before publishing
                    // the new route. Other hosts and unrelated edits can proceed during teardown.
                    let changed = profile::connection_changed(&old, &new);
                    let dropped = changed && matches!(h.conns.get(id), Some(Conn::Up(_)));
                    let close_only =
                        changed && matches!(h.conns.get(id), Some(Conn::Failed { .. }));
                    if changed {
                        h.cancel_connects(id);
                    }
                    if dropped || close_only {
                        h.closing.insert(id.to_owned());
                    }
                    if dropped {
                        h.conns.insert(id.to_owned(), Conn::Down);
                    }
                    self.rx().save_hosts(&h);
                    (old, new, dropped, close_only)
                };
                if dropped || close_only {
                    let rt = Arc::clone(self);
                    self.after_saved_host_edit(move || {
                        rt.close_master(&old);
                        if dropped {
                            rt.emit(
                                "host.state",
                                json!({"host_id":old.id,"state":"disconnected"}),
                            );
                        }
                        rt.rx().hosts.locked().closing.remove(&old.id);
                    });
                }
                let mut v = self.host_view(&new);
                v["disconnected_for_edit"] = json!(dropped);
                if dropped || close_only {
                    v["forwards_open"] = json!(0);
                }
                Ok(v)
            }
            "host.remove" => {
                let prof = self.host(need(&p, "host_id")?)?;
                let (removed_id, removed_label) = (prof.id.clone(), prof.label.clone());
                self.apply_saved_host_history(Some(&prof), None)?;
                let mut h = self.rx().edit_hosts()?;
                h.profiles.retain(|x| x.id != prof.id);
                h.cancel_connects(&prof.id);
                h.conns.remove(&prof.id);
                self.rx().save_hosts(&h);
                drop(h);
                self.forget_ends(&prof.id);
                let rt = Arc::clone(self);
                self.after_saved_host_edit(move || {
                    rt.close_master(&prof);
                    rt.emit(
                        "host.state",
                        json!({"host_id":prof.id,"state":"disconnected"}),
                    );
                });
                // Says what was removed, so a client can name it in its Undo notice.
                Ok(json!({"host_id": removed_id, "label": removed_label}))
            }
            "connections.environments" => Ok(self.environments_view()),
            "host.list" => {
                let filter = profile::ListFilter::parse(p)?;
                let ps = self.rx().hosts.locked().profiles.clone();
                Ok(json!(
                    ps.iter()
                        .filter(|x| filter.keeps(x))
                        .map(|x| self.host_view(x))
                        .collect::<Vec<_>>()
                ))
            }
            "host.connect" => {
                let id = self.host(need(&p, "host_id")?)?.id;
                // Before the host is read: a later edit, disconnect or removal cancels this.
                let attempt = Attempt::begin(self, &id)?;
                let prof = self.host(&id)?;
                self.guard_blocked(&prof.id, p["force"].as_bool().unwrap_or(false))?;
                let to = dur(&p, 20_000);
                let stop = || attempt.cancelled();
                let master = if prof.managed_control {
                    self.check_master(&prof, &stop)
                } else {
                    Some(false)
                };
                if attempt.cancelled() {
                    return Err(attempt.abandon(&prof));
                }
                match master {
                    Some(true) => {
                        if !attempt.mark_up() {
                            return Err(attempt.abandon(&prof));
                        }
                        self.tell_host(&prof.id);
                        let mut v = self.host_view(&prof);
                        v["forwards"] = json!(self.auto_start_forwards(&prof, &stop));
                        if attempt.cancelled() {
                            return Err(attempt.abandon(&prof));
                        }
                        return Ok(v);
                    }
                    Some(false) => {}
                    None => {
                        return Err(err(
                            "unavailable",
                            "the SSH control connection did not answer its check; retry Connect",
                        ));
                    }
                }
                self.grant_kind_admit("host")?;
                // A reconnect makes a fresh managed connection; any forward records from an earlier
                // one are stale (their master is gone). Clear them so auto-start rules reopen
                // instead of being skipped as if still open, and the listing shows no dead forwards
                // (CONN-005). The old master is gone, so nothing is cancelled on the remote side.
                if prof.managed_control {
                    self.drop_forwards(&prof.id, None);
                }
                self.note_remote_activity("connection", m, &prof.id);
                let r = if prof.managed_control {
                    let r = self.start_master(&prof, to, &stop);
                    // The grant that brought the connection up owns it (revoking it disconnects).
                    if r.is_ok() && !attempt.cancelled() {
                        self.note_owned("host", &prof.id, None);
                    }
                    r
                } else {
                    // Unmanaged: no shared connection; this is only a sign-in test, and it runs
                    // no remote command (#446).
                    self.link_test(&prof, to, &stop)
                };
                if attempt.cancelled() {
                    return Err(attempt.abandon(&prof));
                }
                match r {
                    Ok(()) => {
                        if !attempt.mark_up() {
                            return Err(attempt.abandon(&prof));
                        }
                        self.tell_host(&prof.id);
                        self.emit(
                            "host.state",
                            json!({"host_id": prof.id, "state": "connected"}),
                        );
                        let mut v = self.host_view(&prof);
                        if prof.forward_agent {
                            v["warning"] = json!("agent forwarding is on for this host");
                        }
                        // CONN-005: the host's auto-start forward rules open with an explicit
                        // connect only (over the managed connection).
                        if prof.managed_control {
                            v["forwards"] = json!(self.auto_start_forwards(&prof, &stop));
                        }
                        if attempt.cancelled() {
                            return Err(attempt.abandon(&prof));
                        }
                        Ok(v)
                    }
                    Err((f, msg)) => {
                        if !attempt.mark_failed(f, &msg) {
                            return Err(attempt.abandon(&prof));
                        }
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
                if prof.managed_control {
                    // A connection that was up and is gone is a lost transport, not a clean
                    // disconnect: it stays a typed failure (`connection_dropped`) until the
                    // person reconnects, so a client cannot show it as merely saved.
                    self.drop_if_gone(&prof);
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
                // A probe never asks to forward the user's agent, whatever the profile says.
                let prof = Profile {
                    forward_agent: false,
                    ..self.host(need(&p, "host_id")?)?
                };
                self.guard_blocked(&prof.id, p["force"].as_bool().unwrap_or(false))?;
                // census: host.ports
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
            "forward.rule_add"
            | "forward.rule_edit"
            | "forward.rule_remove"
            | "forward.rule_list" => self.forward_rules_call(m, p),
            "forward.socket" => self.forward_socket(&p),
            "forward.list" => {
                let f = self.rx().fwd.locked();
                let want = p["host_id"].as_str();
                let mut out: Vec<Value> = f
                    .items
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
                    .collect();
                // CONN-009: a forward pane of `kube.port_forward` is listed beside the ssh ones,
                // from its pane's launch record, when no host is asked for.
                if want.is_none() {
                    out.extend(self.kube_forward_views());
                }
                // CONN-005: what ended or failed lately, newest first, only when asked.
                if p["include_ended"].as_bool().unwrap_or(false) {
                    out.extend(
                        f.ended
                            .iter()
                            .rev()
                            .filter(|e| want.is_none_or(|w| e.view["host_id"] == w))
                            .map(|e| e.view.clone()),
                    );
                }
                Ok(json!(out))
            }
            "forward.close" => {
                let id = need(&p, "forward_id")?;
                if id.starts_with("kube:") {
                    return self.kube_forward_close(id);
                }
                let x = {
                    let mut f = self.rx().fwd.locked();
                    let i = f
                        .items
                        .iter()
                        .position(|x| x.id == id)
                        .ok_or_else(|| err("not_found", format!("no forward {id}")))?;
                    f.items.remove(i)
                };
                let prof = self.host(&x.host_id)?;
                self.end_forward(x, Some(&prof), "closed");
                Ok(Value::Null)
            }
            "host.copy_to" | "host.copy_from" => {
                let prof = self.host(need(&p, "host_id")?)?;
                self.guard_blocked(&prof.id, p["force"].as_bool().unwrap_or(false))?;
                let to = dur(&p, 120_000);
                // census: host.copy_to, host.copy_from
                let t = self.transport(&prof, 20)?;
                if m == "host.copy_from" && p["local_path"].is_null() && p["folder"].is_null() {
                    return Err(err("invalid_params", "give local_path or folder"));
                }
                let tid = p["transfer_id"].as_str().map(str::to_owned);
                if let Some(t) = &tid
                    && (t.is_empty()
                        || t.len() > 64
                        || !t
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                {
                    return Err(err(
                        "invalid_params",
                        "transfer_id is 1..64 letters, digits, - or _",
                    ));
                }
                let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                if let Some(t) = &tid {
                    let mut all = self
                        .rx()
                        .transfers
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if all.len() >= 16 || all.contains_key(t) {
                        return Err(err(
                            "busy",
                            "that transfer id is in use, or too many transfers run",
                        ));
                    }
                    all.insert(t.clone(), (prof.id.clone(), stop.clone()));
                }
                let _end = TransferEnd(self, tid.clone());
                let host_id = prof.id.clone();
                let last = std::sync::Mutex::new(std::time::Instant::now());
                let report = |done: u64, total: u64| {
                    let Some(t) = &tid else { return };
                    let mut at = last.lock().unwrap_or_else(|e| e.into_inner());
                    if done < total && at.elapsed() < Duration::from_millis(250) {
                        return;
                    }
                    *at = std::time::Instant::now();
                    self.emit(
                        "host.transfer",
                        json!({"transfer_id": t, "host_id": host_id, "action": m, "bytes": done, "total": total}),
                    );
                };
                let o = copy::Opts {
                    overwrite: p["overwrite"].as_bool().unwrap_or(false),
                    limit: self.setting_u64("remote.transfer_max_bytes", copy::MAX_FILE),
                    cancel: Some(&*stop),
                    progress: Some(&report),
                    max_bytes: p["max_bytes"].as_u64(),
                    timeout: to,
                };
                let folder_target;
                let local = match p["local_path"].as_str() {
                    Some(l) => l,
                    None if m == "host.copy_from" && p["folder"].as_str().is_some() => {
                        // A folder to save into: the file keeps the name it has on the host.
                        let name = need(&p, "remote_path")?
                            .rsplit('/')
                            .next()
                            .filter(|n| {
                                !n.is_empty()
                                    && !matches!(*n, "~" | "." | "..")
                                    && !n.contains(char::is_control)
                            })
                            .ok_or_else(|| err("invalid_params", "remote_path must name a file"))?;
                        folder_target = Path::new(need(&p, "folder")?).join(name);
                        folder_target
                            .to_str()
                            .ok_or_else(|| err("invalid_params", "folder is not valid text"))?
                    }
                    None => need(&p, "local_path")?,
                };
                // A person's own confirmation (the app's transfer card) authorizes the folder of
                // exactly this file; a grant, an approved call or a limited caller never gets it.
                let _confirmed = if p["local_confirmed"].as_bool().unwrap_or(false) {
                    let c = crate::access::current();
                    let plain = c.token.is_none()
                        && c.approved_for.is_none()
                        && c.remote_grant.is_none()
                        && c.sessions.is_none()
                        && c.panes.is_none()
                        && c.hosts.is_none()
                        && c.actions.is_none();
                    if !plain {
                        return Err(err(
                            "denied",
                            "local_confirmed is for the person's own app only",
                        ));
                    }
                    let dir = Path::new(local)
                        .parent()
                        .ok_or_else(|| err("invalid_params", "local_path must name a file"))?;
                    Some(crate::roots::ConfirmedDir::open(dir).ok_or_else(|| {
                        err("not_found", "the folder of local_path does not exist")
                    })?)
                } else {
                    None
                };
                // Local side confined to authorized roots: an upload reads, a download writes.
                // Opened below the root without following links, so a swap after the check cannot
                // lead outside; the transfer then works on that open file.
                self.note_remote_activity("copy", m, &prof.id);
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
                    if e.starts_with("too_large:") {
                        return err("too_large", e.trim_start_matches("too_large: "));
                    }
                    // A failure the remote shell reported (a remote filesystem permission error, a
                    // missing path) is never an ssh authentication failure, so it must not block
                    // the whole host: surface it as a plain copy failure.
                    if let Some(remote) = e.strip_prefix(ssh::REMOTE_FAIL) {
                        return err("copy_failed", remote.to_string());
                    }
                    let f = ssh::classify(&e);
                    if matches!(f, Fail::Auth | Fail::HostKey) {
                        self.note_fail(&prof.id, f, &e);
                        fail_err(f, &e)
                    } else {
                        err("copy_failed", e)
                    }
                })
            }
            "host.copy_cancel" => {
                // Local only: sets the flag the running copy checks between chunks.
                let host = need(&p, "host_id")?;
                let id = need(&p, "transfer_id")?;
                let all = self
                    .rx()
                    .transfers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                match all.get(id) {
                    Some((h, flag)) if h == host => {
                        flag.store(true, std::sync::atomic::Ordering::SeqCst);
                        Ok(json!({"cancelling": true}))
                    }
                    _ => Err(err(
                        "not_found",
                        "no running transfer with that id on that host",
                    )),
                }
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
                if !p["protected"].is_null() && !p["protected"].is_boolean() {
                    return Err(err("invalid_params", "protected is true or false"));
                }
                // CONN-012: Kubernetes contexts and the action families allowed on host and context
                // targets. `protected` among the families is the CONN-004 permission.
                let families = strs("families");
                if let Some(f) = &families
                    && let Some(bad) = f
                        .iter()
                        .find(|x| !crate::policy::FAMILY_NAMES.contains(&x.as_str()))
                {
                    return Err(err(
                        "invalid_params",
                        format!(
                            "unknown family {bad}; families are {:?}",
                            crate::policy::FAMILY_NAMES
                        ),
                    ));
                }
                let mut extras = token::Extras {
                    single_use: p["single_use"].as_bool().unwrap_or(false),
                    // CONN-004: reaching protected targets is an explicit, reviewed choice.
                    protected: p["protected"] == true
                        || families
                            .as_ref()
                            .is_some_and(|f| f.iter().any(|x| x == "protected")),
                    kube_contexts: strs("kube_contexts"),
                    families,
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
                    let named_hosts = strs("hosts").is_some_and(|h| !h.is_empty())
                        || strs("kube_contexts").is_some_and(|h| !h.is_empty());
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
                            &clipboard,
                            p["protected"] == true,
                            p["kube_contexts"],
                            p["families"]
                        ]);
                        token::hash(&basis.to_string())
                    };
                    if p["confirm"] != true {
                        return Ok(
                            json!({"saved": false, "profile": prof.view(false), "scopes": scopes,
                            "actions": actions, "ttl_secs": ttl, "digest": digest,
                            "single_use": p["single_use"], "kind": p["kind"], "label": p["label"], "subject": p["subject"],
                            "sessions": p["sessions"], "panes": p["panes"], "hosts": p["hosts"], "protected": p["protected"] == true,
                            "kube_contexts": p["kube_contexts"], "families": p["families"],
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
                } else if let Some(actions) = strs("actions") {
                    let hosts = strs("hosts").unwrap_or_default();
                    let panes = strs("panes").unwrap_or_default();
                    if actions.len() != 1 || actions[0] != "remote.open_session" {
                        return Err(err(
                            "invalid_params",
                            "custom grants may name only remote.open_session",
                        ));
                    }
                    if !scopes.iter().any(|scope| scope == "read")
                        || !scopes.iter().any(|scope| scope == "control")
                        || hosts.iter().all(String::is_empty)
                        || panes.iter().all(String::is_empty)
                    {
                        return Err(err(
                            "invalid_params",
                            "remote.open_session custom grants need read and control plus host and pane targets",
                        ));
                    }
                    if ttl > token::MAX_TTL_SECS {
                        return Err(err(
                            "invalid_params",
                            format!("ttl_secs over the {} s token limit", token::MAX_TTL_SECS),
                        ));
                    }
                    let digest = token::hash(
                        &json!([
                            null,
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
                            [],
                            p["protected"] == true,
                            p["kube_contexts"],
                            p["families"]
                        ])
                        .to_string(),
                    );
                    if p["confirm"] != true {
                        return Ok(json!({"saved": false, "profile": null, "scopes": scopes,
                            "actions": actions, "ttl_secs": ttl, "digest": digest,
                            "single_use": p["single_use"], "kind": p["kind"], "label": p["label"], "subject": p["subject"],
                            "sessions": p["sessions"], "panes": p["panes"], "hosts": p["hosts"], "protected": p["protected"] == true,
                            "kube_contexts": p["kube_contexts"], "families": p["families"],
                            "note": "nothing was issued; repeat with confirm:true and this digest to grant exactly this"}));
                    }
                    if p["digest"].as_str() != Some(digest.as_str()) {
                        return Err(err(
                            "invalid_params",
                            "confirm needs the digest of the preview you reviewed (the grant changed or none was given)",
                        ));
                    }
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
            "token.list" => {
                let grants: Vec<token::Grant> = self.tokens().items.clone();
                // Worked out after the table is released: it asks the gate's own checks.
                let saved = self.rx().hosts.locked().profiles.clone();
                let list: Vec<Value> = grants
                    .iter()
                    .map(|g| {
                        let mut v = g.view();
                        let protected = |to: &str| {
                            self.destination_environment(to)
                                .is_some_and(|name| self.label_protected(&name))
                        };
                        v["remote"] = crate::remote::grant_reach::of(g, &saved, protected);
                        v["ending_on_hosts"] = json!(self.hosts_ending(&g.id));
                        v
                    })
                    .collect();
                Ok(json!(list))
            }
            "token.revoke" => {
                let id = need(&p, "token_id")?;
                let (again, persisted) = {
                    let gate = if crate::security::held::is_remote(id) {
                        None
                    } else {
                        Some(self.tokens().effect_gate(id))
                    };
                    let _gate = gate
                        .as_ref()
                        .map(|gate| gate.lock().unwrap_or_else(|p| p.into_inner()));
                    let mut t = self.tokens();
                    let again = if crate::security::held::is_remote(id) {
                        !t.remote.end(id)
                    } else {
                        // The successor holds the grant now and would never learn of this.
                        t.refuse_if_handed_off()?;
                        let again = t.is_revoked(id);
                        if !t.revoke(id) {
                            return Err(err("not_found", format!("no token {id}")));
                        }
                        again
                    };
                    // Under the same lock as the change: a handoff right after it says nothing
                    // about whether this revocation reached the disk.
                    (again, t.durable())
                };
                let stopped = self.stop_work_of(&[id.to_string()]);
                if !again {
                    self.emit("token.revoked", json!({"token_id": id, "stopped": stopped}));
                }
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

    /// Ends what the host's control connection carries, leaving its recorded state as it is.
    fn close_master(&self, p: &Profile) {
        self.drop_forwards(&p.id, Some(p));
        if let Ok(Some(c)) = self.rx().ctl_path(p) {
            let _ = exit_master(p, &c);
            let _ = std::fs::remove_file(c);
        }
    }

    fn remote_open_session(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Open {
            host_id: String,
            pane: String,
            placement: String,
            dir: Option<String>,
        }
        let a: Open = crate::runtime::params(p)?;
        if a.host_id.is_empty() || a.pane.is_empty() {
            return Err(err("invalid_params", "host_id and pane are required"));
        }
        if let Some(token_id) = crate::access::ambient().and_then(|caller| caller.token) {
            let tokens = self.tokens();
            let grant = tokens.items.iter().find(|grant| grant.id == token_id);
            let exact_saved_host_grant =
                grant.is_some_and(|grant| opens_saved_host(grant, &a.host_id, &a.pane));
            if !exact_saved_host_grant {
                return Err(err(
                    "denied",
                    "remote.open_session needs an issued single-action saved-host grant with this host and pane",
                ));
            }
        }
        let placement =
            crate::runtime::PanePlacement::parse(a.pane.clone(), &a.placement, a.dir.as_deref())?;
        let prof = self.host(&a.host_id)?;
        prof.validate().map_err(|e| err("invalid_params", e))?;
        let (_handoff, session) = self.placed_session_ready(&a.pane)?;
        let endpoint = ssh::destination(&prof);
        // census: remote.open_session
        let attempt = self.attempt_placed_session(
            &session,
            &ssh::pane_argv(&prof),
            placement,
            self.saved_host_meta(&prof),
        )?;
        let (result, placement_check) = match attempt {
            crate::runtime::PlacementAttempt::Placed(result, check) => (result, check),
            crate::runtime::PlacementAttempt::Refused(result) => {
                return Ok(json!({"placement": result}));
            }
        };
        self.stamp_opened(&prof.id);
        self.emit(
            "remote.session_opened",
            json!({"session": session, "pane": result.pane, "tab": result.tab,
                "host_id": prof.id, "label": prof.label, "endpoint": endpoint,
                "placement": a.placement}),
        );
        let mut out = json!({"session": session, "pane": result.pane, "tab": result.tab,
            "host_id": prof.id, "label": prof.label, "endpoint": endpoint, "placement": a.placement});
        if let Some(placement_check) = placement_check {
            out["placement_check"] = json!(placement_check);
        }
        Ok(out)
    }

    /// Records that a pane was opened from this profile (the Recent section, CONN-003).
    pub(super) fn stamp_opened(&self, id: &str) {
        let mut h = self.rx().hosts.locked();
        if let Some(x) = h.profiles.iter_mut().find(|x| x.id == id) {
            x.last_opened_ms = Some(crate::platform::now_ms());
            self.rx().save_hosts(&h);
        }
    }

    /// Whether a token is still valid (not revoked, not expired).
    pub(crate) fn token_active(&self, id: &str) -> bool {
        Self::token_stands(&self.tokens(), id)
    }

    /// `token_active` for a caller that keeps the token store locked while it acts on the answer.
    pub(crate) fn token_stands(tokens: &token::Tokens, id: &str) -> bool {
        let at = token::now();
        tokens.remote.stands(id, at)
            || tokens
                .items
                .iter()
                .any(|g| g.id == id && g.authenticatable(at))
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

/// Forgets a transfer from the registry when its copy call ends, however it ends.
struct TransferEnd<'a>(&'a Runtime, Option<String>);

impl Drop for TransferEnd<'_> {
    fn drop(&mut self) {
        if let Some(t) = &self.1 {
            self.0
                .rx()
                .transfers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(t);
        }
    }
}
