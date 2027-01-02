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

pub(crate) mod handoff;

use std::sync::Arc;

use serde_json::{Value, json};

use crate::{
    access,
    profiles::is_opt_in,
    proto::ErrorBody,
    runtime::{Runtime, err},
    sync::LockExt,
};

/// Most live jobs and agents one grant may have started at a time. Well below the runtime's own
/// job table (256), so one grant can never fill the person's share of it.
const MAX_LIVE: usize = 64;
const _: () = assert!(MAX_LIVE * 2 <= 256);
/// Most live sessions, forwards or host connections of each kind one grant may have started.
pub(crate) const MAX_LIVE_KIND: usize = 64;

type Entry = (&'static str, String, Option<String>);

fn count_live_work(entries: &[Entry]) -> usize {
    entries
        .iter()
        .filter(|entry| matches!(entry.0, "job" | "agent" | "workflow"))
        .count()
}

thread_local! {
    /// Set while Seyal itself closes work because the grant that started it ended.
    static GRANT_ENDED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` with the grant whose end it is closing work for, so the record of remote activity
/// (`remote::audit`) names that cause instead of anyone's request.
fn as_grant_ended<T>(grant: &str, f: impl FnOnce() -> T) -> T {
    let prev = GRANT_ENDED.with(|g| g.replace(Some(grant.to_string())));
    let out = f();
    GRANT_ENDED.with(|g| *g.borrow_mut() = prev);
    out
}

/// The grant whose end the current call is closing work for, if any.
pub(crate) fn grant_ended() -> Option<String> {
    GRANT_ENDED.with(|g| g.borrow().clone())
}

pub(crate) struct WorkflowReservation<'a> {
    rt: &'a Runtime,
    token: Option<String>,
    id: &'a str,
    worker: &'a str,
}

impl WorkflowReservation<'_> {
    pub(crate) fn commit(mut self) {
        self.token = None;
    }
}

impl Drop for WorkflowReservation<'_> {
    fn drop(&mut self) {
        if let Some(token) = &self.token {
            let mut table = self.rt.st.tokens.locked();
            if let Some(owned) = table.owned.get_mut(token) {
                owned.retain(|entry| {
                    !(entry.0 == "workflow"
                        && entry.1 == self.id
                        && entry.2.as_deref() == Some(self.worker))
                });
                if owned.is_empty() {
                    table.owned.remove(token);
                }
            }
        }
    }
}

impl Runtime {
    fn session_quota_limit(&self) -> usize {
        #[cfg(test)]
        {
            let limit = self
                .test_session_quota
                .load(std::sync::atomic::Ordering::Relaxed);
            if limit != 0 {
                return limit;
            }
        }
        MAX_LIVE_KIND
    }

    /// Validates and records the calling grant while the session table lock is held. That lock is
    /// the publication transaction: concurrent starts cannot both claim the same final slot.
    pub(crate) fn admit_session_publication(
        &self,
        tokens: &mut crate::security::token::Tokens,
        live: &std::collections::HashSet<String>,
        session: &str,
    ) -> Result<bool, ErrorBody> {
        let Some(id) = Self::grant_token() else {
            return Ok(false);
        };
        // An opt-in is checked by `check_session_publication_consent`: that takes the settings
        // lock, which must not be taken under this one.
        if !is_opt_in(&id) && !Self::token_stands(tokens, &id) {
            return Err(err(
                "denied",
                "the grant expired or was revoked before session publication",
            ));
        }
        let owned = tokens.owned.entry(id).or_default();
        owned.retain(|e| e.0 != "session" || live.contains(&e.1));
        let already_owned = owned.iter().any(|e| e.0 == "session" && e.1 == session);
        let limit = self.session_quota_limit();
        let count = owned.iter().filter(|e| e.0 == "session").count();
        if count >= limit && !already_owned {
            return Err(err(
                "busy",
                format!("this grant already has {limit} live sessions; close some first"),
            ));
        }
        if !already_owned {
            owned.push(("session", session.to_string(), None));
        }
        Ok(!already_owned)
    }

    /// Checks opt-in consent outside the token lock, which publication holds through the swap.
    pub(crate) fn check_session_publication_consent(&self) -> Result<(), ErrorBody> {
        let Some(id) = Self::grant_token().filter(|id| is_opt_in(id)) else {
            return Ok(());
        };
        // The very opt-in the caller holds: turned off and on again is another one.
        let stands = || {
            self.grant_alive(&id).then_some(()).ok_or_else(|| {
                err(
                    "denied",
                    "mcp.grant was turned off before session publication",
                )
            })
        };
        stands()?;
        #[cfg(test)]
        self.checkpoint_session_start(crate::runtime::SessionStartCheckpoint::ConsentChecked, None);
        stands()
    }

    /// Rolls back the reservation from a publication transaction that failed its final layout
    /// commit. The caller still holds the token guard, so no concurrent reservation is removed.
    pub(crate) fn rollback_session_publication(
        &self,
        tokens: &mut crate::security::token::Tokens,
        session: &str,
        newly_reserved: bool,
    ) {
        if !newly_reserved {
            return;
        }
        let Some(id) = Self::grant_token() else {
            return;
        };
        if let Some(owned) = tokens.owned.get_mut(&id) {
            owned.retain(|entry| !(entry.0 == "session" && entry.1 == session));
            if owned.is_empty() {
                tokens.owned.remove(&id);
            }
        }
    }

    pub(crate) fn grant_token() -> Option<String> {
        access::ambient().and_then(|c| c.grant().map(String::from))
    }

    /// Whether the grant `id` still stands: a live token of this policy revision, or the very
    /// opt-in it names (turned off and on again is another one).
    pub(crate) fn grant_alive(&self, id: &str) -> bool {
        if is_opt_in(id) {
            self.settings.locked().opt_in() == Some(id)
        } else {
            self.token_active(id)
        }
    }

    pub(crate) fn with_grant_effect<T>(&self, id: &str, effect: impl FnOnce() -> T) -> Option<T> {
        let gate = self.tokens().effect_gate(id);
        let _guard = gate.lock().unwrap_or_else(|p| p.into_inner());
        self.grant_alive(id).then(effect)
    }

    /// Runs `f` only while `grant` stands, and keeps it standing until `f` returns: a revocation
    /// (or turning the opt-in off) waits for `f`, or comes first and `f` does not run (`None`).
    /// `f` holds the token or settings lock, so it must not block or take a runtime lock.
    pub(crate) fn while_granted<T>(&self, grant: Option<&str>, f: impl FnOnce() -> T) -> Option<T> {
        match grant {
            None => Some(f()),
            Some(id) if is_opt_in(id) => {
                let settings = self.settings.locked();
                (settings.opt_in() == Some(id)).then(f)
            }
            Some(id) => {
                let tokens = self.tokens();
                Self::token_stands(&tokens, id).then(f)
            }
        }
    }

    /// Whether one remembered job or agent is still running (an agent only counts if it still
    /// lives in the session recorded: a person's agent of the same name is not the grant's).
    fn work_alive(self: &Arc<Self>, e: &Entry) -> bool {
        match e.0 {
            // Only "no such job" means it is gone; any other answer keeps it tracked.
            "job" => match access::as_embedding(|| self.call("job.get", json!({"job": e.1}))) {
                Ok(j) => j["state"] == "running",
                // A pack that is off stopped its jobs: they are gone.
                Err(e) => e.code != "not_found" && e.code != "disabled",
            },
            "workflow" => self.workflow_is_active(&e.1, e.2.as_deref()),
            "session" | "forward" | "host" => self.thing_alive(e),
            _ => {
                let live_agent = self
                    .agents
                    .locked()
                    .get(&e.1)
                    .is_some_and(|a| Some(&a.session) == e.2.as_ref());
                live_agent
                    || e.0 == "agent"
                        && e.2
                            .as_deref()
                            .is_some_and(|session| self.acp_session_tracked(&e.1, session))
            }
        }
    }

    /// Whether the session is a pane on a saved host, ssh destination or Kubernetes context.
    fn is_target_pane(&self, session: &str) -> bool {
        self.st
            .meta
            .locked()
            .get(session)
            .is_some_and(|m| m.pane_origin.is_some() || m.host.is_some() || m.kube.is_some())
    }

    /// Whether a remembered session, forward or host connection still exists.
    fn thing_alive(&self, e: &Entry) -> bool {
        match e.0 {
            "session" => self.session(&e.1).is_some(),
            "forward" => self.forward_exists(&e.1),
            _ => self.host_conn_up(&e.1),
        }
    }

    /// Drops finished work from `token`'s list (entries added meanwhile are untouched).
    fn prune_grant_work(self: &Arc<Self>, token: &str) {
        let list: Vec<Entry> = self
            .st
            .tokens
            .locked()
            .owned
            .get(token)
            .cloned()
            .unwrap_or_default();
        let finished: Vec<Entry> = list.into_iter().filter(|e| !self.work_alive(e)).collect();
        if let Some(cur) = self.st.tokens.locked().owned.get_mut(token) {
            cur.retain(|e| !finished.contains(e));
        }
    }

    /// The opt-in may have been turned off (set, reset or a config reload): what adapters started
    /// under one that ended stops now rather than at the next sweep.
    pub(crate) fn opt_in_changed(self: &Arc<Self>) {
        let mut ended: Vec<String> = self.st.tokens.locked().owned.keys().cloned().collect();
        ended.retain(|id| is_opt_in(id) && !self.grant_alive(id));
        self.stop_work_of(&ended);
        self.sweep_grants_there();
    }

    /// Called first by `job.start` and `agent.start`: refuses the start when the calling grant
    /// already has [`MAX_LIVE`] live things.
    pub(crate) fn grant_work_admit(self: &Arc<Self>) -> Result<(), ErrorBody> {
        let Some(token) = Self::grant_token() else {
            return Ok(());
        };
        if self.grant_live_work(&token) < MAX_LIVE {
            return Ok(());
        }
        self.prune_grant_work(&token);
        if self.grant_live_work(&token) >= MAX_LIVE {
            return Err(err(
                "busy",
                format!("this grant already has {MAX_LIVE} live jobs and agents; stop some first"),
            ));
        }
        Ok(())
    }

    fn grant_live_work(&self, token: &str) -> usize {
        self.st
            .tokens
            .locked()
            .owned
            .get(token)
            .map_or(0, |entries| count_live_work(entries))
    }

    /// Pruning can inspect workflow runs, so it must happen before taking the run lock.
    /// The reservation below makes the capacity decision.
    pub(crate) fn prune_workflow_grant_work(self: &Arc<Self>) {
        if let Some(token) = Self::grant_token()
            && self.grant_live_work(&token) >= MAX_LIVE
        {
            self.prune_grant_work(&token);
        }
    }

    /// Take one slot before publishing a run or starting its worker.
    pub(crate) fn reserve_workflow_run<'a>(
        &'a self,
        id: &'a str,
        worker: &'a str,
    ) -> Result<WorkflowReservation<'a>, ErrorBody> {
        let mut reservation = WorkflowReservation {
            rt: self,
            token: None,
            id,
            worker,
        };
        if let Some(token) = Self::grant_token() {
            let opt_in = is_opt_in(&token);
            let ended = || err("denied", "the workflow caller's grant has ended");
            if opt_in && !self.grant_alive(&token) {
                return Err(ended());
            }
            let mut tokens = self.st.tokens.locked();
            if !opt_in && !Self::token_stands(&tokens, &token) {
                return Err(ended());
            }
            let owned = tokens.owned.entry(token.clone()).or_default();
            // The run lock excludes another live worker for this ID. Rotate the
            // charge so a pending prune for its earlier worker cannot remove it.
            owned.retain(|entry| !(entry.0 == "workflow" && entry.1 == id));
            if count_live_work(owned) >= MAX_LIVE {
                return Err(err("busy", "this grant has reached its live work limit"));
            }
            owned.push(("workflow", id.to_owned(), Some(worker.to_owned())));
            reservation.token = Some(token);
        }
        Ok(reservation)
    }

    /// Like [`Self::grant_work_admit`] for sessions, forwards and host connections, each kind with
    /// its own bound (so a grant's agents never use up its room for sessions): refuses the start
    /// when the calling grant already has [`MAX_LIVE_KIND`] live ones of `kind`.
    pub(crate) fn grant_kind_admit(&self, kind: &'static str) -> Result<(), ErrorBody> {
        let Some(token) = Self::grant_token() else {
            return Ok(());
        };
        let count = |me: &Self| {
            me.st
                .tokens
                .locked()
                .owned
                .get(&token)
                .map_or(0, |l| l.iter().filter(|e| e.0 == kind).count())
        };
        let limit = if kind == "session" {
            self.session_quota_limit()
        } else {
            MAX_LIVE_KIND
        };
        if count(self) >= limit {
            let gone: Vec<Entry> = {
                let t = self.st.tokens.locked();
                t.owned.get(&token).cloned().unwrap_or_default()
            }
            .into_iter()
            .filter(|e| e.0 == kind && !self.thing_alive(e))
            .collect();
            if let Some(cur) = self.st.tokens.locked().owned.get_mut(&token) {
                cur.retain(|e| !gone.contains(e));
            }
        }
        if count(self) >= limit {
            return Err(err(
                "busy",
                format!("this grant already has {limit} live {kind}s; close some first"),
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
        let Some(token) = Self::grant_token() else {
            return;
        };
        self.st
            .tokens
            .locked()
            .owned
            .entry(token.clone())
            .or_default()
            .push((kind, id.to_string(), session));
        if !self.grant_alive(&token) {
            self.stop_work_of(&[token]);
        }
    }

    /// Records work for a private capability whose exact stored token was carried through an
    /// internal typed path. The ID comes from that permit, never from request JSON.
    pub(crate) fn note_owned_for(
        self: &Arc<Self>,
        token: &str,
        kind: &'static str,
        id: &str,
        session: Option<String>,
    ) {
        self.st
            .tokens
            .locked()
            .owned
            .entry(token.to_owned())
            .or_default()
            .push((kind, id.to_owned(), session));
        if !self.grant_alive(token) {
            self.stop_work_of(&[token.to_owned()]);
        }
    }

    /// Cancels the jobs and closes the agents started under any of `tokens`. Returns what was
    /// stopped and what is deliberately left.
    pub(crate) fn stop_work_of(self: &Arc<Self>, tokens: &[String]) -> Value {
        // Each entry with the grant it belonged to, for the record of remote activity.
        let work: Vec<(String, Entry)> = {
            let mut t = self.st.tokens.locked();
            tokens
                .iter()
                .flat_map(|id| {
                    let owned = t.owned.remove(id).unwrap_or_default();
                    owned.into_iter().map(|e| (id.clone(), e))
                })
                .collect()
        };
        let there = self.end_grants_there(tokens);
        let (mut jobs, mut agents) = (vec![], vec![]);
        let (mut sessions, mut forwards, mut hosts) = (vec![], vec![], vec![]);
        let mut kept: Vec<String> = vec![];
        let mut panes_kept: Vec<String> = vec![];
        let close_target_panes = self
            .settings
            .locked()
            .get("connections.revoke_close_panes")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        // Jobs and agents first (closing an agent's session under it would race its own close),
        // then sessions, then forwards, and the connections that carried them last.
        let rank = |k: &str| match k {
            "job" | "workflow" => 0,
            "agent" => 1,
            "session" => 2,
            "forward" => 3,
            _ => 4,
        };
        let mut work = work;
        work.sort_by_key(|(_, e)| rank(e.0));
        let mut failed = Vec::new();
        for (grant, e) in work {
            // The runtime stops work it was told to stop; the revoking caller's own scopes are not
            // what authorizes cancelling the revoked caller's job.
            let stopped = access::as_embedding(|| match e.0 {
                "job" => self.call("job.cancel", json!({"job": e.1})).is_ok(),
                "workflow" => self.call("workflow.stop", json!({"run_id": e.1})).is_ok(),
                "session" => {
                    // CONN-012: a pane on a saved host, ssh destination or Kubernetes context stays
                    // unless the person asked for them to close with the grant.
                    if !close_target_panes && self.is_target_pane(&e.1) {
                        panes_kept.push(e.1.clone());
                        false
                    } else {
                        self.work_alive(&e)
                            && self.call("session.close", json!({"session": e.1})).is_ok()
                    }
                }
                "forward" => {
                    self.work_alive(&e)
                        && as_grant_ended(&grant, || {
                            self.call("forward.close", json!({"forward_id": e.1}))
                        })
                        .is_ok()
                }
                "host" => {
                    // Disconnecting closes every forward on the host. Forwards the grant opened
                    // are already closed (they sort first); one that remains is someone else's.
                    let others = self.host_has_forwards(&e.1);
                    if others {
                        kept.push(e.1.clone());
                    }
                    !others
                        && self.work_alive(&e)
                        && self
                            .call("host.disconnect", json!({"host_id": e.1}))
                            .is_ok()
                }
                _ => {
                    if !self.work_alive(&e) {
                        false
                    } else if e.0 == "agent" {
                        e.2.as_deref()
                            .is_some_and(|session| self.close_owned_agent(&e.1, session).is_ok())
                    } else {
                        self.call("agent.close", json!({"agent": e.1})).is_ok()
                    }
                }
            });
            if stopped {
                match e.0 {
                    "workflow" => continue,
                    "job" => &mut jobs,
                    "session" => &mut sessions,
                    "forward" => &mut forwards,
                    "host" => &mut hosts,
                    _ => &mut agents,
                }
                .push(e.1);
            } else {
                failed.push((grant, e));
            }
        }
        for (grant, entry) in failed {
            if self.work_alive(&entry) {
                let mut tokens = self.st.tokens.locked();
                let owned = tokens.owned.entry(grant).or_default();
                if !owned.contains(&entry) {
                    owned.push(entry);
                }
            }
        }
        // Only now: ending the grant's own connections would cut the notice short.
        self.tell_due();
        json!({"jobs_cancelled": jobs, "agents_closed": agents, "sessions_closed": sessions,
            "forwards_closed": forwards, "hosts_disconnected": hosts, "hosts_kept": kept,
            "ending_on_hosts": there,
            "panes_kept": panes_kept,
            "residual": "sessions, forwards and connections that someone else started are not the grant's and stay; a host connection stays while another caller's forwards are open on it (hosts_kept)"})
    }

    /// The periodic sweep: stops the work of grants that ended without anyone saying so (expired,
    /// or the opt-in turned off while no request arrived) and forgets finished work.
    pub(crate) fn sweep_grant_work(self: &Arc<Self>) {
        let tokens: Vec<String> = self.st.tokens.locked().owned.keys().cloned().collect();
        let (dead, alive): (Vec<String>, Vec<String>) =
            tokens.into_iter().partition(|t| !self.grant_alive(t));
        if !dead.is_empty() {
            self.stop_work_of(&dead);
        }
        for t in alive {
            self.prune_grant_work(&t);
        }
        self.st.tokens.locked().owned.retain(|_, v| !v.is_empty());
        self.sweep_grants_there();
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

    #[test]
    fn workflows_competing_for_the_last_grant_slot_admit_one_owner() {
        let rt = Runtime::new();
        let (caller, token) = token_caller(&rt);
        let dir = crate::test_support::unique_dir("workflow-grant-slot");
        rt.call("files.roots", json!({"set":[dir]})).unwrap();
        rt.call(
            "workflow.save",
            json!({
                "id":"sample",
                "source":"name = 'Sample'\nplace = 'mac'\n[[steps]]\ncommand = 'exec sleep 30'"
            }),
        )
        .unwrap();
        let job = rt
            .call("job.start", json!({"argv":["sleep","30"]}))
            .unwrap();
        let job_id = job["job"].as_str().unwrap().to_owned();
        // Use one real live process as the quota fixture so pruning preserves these slots.
        rt.st
            .tokens
            .locked()
            .owned
            .insert(token.clone(), vec![("job", job_id, None); MAX_LIVE - 1]);
        let barrier = std::sync::Barrier::new(2);
        let (first, second) = std::thread::scope(|threads| {
            let start = || {
                barrier.wait();
                access::with_caller(Some(caller.clone()), || {
                    rt.call(
                        "workflow.run",
                        json!({"id":"sample","cwd":dir,"shell":"bash"}),
                    )
                })
            };
            let first = threads.spawn(start);
            let second = threads.spawn(start);
            (first.join().unwrap(), second.join().unwrap())
        });
        let run = match (first, second) {
            (Ok(run), Err(error)) | (Err(error), Ok(run)) => {
                assert_eq!(error.code, "busy");
                run
            }
            other => panic!("expected one available slot: {other:?}"),
        };
        let listed =
            access::with_caller(Some(caller), || rt.call("workflow.runs", json!({}))).unwrap();
        assert_eq!(listed.as_array().unwrap().len(), 1);
        assert_eq!(listed[0]["run_id"], run["run_id"]);
        assert_eq!(rt.grant_live_work(&token), MAX_LIVE);
        let closed = rt.shutdown(std::time::Duration::from_secs(5));
        assert_eq!(closed.abandoned_threads, 0);
        drop(rt);
        crate::test_support::remove_own(dir).unwrap();
    }

    struct StartGate {
        arrived: std::sync::Mutex<usize>,
        changed: std::sync::Condvar,
    }

    impl StartGate {
        fn rendezvous(&self) {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut arrived = self.arrived.lock().unwrap();
            *arrived += 1;
            self.changed.notify_all();
            while *arrived < 2 {
                let remaining = until.saturating_duration_since(std::time::Instant::now());
                assert!(!remaining.is_zero(), "session start checkpoint timed out");
                let (next, result) = self.changed.wait_timeout(arrived, remaining).unwrap();
                arrived = next;
                assert!(
                    !result.timed_out() || *arrived >= 2,
                    "session start checkpoint timed out"
                );
            }
        }
    }

    fn child_argv() -> Vec<String> {
        vec!["/bin/sh".into(), "-c".into(), "exec sleep 30".into()]
    }

    fn wait_for_child_exit(pid: i32) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while crate::platform::sys::exists(pid) {
            assert!(std::time::Instant::now() < until, "child was not reaped");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn failed_saved_host_layout_commit_releases_only_its_quota_reservation() {
        let rt = Runtime::new();
        let mut tokens = crate::security::token::Tokens::default();
        tokens.owned.insert(
            "grant".into(),
            vec![
                ("session", "kept-session".into(), None),
                ("session", "rejected-session".into(), None),
            ],
        );
        let mut caller = Caller::full();
        caller.token = Some("grant".into());
        access::with_caller(Some(caller), || {
            rt.rollback_session_publication(&mut tokens, "rejected-session", true)
        });
        assert_eq!(
            tokens.owned["grant"],
            vec![("session", "kept-session".into(), None)]
        );
    }

    #[test]
    fn concurrent_real_session_starts_reserve_the_last_grant_slot_atomically() {
        let rt = Runtime::new();
        let (caller, token) = token_caller(&rt);
        rt.test_session_quota
            .store(2, std::sync::atomic::Ordering::Relaxed);
        let seed = access::with_caller(Some(caller.clone()), || {
            rt.call("session.create", json!({"argv": child_argv()}))
        })
        .unwrap();
        let initial_seq = rt.last_seq();
        let gate = Arc::new(StartGate {
            arrived: std::sync::Mutex::new(0),
            changed: std::sync::Condvar::new(),
        });
        let pids = Arc::new(std::sync::Mutex::new(Vec::new()));
        *rt.session_start_checkpoint.lock().unwrap() = Some(Arc::new({
            let gate = Arc::clone(&gate);
            let pids = Arc::clone(&pids);
            move |_, point, pid| {
                if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    if let Some(pid) = pid {
                        pids.lock().unwrap().push(pid);
                    }
                    gate.rendezvous();
                }
            }
        }));
        let run = || {
            let rt = Arc::clone(&rt);
            let caller = caller.clone();
            std::thread::spawn(move || {
                access::with_caller(Some(caller), || {
                    rt.call("session.create", json!({"argv": child_argv()}))
                })
            })
        };
        let first = run();
        let second = run();
        let results = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let loser = results
            .iter()
            .find_map(|r| r.as_ref().err())
            .expect("one start must lose the quota race");
        assert_eq!(loser.code, "busy");
        assert!(loser.message.contains("live sessions"));
        assert_eq!(rt.sessions.locked().len(), 2);
        assert_eq!(rt.st.meta.locked().len(), 2);
        assert_eq!(
            rt.tokens().owned[&token]
                .iter()
                .filter(|e| e.0 == "session")
                .count(),
            2
        );
        assert!(rt.model.locked().panes.is_empty());
        assert_eq!(
            rt.events_after(initial_seq, std::time::Duration::ZERO)
                .iter()
                .filter(|event| event.kind == "session.created")
                .count(),
            1
        );
        let pids = pids.lock().unwrap().clone();
        assert_eq!(pids.len(), 2);
        let winner = results
            .iter()
            .find_map(|result| result.as_ref().ok())
            .expect("one session must publish");
        let winner_id = winner["session"].as_str().expect("published session id");
        let winner_pid = rt
            .session(winner_id)
            .and_then(|session| session.pids().0)
            .and_then(|pid| i32::try_from(pid).ok())
            .expect("published session child pid");
        assert!(pids.contains(&winner_pid));
        assert!(crate::platform::sys::exists(winner_pid));
        let rejected_pid = pids
            .into_iter()
            .find(|pid| *pid != winner_pid)
            .expect("rejected start child pid");
        wait_for_child_exit(rejected_pid);
        assert!(rt.session(seed["session"].as_str().unwrap()).is_some());
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    /// Turns `mcp.grant` on or off; the id of the opt-in then in force.
    fn opt_in(rt: &Arc<Runtime>, on: bool) -> Option<String> {
        rt.call("settings.set", json!({"key": "mcp.grant", "value": on}))
            .unwrap();
        rt.settings.locked().opt_in().map(str::to_owned)
    }

    #[test]
    fn a_session_starts_only_under_the_opt_in_in_force_and_is_recorded_under_it() {
        let rt = Runtime::new();
        let start = |id: &str| {
            let mut caller = Caller::full();
            caller.token = Some(id.to_owned());
            access::with_caller(Some(caller), || {
                rt.call("session.create", json!({"argv": child_argv()}))
            })
        };
        let first = opt_in(&rt, true).expect("on");
        let kept = start(&first).unwrap()["session"].clone();
        assert_eq!(rt.tokens().owned[&first][0].1, kept.as_str().unwrap());
        assert_eq!(opt_in(&rt, false), None);
        assert!(rt.sessions.locked().is_empty(), "opting out ends it");
        let second = opt_in(&rt, true).expect("on again");
        assert_eq!(start(&first).unwrap_err().code, "denied");
        assert!(rt.sessions.locked().is_empty());
        assert!(!rt.tokens().owned.contains_key(&first));
        start(&second).unwrap();
        rt.stop_work_of(&[second]);
    }

    #[test]
    fn shared_opt_out_between_consent_check_and_publication_reaps_the_child() {
        let rt = Runtime::new();
        let mut caller = Caller::full();
        caller.token = Some(opt_in(&rt, true).expect("on"));
        let child_pid = Arc::new(std::sync::Mutex::new(None));
        let opt_out = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let opt_out_call = Arc::new(std::sync::Mutex::new(None));
        let runtime = Arc::downgrade(&rt);
        *rt.session_start_checkpoint.locked() = Some(Arc::new({
            let child_pid = Arc::clone(&child_pid);
            let opt_out = Arc::clone(&opt_out);
            let opt_out_call = Arc::clone(&opt_out_call);
            move |_, point, pid| {
                if point == crate::runtime::SessionStartCheckpoint::ConsentChecked {
                    let Some(rt) = runtime.upgrade() else {
                        return;
                    };
                    let test_runtime = Arc::clone(&rt);
                    let opt_out = Arc::clone(&opt_out);
                    let call = std::thread::spawn(move || {
                        let result = access::as_embedding(|| {
                            test_runtime
                                .call("settings.set", json!({"key":"mcp.grant", "value":false}))
                        });
                        opt_out.store(result.is_ok(), std::sync::atomic::Ordering::Release);
                    });
                    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
                    while rt.mcp_grant_enabled() && std::time::Instant::now() < until {
                        std::thread::yield_now();
                    }
                    *opt_out_call.lock().unwrap() = Some(call);
                } else if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    *child_pid.lock().unwrap() = pid;
                }
            }
        }));
        let cursor = rt.last_seq();
        let error = access::with_caller(Some(caller), || {
            rt.call("session.create", json!({"argv": child_argv()}))
                .unwrap_err()
        });
        assert_eq!(error.code, "denied");
        if let Some(call) = opt_out_call.lock().unwrap().take() {
            call.join().unwrap();
        }
        assert!(opt_out.load(std::sync::atomic::Ordering::Acquire));
        assert_eq!(rt.sessions.locked().len(), 0);
        assert!(rt.st.meta.locked().is_empty());
        assert!(rt.model.locked().panes.is_empty());
        assert!(rt.st.tokens.locked().owned.is_empty());
        let events = rt.events_after(cursor, std::time::Duration::ZERO);
        assert!(events.iter().any(|event| {
            event.kind == "settings.changed"
                && event.data["key"] == "mcp.grant"
                && event.data["value"] == false
        }));
        assert!(
            events
                .iter()
                .all(|event| { event.kind != "session.created" && event.kind != "layout.changed" })
        );
        wait_for_child_exit(child_pid.lock().unwrap().expect("started child pid"));
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    #[test]
    fn rejected_cleanup_saturation_refuses_before_fork_or_pane_token_issue() {
        let rt = Runtime::new();
        rt.test_rejected_cleanup_saturated
            .store(true, std::sync::atomic::Ordering::Release);
        let starts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        *rt.session_start_checkpoint.locked() = Some(Arc::new({
            let starts = Arc::clone(&starts);
            move |_, point, _| {
                if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    starts.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }));
        let error = rt
            .call("pane.new", json!({"argv": child_argv()}))
            .unwrap_err();
        assert_eq!(error.code, "busy");
        assert!(error.message.contains("cleanup is at capacity"));
        assert_eq!(starts.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert!(rt.sessions.locked().is_empty());
        assert!(rt.model.locked().panes.is_empty());
        assert!(rt.tokens().items.is_empty());
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    fn fake_agent(rt: &Arc<Runtime>, name: &str, session: &str) {
        let now = std::time::Instant::now();
        rt.agents.locked().insert(
            name.to_string(),
            crate::agent::Agent {
                run: crate::agents::runs::Identity::observed(),
                name: name.into(),
                kind: "x".into(),
                pane: None,
                session: session.into(),
                unplaced_start: false,
                discovered_pgid: None,
                parent: None,
                role: None,
                lifetime: Default::default(),
                report: None,
                approval_guard: None,
                submission_generation: 0,
                report_generation: 0,
                submission_report: None,
                submission_seq: 0,
                awaiting_reported_idle: false,
                reported_work: None,
                completion_emitted: false,
                provider_session: None,
                observed_provider_session: None,
                transcript: None,
                created: now,
                state_since: now,
                state_since_ms: crate::agents::now_ms(),
                observed_work_ended: None,
                last_state: crate::agent::State::Unknown,
                last_display_state: crate::agent::State::Unknown,
                last_wait: None,
                wait_since: now,
                turn_record: Default::default(),
                conversation: Default::default(),
            },
        );
    }

    #[test]
    fn a_full_table_of_live_work_refuses_the_next_start_and_finished_work_makes_room() {
        let rt = Runtime::new();
        let (caller, id) = token_caller(&rt);
        for i in 0..MAX_LIVE {
            fake_agent(&rt, &format!("a{i}"), &format!("s{i}"));
            rt.st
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
        assert_eq!(rt.st.tokens.locked().owned[&id].len(), MAX_LIVE - 1);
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
        assert!(rt.st.tokens.locked().owned.contains_key(&id));
        rt.sweep_grant_work();
        assert!(
            rt.st.tokens.locked().owned.contains_key(&id),
            "a live grant keeps its work"
        );
        for g in rt.st.tokens.locked().items.iter_mut() {
            g.expires = crate::security::token::now();
        }
        rt.sweep_grant_work();
        assert!(
            !rt.st.tokens.locked().owned.contains_key(&id),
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
            let t = rt.st.tokens.locked();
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

    fn revoke(rt: &Arc<Runtime>, id: &str) {
        rt.call("token.revoke", json!({"token_id": id})).unwrap();
    }

    #[test]
    fn a_revocation_waits_for_a_delivery_under_way_and_stops_every_later_one() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let rt = Runtime::new();
        let (_, id) = token_caller(&rt);
        let revoked = Arc::new(AtomicBool::new(false));
        let (started_tx, started) = std::sync::mpsc::channel();
        let revoker = rt
            .while_granted(Some(&id), || {
                let (rt, id, done) = (rt.clone(), id.clone(), revoked.clone());
                let t = std::thread::spawn(move || {
                    started_tx.send(()).unwrap();
                    revoke(&rt, &id);
                    done.store(true, SeqCst);
                });
                started.recv().unwrap();
                std::thread::sleep(std::time::Duration::from_millis(200));
                assert!(!revoked.load(SeqCst), "revoked in the middle of a delivery");
                t
            })
            .expect("the grant stood when the delivery began");
        revoker.join().unwrap();
        assert_eq!(rt.while_granted(Some(&id), || ()), None);
        assert_eq!(
            rt.while_granted(None, || ()),
            Some(()),
            "no grant, no limit"
        );
    }

    #[test]
    fn a_grant_effect_gate_serializes_the_final_effect_with_canonical_revocation() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        for by_subject in [false, true] {
            let rt = Runtime::new();
            let (_, id) = token_caller(&rt);
            let (entered_tx, entered_rx) = std::sync::mpsc::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let effect_rt = rt.clone();
            let effect_id = id.clone();
            let effect = std::thread::spawn(move || {
                effect_rt.with_grant_effect(&effect_id, || {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    "written"
                })
            });
            entered_rx.recv().unwrap();

            let finished = Arc::new(AtomicBool::new(false));
            let revoke_rt = rt.clone();
            let revoke_id = id.clone();
            let revoke_finished = finished.clone();
            let revoke = std::thread::spawn(move || {
                if by_subject {
                    revoke_rt
                        .call("token.revoke_subject", json!({"subject":"bot"}))
                        .unwrap();
                } else {
                    revoke(&revoke_rt, &revoke_id);
                }
                revoke_finished.store(true, SeqCst);
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(
                !finished.load(SeqCst),
                "revocation passed an active exact write (subject={by_subject})"
            );
            release_tx.send(()).unwrap();
            assert_eq!(effect.join().unwrap(), Some("written"));
            revoke.join().unwrap();
            assert_eq!(rt.with_grant_effect(&id, || ()), None);
        }
    }

    /// Off and on again is a new consent: nothing queued or started under the old one counts.
    #[test]
    fn an_opt_in_that_was_turned_off_stays_ended_when_a_new_one_begins() {
        let rt = Runtime::new();
        let set = |on: bool| opt_in(&rt, on);
        let stands = |id: &str| {
            let alive = rt.grant_alive(id);
            assert_eq!(rt.while_granted(Some(id), || ()).is_some(), alive);
            alive
        };
        let first = set(true).expect("on");
        assert_eq!(set(true).as_ref(), Some(&first), "still the same opt-in");
        assert!(stands(&first));
        assert_eq!(set(false), None);
        assert!(!stands(&first));
        let second = set(true).expect("on again");
        assert!(stands(&second));
        assert!(!stands(&first), "the first opt-in came back");
        // The bare marker (stored by an older version) is not a name for whichever is in force.
        assert!(!stands(crate::profiles::OPT_IN_TOKEN));
        // A reset to the default (on) keeps the opt-in, and after an off begins another.
        rt.call("settings.reset", json!({"key": "mcp.grant"}))
            .unwrap();
        assert!(stands(&second));
        set(false);
        rt.call("settings.reset", json!({"key": "mcp.grant"}))
            .unwrap();
        assert!(!stands(&second));
    }

    /// The pump looks at the grants, then picks a reply; one can be queued, or its grant can end,
    /// in between. The step that types decides for the reply it has in hand.
    #[test]
    fn delivery_checks_the_grant_of_the_very_reply_it_types() {
        let rt = Runtime::new();
        let sid = rt
            .call("session.create", json!({"argv": ["/bin/cat"]}))
            .unwrap()["session"]
            .as_str()
            .unwrap()
            .to_string();
        fake_agent(&rt, "a", &sid);
        let (_, gone) = token_caller(&rt);
        let (_, live) = token_caller(&rt);
        rt.x_per("a", &sid, |p| {
            for (id, grant, text) in [(1, &gone, "from-ended"), (2, &live, "from-live")] {
                p.team().queue.push_back(crate::agents::team::Queued {
                    id,
                    grant: Some(grant.clone()),
                    text: text.into(),
                    queued_ms: 0,
                    delivered_ms: None,
                    status: "queued",
                });
            }
        });
        revoke(&rt, &gone);
        // Each pass reads the screen again, as the pump does; it may still be starting.
        let pass = |waiting: usize| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                if let Ok((.., evidence)) = rt.x_state_with_evidence("a", Some(&sid)) {
                    rt.deliver_next("a", &sid, evidence);
                }
                let left = rt.x_per("a", &sid, |p| {
                    p.team()
                        .queue
                        .iter()
                        .filter(|q| q.status == "queued")
                        .count()
                });
                if left == waiting {
                    break;
                }
                assert!(std::time::Instant::now() < end, "{left} still queued");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        };
        pass(1);
        pass(0);
        let rows = rt.x_per("a", &sid, |p| {
            p.team()
                .queue
                .iter()
                .map(|q| (q.status, q.delivered_ms.is_some()))
                .collect::<Vec<_>>()
        });
        assert_eq!(rows, [("dropped", false), ("delivered", true)]);
        // A handover or first prompt takes the other way to the terminal.
        let prompt = |text: &str, grant: &str| {
            rt.ext_prompt(
                json!({"agent": "a", "text": text}),
                Some(&sid),
                false,
                Some(grant),
            )
        };
        assert_eq!(prompt("prompt-ended", &gone).unwrap_err().code, "denied");
        prompt("prompt-live", &live).unwrap();
        // A direct prompt can wait for the screen too, so it carries its caller's grant.
        let direct = |text: &str, grant: &str| {
            let mut c = crate::access::Caller::full();
            c.token = Some(grant.to_owned());
            crate::access::with_caller(Some(c), || {
                rt.call("agent.prompt", json!({"agent": "a", "text": text}))
            })
        };
        assert_eq!(direct("direct-ended", &gone).unwrap_err().code, "denied");
        direct("direct-live", &live).unwrap();
        let text = || {
            rt.call("session.read", json!({"session": sid}))
                .unwrap()
                .to_string()
        };
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !text().contains("prompt-live") {
            assert!(std::time::Instant::now() < end, "{}", text());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(text().contains("from-live"), "{}", text());
        assert!(!text().contains("ended"), "{}", text());
    }

    /// The sweep looks at an agent, then at the grants, then writes. An agent of the same name may
    /// have started in between; its record is not the one the sweep looked at.
    #[test]
    fn a_sweep_that_looked_at_an_earlier_agent_leaves_its_replacement_alone() {
        let rt = Runtime::new();
        let mut sids = (0..2).map(|_| {
            let s = rt.call("session.create", json!({"argv": ["/bin/cat"]}));
            s.unwrap()["session"].as_str().unwrap().to_string()
        });
        let (old, new) = (sids.next().unwrap(), sids.next().unwrap());
        fake_agent(&rt, "a", &old);
        rt.x_per("a", &old, |_| ());
        fake_agent(&rt, "a", &new);
        rt.x_per("a", &new, |p| {
            p.alias = Some("kept".into());
            p.team().queue.push_back(crate::agents::team::Queued {
                id: 1,
                grant: None,
                text: "for-the-new-one".into(),
                queued_ms: 0,
                delivered_ms: None,
                status: "queued",
            });
        });
        rt.drop_queued("a", &old, |_| true);
        let (.., evidence) = rt.x_state_with_evidence("a", Some(&new)).unwrap();
        rt.deliver_next("a", &old, evidence);
        let now = rt.x_inner(|i| {
            let p = i.per.get_mut("a").unwrap();
            let q: Vec<_> = p.team().queue.iter().map(|q| q.status).collect();
            (p.session.clone(), p.alias.clone(), q)
        });
        assert_eq!(now, (new.clone(), Some("kept".into()), vec!["queued"]));
        // The same calls for the agent that is there do act.
        rt.drop_queued("a", &new, |_| true);
        assert_eq!(rt.x_per("a", &new, |p| p.team().queue[0].status), "dropped");
    }
}
