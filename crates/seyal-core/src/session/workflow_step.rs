//! Input for a workflow that runs its steps in a person's pane. Every byte goes through the
//! same admission as other automated submissions (`try_submit`), with the draft protected.

use super::*;
use crate::engine::api::{Key, Mods};
use crate::proto::ErrorBody;

/// What the pane's shell is doing, as its own prompt marks and the PTY say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneState {
    /// At a prompt with nothing typed: a step may be submitted.
    Free,
    /// A program runs, the person has typed something, or the prompt is not known to be empty.
    Busy,
    /// The shell ended or the session is gone.
    Ended,
}

/// A finished command as the shell reported it.
pub(crate) struct StepResult {
    /// Its reported text is the step's text.
    pub ours: bool,
    pub exit: i32,
    pub elapsed_ms: u64,
}

impl PaneState {
    pub(crate) fn free(self) -> bool {
        self == Self::Free
    }
    pub(crate) fn ended(self) -> bool {
        self == Self::Ended
    }
}

impl Session {
    /// The shell's own prompt marks decide when they exist; without them only the foreground
    /// and the person's keys can be checked.
    pub(crate) fn workflow_pane_state(&self) -> PaneState {
        let (phase, exit) = self.process_evidence();
        if exit.is_some() || self.shared.0.locked().exited {
            return PaneState::Ended;
        }
        let (child, foreground) = self.pids();
        let owns = child.is_some() && foreground.and_then(|pid| u32::try_from(pid).ok()) == child;
        let at_prompt = match phase {
            ShellPhase::Unknown => owns,
            _ => self.shell_at_prompt(),
        };
        if !self.is_login_shell() || self.person_unsent() || !at_prompt {
            PaneState::Busy
        } else {
            PaneState::Free
        }
    }

    /// Whether the pane's shell reports each command it runs.
    pub(crate) fn workflow_reports_commands(&self) -> bool {
        use crate::engine::vt::command_results::{Query, Reply};
        matches!(self.command_results(Query::Enrolled), Ok(Reply::List(_)))
            && !matches!(self.process_evidence().0, ShellPhase::Unknown)
    }

    /// The newest command result id the shell has reported, or None when nothing can be read now.
    pub(crate) fn workflow_result_mark(&self) -> Option<u64> {
        use crate::engine::vt::command_results::{Query, Reply};
        match self.command_results(Query::List) {
            Ok(Reply::List(rows)) => Some(rows.iter().map(|row| row.id).max().unwrap_or(0)),
            _ => None,
        }
    }

    /// The first command that finished after `mark`: whether its reported text is `command`,
    /// its exit status and how long it took.
    pub(crate) fn workflow_result_after(&self, mark: u64, command: &str) -> Option<StepResult> {
        use crate::engine::vt::command_results::{Part, Query, Reply};
        let Ok(Reply::List(rows)) = self.command_results(Query::List) else {
            return None;
        };
        let first = rows
            .iter()
            .filter(|row| row.id > mark)
            .min_by_key(|r| r.id)?;
        let ours = matches!(
            self.command_results(Query::Copy { id: Some(first.id), part: Part::Command }),
            Ok(Reply::Copy(copy)) if copy.text.trim() == command.trim()
        );
        Some(StepResult {
            ours,
            exit: first.exit,
            elapsed_ms: first.elapsed_ms,
        })
    }

    /// The shell reports that a command is running.
    pub(crate) fn workflow_command_running(&self) -> bool {
        matches!(self.process_evidence().0, ShellPhase::Running)
    }

    /// Paste one step and press Enter, if the screen is still the one that was checked.
    pub(crate) fn submit_workflow_step(&self, text: String) -> Result<(), ErrorBody> {
        if text.is_empty() || text.len() > seyal_protocol::limits::INPUT_MESSAGE_BYTES {
            return Err(crate::runtime::err(
                "invalid_params",
                "the workflow step is empty or too long",
            ));
        }
        if text.contains('\n') && !self.bracketed_paste() {
            return Err(crate::runtime::err(
                "unavailable",
                "this shell cannot take a multi-line step safely",
            ));
        }
        let expected = self.snapshot().generation;
        self.try_submit(
            Msg::PasteAndSubmit(text, std::time::Duration::ZERO),
            move |generation, _, _| screen_check::exact_screen(generation, expected),
            true,
        )
        .map(|_| ())
    }

    /// Control-C to the foreground command, only if the screen is the one just read.
    pub(crate) fn interrupt_workflow_step(&self) -> Result<(), ErrorBody> {
        let expected = self.snapshot().generation;
        self.try_submit_interrupt(
            KeyPress {
                key: Key::Char('c'),
                mods: Mods {
                    ctrl: true,
                    ..Default::default()
                },
                text: None,
            },
            expected,
        )
    }
}
