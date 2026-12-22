//! A grant's work on other machines (F08). `host.api` names the calling grant to the other daemon
//! by an id made for that machine alone, and that daemon counts what the call starts as the
//! grant's (`grant_work.rs`). When the grant ends here the other daemon is told (`token.revoke` of
//! that id) and stops the work. One that cannot be reached is tried again, and it ends the grant
//! by itself when the token expires. What is still to be told is kept on disk (`grants-there.json`),
//! so a restart here changes nothing; the other side is in memory like the rest of its ownership.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, atomic::Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use crate::{
    access::Caller,
    proto::ErrorBody,
    remote::{host_calls::remote_error, profile::Profile, quote, ssh::Transport},
    runtime::{HANDED_OFF, Runtime, err},
    security::{
        held::{ID_BYTES, is_remote, remote_id},
        token::{MAX_TTL_SECS, now, random_hex},
    },
    store_schema::{self, StoreStatus},
    sync::LockExt,
};

/// Most machines this daemon's own grants may have reached.
const MAX_REACHED: usize = 1024;
const RETRY_SECS: u64 = 30;
const MAX_RETRY_SECS: u64 = 3600;
const TELL_TIMEOUT: Duration = Duration::from_secs(15);

/// On-disk schema of grants-there.json.
const SCHEMA: u32 = 1;

/// A grant of this machine that called another one.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Reached {
    grant: String,
    /// The host as it was called: its profile may be edited or removed before the grant ends.
    host: Profile,
    /// The daemon's socket there, when it was reached over a forward and not the default one.
    socket: Option<String>,
    /// What the grant is called there.
    id: String,
    /// It made a call that may have started something.
    work: bool,
    end: Option<End>,
}

impl Reached {
    fn at(&self, p: &Profile) -> bool {
        self.host.id == p.id && same_machine(&self.host, p)
    }
}

/// Whether two profiles lead to the same account on the same machine.
fn same_machine(a: &Profile, b: &Profile) -> bool {
    (&a.host, &a.user, a.port, &a.proxy_jump) == (&b.host, &b.user, b.port, &b.proxy_jump)
}

/// Where this machine's grants called others, in memory and on disk.
#[derive(Default)]
pub(crate) struct There {
    rows: Vec<Reached>,
    file: Option<PathBuf>,
    pub(crate) store: StoreStatus,
    /// Memory holds what the file does not.
    unsaved: bool,
}

impl There {
    pub(crate) fn load(file: Option<PathBuf>) -> There {
        let (rows, store) = match &file {
            Some(f) => store_schema::open_as::<Vec<Reached>>(f, SCHEMA, &|_, _| None),
            None => (None, StoreStatus::default()),
        };
        let mut rows = rows.unwrap_or_default();
        rows.retain(|r| is_remote(&r.id) && r.host.validate().is_ok());
        There {
            rows,
            file,
            store,
            unsaved: false,
        }
    }
}

