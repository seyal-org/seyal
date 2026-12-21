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
pub(crate) const MAX_LIVE_KIND: usize = 64;

type Entry = (&'static str, String, Option<String>);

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
        let token = Self::grant_token();
        if let Some(id) = token
            .as_deref()
            .filter(|id| *id != crate::profiles::OPT_IN_TOKEN)
        {
            let active = tokens
                .items
                .iter()
                .any(|g| g.id == id && g.authenticatable(crate::security::token::now()));
            if !active {
                return Err(err(
                    "denied",
                    "the grant expired or was revoked before session publication",
                ));
            }
            let owned = tokens.owned.entry(id.to_string()).or_default();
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
            return Ok(!already_owned);
        }

        let opt_in = token.as_deref() == Some(crate::profiles::OPT_IN_TOKEN);
        if !opt_in {
            return Ok(false);
        }
        let owned = tokens
            .owned
            .entry(crate::profiles::OPT_IN_TOKEN.into())
            .or_default();
        owned.retain(|e| e.0 != "session" || live.contains(&e.1));
        let already_owned = owned.iter().any(|e| e.0 == "session" && e.1 == session);
        let limit = self.session_quota_limit();
        if owned.iter().filter(|e| e.0 == "session").count() >= limit && !already_owned {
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
        if Self::grant_token().as_deref() == Some(crate::profiles::OPT_IN_TOKEN) {
            if !self.mcp_grant_enabled() {
                return Err(err(
                    "denied",
                    "mcp.grant was turned off before session publication",
                ));
            }
            #[cfg(test)]
            self.checkpoint_session_start(
                crate::runtime::SessionStartCheckpoint::ConsentChecked,
                None,
            );
            if !self.mcp_grant_enabled() {
                return Err(err(
                    "denied",
                    "mcp.grant was turned off before session publication",
                ));
            }
        }
        Ok(())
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
        let key = if id == crate::profiles::OPT_IN_TOKEN {
            crate::profiles::OPT_IN_TOKEN
        } else {
            id.as_str()
        };
        if let Some(owned) = tokens.owned.get_mut(key) {
            owned.retain(|entry| !(entry.0 == "session" && entry.1 == session));
            if owned.is_empty() {
                tokens.owned.remove(key);
            }
        }
    }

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
            _ => self.host_conn_up(&e.1),
        }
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
        let limit = if kind == "session" {
            self.session_quota_limit()
        } else {
            MAX_LIVE_KIND
        };
        if count(self) >= limit {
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
        self.rx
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

    /// Cancels the jobs and closes the agents started under any of `tokens`. Returns what was
    /// stopped and what is deliberately left.
    pub(crate) fn stop_work_of(self: &Arc<Self>, tokens: &[String]) -> Value {
        let work: Vec<Entry> = {
            let mut t = self.rx.tokens.locked();
            tokens
                .iter()
                .flat_map(|id| t.owned.remove(id).unwrap_or_default())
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
        let mut work = work;
        work.sort_by_key(|e| rank(e.0));
        for e in work {
            // The runtime stops work it was told to stop; the revoking caller's own scopes are not
            // what authorizes cancelling the revoked caller's job.
            let stopped = access::as_embedding(|| match e.0 {
                "job" => self.call("job.cancel", json!({"job": e.1})).is_ok(),
                "session" => {
                    self.work_alive(&e)
                        && self.call("session.close", json!({"session": e.1})).is_ok()
                }
                "forward" => {
                    self.work_alive(&e)
                        && self
                            .call("forward.close", json!({"forward_id": e.1}))
                            .is_ok()
                }
                "host" => {
                    // Disconnecting closes every forward on the host. Forwards the grant opened
                    // are already closed (they sort first); one that remains is someone else's.
                    let others = self.rx.fwd.locked().items.iter().any(|f| f.host_id == e.1);
                    if others {
                        kept.push(e.1.clone());
                    }
                    !others
                        && self.work_alive(&e)
                        && self
                            .call("host.disconnect", json!({"host_id": e.1}))
                            .is_ok()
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
            "residual": "sessions, forwards and connections that someone else started are not the grant's and stay; a host connection stays while another caller's forwards are open on it (hosts_kept)"})
    }

    /// The periodic sweep: stops the work of grants that ended without anyone saying so (expired,
    /// or the opt-in turned off while no request arrived) and forgets finished work.
    pub(crate) fn sweep_grant_work(self: &Arc<Self>) {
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

    #[test]
    fn shared_opt_out_between_consent_check_and_publication_reaps_the_child() {
        let rt = Runtime::new();
        let mut caller = Caller::full();
        caller.token = Some(crate::profiles::OPT_IN_TOKEN.into());
        rt.settings
            .locked()
            .values
            .insert("mcp.grant".into(), serde_json::json!(true));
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
        assert!(rt.rx.tokens.locked().owned.is_empty());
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
                name: name.into(),
                kind: "x".into(),
                pane: None,
                session: session.into(),
                parent: None,
                role: None,
                lifetime: Default::default(),
                report: None,
                submission_generation: 0,
                submission_report: None,
                submission_seq: 0,
                awaiting_reported_idle: false,
                reported_work: None,
                completion_emitted: false,
                provider_session: None,
                transcript: None,
                created: now,
                state_since: now,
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
