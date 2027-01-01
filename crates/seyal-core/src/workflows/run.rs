use super::{
    fill::{Answer, Prepared, Shell, prepare},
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
    pub stopped: bool,
}
pub(crate) struct Run {
    record: RunRecord,
    // Answers survive retry in this process, but are deliberately absent from RunRecord.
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
                stopped: false,
            },
            answers: None,
        })
    }
    /// A running step at a restart has an uncertain outcome. It is never replayed automatically.
    pub(crate) fn restore(mut record: RunRecord) -> Result<Self, Error> {
        if record.steps.is_empty()
            || record.steps.len() > super::model::MAX_STEPS
            || record.workflow_identity.len() != 64
            || !record
                .workflow_identity
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err(Error::State("invalid run record"));
        }
        let mut boundary = false;
        for status in &mut record.steps {
            if *status == StepStatus::Running {
                *status = StepStatus::Unknown;
            }
            if boundary && *status != StepStatus::NotStarted {
                return Err(Error::State(
                    "run record starts steps after an incomplete step",
                ));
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
    /// After restore answers must be supplied again; secret answers were never persisted.
    pub(crate) fn set_answers(&mut self, answers: BTreeMap<String, Answer>) -> Result<(), Error> {
        if self.answers.is_some() {
            return Err(Error::State("run values are already set"));
        }
        self.answers = Some(answers);
        Ok(())
    }
    pub(crate) fn prepare_step(
        &self,
        workflow: &Workflow,
        project: &str,
        index: usize,
        shell: Shell,
    ) -> Result<Prepared, Error> {
        if self.record.workflow_identity != super::trust::Trust::identity(workflow, project)
            || self.record.steps.len() != workflow.steps.len()
        {
            return Err(Error::State("workflow changed since run started"));
        }
        if self.record.steps.get(index) != Some(&StepStatus::Running) {
            return Err(Error::State("step was not started"));
        }
        prepare(
            workflow,
            index,
            self.answers
                .as_ref()
                .ok_or(Error::State("values must be supplied"))?,
            shell,
        )
    }
    pub(crate) fn record(&self) -> &RunRecord {
        &self.record
    }
    /// Only the caller that has independently verified completion may resolve an uncertain step.
    pub(crate) fn resolve_unknown(&mut self, succeeded: bool) -> Result<(), Error> {
        let index = self
            .record
            .steps
            .iter()
            .position(|s| *s == StepStatus::Unknown)
            .ok_or(Error::State("no uncertain step"))?;
        self.record.steps[index] = if succeeded {
            StepStatus::Passed
        } else {
            StepStatus::Failed
        };
        Ok(())
    }
    pub(crate) fn next(&mut self) -> Result<Option<usize>, Error> {
        if self.record.stopped {
            return Err(Error::State("run is stopped"));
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
        self.record.steps[index] = StepStatus::Running;
        Ok(Some(index))
    }
    /// `None` means a joined shell command with no trustworthy per-step result.
    pub(crate) fn finish(&mut self, index: usize, result: Option<bool>) -> Result<(), Error> {
        if self.record.steps.get(index) != Some(&StepStatus::Running) {
            return Err(Error::State("step was not running"));
        }
        self.record.steps[index] = match result {
            Some(true) => StepStatus::Passed,
            Some(false) => StepStatus::Failed,
            None => StepStatus::Unknown,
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
