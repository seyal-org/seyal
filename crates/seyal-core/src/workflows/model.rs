use std::collections::BTreeSet;
use toml_edit::{Document, Item};

pub(crate) const MAX_BYTES: usize = 128 * 1024;
pub(crate) const MAX_STEPS: usize = 64;
pub(crate) const MAX_PROMPTS: usize = 32;
pub(crate) const MAX_COMMAND: usize = 4096;

#[derive(Debug)]
pub(crate) enum Error {
    Invalid { line: usize, reason: &'static str },
    Limit(&'static str),
    Missing(&'static str),
    Io(std::io::Error),
    State(&'static str),
    SourceReader { line: usize, word: &'static str },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid { line, reason } => write!(
                f,
                "line {line}: {reason}; edit this line and check the workflow again"
            ),
            Self::Limit(reason) | Self::Missing(reason) | Self::State(reason) => {
                write!(f, "{reason}; check the workflow and try again")
            }
            Self::Io(error) => write!(
                f,
                "workflow I/O: {error}; check the file and its permissions, then try again"
            ),
            Self::SourceReader { line, word } => write!(
                f,
                "line {line}: {word} may read shell source from an argument; move the declared value to a host action"
            ),
        }
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Mac,
    Project,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PromptKind {
    Text,
    List,
    YesNo,
    File,
    Folder,
    Server,
    Cluster,
    Pod,
    Secret,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Prompt {
    pub name: String,
    pub kind: PromptKind,
    pub choices: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub command: String,
    pub line: usize,
}
#[derive(Clone, Debug)]
pub(crate) struct Workflow {
    name: String,
    steps: Vec<Step>,
    prompts: Vec<Prompt>,
    pinned: bool,
    key: Option<String>,
    place: Place,
    warnings: Vec<Warning>,
    // Original source is the only write representation: unknown fields and comments survive.
    source: String,
}
#[derive(Clone, Debug)]
pub(crate) struct Warning {
    pub line: usize,
    pub message: String,
}
impl Workflow {
    pub(crate) fn source(&self) -> &str {
        &self.source
    }
    pub(crate) fn steps(&self) -> &[Step] {
        &self.steps
    }
    pub(crate) fn prompts(&self) -> &[Prompt] {
        &self.prompts
    }
    pub(crate) fn place(&self) -> Place {
        self.place
    }
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
    pub(crate) fn pinned(&self) -> bool {
        self.pinned
    }
    pub(crate) fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }
    pub(crate) fn warnings(&self) -> &[Warning] {
        &self.warnings
    }
    pub(super) fn loaded_at(mut self, place: Place) -> Self {
        self.place = place;
        self
    }
}

fn line(source: &str, offset: usize) -> usize {
    1 + source.as_bytes()[..offset.min(source.len())]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
}
fn invalid(source: &str, offset: usize, reason: &'static str) -> Error {
    Error::Invalid {
        line: line(source, offset),
        reason,
    }
}
fn field<'a>(
    item: Option<&'a Item>,
    source: &str,
    offset: usize,
    reason: &'static str,
) -> Result<&'a str, Error> {
    item.and_then(Item::as_str)
        .ok_or_else(|| invalid(source, offset, reason))
}
fn text(value: &str, max: usize, source: &str, offset: usize) -> Result<String, Error> {
    if value.is_empty() || value.len() > max || value.chars().any(|c| c.is_control()) {
        return Err(invalid(
            source,
            offset,
            "empty, oversized or control-character text",
        ));
    }
    Ok(value.to_owned())
}
fn command_text(value: &str, source: &str, offset: usize) -> Result<String, Error> {
    if value.is_empty()
        || value.len() > MAX_COMMAND
        || value.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(invalid(
            source,
            offset,
            "command is empty, too long or contains controls",
        ));
    }
    Ok(value.to_owned())
}
pub(crate) fn parse(source: &str) -> Result<Workflow, Error> {
    if source.len() > MAX_BYTES {
        return Err(Error::Limit("workflow exceeds 128 KiB"));
    }
    let doc = Document::parse(source).map_err(|error: toml_edit::TomlError| {
        let offset = error.span().map_or(0, |range| range.start);
        invalid(source, offset, "invalid TOML")
    })?;
    let name = text(
        field(doc.get("name"), source, 0, "name must be text")?,
        128,
        source,
        0,
    )?;
    let place = match field(doc.get("place"), source, 0, "place must be text")? {
        "mac" => Place::Mac,
        "project" => Place::Project,
        _ => {
            return Err(invalid(
                source,
                doc.get("place")
                    .and_then(Item::span)
                    .map_or(0, |span| span.start),
                "place must be mac or project",
            ));
        }
    };
    let pinned = doc
        .get("pinned")
        .map(Item::as_bool)
        .unwrap_or(Some(false))
        .ok_or_else(|| {
            invalid(
                source,
                doc.get("pinned")
                    .and_then(Item::span)
                    .map_or(0, |span| span.start),
                "pinned must be boolean",
            )
        })?;
    let key = doc
        .get("key")
        .map(|item| {
            field(
                Some(item),
                source,
                item.span().map_or(0, |span| span.start),
                "key must be text",
            )
            .and_then(|value| text(value, 64, source, item.span().map_or(0, |span| span.start)))
        })
        .transpose()?;
    let step_tables = doc
        .get("steps")
        .and_then(Item::as_array_of_tables)
        .ok_or_else(|| invalid(source, 0, "steps must be an array of tables"))?;
    if step_tables.is_empty() || step_tables.len() > MAX_STEPS {
        return Err(Error::Limit("workflow needs 1..64 steps"));
    }
    let mut steps = Vec::with_capacity(step_tables.len());
    for table in step_tables.iter() {
        let offset = table.span().map_or(0, |span| span.start);
        steps.push(Step {
            command: command_text(
                field(
                    table.get("command"),
                    source,
                    offset,
                    "step command must be text",
                )?,
                source,
                offset,
            )?,
            line: line(source, offset),
        });
    }
    let mut prompts = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(item) = doc.get("prompts") {
        let tables = item.as_array_of_tables().ok_or_else(|| {
            invalid(
                source,
                item.span().map_or(0, |span| span.start),
                "prompts must be an array of tables",
            )
        })?;
        if tables.len() > MAX_PROMPTS {
            return Err(Error::Limit("at most 32 prompts"));
        }
        for table in tables.iter() {
            let offset = table.span().map_or(0, |span| span.start);
            let name = text(
                field(
                    table.get("name"),
                    source,
                    offset,
                    "prompt name must be text",
                )?,
                64,
                source,
                offset,
            )?;
            if !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                || !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                || !seen.insert(name.clone())
            {
                return Err(invalid(
                    source,
                    offset,
                    "prompt names must be unique identifiers",
                ));
            }
            let kind = match field(
                table.get("kind"),
                source,
                offset,
                "prompt kind must be text",
            )? {
                "text" => PromptKind::Text,
                "list" => PromptKind::List,
                "yes_no" => PromptKind::YesNo,
                "file" => PromptKind::File,
                "folder" => PromptKind::Folder,
                "server" => PromptKind::Server,
                "cluster" => PromptKind::Cluster,
                "pod" => PromptKind::Pod,
                "secret" => PromptKind::Secret,
                _ => return Err(invalid(source, offset, "unknown prompt kind")),
            };
            let mut choices = Vec::new();
            if let Some(item) = table.get("choices") {
                let array = item
                    .as_array()
                    .ok_or_else(|| invalid(source, offset, "choices must be a list"))?;
                if array.len() > 32 {
                    return Err(Error::Limit("at most 32 choices"));
                }
                for choice in array {
                    choices.push(text(
                        choice
                            .as_str()
                            .ok_or_else(|| invalid(source, offset, "choice must be text"))?,
                        256,
                        source,
                        offset,
                    )?);
                }
            }
            if (kind == PromptKind::List) != !choices.is_empty() {
                return Err(invalid(
                    source,
                    offset,
                    "only list prompts have choices; list needs choices",
                ));
            }
            prompts.push(Prompt {
                name,
                kind,
                choices,
            });
        }
    }
    let mut warnings = Vec::new();
    for (index, row) in source.lines().enumerate() {
        let mut rest = row;
        while let Some(start) = rest.find("{{") {
            let tail = &rest[start + 2..];
            let Some(end) = tail.find("}}") else {
                rest = &rest[start + 2..];
                continue;
            };
            let candidate = &tail[..end];
            if !candidate.is_empty()
                && candidate.len() <= 64
                && candidate.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && candidate
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                && !seen.contains(candidate)
            {
                warnings.push(Warning { line: index + 1, message: format!("{{{{{candidate}}}}} is not a declared value; it stays literal. Declare it or remove the braces") });
            }
            rest = &rest[start + 2..];
        }
    }
    let workflow = Workflow {
        name,
        steps,
        prompts,
        pinned,
        key,
        place,
        warnings,
        source: source.to_owned(),
    };
    // Refuse unsafe templates at load, before a caller can collect or insert any answers.
    let empty_answers = workflow
        .prompts()
        .iter()
        .map(|prompt| {
            let answer = if prompt.kind == PromptKind::Secret {
                super::fill::Answer::Secret(super::fill::Secret::new(String::new())?)
            } else {
                super::fill::Answer::Plain(String::new())
            };
            Ok((prompt.name.clone(), answer))
        })
        .collect::<Result<std::collections::BTreeMap<_, _>, Error>>()?;
    let named_prompts: std::collections::BTreeMap<_, _> = workflow
        .prompts()
        .iter()
        .map(|prompt| (prompt.name.as_str(), prompt))
        .collect();
    for step in workflow.steps() {
        for shell in [
            super::fill::Shell::Bash,
            super::fill::Shell::Zsh,
            super::fill::Shell::Fish,
        ] {
            match super::lexer::render(
                &step.command,
                &named_prompts,
                &empty_answers,
                shell,
                "CHECK",
            ) {
                Ok(_) | Err(Error::Limit(_)) => (),
                Err(Error::Invalid { reason, .. }) | Err(Error::State(reason)) => {
                    return Err(Error::Invalid {
                        line: step.line,
                        reason,
                    });
                }
                Err(Error::SourceReader { word, .. }) => {
                    return Err(Error::SourceReader {
                        line: step.line,
                        word,
                    });
                }
                Err(error) => return Err(error),
            }
        }
    }
    Ok(workflow)
}
