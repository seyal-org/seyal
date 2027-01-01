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
        if program.rsplit('/').next() == Some("ssh") {
            return self.workflow_ssh_target(&words).into_iter().collect();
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

    fn workflow_ssh_target(&self, words: &[String]) -> Option<(String, String)> {
        let destination = typed_ssh::parse(words)?;
        let environment = self
            .protected_destination(&destination)
            .or_else(|| self.workflow_destination_environment(&destination.host))?;
        let target = typed_ssh::effective_hostname(&destination).unwrap_or(destination.host);
        Some((target, environment))
    }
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
