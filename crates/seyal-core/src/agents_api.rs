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
        Agent, Lifetime, Limits, Report, ReportDetails, ReportedWork, Source, State, TurnRecord,
        lifecycle, resolve_at, settle_idle, valid_name, wait_for,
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
/// How long a prompt may take to show a sign of work before it counts as not started.
const START_WINDOW: Duration = Duration::from_secs(5);
/// Allow a queued screen or report to publish without waiting for an agent to settle.
const STATE_SAMPLE_RETRY: Duration = Duration::from_millis(20);
/// Automation will not write into a prompt a person touched this recently.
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
    holder: Option<String>,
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
/// Longest turn reply kept from a report, in bytes.
pub(crate) const REPLY_MAX: usize = 8192;

#[derive(Deserialize)]
struct Rep {
    #[serde(flatten)]
    details: ReportDetails,
    agent: String,
    state: State,
    message: Option<String>,
    #[serde(default)]
    seq: u64,
    provider_session: Option<String>,
    /// What the agent said ended its turn; only with idle, done or failed.
    reply: Option<String>,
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

pub(crate) struct AgentStateView {
    state: State,
    source: Source,
    text: String,
    session: String,
    wait: Option<Value>,
    report_ended: bool,
    exited: bool,
    lifecycle: (State, Source),
    rule: Option<String>,
    evidence: StateEvidence,
    /// The current submission ended with an accepted stamped terminal report and the live
    /// view shows no new work or question. Independent of the report's display freshness.
    submission_settled: bool,
}

type ReportIdentity = (Instant, u64, bool);

/// The evidence evaluated by a lifecycle sample. Callers that act on the sample
/// validate it again under the agent lock before recording a turn or sending input.
#[derive(Clone, Copy)]
pub(crate) struct StateEvidence {
    generation: u64,
    hint: Option<ReportIdentity>,
    correlated: Option<ReportIdentity>,
    idle_report_deadline: Option<Instant>,
    pub(crate) screen_generation: u64,
}

impl StateEvidence {
    pub(crate) fn check_agent(self, agent: &Agent) -> Result<(), crate::proto::ErrorBody> {
        if agent.submission_generation != self.generation {
            return Err(err("turn_replaced", "another prompt was submitted"));
        }
        if agent.report.as_ref().map(report_identity) != self.hint
            || agent.submission_report.as_ref().map(report_identity) != self.correlated
            || self
                .idle_report_deadline
                .is_some_and(|deadline| Instant::now() > deadline)
        {
            return Err(err(
                "report_changed",
                "agent reports changed during state sampling",
            ));
        }
        Ok(())
    }
}

struct AgentReports {
    session: String,
    kind: String,
    generation: u64,
    hint: Option<Report>,
    correlated: Option<Report>,
    awaiting_reported_idle: bool,
    reported_work: Option<ReportedWork>,
    turn: TurnRecord,
}

mod state_evidence;
pub(crate) use state_evidence::turn_ended;
use state_evidence::{
    capture_report_screen, live_screen_fingerprint, report_identity, session_exit_failure,
};

impl Runtime {
    pub(crate) fn report_screen(&self, sid: &str, state: State) -> (u64, Option<ReportedWork>) {
        capture_report_screen(self.get(sid).ok().as_deref(), state)
    }

    /// How long a recognised prompt must stand still before it reads idle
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

    /// For input to a session by a token, a grant or a pane's own token: when the session hosts
    /// an agent whose input line holds a person's unsent draft (and the agent shows no dialog
    /// that the input answers), refuses with `person_draft` and sends nothing.
    pub(crate) fn guard_session_input(&self, session: &str) -> Result<(), crate::proto::ErrorBody> {
        let caller = crate::access::current();
        if !(caller.is_grant() || caller.restricted() || !caller.has("approve")) {
            return Ok(());
        }
        let Some(name) = self
            .agents
            .locked()
            .iter()
            .find(|(_, a)| a.session == session)
            .map(|(n, _)| n.clone())
        else {
            return Ok(());
        };
        let blocked = self
            .agent_state(&name, Some(session))
            .is_ok_and(|v| v.lifecycle.0 == State::Blocked);
        if blocked {
            // A dialog is showing: input answers it, unless the screen also shows a draft that is
            // not the dialog's own row, which Enter would send (as `agent.answer` refuses).
            let evidence = self.dialog_evidence(&name, session);
            if self.draft_beside_dialog(&name, session, &evidence) {
                return Err(err(
                    "person_draft",
                    "a person has an unsent draft in this agent's input; nothing was sent",
                ));
            }
        } else {
            self.draft_gate(&name, session)?;
        }
        Ok(())
    }

