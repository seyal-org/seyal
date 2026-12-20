//! `agent.*` actions: lifecycle, delegation and waits on top of sessions.

use crate::sync::LockExt;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    agent::{
        Agent, Lifetime, Limits, Report, Source, State, WaitIn, exit_failure, observe, resolve,
        resolve_at, settle_idle, valid_name, wait_for,
    },
    engine::api::{Key, KeyPress, Mods},
    runtime::{CallResult, Runtime, err, params, screen_text},
};
use regex::Regex;

/// A report older than this no longer overrides what the screen shows.
/// How long a report keeps deciding the state. `SEYAL_AGENT_REPORT_TTL_SECS` (1..=3600) changes it
/// for the process, read once.
pub(crate) fn report_ttl() -> Duration {
    static TTL: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *TTL.get_or_init(|| {
        let secs = std::env::var("SEYAL_AGENT_REPORT_TTL_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(120);
        Duration::from_secs(secs.clamp(1, 3600))
    })
}
/// Automation will not write into a prompt a person touched this recently.
/// How long a prompt may take to show any sign of work before it counts as not started.
const START_WINDOW: Duration = Duration::from_secs(5);
const HUMAN_GRACE: Duration = Duration::from_secs(3);
/// Largest prompt one `agent.prompt` sends.
///
/// 32 KiB: a request is at most one 64 KiB control frame with its envelope (F10).
const MAX_PROMPT_BYTES: usize = 32 * 1024;

#[derive(Deserialize)]
struct Start {
    name: String,
    kind: String,
    argv: Option<Vec<String>>,
    #[serde(flatten)]
    place: crate::agents::lifecycle::Place,
    parent: Option<String>,
    role: Option<String>,
    #[serde(default)]
    lifetime: Lifetime,
    /// Resume this provider conversation (known kinds only).
    resume: Option<String>,
}
#[derive(Deserialize)]
struct One {
    agent: String,
}
#[derive(Deserialize)]
struct Prompt {
    agent: String,
    text: String,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    wait: bool,
    timeout_ms: Option<u64>,
}
#[derive(Deserialize)]
struct Wait {
    agents: Vec<String>,
    until: Option<Vec<State>>,
    mode: Option<String>,
    timeout_ms: Option<u64>,
}
#[derive(Deserialize)]
struct Interrupt {
    agent: String,
    #[serde(default)]
    hard: bool,
}
/// Longest status message kept from a report, in bytes.
const REPORT_MESSAGE_MAX: usize = 1000;
/// Longest turn reply kept from a report, in bytes.
const REPLY_MAX: usize = 8192;

#[derive(Deserialize)]
struct Rep {
    agent: String,
    state: State,
    message: Option<String>,
    #[serde(default)]
    seq: u64,
    provider_session: Option<String>,
    /// What the agent said ended its turn; only with idle, done or failed.
    reply: Option<String>,
    /// Why the agent waits: an approval or a question with `blocked`, background work with `idle`.
    wait: Option<WaitIn>,
}

/// The report as far as the pane still bears it out, and whether it was set aside. A login shell
/// back at its prompt (from its own prompt marks) means the program that reported is gone; a
/// newer screen that shows work means a reported approval or question was answered.
fn report_in_force(
    shell_back: bool,
    report: Option<Report>,
    observed: State,
    generation: u64,
    now: Instant,
) -> (Option<Report>, bool) {
    match report {
        Some(r) if shell_back || r.answered_on_screen(observed, generation, now) => (None, true),
        other => (other, false),
    }
}

/// How long observed work must last for its end to count as a finished turn.
const REAL_TURN: Duration = Duration::from_secs(3);

/// Whether a change from `before` to `now_state` is the end of a real turn: work that went
/// idle, after the agent reported it (a Stop hook) or after observed work lasting a few seconds.
/// News only: the agent's state is not changed by it.
pub(crate) fn turn_ended(
    before: State,
    now_state: State,
    source: Source,
    worked: Duration,
) -> bool {
    before == State::Working
        && now_state == State::Idle
        && (source == Source::Reported || worked >= REAL_TURN)
}

impl Runtime {
    /// How long a screen that matches nothing must stand still before it reads idle
    /// (`agent.settle_ms`).
    pub(crate) fn settle_window(&self) -> Duration {
        Duration::from_millis(self.setting_int("agent.settle_ms").clamp(200, 30_000) as u64)
    }

    /// How long reports last now: the report TTL and the ceiling for a pending approval.
    pub(crate) fn report_limits(&self) -> Limits {
        let secs = self.setting_int("agent.wait_max_secs").clamp(60, 86_400) as u64;
        Limits {
            ttl: report_ttl(),
            wait_max: Duration::from_secs(secs),
        }
    }

    /// Marks the agent's report as no longer holding, if it is still the one that was judged
    /// (same time and sequence): a report that arrived meanwhile is never touched.
    fn set_report_aside(&self, name: &str, sid: &str, at: Instant, seq: u64) {
        if let Some(r) = self
            .agents
            .locked()
            .get_mut(name)
            .filter(|a| a.session == sid)
            .and_then(|a| a.report.as_mut())
            .filter(|r| r.at == at && r.seq == seq)
        {
            r.set_aside = true;
        }
    }

    /// Forgets the transcript path of `name` while it still holds `sid`: the occupant is gone.
    fn forget_transcript(&self, name: &str, sid: &str) {
        if let Some(a) = self
            .agents
            .locked()
            .get_mut(name)
            .filter(|a| a.session == sid)
        {
            a.transcript = None;
            a.provider_session = None;
        }
    }

    /// Sets a failed report aside (a new prompt was sent). Any other report is left alone.
    pub(crate) fn clear_failed(&self, name: &str) {
        if let Some(r) = self
            .agents
            .locked()
            .get_mut(name)
            .and_then(|a| a.report.as_mut())
            .filter(|r| r.state == State::Failed)
        {
            r.set_aside = true;
        }
    }

    fn agent_session_report(
        &self,
        name: &str,
        expected: Option<&str>,
    ) -> Result<(String, Option<Report>), crate::proto::ErrorBody> {
        let (sid, report) = {
            let a = self.agents.locked();
            let ag = a
                .get(name)
                .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
            (ag.session.clone(), ag.report.clone())
        };
        self.check_agent_session(name, &sid, expected)?;
        Ok((sid, report))
    }

    /// (state, source, text, session, wait, report_ended, exited) for an agent right now.
    /// `exited`: whether the process had exited in the snapshot the state was judged from, so a
    /// caller never pairs this state with a later look at the process. `report_ended`:
    /// the agent's report no longer holds because of what the pane shows (see `report_in_force`). `agent.state` is emitted when
    /// the pair (state, wait kind) changes, so a client sees approval turn into a question.
    #[allow(clippy::type_complexity)]
    fn agent_state(
        &self,
        name: &str,
        expected: Option<&str>,
    ) -> Result<(State, Source, String, String, Option<Value>, bool, bool), crate::proto::ErrorBody>
    {
        let (sid, report) = self.agent_session_report(name, expected)?;
        let session = self.get(&sid)?;
        let snap = session.snapshot();
        let text = screen_text(&snap.screen);
        let (now, lim) = (Instant::now(), self.report_limits());
        let observed = settle_idle(observe(&text), session.quiet_for(), self.settle_window());
        let identity = report.as_ref().map(|r| (r.at, r.seq));
        // The program that named a transcript is gone once the shell is back at its prompt.
        if session.shell_at_prompt() {
            self.forget_transcript(name, &sid);
        }
        let (report, ended) = report_in_force(
            session.shell_at_prompt(),
            report,
            observed,
            snap.generation,
            now,
        );
        if ended && let Some((at, seq)) = identity {
            self.set_report_aside(name, &sid, at, seq);
        }
        let (st, src) = resolve_at(report.as_ref(), observed, snap.exited, lim, now);
        // An agent process that ended non-zero while it was working or blocked failed. The last
        // state seen decides, and `Failed` counts, so every later look gives the same answer.
        let failed_exit = if snap.exited {
            // What the agent was last known to be doing: the per-agent record is set the moment
            // a report arrives, so a crash right after "working" is still a failure; the state
            // the tracker last saw is the fallback.
            let last = self.x_last_state(name, &sid).or_else(|| {
                self.agents
                    .locked()
                    .get(name)
                    .filter(|a| a.session == sid)
                    .map(|a| a.last_state)
            });
            let info = session.exit_info();
            last.and_then(|l| {
                let (code, signal) = info.as_ref()?;
                exit_failure(Some(*code), signal.as_deref(), l)
            })
        } else {
            None
        };
        let (st, src) = if failed_exit.is_some() {
            (State::Failed, Source::Observed)
        } else {
            (st, src)
        };
        let wait = if snap.exited {
            failed_exit
        } else {
            wait_for(report.as_ref(), st, src, now, lim)
        };
        let kind = wait.as_ref().map(|w| w.kind);
        let mut a = self.agents.locked();
        let mut since = Duration::ZERO;
        let mut changed = false;
        let mut turn_finished = false;
        if let Some(ag) = a.get_mut(name)
            && ag.session == sid
        {
            if ag.last_state != st {
                turn_finished = turn_ended(
                    ag.last_state,
                    st,
                    src,
                    now.saturating_duration_since(ag.state_since),
                );
                ag.state_since = now;
            }
            if ag.last_state != st || ag.last_wait != kind {
                ag.last_state = st;
                ag.last_wait = kind;
                ag.wait_since = now;
                changed = true;
            }
            since = now.saturating_duration_since(ag.wait_since);
        }
        drop(a);
        let wait = wait.map(|w| w.to_json(since.as_millis() as u64));
        if changed {
            self.emit(
                "agent.state",
                json!({"agent": name, "state": st, "wait": wait, "turn_finished": turn_finished}),
            );
        }
        Ok((st, src, text, sid, wait, ended, snap.exited))
    }

    /// What the pane header's status reads of each agent in a pane, and nothing else: the
    /// report's state, freshness and wait kind, and whether its process exited. Unlike
    /// `agent_json` it observes no screen and emits nothing, so a periodic caller stays cheap.
    /// Yields `(pane, session, view)` with the view shaped as `panel_api::process::status` reads.
    pub(crate) fn agent_status_views(&self) -> Vec<(String, String, Value)> {
        let limits = self.report_limits();
        let now = Instant::now();
        // Ordered by agent name, as `agent.list` is, so two agents on one pane resolve the same
        // way the panel row does (the later name wins).
        let mut ordered: Vec<(String, (String, String, Value))> = self
            .agents
            .locked()
            .values()
            .filter_map(|ag| {
                let report = match &ag.report {
                    Some(r) => json!({"state": r.state, "stale": !r.is_fresh(now, limits),
                        "wait": {"kind": r.wait.as_ref().map(|w| w.to_json(0)["kind"].clone())}}),
                    None => Value::Null,
                };
                Some((
                    ag.name.clone(),
                    (ag.pane.clone()?, ag.session.clone(), report),
                ))
            })
            .collect();
        ordered.sort_by(|a, b| a.0.cmp(&b.0));
        ordered
            .into_iter()
            .map(|(_, held)| held)
            .map(|(pane, session, report)| {
                let exited = self.session(&session).is_none_or(|s| s.has_exited());
                let view = json!({"process": {"exited": exited}, "report": report});
                (pane, session, view)
            })
            .collect()
    }

    pub(crate) fn agent_json(
        &self,
        name: &str,
        with_text: bool,
        expected: Option<&str>,
    ) -> CallResult {
        let (st, src, text, sid, wait, ended, exited) = self.agent_state(name, expected)?;
        let a = self.agents.locked();
        let ag = a
            .get(name)
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        self.check_agent_session(name, &ag.session, Some(&sid))?;
        let mut v = json!({"agent": ag.name, "kind": ag.kind, "session": sid, "pane": ag.pane, "parent": ag.parent, "role": ag.role,
            "lifetime": ag.lifetime, "state": st, "source": src, "state_secs": ag.state_since.elapsed().as_secs(), "age_secs": ag.created.elapsed().as_secs(),
            "provider_session": ag.provider_session, "reported_message": ag.report.as_ref().map(|r| r.message.clone())});
        if let Some(pn) = &ag.pane {
            if let Some((ws, tab, tab_name, n)) = self.tab_of_pane_id(pn) {
                v["workspace"] = json!(ws);
                v["tab"] = json!({"id": tab, "name": tab_name, "panes": n});
            }
            v["pane_parent"] = json!(self.x_inner(|i| i.pane_parent.get(pn).cloned()));
        }
        v["wait"] = wait.clone().unwrap_or(Value::Null);
        v["indicator"] = crate::activity::indicator_with_wait(
            self,
            st.to_string_lower(),
            wait.as_ref().and_then(|w| w["kind"].as_str()),
        );
        v["muted"] = json!(self.alerts.locked().is_muted(&ag.name));
        // Evidence behind the state, kept apart: a report that has aged out no longer decides
        // the state (the screen does) but is shown as stale, and the process is judged separately.
        // A pending approval or question stays fresh past the TTL (see `Report::is_fresh`).
        v["report"] = match &ag.report {
            Some(r) => json!({"state": r.state, "seq": r.seq, "age_secs": r.at.elapsed().as_secs(),
                "stale": ended || !r.is_fresh(Instant::now(), self.report_limits()), "ttl_secs": report_ttl().as_secs(),
                "wait": r.wait.as_ref().map(|w| w.to_json(r.at.elapsed().as_millis() as u64))}),
            None => Value::Null,
        };
        // From the same snapshot as the state: a process that exits while this view is built
        // shows on the next look, never as `exited` beside a state that predates the exit.
        v["process"] = json!({ "exited": exited });
        if with_text {
            v["text"] = json!(text);
        }
        Ok(v)
    }

    pub(crate) fn prompt_session(self: &Arc<Self>, p: Value, expected: Option<&str>) -> CallResult {
        let a: Prompt = params(p)?;
        let (_, _, _, sid, ..) = self.agent_state(&a.agent, expected)?;
        let s = self.get(&sid)?;
        if !a.force && s.human_idle().is_some_and(|d| d < HUMAN_GRACE) {
            return Err(err(
                "human_active",
                "a person is typing in this session; retry later or pass force",
            ));
        }
        // Validated before anything is written, so an oversized or unsafe prompt is never
        // partly sent. The text goes in as a paste (bracketed when the program asked for
        // it), then Enter submits, in that order on one queue.
        if a.text.len() > MAX_PROMPT_BYTES {
            return Err(err(
                "too_large",
                format!("prompt is over {MAX_PROMPT_BYTES} bytes; nothing was sent"),
            ));
        }
        if a.text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
        {
            return Err(err(
                "invalid_params",
                "prompt contains control characters; use agent.keys for keys",
            ));
        }
        // A new prompt answers an earlier failure: the failed claim no longer stands.
        self.clear_failed(&a.agent);
        // Input echo can change the generation without starting a turn.
        if !a.wait {
            s.paste_and_submit_automated(a.text);
            return Ok(json!({"sent": true}));
        }
        let before = s.snapshot();
        let before_text = screen_text(&before.screen);
        let mut previous_observed = observe(&before_text);
        let mut previous_generation = before.generation;
        let submitted_at = Instant::now();
        s.paste_and_submit_automated(a.text.clone());
        // Phase 1: the echo of our own input is not progress. Wait (briefly) for the agent to
        // show work, a blocked prompt, or exit. Phase 2: wait until it settles.
        let end = submitted_at + crate::pool::wait(a.timeout_ms, 120_000);
        let start_by = end.min(submitted_at + START_WINDOW);
        let mut started = false;
        // This turn has shown work: a working or blocked report after the submission, or work on
        // the screen after it. Before that, an idle or failed report may be the previous turn's
        // late `Stop` and is not this turn's completion.
        let mut turn_reported = false;
        let mut work_on_screen = false;
        loop {
            self.poll_report(&a.agent, Some(&sid))?;
            let (_, report) = self.agent_session_report(&a.agent, Some(&sid))?;
            let report = report.filter(|r| r.at >= submitted_at);
            turn_reported |= report
                .as_ref()
                .is_some_and(|r| matches!(r.state, State::Working | State::Blocked));
            let snap = s.snapshot();
            let text = screen_text(&snap.screen);
            // A direct PTY echo may itself contain a word from the state detector.
            let observed = if text
                .strip_prefix(before_text.trim_end())
                .is_some_and(|added| added.trim() == a.text.trim())
            {
                observe(&before_text)
            } else {
                observe(&text)
            };
            work_on_screen |= snap.generation > before.generation
                && matches!(observed, State::Working | State::Blocked);
            let (report, _) = report_in_force(
                s.shell_at_prompt(),
                report,
                observed,
                snap.generation,
                Instant::now(),
            );
            let report = report.filter(|r| {
                !matches!(r.state, State::Idle | State::Failed)
                    || turn_reported
                    || (work_on_screen && observed != State::Working)
            });
            // An unrecognised screen is idle only once it has stood still (agent.settle_ms).
            let settled = settle_idle(observed, s.quiet_for(), self.settle_window());
            let (st, src) = resolve(report.as_ref(), settled, snap.exited, self.report_limits());
            let fresh_observation =
                snap.generation > previous_generation && observed != previous_observed;
            previous_generation = snap.generation;
            previous_observed = observed;
            started |= snap.exited
                || (fresh_observation && matches!(observed, State::Working | State::Blocked))
                || (src == Source::Reported
                    && matches!(
                        st,
                        State::Working | State::Blocked | State::Done | State::Failed
                    ));
            let now = Instant::now();
            let outcome = if snap.exited {
                Some("exited")
            } else if crate::runtime::lifecycle::cancelled() {
                Some("cancelled")
            } else if st == State::Blocked {
                Some("blocked")
            } else if started && matches!(st, State::Idle | State::Done | State::Failed) {
                Some("settled_after_activity")
            } else if now >= end && started {
                Some("stalled_working")
            } else if now >= start_by && !started {
                Some("uncertain_no_activity_seen")
            } else {
                None
            };
            if let Some(outcome) = outcome {
                let mut done = json!({"sent": true, "started": started, "state": st, "source": src,
                    "timed_out": outcome == "stalled_working", "outcome": outcome, "text": text,
                    "note": "outcome describes observed activity only; it does not say the task succeeded"});
                // What the agent itself said ended this turn, when the report that ended it
                // carried it (a claim: it is labelled as reported).
                if outcome == "settled_after_activity"
                    && src == Source::Reported
                    && let Some(reply) = report.as_ref().and_then(|r| r.reply.clone())
                {
                    done["reply"] = json!({"text": reply, "source": "reported"});
                }
                return Ok(done);
            }
            let deadline = if started { end } else { start_by };
            s.wait_change(
                snap.generation,
                deadline
                    .saturating_duration_since(now)
                    .min(Duration::from_millis(100)),
            );
        }
    }

    pub(crate) fn interrupt_session(
        &self,
        session: &str,
        hard: bool,
    ) -> Result<(), crate::proto::ErrorBody> {
        self.get(session)?.key(KeyPress {
            key: if hard { Key::Char('c') } else { Key::Escape },
            mods: Mods {
                ctrl: hard,
                ..Default::default()
            },
            text: None,
        });
        Ok(())
    }

    pub(crate) fn apply_agent_report(
        self: &Arc<Self>,
        p: Value,
        occupant: Option<crate::pane_env::PaneReportOccupant<'_>>,
    ) -> CallResult {
        let a: Rep = params(p)?;
        if a.reply.is_some() && !matches!(a.state, State::Idle | State::Done | State::Failed) {
            return Err(err(
                "invalid_params",
                "reply goes with idle, done or failed: it is what ended the turn",
            ));
        }
        // The status line and the reply are claims: masked, then bounded, before they
        // are kept or shown.
        let message = a
            .message
            .map(|m| crate::platform::clip(&self.scrub_text(&m), REPORT_MESSAGE_MAX));
        let reply = a
            .reply
            .map(|r| crate::platform::clip(&self.scrub_text(&r), REPLY_MAX))
            .filter(|r| !r.trim().is_empty());
        // Masked and bounded before it is kept or shown.
        let wait = a
            .wait
            .map(|w| w.into_wait(a.state, |s| self.scrub_text(s)))
            .transpose()?;
        let mut ag = self.agents.locked();
        let x = ag
            .get_mut(&a.agent)
            .ok_or_else(|| err("not_found", format!("no agent {}", a.agent)))?;
        if let Some((pane, session, created, _)) = &occupant
            && (x.pane.as_deref() != Some(pane) || x.session != *session || x.created != *created)
        {
            return Ok(json!({"applied": false, "reason": "pane occupant changed"}));
        }
        if x.report
            .as_ref()
            .is_some_and(|r| a.seq != 0 && a.seq <= r.seq)
        {
            return Ok(json!({"applied": false, "reason": "stale seq"}));
        }
        let sid = x.session.clone();
        let screen_gen = self.get(&sid).map(|s| s.generation()).unwrap_or(0);
        // Hold the layout mapping through the report commit so the pane cannot be rebound.
        let model = occupant.as_ref().map(|_| self.model.locked());
        if let Some((pane, session, _, _)) = &occupant
            && !model.as_ref().is_some_and(|model| {
                model
                    .panes
                    .iter()
                    .any(|p| p.id == *pane && p.session == *session)
            })
        {
            return Ok(json!({"applied": false, "reason": "pane occupant changed"}));
        }
        // Only the unscoped control action can supply the identity. A pane report
        // forwards state and can name a file but cannot choose the provider session.
        if let Some(ps) = a.provider_session {
            if x.provider_session.as_deref() != Some(&ps) {
                x.transcript = None;
            }
            x.provider_session = Some(ps);
        }
        x.report = Some(Report {
            state: a.state,
            message,
            seq: a.seq,
            at: Instant::now(),
            wait,
            screen_gen,
            set_aside: false,
            reply: reply.clone(),
        });
        if let Some((_, _, _, Some(named))) = occupant
            && x.kind == named.kind
            && x.provider_session
                .as_deref()
                .is_some_and(|id| crate::agents::transcript::belongs_to_session(&named, id))
        {
            x.transcript = Some(named);
        }
        drop(model);
        drop(ag);
        if let Some(text) = &reply {
            crate::agents::integ::thread_push(self, &a.agent, "reported", "reply", text);
        }
        // A turn that starts and ends between two samples still counts.
        self.note_reported(&a.agent, &sid, a.state);
        Ok(json!({"applied": true}))
    }

    pub(crate) fn agent_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        match method {
            "agent.start" => {
                self.grant_work_admit()?;
                let a: Start = params(p)?;
                if !valid_name(&a.name) {
                    return Err(err(
                        "invalid_params",
                        "name must match [a-z][a-z0-9_-]{0,31}",
                    ));
                }
                if self.agents.locked().contains_key(&a.name) {
                    return Err(err("conflict", format!("agent {} already exists", a.name)));
                }
                if let Some(parent) = &a.parent
                    && !self.agents.locked().contains_key(parent)
                {
                    return Err(err("not_found", format!("no parent agent {parent}")));
                }
                let argv = self
                    .launch_for(&a.kind, a.argv.as_deref(), a.resume.as_deref())?
                    .argv;
                let placed = self.place_agent(&a.name, &argv, &a.place)?;
                let (sid, pane) = (placed.session, placed.pane);
                let now = Instant::now();
                // Detection may have recorded this program between its start and here. The one
                // that was started on purpose is the record; the guess goes. Read before the
                // agents lock is taken: detection takes these two locks in the other order.
                let detected = self.observed_agents.locked().get(&sid).cloned();
                // Re-check the name where we insert; a concurrent start loses and cleans up.
                let mut agents = self.agents.locked();
                if agents.contains_key(&a.name) {
                    drop(agents);
                    match &pane {
                        Some(p) => {
                            let _ =
                                self.call("pane.terminate", json!({"pane": p, "confirm": true}));
                        }
                        None => self.end_session(&sid),
                    }
                    return Err(err("conflict", format!("agent {} already exists", a.name)));
                }
                let replaced = detected
                    .filter(|n| agents.get(n).is_some_and(|x| x.session == sid))
                    .inspect(|n| {
                        agents.remove(n);
                    });
                agents.insert(
                    a.name.clone(),
                    Agent {
                        name: a.name.clone(),
                        kind: a.kind,
                        pane,
                        session: sid.clone(),
                        parent: a.parent,
                        role: a.role,
                        lifetime: a.lifetime,
                        report: None,
                        provider_session: None,
                        transcript: None,
                        created: now,
                        state_since: now,
                        last_state: State::Unknown,
                        last_wait: None,
                        wait_since: now,
                    },
                );
                drop(agents); // agent_json takes the same lock
                if let Some(n) = replaced {
                    self.observed_agents.locked().remove(&sid);
                    self.emit(
                        "agent.removed",
                        json!({"agent": n, "source": "observed", "replaced_by": a.name}),
                    );
                }
                self.emit("agent.started", json!({"agent": a.name}));
                let session = self.agents.locked().get(&a.name).map(|x| x.session.clone());
                self.note_owned("agent", &a.name, session);
                self.agent_json(&a.name, false, None)
            }
            "agent.list" => {
                let page: crate::paging::Page = params(p.clone())?;
                let mut names: Vec<String> = self.agents.locked().keys().cloned().collect();
                names.sort();
                crate::paging::listing(
                    names
                        .iter()
                        .filter_map(|n| self.agent_json(n, false, None).ok())
                        .collect(),
                    page,
                )
            }
            "agent.get" => {
                let a: One = params(p)?;
                self.agent_json(&a.agent, true, None)
            }
            "agent.report" => self.apply_agent_report(p, None),
            "agent.prompt" => self.prompt_session(p, None),
            "agent.wait" => {
                let a: Wait = params(p)?;
                let until = a.until.unwrap_or_else(|| {
                    vec![State::Idle, State::Blocked, State::Done, State::Failed]
                });
                let all = a.mode.as_deref() == Some("all");
                if a.agents.is_empty() {
                    return Err(err("invalid_params", "agents must not be empty"));
                }
                let targets = a
                    .agents
                    .into_iter()
                    .map(|name| self.x_session(&name).map(|session| (name, session)))
                    .collect::<Result<Vec<_>, _>>()?;
                let begun = Instant::now();
                let end = begun + crate::pool::wait(a.timeout_ms, 120_000);
                let mut first = true;
                loop {
                    // Taken before the states are read, so a change while they are computed
                    // wakes the next wait at once instead of after the tick.
                    let watch = targets
                        .first()
                        .and_then(|(_, sid)| self.get(sid).ok())
                        .map(|s| {
                            let g = s.snapshot().generation;
                            (s, g)
                        });
                    let mut states = vec![];
                    for (name, sid) in &targets {
                        let (st, src, ..) = self.agent_state(name, Some(sid))?;
                        states.push(json!({"agent": name, "state": st, "source": src}));
                    }
                    let hit = |v: &Value| until.iter().any(|u| json!(u) == v["state"]);
                    let done = if all {
                        states.iter().all(hit)
                    } else {
                        states.iter().any(hit)
                    };
                    let left = end.saturating_duration_since(Instant::now());
                    if !done && crate::runtime::lifecycle::cancelled() {
                        return Err(err(
                            "shutting_down",
                            "the wait was ended (the runtime is shutting down or the caller is gone)",
                        ));
                    }
                    if done || left.is_zero() {
                        return Ok(
                            json!({"satisfied": done, "timed_out": !done, "agents": states,
                            "already_matched": done && first, "waited_ms": begun.elapsed().as_millis() as u64,
                            "note": "a state is what was seen or reported; idle or done does not mean the task succeeded"}),
                        );
                    }
                    first = false;
                    // A screen change wakes the wait at once; the tick still covers what no
                    // screen change announces (a report, the settle window, other agents).
                    let tick = left.min(Duration::from_millis(100));
                    match &watch {
                        Some((session, g)) if !session.has_exited() => {
                            session.wait_change(*g, tick);
                        }
                        _ => std::thread::sleep(tick),
                    }
                }
            }
            "agent.interrupt" => {
                // Escape is what coding agents treat as "stop the current turn"; hard=true sends Ctrl-C.
                let a: Interrupt = params(p)?;
                let (_, _, _, sid, ..) = self.agent_state(&a.agent, None)?;
                self.interrupt_session(&sid, a.hard)?;
                Ok(Value::Null)
            }
            "agent.close" => {
                let a: One = params(p)?;
                let sid = self.x_session(&a.agent)?;
                let (ag, _) = self.finish_agent(&a.agent, &sid, "closed")?;
                match ag.pane {
                    Some(p) => {
                        self.call("pane.terminate", json!({"pane": p, "confirm": true}))?;
                    }
                    None => self.end_session(&ag.session),
                }
                Ok(Value::Null)
            }
            "agent.read_reply" => {
                #[derive(Deserialize)]
                struct ReadReply {
                    agent: String,
                    #[serde(default)]
                    max_lines: u64,
                    #[serde(default)]
                    unwrap: bool,
                }
                let a: ReadReply = params(p)?;
                let max_lines = if a.max_lines == 0 {
                    500
                } else {
                    a.max_lines.min(1000)
                };

                // Read agent output from scrollback
                let read_result = self.call(
                    "agent.read",
                    json!({
                        "agent": a.agent,
                        "scope": "history",
                        "unwrap": a.unwrap,
                        "lines": max_lines
                    }),
                );

                match read_result {
                    Ok(resp) => {
                        let text = resp.get("text").and_then(|t| t.as_str()).unwrap_or("");

                        // Find the last reply (after the last prompt marker)
                        let lines: Vec<&str> = text.lines().collect();
                        let mut reply_start = 0;

                        // Look backwards for prompt markers
                        for (i, line) in lines.iter().enumerate().rev() {
                            if line.trim().is_empty() {
                                continue;
                            }
                            // Common shell prompts
                            if line.ends_with("> ") || line.ends_with("$ ") || line.ends_with("# ")
                            {
                                reply_start = i + 1;
                                break;
                            }
                        }

                        let reply_text = lines[reply_start..].join("\n");
                        let reply_len = reply_text.len();

                        // What the agent itself said about its turn (a hook or report message),
                        // bounded; the text below is only what the screen showed.
                        let reported = self
                            .call("agent.get", json!({"agent": a.agent}))
                            .ok()
                            .and_then(|v| v["reported_message"].as_str().map(str::to_owned))
                            .map(|m| m.chars().take(1000).collect::<String>());
                        let text = if reply_len > 10000 {
                            // Cut on a character boundary: a byte index inside one would panic.
                            let cut = (0..=10000)
                                .rev()
                                .find(|i| reply_text.is_char_boundary(*i))
                                .unwrap_or(0);
                            format!("{}...[truncated]", &reply_text[..cut])
                        } else {
                            reply_text
                        };
                        Ok(json!({
                            "text": text,
                            "source": "screen",
                            "reported_message": reported,
                            "lines": lines[reply_start..].len(),
                            "truncated": reply_len > 10000
                        }))
                    }
                    Err(e) => Err(e),
                }
            }
            "agent.wait_regex" => {
                #[derive(Deserialize)]
                struct WaitRegex {
                    agent: String,
                    pattern: String,
                    #[serde(default)]
                    timeout_ms: u64,
                }
                let a: WaitRegex = params(p)?;
                // Validate pattern size (max 1 KB to prevent catastrophic backtracking)
                if a.pattern.len() > 1024 {
                    return Err(err("invalid_params", "pattern too large (max 1 KB)"));
                }
                // Compile regex
                let regex = Regex::new(&a.pattern)
                    .map_err(|e| err("invalid_params", format!("regex error: {e}")))?;

                // At most the contract's wait cap (it has no registry entry: only an embedded
                // caller reaches it, but no wait is unbounded).
                let timeout_ms =
                    crate::pool::wait_ms((a.timeout_ms != 0).then_some(a.timeout_ms), 5000);
                let end = Instant::now() + Duration::from_millis(timeout_ms);
                let pattern_copy = a.pattern.clone();

                loop {
                    // Read agent output
                    let read_result = self.call(
                        "agent.read",
                        json!({
                            "agent": a.agent,
                            "scope": "visible",
                            "unwrap": true,
                            "lines": 100
                        }),
                    );

                    if let Ok(read_resp) = read_result
                        && let Some(text) = read_resp.get("text").and_then(|t| t.as_str())
                        && regex.is_match(text)
                    {
                        return Ok(json!({
                            "matched": true,
                            "pattern": pattern_copy,
                            "text_sample": text.chars().take(200).collect::<String>()
                        }));
                    }

                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Ok(json!({
                            "matched": false,
                            "pattern": pattern_copy,
                            "timed_out": true
                        }));
                    }
                    std::thread::sleep(left.min(Duration::from_millis(100)));
                }
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}
