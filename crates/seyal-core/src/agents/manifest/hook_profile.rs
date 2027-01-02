use serde::{Deserialize, Serialize};

/// What a screen or hook rule waits for. Background is only valid on idle screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookWait {
    Approval,
    Input,
    Background,
}

impl HookWait {
    pub(crate) fn kind(self) -> crate::agent::WaitKind {
        use crate::agent::WaitKind;
        match self {
            Self::Approval => WaitKind::Approval,
            Self::Input => WaitKind::Input,
            Self::Background => WaitKind::Background,
        }
    }
}

/// An event the agent's own settings file gets a hook for, and what that hook runs: `report` is a
/// state name (`working`, `idle`, `blocked`, `done`, `failed`), `subagent start`, `subagent stop`,
/// or `hook` (the event's JSON is mapped by the profile's rules).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookEvent {
    pub event: String,
    pub report: String,
}

/// Selects a rule by one payload field equal to one of the configured strings or booleans.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookWhen {
    pub field: String,
    pub values: Vec<serde_json::Value>,
}

/// What a rule makes of the pane's agent. Payload fields are named, never carried whole.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum HookOut {
    /// Blocked, waiting for this kind of answer; `detail` names the payload field to show.
    Blocked {
        wait: HookWait,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// The agent is working again.
    Working,
    /// The turn settled with background work. The report does not carry a task count.
    Background,
    /// The turn ended in an error: the first of these fields that holds text is the detail.
    Failed { fields: Vec<String> },
    /// The turn is over. `background` names the field listing tasks that may still run, `reply`
    /// the field holding what the agent said.
    Idle {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        background: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply: Option<String>,
    },
}

/// One row of the event table: the first row for `event` whose `when` holds is the outcome.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookRule {
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<HookWhen>,
    pub out: HookOut,
}

/// Data-only fields used to join a provider's submit and stop notifications to one Core task.
/// The hook process hashes `prompt_field` before it crosses the Core boundary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookCorrelation {
    pub submit_event: String,
    pub stop_event: String,
    pub session_field: String,
    pub submit_key_field: String,
    pub prompt_field: String,
    pub reply_field: String,
    /// Known provider-added prompt wrapper to remove before digesting; unknown shapes fail closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_envelope: Option<String>,
}

/// A completed edit report, optionally restricted to an exact tool name in a shared event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditReport {
    pub event: String,
    pub path_field: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<HookWhen>,
}

/// How an agent kind reports through its own hooks: where its settings file is (path components
/// under the home directory), which events get a hook, and how an event's JSON maps to a state.
/// An event with no rule changes nothing. A kind with no profile has no hook installer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookProfile {
    /// The JSON settings file the hooks go into. Empty only for a kind whose hooks are delivered
    /// by a plugin file (`plugin`).
    #[serde(default)]
    pub settings: Vec<String>,
    /// How the settings file lays an entry out.
    #[serde(default, skip_serializing_if = "HookShape::is_nested")]
    pub shape: HookShape,
    /// Events in a named entry that use a matcher group rather than direct handlers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matcher_events: Vec<String>,
    /// A plugin file Seyal owns whole, for an agent that loads one instead of reading hooks from
    /// its settings: its text runs `agent hook <kind> <event>` for the events listed here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<HookPlugin>,
    pub events: Vec<HookEvent>,
    #[serde(default)]
    pub rules: Vec<HookRule>,
    /// The hook payload field that names the provider's transcript file (a path). Only a hook
    /// delivered through the pane's own report path can set it; see `agents/transcript.rs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_field: Option<String>,
    /// The provider session ID in an authenticated hook from the owning pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_field: Option<String>,
    /// Events installed only while `agent.hook_post_tool` is on (each runs a process per tool
    /// call). `None` keeps the documented default, `OPT_IN_DEFAULT`; `[]` makes none opt-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opt_in_events: Option<Vec<String>>,
    /// Additional event names that report a prompt submission without its contents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompt_submit_events: Vec<String>,
    /// Top-level typed input that a 1.0.0 helper should omit when the event does not read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_omit_field: Option<String>,
    /// Optional provider-neutral, data-only submit/stop correlation declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation: Option<HookCorrelation>,
    /// This event may report the path of a completed edit. The helper forwards only its path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<EditReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_server: Option<SharedServer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedServer {
    pub executable: String,
    pub argv: Vec<String>,
}

/// How a JSON settings file lays out a command hook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookShape {
    /// `hooks.<Event>[].hooks[]` holds `{"type":"command","command":"..."}`.
    #[default]
    Nested,
    /// `{"version":1,"hooks":{"<event>":[{"type":"command","bash":"..."}]}}`: the entry is the handler.
    Flat,
    /// Top-level named entries, with direct handler lists or declared matcher groups.
    Named,
}

impl HookShape {
    pub(crate) fn is_nested(&self) -> bool {
        *self == Self::Nested
    }

    /// The key of the handler that holds the command line.
    pub(crate) fn command_key(self) -> &'static str {
        match self {
            Self::Nested | Self::Named => "command",
            Self::Flat => "bash",
        }
    }
}

/// A plugin file for an agent that loads one: `path` is the file's components under the home
/// directory and `text` its whole content. Seyal owns the file whole: it writes it only where
/// nothing is, or over content it installed, and deletes it only while it still holds that content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookPlugin {
    pub path: Vec<String>,
    pub text: String,
}

/// The opt-in events of a profile that names none.
pub(crate) const OPT_IN_DEFAULT: &[&str] = &["PostToolUse"];

impl HookProfile {
    /// Whether `event` is installed only while `agent.hook_post_tool` is on.
    pub fn opt_in(&self, event: &str) -> bool {
        match &self.opt_in_events {
            Some(events) => events.iter().any(|e| e == event),
            None => OPT_IN_DEFAULT.contains(&event),
        }
    }
}
