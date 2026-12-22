//! A grant's work on other machines (F08). `host.api` names the calling grant to the other daemon
//! by an id made for that machine alone, and that daemon counts what the call starts as the
//! grant's (`grant_work.rs`). When the grant ends here the other daemon is told (`token.revoke` of
//! that id) and stops the work. One that cannot be reached is tried again, and it ends the grant
//! by itself when the token expires. Both sides are in memory: a restart forgets them.

use std::collections::HashMap;
use std::sync::{Arc, atomic::Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use crate::{
    access::Caller,
    proto::ErrorBody,
    remote::{host_calls::remote_error, quote},
    runtime::{Runtime, err},
    security::{
        held::{ID_BYTES, is_remote, remote_id},
        token::{now, random_hex},
    },
    sync::LockExt,
};

/// Most machines this daemon's own grants may have reached.
const MAX_REACHED: usize = 1024;
/// How long a machine that cannot be reached is told of the end of a grant that has no expiry
/// (the `mcp.grant` opt-in) or whose record is gone.
const TELL_FOR_SECS: u64 = 7 * 24 * 3600;
const RETRY_SECS: u64 = 30;
const MAX_RETRY_SECS: u64 = 3600;
const TELL_TIMEOUT: Duration = Duration::from_secs(15);

/// A grant of this machine that called another one.
#[derive(Clone)]
pub(crate) struct Reached {
    grant: String,
    host: String,
    /// The daemon's socket there, when it was reached over a forward and not the default one.
    socket: Option<String>,
    /// What the grant is called there.
    id: String,
    /// It made a call that may have started something.
    work: bool,
    end: Option<End>,
}

/// The other machine is still to be told that the grant ended.
#[derive(Clone)]
struct End {
    until: u64,
    due: u64,
    tries: u32,
}

/// `core.restrict {grant}`: marks `caller` as acting for a grant of another machine.
pub(crate) fn mark(rt: &Runtime, caller: &mut Caller, grant: &Value) -> Result<(), ErrorBody> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Named {
        id: String,
        ttl_secs: Option<u64>,
        #[serde(default)]
        approved: bool,
    }
    let g: Named = crate::runtime::params(grant.clone())?;
    if !is_remote(&g.id) {
        return Err(err("invalid_params", "grant.id is not the id of a grant"));
    }
    if caller.grant().is_some_and(|held| held != g.id) {
        return Err(err("denied", "this connection already acts for a grant"));
    }
    rt.tokens().remote.hold(&g.id, g.ttl_secs, now())?;
    // A person approved this one call: only its work is the grant's (see `Caller::approved`).
    if g.approved && !caller.is_grant() {
        caller.approved_for = Some(g.id);
    } else {
        caller.remote_grant = Some(g.id);
    }
    Ok(())
}

/// What `core.restrict` answers about the grant a connection acts for.
pub(crate) fn marked(caller: &Caller) -> Value {
    caller.grant().map_or(
        Value::Null,
        |id| json!({"id": id, "approved": !caller.is_grant()}),
    )
}

impl Runtime {
    /// How `caller`'s grant is named to the daemon on `host` (`core.restrict {grant}`), noting that
    /// it called there so that daemon can be told when the grant ends. `None` without a grant.
    pub(crate) fn grant_there(
        &self,
        caller: &Caller,
        host: &str,
        socket: Option<&str>,
        work: bool,
    ) -> Result<Option<Value>, ErrorBody> {
        let Some(grant) = caller.grant() else {
            return Ok(None);
        };
        let fresh = random_hex(ID_BYTES)
            .map_err(|e| err("internal", format!("no randomness for a grant id: {e}")))?;
        let id = {
            let mut rows = self.rx.reached.locked();
            let known = rows.iter_mut().find(|r| {
                r.end.is_none()
                    && r.grant == grant
                    && r.host == host
                    && r.socket.as_deref() == socket
            });
            if let Some(r) = known {
                r.work |= work;
                r.id.clone()
            } else {
                if rows.len() >= MAX_REACHED {
                    return Err(err("busy", "too many grants have work on other machines"));
                }
                let id = remote_id(&fresh);
                rows.push(Reached {
                    grant: grant.into(),
                    host: host.into(),
                    socket: socket.map(String::from),
                    id: id.clone(),
                    work,
                    end: None,
                });
                id
            }
        };
        // Noted first, checked second: an end that came before the note is seen here, one that
        // comes after finds the note.
        if !self.grant_alive(grant) {
            return Err(err(
                "auth_failed",
                "the grant this call was made under has ended",
            ));
        }
        let mut named = json!({"id": id, "approved": !caller.is_grant()});
        if let Some(until) = self.grant_until(grant) {
            named["ttl_secs"] = json!(until.saturating_sub(now()).max(1));
        }
        Ok(Some(named))
    }