    /// The rows the agent's current dialog matched on (empty when none).
    pub(crate) fn dialog_evidence(&self, name: &str, session: &str) -> Vec<String> {
        let Some(kind) = self.agents.locked().get(name).map(|a| a.kind.clone()) else {
            return Vec::new();
        };
        let Ok(s) = self.get(session) else {
            return Vec::new();
        };
        let text = screen_text(&s.snapshot().screen);
        self.x_inner(|i| i.manifest.active.detect(&kind, &text).evidence)
    }

    /// Whether a session hosts an agent whose current screen reads as a dialog. A person's key then
    /// answers the dialog; it is not the start of a draft. Detection on the current snapshot only:
    /// no retry, no events, no bookkeeping, and the caller has already written the key.
    pub(crate) fn session_shows_dialog(&self, session: &str) -> bool {
        let Some(kind) = self
            .agents
            .locked()
            .values()
            .find(|a| a.session == session)
            .map(|a| a.kind.clone())
        else {
            return false;
        };
        let Ok(s) = self.get(session) else {
            return false;
        };
        let text = screen_text(&s.snapshot().screen);
        self.observe_agent_screen(&kind, &text).0 == State::Blocked
    }

    /// Refuses automated text while a person's unsent draft is in the agent's input line:
    /// `person_draft`, nothing typed. The screen decides where the kind's input profile can read
    /// it; where it cannot, what the person typed here and never sent counts.
    pub(crate) fn draft_gate(
        &self,
        name: &str,
        session: &str,
    ) -> Result<(), crate::proto::ErrorBody> {
        let blocked = self.draft_present(name, session, true)?;
        if blocked {
            return Err(err(
                "person_draft",
                "a person has an unsent draft in this agent's input; nothing was typed or sent",
            ));
        }
        Ok(())
    }

    /// Whether a person's unsent draft is in the agent's input: what the screen shows where the
    /// kind's profile can read it, else what the person typed here and never sent.
    pub(crate) fn draft_present(
        &self,
        name: &str,
        session: &str,
        heal: bool,
    ) -> Result<bool, crate::proto::ErrorBody> {
        use crate::agents::manifest::Draft;
        let (draft, unsent) = self.input_draft(name, session)?;
        Ok(match draft {
            Draft::Present => true,
            Draft::Absent => {
                // Only a send path settles what the keys suggested; a read leaves it alone.
                if heal {
                    self.get(session)?.clear_person_unsent();
                }
                false
            }
            Draft::Unknown => unsent,
        })
    }

    /// Whether the agent's screen shows a person's draft on the input line under the cursor that
    /// is not the dialog's own row (`evidence`): answering would then send the draft with Enter.
    /// The screen alone decides, not the keystroke fallback.
    pub(crate) fn draft_beside_dialog(
        &self,
        name: &str,
        session: &str,
        evidence: &[String],
    ) -> bool {
        let Some(kind) = self.agents.locked().get(name).map(|a| a.kind.clone()) else {
            return false;
        };
        let Ok(s) = self.get(session) else {
            return false;
        };
        let screen = s.snapshot().screen;
        self.x_inner(|i| {
            let profile = i.manifest.active.manifest.input_for(&kind);
            matches!(
                crate::agents::manifest::cursor_line(&screen, &profile),
                Some((crate::agents::manifest::Draft::Present, row))
                    if !evidence.iter().any(|e| crate::agents::manifest::is_same_row(e, &row, &profile))
            )
        })
    }

    /// What the agent's screen says about a person's draft, and whether the person's own keys
    /// left text unsent in the session.
    pub(crate) fn input_draft(
        &self,
        name: &str,
        session: &str,
    ) -> Result<(crate::agents::manifest::Draft, bool), crate::proto::ErrorBody> {
        let kind = self
            .agents
            .locked()
            .get(name)
            .map(|a| a.kind.clone())
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        let s = self.get(session)?;
        let screen = s.snapshot().screen;
        let draft = self.x_inner(|i| i.manifest.active.draft(&kind, &screen));
        Ok((draft, s.person_unsent()))
    }

