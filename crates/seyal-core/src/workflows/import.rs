use super::model::{Error, Workflow, parse};
use serde::Deserialize;

pub(crate) struct ImportResult {
    pub workflows: Vec<Workflow>,
    pub errors: Vec<(usize, Error)>,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ImportFormat {
    Toml,
    Yaml,
    Json,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HistoryShell {
    Zsh,
    Bash,
    Fish,
}

/// A batch parse: one malformed sample does not cancel another. No file is executed.
pub(crate) fn import_files<'a>(
    sources: impl IntoIterator<Item = (ImportFormat, &'a str)>,
) -> ImportResult {
    let mut result = ImportResult {
        workflows: Vec::new(),
        errors: Vec::new(),
    };
    for (index, (format, source)) in sources.into_iter().take(256).enumerate() {
        let parsed = if source.len() > super::model::MAX_BYTES {
            Err(Error::Limit("workflow exceeds 128 KiB"))
        } else {
            match format {
                ImportFormat::Toml => parse(source),
                ImportFormat::Yaml => super::yaml::read(source),
                ImportFormat::Json => import_command_list(source),
            }
        };
        match parsed {
            Ok(workflow) => result.workflows.push(workflow),
            Err(error) => result.errors.push((index, error)),
        }
    }
    result
}
/// Accept a small interchange shape (`name` plus `commands` or `steps` strings) without
/// executing it. Unknown or ambiguous object fields are rejected rather than discarded.
fn import_command_list(source: &str) -> Result<Workflow, Error> {
    if source.len() > super::model::MAX_BYTES {
        return Err(Error::Limit("workflow exceeds 128 KiB"));
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct List {
        name: String,
        commands: Option<Vec<String>>,
        steps: Option<Vec<String>>,
    }
    let list: List = serde_json::from_str(source).map_err(|error| Error::Invalid {
        line: error.line().max(1),
        reason: "unsupported JSON workflow file format",
    })?;
    if list.commands.is_some() && list.steps.is_some() {
        return Err(Error::State("choose commands or steps, not both"));
    }
    let commands = list
        .commands
        .as_ref()
        .or(list.steps.as_ref())
        .ok_or(Error::State("commands must be a list"))?;
    if commands.is_empty() || commands.len() > super::model::MAX_STEPS {
        return Err(Error::Limit("workflow needs 1..64 steps"));
    }
    let mut text = format!(
        "name = {}\nplace = \"mac\"\n",
        toml_edit::Value::from(list.name.as_str())
    );
    for command in commands {
        text.push_str(&format!(
            "[[steps]]\ncommand = {}\n",
            toml_edit::Value::from(command.as_str())
        ));
    }
    parse(&text)
}
/// Caller-selected history entries only. Metadata formats are stripped without interpreting or
/// running the commands. Multiline or control-bearing entries need explicit editing before save.
pub(crate) fn import_history<'a>(
    shell: HistoryShell,
    selected: impl IntoIterator<Item = &'a str>,
) -> ImportResult {
    let mut result = ImportResult {
        workflows: Vec::new(),
        errors: Vec::new(),
    };
    for (index, entry) in selected.into_iter().take(256).enumerate() {
        if entry.len() > super::model::MAX_COMMAND + 64 {
            result
                .errors
                .push((index, Error::Limit("history entry exceeds size limit")));
            continue;
        }
        let command = match shell {
            HistoryShell::Zsh => entry
                .strip_prefix(": ")
                .and_then(|s| s.split_once(';'))
                .and_then(|(header, command)| {
                    let (timestamp, duration) = header.split_once(':')?;
                    (!timestamp.is_empty()
                        && timestamp.bytes().all(|b| b.is_ascii_digit())
                        && !duration.is_empty()
                        && duration.bytes().all(|b| b.is_ascii_digit()))
                    .then_some(command)
                })
                .unwrap_or(entry),
            HistoryShell::Bash => entry,
            HistoryShell::Fish => entry.trim_start().strip_prefix("- cmd: ").unwrap_or(entry),
        }
        .trim();
        if command.is_empty()
            || command.len() > super::model::MAX_COMMAND
            || command.chars().any(char::is_control)
        {
            result.errors.push((
                index,
                Error::State("history entry is empty, multiline or oversized"),
            ));
            continue;
        }
        let quoted = toml_edit::Value::from(command).to_string();
        let source = format!(
            "name = \"Imported step {}\"\nplace = \"mac\"\n[[steps]]\ncommand = {quoted}\n",
            index + 1
        );
        match parse(&source) {
            Ok(workflow) => result.workflows.push(workflow),
            Err(error) => result.errors.push((index, error)),
        }
    }
    result
}