    /// When a grant expires; `None` for one that does not, or that is gone.
    fn grant_until(&self, id: &str) -> Option<u64> {
        let t = self.tokens();
        t.items
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.expires)
            .or_else(|| t.remote.until(id))
            .filter(|until| *until != u64::MAX)
    }

    /// The `grants` ended: tells the machines where they started work. Returns those hosts.
    pub(crate) fn end_grants_there(self: &Arc<Self>, grants: &[String]) -> Vec<String> {
        let at = now();
        let until: HashMap<&str, u64> = grants
            .iter()
            .map(|g| {
                let end = self
                    .grant_until(g)
                    .unwrap_or_else(|| at.saturating_add(TELL_FOR_SECS));
                (g.as_str(), end)
            })
            .collect();
        let mut hosts = vec![];
        self.rx.reached.locked().retain_mut(|r| {
            let Some(until) = until.get(r.grant.as_str()).filter(|_| r.end.is_none()) else {
                return true;
            };
            // Expired: that machine knows by itself. No work: nothing to stop.
            if !r.work || *until <= at {
                return false;
            }
            r.end = Some(End {
                until: *until,
                due: at,
                tries: 0,
            });
            if !hosts.contains(&r.host) {
                hosts.push(r.host.clone());
            }
            true
        });
        self.tell_due();
        hosts
    }

    /// The periodic part: grants that ended unnoticed, and machines to try again.
    pub(crate) fn sweep_grants_there(self: &Arc<Self>) {
        let mut grants: Vec<String> = {
            let rows = self.rx.reached.locked();
            let open = rows.iter().filter(|r| r.end.is_none());
            open.map(|r| r.grant.clone()).collect()
        };
        grants.sort();
        grants.dedup();
        grants.retain(|g| !self.grant_alive(g));
        self.end_grants_there(&grants);
    }

    /// `host` can be reached again: tells it now what it could not be told before.
    pub(crate) fn tell_host(self: &Arc<Self>, host: &str) {
        let at = now();
        for r in self.rx.reached.locked().iter_mut() {
            if let Some(e) = r.end.as_mut().filter(|_| r.host == host) {
                e.due = at;
            }
        }
        self.tell_due();
    }

    fn next_due(&self) -> Option<Reached> {
        let at = now();
        let mut rows = self.rx.reached.locked();
        rows.retain(|r| r.end.as_ref().is_none_or(|e| at < e.until));
        rows.iter()
            .find(|r| r.end.as_ref().is_some_and(|e| e.due <= at))
            .cloned()
    }

    /// Tells every machine that is due, one after the other on one thread of its own: a machine
    /// that does not answer holds up neither the caller nor the scheduler.
    fn tell_due(self: &Arc<Self>) {
        if self.next_due().is_none() || self.rx.telling.swap(true, Ordering::SeqCst) {
            return;
        }
        let rt = self.clone();
        self.life.spawn("seyal-grant-end", move |life| {
            if let Ok(admission) = life.admit() {
                let _scope = admission.enter();
                while !life.stopping()
                    && let Some(r) = rt.next_due()
                {
                    let told = rt.tell(&r);
                    let mut rows = rt.rx.reached.locked();
                    if told {
                        rows.retain(|x| x.id != r.id);
                    } else if let Some(e) = rows
                        .iter_mut()
                        .find(|x| x.id == r.id)
                        .and_then(|x| x.end.as_mut())
                    {
                        let wait = RETRY_SECS << e.tries.min(7);
                        e.due = now().saturating_add(wait.min(MAX_RETRY_SECS));
                        e.tries += 1;
                    }
                }
            }
            rt.rx.telling.store(false, Ordering::SeqCst);
        });
    }

    /// Ends the grant on the other machine. False when that has to be tried again.
    fn tell(&self, r: &Reached) -> bool {
        // A host that was removed cannot be reached any more.
        let Ok(prof) = self.host(&r.host) else {
            return true;
        };
        if self.guard_blocked(&prof.id, false).is_err() {
            return false;
        }
        let socket = r
            .socket
            .as_ref()
            .map_or(String::new(), |s| format!("env SEYAL_SOCKET={} ", quote(s)));
        let params = json!({"token_id": r.id}).to_string();
        let cmd = format!("{socket}seyalctl token.revoke {}", quote(&params));
        match self.host_run(&prof, &cmd, None, TELL_TIMEOUT) {
            Ok(o) => o.status == Some(0) || remote_error(&o.stderr).code == "not_found",
            Err(_) => false,
        }
    }
}
