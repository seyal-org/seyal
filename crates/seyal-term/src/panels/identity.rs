//! What Core says about a pane's place and attention, and how sure it is.

/// Whether a pane works on this machine, as Core's `identity` says. `Unknown` stays unknown: it
/// is never drawn as local.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Connection {
    Local,
    Remote,
    #[default]
    Unknown,
}

/// What Core knows about a pane's identity and how it knows it (`panel.state` row `identity`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Identity {
    pub connection: Connection,
    /// Why Core says so: `session_host`, `program_name`, `shell_prompt`, ...
    pub basis: Option<String>,
    /// `Some(false)`: only the shell reported the directory, the process table did not vouch.
    pub cwd_verified: Option<bool>,
    /// The pane's process exited; what is shown is the last known.
    pub stale: bool,
    /// Where a typed `ssh` in this pane was told to go: the saved host's name when one matches,
    /// else the destination as typed.
    pub typed: Option<String>,
}

impl Identity {
    /// A guess from the program's name, not a certainty: said as "likely".
    pub(crate) fn likely_remote(&self) -> bool {
        self.connection == Connection::Remote && self.basis.as_deref() == Some("program_name")
    }

    /// Plain words for what is inferred or unverified, for a tooltip and a spoken label.
    pub(crate) fn note(&self) -> Option<String> {
        let mut notes: Vec<&str> = Vec::new();
        if self.likely_remote() {
            notes.push(if self.typed.is_some() {
                "Likely working on another machine, read from the ssh command"
            } else {
                "Likely working on another machine, judged by the program's name"
            });
        }
        if self.stale {
            notes.push("Process has exited");
        }
        if self.cwd_verified == Some(false) && self.connection != Connection::Remote {
            notes.push("Folder reported by the shell, not verified");
        }
        (!notes.is_empty()).then(|| notes.join(". "))
    }
}

/// Core's attention class for a pane and whether it is a guess (`panel.state` row `attention`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Attention {
    /// `running`, `needs_input`, `needs_approval`, `success`, `failed`, `exited`, `idle`,
    /// `unknown` or `stale`; empty when Core did not say (an older Core).
    pub class: String,
    pub inferred: bool,
    /// The exit code Core states with a failed or exited class.
    pub code: Option<i64>,
    /// Core's inbox key for an outcome a person may clear or snooze (`inbox.dismiss`,
    /// `inbox.snooze`); None for anything that needs a person or has no stable occurrence.
    pub key: Option<String>,
    /// Cleared (`until_ms` None) or snoozed: the outcome stays true but stops asking for notice.
    pub hidden: Option<Option<u64>>,
}

impl Attention {
    /// Said in words wherever the state is a guess from terminal text.
    pub(crate) fn note(&self) -> Option<String> {
        (self.inferred && matches!(self.class.as_str(), "running" | "needs_input"))
            .then(|| "State guessed from the terminal text, not reported by the program".to_owned())
    }
}

impl super::PaneRow {
    /// Whether this pane's reported folder may widen the shared file-browsing allowlist
    /// (`files.roots`). It may only when the pane runs on this machine — not a `remote.session`
    /// pane (`host`), not one whose location Core could not place (`endpoint_unknown`), not one
    /// Core judged `remote` — and when the process table vouches for the directory
    /// (`cwd_verified == Some(true)`), never a folder claimed only by the shell (an OSC 7 path a
    /// remote host can forge). Anything less must go through the person-confirmed "allow this
    /// folder" flow instead of silently extending what every file action may read.
    pub(crate) fn cwd_trusted_as_root(&self) -> bool {
        self.host.is_none()
            && !self.endpoint_unknown
            && self.identity.connection != Connection::Remote
            && self.identity.cwd_verified == Some(true)
    }

    /// What the header's status chip says. An agent's status in its own word; for a pane with no
    /// agent, only a stated failed or exited outcome ("Failed (exit 2)", "Exited"), which the pane
    /// already marks (the failed command's bar, the exit notice). A plain pane that runs or idles
    /// says nothing, and an outcome the person cleared or snoozed is dropped.
    pub(in crate::app) fn header_status(&self) -> Option<(super::Status, String)> {
        if let Some(status) = self.agent_status() {
            return Some((status, status.label()));
        }
        self.attention
            .hidden
            .is_none()
            .then(|| self.plain_outcome())
            .flatten()
    }

    /// The pane shows this outcome, or would if the person had not hidden it: only then is there
    /// anything to clear, snooze or show again.
    pub(in crate::app) fn shows_outcome(&self) -> bool {
        self.agent_status().is_some() || self.plain_outcome().is_some()
    }

    /// A pane with no agent: a failed or exited outcome its shell or its exit stated.
    fn plain_outcome(&self) -> Option<(super::Status, String)> {
        if self.agent.is_some()
            || !matches!(
                self.status_source.as_deref(),
                Some("shell_integration" | "session_exit")
            )
        {
            return None;
        }
        match self.attention.class.as_str() {
            "failed" => Some((
                super::Status::Failed,
                match self.attention.code {
                    Some(code) => format!("Failed (exit {code})"),
                    None => super::Status::Failed.label(),
                },
            )),
            "exited" => Some((super::Status::Exited, super::Status::Exited.label())),
            _ => None,
        }
    }
}
