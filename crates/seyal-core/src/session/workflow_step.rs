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
    /// The shell's own marks decide, all from one publication: the exact screen it showed, and
    /// the cursor exactly at the start of the prompt's input. `None` unless a step may be typed
    /// now: the shell itself is in front, nothing is half typed, recalled or continued.
    pub(crate) fn workflow_gate(&self) -> Option<u64> {
        if !self.is_login_shell() || self.person_unsent() {
            return None;
        }
        let (child, foreground) = self.pids();
        if child.is_none() || foreground.and_then(|pid| u32::try_from(pid).ok()) != child {
            return None;
        }
        let shared = self.shared.0.locked();
        let at_input = match shared.shell_phase {
            ShellPhase::Prompt | ShellPhase::Completed(_) => shared.input_clean,
            // Without marks a line editor must be reading, not a program that reads lines.
            ShellPhase::Unknown => self.pty.locked().line_editor_active() == Some(true),
            ShellPhase::Running => false,
        };
        (at_input
            && !shared.exited
            && shared.exit.is_none()
            && shared.screen_ready_for_input()
            && shared.screen.scroll.offset == 0)
            .then_some(shared.generation)
    }

    pub(crate) fn workflow_pane_state(&self) -> PaneState {
        let (_, exit) = self.process_evidence();
        if exit.is_some() || self.shared.0.locked().exited {
            PaneState::Ended
        } else if self.workflow_gate().is_some() {
            PaneState::Free
        } else {
            PaneState::Busy
        }
    }

    /// Whether the pane's shell reports the text of each command it runs: zsh always does; any
    /// other shell only once it has shown it.
    pub(crate) fn workflow_reports_commands(&self, always_text: bool) -> bool {
        use crate::engine::vt::command_results::{Query, Reply};
        matches!(self.command_results(Query::Enrolled), Ok(Reply::List(_)))
            && !matches!(self.process_evidence().0, ShellPhase::Unknown)
            && (always_text || self.shared.0.locked().text_seen)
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

    /// Paste one step and press Enter. Everything that makes it safe is read again here, in one
    /// place: the gate above from the screen it published, then under the input locks that
    /// screen is still the current one, nothing is half typed and the shell is still in front.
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
        let Some(expected) = self.workflow_gate() else {
            return Err(crate::runtime::err(
                "not_ready",
                "the prompt is not empty and waiting",
            ));
        };
        let shell = self.child.locked().process_id();
        self.try_submit(
            Msg::PasteAndSubmit(text, std::time::Duration::ZERO),
            move |generation, _, _| {
                let in_front = self
                    .pty
                    .locked()
                    .foreground()
                    .and_then(|pid| u32::try_from(pid).ok())
                    == shell;
                if in_front && !self.person_unsent() {
                    screen_check::exact_screen(generation, expected)
                } else {
                    ScreenMatch::Stale
                }
            },
            true,
        )
        .map(|_| ())
    }

    /// The process group in front while the shell reports a command running: the one a step
    /// started. `None` when no command runs.
    pub(crate) fn workflow_running_group(&self) -> Option<i32> {
        matches!(self.process_evidence().0, ShellPhase::Running)
            .then(|| self.pids().1)
            .flatten()
    }

    /// Control-C to the command of a step, only while the shell reports it running and the
    /// group in front is the one seen for it. The screen may be busy or scrolled: a key that
    /// reaches only that group cannot harm anything else.
    pub(crate) fn interrupt_workflow_step(&self, group: i32) -> bool {
        if self.workflow_running_group() != Some(group) {
            return false;
        }
        self.send(Msg::Key(
            KeyPress {
                key: Key::Char('c'),
                mods: Mods {
                    ctrl: true,
                    ..Default::default()
                },
                text: None,
            },
            false,
            None,
        ));
        true
    }
}
