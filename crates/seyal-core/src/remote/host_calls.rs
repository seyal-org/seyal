//! Host check and the remote API bridge.

use super::profile::Profile;
use crate::access;
use crate::proto::ErrorBody;
use crate::remote::Output;
use crate::remote::hosts::Op;
use crate::remote::hosts::dur;
use crate::remote::quote;
use crate::remote::version;
use crate::runtime::CallResult;
use crate::runtime::Runtime;
use crate::runtime::err;
use crate::runtime::need;
use crate::sync::LockExt;
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

/// Most operation records kept (the oldest completed ones are evicted first; when every record is
/// unresolved the next state-changing request is refused as `busy`). Not persisted: a restart
/// forgets uncertain keys, so a caller that reconnects after a restart must check state itself.
const MAX_OPS: usize = 256;
/// Most records one caller may hold; its own completed ones are evicted first, then it is `busy`.
/// Nobody can fill the store for anybody else, and nobody's churn evicts another caller's key.
const MAX_OPS_PER_OWNER: usize = 64;
/// A completed record this old is forgotten (a retry after a day is a new request).
const COMPLETED_TTL_MS: u64 = 24 * 3600 * 1000;

pub(crate) fn op_digest(kind: &str, cmd: &str) -> String {
    crate::work::sha256_hex(format!("{kind}\0{cmd}").as_bytes())
}

/// How a failed keyed request settles its key.
pub(crate) enum KeyedErr {
    /// Nothing ran (refused, or never sent): the key is forgotten and the caller may try again.
    Forget(ErrorBody),
    /// It may have run (timeout, dropped link): the key is uncertain until the caller reconciles.
    Uncertain(ErrorBody),
}

/// ssh failures that happen before the request is sent.
fn nothing_sent(code: &str) -> bool {
    matches!(code, "auth_failed" | "host_key" | "network")
}

/// A remote daemon's typed refusal that ran nothing (so a retry is not a repeat).
pub(crate) fn refusal_ran_nothing(code: &str) -> bool {
    matches!(
        code,
        "too_large"
            | "busy"
            | "shutting_down"
            | "denied"
            | "invalid_params"
            | "unknown_method"
            | "unsupported"
            | "missing_feature"
    )
}

/// The option of `seyalctl` that holds the call it makes to the limits given with it. Its name goes
/// with what `core.restrict` takes: when that changes so that an older `seyalctl` would drop part
/// of it, the name must change too, and the older one refuses the call.
pub(crate) const LIMITS: &str = "--as-caller";
/// How that `seyalctl` exits when the limits could not be applied, so it made no call.
pub(crate) const NOT_CALLED: i32 = 75;
/// The line it writes to stderr once the limits hold, before it calls: a failure without it (an
/// older `seyalctl` that takes the option for an action, none at all, no daemon) called nothing.
pub(crate) const LIMITS_HELD: &str = "seyalctl: limits held";

/// What a caller holds, as `core.restrict` parameters for another daemon: a fresh connection there
/// holds every scope. It gets this caller's scopes and the one `method`. Target lists are this
/// daemon's ids and mean nothing there, so a caller limited to some targets gets none; a grant is
/// named as one (`grants::Runtime::grant_there`), or that daemon would take it for a person and
/// could not end its work with it.
fn limits_there(caller: &access::Caller, method: &str, grant: Option<Value>) -> Value {
    let mut limits = json!({"scopes": caller.scopes, "actions": [method]});
    let none = |l: &Option<Vec<String>>| l.as_ref().map(|_| json!([]));
    if caller.restricted() {
        limits["target"] = json!({"sessions": none(&caller.sessions),
            "panes": none(&caller.panes), "hosts": none(&caller.hosts)});
    }
    if let Some(grant) = grant {
        limits["grant"] = grant;
    }
    limits
}

