//! In-flight work that belongs to a grant (F09): the jobs and agents started under a token (or
//! under the `mcp.grant` opt-in) are remembered at the moment they are created, inside the
//! `job.start` and `agent.start` handlers, so every path that starts one (direct, fan-out,
//! handover, gates, schedules) is covered and none is recorded after the fact. Revoking the grant,
//! its expiry, or turning the opt-in off stops them. So are the sessions it created (`session.create`,
//! `pane.new`, splits and tabs: the programs they started), the forwards it opened and the host
//! connections it brought up (`host.connect` on a connection that was down); a connection another
//! caller already held is not the grant's. Sessions are closed even after a person started using
//! them: a revoked grant's programs do not outlive it.
//!
//! The table is bounded by *live* work: finished jobs and closed agents drop out, and a start that
//! would exceed the bound is refused, never silently left untracked.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::{
    access,
    proto::ErrorBody,
    runtime::{Runtime, err},
    sync::LockExt,
};

/// Most live jobs and agents one grant may have started at a time. Well below the runtime's own
/// job table (256), so one grant can never fill the person's share of it.
const MAX_LIVE: usize = 64;
const _: () = assert!(MAX_LIVE * 2 <= 256);
/// Most live sessions, forwards or host connections of each kind one grant may have started.
const MAX_LIVE_KIND: usize = 64;