    /// Publish the submission record and enqueue input under the occupant lock. Report
    /// producers can read the stamp once the input has been queued.
    pub(crate) fn submit_agent_input<T>(
        &self,
        name: &str,
        session: &str,
        evidence: StateEvidence,
        typed: Option<&str>,
        merge: bool,
        send: impl FnOnce() -> Result<T, crate::proto::ErrorBody>,
    ) -> Result<(crate::agent::Submission, T), crate::proto::ErrorBody> {
        // Before the agents lock: reading the manifest takes the locks in the other order.
        if !merge {
            self.draft_gate(name, session)?;
        }
        let mut agents = self.agents.locked();
        let agent = agents
            .get_mut(name)
            .ok_or_else(|| err("not_found", "agent disappeared"))?;
        self.check_agent_session(name, &agent.session, Some(session))?;
        evidence
            .check_agent(agent)
            .map_err(|e| err("not_ready", e.message))?;
        let generation = crate::agent::next_submission_generation()
            .ok_or_else(|| err("limit", "submission generation exhausted"))?;
        let screen = self.get(session)?.snapshot().screen;
        let pending = ReportedWork::new(Instant::now(), live_screen_fingerprint(&screen));
        let turn = TurnRecord::submitted(&screen_text(&screen), typed);
        if crate::runtime::lifecycle::cancelled() {
            return Err(err("not_ready", "caller cancelled before input was sent"));
        }
        let result = send()?;
        self.x_per(name, session, |per| per.report_done = false);
        agent.submission_generation = generation;
        agent.submission_report = None;
        agent.submission_seq = 0;
        agent.awaiting_reported_idle = false;
        agent.reported_work = Some(pending);
        agent.turn_record = turn;
        agent.completion_emitted = false;
        if let Some(report) = agent.report.as_mut() {
            report.set_aside = true;
        }
        Ok((
            crate::agent::Submission {
                session: session.into(),
                generation,
            },
            result,
        ))
    }

    fn agent_reports(
        &self,
        name: &str,
        expected: Option<&str>,
    ) -> Result<AgentReports, crate::proto::ErrorBody> {
        let reports = {
            let a = self.agents.locked();
            let ag = a
                .get(name)
                .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
            AgentReports {
                session: ag.session.clone(),
                kind: ag.kind.clone(),
                generation: ag.submission_generation,
                hint: ag.report.clone(),
                correlated: ag.submission_report.clone(),
                awaiting_reported_idle: ag.awaiting_reported_idle,
                reported_work: ag.reported_work,
                turn: ag.turn_record.clone(),
            }
        };
        self.check_agent_session(name, &reports.session, expected)?;
        Ok(reports)
    }

    /// What the active manifest's screen rules make of `text` for `kind`, and the rule that
    /// matched. The manifest is the only list: there are no other markers.
    fn observe_agent_screen(&self, kind: &str, text: &str) -> (State, Option<String>) {
        let detection = self.x_inner(|i| i.manifest.active.detect(kind, text));
        (detection.observed(), detection.rule.map(|r| r.id))
    }

    /// Current status and actionable lifecycle projection for the same snapshot.
    /// `exited`: whether the process had exited in the snapshot the state was judged from, so a
    /// caller never pairs this state with a later look at the process. `report_ended`:
    /// the agent's report no longer holds because of what the pane shows (see `report_in_force`). `agent.state` is emitted when
    /// the pair (state, wait kind) changes, so a client sees approval turn into a question.
    pub(crate) fn agent_state(
        &self,
        name: &str,
        expected: Option<&str>,
    ) -> Result<AgentStateView, crate::proto::ErrorBody> {
        self.retry_agent_sample(name, expected, |sid| {
            self.sample_agent_state(name, Some(sid))
        })
    }

    pub(crate) fn retry_agent_sample<T>(
        &self,
        name: &str,
        expected: Option<&str>,
        mut sample: impl FnMut(&str) -> Result<T, crate::proto::ErrorBody>,
    ) -> Result<T, crate::proto::ErrorBody> {
        let sid = self.x_session(name)?;
        self.check_agent_session(name, &sid, expected)?;
        let session = self.get(&sid)?;
        for _ in 0..2 {
            let generation = session.generation();
            match sample(&sid) {
                Err(error)
                    if matches!(error.code.as_str(), "report_changed" | "screen_changed") =>
                {
                    session.wait_change(generation, STATE_SAMPLE_RETRY);
                }
                result => return result,
            }
        }
        sample(&sid)
    }

