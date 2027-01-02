use super::model::{Error, PromptKind, Workflow};
use std::{collections::BTreeMap, io::Read};

/// No Debug, Display or serialization: the executor receives these only in its private child
/// environment. Never submit prepared commands with secrets to an existing pane's PTY.
pub(crate) struct Secret(String);
impl Secret {
    pub(crate) fn new(value: String) -> Result<Self, Error> {
        validate(&value)?;
        Ok(Self(value))
    }
    pub(crate) fn expose_for_environment(&self) -> &str {
        &self.0
    }
}
pub(crate) enum Answer {
    Plain(String),
    Secret(Secret),
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum Shell {
    Zsh,
    Bash,
    Fish,
}
pub(crate) struct Prepared {
    pub command: String,
    pub environment: Vec<(String, Secret)>,
    /// Non-secret checks to show before dispatching the prepared command.
    pub notes: Vec<String>,
}
pub(super) fn random_id() -> Result<String, Error> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02X}")).collect())
}
fn validate(value: &str) -> Result<(), Error> {
    if value.chars().any(|c| c.is_control() && c != '\n') {
        return Err(Error::State(
            "value contains NUL or a control character; enter plain text without controls",
        ));
    }
    if value.len() > 4096 {
        return Err(Error::Limit("value exceeds 4096 bytes; shorten the value"));
    }
    Ok(())
}
pub(super) fn check_answers(
    workflow: &Workflow,
    answers: &BTreeMap<String, Answer>,
) -> Result<(), Error> {
    if answers.len() != workflow.prompts().len()
        || answers
            .keys()
            .any(|key| !workflow.prompts().iter().any(|p| p.name == *key))
    {
        return Err(Error::State("provide each named value exactly once"));
    }
    for prompt in workflow.prompts() {
        let answer = answers
            .get(&prompt.name)
            .ok_or(Error::State("missing value"))?;
        match (prompt.kind, answer) {
            (PromptKind::Secret, Answer::Secret(_)) => (),
            (PromptKind::Secret, _) | (_, Answer::Secret(_)) => {
                return Err(Error::State("value kind does not match prompt"));
            }
            (kind, Answer::Plain(value)) => {
                validate(value)?;
                if kind == PromptKind::YesNo && value != "yes" && value != "no" {
                    return Err(Error::State("yes/no answer must be yes or no"));
                }
                if kind == PromptKind::List && !prompt.choices.contains(value) {
                    return Err(Error::State("answer is not in the list"));
                }
            }
        }
    }
    Ok(())
}
pub(crate) fn prepare(
    workflow: &Workflow,
    step: usize,
    answers: &BTreeMap<String, Answer>,
    shell: Shell,
) -> Result<Prepared, Error> {
    prepare_with_id(workflow, step, answers, shell, &random_id()?)
}
pub(super) fn prepare_with_id(
    workflow: &Workflow,
    step: usize,
    answers: &BTreeMap<String, Answer>,
    shell: Shell,
    run_id: &str,
) -> Result<Prepared, Error> {
    check_answers(workflow, answers)?;
    let source = workflow
        .steps()
        .get(step)
        .ok_or(Error::State("no such workflow step"))?;
    let prompts: BTreeMap<_, _> = workflow
        .prompts()
        .iter()
        .map(|p| (p.name.as_str(), p))
        .collect();
    super::lexer::render(&source.command, &prompts, answers, shell, run_id).map_err(|error| {
        match error {
            Error::State(reason) => Error::Invalid {
                line: source.line,
                reason,
            },
            Error::SourceReader { word, .. } => Error::SourceReader {
                line: source.line,
                word,
            },
            other => other,
        }
    })
}