/// Narrows `c`, a connection to another daemon, to `limits` (`core.restrict` parameters that name
/// scopes and actions). Believes the answer, not the request: an error means the connection may
/// hold more, and nothing may be called over it. A passing refusal keeps its code.
pub(crate) fn narrow(c: &mut crate::client::Client, limits: &Value) -> Result<(), ErrorBody> {
    use crate::client::ClientError;
    let got = c
        .call("core.restrict", limits.clone())
        .map_err(|e| match e {
            ClientError::Service(e)
                if matches!(e.code.as_str(), "auth_failed" | "busy" | "shutting_down") =>
            {
                e
            }
            e => err(
                "remote_failed",
                format!("remote would not narrow the connection: {e}"),
            ),
        })?;
    let within = |got: &Value, asked: &Value| {
        let (Some(got), Some(asked)) = (got.as_array(), asked.as_array()) else {
            return false;
        };
        got.iter().all(|x| asked.contains(x))
    };
    let targets = ["sessions", "panes", "hosts"].iter().all(|k| {
        let asked = &limits["target"][*k];
        asked.is_null() || within(&got["target"][*k], asked)
    });
    if !within(&got["scopes"], &limits["scopes"]) || got["actions"] != limits["actions"] || !targets
    {
        return Err(err(
            "remote_failed",
            "remote did not narrow the connection to this caller's limits and this action; nothing was called",
        ));
    }
    let named = |k: &str| got["grant"][k] == limits["grant"][k];
    if !limits["grant"].is_null() && !(named("id") && named("approved")) {
        return Err(err(
            "missing_feature",
            "Seyal on the other machine cannot hold this call to its grant; nothing was called. Update Seyal there, or make the call yourself",
        ));
    }
    Ok(())
}

/// What an ssh run of a state-changing request tells about its key. A spawn failure sent nothing;
/// a timeout or a cancelled run may have run it; ssh's own exit 255 is classified (authentication,
/// host key and unreachable host sent nothing; anything else may have). A remote command that
/// itself exits 255 is told apart by its output: ssh's own failure prints nothing to stdout.
pub(crate) fn settle_ssh(res: Result<Output, String>) -> Result<Output, KeyedErr> {
    let o = match res {
        Ok(o) => o,
        Err(e) if e.starts_with("ssh: ") => {
            return Err(KeyedErr::Forget(err("remote_failed", e)));
        }
        Err(e) => return Err(KeyedErr::Uncertain(err("remote_failed", e))),
    };
    match o.status {
        None => Err(KeyedErr::Uncertain(err(
            "timeout",
            "the command timed out or was killed; it may still be running remotely",
        ))),
        Some(255) if o.stdout.is_empty() => {
            let f = super::ssh::classify(&o.stderr);
            let e = super::hosts::fail_err(f, &o.stderr);
            Err(if nothing_sent(&e.code) {
                KeyedErr::Forget(e)
            } else {
                KeyedErr::Uncertain(e)
            })
        }
        Some(_) => Ok(o),
    }
}

impl Runtime {
    /// Refuses a host that is not a valid ssh destination before any key is recorded for it.
    pub(crate) fn check_remote_host(&self, host: &str) -> Result<(), ErrorBody> {
        if crate::remote::valid_host(host) {
            Ok(())
        } else {
            Err(err("invalid_params", "invalid host"))
        }
    }

    /// Runs a state-changing remote request once per idempotency key (F09). Keys belong to the
    /// caller (its token, or the person) and one host, and to one command: the same key with
    /// another command is a `conflict`. A request whose link dropped or timed out may or may not
    /// have taken effect: it is recorded `uncertain`, reported as such with its key, and never
    /// repeated by Seyal. The caller looks at the remote state (a read action) and only then
    /// repeats it with `retry_uncertain:true`. A key still in flight is `in_progress` whatever
    /// the caller says; a key that completed is `already_done`. A request that failed in a way
    /// that may have run something stays uncertain; only auth, host-key and unreachable-host
    /// failures (nothing was sent) forget the key.
    pub(crate) fn run_op(
        &self,
        prof: &Profile,
        p: &Value,
        cmd: &str,
        to: Duration,
    ) -> Result<(Output, String), ErrorBody> {
        self.run_keyed(&prof.id, p, op_digest("exec", cmd), || {
            // census: host.exec
            self.host_run(prof, cmd, None, to).map_err(|e| {
                if nothing_sent(&e.code) {
                    KeyedErr::Forget(e)
                } else {
                    KeyedErr::Uncertain(e)
                }
            })
        })
    }

