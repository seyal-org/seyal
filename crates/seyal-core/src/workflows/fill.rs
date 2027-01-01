use super::{
    lexer::Lexer,
    model::{Error, PromptKind, Workflow},
};
use std::collections::BTreeMap;

/// Deliberately neither Debug nor Display nor Serialize; it can only leave via the executor's
/// private environment handoff. Never pass the environment to a shell invocation with tracing.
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
    // This is not serializable or printable; an executor must pass these as environment entries.
    pub environment: Vec<(String, Secret)>,
}

fn validate(value: &str) -> Result<(), Error> {
    // Newline is allowed as data; all other controls (including NUL and CR) are rejected.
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
fn quote(value: &str, shell: Shell) -> String {
    let mut out = String::from("'");
    for c in value.chars() {
        match (shell, c) {
            (Shell::Fish, '\'' | '\\') => out.push('\\'),
            (Shell::Bash | Shell::Zsh, '\'') => {
                out.push_str("'\\''");
                continue;
            }
            _ => (),
        }
        out.push(c);
    }
    out.push('\'');
    out
}
/// Replaces only explicit `{{name}}` spans. Literal shell source outside them is the author's
/// responsibility. Substitution closes and reopens surrounding quotes, keeping adjacent text in
/// the same shell word. The inserted text is *always* a quoted shell word fragment.
pub(crate) fn prepare(
    workflow: &Workflow,
    step: usize,
    answers: &BTreeMap<String, Answer>,
    shell: Shell,
) -> Result<Prepared, Error> {
    let source = workflow
        .steps
        .get(step)
        .ok_or(Error::State("no such workflow step"))?
        .command
        .as_str();
    let prompts: BTreeMap<_, _> = workflow
        .prompts
        .iter()
        .map(|p| (p.name.as_str(), p))
        .collect();
    if answers.len() != prompts.len() || answers.keys().any(|k| !prompts.contains_key(k.as_str())) {
        return Err(Error::State("provide each named value exactly once"));
    }
    for (name, prompt) in &prompts {
        let answer = answers.get(*name).ok_or(Error::State("missing value"))?;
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
    let mut command = String::new();
    let mut env = Vec::new();
    let mut bindings = BTreeMap::new();
    let mut cursor = 0;
    let mut lexer = Lexer::new(shell);
    while let Some(relative) = source[cursor..].find("{{") {
        let start = cursor + relative;
        let Some(end) = source[start + 2..].find("}}").map(|n| start + 2 + n) else {
            // An unmatched brace pair is literal shell source.
            break;
        };
        let name = &source[start + 2..end];
        if !prompts.contains_key(name) {
            command.push_str(&source[cursor..end + 2]);
            lexer.scan(&source[cursor..end + 2])?;
            cursor = end + 2;
            continue;
        }
        let before = &source[cursor..start];
        command.push_str(before);
        lexer.scan(before)?;
        if source[..start]
            .bytes()
            .rev()
            .take_while(|byte| *byte == b'\\')
            .count()
            % 2
            != 0
        {
            return Err(Error::State(
                "escaped value reference is ambiguous; remove the preceding backslash",
            ));
        }
        let context = lexer.quote()?;
        let answer = answers
            .get(name)
            .ok_or(Error::State("missing value; provide every declared value"))?;
        let fragment = match answer {
            Answer::Plain(value) if lexer.nested() => {
                // Shells reparse command-substitution source with shell-specific quote rules.
                // A private environment binding is safer than splicing hostile source there.
                let index = bindings.len();
                let variable = bindings
                    .entry(name.to_owned())
                    .or_insert_with(|| format!("SEYAL_WORKFLOW_VALUE_{index}"));
                format!("\"${variable}\"")
            }
            Answer::Plain(value) => quote(value, shell),
            Answer::Secret(_) => {
                let index = bindings.len();
                let variable = bindings
                    .entry(name.to_owned())
                    .or_insert_with(|| format!("SEYAL_WORKFLOW_VALUE_{index}"));
                format!("\"${variable}\"")
            }
        };
        if let Some(context) = context {
            command.push(context);
        }
        command.push_str(&fragment);
        if let Some(context) = context {
            command.push(context);
        }
        cursor = end + 2;
    }
    command.push_str(&source[cursor..]);
    lexer.scan(&source[cursor..])?;
    lexer.finish()?;
    for (name, answer) in answers {
        if let Some(variable) = bindings.remove(name) {
            let value = match answer {
                Answer::Secret(secret) => secret.expose_for_environment(),
                Answer::Plain(value) => value.as_str(),
            };
            env.push((variable, Secret::new(value.to_owned())?));
        }
    }
    Ok(Prepared {
        command,
        environment: env,
    })
}
