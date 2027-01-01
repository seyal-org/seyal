//! `agent.prompt`: typing a prompt into an agent, waiting for it to be taken, and interrupting it.

use super::*;
use crate::agents::runs::edits::ReviewRecipient;

pub(crate) enum SubmissionText<'a> {
    Prompt(&'a str),
    Review(&'a str, &'a ReviewRecipient),
    Internal(&'a str),
    Task { text: &'a str, task_id: &'a str },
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
        send: impl FnOnce(&str) -> Result<T, crate::proto::ErrorBody>,
    ) -> Result<(crate::agent::Submission, T), crate::proto::ErrorBody> {
        // Before the agents lock: reading the manifest takes the locks in the other order.
        if !merge {
            self.draft_gate(name, session)?;
        }
        let managed_task_id = text.as_ref().and_then(|x| match x {
            SubmissionText::Task { task_id, .. } => Some(*task_id),
            _ => None,
        });
        let hook_profile_revision = managed_task_id.and_then(|_| {
            let kind = self.agents.locked().get(name).map(|a| a.kind.clone())?;
            self.x_inner(|i| {
                i.manifest
                    .active
                    .kind(&kind)
                    .and_then(|k| k.hooks.as_ref())
                    .filter(|h| h.correlation.is_some())
                    .map(crate::hooks::profile_revision)
            })
        });
        let pty = self.get(session)?;
        let recipient = match text.as_ref() {
            Some(SubmissionText::Review(_, recipient)) => Some(*recipient),
            _ => None,
        };
        if let Some(recipient) = recipient {
            recipient.check_live(self)?;
            recipient.check_change(self)?;
        }
        let mut agents = self.agents.locked();
        if let Some(recipient) = recipient {
            recipient.check_occupants(&agents)?;
        }
        let agent = agents
            .get_mut(name)
            .ok_or_else(|| err("not_found", "agent disappeared"))?;
        self.check_agent_session(name, &agent.session, Some(session))?;
        if recipient.is_some_and(|recipient| recipient.run != agent.run.id) {
            return Err(ReviewRecipient::changed());
        }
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
        let pending = ReportedWork::submitted(
            Instant::now(),
            live_screen_fingerprint(&screen),
            evidence.composer.map(|proof| proof.screen_epoch),
        );
        let typed = text.as_ref().map(|text| match text {
            SubmissionText::Prompt(text)
            | SubmissionText::Review(text, _)
            | SubmissionText::Internal(text) => *text,
            SubmissionText::Task { text, .. } => *text,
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
        let result = {
            let review = recipient
                .map(|recipient| {
                    let book = self.runs.locked();
                    recipient.check_evidence(&book)?;
                    Ok::<_, crate::proto::ErrorBody>(book)
                })
                .transpose()?;
            let result = send(&agent.kind)?;
            drop(review);
            result
        };
        self.discard_screen_reply(session, None);
        // Report intake needs this same lock, so a reply cannot overtake its accepted prompt.
        if let Some(
            SubmissionText::Prompt(text)
            | SubmissionText::Review(text, _)
            | SubmissionText::Task { text, .. },
        ) = text
        {
            crate::agents::integ::thread_push(self, agent, "typed", "prompt", text);
        }
        self.x_per(name, session, |per| per.report_done = false);
        let expired = self.recheck_failed_turns(agent, agent.submission_generation, true);
        agent.submission_generation = generation;
        if let (Some(SubmissionText::Task { task_id, .. }), Some(text)) = (text, typed) {
            self.arm_hook_join(
                agent,
                task_id,
                generation,
                text,
                hook_profile_revision.as_deref(),
            );
        }
        self.run_prompt(agent, typed);
        agent.submission_report = None;
        agent.submission_seq = 0;
        agent.awaiting_reported_idle = false;
        agent.reported_work = Some(pending);
        agent.turn_record = turn;
        agent.completion_emitted = false;
        if let Some(report) = agent.report.as_mut() {
            report.set_aside = true;
        }
        drop(agents);
        self.persist_expired_failures(expired);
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
        managed_task_id: Option<&str>,
        recipient: Option<&ReviewRecipient>,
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
        let kind = self
            .agents
            .locked()
            .get(&a.agent)
            .map(|agent| agent.kind.clone())
            .ok_or_else(|| err("not_found", "agent disappeared"))?;
        let delay = self.x_inner(|i| {
            let input = i.manifest.active.manifest.input_for(&kind);
            Duration::from_millis(u64::from(input.paste_submit_delay_ms.unwrap_or(0)))
        });
        let initial_generation = evidence.generation;
        let (submission, input_epoch) = loop {
            if s.snapshot().screen.scroll.offset != 0 {
                return Err(err(
                    "not_ready",
                    "return to the live screen before submitting",
                ));
            }
            let text = Some(match (managed_task_id, recipient) {
                (_, Some(recipient)) => SubmissionText::Review(&a.text, recipient),
                (Some(task_id), None) => SubmissionText::Task {
                    text: &a.text,
                    task_id,
                },
                (None, None) => SubmissionText::Prompt(&a.text),
            });
            let result = self.submit_agent_input(&a.agent, &sid, evidence, text, force, |kind| {
                self.x_inner(|inner| {
                    let holder = inner.per.get(&a.agent).filter(|per| per.session == sid)
                        .and_then(|per| per.holder.as_deref());
                    if let Some(current) = holder && a.holder.as_deref() != Some(current) {
                        return Err(err("taken_over", format!(
                            "{} is controlled by {current}; automation is refused until it is released", a.agent
                        )));
                    }
                    self.while_granted(grant, || {
                        s.try_submit_prompt_with_epoch(
                            a.text.clone(),
                            evidence.screen_check(&inner.manifest, kind),
                            !force,
                            delay,
                        )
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
        if let Some(task_id) = managed_task_id {
            self.x_per(&a.agent, &sid, |per| {
                per.team().screen_reply_submit = Some((task_id.to_owned(), input_epoch));
            });
        }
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
            let view = match self.agent_state(name, Some(sid)) {
                Ok(view) => view,
                Err(error)
                    if matches!(error.code.as_str(), "screen_changed" | "report_changed")
                        && Instant::now() < end
                        && !crate::runtime::lifecycle::cancelled() =>
                {
                    s.wait_change(s.generation(), STATE_SAMPLE_RETRY);
                    continue;
                }
                Err(error) => return Err(error),
            };
            let (st, src) = view.lifecycle;
            let now = Instant::now();
            let reports_pending = reports_pending || view.reports_pending;
            let current;
            let screen_current;
            let mut reply = None;
            {
                let agents = self.agents.locked();
                let agent = agents
                    .get(name)
                    .ok_or_else(|| err("not_found", "agent disappeared"))?;
                if !agent.matches_submission(submission)
                    || view.evidence.generation != submission.generation
                {
                    return Err(err("turn_replaced", "another prompt was submitted"));
                }
                current = view.evidence.check_agent(agent).is_ok();
                screen_current = current
                    && (!matches!(
                        st,
                        State::Idle | State::Done | State::Failed | State::Blocked
                    ) || view
                        .evidence
                        .matches_screen(self, &s, &agent.kind, view.exited));
                if current {
                    started |=
                        view.exited || agent.turn_record.activity() || view.submission_settled;
                    reply = agent
                        .submission_report
                        .as_ref()
                        .and_then(|r| r.reply.clone());
                }
            }
            let outcome = if view.exited {
                Some("exited")
            } else if crate::runtime::lifecycle::cancelled() {
                Some("cancelled")
            } else if current
                && st == State::Blocked
                && (!reports_pending || src == Source::Observed)
            {
                Some("blocked")
            } else if !reports_pending
                && started
                && current
                && view.submission_settled
                && !view.approval_guarded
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
                // A changed screen invalidates both terminal and blocked decisions. No second
                // lifecycle calculation is made here. Resample through the same reducer.
                if matches!(outcome, "settled_after_activity" | "blocked") && !screen_current {
                    if now < end {
                        continue;
                    }
                    outcome = "stalled_working";
                }
                let mut done = json!({"sent": true, "submission": submission, "started": started, "state": st, "source": src,
                    "timed_out": outcome == "stalled_working", "outcome": outcome, "text": view.text,
                    "note": "outcome describes observed activity only; it does not say the task succeeded"});
                // What the agent itself said ended this turn, when the report that ended it
                // carried it (a claim: it is labelled as reported).
                if outcome == "settled_after_activity"
                    && src == Source::Reported
                    && let Some(reply) = reply
                {
                    done["reply"] = json!({"text": reply, "source": "reported"});
                }
                return Ok(done);
            }
            let deadline = if started { end } else { start_by };
            s.wait_change(
                view.evidence.screen_generation,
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