    /// The same once-per-key rule for any state-changing remote request: `host` scopes the key,
    /// `digest` is the exact request (a key reused for another request is a `conflict`) and `run`
    /// sends it. `run` says with [`KeyedErr`] whether a failure left the outcome unknown.
    pub(crate) fn run_keyed<T>(
        &self,
        host: &str,
        p: &Value,
        digest: String,
        run: impl FnOnce() -> Result<T, KeyedErr>,
    ) -> Result<(T, String), ErrorBody> {
        let key = match p["idempotency_key"].as_str() {
            Some(k) if !k.is_empty() && k.len() <= 64 => k.to_string(),
            Some(_) => return Err(err("invalid_params", "idempotency_key is 1..64 characters")),
            // Unguessable, so another caller's key can never collide with or squat on it.
            None => format!(
                "op-{}",
                crate::security::token::random_hex(12).map_err(|e| err(
                    "internal",
                    format!("no randomness for an operation key: {e}")
                ))?
            ),
        };
        let owner = access::ambient()
            .and_then(|c| c.token)
            // One owner for every opt-in, also after it was renewed: a key that already ran on the
            // host must still be found, or a retry would run it again.
            .map(|t| match crate::profiles::is_opt_in(&t) {
                true => crate::profiles::OPT_IN_TOKEN.into(),
                false => t,
            })
            .unwrap_or_else(|| "local".into());
        let id = (owner, host.to_string(), key.clone());
        let retry = p["retry_uncertain"].as_bool().unwrap_or(false);
        {
            let mut ops = self.rx().ops.locked();
            let now = crate::agents::now_ms();
            if ops.get(&id).is_some_and(|o| {
                matches!(o.state, "completed" | "uncertain")
                    && now.saturating_sub(o.at_ms) >= COMPLETED_TTL_MS
            }) {
                ops.remove(&id);
            }
            match ops.get(&id).map(|o| (o.state, o.digest.clone())) {
                Some((_, d)) if d != digest => {
                    return Err(err(
                        "conflict",
                        format!("operation {key} was made for a different command"),
                    ));
                }
                Some(("completed", _)) => {
                    return Err(err(
                        "already_done",
                        format!("operation {key} already completed; it was not run again"),
                    ));
                }
                Some(("started", _)) => {
                    return Err(err(
                        "in_progress",
                        format!("operation {key} is still running; not starting it again"),
                    ));
                }
                Some((_, _)) if !retry => {
                    return Err(err(
                        "outcome_uncertain",
                        format!(
                            "operation {key} may already have run; not repeating it. Check the remote state, then repeat with retry_uncertain:true"
                        ),
                    ));
                }
                _ => {}
            }
            if !ops.contains_key(&id) {
                let now = crate::agents::now_ms();
                // Completed and uncertain records expire: an uncertain one the caller never
                // reconciled would otherwise hold the owner's quota until a restart.
                ops.retain(|_, o| {
                    !matches!(o.state, "completed" | "uncertain")
                        || now.saturating_sub(o.at_ms) < COMPLETED_TTL_MS
                });
                let mine = |ops: &std::collections::HashMap<(String, String, String), Op>| {
                    ops.keys().filter(|k| k.0 == id.0).count()
                };
                let oldest_completed =
                    |ops: &std::collections::HashMap<(String, String, String), Op>, owner: &str| {
                        ops.iter()
                            .filter(|(k, o)| k.0 == owner && o.state == "completed")
                            .min_by_key(|(_, o)| o.at_ms)
                            .map(|(k, _)| k.clone())
                    };
                // This caller's own quota: only its own completed records are ever evicted for it.
                if mine(&ops) >= MAX_OPS_PER_OWNER {
                    match oldest_completed(&ops, &id.0) {
                        Some(k) => {
                            ops.remove(&k);
                        }
                        None => {
                            return Err(err(
                                "busy",
                                format!(
                                    "this caller already has {MAX_OPS_PER_OWNER} unresolved remote operations"
                                ),
                            ));
                        }
                    }
                }
                // The global backstop never evicts anyone's unresolved record, and a caller that is
                // not the heaviest is never turned away because of another's records.
                if ops.len() >= MAX_OPS {
                    let mut counts: std::collections::HashMap<&str, usize> = Default::default();
                    for k in ops.keys() {
                        *counts.entry(k.0.as_str()).or_default() += 1;
                    }
                    let heaviest = counts
                        .iter()
                        .max_by_key(|(_, n)| **n)
                        .map(|(o, _)| o.to_string())
                        .unwrap_or_default();
                    match (heaviest != id.0)
                        .then(|| oldest_completed(&ops, &heaviest))
                        .flatten()
                    {
                        Some(k) => {
                            ops.remove(&k);
                        }
                        None => return Err(err("busy", "too many unresolved remote operations")),
                    }
                }
            }
            ops.insert(
                id.clone(),
                Op {
                    state: "started",
                    at_ms: crate::agents::now_ms(),
                    digest,
                },
            );
        }
        let set = |state: &'static str| {
            if let Some(o) = self.rx().ops.locked().get_mut(&id) {
                o.state = state;
                o.at_ms = crate::agents::now_ms();
            }
        };
        match run() {
            Ok(o) => {
                set("completed");
                Ok((o, key))
            }
            // Refused or never sent: forget it, the caller may simply try again.
            Err(KeyedErr::Forget(e)) => {
                self.rx().ops.locked().remove(&id);
                Err(e)
            }
            Err(KeyedErr::Uncertain(e)) => {
                set("uncertain");
                let why = if e.message.trim().is_empty() {
                    "the link failed and ssh gave no message"
                } else {
                    e.message.as_str()
                };
                Err(err(
                    "outcome_uncertain",
                    format!(
                        "{why} (operation {key}; not retried). Check the remote state, then repeat with {{idempotency_key:\"{key}\", retry_uncertain:true}}"
                    ),
                ))
            }
        }
    }

    pub(crate) fn host_check(self: &Arc<Self>, p: &Value) -> CallResult {
        // A probe never asks to forward the user's agent, whatever the profile says (EXT-06).
        let prof = Profile {
            forward_agent: false,
            ..self.host(need(p, "host_id")?)?
        };
        self.guard_blocked(&prof.id, p["force"].as_bool().unwrap_or(false))?;
        let to = dur(p, 20_000);
        // Over an open shared connection ssh neither checks the host key nor signs in again.
        let reused = if prof.managed_control {
            self.master_alive(&prof)
        } else {
            super::conn::users_master_alive(&prof, &|| false)
        };
        let (policy, jumps) = self.host_key_policy(&prof);
        // A changed or unknown key is refused under these; under the others it may not be.
        let strict = matches!(policy.as_deref(), Some("true" | "yes" | "ask"));
        let mut checks = vec![];
        let mut push = |name: &str, ok: bool, detail: Value| {
            checks.push(json!({"check": name, "ok": ok, "detail": detail,
                "state": if ok { "ok" } else { "failed" }, "code": null}))
        };
        // census: host.check
        let o = match self.host_run(&prof, super::census::CHECK_PROBE, None, to) {
            Ok(o) => o,
            Err(e) => {
                let blocked = matches!(e.code.as_str(), "auth_failed" | "host_key");
                push("link", false, json!(e.message));
                push(
                    "host_trust",
                    !(e.code == "host_key"),
                    json!(if e.code == "host_key" {
                        e.message.clone()
                    } else {
                        "no host key problem reported".into()
                    }),
                );
                push(
                    "authentication",
                    !(e.code == "auth_failed"),
                    json!(if blocked {
                        e.message.clone()
                    } else {
                        "not reached".into()
                    }),
                );
                push("platform", false, json!("not reached"));
                failed_steps(&mut checks, &e.code);
                // Sign-in comes after the host key: a sign-in failure means the key was passed.
                // Behind a jump host it may be the jump's sign-in, before this host was met.
                let trusted = !reused && strict && !jumps && e.code == "auth_failed";
                let mut out = reply(&prof, false, checks);
                verified(&mut out, reused, trusted, false, policy);
                return Ok(out);
            }
        };
        let [link, trust, sign_in] = if reused {
            [
                "ssh command ran over a connection that was already open",
                "a connection was already open: this run did not check the host key again",
                "a connection was already open: this run did not sign in again",
            ]
        } else {
            [
                "ssh command ran",
                "ssh accepted the host key under your known_hosts policy",
                "key/agent authentication worked without prompting",
            ]
        };
        push("link", true, json!(link));
        push("host_trust", true, json!(trust));
        push("authentication", true, json!(sign_in));
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        let parts: Vec<&str> = text.split("@\n").collect();
        let platform = parts
            .first()
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let ctl_path = parts
            .get(1)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let daemon = parts
            .get(2)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        push("platform", !platform.is_empty(), json!(platform));
        push(
            "seyald_installed",
            !daemon.is_empty() && !ctl_path.is_empty(),
            json!(if daemon.is_empty() || ctl_path.is_empty() {
                "seyald/seyalctl not found on the remote PATH. Nothing was installed; install it yourself if you want remote control".to_string()
            } else {
                format!("{daemon}, {ctl_path}")
            }),
        );
        let mut proto = json!({"checked": false});
        if !daemon.is_empty() && !ctl_path.is_empty() {
            match self.remote_info(&prof, to) {
                Ok(info) => {
                    let peer = version::Peer {
                        max: info["protocol"].as_u64().unwrap_or(0) as u32,
                        min: info["min_protocol"]
                            .as_u64()
                            .unwrap_or(info["protocol"].as_u64().unwrap_or(0))
                            as u32,
                        require: vec![],
                    };
                    // Is the remote's range compatible with ours?
                    let local = version::negotiate(&peer);
                    let ok = local.is_ok();
                    proto = json!({"checked": true, "remote": info, "negotiated": local.as_ref().ok(), "error": local.err().map(|e| e.1)});
                    push("protocol", ok, proto.clone());
                }
                Err(e) => push("protocol", false, json!(e)),
            }
        }
        let all = checks.iter().all(|c| c["ok"] == true);
        let mut out = reply(&prof, all, checks);
        out["protocol"] = proto;
        verified(&mut out, reused, !reused && strict, !reused, policy);
        Ok(out)
    }

    /// `StrictHostKeyChecking` as `ssh -G` resolves it for the host, and whether another
    /// machine or program stands between; contacts nothing.
    fn host_key_policy(&self, prof: &Profile) -> (Option<String>, bool) {
        let argv = super::ssh::config_argv(prof);
        // census: host.check
        let program = super::ssh::program();
        let args: Vec<&str> = argv.iter().map(String::as_str).collect();
        let printed = super::sshkeys::run(&program, &args, &[]).filter(|o| o.status == Some(0));
        let printed = printed.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let lines = || printed.iter().flat_map(|t| t.lines());
        let policy = lines()
            .find_map(|l| l.strip_prefix("stricthostkeychecking "))
            .map(|v| v.trim().to_owned());
        let jumps = prof.proxy_jump.is_some()
            || lines().any(|l| l.starts_with("proxyjump ") || l.starts_with("proxycommand "));
        (policy, jumps)
    }

    pub(crate) fn remote_info(&self, prof: &Profile, to: Duration) -> Result<Value, String> {
        let o = self
            // census: host.check
            .host_run(prof, super::census::CHECK_INFO, None, to)
            .map_err(|e| e.message)?;
        if o.status != Some(0) {
            return Err(if o.stderr.is_empty() {
                "seyalctl core.info failed (is seyald running there?)".into()
            } else {
                o.stderr
            });
        }
        serde_json::from_slice(&o.stdout).map_err(|e| format!("unreadable core.info: {e}"))
    }

    /// Actions that may not be bridged: they are local to this machine or would recurse.
    pub(crate) fn bridgeable(method: &str) -> bool {
        const DENY_PREFIX: &[&str] = &["host.", "forward.", "token.", "remote.", "port."];
        const DENY: &[&str] = &[
            "core.restrict",
            "core.auth",
            "core.shutdown",
            "core.stop",
            "events.poll",
            "state.rollback",
            "privacy.delete",
        ];
        crate::runtime::ACTIONS.iter().any(|a| a.name == method)
            && !DENY.contains(&method)
            && !DENY_PREFIX.iter().any(|p| method.starts_with(p))
    }

    pub(crate) fn host_api(self: &Arc<Self>, p: &Value) -> CallResult {
        let prof = self.host(need(p, "host_id")?)?;
        self.guard_blocked(&prof.id, p["force"].as_bool().unwrap_or(false))?;
        let method = need(p, "method")?;
        if !Self::bridgeable(method) {
            return Err(err(
                "unsupported",
                format!("{method} cannot be sent to a remote host"),
            ));
        }
        let params = if p["params"].is_null() {
            json!({})
        } else {
            p["params"].clone()
        };
        // The bridged action must be one this caller could run here: a bridge never widens scope
        // or target limits (it is not a way to reach `approve` actions on another host).
        self.gate(&access::current(), method, &params)?;
        self.note_remote_activity("call", "host.api", &prof.id);
        let changing = self
            .policy_of(method)
            .is_some_and(|po| po.idempotency != crate::policy::Idempotency::Safe);
        if let Some(fid) = p["forward_id"].as_str() {
            let (sock, there) = {
                let f = self.rx().fwd.locked();
                let x = f
                    .items
                    .iter()
                    .find(|x| x.id == fid && x.host_id == prof.id)
                    .ok_or_else(|| err("not_found", format!("no forward {fid} for {}", prof.id)))?;
                let sock = x
                    .socket
                    .clone()
                    .ok_or_else(|| err("invalid_params", "forward is not a socket forward"))?;
                (sock, x.target.clone())
            };
            // A state-changing call over the socket is once per key like the ssh path: a link that
            // drops after the request was written leaves the outcome unknown (`outcome_uncertain`).
            // The outer error is the link (nothing known about the outcome); the inner one is the
            // remote daemon's own typed answer, which settles the key like any reply.
            let caller = access::current();
            let grant = self.grant_there(&caller, &prof, Some(&there), changing)?;
            let limits = limits_there(&caller, method, grant);
            let send = || -> Result<Result<Value, ErrorBody>, KeyedErr> {
                let mut c = crate::client::Client::connect(&sock).map_err(|e| {
                    KeyedErr::Forget(err("remote_failed", format!("forwarded socket: {e}")))
                })?;
                // The forwarded socket is the remote daemon's own: a fresh connection there holds
                // every scope. Narrowed before anything is sent; if that fails, nothing is called.
                narrow(&mut c, &limits).map_err(KeyedErr::Forget)?;
                match c.call_checked(method, params.clone()) {
                    // A refusal that ran nothing (the client's own size check before anything is
                    // sent, the remote's busy or shutting down) is not a completed operation.
                    Ok(Err(e)) if refusal_ran_nothing(&e.code) => Err(KeyedErr::Forget(e)),
                    Ok(reply) => Ok(reply),
                    Err(e) => Err(KeyedErr::Uncertain(err("remote_failed", e.to_string()))),
                }
            };
            let reply = if changing {
                // census: host.api (the operation key's text; nothing runs over ssh here)
                let cmd = format!("seyalctl {} {}", quote(method), quote(&params.to_string()));
                self.run_keyed(&prof.id, p, op_digest("exec", &cmd), send)?
                    .0
            } else {
                match send() {
                    Ok(r) => r,
                    Err(KeyedErr::Forget(e) | KeyedErr::Uncertain(e)) => return Err(e),
                }
            };
            return reply;
        }
        // No shell interpolation of untrusted text: every argument is single-quoted.
        let request = format!("{} {}", quote(method), quote(&params.to_string()));
        // `seyalctl` there opens a connection that holds every scope, so it is told what this
        // caller holds. One that holds everything has nothing to tell, and its call also works
        // with a remote from before the option.
        let caller = access::current();
        let limited = !crate::access::acts_for_person(&caller);
        // census: host.api
        let cmd = if limited {
            let grant = self.grant_there(&caller, &prof, None, changing)?;
            let limits = limits_there(&caller, method, grant).to_string();
            format!("seyalctl {LIMITS} {} {request}", quote(&limits))
        } else {
            // census: host.api
            format!("seyalctl {request}")
        };
        let to = dur(p, 30_000);
        let send = || -> Result<Output, KeyedErr> {
            // census: host.api
            let mut o = self.host_run(&prof, &cmd, None, to).map_err(|e| {
                if nothing_sent(&e.code) {
                    KeyedErr::Forget(e)
                } else {
                    KeyedErr::Uncertain(e)
                }
            })?;
            if limited && o.status != Some(0) {
                let held = o.stderr.lines().any(|l| l == LIMITS_HELD);
                o.stderr = o.stderr.replace(LIMITS_HELD, "").trim().to_string();
                let e = remote_error(&o.stderr);
                if !held && e.code == "unknown_method" {
                    return Err(KeyedErr::Forget(err(
                        "missing_feature",
                        format!(
                            "Seyal on {} cannot hold this call to the caller's limits; nothing was called. Update Seyal there, or make the call yourself",
                            prof.label
                        ),
                    )));
                }
                let called = held || o.stderr.is_empty();
                if !called || o.status == Some(NOT_CALLED) || refusal_ran_nothing(&e.code) {
                    return Err(KeyedErr::Forget(e));
                }
            }
            Ok(o)
        };
        let o = if changing {
            // The key names the request, whatever limits it was sent with.
            // census: host.api
            let digest = op_digest("exec", &format!("seyalctl {request}"));
            self.run_keyed(&prof.id, p, digest, send)?.0
        } else {
            match send() {
                Ok(o) => o,
                Err(KeyedErr::Forget(e) | KeyedErr::Uncertain(e)) => return Err(e),
            }
        };
        if o.status != Some(0) {
            let msg = o.stderr;
            // seyalctl prints `code: message` for typed errors.
            return Err(remote_error(&if msg.is_empty() {
                "remote seyalctl failed".to_string()
            } else {
                msg
            }));
        }
        serde_json::from_slice(&o.stdout)
            .map_err(|e| err("remote_failed", format!("unreadable reply: {e}")))
    }
}

