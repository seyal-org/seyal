use super::{
    fill::{Answer, Prepared, Secret, Shell},
    model::{Error, MAX_COMMAND, Prompt},
};
use std::collections::{BTreeMap, BTreeSet};

const REFUSAL: &str = "declared value is not in a simple command argument; move it to a plain argument word or use a host action";
// These commands can reinterpret arguments as shell source (including remote commands).
// Extend this documented list when adding an executor or supporting another shell.
const SOURCE_READERS: &[&str] = &[
    "eval",
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "ksh",
    "ash",
    "csh",
    "tcsh",
    "pwsh",
    "busybox",
    "ssh",
    "su",
    "xargs",
    "command",
    "builtin",
    "exec",
    "env",
    "sudo",
    "nohup",
    "nice",
    "find",
    "awk",
    "perl",
    "python",
    "python3",
    "node",
    "watch",
    "parallel",
    "doas",
    "timeout",
    "gtimeout",
    "ruby",
    "php",
    "osascript",
    "tmux",
    "screen",
];

fn refusal() -> Error {
    Error::State(REFUSAL)
}

fn reference<'a>(
    source: &'a str,
    at: usize,
    prompts: &BTreeMap<&str, &Prompt>,
) -> Option<(&'a str, usize)> {
    let rest = source.get(at..)?.strip_prefix("{{")?;
    let end = rest.find("}}")?;
    let name = &rest[..end];
    prompts
        .contains_key(name)
        .then_some((name, at + 2 + end + 2))
}

fn has_reference(source: &str, prompts: &BTreeMap<&str, &Prompt>) -> bool {
    source
        .match_indices("{{")
        .any(|(at, _)| reference(source, at, prompts).is_some())
}

pub(super) fn quoted(value: &str, shell: Shell) -> String {
    let mut out = String::from("'");
    for c in value.chars() {
        match (shell, c) {
            (Shell::Fish, '\'' | '\\') => {
                out.push('\\');
                out.push(c);
            }
            (Shell::Bash | Shell::Zsh, '\'') => out.push_str("'\\''"),
            _ => out.push(c),
        }
    }
    out.push('\'');
    out
}

enum Piece {
    Literal(String),
    Secret(String),
}
fn add_literal(pieces: &mut Vec<Piece>, text: String) {
    if let Some(Piece::Literal(previous)) = pieces.last_mut() {
        previous.push_str(&text);
    } else {
        pieces.push(Piece::Literal(text));
    }
}

fn encode(pieces: &[Piece], shell: Shell) -> String {
    let mut result = String::new();
    for piece in pieces {
        match piece {
            Piece::Literal(text) if !text.is_empty() => result.push_str(&quoted(text, shell)),
            Piece::Literal(_) => (),
            Piece::Secret(name) => {
                result.push('"');
                result.push('$');
                result.push_str(name);
                result.push('"');
            }
        }
    }
    if result.is_empty() {
        result.push_str("''");
    }
    result
}

fn finish_word(
    source: &str,
    start: usize,
    end: usize,
    pieces: &mut Vec<Piece>,
    word: (bool, bool),
    command: (&mut Option<String>, &mut Option<&'static str>),
    rendered: (Shell, &mut String),
) -> Result<(), Error> {
    let (command_name, source_reader) = command;
    let (shell, output) = rendered;
    let (has_value, unsafe_word) = word;
    if start == end {
        return Ok(());
    }
    if command_name.is_none() {
        if has_value || unsafe_word {
            return Err(refusal());
        }
        let name = pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Literal(s) => Some(s.as_str()),
                Piece::Secret(_) => None,
            })
            .collect::<String>();
        // Shell control constructs are not simple command names.
        if matches!(
            name.as_str(),
            "if" | "then"
                | "else"
                | "fi"
                | "case"
                | "esac"
                | "for"
                | "while"
                | "do"
                | "done"
                | "until"
                | "function"
                | "select"
                | "time"
                | "!"
                | "[["
                | "(("
        ) {
            return Err(refusal());
        }
        if name.contains('=') || name.is_empty() {
            return Err(refusal());
        }
        *command_name = Some(name);
    } else if has_value && let Some(word) = *source_reader {
        return Err(Error::SourceReader { line: 0, word });
    }
    // A wrapper may invoke a shell later in the same simple command. Once a source reader
    // appears, no subsequent declared argument can safely be treated as data.
    if !has_value {
        let name = pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Literal(text) => Some(text.as_str()),
                Piece::Secret(_) => None,
            })
            .collect::<String>();
        let basename = name.rsplit('/').next().unwrap_or(&name);
        if let Some(word) = SOURCE_READERS.iter().find(|word| **word == basename) {
            *source_reader = Some(word);
        }
    }
    if has_value {
        output.push_str(&encode(pieces, shell));
    } else {
        output.push_str(&source[start..end]);
    }
    pieces.clear();
    Ok(())
}

