//! `agent.prompt`: typing a prompt into an agent, waiting for it to be taken, and interrupting it.

use super::*;

pub(crate) enum SubmissionText<'a> {
    Prompt(&'a str),
    Internal(&'a str),
}

impl Runtime {
    /// Publish the submission record and enqueue input under the occupant lock. Report
    /// producers can read the stamp once the input has been queued.
    pub(crate) fn submit_agent_input<T>(
        &self,
        name: &str,
        session: &str,
        evidence: StateEvidence,
        text: Option<SubmissionText<'_>>,
        merge: bool,
        send: impl FnOnce() -> Result<T, crate::proto::ErrorBody>,
    ) -> Result<(crate::agent::Submission, T), crate::proto::ErrorBody> {
        // Before the agents lock: reading the manifest takes the locks in the other order.
        if !merge {
            self.draft_gate(name, session)?;
        }
        let pty = self.get(session)?;
        let mut agents = self.agents.locked();
        let agent = agents
            .get_mut(name)
            .ok_or_else(|| err("not_found", "agent disappeared"))?;
        self.check_agent_session(name, &agent.session, Some(session))?;
        evidence
            .check_agent(agent)
            .map_err(|e| err("not_ready", e.message))?;
        if agent.approval_guard.is_some() {
            return Err(err(
                "blocked",
                "agent cannot receive input while an approval remains unresolved",
            ));
        }
        if agent
            .discovered_pgid
            .is_some_and(|pgid| pty.pids().1 != Some(pgid))
        {
            return Err(err("foreground_changed", "discovered foreground changed"));
        }
        let generation = crate::agent::next_submission_generation()
            .ok_or_else(|| err("limit", "submission generation exhausted"))?;
        let screen = pty.snapshot().screen;
        let pending = ReportedWork::new(Instant::now(), live_screen_fingerprint(&screen));
        let typed = text.as_ref().map(|text| match text {
            SubmissionText::Prompt(text) | SubmissionText::Internal(text) => *text,
        });
        let turn = TurnRecord::submitted(&screen_text(&screen), typed);
        if crate::runtime::lifecycle::cancelled() {
            return Err(err("not_ready", "caller cancelled before input was sent"));
        }
        if agent
            .discovered_pgid
            .is_some_and(|pgid| pty.pids().1 != Some(pgid))
        {
            return Err(err("foreground_changed", "discovered foreground changed"));
        }
        let result = send()?;
        // Report intake needs this same lock, so a reply cannot overtake its accepted prompt.
        if let Some(SubmissionText::Prompt(text)) = text {
            crate::agents::integ::thread_push(self, agent, "typed", "prompt", text);
        }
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

    pub(super) fn sample_prompt_state(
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
        if sample.approval_guarded {
            return Err(err(
                "blocked",
                "agent cannot receive a prompt while an approval remains unresolved",
            ));
        }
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
            let text = Some(SubmissionText::Prompt(&a.text));
            let result = self.submit_agent_input(&a.agent, &sid, evidence, text, force, || {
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
    pub(super) fn await_submission(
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
                approval_guard,
                discovered_pgid,
                awaiting_reported_idle,
                reported_work,
                turn,
                ..
            } = self.agent_reports(name, Some(sid))?;
            if generation != submission.generation {
                return Err(err("turn_replaced", "another prompt was submitted"));
            }
            let snap = s.snapshot();
            if discovered_pgid.is_some_and(|pgid| s.pids().1 != Some(pgid)) {
                return Err(err("foreground_changed", "discovered foreground changed"));
            }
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
                && approval_guard.is_none()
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
                if outcome == "settled_after_activity" && agent.approval_guard.is_some() {
                    if now < end {
                        continue;
                    }
                    outcome = "stalled_working";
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
}