type Entry = (&'static str, String, Option<String>);

impl Runtime {
    pub(crate) fn grant_token() -> Option<String> {
        access::ambient().and_then(|c| c.token)
    }

    /// Whether the grant `id` still stands: a live token of this policy revision, or the opt-in.
    fn grant_alive(&self, id: &str) -> bool {
        if id == crate::profiles::OPT_IN_TOKEN {
            self.mcp_grant_enabled()
        } else {
            self.token_active(id)
        }
    }

    /// Whether one remembered job or agent is still running (an agent only counts if it still
    /// lives in the session recorded: a person's agent of the same name is not the grant's).
    fn work_alive(self: &Arc<Self>, e: &Entry) -> bool {
        match e.0 {
            // Only "no such job" means it is gone; any other answer keeps it tracked.
            "job" => match access::as_embedding(|| self.call("job.get", json!({"job": e.1}))) {
                Ok(j) => j["state"] == "running",
                Err(e) => e.code != "not_found",
            },
            "session" | "forward" | "host" => self.thing_alive(e),
            _ => self
                .agents
                .locked()
                .get(&e.1)
                .is_some_and(|a| Some(&a.session) == e.2.as_ref()),
        }
    }

    /// Whether a remembered session, forward or host connection still exists.
    fn thing_alive(&self, e: &Entry) -> bool {
        match e.0 {
            "session" => self.session(&e.1).is_some(),
            "forward" => self.rx.fwd.locked().items.iter().any(|f| f.id == e.1),
            _ => self.owns_master(e),
        }
    }

    fn owns_master(&self, e: &Entry) -> bool {
        self.rx
            .hosts
            .locked()
            .masters
            .get(&e.1)
            .is_some_and(|master| Some(&master.generation) == e.2.as_ref())
    }

    /// Drops finished work from `token`'s list (entries added meanwhile are untouched).
    fn prune_grant_work(self: &Arc<Self>, token: &str) {
        let list: Vec<Entry> = self
            .rx
            .tokens
            .locked()
            .owned
            .get(token)
            .cloned()
            .unwrap_or_default();
        let finished: Vec<Entry> = list.into_iter().filter(|e| !self.work_alive(e)).collect();
        if let Some(cur) = self.rx.tokens.locked().owned.get_mut(token) {
            cur.retain(|e| !finished.contains(e));
        }
    }

    /// The opt-in may have been turned off (set, reset or a config reload): if it is off, what
    /// opted-in adapters started stops now rather than at the next sweep.
    pub(crate) fn opt_in_changed(self: &Arc<Self>) {
        if !self.mcp_grant_enabled() {
            self.stop_work_of(&[crate::profiles::OPT_IN_TOKEN.to_string()]);
        }
    }

    /// Called first by `job.start` and `agent.start`: refuses the start when the calling grant
    /// already has [`MAX_LIVE`] live things.
    pub(crate) fn grant_work_admit(self: &Arc<Self>) -> Result<(), ErrorBody> {
        let Some(token) = Self::grant_token() else {
            return Ok(());
        };
        // Only jobs and agents count here: sessions, forwards and connections have their own
        // bounds (`grant_kind_admit`), so none of them uses up the room for the others.
        let live = |me: &Self| {
            me.rx.tokens.locked().owned.get(&token).map_or(0, |l| {
                l.iter().filter(|e| matches!(e.0, "job" | "agent")).count()
            })
        };
        if live(self) < MAX_LIVE {
            return Ok(());
        }
        self.prune_grant_work(&token);
        if live(self) >= MAX_LIVE {
            return Err(err(
                "busy",
                format!("this grant already has {MAX_LIVE} live jobs and agents; stop some first"),
            ));
        }
        Ok(())
    }

    /// Like [`Self::grant_work_admit`] for sessions, forwards and host connections, each kind with
    /// its own bound (so a grant's agents never use up its room for sessions): refuses the start
    /// when the calling grant already has [`MAX_LIVE_KIND`] live ones of `kind`.
    pub(crate) fn grant_kind_admit(&self, kind: &'static str) -> Result<(), ErrorBody> {
        let Some(token) = Self::grant_token() else {
            return Ok(());
        };
        let count = |me: &Self| {
            me.rx
                .tokens
                .locked()
                .owned
                .get(&token)
                .map_or(0, |l| l.iter().filter(|e| e.0 == kind).count())
        };
        if count(self) >= MAX_LIVE_KIND {
            let gone: Vec<Entry> = {
                let t = self.rx.tokens.locked();
                t.owned.get(&token).cloned().unwrap_or_default()
            }
            .into_iter()
            .filter(|e| e.0 == kind && !self.thing_alive(e))
            .collect();
            if let Some(cur) = self.rx.tokens.locked().owned.get_mut(&token) {
                cur.retain(|e| !gone.contains(e));
            }
        }
        if count(self) >= MAX_LIVE_KIND {
            return Err(err(
                "busy",
                format!("this grant already has {MAX_LIVE_KIND} live {kind}s; close some first"),
            ));
        }
        Ok(())
    }

    /// Records, without checking the grant, a thing the calling grant just started. A grant that
    /// ends before the next sweep is stopped by the sweep.
    pub(crate) fn note_owned_quiet(&self, kind: &'static str, id: &str) {
        if let Some(token) = Self::grant_token() {
            self.rx
                .tokens
                .locked()
                .owned
                .entry(token)
                .or_default()
                .push((kind, id.to_string(), None));
        }
    }

    /// A revoke before registration is caught by the recheck. A later revoke sees the entry.
    pub(crate) fn record_live_session(&self, id: &str) -> Result<(), ErrorBody> {
        if let Some(owner) = self.record_owned("session", id, None)
            && !self.grant_alive(&owner)
        {
            if let Some(entries) = self.rx.tokens.locked().owned.get_mut(&owner) {
                entries.retain(|entry| entry.0 != "session" || entry.1 != id);
            }
            return Err(err(
                "denied",
                "the grant ended while the session was starting",
            ));
        }
        Ok(())
    }

    /// Records work the calling grant just started. Recorded first, checked second: a revoke that
    /// lands before the record is seen by the check and stops the work at once; one that lands
    /// after finds it in the table.
    pub(crate) fn note_owned(
        self: &Arc<Self>,
        kind: &'static str,
        id: &str,
        session: Option<String>,
    ) {
        let owner = self.record_owned(kind, id, session);
        self.stop_if_grant_ended(owner);
    }

    /// Records resource ownership without running cleanup. Callers with resource locks release
    /// them before checking whether the grant ended while the resource was starting.
    pub(crate) fn record_owned(
        &self,
        kind: &'static str,
        id: &str,
        session: Option<String>,
    ) -> Option<String> {
        let token = Self::grant_token()?;
        self.rx
            .tokens
            .locked()
            .owned
            .entry(token.clone())
            .or_default()
            .push((kind, id.to_string(), session));
        Some(token)
    }

    pub(crate) fn stop_if_grant_ended(self: &Arc<Self>, owner: Option<String>) -> bool {
        if let Some(token) = owner
            && !self.grant_alive(&token)
        {
            self.stop_work_of(&[token]);
            return true;
        }
        false
    }

    /// Cancels the jobs and closes the agents started under any of `tokens`. Returns what was
    /// stopped and what is deliberately left.
    pub(crate) fn stop_work_of(self: &Arc<Self>, tokens: &[String]) -> Value {
        let mut work: Vec<_> = {
            let mut t = self.rx.tokens.locked();
            tokens
                .iter()
                .flat_map(|id| {
                    t.owned
                        .remove(id)
                        .unwrap_or_default()
                        .into_iter()
                        .map(move |entry| (id, entry))
                })
                .collect()
        };
        let (mut jobs, mut agents) = (vec![], vec![]);
        let (mut sessions, mut forwards, mut hosts) = (vec![], vec![], vec![]);
        let mut kept: Vec<String> = vec![];
        // Jobs and agents first (closing an agent's session under it would race its own close),
        // then sessions, then forwards, and the connections that carried them last.
        let rank = |k: &str| match k {
            "job" => 0,
            "agent" => 1,
            "session" => 2,
            "forward" => 3,
            _ => 4,
        };
        work.sort_by_key(|(_, e)| rank(e.0));
        for (owner, e) in work {
            let retry = || {
                self.rx
                    .tokens
                    .locked()
                    .owned
                    .entry(owner.clone())
                    .or_default()
                    .push(e.clone());
            };
            // The runtime stops work it was told to stop; the revoking caller's own scopes are not
            // what authorizes cancelling the revoked caller's job.
            let stopped = access::as_embedding(|| match e.0 {
                "job" => self.call("job.cancel", json!({"job": e.1})).is_ok(),
                "session" => {
                    self.work_alive(&e)
                        && self.call("session.close", json!({"session": e.1})).is_ok()
                }
                "forward" => {
                    if !self.work_alive(&e) {
                        return false;
                    }
                    if self
                        .call("forward.close", json!({"forward_id": e.1}))
                        .is_ok()
                    {
                        return true;
                    }
                    if self.work_alive(&e) {
                        retry();
                    }
                    false
                }
                "host" => {
                    let lock = self.rx.connection_lock(&e.1);
                    let _events = self.defer_dispatch();
                    let _connection = lock.locked();
                    if !self.owns_master(&e) {
                        return false;
                    }
                    // The exact generation stays queued until its last forward closes, including
                    // a forward registered while this revoke was waiting for the connection lock.
                    let remains = self.rx.fwd.locked().items.iter().any(|f| f.host_id == e.1);
                    if remains {
                        kept.push(e.1.clone());
                        retry();
                        return false;
                    }
                    if let Ok(profile) = self.host(&e.1) {
                        if self.disconnect(&profile).is_ok() {
                            return true;
                        }
                        // Retry this exact generation on the next sweep. The grant itself stays revoked.
                        retry();
                        kept.push(e.1.clone());
                        false
                    } else {
                        false
                    }
                }
                _ => self.work_alive(&e) && self.call("agent.close", json!({"agent": e.1})).is_ok(),
            });
            if stopped {
                match e.0 {
                    "job" => &mut jobs,
                    "session" => &mut sessions,
                    "forward" => &mut forwards,
                    "host" => &mut hosts,
                    _ => &mut agents,
                }
                .push(e.1);
            }
        }
        json!({"jobs_cancelled": jobs, "agents_closed": agents, "sessions_closed": sessions,
            "forwards_closed": forwards, "hosts_disconnected": hosts, "hosts_kept": kept,
            "residual": "sessions, forwards and connections that someone else started are not the grant's and stay; hosts_kept includes connections with someone else's forwards or retirement pending retry"})
    }

    /// The periodic sweep: stops the work of grants that ended without anyone saying so (expired,
    /// or the opt-in turned off while no request arrived) and forgets finished work.
    pub(crate) fn sweep_grant_work(self: &Arc<Self>) {
        self.reap_ssh_masters();
        let tokens: Vec<String> = self.rx.tokens.locked().owned.keys().cloned().collect();
        let (dead, alive): (Vec<String>, Vec<String>) =
            tokens.into_iter().partition(|t| !self.grant_alive(t));
        if !dead.is_empty() {
            self.stop_work_of(&dead);
        }
        for t in alive {
            self.prune_grant_work(&t);
        }
        self.rx.tokens.locked().owned.retain(|_, v| !v.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::Caller;

    fn token_caller(rt: &Arc<Runtime>) -> (Caller, String) {
        let t = rt
            .call(
                "token.issue",
                json!({"label": "t", "kind": "agent", "subject": "bot", "scopes": ["read", "task", "control"], "ttl_secs": 600}),
            )
            .unwrap();
        let id = t["token_id"].as_str().unwrap().to_string();
        let mut c = Caller::full();
        c.scopes = vec!["read".into(), "task".into(), "control".into()];
        c.token = Some(id.clone());
        (c, id)
    }

    fn fake_agent(rt: &Arc<Runtime>, name: &str, session: &str) {
        let now = std::time::Instant::now();
        rt.agents.locked().insert(
            name.to_string(),
            crate::agent::Agent {
                name: name.into(),
                kind: "x".into(),
                pane: None,
                session: session.into(),
                parent: None,
                role: None,
                lifetime: Default::default(),
                report: None,
                provider_session: None,
                created: now,
                state_since: now,
                last_state: crate::agent::State::Unknown,
                last_wait: None,
                wait_since: now,
            },
        );
    }

    #[test]
    fn a_full_table_of_live_work_refuses_the_next_start_and_finished_work_makes_room() {
        let rt = Runtime::new();
        let (caller, id) = token_caller(&rt);
        for i in 0..MAX_LIVE {
            fake_agent(&rt, &format!("a{i}"), &format!("s{i}"));
            rt.rx
                .tokens
                .locked()
                .owned
                .entry(id.clone())
                .or_default()
                .push(("agent", format!("a{i}"), Some(format!("s{i}"))));
        }
        let start = || {
            access::with_caller(Some(caller.clone()), || {
                rt.call("job.start", json!({"argv": ["/bin/sleep", "30"]}))
            })
        };
        let e = start().unwrap_err();
        assert_eq!(e.code, "busy", "{e:?}");
        // One agent goes away (closed, or replaced by another session): room appears.
        rt.agents.locked().remove("a0");
        fake_agent(&rt, "a1", "another-session");
        let j = start().unwrap();
        assert_eq!(rt.rx.tokens.locked().owned[&id].len(), MAX_LIVE - 1);
        rt.call("job.cancel", json!({"job": j["job"]})).unwrap();
        // A caller with no grant is never limited or tracked.
        assert!(
            rt.call("job.start", json!({"argv": ["/bin/sh", "-c", "exit 0"]}))
                .is_ok()
        );
    }

    #[test]
    fn the_sweep_stops_and_forgets_the_work_of_an_expired_grant() {
        let rt = Runtime::new();
        let (caller, id) = token_caller(&rt);
        let j = access::with_caller(Some(caller), || {
            rt.call("job.start", json!({"argv": ["/bin/sleep", "60"]}))
        })
        .unwrap();
        assert!(rt.rx.tokens.locked().owned.contains_key(&id));
        rt.sweep_grant_work();
        assert!(
            rt.rx.tokens.locked().owned.contains_key(&id),
            "a live grant keeps its work"
        );
        for g in rt.rx.tokens.locked().items.iter_mut() {
            g.expires = crate::security::token::now();
        }
        rt.sweep_grant_work();
        assert!(
            !rt.rx.tokens.locked().owned.contains_key(&id),
            "the entry leaked"
        );
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < end
            && rt.call("job.get", json!({"job": j["job"]})).unwrap()["state"] == "running"
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_ne!(
            rt.call("job.get", json!({"job": j["job"]})).unwrap()["state"],
            "running"
        );
    }

    /// Sessions, forwards and connections have their own bounds: a grant with 64 live sessions can
    /// still start a job, and one grant's sessions never limit another's.
    #[test]
    fn sessions_do_not_use_up_the_room_for_jobs_and_each_kind_is_bounded_per_grant() {
        let rt = Runtime::new();
        let (caller, id) = token_caller(&rt);
        let (other, _) = token_caller(&rt);
        let sess = |c: &Caller| {
            access::with_caller(Some(c.clone()), || {
                rt.call("session.create", json!({"argv": ["/bin/sleep", "60"]}))
            })
        };
        for _ in 0..MAX_LIVE_KIND {
            sess(&caller).unwrap();
        }
        assert_eq!(sess(&caller).unwrap_err().code, "busy");
        // The sessions do not count against jobs and agents...
        let j = access::with_caller(Some(caller.clone()), || {
            rt.call("job.start", json!({"argv": ["/bin/sleep", "30"]}))
        })
        .unwrap();
        // ...and another grant is not limited by this one's.
        sess(&other).unwrap();
        rt.call("job.cancel", json!({"job": j["job"]})).unwrap();
        rt.stop_work_of(&[id]);
    }

    /// An agent takes a session too; that must not halve the agents a grant may have.
    #[test]
    fn a_grant_can_still_have_more_than_half_the_limit_in_agents() {
        let rt = Runtime::new();
        let (caller, id) = token_caller(&rt);
        for i in 0..(MAX_LIVE / 2 + 1) {
            access::with_caller(Some(caller.clone()), || {
                rt.call(
                    "agent.start",
                    json!({"name": format!("a{i}"), "kind": "standin", "argv": ["/bin/sh", "-c", "sleep 60"]}),
                )
            })
            .unwrap_or_else(|e| panic!("agent {i}: {e:?}"));
        }
        let (jobs_agents, sessions) = {
            let t = rt.rx.tokens.locked();
            let l = &t.owned[&id];
            (
                l.iter().filter(|e| matches!(e.0, "job" | "agent")).count(),
                l.iter().filter(|e| e.0 == "session").count(),
            )
        };
        assert_eq!(jobs_agents, MAX_LIVE / 2 + 1);
        assert!(sessions > MAX_LIVE / 2);
        rt.stop_work_of(&[id]);
    }
}
