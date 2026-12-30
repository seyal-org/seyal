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
    run_id: Option<String>,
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
    /// The agent's own report token (`SEYAL_AGENT_TOKEN`): vouches for the report (a caller that
    /// is neither the agent's own pane nor a person needs it) and lifts the bound on how far
    /// `seq` may jump. A wrong one is refused.
    agent_token: Option<String>,
}

pub(crate) struct AgentStateView {
    state: State,
    source: Source,
    text: String,
    session: String,
    wait: Option<Value>,
    report_ended: bool,
    reports_pending: bool,
    exited: bool,
    lifecycle: (State, Source),
    rule: Option<String>,
    evidence: StateEvidence,
    /// The current submission ended with an accepted stamped terminal report, or recognized
    /// same-submission work returned to a stable observed idle prompt. Unstamped hints alone
    /// cannot settle it; the live view must show no new work or question.
    submission_settled: bool,
    approval_guarded: bool,
    composer_deadline: Option<Instant>,
}

type ReportIdentity = (Instant, u64, bool);

mod approval_release;
mod blocked_input;
mod prompt;
mod start;
mod state_evidence;
mod wait;
pub(crate) use prompt::SubmissionText;
use state_evidence::{
    AgentReports, ApprovalAnswerEvidence, approval_answered_on_screen,
    approval_terminal_matches_guard, capture_report_screen, explicit_approval_finished,
    live_screen_fingerprint, report_identity, report_in_force, session_exit_failure,
};
pub(crate) use state_evidence::{StateEvidence, turn_ended};

impl Runtime {
    pub(crate) fn report_screen(
        &self,
        sid: &str,
        state: State,
        approval: bool,
    ) -> (u64, Option<ReportedWork>, Option<u64>) {
        capture_report_screen(self.get(sid).ok().as_deref(), state, approval)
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
        if !blocked {
            self.draft_gate(&name, session)?;
        }
        Ok(())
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
        let (draft, input, unsent) = self.input_draft(name, session)?;
        let present = blocked_input::screen_draft_present(draft, &input, unsent);
        // Only an empty input line settles the keys suggested; a read leaves a non-empty
        // placeholder's known unsent text alone if the cursor moved back to its start.
        if heal && draft == Draft::Absent && !present {
            self.get(session)?.clear_person_unsent();
        }
        Ok(present)
    }

    /// The verdict of the agent's screen alone, with the text on its input line, when the cursor
    /// is on that line.
    pub(crate) fn input_line_text(
        &self,
        name: &str,
        session: &str,
    ) -> Result<Option<(crate::agents::manifest::Draft, String)>, crate::proto::ErrorBody> {
        let kind = self
            .agents
            .locked()
            .get(name)
            .map(|a| a.kind.clone())
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        let screen = self.get(session)?.snapshot().screen;
        let line = self.x_inner(|i| {
            crate::agents::manifest::cursor_line(
                &screen,
                &i.manifest.active.manifest.input_for(&kind),
            )
        });
        let unsent = self.get(session)?.person_unsent();
        Ok(line.map(|(draft, text)| {
            let draft = if blocked_input::screen_draft_present(draft, &text, unsent) {
                crate::agents::manifest::Draft::Present
            } else {
                draft
            };
            (draft, text)
        }))
    }

