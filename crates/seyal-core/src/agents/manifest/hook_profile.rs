use serde::{Deserialize, Serialize};

use super::{HookCorrelation, HookEvent, HookPlugin, HookRule, HookShape, SharedServer};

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_server: Option<SharedServer>,
}