/// Strict allow-list. No reference means an exact byte-for-byte copy, including arbitrary shell
/// text. With a reference, parse the entire command so a prior construct cannot change its role.
pub(super) fn render(
    source: &str,
    prompts: &BTreeMap<&str, &Prompt>,
    answers: &BTreeMap<String, Answer>,
    shell: Shell,
    run_id: &str,
) -> Result<Prepared, Error> {
    if !has_reference(source, prompts) {
        return Ok(Prepared {
            command: source.to_owned(),
            environment: Vec::new(),
            notes: Vec::new(),
        });
    }
    let mut out = String::new();
    let mut environment = Vec::new();
    let mut bindings = BTreeMap::<String, String>::new();
    let mut notes = Vec::new();
    let mut noted = BTreeSet::new();
    let mut pieces = Vec::new();
    let mut literal = String::new();
    let mut i = 0;
    let mut start = 0;
    let mut quote = None;
    let mut has_value = false;
    let mut command_name = None;
    let mut source_reader = None;
    let mut comment = false;
    let mut unsafe_word = false;
    while i < source.len() {
        let rest = &source[i..];
        if comment {
            if reference(source, i, prompts).is_some() {
                return Err(refusal());
            }
            let c = rest.chars().next().ok_or_else(refusal)?;
            out.push(c);
            i += c.len_utf8();
            if c == '\n' {
                comment = false;
                command_name = None;
                source_reader = None;
            }
            continue;
        }
        if let Some((name, end)) = reference(source, i, prompts) {
            if unsafe_word {
                return Err(refusal());
            }
            let answer = answers.get(name).ok_or(Error::State("missing value"))?;
            if !literal.is_empty() {
                add_literal(&mut pieces, std::mem::take(&mut literal));
            }
            match answer {
                Answer::Plain(value) => {
                    let kind = prompts.get(name).ok_or_else(refusal)?.kind;
                    if value.starts_with('-') {
                        if matches!(
                            kind,
                            super::model::PromptKind::File | super::model::PromptKind::Folder
                        ) {
                            add_literal(&mut pieces, format!("./{value}"));
                        } else {
                            if noted.insert(name) {
                                notes.push(format!("{name} looks like an option"));
                            }
                            add_literal(&mut pieces, value.clone());
                        }
                    } else {
                        add_literal(&mut pieces, value.clone());
                    }
                }
                Answer::Secret(_) => {
                    let index = prompts
                        .keys()
                        .position(|declared| *declared == name)
                        .ok_or_else(refusal)?;
                    let variable = bindings
                        .entry(name.to_owned())
                        .or_insert_with(|| {
                            // Random run identifier is chosen once by Run, shared across its steps.
                            format!("SEYAL_WORKFLOW_{run_id}_{index}")
                        })
                        .clone();
                    pieces.push(Piece::Secret(variable));
                }
            }
            has_value = true;
            i = end;
            continue;
        }
        let c = rest.chars().next().ok_or_else(refusal)?;
        let next = rest.as_bytes().get(1).copied();
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == '\\' {
                if rest[1..].starts_with("{{") {
                    return Err(refusal());
                }
                unsafe_word = true;
                if let Some(escaped) = rest[1..].chars().next() {
                    literal.push(escaped);
                    i += 1 + escaped.len_utf8();
                    continue;
                }
                return Err(refusal());
            } else {
                if q == '"' && matches!(c, '$' | '`') {
                    unsafe_word = true;
                }
                literal.push(c);
            }
        } else {
            match c {
                '\'' | '"' => quote = Some(c),
                ' ' | '\t' | '\n' | ';' | '|' | '&' => {
                    if unsafe_word && has_value {
                        return Err(refusal());
                    }
                    if c == '&' && next != Some(b'&')
                        || c == '|' && next == Some(b'|') && rest.as_bytes().get(2) == Some(&b'|')
                    {
                        return Err(refusal());
                    }
                    add_literal(&mut pieces, std::mem::take(&mut literal));
                    finish_word(
                        source,
                        start,
                        i,
                        &mut pieces,
                        (has_value, unsafe_word),
                        (&mut command_name, &mut source_reader),
                        (shell, &mut out),
                    )?;
                    has_value = false;
                    unsafe_word = false;
                    out.push(c);
                    i += c.len_utf8();
                    if c == '&' || c == '|' {
                        if next != Some(c as u8) && c == '&' {
                            return Err(refusal());
                        }
                        if next == Some(c as u8) {
                            out.push(c);
                            i += 1;
                        }
                    }
                    if matches!(c, '\n' | ';' | '|' | '&') {
                        command_name = None;
                        source_reader = None;
                    }
                    start = i;
                    continue;
                }
                '#' if start == i => {
                    comment = true;
                    out.push('#');
                    i += 1;
                    start = i;
                    continue;
                }
                '#' => {
                    // Also a pattern operator with extended globbing enabled.
                    unsafe_word = true;
                    literal.push(c);
                }
                '\\' => {
                    if rest[1..].starts_with("{{") {
                        return Err(refusal());
                    }
                    if next == Some(b'\n') {
                        return Err(refusal());
                    }
                    unsafe_word = true;
                    if let Some(escaped) = rest[1..].chars().next() {
                        literal.push(escaped);
                        i += 1 + escaped.len_utf8();
                        continue;
                    }
                    return Err(refusal());
                }
                '$' | '`' | '(' | ')' | '{' | '}' | '<' | '>' | '[' | ']' | '*' | '?' | '~'
                | '=' | '^' => {
                    if matches!(c, '$' | '`' | '(' | ')' | '<' | '>' | '[' | ']')
                        || c == '{' && start == i && matches!(next, Some(b' ' | b'\n'))
                    {
                        return Err(refusal());
                    }
                    if c == '^' && start == i
                        || c == '=' && (start == i || command_name.is_none())
                        || c == '~'
                            && (start == i || matches!(source[..i].chars().last(), Some(':' | '=')))
                        || matches!(c, '*' | '?' | '{' | '}')
                    {
                        unsafe_word = true;
                    }
                    literal.push(c);
                }
                _ => literal.push(c),
            }
        }
        i += c.len_utf8();
    }
    if quote.is_some() || unsafe_word && has_value {
        return Err(refusal());
    }
    add_literal(&mut pieces, literal);
    finish_word(
        source,
        start,
        i,
        &mut pieces,
        (has_value, unsafe_word),
        (&mut command_name, &mut source_reader),
        (shell, &mut out),
    )?;
    if out.len() > MAX_COMMAND {
        return Err(Error::Limit(
            "rendered command exceeds 4096 bytes; shorten the values",
        ));
    }
    for (name, variable) in bindings {
        let Some(Answer::Secret(value)) = answers.get(&name) else {
            return Err(refusal());
        };
        environment.push((
            variable,
            Secret::new(value.expose_for_environment().to_owned())?,
        ));
    }
    Ok(Prepared {
        command: out,
        environment,
        notes,
    })
}

#[cfg(test)]
mod quoting {
    use super::*;

    #[test]
    fn a_quote_and_a_backslash_in_a_value_survive_in_every_shell() {
        let value = r"it's a\b";
        assert_eq!(quoted(value, Shell::Fish), r"'it\'s a\\b'");
        for shell in [Shell::Bash, Shell::Zsh] {
            assert_eq!(quoted(value, shell), r"'it'\''s a\b'");
        }
    }
}