/// Adds what this run of `host.check` really established.
fn verified(out: &mut Value, reused: bool, host_key: bool, sign_in: bool, policy: Option<String>) {
    out["reused"] = json!(reused);
    out["verified"] = json!({"host_key": host_key, "authentication": sign_in});
    out["host_key_policy"] = json!(policy);
}

/// What `host.check` answers, apart from the protocol.
fn reply(prof: &Profile, ok: bool, checks: Vec<Value>) -> Value {
    let host = prof.ssh_alias.as_deref().unwrap_or(&prof.host);
    json!({"host_id": prof.id, "ok": ok, "checks": checks,
        "reached": {"host": host, "via": prof.proxy_jump},
        "user": prof.user, "identity_file": prof.identity_file})
}

/// Marks which of `link`, `host_trust`, `authentication` and `platform` the run failed at: the
/// ones before it passed and the ones after it did not run.
fn failed_steps(checks: &mut [Value], code: &str) {
    let (at, code) = match code {
        "host_key" => (1, "host_key"),
        "auth_failed" => (2, "auth_failed"),
        "network" => (0, "network"),
        "timeout" => (0, "timeout"),
        "connection_dropped" => (0, "dropped"),
        _ => (0, "other"),
    };
    for (i, check) in checks.iter_mut().enumerate() {
        check["state"] = json!(match i.cmp(&at) {
            std::cmp::Ordering::Less => "ok",
            std::cmp::Ordering::Equal => "failed",
            std::cmp::Ordering::Greater => "not_run",
        });
        check["code"] = if i == at { json!(code) } else { Value::Null };
    }
}

