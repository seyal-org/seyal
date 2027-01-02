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
        let mut boundary = false;
        for (status, attempt) in record.steps.iter_mut().zip(&record.attempts) {
            if *status == StepStatus::Running {
                *status = StepStatus::Unknown;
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
    /// The checks before any dispatch: the run is live, its workflow is the one it started with and
    /// no earlier step is unresolved. Returns the next step to start, if any.
    fn next_step(&self, workflow: &Workflow, project: &str) -> Result<Option<usize>, Error> {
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
        Ok(self
            .record
            .steps
            .iter()
            .position(|s| *s == StepStatus::NotStarted))
    }
    fn dispatch(
        &mut self,
        workflow: &Workflow,
        index: usize,
        shell: Shell,
    ) -> Result<Dispatch, Error> {
        let prepared = prepare_with_id(
            workflow,
            index,
            self.answers
                .as_ref()
                .ok_or(Error::State("values must be supplied"))?,
            shell,
            &self.record.run_id,
        )?;
        Ok(Dispatch {
            index,
            attempt_id: random_id()?,
            prepared,
        })
    }
    /// Validate identity, answers and rendered command before a state transition or dispatch.
    /// Stage 2 must spawn an isolated child with these bindings and authenticate its result.
    pub(crate) fn next_prepared(
        &mut self,
        workflow: &Workflow,
        project: &str,
        shell: Shell,
    ) -> Result<Option<Dispatch>, Error> {
        let Some(index) = self.next_step(workflow, project)? else {
            return Ok(None);
        };
        let dispatch = self.dispatch(workflow, index, shell)?;
        self.record.steps[index] = StepStatus::Running;
        self.record.attempts[index] = Some(dispatch.attempt_id.clone());
        Ok(Some(dispatch))
    }
    /// The same checks for every step that has not started, for one program that runs them in
    /// order. Only the first is marked Running; each later one is marked by [`Run::begin`] when
    /// the program reports that it reached it.
    pub(crate) fn remaining_prepared(
        &mut self,
        workflow: &Workflow,
        project: &str,
        shell: Shell,
    ) -> Result<Vec<Dispatch>, Error> {
        let Some(first) = self.next_step(workflow, project)? else {
            return Ok(Vec::new());
        };
        let plan = (first..self.record.steps.len())
            .map(|index| self.dispatch(workflow, index, shell))
            .collect::<Result<Vec<_>, _>>()?;
        self.begin(first, &plan[0].attempt_id)?;
        Ok(plan)
    }
    /// A planned step starts: the one before it has passed and it has not started yet.
    pub(crate) fn begin(&mut self, index: usize, attempt: &str) -> Result<(), Error> {
        let previous_passed = index == 0 || self.record.steps[index - 1] == StepStatus::Passed;
        if self.record.stopped
            || !previous_passed
            || self.record.steps.get(index) != Some(&StepStatus::NotStarted)
        {
            return Err(Error::State("step cannot start now"));
        }
        self.record.steps[index] = StepStatus::Running;
        self.record.attempts[index] = Some(attempt.to_owned());
        Ok(())
    }
    /// The run was stopped just after the script was told to go on: the step began, and its
    /// result is not known.
    pub(crate) fn started_before_stop(&mut self, index: usize, attempt: &str) {
        let previous_passed = index == 0 || self.record.steps[index - 1] == StepStatus::Passed;
        if self.record.stopped
            && previous_passed
            && self.record.steps.get(index) == Some(&StepStatus::NotStarted)
        {
            self.record.steps[index] = StepStatus::Unknown;
            self.record.attempts[index] = Some(attempt.to_owned());
        }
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
        Ok(index)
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