    pub(crate) fn sample_agent_state(
        &self,
        name: &str,
        expected: Option<&str>,
    ) -> Result<AgentStateView, crate::proto::ErrorBody> {
        let AgentReports {
            session: sid,
            kind,
            generation,
            hint: report,
            correlated: submission_report,
            awaiting_reported_idle,
            reported_work,
            turn,
        } = self.agent_reports(name, expected)?;
        let session = self.get(&sid)?;
        let snap = session.snapshot();
        let text = screen_text(&snap.screen);
        let (now, lim) = (Instant::now(), self.report_limits());
        let input_echo = turn.is_echo(&text);
        let (raw_observed, rule) = if input_echo {
            (State::Unknown, None)
        } else {
            self.observe_agent_screen(&kind, &text)
        };
        let settle_window = self.settle_window();
        let observed = settle_idle(raw_observed, session.quiet_for(), settle_window);
        let live_observed = if snap.screen.scroll.offset == 0 {
            observed
        } else {
            State::Unknown
        };
        // The echo of the submitted text is not work, whoever samples it.
        let fresh_work = reported_work.and_then(|work| {
            work.fresh_output(live_observed, &text, &snap)
                .map(|at| (work, at))
        });
        let mut evidence = StateEvidence {
            generation,
            hint: report.as_ref().map(report_identity),
            correlated: submission_report.as_ref().map(report_identity),
            idle_report_deadline: None,
            screen_generation: snap.generation,
        };
        let shell_back = session.shell_at_prompt();
        let (report, ended) =
            report_in_force(shell_back, report, live_observed, snap.generation, now);
        let (submission_report, submission_ended) = report_in_force(
            shell_back,
            submission_report,
            live_observed,
            snap.generation,
            now,
        );
        let (action_state, action_source) = lifecycle(
            submission_report.as_ref(),
            report.as_ref(),
            (live_observed, snap.screen.scroll.offset == 0),
            snap.exited,
            generation != 0,
            input_echo
                || awaiting_reported_idle
                || (!shell_back
                    && reported_work.is_some_and(|work| work.awaits_live_output(&text, &snap))),
            lim,
        );
        if (action_state, action_source) == (State::Idle, Source::Reported) {
            evidence.idle_report_deadline =
                submission_report.as_ref().map(|report| report.at + lim.ttl);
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
            last.and_then(|state| session_exit_failure(&session, state))
        } else {
            None
        };
        let (st, src) = if failed_exit.is_some() {
            (State::Failed, Source::Observed)
        } else {
            (st, src)
        };
        let (action_state, action_source) = if snap.exited {
            (st, src)
        } else {
            (action_state, action_source)
        };
        let wait = if snap.exited {
            failed_exit
        } else {
            wait_for(report.as_ref(), st, src, now, lim)
        };
        let kind = wait.as_ref().map(|w| w.kind);
        let mut a = self.agents.locked();
        let ag = a
            .get_mut(name)
            .ok_or_else(|| err("not_found", "agent disappeared"))?;
        self.check_agent_session(name, &ag.session, Some(&sid))?;
        evidence.check_agent(ag)?;
        if action_state == State::Idle && !session.matches_screen(snap.generation, snap.exited) {
            return Err(err(
                "screen_changed",
                "terminal changed during state sampling",
            ));
        }
        if let Some((work, at)) = fresh_work {
            ag.note_fresh_work(work, at);
        }
        // Clear the binding only for the occupant and reports that were sampled.
        if shell_back {
            ag.transcript = None;
            ag.provider_session = None;
        }
        if ended && let Some(report) = ag.report.as_mut() {
            report.set_aside = true;
            evidence.hint = Some(report_identity(report));
        }
        if submission_ended && let Some(report) = ag.submission_report.as_mut() {
            report.set_aside = true;
            evidence.correlated = Some(report_identity(report));
        }
        // The stamped end counts once a live sample bears it out, and stops counting for the
        // rest of the submission when work or a question is recognised after it: shown on the
        // live screen or in a fresh report. A working projection that only holds readiness back
        // while evidence is awaited (a reported turn with no idle report yet, an output barrier)
        // is not later work, so it neither withdraws nor withholds the accepted end.
        let live = snap.screen.scroll.offset == 0;
        let busy = matches!(action_state, State::Working | State::Blocked)
            && (action_source == Source::Reported
                || matches!(live_observed, State::Working | State::Blocked));
        let report_fresh = ag
            .submission_report
            .as_ref()
            .is_some_and(|r| r.is_fresh(now, lim));
        ag.turn_record.observe_acceptance(busy, live, report_fresh);
        let submission_settled = generation != 0 && live && !busy && ag.turn_record.settled();
        let correlated_terminal = ag
            .submission_report
            .as_ref()
            .is_some_and(|r| matches!(r.state, State::Idle | State::Done | State::Failed));
        let idle_prompt = live && raw_observed == State::Idle;
        let settling = idle_prompt
            && observed == State::Unknown
            && action_state == State::Unknown
            && ag.last_state == State::Working;
        let work_ended = if idle_prompt
            && ag.last_state == State::Working
            && (settling || action_state == State::Idle)
        {
            *ag.observed_work_ended
                .get_or_insert(snap.output_at.unwrap_or(now))
        } else {
            ag.observed_work_ended = None;
            now
        };
        let turn_finished = if generation != 0 && ag.completion_emitted {
            false
        } else if correlated_terminal {
            matches!(action_state, State::Idle | State::Done | State::Failed)
        } else if generation == 0 {
            // The output that drew the idle prompt ended the work, even when the first idle
            // sample comes much later.
            turn_ended(
                ag.last_state,
                action_state,
                action_source,
                work_ended.saturating_duration_since(ag.state_since),
            )
        } else {
            // A submitted turn reads observed idle only after fresh evidence and a settled
            // prompt; it finishes once any reader recognised work or a question for it, the
            // same record the prompt waiter reads, whatever the settle window showed.
            (action_state, action_source) == (State::Idle, Source::Observed)
                && ag.turn_record.activity()
        };
        ag.completion_emitted |= turn_finished && generation != 0;
        let submission = (turn_finished && generation != 0).then(|| crate::agent::Submission {
            session: sid.clone(),
            generation,
        });
        // A recognised prompt that has not settled reads Unknown for a moment after work; that
        // is not the end of the work, and it must not hide the turn's end behind it.
        if ag.last_state != action_state && !settling {
            ag.last_state = action_state;
            ag.state_since = now;
        }
        // A key the person pressed to answer a dialog is not a draft: while the agent is blocked,
        // and when it stops being so, what the keys suggested is dropped.
        let was_blocked = ag.last_display_state == State::Blocked;
        let changed = ag.last_display_state != st || ag.last_wait != kind;
        if changed {
            ag.last_display_state = st;
            ag.last_wait = kind;
            ag.wait_since = now;
        }
        let since = now.saturating_duration_since(ag.wait_since);
        drop(a);
        if (was_blocked || st == State::Blocked)
            && let Ok(session) = self.get(&sid)
        {
            session.clear_person_unsent();
        }
        let wait = wait.map(|w| w.to_json(since.as_millis() as u64));
        if changed || turn_finished {
            let mut event =
                json!({"agent": name, "state": st, "wait": wait, "turn_finished": turn_finished});
            if let Some(submission) = submission {
                event["session"] = json!(sid);
                event["state"] = json!(action_state);
                event["submission"] = json!(submission);
            }
            self.emit("agent.state", event);
        }
        Ok(AgentStateView {
            state: st,
            source: src,
            text,
            session: sid,
            wait,
            report_ended: ended,
            exited: snap.exited,
            lifecycle: (action_state, action_source),
            rule,
            evidence,
            submission_settled,
        })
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

    pub(crate) fn agent_json_with_evidence(
        &self,
        name: &str,
        with_text: bool,
        expected: Option<&str>,
    ) -> Result<(Value, StateEvidence), crate::proto::ErrorBody> {
        let AgentStateView {
            state: st,
            source: src,
            text,
            session: sid,
            wait,
            report_ended: ended,
            exited,
            lifecycle: (action_state, action_source),
            rule,
            evidence,
            submission_settled,
        } = self.sample_agent_state(name, expected)?;
        // Whether a person has an unsent draft: automated text waits while one is there.
        let person_draft = with_text
            .then(|| self.draft_present(name, &sid, false).ok())
            .flatten();
        let a = self.agents.locked();
        let ag = a
            .get(name)
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        self.check_agent_session(name, &ag.session, Some(&sid))?;
        evidence.check_agent(ag)?;
        let mut v = self.agent_view_identity(ag);
        v["person_draft"] = json!(person_draft);
        v["state"] = json!(st);
        v["source"] = json!(src);
        if let Some(rule) = rule.filter(|_| !exited) {
            v["detection"] = json!({"rule": rule, "inferred": true});
        }
        v["lifecycle_state"] = json!(action_state);
        v["lifecycle_source"] = json!(action_source);
        if action_state.to_string_lower() == "blocked" && !exited {
            let mut prompt = crate::agents::blocked_prompt(&text, v["detection"]["rule"].as_str());
            // The configured secrets are masked as well as the patterns the manifest knows.
            if let Some(lines) = prompt["lines"].as_array_mut() {
                for l in lines {
                    if let Some(t) = l.as_str() {
                        *l = json!(self.redact_text(t));
                    }
                }
            }
            v["blocked_prompt"] = prompt;
        }
        v["submission_settled"] = json!(submission_settled);
        v["submission"] =
            json!(
                (ag.submission_generation != 0).then(|| crate::agent::Submission {
                    session: sid.clone(),
                    generation: ag.submission_generation,
                })
            );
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
        Ok((v, evidence))
    }

    fn sample_prompt_state(
        self: &Arc<Self>,
        name: &str,
        sid: &str,
        require_ready: bool,
        deadline: Instant,
        wait: impl Fn(Duration),
    ) -> Result<AgentStateView, crate::proto::ErrorBody> {
        loop {
            match self
                .poll_report(name, Some(sid))
                .and_then(|()| self.agent_state(name, Some(sid)))
            {
                Err(ref e)
                    if !require_ready
                        && crate::agents::transient_state_error(e)
                        && Instant::now() < deadline
                        && !crate::runtime::lifecycle::cancelled() =>
                {
                    wait(
                        deadline
                            .saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(100)),
                    );
                }
                result => return result,
            }
        }
    }

