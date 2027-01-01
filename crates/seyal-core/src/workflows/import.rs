use super::model::{Error, Workflow, parse};

pub(crate) struct ImportResult {
    pub workflows: Vec<Workflow>,
    pub errors: Vec<(usize, Error)>,
}
#[derive(Clone, Copy)]
pub(crate) enum HistoryShell {
    Zsh,
    Bash,
    Fish,
}

/// A batch parse: one malformed sample does not cancel another. No file is executed.
pub(crate) fn import_files<'a>(sources: impl IntoIterator<Item = &'a str>) -> ImportResult {
    let mut result = ImportResult {
        workflows: Vec::new(),
        errors: Vec::new(),
    };
    for (index, source) in sources.into_iter().take(256).enumerate() {
        let parsed = if source.trim_start().starts_with('{') {
            import_command_list(source)
        } else if source.lines().any(|line| line.starts_with("name:")) {
            super::yaml::read(source)
        } else {
            parse(source)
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
    let value: serde_json::Value = serde_json::from_str(source)
        .map_err(|_| Error::State("unsupported workflow file format"))?;
    let object = value
        .as_object()
        .ok_or(Error::State("workflow file must be an object"))?;
    if object
        .keys()
        .any(|k| !matches!(k.as_str(), "name" | "commands" | "steps"))
    {
        return Err(Error::State("unsupported workflow field"));
    }
    let name = object
        .get("name")
        .and_then(serde_json::Value::as_str)
        .ok_or(Error::State("workflow name is missing"))?;
    let commands = object
        .get("commands")
        .or_else(|| object.get("steps"))
        .and_then(serde_json::Value::as_array)
        .ok_or(Error::State("commands must be a list"))?;
    if commands.is_empty() || commands.len() > super::model::MAX_STEPS {
        return Err(Error::Limit("workflow needs 1..64 steps"));
    }
    let mut text = format!("name = {}\nplace = \"mac\"\n", toml_edit::Value::from(name));
    for command in commands {
        let command = command.as_str().ok_or(Error::State("step must be text"))?;
        text.push_str(&format!(
            "[[steps]]\ncommand = {}\n",
            toml_edit::Value::from(command)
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
        let command = match shell {
            HistoryShell::Zsh => entry
                .strip_prefix(": ")
                .and_then(|s| s.split_once(';').map(|(_, command)| command))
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
