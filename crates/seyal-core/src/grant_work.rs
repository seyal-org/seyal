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
const MAX_LIVE_KIND: usize = 64;

type Entry = (&'static str, String, Option<String>);

impl Runtime {
    pub(crate) fn grant_token() -> Option<String> {
        access::ambient().and_then(|c| c.token)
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

    /// The opt-in may have been turned off (set, reset or a config reload): what adapters started
    /// under one that ended stops now rather than at the next sweep.
    pub(crate) fn opt_in_changed(self: &Arc<Self>) {
        let mut ended: Vec<String> = self.rx.tokens.locked().owned.keys().cloned().collect();
        ended.retain(|id| is_opt_in(id) && !self.grant_alive(id));
        self.stop_work_of(&ended);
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

    /// Off and on again is a new consent: nothing queued or started under the old one counts.
    #[test]
    fn an_opt_in_that_was_turned_off_stays_ended_when_a_new_one_begins() {
        let rt = Runtime::new();
        let set = |on: bool| {
            rt.call("settings.set", json!({"key": "mcp.grant", "value": on}))
                .unwrap();
            rt.settings.locked().opt_in().map(str::to_owned)
        };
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
                p.queue.push_back(crate::agents::Queued {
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
        rt.deliver_next("a", &sid);
        rt.deliver_next("a", &sid);
        let rows = rt.x_per("a", &sid, |p| {
            p.queue
                .iter()
                .map(|q| (q.status, q.delivered_ms.is_some()))
                .collect::<Vec<_>>()
        });
        assert_eq!(rows, [("dropped", false), ("delivered", true)]);
        // A handover or first prompt takes the other way to the terminal.
        let prompt = |text: &str, grant: &str| {
            rt.ext_prompt(json!({"agent": "a", "text": text}), Some(&sid), Some(grant))
        };
        assert_eq!(prompt("prompt-ended", &gone).unwrap_err().code, "denied");
        prompt("prompt-live", &live).unwrap();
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
            p.queue.push_back(crate::agents::Queued {
                id: 1,
                grant: None,
                text: "for-the-new-one".into(),
                queued_ms: 0,
                delivered_ms: None,
                status: "queued",
            });
        });
        rt.drop_queued("a", &old, |_| true);
        rt.deliver_next("a", &old);
        let now = rt.x_inner(|i| {
            let p = &i.per["a"];
            let q: Vec<_> = p.queue.iter().map(|q| q.status).collect();
            (p.session.clone(), p.alias.clone(), q)
        });
        assert_eq!(now, (new.clone(), Some("kept".into()), vec!["queued"]));
        // The same calls for the agent that is there do act.
        rt.drop_queued("a", &new, |_| true);
        assert_eq!(rt.x_per("a", &new, |p| p.queue[0].status), "dropped");
    }
}