    /// With a `grant`, the text is handed to the terminal only while that grant stands: a prompt
    /// can wait, and the check at the start of the call is then old.
    pub(crate) fn prompt_session(
        self: &Arc<Self>,
        p: Value,
        expected: Option<&str>,
        require_ready: bool,
        grant: Option<&str>,
    ) -> CallResult {
        let a: Prompt = params(p)?;
        let sid = self.x_session(&a.agent)?;
        self.check_agent_session(&a.agent, &sid, expected)?;
        self.x_check_holder(&a.agent, &sid, a.holder.as_deref())?;
        let s = self.get(&sid)?;
        let enqueue_deadline = Instant::now() + START_WINDOW;
        let wait_for_sample = |duration| {
            s.wait_change(s.generation(), duration);
        };
        let sample = self.sample_prompt_state(
            &a.agent,
            &sid,
            require_ready,
            enqueue_deadline,
            wait_for_sample,
        )?;
        let AgentStateView {
            exited,
            lifecycle: (state, _),
            mut evidence,
            ..
        } = sample;
        if exited || state == State::Blocked {
            return Err(err(
                "blocked",
                "agent cannot receive a prompt in its current state",
            ));
        }
        if require_ready && state != State::Idle {
            return Err(err("not_ready", "agent has no settled idle prompt"));
        }
        let force = Self::force_allowed(a.force)?;
        if !force && s.human_idle().is_some_and(|d| d < HUMAN_GRACE) {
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
        let initial_generation = evidence.generation;
        let (submission, ()) = loop {
            if s.snapshot().screen.scroll.offset != 0 {
                return Err(err(
                    "not_ready",
                    "return to the live screen before submitting",
                ));
            }
            let result = self.submit_agent_input(&a.agent, &sid, evidence, Some(&a.text), force, || {
                self.x_inner(|inner| {
                    let holder = inner.per.get(&a.agent).filter(|per| per.session == sid)
                        .and_then(|per| per.holder.as_deref());
                    if let Some(current) = holder && a.holder.as_deref() != Some(current) {
                        return Err(err("taken_over", format!(
                            "{} is controlled by {current}; automation is refused until it is released", a.agent
                        )));
                    }
                    self.while_granted(grant, || {
                        s.try_submit_prompt(a.text.clone(), evidence.screen_generation, !force)
                    })
                    .unwrap_or_else(|| Err(err(
                        "denied",
                        "the grant this prompt was sent under has ended",
                    )))
                })
            });
            match result {
                Err(e)
                    if !require_ready
                        && e.code == "not_ready"
                        && Instant::now() < enqueue_deadline
                        && !crate::runtime::lifecycle::cancelled() =>
                {
                    s.wait_change(
                        evidence.screen_generation,
                        enqueue_deadline
                            .saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(100)),
                    );
                    let view = self.sample_prompt_state(
                        &a.agent,
                        &sid,
                        false,
                        enqueue_deadline,
                        wait_for_sample,
                    )?;
                    if view.evidence.generation != initial_generation {
                        return Err(err("turn_replaced", "another prompt was submitted"));
                    }
                    if view.exited || view.lifecycle.0 == State::Blocked {
                        return Err(err(
                            "blocked",
                            "agent cannot receive a prompt in its current state",
                        ));
                    }
                    evidence = view.evidence;
                }
                result => break result?,
            }
        };
        if !a.wait {
            return Ok(json!({"sent": true, "submission": submission}));
        }
        self.await_submission(&a.agent, &submission, a.timeout_ms)
    }

