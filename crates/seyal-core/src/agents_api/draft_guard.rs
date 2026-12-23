//! Input to an agent session: the guard against a person's unsent draft or a showing dialog
//! (#374) and the one place a submission is recorded and queued.

use super::*;

impl Runtime {
    /// For input to a session by a token, a grant or a pane's own token: when the session hosts
    /// an agent whose input line holds a person's unsent draft, refuses with `person_draft` and
    /// sends nothing. A draft beside a dialog is refused too; only input that answers a dialog
    /// with no draft beside it goes through.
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
}
