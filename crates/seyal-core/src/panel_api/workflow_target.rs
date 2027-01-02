//! Reuse the remote tool and environment readers for a single static workflow step.
use super::typed_ssh;
use crate::{remote::ssh_text, runtime::Runtime};

impl Runtime {
    pub(crate) fn workflow_step_targets(&self, command: &str) -> Vec<(String, String)> {
        let Ok(words) = ssh_text::split_command(command) else {
            return Vec::new();
        };
        let Some((program, args)) = words.split_first() else {
            return Vec::new();
        };
        let args_text = args.iter().map(String::as_str);
        match program.rsplit('/').next() {
            Some("ssh") => {
                return typed_ssh::parse_connection(args_text)
                    .and_then(|destination| self.workflow_ssh_target(destination))
                    .into_iter()
                    .collect();
            }
            Some(tool @ ("scp" | "sftp" | "rsync")) => {
                return transfer_destinations(tool, args_text)
                    .into_iter()
                    .filter_map(|destination| self.workflow_ssh_target(destination))
                    .collect();
            }
            _ => {}
        }
        let contexts = explicit_contexts(args);
        if contexts.is_empty() || !self.is_kube_tool(program) {
            return Vec::new();
        }
        contexts
            .into_iter()
            .filter_map(|context| {
                Some((
                    context.to_owned(),
                    self.workflow_context_environment(context)?,
                ))
            })
            .collect()
    }

    fn workflow_ssh_target(&self, destination: ssh_text::Destination) -> Option<(String, String)> {
        let environment = self
            .protected_destination(&destination)
            .or_else(|| self.workflow_destination_environment(&destination.host))?;
        let target = typed_ssh::effective_hostname(&destination).unwrap_or(destination.host);
        Some((target, environment))
    }
}

/// Recognize literal operands and commonly used options. Leave opaque remote shells and
/// options with unknown operand boundaries to the documented static-detection limit.
fn transfer_destinations<'a>(
    tool: &str,
    args: impl Iterator<Item = &'a str>,
) -> Vec<ssh_text::Destination> {
    let (flags, values) = match tool {
        "scp" => ("346ABCOpqRrsTv", "cDFiJloPSX"),
        "sftp" => ("46AaCfNpqrv", "BbcDFiJloPRSsX"),
        _ => ("46aCHLlnOoPpqrtuvxyz", "e"),
    };
    let mut args = args;
    let mut ssh_options = Vec::new();
    let mut operands = Vec::new();
    let mut options = true;
    let mut remote_shell = Vec::new();
    while let Some(word) = args.next() {
        if options && word == "--" {
            options = false;
            continue;
        }
        if options && tool == "rsync" && (word == "--rsh" || word.starts_with("--rsh=")) {
            let value = word.strip_prefix("--rsh=").or_else(|| args.next());
            let Some(shell) = value.and_then(read_ssh_program) else {
                return Vec::new();
            };
            remote_shell = shell;
            continue;
        }
        // An unknown long option says nothing about the destination. If it takes a separate
        // value, that value is read as one more operand, which can only ask once too often.
        if options && tool == "rsync" && word.starts_with("--") {
            continue;
        }
        let Some(letters) = word.strip_prefix('-').filter(|s| options && !s.is_empty()) else {
            operands.push(word);
            continue;
        };
        for (at, letter) in letters.char_indices() {
            if flags.contains(letter) {
                continue;
            }
            if !values.contains(letter) || letter == 'D' {
                return Vec::new();
            }
            let tail = &letters[at + letter.len_utf8()..];
            let value = if tail.is_empty() {
                args.next()
            } else {
                Some(tail)
            };
            let Some(value) = value else {
                return Vec::new();
            };
            match letter {
                'o' => ssh_options.extend(["-o", value]),
                'S' if !is_ssh(value) => return Vec::new(),
                'e' => {
                    let Some(shell) = read_ssh_program(value) else {
                        return Vec::new();
                    };
                    remote_shell = shell;
                }
                _ => {}
            }
            break;
        }
    }
    if tool == "sftp" && operands.len() != 1 {
        return Vec::new();
    }
    operands
        .into_iter()
        .filter_map(|word| transfer_host(tool, word, !remote_shell.is_empty()))
        .filter_map(|host| {
            typed_ssh::parse_connection(
                remote_shell
                    .iter()
                    .skip(1)
                    .map(String::as_str)
                    .chain(ssh_options.iter().copied())
                    .chain(["--", &host]),
            )
        })
        .collect()
}

fn is_ssh(program: &str) -> bool {
    program.rsplit('/').next() == Some("ssh")
}

fn read_ssh_program(command: &str) -> Option<Vec<String>> {
    let words = ssh_text::split_command(command).ok()?;
    is_ssh(words.first()?).then_some(words)
}

fn transfer_host(tool: &str, word: &str, explicit_ssh: bool) -> Option<String> {
    if word.starts_with("rsync://") {
        return None;
    }
    let scheme = match tool {
        "scp" => "scp://",
        "sftp" => "sftp://",
        _ => "",
    };
    if !scheme.is_empty()
        && let Some(uri) = word.strip_prefix(scheme)
    {
        return Some(format!("ssh://{}", uri.split('/').next()?));
    }
    let bracket = word
        .find('[')
        .filter(|&at| at == 0 || word[..at].ends_with('@'));
    let (host, suffix) = if let Some(open) = bracket {
        let end = open + word[open..].find(']')? + 1;
        word.split_at(end)
    } else {
        word.split_at(word.find(':').unwrap_or(word.len()))
    };
    if host.contains('/') || !suffix.starts_with(':') && (tool != "sftp" || !suffix.is_empty()) {
        return None;
    }
    if tool == "rsync" && suffix.starts_with("::") && !explicit_ssh {
        return None;
    }
    Some(if bracket.is_some() {
        format!("ssh://{host}")
    } else {
        host.to_owned()
    })
}

// A flag-looking value of another option must not erase a genuine context. Keep every
// candidate up to the option terminator and let the configured environment labels decide.
fn explicit_contexts(args: &[String]) -> Vec<&str> {
    let mut args = args.iter().map(String::as_str).peekable();
    let mut contexts = Vec::new();
    while let Some(word) = args.next() {
        let context = match word {
            "--" => break,
            "--context" | "--kube-context" => args.peek().copied(),
            _ => word
                .strip_prefix("--context=")
                .or_else(|| word.strip_prefix("--kube-context=")),
        };
        contexts.extend(context);
    }
    contexts
}