/// A remote `code: message` line as a typed error. Only a registered code (api_schema) is passed
/// through: any other `word: ` prefix of remote text (`sh: seyalctl: not found`) is part of the
/// message of a generic `remote_failed`, never a made-up code.
pub(crate) fn remote_error(text: &str) -> ErrorBody {
    let text = &crate::redact::sanitize_text(text, 2000, true);
    match text.split_once(": ") {
        Some((code, msg)) if crate::api_schema::ERROR_CODES.contains(&code) => err(code, msg),
        _ => err("remote_failed", text),
    }
}

#[cfg(test)]
mod remote_error_tests {
    use super::remote_error;

    #[test]
    fn remote_text_carries_no_control_characters() {
        // BIN-01
        let e = remote_error("boom \u{1b}[2J https://user:tok@host/x");
        assert!(!e.message.chars().any(char::is_control), "{}", e.message);
        assert!(!e.message.contains("tok@"), "{}", e.message);
        let f = super::super::hosts::fail_err(super::super::ssh::classify("x"), "a\u{1b}[31m");
        assert!(!f.message.chars().any(char::is_control));
    }

    #[test]
    fn only_a_registered_code_is_passed_through() {
        let e = remote_error("not_found: no such session");
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            ("not_found", "no such session")
        );
        let e = remote_error("sh: seyalctl: not found");
        assert_eq!(e.code, "remote_failed");
        assert_eq!(e.message, "sh: seyalctl: not found");
        assert_eq!(remote_error("plain text").code, "remote_failed");
    }
}

#[cfg(test)]
mod keyed_tests {
    use super::*;

    /// An uncertain record nobody reconciled expires (24 h) instead of holding the owner's quota.
    #[test]
    fn an_uncertain_record_expires() {
        let rt = Runtime::new();
        let id = ("local".to_string(), "h".to_string(), "k".to_string());
        rt.rx().ops.locked().insert(
            id.clone(),
            Op {
                state: "uncertain",
                at_ms: crate::agents::now_ms() - COMPLETED_TTL_MS - 1,
                digest: op_digest("exec", "c"),
            },
        );
        let p = json!({"idempotency_key": "k"});
        let (v, key) = rt
            .run_keyed("h", &p, op_digest("exec", "c"), || Ok(7))
            .unwrap();
        assert_eq!((v, key.as_str()), (7, "k"));
        // A recent one still blocks.
        rt.rx().ops.locked().get_mut(&id).unwrap().state = "uncertain";
        let e = rt
            .run_keyed("h", &p, op_digest("exec", "c"), || Ok(8))
            .unwrap_err();
        assert_eq!(e.code, "outcome_uncertain");
    }
}