/// The other machine is still to be told that the grant ended.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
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
        host: &Profile,
        socket: Option<&str>,
        work: bool,
    ) -> Result<Option<Value>, ErrorBody> {
        let Some(grant) = caller.grant() else {
            return Ok(None);
        };
        let fresh = random_hex(ID_BYTES)
            .map_err(|e| err("internal", format!("no randomness for a grant id: {e}")))?;
        let id = {
            let mut there = self.rx.reached.locked();
            let known = there.rows.iter_mut().find(|r| {
                r.end.is_none() && r.grant == grant && r.at(host) && r.socket.as_deref() == socket
            });
            if let Some(r) = known {
                let id = r.id.clone();
                if work && !r.work {
                    r.work = true;
                    self.save_there(&mut there);
                }
                id
            } else {
                if there.rows.len() >= MAX_REACHED {
                    return Err(err("busy", "too many grants have work on other machines"));
                }
                let id = remote_id(&fresh);
                there.rows.push(Reached {
                    grant: grant.into(),
                    host: host.clone(),
                    socket: socket.map(String::from),
                    id: id.clone(),
                    work,
                    end: None,
                });
                self.save_there(&mut there);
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
    }

    /// Writes the rows. A failure is in `core.health`, and `retry_failed_saves` writes again.
    fn save_there(&self, t: &mut There) {
        let Some(f) = t.file.clone().filter(|_| t.store.frozen.is_none()) else {
            return;
        };
        t.unsaved = true;
        // A successor owns the file now.
        if self.st.persist.locked().frozen.as_deref() == Some(HANDED_OFF) {
            return;
        }
        let r = store_schema::write_value(&f, SCHEMA, &t.rows);
        t.unsaved = r.is_err();
        self.st.note_side_write("grants_there", &r);
    }

    pub(crate) fn retry_save_there(&self) {
        let mut t = self.rx.reached.locked();
        if t.unsaved {
            self.save_there(&mut t);
        }
    }

    /// How many ends of a grant `host` is still to be told.
    pub(crate) fn grants_ending_on(&self, host: &Profile) -> usize {
        let t = self.rx.reached.locked();
        let pending = |r: &&Reached| r.end.is_some() && r.at(host);
        t.rows.iter().filter(pending).count()
    }

    fn told(&self, r: &Reached, outcome: &str) {
        self.emit(
            "token.host_ended",
            json!({"token_id": r.grant, "host_id": r.host.id, "outcome": outcome}),
        );
    }

    /// The `grants` ended: tells the machines where they started work. Returns those hosts.
    pub(crate) fn end_grants_there(self: &Arc<Self>, grants: &[String]) -> Vec<String> {
        let at = now();
        let until: HashMap<&str, u64> = grants
            .iter()
            .map(|g| {
                let end = self
                    .grant_until(g)
                    .unwrap_or_else(|| at.saturating_add(MAX_TTL_SECS));
                (g.as_str(), end)
            })
            .collect();
        let mut hosts = vec![];
        let mut there = self.rx.reached.locked();
        let mut changed = false;
        there.rows.retain_mut(|r| {
            let Some(until) = until.get(r.grant.as_str()).filter(|_| r.end.is_none()) else {
                return true;
            };
            changed = true;
            // Expired: that machine knows by itself. No work: nothing to stop.
            if !r.work || *until <= at {
                return false;
            }
            r.end = Some(End {
                until: *until,
                due: at,
                tries: 0,
            });
            if !hosts.contains(&r.host.id) {
                hosts.push(r.host.id.clone());
            }
            true
        });
        if changed {
            self.save_there(&mut there);
        }
        drop(there);
        self.tell_due();
        hosts
    }

    /// The periodic part: grants that ended unnoticed, and machines to try again.
    pub(crate) fn sweep_grants_there(self: &Arc<Self>) {
        let mut grants: Vec<String> = {
            let there = self.rx.reached.locked();
            let open = there.rows.iter().filter(|r| r.end.is_none());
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
        for r in &mut self.rx.reached.locked().rows {
            if let Some(e) = r.end.as_mut().filter(|_| r.host.id == host) {
                e.due = at;
            }
        }
        self.tell_due();
    }

    fn next_due(&self) -> Option<Reached> {
        let at = now();
        let (over, next) = {
            let mut there = self.rx.reached.locked();
            let past = |r: &mut Reached| r.end.as_ref().is_some_and(|e| e.until <= at);
            let over: Vec<Reached> = there.rows.extract_if(.., past).collect();
            if !over.is_empty() {
                self.save_there(&mut there);
            }
            // The one that has waited longest, so no machine holds up the others for good.
            let due = |r: &Reached| r.end.as_ref().map(|e| e.due).filter(|due| *due <= at);
            let next = there.rows.iter().filter(|r| due(r).is_some());
            (over, next.min_by_key(|r| due(r)).cloned())
        };
        for r in &over {
            self.told(r, "expired");
        }
        next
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
                    let mut there = rt.rx.reached.locked();
                    if told {
                        there.rows.retain(|x| x.id != r.id);
                        rt.save_there(&mut there);
                        drop(there);
                        rt.told(&r, "told");
                        continue;
                    }
                    // What else that daemon is to be told would fail the same way now. Not what
                    // another one there is: this one may be gone for good.
                    let same = |x: &&mut Reached| x.at(&r.host) && x.socket == r.socket;
                    for e in there
                        .rows
                        .iter_mut()
                        .filter(same)
                        .filter_map(|x| x.end.as_mut())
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
        let params = json!({"token_id": r.id});
        let current = self.host(&r.host.id).ok().filter(|p| r.at(p));
        if let Some(p) = &current {
            // Over a forward to that very daemon when one is open: that needs no `seyalctl` there.
            let sock = r.socket.as_ref().and_then(|there| {
                let f = self.rx.fwd.locked();
                let to = |x: &&super::forward::Fwd| x.host_id == p.id && x.target == *there;
                f.items.iter().filter(to).find_map(|x| x.socket.clone())
            });
            if let Some(mut c) = sock.and_then(|s| crate::client::Client::connect(&s).ok())
                && let Ok(Ok(_)) = c.call_checked("token.revoke", params.clone())
            {
                return true;
            }
            if self.guard_blocked(&p.id, false).is_err() {
                return false;
            }
        }
        let socket = r
            .socket
            .as_ref()
            .map_or(String::new(), |s| format!("env SEYAL_SOCKET={} ", quote(s)));
        let cmd = format!(
            "{socket}seyalctl token.revoke {}",
            quote(&params.to_string())
        );
        let out = match current {
            Some(p) => self.host_run(&p, &cmd, None, TELL_TIMEOUT).ok(),
            // The host was removed, or leads to another machine now: a connection of its own that
            // leaves the state of the present host alone.
            None => {
                let mut p = r.host.clone();
                p.managed_control = false;
                self.transport(&p, TELL_TIMEOUT.as_secs())
                    .ok()
                    .and_then(|t| t.run(&cmd, None, TELL_TIMEOUT).ok())
            }
        };
        out.is_some_and(|o| o.status == Some(0) || remote_error(&o.stderr).code == "not_found")
    }
}
