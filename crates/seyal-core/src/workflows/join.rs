use super::{fill::Shell, model::Error};

/// Fallback for shells that cannot report per-step results. Each command runs in a fresh shell,
/// so its semicolons, comments and line continuations cannot consume the failure guard.
/// No shell-local state carries across steps. The aggregate exit cannot locate the failed step:
/// the run must mark the first unresolved step Unknown and require independent resolution.
pub(crate) fn join_steps(shell: Shell, steps: &[&str]) -> Result<String, Error> {
    if steps.is_empty() || steps.len() > super::model::MAX_STEPS {
        return Err(Error::Limit(
            "joined run needs 1..64 steps; choose fewer steps",
        ));
    }
    let program = match shell {
        Shell::Bash => "bash",
        Shell::Zsh => "zsh",
        Shell::Fish => "fish",
    };
    let mut script = String::new();
    for step in steps {
        if step.len() > super::model::MAX_COMMAND || step.contains('\0') {
            return Err(Error::Limit(
                "joined command is invalid or too long; edit the step",
            ));
        }
        let quoted = match shell {
            Shell::Fish => format!("'{}'", step.replace('\\', "\\\\").replace('\'', "\\'")),
            Shell::Bash | Shell::Zsh => format!("'{}'", step.replace('\'', "'\\''")),
        };
        script.push_str(program);
        script.push_str(" -c ");
        script.push_str(&quoted);
        match shell {
            Shell::Fish => script.push_str("; or exit $status\n"),
            Shell::Bash | Shell::Zsh => script.push_str(" || exit $?\n"),
        }
    }
    Ok(script)
}