    /// Waits for the outcome of `submission`. Phase 1: the echo of the typed text is not
    /// progress; wait briefly for recognised work, a question, a stamped report or an exit.
    /// Phase 2: wait until it settles. Work counts from the submission's shared record, so a
    /// frame only another reader sampled still starts the turn, and the outcome agrees with
    /// the completion event.
    fn await_submission(
        self: &Arc<Self>,
        name: &str,
        submission: &crate::agent::Submission,
        timeout_ms: Option<u64>,
    ) -> CallResult {
        let sid = submission.session.as_str();
        let s = self.get(sid)?;
        let kind = self.agent_reports(name, Some(sid))?.kind;
        let submitted_at = Instant::now();
        let end = submitted_at + crate::pool::wait(timeout_ms, 120_000);
        let start_by = end.min(submitted_at + START_WINDOW);
        let mut started = false;
        loop {
            let reports_pending = match self.poll_report(name, Some(sid)) {
                Ok(()) => false,
                Err(ref error) if crate::agents::transient_state_error(error) => true,
                Err(error) => return Err(error),
            };
            let AgentReports {
                generation,
                hint,
                correlated: report,
                awaiting_reported_idle,
                reported_work,
                turn,
                ..
            } = self.agent_reports(name, Some(sid))?;
            if generation != submission.generation {
                return Err(err("turn_replaced", "another prompt was submitted"));
            }
            let snap = s.snapshot();
            let reports_pending = reports_pending || snap.reports_pending;
            let text = screen_text(&snap.screen);
            // A direct PTY echo may itself contain a word from the state detector.
            let input_echo = turn.is_echo(&text);
            let observed = if snap.screen.scroll.offset != 0 || input_echo {
                State::Unknown
            } else {
                self.observe_agent_screen(&kind, &text).0
            };
            // Work counts once for the submission, whichever reader sampled it.
            let fresh = reported_work.filter(|_| !input_echo).and_then(|work| {
                work.fresh_output(observed, &text, &snap)
                    .map(|at| (work, at))
            });
            let (reported_work, activity) = match fresh {
                Some((work, at)) => self.retain_seen_work(name, submission, work, at),
                None => (reported_work, turn.activity()),
            };
            let now = Instant::now();
            let shell_back = s.shell_at_prompt();
            let identity = hint.as_ref().map(report_identity);
            let submission_identity = report.as_ref().map(report_identity);
            let (report, _) = report_in_force(shell_back, report, observed, snap.generation, now);
            let (hint, _) = report_in_force(shell_back, hint, observed, snap.generation, now);
            let limits = self.report_limits();
            let settled = settle_idle(observed, s.quiet_for(), self.settle_window());
            let (st, src) = lifecycle(
                report.as_ref(),
                hint.as_ref(),
                (settled, snap.screen.scroll.offset == 0),
                snap.exited,
                true,
                input_echo
                    || awaiting_reported_idle
                    || (!shell_back
                        && reported_work.is_some_and(|work| work.awaits_live_output(&text, &snap))),
                limits,
            );
            started |= snap.exited
                || activity
                || (src == Source::Reported
                    && st != State::Unknown
                    && report
                        .as_ref()
                        .is_some_and(|r| r.state == st && r.is_fresh(now, limits)));
            let outcome = if snap.exited {
                Some("exited")
            } else if crate::runtime::lifecycle::cancelled() {
                Some("cancelled")
            } else if st == State::Blocked && (!reports_pending || src == Source::Observed) {
                Some("blocked")
            } else if !reports_pending
                && started
                && matches!(st, State::Idle | State::Done | State::Failed)
            {
                Some("settled_after_activity")
            } else if now >= end && started {
                Some("stalled_working")
            } else if now >= start_by && !started {
                Some("uncertain_no_activity_seen")
            } else {
                None
            };
            if let Some(mut outcome) = outcome {
                let agents = self.agents.locked();
                let agent = agents
                    .get(name)
                    .ok_or_else(|| err("not_found", "agent disappeared"))?;
                if !agent.matches_submission(submission) {
                    return Err(err(
                        "turn_replaced",
                        "another prompt was submitted or the agent changed",
                    ));
                }
                let report_outcome = outcome == "settled_after_activity"
                    || (outcome == "blocked" && src == Source::Reported);
                if report_outcome
                    && (agent.report.as_ref().map(report_identity) != identity
                        || agent.submission_report.as_ref().map(report_identity)
                            != submission_identity
                        || !s.matches_screen(snap.generation, snap.exited))
                {
                    if now < end {
                        continue;
                    }
                    outcome = "stalled_working";
                }
                let mut done = json!({"sent": true, "submission": submission, "started": started, "state": st, "source": src,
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
        a.state.validate_reply(a.reply.is_some())?;
        // The status line and the reply are claims: masked, then bounded, before they
        // are kept or shown.
        let message = a.message.map(|m| self.report_message(&m));
        let reply = a
            .reply
            .map(|r| crate::platform::clip(&self.scrub_text(&r), REPLY_MAX))
            .filter(|r| !r.trim().is_empty());
        // Masked and bounded before it is kept or shown.
        let ReportDetails { submission, wait } = a.details;
        let wait = wait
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
        let correlated = submission.is_some();
        if let Some(submission) = &submission
            && !x.matches_submission(submission)
        {
            return Ok(json!({"applied": false, "reason": "stale submission"}));
        }
        if correlated
            && matches!(a.state, State::Idle | State::Done | State::Failed)
            && a.seq <= x.submission_seq
        {
            return Ok(json!({"applied": false, "reason": "stale seq"}));
        }
        let previous = if correlated {
            &x.submission_report
        } else {
            &x.report
        };
        if previous
            .as_ref()
            .is_some_and(|r| a.seq != 0 && a.seq <= r.seq)
        {
            return Ok(json!({"applied": false, "reason": "stale seq"}));
        }
        let sid = x.session.clone();
        // Resolve the session handle before acquiring the model lock. Other
        // runtime operations take the sessions lock before the model lock.
        let session_handle = self.get(&sid).ok();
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
        // A pane's current occupant can report an initial reply before any managed
        // submission exists. Once a turn is submitted, only its stamp can publish a reply.
        let initial_pane_reply =
            occupant.is_some() && x.submission_generation == 0 && submission.is_none();
        let reply = reply.filter(|_| correlated || initial_pane_reply);
        let (screen_gen, work_screen) = capture_report_screen(session_handle.as_deref(), a.state);
        let report = Report {
            state: a.state,
            message,
            seq: a.seq,
            at: Instant::now(),
            wait,
            screen_gen,
            set_aside: false,
            reply: reply.clone(),
        };
        let starts_turn = submission.is_none() && x.starts_reported_turn(a.state);
        x.record_report(report, correlated, submission.is_none(), work_screen);
        if let Some((_, _, _, Some(named))) = occupant
            && x.kind == named.kind
            && x.provider_session
                .as_deref()
                .is_some_and(|id| crate::agents::transcript::belongs_to_session(&named, id))
        {
            x.transcript = Some(named);
        }
        if let Some(text) = &reply {
            crate::agents::integ::thread_push(self, x, "reported", "reply", text);
        }
        drop(model);
        let completion = if correlated {
            session_handle
                .as_deref()
                .and_then(|session| self.reserve_report_completion(x, session, &session.snapshot()))
        } else {
            None
        };
        if starts_turn {
            self.x_per(&a.agent, &sid, |per| per.report_done = false);
        }
        // A turn that starts and ends between two samples still counts.
        let checkpoint = (correlated
            || matches!(a.state, State::Working | State::Blocked)
            || (x.submission_generation == 0 && matches!(a.state, State::Done | State::Failed)))
        .then(|| self.note_reported(&a.agent, &sid, a.state, correlated))
        .flatten();
        drop(ag);
        if let Some(event) = completion {
            self.emit("agent.state", event);
        }
        if correlated {
            let _ = self.agent_state(&a.agent, Some(&sid));
        }
        if let Some((dir, turn)) = checkpoint {
            self.queue_checkpoint(&a.agent, a.state.to_string_lower(), dir, turn);
        }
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
                // The agent in the caller's own pane may have no record yet: it gets one below,
                // once something started.
                let own = self
                    .caller_agent()
                    .filter(|c| a.parent.as_ref() == Some(&c.name));
                if let Some(parent) = &a.parent
                    && own.is_none()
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
                let parent = match &own {
                    Some(c) => Some(crate::pane_env::add_pane_agent(
                        &mut agents,
                        &c.pane,
                        &c.session,
                    )),
                    None => a.parent,
                };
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
                        parent,
                        role: a.role,
                        lifetime: a.lifetime,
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
                        last_state: State::Unknown,
                        last_display_state: State::Unknown,
                        last_wait: None,
                        wait_since: now,
                        turn_record: Default::default(),
                        conversation: Default::default(),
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
            "agent.prompt" => self.prompt_session(p, None, false, Self::grant_token().as_deref()),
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
                    let mut any_matched = false;
                    let mut all_matched = true;
                    for (name, sid) in &targets {
                        let sample = self
                            .poll_report(name, Some(sid))
                            .and_then(|()| self.agent_state(name, Some(sid)));
                        let (st, src, matched) = match sample {
                            Ok(view) => {
                                let (st, src) = view.lifecycle;
                                (st, src, until.contains(&st))
                            }
                            Err(ref e) if crate::agents::transient_state_error(e) => {
                                (State::Unknown, Source::Observed, false)
                            }
                            Err(e) => return Err(e),
                        };
                        any_matched |= matched;
                        all_matched &= matched;
                        states.push(json!({"agent": name, "state": st, "source": src}));
                    }
                    let done = if all { all_matched } else { any_matched };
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
                let sid = self.agent_state(&a.agent, None)?.session;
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

#[cfg(test)]
#[path = "agents_api/readiness_tests.rs"]
mod readiness_tests;
