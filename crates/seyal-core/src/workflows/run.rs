use super::{
    fill::{Answer, Prepared, Shell, prepare_with_id, random_id},
    model::{Error, Workflow},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum StepStatus {
    NotStarted,
    Running,
    Passed,
    Failed,
    Unknown,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct RunRecord {
    pub workflow_identity: String,
    pub steps: Vec<StepStatus>,
    pub attempts: Vec<Option<String>>,
    pub run_id: String,
    pub stopped: bool,
    /// Where the steps run: `child` (private process), `pane` (the person's shell, step by
    /// step) or `joined` (one line; the shell stops itself at the first failure).
    #[serde(default = "child_mode")]
    pub mode: String,
    /// Milliseconds each finished step took. Never any output.
    #[serde(default)]
    pub durations_ms: Vec<Option<u64>>,
    /// A step that ran in a private child although the run is in a pane (it uses a secret).
    #[serde(default)]
    pub outside: Vec<bool>,
    /// The run waits for the pane's prompt to be free. Not kept across a restart.
    #[serde(default)]
    pub waiting: bool,
    /// Why the run ended early, in plain words, when it was not a failed step.
    #[serde(default)]
    pub ended: Option<String>,
}
fn child_mode() -> String {
    "child".into()
}
pub(crate) struct Dispatch {
    pub index: usize,
    pub attempt_id: String,
    pub prepared: Prepared,
}
pub(crate) struct Run {
    record: RunRecord,
    // Answers are in-memory only; a restored run needs them again.
    answers: Option<BTreeMap<String, Answer>>,
}
impl Run {
    pub(crate) fn new(identity: String, count: usize) -> Result<Self, Error> {
        if count == 0 || count > super::model::MAX_STEPS {
            return Err(Error::Limit("run needs 1..64 steps"));
        }
        Ok(Self {
            record: RunRecord {
                workflow_identity: identity,
                steps: vec![StepStatus::NotStarted; count],
                attempts: vec![None; count],
                run_id: random_id()?,
                stopped: false,
                mode: child_mode(),
                durations_ms: vec![None; count],
                outside: vec![false; count],
                waiting: false,
                ended: None,
            },
            answers: None,
        })
    }
    pub(crate) fn restore(mut record: RunRecord) -> Result<Self, Error> {
        if record.steps.is_empty()
            || record.steps.len() > super::model::MAX_STEPS
            || record.steps.len() != record.attempts.len()
            || record.workflow_identity.len() != 64
            || !record
                .workflow_identity
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
            || record.run_id.len() != 32
            || !record.run_id.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(Error::State("invalid run record"));
        }
        record.waiting = false;
        let mut boundary = false;
        for (status, attempt) in record.steps.iter_mut().zip(&record.attempts) {
            if *status == StepStatus::Running {
                *status = StepStatus::Unknown;
                record.ended = Some("Seyal restarted during this step".into());
            }
            if boundary && *status != StepStatus::NotStarted {
                return Err(Error::State(
                    "run record starts steps after an incomplete step",
                ));
            }
            if (*status == StepStatus::NotStarted) != attempt.is_none()
                || attempt
                    .as_ref()
                    .is_some_and(|id| id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(Error::State("invalid run attempt"));
            }
            if *status != StepStatus::Passed {
                boundary = true;
            }
        }
        Ok(Self {
            record,
            answers: None,
        })
    }
    pub(crate) fn set_answers(&mut self, answers: BTreeMap<String, Answer>) -> Result<(), Error> {
        if self.answers.is_some() {
            return Err(Error::State("run values are already set"));
        }
        self.answers = Some(answers);
        Ok(())
    }
    pub(super) fn clear_answers(&mut self) {
        self.answers = None;
    }
    pub(super) fn answers(&self) -> Option<&BTreeMap<String, Answer>> {
        self.answers.as_ref()
    }
    pub(super) fn restore_failed_step(&mut self, record: RunRecord) {
        self.record = record;
    }
    pub(crate) fn record(&self) -> &RunRecord {
        &self.record
    }
    /// Validate identity, answers and rendered command before a state transition or dispatch.
    /// Stage 2 must spawn an isolated child with these bindings and authenticate its result.
    pub(crate) fn next_prepared(
        &mut self,
        workflow: &Workflow,
        project: &str,
        shell: Shell,
    ) -> Result<Option<Dispatch>, Error> {
        if self.record.stopped {
            return Err(Error::State("run is stopped"));
        }
        if self.record.workflow_identity != super::trust::Trust::identity(workflow, project)
            || self.record.steps.len() != workflow.steps().len()
        {
            return Err(Error::State("workflow changed since run started"));
        }
        if self.record.steps.iter().any(|s| {
            matches!(
                s,
                StepStatus::Running | StepStatus::Failed | StepStatus::Unknown
            )
        }) {
            return Err(Error::State("previous step has not ended well"));
        }
        let Some(index) = self
            .record
            .steps
            .iter()
            .position(|s| *s == StepStatus::NotStarted)
        else {
            return Ok(None);
        };
        let prepared = prepare_with_id(
            workflow,
            index,
            self.answers
                .as_ref()
                .ok_or(Error::State("values must be supplied"))?,
            shell,
            &self.record.run_id,
        )?;
        let attempt_id = random_id()?;
        self.record.steps[index] = StepStatus::Running;
        self.record.attempts[index] = Some(attempt_id.clone());
        Ok(Some(Dispatch {
            index,
            attempt_id,
            prepared,
        }))
    }
    pub(crate) fn finish(
        &mut self,
        index: usize,
        attempt: &str,
        result: Option<bool>,
    ) -> Result<(), Error> {
        if self.record.steps.get(index) != Some(&StepStatus::Running)
            || self.record.attempts.get(index).and_then(Option::as_deref) != Some(attempt)
        {
            return Err(Error::State("stale or unknown run attempt"));
        }
        self.record.steps[index] = match result {
            Some(true) => StepStatus::Passed,
            Some(false) => StepStatus::Failed,
            None => StepStatus::Unknown,
        };
        Ok(())
    }
    #[cfg(test)]
    /// The caller must independently verify this specific attempt's outcome.
    pub(crate) fn resolve_unknown(&mut self, attempt: &str, succeeded: bool) -> Result<(), Error> {
        let index = self
            .record
            .steps
            .iter()
            .enumerate()
            .find(|(i, status)| {
                **status == StepStatus::Unknown
                    && self.record.attempts[*i].as_deref() == Some(attempt)
            })
            .map(|(index, _)| index)
            .ok_or(Error::State("stale or unknown run attempt"))?;
        self.record.steps[index] = if succeeded {
            StepStatus::Passed
        } else {
            StepStatus::Failed
        };
        Ok(())
    }
    pub(crate) fn retry_failed(&mut self) -> Result<usize, Error> {
        let index = self
            .record
            .steps
            .iter()
            .position(|s| *s == StepStatus::Failed)
            .ok_or(Error::State("no failed step to retry"))?;
        self.record.steps[index] = StepStatus::NotStarted;
        self.record.attempts[index] = None;
        self.record.stopped = false;
        self.record.ended = None;
        Ok(index)
    }
    pub(super) fn set_mode(&mut self, mode: &str) {
        self.record.mode = mode.into();
    }
    pub(super) fn set_waiting(&mut self, waiting: bool) {
        self.record.waiting = waiting;
    }
    pub(super) fn set_ended(&mut self, why: &str) {
        self.record.ended = Some(why.into());
    }
    pub(super) fn set_duration(&mut self, index: usize, ms: u64) {
        let count = self.record.steps.len();
        self.record.durations_ms.resize(count, None);
        self.record.durations_ms[index] = Some(ms);
    }
    pub(super) fn set_outside(&mut self, index: usize) {
        let count = self.record.steps.len();
        self.record.outside.resize(count, false);
        self.record.outside[index] = true;
    }
    /// One joined line was sent: the shell decides where it stops, so no step is known.
    pub(super) fn sent_joined(&mut self) -> Result<(), Error> {
        for index in 0..self.record.steps.len() {
            if self.record.steps[index] != StepStatus::NotStarted {
                return Err(Error::State("run already started"));
            }
            self.record.steps[index] = StepStatus::Unknown;
            self.record.attempts[index] = Some(random_id()?);
        }
        Ok(())
    }
    pub(crate) fn stop(&mut self) {
        self.record.stopped = true;
        for status in &mut self.record.steps {
            if *status == StepStatus::Running {
                *status = StepStatus::Unknown;
            }
        }
    }
}