    /// What the agent's screen says about a person's draft, and whether the person's own keys
    /// left text unsent in the session.
    pub(crate) fn input_draft(
        &self,
        name: &str,
        session: &str,
    ) -> Result<(crate::agents::manifest::Draft, String, bool), crate::proto::ErrorBody> {
        let kind = self
            .agents
            .locked()
            .get(name)
            .map(|a| a.kind.clone())
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        let s = self.get(session)?;
        let screen = s.snapshot().screen;
        let (draft, input) = self.x_inner(|i| {
            crate::agents::manifest::input_line(
                &screen,
                &i.manifest.active.manifest.input_for(&kind),
            )
        });
        Ok((draft, input, s.person_unsent()))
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
                occupant: ag.created,
                session: ag.session.clone(),
                run_id: ag.run.id.clone(),
                kind: ag.kind.clone(),
                generation: ag.submission_generation,
                hint: ag.report.clone(),
                correlated: ag.submission_report.clone(),
                approval_guard: ag.approval_guard,
                discovered_pgid: ag.discovered_pgid,
                awaiting_reported_idle: ag.awaiting_reported_idle,
                reported_work: ag.reported_work,
                turn: ag.turn_record.clone(),
            }
        };
        self.check_agent_session(name, &reports.session, expected)?;
        Ok(reports)
    }

    /// Detect once from a bounded physical live-screen window, preserving the manifest's state
    /// priority and cursor requirements.
    pub(crate) fn observe_agent_live_screen(
        &self,
        kind: &str,
        screen: &seyal_protocol::screen::Screen,
    ) -> (State, Option<String>, Option<crate::agent::WaitKind>) {
        let detection = self.x_inner(|inner| inner.manifest.active.detect_live(kind, screen));
        let wait = detection
            .rule
            .as_ref()
            .and_then(|rule| rule.wait)
            .map(crate::agents::manifest::HookWait::kind);
        (
            detection.observed(),
            detection.rule.map(|rule| rule.id),
            wait,
        )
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
                    if matches!(
                        error.code.as_str(),
                        "report_changed" | "screen_changed" | "turn_replaced"
                    ) =>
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
            occupant,
            session: sid,
            run_id,
            kind,
            generation,
            hint: report,
            correlated: submission_report,
            mut approval_guard,
            discovered_pgid,
            awaiting_reported_idle,
            reported_work,
            turn,
        } = self.agent_reports(name, expected)?;
        let session = self.get(&sid)?;
        let foreground = session.pids().1;
        let snap = session.snapshot();
        if discovered_pgid.is_some_and(|pgid| foreground != Some(pgid)) {
            return Err(err("foreground_changed", "discovered foreground changed"));
        }
        let text = screen_text(&snap.screen);
        let (now, lim) = (Instant::now(), self.report_limits());
        let input_echo = turn.is_echo(&text);
        let (mut raw_observed, mut rule, screen_wait, mut detail, composer) = if input_echo {
            let composer = self.x_inner(|inner| {
                inner
                    .manifest
                    .active
                    .manifest
                    .settles_on_composer(&kind)
                    .then(|| state_evidence::ComposerSample {
                        manifest: inner.manifest.active_marker.clone(),
                        block: None,
                    })
            });
            (State::Unknown, None, None, None, composer)
        } else {
            self.observe_agent_live_screen_cached(
                name,
                &sid,
                occupant,
                &run_id,
                &kind,
                &snap.screen,
            )
        };
        let shell_back = session.shell_at_prompt();
        if raw_observed == State::Failed
            && (shell_back
                || (generation != 0 && reported_work.is_none())
                || reported_work.is_some_and(|work| work.awaits_live_output(&text, &snap)))
        {
            // The banner can survive in the viewport from a prior turn. Its underlying empty
            // composer still supplies readiness evidence under the usual submit barrier.
            raw_observed = State::Idle;
            rule = None;
            detail = None;
        }
        let settle_window = self.settle_window();
        let mut evidence = StateEvidence {
            occupant,
            generation,
            hint: report.as_ref().map(report_identity),
            correlated: submission_report.as_ref().map(report_identity),
            approval_guard,
            discovered_pgid,
            foreground,
            idle_report_deadline: None,
            screen_generation: snap.generation,
            composer: None,
        };
        let (composer_epoch, composer_deadline) = if let Some(mut sample) = composer {
            if snap.exited {
                sample.block = None;
            }
            evidence.sample_composer_idle(self, name, &session, sample, now, settle_window)?
        } else {
            (None, None)
        };
        let observed = if composer_deadline.is_some() {
            State::Unknown
        } else if evidence.composer.is_some() {
            State::Idle
        } else {
            settle_idle(raw_observed, session.quiet_for(), settle_window)
        };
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
            awaiting_reported_idle
                || (!turn.confirmed_end()
                    && (input_echo
                        || (!shell_back
                            && reported_work.is_some_and(|work| {
                                work.awaits_idle_evidence(&text, &snap, composer_epoch)
                            })))),
            lim,
        );
        if (action_state, action_source) == (State::Idle, Source::Reported) {
            evidence.idle_report_deadline =
                submission_report.as_ref().map(|report| report.at + lim.ttl);
        }
        let require_settled_composer = |(state, source)| {
            if state == State::Idle && composer_deadline.is_some() {
                (State::Unknown, Source::Observed)
            } else {
                (state, source)
            }
        };
        let (action_state, action_source) = require_settled_composer((action_state, action_source));
        let (st, src) =
            require_settled_composer(resolve_at(report.as_ref(), observed, snap.exited, lim, now));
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
        let (mut st, mut src) = if failed_exit.is_some() {
            (State::Failed, Source::Observed)
        } else {
            (st, src)
        };
        let (mut action_state, mut action_source) = if snap.exited {
            (st, src)
        } else {
            (action_state, action_source)
        };
        let mut wait = if snap.exited {
            failed_exit
        } else if src == Source::Observed
            && let Some(detail) = detail
            && matches!(st, State::Blocked | State::Failed)
        {
            Some(crate::agent::Wait {
                kind: if st == State::Failed {
                    crate::agent::WaitKind::Error
                } else {
                    screen_wait.unwrap_or(crate::agent::WaitKind::Approval)
                },
                source: Source::Observed,
                confidence: crate::agent::Confidence::Low,
                detail: Some(crate::platform::clip(
                    &crate::agents::sanitize(&self.redact_text(&detail), 200, false),
                    200,
                )),
                background: None,
            })
        } else {
            wait_for(
                report.as_ref(),
                st,
                src,
                now,
                lim,
                screen_wait.filter(|_| live_observed == st),
            )
        };
        let mut a = self.agents.locked();
        let ag = a
            .get_mut(name)
            .ok_or_else(|| err("not_found", "agent disappeared"))?;
        self.check_agent_session(name, &ag.session, Some(&sid))?;
        if ag
            .discovered_pgid
            .is_some_and(|pgid| session.pids().1 != Some(pgid))
        {
            return Err(err("foreground_changed", "discovered foreground changed"));
        }
        evidence.check_agent(ag)?;
        if live_observed == State::Blocked
            && screen_wait != Some(crate::agent::WaitKind::Input)
            && snap.screen.scroll.offset == 0
            && session.matches_screen(snap.generation, snap.exited)
            && let Some(mut guard) = approval_guard
            && !guard.ambiguous
        {
            let screen = live_screen_fingerprint(&snap.screen);
            if guard.answer.is_some_and(|answer| {
                snap.generation > answer.screen_generation && screen != guard.screen
            }) {
                guard.answer = None;
            }
            guard.screen = screen;
            guard.screen_gen = snap.generation;
            guard.recognized = true;
            guard.cancel_baseline =
                approval_release::cancellation_sample(self, &ag.kind, &snap, foreground, false);
            ag.approval_guard = Some(guard);
            approval_guard = Some(guard);
            evidence.approval_guard = Some(guard);
        }
        if action_state == State::Idle
            && !evidence.matches_screen(self, &session, &ag.kind, snap.exited)
        {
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
            ag.observed_provider_session = None;
        }
        if ended && let Some(report) = ag.report.as_mut() {
            report.set_aside = true;
            evidence.hint = Some(report_identity(report));
        }
        if submission_ended && let Some(report) = ag.submission_report.as_mut() {
            report.set_aside = true;
            evidence.correlated = Some(report_identity(report));
        }
        // A pane can finish an explicitly answered turn before any sample saw it working.
        let explicit_terminal = approval_guard.is_some_and(|guard| {
            generation == guard.generation
                && matches!(live_observed, State::Idle | State::Done | State::Failed)
                && !snap.output_ended
                && explicit_approval_finished(
                    guard,
                    report.as_ref(),
                    session.pids().1,
                    snap.generation,
                    snap.output_at,
                    now,
                    lim,
                )
        });
        let native_cancel = approval_guard.is_some_and(|guard| {
            approval_release::native_approval_cancelled(
                self,
                &ag.kind,
                &session,
                guard,
                &snap,
                generation,
                live_observed,
            )
        });
        let background_stop = !snap.output_ended
            && snap.screen.scroll.offset == 0
            && !matches!(raw_observed, State::Blocked | State::Failed)
            && approval_guard.is_some_and(|guard| {
                approval_release::approval_background_finished(
                    guard,
                    report.as_ref(),
                    generation,
                    now,
                    lim,
                )
            });
        let approval_answered = explicit_terminal
            || native_cancel
            || background_stop
            || approval_guard
                .filter(|guard| !guard.ambiguous)
                .is_some_and(|guard| {
                    let confirmed_idle = approval_terminal_matches_guard(
                        guard,
                        generation,
                        submission_report.as_ref(),
                        now,
                        lim,
                    );
                    let changed_after_baseline = guard.screen.is_some_and(|screen| {
                        !ReportedWork::new(guard.at, Some(screen)).awaits_live_output(&text, &snap)
                    });
                    approval_answered_on_screen(
                        guard,
                        ApprovalAnswerEvidence {
                            shell_back,
                            observed: live_observed,
                            submission_generation: generation,
                            screen_generation: snap.generation,
                            output_at: snap.output_at,
                            screen: live_screen_fingerprint(&snap.screen),
                            changed_after_baseline,
                            confirmed_idle,
                            now,
                        },
                    )
                });
        if approval_answered && evidence.matches_screen(self, &session, &ag.kind, snap.exited) {
            ag.approval_guard = None;
            evidence.approval_guard = None;
            if native_cancel && let Some(guard) = approval_guard {
                let exact = |report: &&mut Report| report.id == guard.report_id;
                if let Some(report) = ag.report.as_mut().filter(exact) {
                    report.set_aside = true;
                    evidence.hint = Some(report_identity(report));
                }
                if let Some(report) = ag.submission_report.as_mut().filter(exact) {
                    report.set_aside = true;
                    evidence.correlated = Some(report_identity(report));
                }
                (st, src) = (State::Idle, Source::Observed);
                (action_state, action_source) = (st, src);
                wait = None;
            }
            if native_cancel || background_stop {
                ag.reported_work = None;
                ag.awaiting_reported_idle = false;
                if background_stop && live_observed == State::Idle {
                    (action_state, action_source) = (State::Idle, Source::Reported);
                }
            }
            if explicit_terminal
                && !turn.submitted_by_core
                && let Some(report) = &report
            {
                ag.reported_work = None;
                ag.awaiting_reported_idle = false;
                action_state = report.state;
                action_source = Source::Reported;
            }
        }
        if ag.approval_guard.is_some() && !snap.exited {
            action_state = State::Blocked;
            action_source = Source::Reported;
        }
        if action_state != State::Idle {
            evidence.composer = None;
        }
        let kind = wait.as_ref().map(|w| w.kind);
        // A report is settled only when the live sample bears it out.
        let live = snap.screen.scroll.offset == 0;
        let decision = ag.turn_record.reduce(crate::agent::turn::Sample {
            generation,
            live,
            blocked: ag.approval_guard.is_some(),
            observed: live_observed,
            lifecycle: (action_state, action_source),
            fresh_stamp: ag
                .submission_report
                .as_ref()
                .is_some_and(|r| r.is_fresh(now, lim)),
        });
        // The turn record is the observed completion receipt. Once this exact generation has a
        // live idle sample, retire only the submit-work barrier that was present in the sample
        // and still belongs to this occupant/report generation. A newer report may have replaced
        // it while the screen was being read; that newer barrier must remain active.
        if decision.settled
            && generation != 0
            && live_observed == State::Idle
            && ag.submission_generation == generation
            && ag.reported_work == reported_work
        {
            ag.reported_work = None;
            ag.turn_record.retire_echo();
        }
        let submission_settled = decision.settled;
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
        let turn_finished =
            if ag.approval_guard.is_some() || (generation != 0 && ag.completion_emitted) {
                false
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
                // Events, prompt waiters and task verification must agree on this sample.
                submission_settled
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
        let changed = ag.last_display_state != st || ag.last_wait != kind;
        let approval_guarded = ag.approval_guard.is_some();
        if changed {
            ag.last_display_state = st;
            ag.last_wait = kind;
            ag.wait_since = now;
        }
        self.project_run_state(
            ag,
            action_state,
            action_source,
            submission_settled,
            turn_finished,
        );
        let since = now.saturating_duration_since(ag.wait_since);
        let run_id = ag.run.id.clone();
        drop(a);
        let wait = wait.map(|w| w.to_json(since.as_millis() as u64));
        if changed || turn_finished {
            let mut event = json!({"agent": name, "session": sid, "run_id":run_id, "state": st, "wait": wait, "turn_finished": turn_finished});
            if let Some(submission) = submission {
                event["session"] = json!(sid);
                event["state"] = json!(action_state);
                event["submission"] = json!(submission);
            }
            self.emit("agent.state", event);
        }
        Ok(AgentStateView {
            composer_deadline,
            state: st,
            source: src,
            text,
            session: sid,
            wait,
            report_ended: ended,
            reports_pending: snap.reports_pending,
            exited: snap.exited,
            lifecycle: (action_state, action_source),
            rule,
            evidence,
            submission_settled,
            approval_guarded,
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
        self.agent_json_with_evidence_projection(name, with_text, expected, true)
    }

    pub(crate) fn agent_json_with_evidence_projection(
        &self,
        name: &str,
        with_text: bool,
        expected: Option<&str>,
        include_places: bool,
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
            ..
        } = self.sample_agent_state(name, expected)?;
        // Read the composer once for the draft and interrupted submission indicators.
        let input = self.input_draft(name, &sid).ok();
        let person_draft = input.as_ref().map(|(draft, text, unsent)| {
            blocked_input::screen_draft_present(*draft, text, *unsent)
        });
        let a = self.agents.locked();
        let ag = a
            .get(name)
            .ok_or_else(|| err("not_found", format!("no agent {name}")))?;
        self.check_agent_session(name, &ag.session, Some(&sid))?;
        if ag.discovered_pgid.is_some_and(|pgid| {
            self.get(&sid)
                .ok()
                .is_none_or(|session| session.pids().1 != Some(pgid))
        }) {
            return Err(err("foreground_changed", "discovered foreground changed"));
        }
        evidence.check_agent(ag)?;
        let mut v = if include_places {
            self.agent_view_identity(ag)
        } else {
            self.agent_view_identity_for_list(ag)
        };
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
        if !exited
            && !submission_settled
            && !matches!(st, State::Failed | State::Blocked)
            && ag.submission_generation != 0
            && !ag.turn_record.activity()
            && ag
                .reported_work
                .is_some_and(|work| work.has_waited(START_WINDOW))
            && input.as_ref().is_some_and(|(draft, _, unsent)| {
                *draft == crate::agents::manifest::Draft::Present && !unsent
            })
        {
            v["submission_input_pending"] = json!(true);
        }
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
            Some(r) => {
                json!({"state": r.state, "seq": r.seq, "id": r.id, "via": r.via, "age_secs": r.at.elapsed().as_secs(),
                "stale": ended || !r.is_fresh(Instant::now(), self.report_limits()), "ttl_secs": report_ttl().as_secs(),
                "wait": r.wait.as_ref().map(|w| w.to_json(r.at.elapsed().as_millis() as u64))})
            }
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

    /// The screen text of an `agent.get` view as a caller may see it (HNB-03): withheld for an
    /// agent marked private (as `agent.read` refuses it), masked like every other read otherwise.
    /// Internal sampling never goes through here, so state detection still sees the raw screen.
    pub(crate) fn guard_screen_text(&self, name: &str, v: &mut Value) {
        let Some(text) = v["text"].as_str().map(str::to_owned) else {
            return;
        };
        let sid = self.agents.locked().get(name).map(|a| a.session.clone());
        let private = sid.is_some_and(|sid| self.x_per(name, &sid, |per| per.private));
        if private {
            v.as_object_mut().map(|o| o.remove("text"));
            v["text_withheld"] = json!("private");
        } else {
            v["text"] = json!(self.redact_text(&text));
        }
    }

    pub(crate) fn apply_agent_report(
        self: &Arc<Self>,
        p: Value,
        occupant: Option<crate::pane_env::PaneReportOccupant<'_>>,
    ) -> CallResult {
        let a: Rep = params(p)?;
        if self.is_acp(&a.agent) {
            return Err(err(
                "unsupported_driver",
                "structured turns are reported on their exact adapter connection",
            ));
        }
        let pane_occupant = occupant.is_some();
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
        // Read before the agents lock: the session whose pane token this caller holds, if any.
        let pane_token_session = self.caller_pane_token_session();
        let pane_approval = occupant.as_ref().is_some_and(|(_, session, _, _)| {
            submission.is_none()
                && a.agent_token.is_none()
                && a.state == State::Blocked
                && wait
                    .as_ref()
                    .is_some_and(|wait| wait.kind == crate::agent::WaitKind::Approval)
                && (pane_token_session.as_deref() == Some(*session)
                    || crate::access::acts_for_person(&crate::access::current()))
        });
        let mut ag = self.agents.locked();
        let x = if let Some((pane, session, created, _)) = &occupant {
            // A pane report may have resolved its provisional label just before an explicit
            // start renamed the same occupant. Re-find only this pane-bound caller's exact
            // occupant under the final registry lock; label-based callers keep their authority
            // tied to the label they supplied.
            let Some(agent) = ag.values_mut().find(|agent| {
                agent.pane.as_deref() == Some(pane)
                    && agent.session == *session
                    && agent.created == *created
            }) else {
                if pane_approval
                    && let Some(name) = self.hold_changed_pane_approval(&mut ag, pane, session)
                {
                    return Ok(
                        json!({"applied": false, "reason": "pane occupant changed", "agent":name}),
                    );
                }
                return Err(err("not_found", "pane occupant changed"));
            };
            agent
        } else {
            ag.get_mut(&a.agent)
                .ok_or_else(|| err("not_found", format!("no agent {}", a.agent)))?
        };
        let report_agent = x.name.clone();
        if a.run_id.as_ref().is_some_and(|id| id != &x.run.id) {
            return Ok(json!({"applied":false, "reason":"stale run"}));
        }
        if let Some((pane, session, created, _)) = &occupant
            && (x.pane.as_deref() != Some(pane) || x.session != *session || x.created != *created)
        {
            return Ok(json!({"applied": false, "reason": "pane occupant changed"}));
        }
        if !self.outcome_is_current(x, occupant.as_ref()) {
            return Ok(json!({"applied": false, "reason": "stale transcript outcome"}));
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
        // Who vouches for this report. The agent's own pane (a pane token whose session this
        // is) and its report token are the agent speaking; any other caller is `control`, whose
        // `seq` may not jump far ahead: a counter pushed to the top would lock the agent out.
        let own_pane = pane_token_session.as_deref() == Some(x.session.as_str());
        let token_ok = match &a.agent_token {
            Some(t) => {
                let stored = self.x_inner(|i| {
                    i.per
                        .get(&report_agent)
                        .filter(|p| p.session == x.session)
                        .map(|p| p.token.clone())
                        .unwrap_or_default()
                });
                if !crate::agents::token_matches(&stored, t) {
                    return Err(err("denied", "wrong agent token"));
                }
                true
            }
            None => false,
        };
        let via = if token_ok {
            "token"
        } else if own_pane {
            "pane"
        } else {
            "control"
        };
        // FXR-06: a state is accepted from the agent itself (its token or its own pane) or from
        // a person at the window. Any other caller, whatever its scopes, is refused, and with it
        // `seq` 0 (the "no ordering" report that nothing could supersede).
        if via == "control" && !crate::access::acts_for_person(&crate::access::current()) {
            return Err(err(
                "denied",
                format!(
                    "agent {} state is accepted only with the agent's own agent_token \
                     (SEYAL_AGENT_TOKEN) or from the agent's own pane",
                    report_agent
                ),
            ));
        }
        let sid = x.session.clone();
        let run_id = x.run.id.clone();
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
        let foreground_changed = x.discovered_pgid.is_some_and(|pgid| {
            session_handle
                .as_deref()
                .is_none_or(|session| session.pids().1 != Some(pgid))
        });
        if foreground_changed {
            // Keep only a sticky veto; never attribute this hook to the discovered process.
            if pane_approval {
                x.retain_ambiguous_approval();
            }
            return Ok(json!({"applied": false, "reason": "discovered foreground changed"}));
        }
        if via == "control"
            && !crate::agents::seq_in_bounds(previous.as_ref().map_or(0, |r| r.seq), a.seq)
        {
            return Err(err(
                "invalid_params",
                format!(
                    "seq may move ahead by at most {} without the agent's token",
                    crate::agents::SEQ_JUMP_MAX
                ),
            ));
        }
        if previous
            .as_ref()
            .is_some_and(|r| a.seq != 0 && a.seq <= r.seq)
        {
            return Ok(json!({"applied": false, "reason": "stale seq"}));
        }
        // A direct control action can change the binding. An authenticated hook from this
        // pane and kind can establish it once, and cannot replace a different session.
        if let Some(ps) = a.provider_session {
            if !crate::access::acts_for_person(&crate::access::current()) {
                return Err(err(
                    "denied",
                    "only control can bind a provider session directly",
                ));
            }
            if x.transcript_session() != Some(&ps) {
                self.clear_hook_join(&x.name, &x.session);
            }
            x.bind_control_session(ps);
        }
        if let Some((_, _, _, Some(identity))) = occupant.as_ref()
            && x.kind == identity.kind
        {
            let mut matches_control = true;
            if own_pane && identity.malformed_session {
                matches_control = false;
                x.observed_provider_session = None;
                x.transcript = None;
                self.clear_hook_join(&x.name, &x.session);
            } else if own_pane && let Some(reported) = &identity.session {
                if let Some(control) = &x.provider_session {
                    matches_control = reported == control;
                    if matches_control {
                        x.observed_provider_session.clone_from(&identity.session);
                    } else {
                        x.observed_provider_session = None;
                        x.transcript = None;
                        self.clear_hook_join(&x.name, &x.session);
                    }
                } else if x.observed_provider_session.as_deref() != Some(reported) {
                    if x.observed_provider_session.is_some() {
                        self.clear_hook_join(&x.name, &x.session);
                    }
                    x.transcript = None;
                    x.observed_provider_session.clone_from(&identity.session);
                }
            }
            if matches_control
                && let Some(named) = &identity.transcript
                && x.transcript_session().is_some_and(|id| {
                    let own_session = own_pane && identity.session.as_deref() == Some(id);
                    match identity.header_bound {
                        // Some providers flush after reporting. Keep an initial candidate
                        // for the on-demand header check, and keep a prior path if the new
                        // header could not be checked.
                        Some(verified) => own_session && (verified || x.transcript.is_none()),
                        None => {
                            (x.provider_session.is_some() || own_session)
                                && crate::agents::transcript::belongs_to_session(named, id)
                        }
                    }
                })
            {
                x.transcript = Some(named.clone());
            }
        }
        // A pane's current occupant can report an initial reply before any managed
        // submission exists. Once a turn is submitted, only its stamp can publish a reply.
        let initial_pane_reply =
            occupant.is_some() && x.submission_generation == 0 && submission.is_none();
        let reply = reply.filter(|_| correlated || initial_pane_reply);
        let approval = a.state == State::Blocked
            && wait
                .as_ref()
                .is_some_and(|wait| wait.kind == crate::agent::WaitKind::Approval);
        let (screen_gen, work_screen, approval_screen) =
            capture_report_screen(session_handle.as_deref(), a.state, approval);
        let report = Report {
            state: a.state,
            message,
            seq: a.seq,
            id: crate::agent::next_report_id(),
            at: Instant::now(),
            wait,
            screen_gen,
            set_aside: false,
            reply: reply.clone(),
            via,
        };
        let starts_turn = submission.is_none() && x.starts_reported_turn(a.state);
        x.record_report(
            report,
            correlated,
            submission.is_none(),
            work_screen,
            approval_screen,
        );
        if let Some(text) = &reply {
            crate::agents::integ::thread_push(self, x, "reported", "reply", text);
        }
        self.run_report(x, correlated);
        drop(model);
        let completion = if correlated {
            session_handle
                .as_deref()
                .and_then(|session| self.reserve_report_completion(x, session, &session.snapshot()))
        } else {
            None
        };
        if starts_turn {
            self.x_per(&report_agent, &sid, |per| per.report_done = false);
        }
        // A turn that starts and ends between two samples still counts.
        let checkpoint = (correlated
            || matches!(a.state, State::Working | State::Blocked)
            || (x.submission_generation == 0 && matches!(a.state, State::Done | State::Failed)))
        .then(|| self.note_reported(&report_agent, &sid, a.state, correlated))
        .flatten();
        drop(ag);
        if let Some(event) = completion {
            self.emit("agent.state", event);
        }
        self.publish_team_wait();
        self.agent_wait
            .publish_target(&crate::agent_wait::WaitTarget {
                session: sid.clone(),
                run_id,
            });
        if correlated {
            let _ = self.agent_state(&report_agent, Some(&sid));
        }
        if let Some((dir, turn)) = checkpoint {
            self.queue_checkpoint(&report_agent, a.state.to_string_lower(), dir, turn);
        }
        let mut result = json!({"applied": true});
        if pane_occupant {
            result["agent"] = json!(report_agent);
        }
        Ok(result)
    }

    pub(crate) fn agent_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        match method {
            "agent.start" => self.start_agent_pty(p, None, None),
            "agent.list" => {
                let page: crate::paging::Page = params(p.clone())?;
                let mut names: Vec<String> = self.agents.locked().keys().cloned().collect();
                names.sort();
                let mut places_cache = crate::agents::places::PlacesRequestCache::new();
                let mut rows = names
                    .iter()
                    .filter_map(|name| {
                        self.agent_json_for_list_with_current_dir(name, None)
                            .ok()
                            .map(|(mut view, current_dir)| {
                                let places = self.scoped_agent_places_cached_at(
                                    view["agent"].as_str().unwrap_or(name),
                                    view["session"].as_str().unwrap_or(""),
                                    &mut places_cache,
                                    current_dir.as_deref(),
                                );
                                Self::set_scoped_agent_list_places(&mut view, places);
                                view
                            })
                    })
                    .collect::<Vec<_>>();
                let current_sessions: std::collections::HashMap<String, String> = self
                    .agents
                    .locked()
                    .iter()
                    .map(|(name, agent)| (name.clone(), agent.session.clone()))
                    .collect();
                if !places_cache.validate_and_commit(self) {
                    for view in &mut rows {
                        Self::set_scoped_agent_list_places(
                            view,
                            crate::agents::places::Places::default().view(),
                        );
                    }
                }
                rows.retain(|view| {
                    view["agent"]
                        .as_str()
                        .zip(view["session"].as_str())
                        .is_some_and(|(name, session)| {
                            current_sessions
                                .get(name)
                                .is_some_and(|current| current == session)
                        })
                });
                crate::paging::listing(rows, page)
            }
            "agent.get" => {
                let a: One = params(p)?;
                let mut v = self.agent_json(&a.agent, true, None)?;
                self.guard_screen_text(&a.agent, &mut v);
                Ok(v)
            }
            "agent.report" => self.apply_agent_report(p, None),
            "agent.prompt" => {
                self.prompt_session(p, None, false, Self::grant_token().as_deref(), None)
            }
            "agent.wait" => self.agent_wait(p),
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
                let (ag, report) = self.finish_agent(&a.agent, &sid, "closed")?;
                let persistence_debt = report["persistence_debt"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                match ag.pane {
                    Some(p) => {
                        self.call_implied("pane.terminate", json!({"pane": p, "confirm": true}))?;
                    }
                    None => self.end_session(&ag.session),
                }
                if !persistence_debt.is_empty() {
                    return Err(err(
                        "persistence_unavailable",
                        format!(
                            "closed agent, but task receipts remain unsettled: {}",
                            persistence_debt.join(", ")
                        ),
                    ));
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

impl Runtime {
    pub(crate) fn reserve_agent_start(&self, session: &str) -> AgentStartReservation<'_> {
        self.agent_starting_sessions
            .locked()
            .insert(session.to_owned());
        AgentStartReservation {
            sessions: &self.agent_starting_sessions,
            session: session.to_owned(),
        }
    }
}

pub(crate) struct AgentStartReservation<'a> {
    sessions: &'a std::sync::Mutex<std::collections::HashSet<String>>,
    session: String,
}

impl Drop for AgentStartReservation<'_> {
    fn drop(&mut self) {
        self.sessions.locked().remove(&self.session);
    }
}

#[cfg(test)]
#[path = "agents_api/readiness_tests.rs"]
mod readiness_tests;

#[cfg(test)]
#[path = "agents_api/blocked_input_tests.rs"]
mod blocked_input_tests;

#[cfg(test)]
#[path = "agents_api/blocked_input_faults_tests.rs"]
mod blocked_input_faults_tests;
