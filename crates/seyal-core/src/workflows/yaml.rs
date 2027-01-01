use super::model::{Error, MAX_BYTES, MAX_COMMAND, MAX_PROMPTS, Workflow, parse};

fn invalid(line: usize, reason: &'static str) -> Error {
    Error::Invalid { line, reason }
}
fn scalar(text: &str, line: usize) -> Result<String, Error> {
    let text = text.trim();
    if text.is_empty()
        || text.starts_with(['[', '{', '&', '*', '!', '%', '@', '`', '>', '|'])
        || text.contains(['\r', '\0'])
        || text.len() > MAX_COMMAND
    {
        return Err(invalid(line, "unsupported or empty YAML scalar"));
    }
    if text.starts_with('"') {
        return serde_json::from_str::<String>(text)
            .map_err(|_| invalid(line, "invalid double-quoted YAML text"));
    }
    if let Some(inner) = text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        return Ok(inner.replace("''", "'"));
    }
    if text.contains(" #") || text.starts_with('#') {
        return Err(invalid(line, "inline YAML comments are not supported"));
    }
    Ok(text.to_owned())
}

/// Deliberately small YAML subset, not a permissive general YAML decoder. No aliases, implicit
/// types, flow collections or unknown keys: refusing a line is safer than changing its meaning.
pub(crate) fn read(source: &str) -> Result<Workflow, Error> {
    if source.len() > MAX_BYTES {
        return Err(Error::Limit(
            "workflow exceeds 128 KiB; choose a smaller file",
        ));
    }
    let lines: Vec<&str> = source.lines().collect();
    let (mut name, mut command, mut description) = (None, None, None);
    let mut tags = Vec::new();
    let mut has_tags = false;
    let mut has_arguments = false;
    let mut args: Vec<(String, Option<String>, Option<String>)> = Vec::new();
    let mut section = "";
    let mut index = 0;
    while index < lines.len() {
        let number = index + 1;
        let row = lines[index];
        index += 1;
        if row.trim().is_empty() || row.trim_start().starts_with('#') {
            continue;
        }
        if row.contains('\t') || row.starts_with(' ') && !row.starts_with("  ") {
            return Err(invalid(number, "use two-space indentation"));
        }
        if let Some(top) = row.strip_prefix("  ") {
            match section {
                "tags" if top.starts_with("- ") && !top[2..].starts_with(' ') => {
                    tags.push(scalar(&top[2..], number)?)
                }
                "arguments" if top.starts_with("- name: ") => {
                    if args.len() >= MAX_PROMPTS {
                        return Err(invalid(number, "too many arguments"));
                    }
                    args.push((scalar(&top[8..], number)?, None, None));
                }
                "arguments" if top.starts_with("  description: ") => {
                    let arg = args
                        .last_mut()
                        .ok_or(invalid(number, "argument needs a name first"))?;
                    if arg.1.replace(scalar(&top[15..], number)?).is_some() {
                        return Err(invalid(number, "duplicate argument description"));
                    }
                }
                "arguments" if top.starts_with("  default_value: ") => {
                    let arg = args
                        .last_mut()
                        .ok_or(invalid(number, "argument needs a name first"))?;
                    if arg.2.replace(scalar(&top[17..], number)?).is_some() {
                        return Err(invalid(number, "duplicate argument default"));
                    }
                }
                _ => return Err(invalid(number, "unsupported YAML nesting or field")),
            }
            continue;
        }
        let (key, value) = row
            .split_once(": ")
            .or_else(|| row.strip_suffix(':').map(|key| (key, "")))
            .ok_or(invalid(number, "expected a YAML key and value"))?;
        section = "";
        match key {
            "name" => {
                if name.replace(scalar(value, number)?).is_some() {
                    return Err(invalid(number, "duplicate name"));
                }
            }
            "description" => {
                if description.replace(scalar(value, number)?).is_some() {
                    return Err(invalid(number, "duplicate description"));
                }
            }
            "tags" | "arguments" if value.is_empty() => {
                section = key;
                if key == "tags" {
                    if has_tags {
                        return Err(invalid(number, "duplicate tags"));
                    }
                    has_tags = true;
                } else {
                    if has_arguments {
                        return Err(invalid(number, "duplicate arguments"));
                    }
                    has_arguments = true;
                }
            }
            "command" if value == "|" || value == ">" => {
                if command.is_some() {
                    return Err(invalid(number, "duplicate command"));
                }
                let mut parts = Vec::new();
                while index < lines.len()
                    && (lines[index].starts_with("  ") || lines[index].is_empty())
                {
                    let part = lines[index].strip_prefix("  ").unwrap_or("");
                    if part.len() > MAX_COMMAND {
                        return Err(invalid(index + 1, "command line too long"));
                    }
                    parts.push(part);
                    index += 1;
                }
                if parts.is_empty() {
                    return Err(invalid(number, "block command needs indented lines"));
                }
                // YAML's default clip chomping keeps exactly one final line break.
                while parts.last() == Some(&"") {
                    parts.pop();
                }
                command = Some(if value == "|" {
                    parts.join("\n") + "\n"
                } else {
                    let mut folded = String::new();
                    for (position, part) in parts.iter().enumerate() {
                        if position > 0 {
                            if part.is_empty()
                                || parts[position - 1].is_empty()
                                || part.starts_with(' ')
                                || parts[position - 1].starts_with(' ')
                            {
                                folded.push('\n');
                            } else {
                                folded.push(' ');
                            }
                        }
                        folded.push_str(part);
                    }
                    folded + "\n"
                });
            }
            "command" => {
                if command.replace(scalar(value, number)?).is_some() {
                    return Err(invalid(number, "duplicate command"));
                }
            }
            _ => return Err(invalid(number, "unsupported YAML field or value")),
        }
    }
    let name = name.ok_or(invalid(1, "workflow needs a name"))?;
    let command = command.ok_or(invalid(1, "workflow needs a command"))?;
    if command.len() > MAX_COMMAND {
        return Err(Error::Limit("command exceeds 4096 bytes; shorten it"));
    }
    let mut toml = format!(
        "name = {}\nplace = \"mac\"\n[[steps]]\ncommand = {}\n",
        toml_edit::Value::from(name.as_str()),
        toml_edit::Value::from(command.as_str())
    );
    if let Some(description) = description {
        toml = toml.replacen(
            "[[steps]]",
            &format!(
                "description = {}\n[[steps]]",
                toml_edit::Value::from(description.as_str())
            ),
            1,
        );
    }
    for (name, description, default) in args {
        // Descriptions and defaults are retained as unknown TOML fields, never silently lost.
        toml.push_str(&format!(
            "[[prompts]]\nname = {}\nkind = \"text\"\n",
            toml_edit::Value::from(name.as_str())
        ));
        if let Some(description) = description {
            toml.push_str(&format!(
                "description = {}\n",
                toml_edit::Value::from(description.as_str())
            ));
        }
        if let Some(default) = default {
            toml.push_str(&format!(
                "default_value = {}\n",
                toml_edit::Value::from(default.as_str())
            ));
        }
    }
    if has_tags {
        // Stored on the top-level table before steps in the final representation.
        let rendered = tags
            .iter()
            .map(|tag| toml_edit::Value::from(tag.as_str()).to_string())
            .collect::<Vec<_>>()
            .join(", ");
        toml = toml.replacen("[[steps]]", &format!("tags = [{rendered}]\n[[steps]]"), 1);
    }
    parse(&toml)
}
