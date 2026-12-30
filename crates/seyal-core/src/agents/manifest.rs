//! Data-driven detection manifest (AGT-015/016/017) plus launch presets (AGT-035).
//!
//! A manifest is plain JSON, versioned, loaded from a file or inline text, and merged over the
//! built-in one per kind. A malformed or invalid manifest never replaces the active one. Rules
//! match case-insensitive substrings in the tail of the screen; everything they produce is
//! `inferred`, never a fact about the agent's own intent.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{now_ms, sha_hex};

mod active_marker;
mod cursor_detection;
pub(crate) use active_marker::ActiveMarker;
pub(crate) use cursor_detection::ComposerBlock;
pub use cursor_detection::Detection;
#[cfg(test)]
#[path = "manifest/cursor_detection_tests.rs"]
mod cursor_detection_tests;

const MAX_KINDS: usize = 64;
const MAX_RULES: usize = 64;
const MAX_STR: usize = 256;
const MAX_ARGV: usize = 16;
const MAX_HOOK_EVENTS: usize = 32;
const MAX_HOOK_RULES: usize = 64;
const MAX_HOOK_VALUES: usize = 16;

const MAX_LAST_LINE: usize = 8;
const MAX_TAIL: usize = 200;
/// The entry whose rules every kind shares.
pub const GENERIC: &str = "generic";

mod input;
mod integration_validation;
use integration_validation::{
    supports_transcript_outcome, validate_hooks, validate_legacy_hooks, validate_pane_env,
    validate_transcript,
};
mod painted_suggestion;
mod styled_selection;
pub use input::{Draft, InputProfile, cursor_line, input_line, read_draft};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    /// blocked | working | idle | failed (live composer only)
    pub state: String,
    /// Every string must appear (lower-case compare) in the tail. May be empty when `last_line`
    /// is not.
    #[serde(default)]
    pub contains: Vec<String>,
    /// The last non-blank line of the tail, trimmed, equals one of these (lower-case compare).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_line: Vec<String>,
    /// The last nonblank row contains one of these fragments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_line_contains: Vec<String>,
    #[serde(default = "tail_default")]
    pub tail: usize,
    #[serde(default = "conf_default")]
    pub confidence: String,
    /// Keys that answer a blocked prompt: only used by an explicit `agent.answer`.
    #[serde(default)]
    pub approve_keys: Vec<String>,
    #[serde(default)]
    pub deny_keys: Vec<String>,
    /// An option label in contains whose background must differ from its peers on the live row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    /// The ordered labels and style axis for menus with one option per row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_rows: Option<SelectedRows>,
    /// The rule's author opts in to unattended answers by a user rule or a grant (AGT-069). Needs
    /// `last_line`, so the prompt must be the last thing on the screen. Never defaulted on, and
    /// a rule loaded with it set needs the `approve` scope like any change of what an answer types.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// What a blocked screen match waits for. Unset means `approval`: a prompt the screen shows
    /// but nobody classified is held to the strict kind, so automatic input never answers it.
    /// Declare `input` for a question that is safe to answer with text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<HookWait>,
    /// Where a background count belongs relative to the verified composer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_row: Option<BackgroundRow>,
    /// Optional user-facing reason for a blocked screen. Errors use the observed banner text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundRow {
    /// A signed physical row offset from the composer. Zero is the last nonblank row.
    pub offset: i8,
    pub before: String,
    pub after: String,
    /// Other full suffixes observed on the same status row, such as plural or clipped text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternate_after: Vec<String>,
    /// Match a status label between a literal row prefix and suffix instead of a positive count.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub text: bool,
}

impl Rule {
    /// Digest of everything that decides what the rule matches and types; a user rule or grant is
    /// bound to it, so a redefined rule of the same id stops being covered.
    pub fn digest(&self) -> String {
        let mut j = serde_json::json!([
            self.id,
            self.state,
            self.contains,
            self.last_line,
            self.tail,
            self.approve_keys,
            self.deny_keys,
            self.auto
        ]);
        // Only a declared kind other than the default is part of the digest. Unset already means
        // `approval`, so naming it changes nothing a grant covers and keeps the digest an
        // existing grant is bound to; declaring `input` is a change of what automatic input may
        // type, so it gives the rule a new digest and ends every grant bound to the old one.
        if let Some(w) = self.wait
            && w != HookWait::Approval
            && let Some(a) = j.as_array_mut()
        {
            a.push(serde_json::json!(w));
        }
        if let Some(selected) = &self.selected
            && let Some(fields) = j.as_array_mut()
        {
            fields.push(serde_json::json!({"selected": selected, "rows": self.selected_rows}));
        }
        if !self.last_line_contains.is_empty()
            && let Some(fields) = j.as_array_mut()
        {
            fields.push(serde_json::json!({"last_line_contains": self.last_line_contains}));
        }
        sha_hex(&[&j.to_string()])[..16].to_string()
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectedRows {
    pub options: Vec<String>,
    pub style: SelectionAxis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SelectionAxis {
    Bold,
    Foreground,
    Background,
}

fn tail_default() -> usize {
    25
}
fn conf_default() -> String {
    "medium".into()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Perm {
    pub name: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Ordered compatibility forms with the same approval guarantees as args.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verified_fallbacks: Vec<Vec<String>>,
    /// Lowers or removes approval prompts. Needs explicit confirmation to select.
    #[serde(default)]
    pub weakens: bool,
    /// One line on what the mode lets the agent do, shown under the choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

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
    /// Optional provider-neutral, data-only submit/stop correlation declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation: Option<HookCorrelation>,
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

/// How the older installer (`integration.hook_install`) writes a kind's hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyMechanism {
    /// Entries under the `hooks` key of a JSON settings file, one per event.
    Json,
    /// One top-level `notify` entry in a TOML config; `events` holds exactly one row.
    TomlNotify,
}

/// The older installer's data for a kind: the mechanism, the `[event, state]` rows it installs
/// and, for JSON, event names an earlier version installed that are removed and never added.
/// A kind without it has no older installer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyHooks {
    pub mechanism: LegacyMechanism,
    pub events: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<String>,
}

/// Which lines of a provider transcript are assistant messages: the value at `path` (object
/// keys, outermost first) equals `equals`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSelect {
    pub path: Vec<String>,
    pub equals: String,
}

/// Where the text of a selected line is: the value at `path` is either a string or a list of
/// items; an item whose `type` is one of `item_types` contributes its string `field`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptText {
    pub path: Vec<String>,
    pub item_types: Vec<String>,
    pub field: String,
}

/// Optional exact turn identity carried on transcript lines. A reply can be inferred only when
/// the line's provider session and turn key equal an independently accepted HookJoin identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptReplyProfile {
    pub session_path: Vec<String>,
    pub turn_path: Vec<String>,
}

/// A transcript outcome linked to its provider settlement hook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptOutcomeProfile {
    pub event: String,
    pub anchor_field: String,
    pub record: TranscriptSelect,
    /// A newer turn-start record makes the preceding outcome obsolete.
    pub started: TranscriptSelect,
    pub anchor_id: Vec<String>,
    pub anchor_parent: Vec<String>,
    pub answer_id: Vec<String>,
    pub turn_id: Vec<String>,
    pub reason: Vec<String>,
    pub completed: String,
    pub failed: Vec<String>,
    pub completed_when: TranscriptSelect,
}

/// How `thread.transcript` reads a provider file or invokes a provider export on demand.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptProfile {
    /// Allowed directories for a file source. `~` is the home directory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
    /// Export argv ending with the bound provider session as one argument.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// JSON document path to its messages. Absent selects JSONL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messages_path: Option<Vec<String>>,
    /// Identity in the document or first JSONL record. Files without it use their basename.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_path: Option<Vec<String>>,
    /// Exact path relative to a file root, with a whole `{session}` directory component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_file: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TranscriptOutcomeProfile>,
    pub select: TranscriptSelect,
    pub text: TranscriptText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<TranscriptReplyProfile>,
}

/// Where a kind reads instructions: `skill_dir` (a folder holding `SKILL.md`) or `managed_block`
/// (a marked block inside a file). `path` is relative to the user's home directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instructions {
    pub mode: String,
    pub path: Vec<String>,
    /// Set by whoever checked this placement against the real agent. Built-in entries leave it
    /// unset: they are the profile's declaration, not a verified layout.
    #[serde(default)]
    pub verified: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct KindManifest {
    /// Process basenames that identify this agent in the process tree.
    #[serde(default)]
    pub process_names: Vec<String>,
    /// Interpreter scripts known to launch this kind's native executable directly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hook_launcher_scripts: Vec<String>,
    /// Environment marker set on a child when the CLI re-executes the identical script invocation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook_relaunch_env: Option<String>,
    /// Standalone glyphs that mark a resting OSC title.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resting_title_marks: Vec<char>,
    /// Any of these on screen supports the process-name match.
    #[serde(default)]
    pub identify: Vec<String>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Shared `generic` rules this kind does not use, by `id` (`"*"`: none of them). A rule of its
    /// own with a shared rule's `id` replaces that rule for this kind. In a loaded `generic` entry
    /// it removes active shared rules before the entry's own are merged in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drop_rules: Vec<String>,
    /// Supported adapter for queued replies while busy.
    #[serde(default)]
    pub queue: bool,
    #[serde(default)]
    pub command: Vec<String>,
    /// Launch argv prefix that resumes a provider conversation; the conversation id is appended
    /// as the last argument. Empty means this kind has no verified resume form (never guessed).
    #[serde(default)]
    pub resume: Vec<String>,
    /// Optional global flag added for a resolved executable that documents it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_server_flag: Option<String>,
    /// Arguments (after the program) that list this agent's registered MCP servers. Empty means
    /// Seyal does not register itself with this kind.
    #[serde(default)]
    pub mcp_list: Vec<String>,
    /// Arguments (after the program) that register an MCP server; `{name}` is the server name and
    /// the last argument separates the server's own command, which is appended.
    #[serde(default)]
    pub mcp_add: Vec<String>,
    /// Arguments (after the program) that unregister an MCP server; `{name}`, the whole of exactly
    /// one argument, is the server name.
    #[serde(default)]
    pub mcp_remove: Vec<String>,
    /// File-based removal when the CLI has no removal command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_remove_config: Option<McpRemoveConfig>,
    /// Evidence required to remove an entry whose list header omits its command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_ownership: Option<McpOwnership>,
    /// Human instructions for removing the entry when the CLI has no removal form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_manual_remove: Option<String>,
    /// `NAME=value` variables every new pane gets while this profile is active, because a person
    /// can type this agent's name in any shell. Merged with `terminal.pane_env`, which wins on a
    /// clash. Names are checked by [`crate::childenv::parse_env_entry`] and the safety floor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pane_env: Vec<String>,
    /// Keep this kind out of `agent.presets` (it only has a launch command, no preset options).
    #[serde(default)]
    pub hide_presets: bool,
    /// Position in listings such as `integration.inventory`; 0 sorts last, ties by name.
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub model_args: Vec<String>,
    #[serde(default)]
    pub effort_args: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<Perm>,
    #[serde(default)]
    pub default_permission: Option<String>,
    /// How this kind's hooks are installed and read; `None` means no hook installer for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hooks: Option<HookProfile>,
    /// How the older `integration.hook_install` installs this kind's hooks; `None` means it does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_hooks: Option<LegacyHooks>,
    /// Explicit opt-in to the private cooperative screen-reply frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_reply: Option<ScreenReplyProfile>,
    /// Where this kind's transcript may be read from and which lines are assistant text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<TranscriptProfile>,
    /// Where this kind reads instructions, for placing the orchestration guide; `None` means
    /// Seyal does not place it (`agent.guide` and `seyalctl skill --short` still print it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<Instructions>,
    /// Where this kind's input line is and what on it is a hint, not a person's draft. Fields it
    /// leaves empty come from the shared `generic` entry, then from the built-in defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<InputProfile>,
    /// What the profile this entry came from declares and the engine only stores (`profile.rs`);
    /// `None` for an entry written as JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<super::profile::ProfileMeta>,
}

/// A registration written as a local command in a JSON or JSONC user configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpRemoveConfig {
    /// Directory components relative to the user's XDG configuration root.
    pub directory: Vec<String>,
    /// Candidate filenames in the same order the provider's registration command uses.
    pub files: Vec<String>,
    /// Object keys leading to the server table.
    pub servers: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum McpOwnership {
    IndentedCommand { scope_suffix: String },
    UserConfig {
        home_override: String,
        home_directory: String,
        file: String,
        servers: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenReplyProfile {
    pub protocol: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    #[serde(default)]
    pub kinds: HashMap<String, KindManifest>,
    #[serde(default)]
    pub wrappers: Vec<String>,
    /// Program names that run a script (`node`, `python3`): the script, not the interpreter, names
    /// the agent (`identify.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interpreters: Vec<String>,
    /// Launchers that fetch and run a named package (`npx`, `uv run`): the package names the agent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launchers: Vec<String>,
}

impl Manifest {
    /// The built-in manifest: the bundled agent profiles (`profile.rs`), one TOML file per kind.
    pub fn builtin() -> Manifest {
        static BUILTIN: std::sync::LazyLock<Manifest> =
            std::sync::LazyLock::new(super::profile::bundled);
        BUILTIN.clone()
    }

    /// The input profile for `kind`: its own over the shared one over the built-in defaults.
    pub fn input_for(&self, kind: &str) -> InputProfile {
        let shared = self
            .kinds
            .get(GENERIC)
            .and_then(|g| g.input.as_ref())
            .map_or_else(super::profile::stock_generic_input, |g| {
                g.over(&super::profile::stock_generic_input())
            });
        self.kinds
            .get(kind)
            .and_then(|k| k.input.as_ref())
            .map_or(shared.clone(), |k| k.over(&shared))
    }

    /// Require an explicit kind opt-in and a working rule before ignoring other screen activity.
    pub(crate) fn settles_on_composer(&self, kind: &str) -> bool {
        self.kinds
            .get(kind)
            .and_then(|kind| kind.input.as_ref())
            .and_then(|input| input.rendered_cursor.as_ref())
            .is_some_and(|spec| spec.settle_on_composer)
            && self
                .rules_for(kind)
                .any(|(_, rule)| rule.state == "working")
    }

    /// The rules that read `kind`'s screen, in order, each with where it comes from: the kind's
    /// own (`"kind"`), then each shared rule it neither replaces (an own rule with that `id`) nor
    /// drops (`drop_rules`, `"*"` for all). A kind with no entry reads the shared rules alone.
    pub fn rules_for<'a>(
        &'a self,
        kind: &str,
    ) -> impl Iterator<Item = (&'static str, &'a Rule)> + 'a {
        let own = self.kinds.get(kind);
        let own_rules: &'a [Rule] = own.map_or(&[], |k| k.rules.as_slice());
        let drops: &'a [String] = own.map_or(&[], |k| k.drop_rules.as_slice());
        let all = drops.iter().any(|d| d == "*");
        let shared = self.kinds.get(GENERIC).filter(|_| kind != GENERIC && !all);
        own_rules.iter().map(|r| ("kind", r)).chain(
            shared
                .into_iter()
                .flat_map(|g| g.rules.iter())
                .filter(move |r| !drops.contains(&r.id) && !own_rules.iter().any(|o| o.id == r.id))
                .map(|r| ("generic", r)),
        )
    }

    /// Validates a parsed manifest (sizes, states, shapes).
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("unsupported manifest version {}", self.version));
        }
        if self.kinds.len() > MAX_KINDS {
            return Err("too many kinds".into());
        }
        let s = |x: &str, what: &str| {
            if x.len() > MAX_STR || x.chars().any(|c| c.is_control()) {
                Err(format!("bad {what}"))
            } else {
                Ok(())
            }
        };
        for wrapper in self
            .wrappers
            .iter()
            .chain(&self.interpreters)
            .chain(&self.launchers)
        {
            s(wrapper, "wrapper")?;
        }
        if self.interpreters.len() > MAX_KINDS || self.launchers.len() > MAX_KINDS {
            return Err("too many interpreters or launchers".into());
        }
        for (k, m) in &self.kinds {
            if !crate::agent::valid_name(k) {
                return Err(format!("bad kind name {k}"));
            }
            // Keep the v1 budget for customer rules independently of the inherited defaults.
            let rule_count = if k == GENERIC && m.rules.len() > MAX_RULES {
                let stock = super::profile::stock_generic_rules();
                if m.rules.len() > MAX_RULES + stock.len() {
                    return Err(format!("{k}: too many rules"));
                }
                m.rules.iter().filter(|rule| !stock.contains(rule)).count()
            } else {
                m.rules.len()
            };
            if rule_count > MAX_RULES {
                return Err(format!("{k}: too many rules"));
            }
            if m.drop_rules.len() > MAX_RULES {
                return Err(format!("{k}: too many drop_rules"));
            }
            for d in &m.drop_rules {
                if d.is_empty() {
                    return Err(format!("{k}: drop_rules ids must be non-empty"));
                }
                s(d, "drop_rules id")?;
            }
            if m.hook_launcher_scripts.len() > 16
                || m.hook_launcher_scripts.iter().any(|script| {
                    script.is_empty()
                        || script.len() > 80
                        || !script
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
                })
            {
                return Err(format!("{k}: invalid hook launcher script basenames"));
            }
            if m.hook_relaunch_env.as_ref().is_some_and(|name| {
                name.is_empty()
                    || name.len() > 80
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
            }) {
                return Err(format!("{k}: invalid hook relaunch environment marker"));
            }
            if m.resting_title_marks.len() > 16
                || m.resting_title_marks
                    .iter()
                    .any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(format!("{k}: invalid resting title marks"));
            }
            for x in m
                .process_names
                .iter()
                .chain(&m.identify)
                .chain(&m.command)
                .chain(&m.resume)
                .chain(&m.mcp_list)
                .chain(&m.mcp_add)
                .chain(&m.mcp_remove)
            {
                s(x, "string")?;
            }
            if m.command.len() > MAX_ARGV
                || m.resume.len() > MAX_ARGV
                || m.mcp_list.len() > MAX_ARGV
                || m.mcp_add.len() > MAX_ARGV
                || m.mcp_remove.len() > MAX_ARGV
            {
                return Err(format!(
                    "{k}: command, resume and mcp arguments take at most {MAX_ARGV} each"
                ));
            }
            if !m.mcp_add.is_empty() && (m.command.is_empty() || m.mcp_list.is_empty()) {
                return Err(format!("{k}: mcp_add needs a command and mcp_list"));
            }
            if let Some(hint) = &m.mcp_manual_remove {
                s(hint, "MCP removal instructions")?;
                if hint.trim().is_empty() {
                    return Err(format!("{k}: empty MCP removal instructions"));
                }
            }
            if !m.mcp_remove.is_empty() {
                if m.command.is_empty() || m.mcp_list.is_empty() {
                    return Err(format!("{k}: mcp_remove needs a command and mcp_list"));
                }
                if m.mcp_remove.iter().filter(|a| *a == "{name}").count() != 1 {
                    return Err(format!(
                        "{k}: mcp_remove needs exactly one {{name}} argument"
                    ));
                }
            }
            if let Some(ownership) = &m.mcp_ownership {
                let component = |value: &str| {
                    !value.is_empty()
                        && value.len() <= 64
                        && value != "."
                        && value != ".."
                        && value
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                };
                if m.mcp_add.is_empty()
                    || m.mcp_remove.is_empty()
                    || matches!(ownership, McpOwnership::IndentedCommand { scope_suffix }
                        if scope_suffix.trim().is_empty() || scope_suffix.len() > 64
                            || scope_suffix.chars().any(char::is_control))
                    || matches!(ownership, McpOwnership::UserConfig {
                        home_override, home_directory, file, servers
                    } if ![home_override, home_directory, file, servers]
                        .into_iter().all(|value| component(value)))
                {
                    return Err(format!("{k}: invalid MCP ownership evidence"));
                }
            }
            if let Some(config) = &m.mcp_remove_config {
                let component = |part: &String| {
                    !part.is_empty()
                        && part.len() <= 64
                        && part != "."
                        && part != ".."
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                };
                if m.mcp_add.is_empty()
                    || !m.mcp_remove.is_empty()
                    || [&config.directory, &config.files, &config.servers]
                        .iter()
                        .any(|parts| {
                            parts.is_empty() || parts.len() > 4 || !parts.iter().all(component)
                        })
                    || config
                        .files
                        .iter()
                        .any(|name| !name.ends_with(".json") && !name.ends_with(".jsonc"))
                {
                    return Err(format!("{k}: invalid MCP configuration removal recipe"));
                }
            }
            if m.resume.iter().any(|a| a.contains("{}")) {
                return Err(format!(
                    "{k}: resume is a prefix; the id is appended, no {{}}"
                ));
            }
            if let Some(input) = &m.input {
                input.validate().map_err(|e| format!("{k}: {e}"))?;
            }
            for rule in &m.rules {
                s(&rule.id, "rule id")?;
                if !matches!(
                    rule.state.as_str(),
                    "blocked" | "working" | "idle" | "failed"
                ) {
                    return Err(format!(
                        "{k}/{}: state must be blocked|working|idle|failed",
                        rule.id
                    ));
                }
                if let Some(detail) = &rule.detail {
                    s(detail, "screen wait detail")?;
                    if rule.state != "blocked" || detail.trim().is_empty() {
                        return Err(format!("{k}/{}: detail is for blocked rules", rule.id));
                    }
                }
                if let Some(row) = &rule.background_row {
                    s(&row.before, "background row prefix")?;
                    if rule.wait != Some(HookWait::Background)
                        || row.offset.unsigned_abs() > 8
                        || row.alternate_after.len() > 7
                        || (row.text && row.before.trim().is_empty())
                        || std::iter::once(&row.after)
                            .chain(&row.alternate_after)
                            .any(|suffix| {
                                suffix.trim().is_empty()
                                    || s(suffix, "background row suffix").is_err()
                            })
                    {
                        return Err(format!("{k}/{}: bad background row", rule.id));
                    }
                }
                if let Some(rows) = &rule.selected_rows {
                    let mut labels = std::collections::HashSet::new();
                    if !(2..=8).contains(&rows.options.len())
                        || rows.options.iter().any(|option| {
                            option.is_empty()
                                || option.trim() != option
                                || s(option, "option text").is_err()
                                || !rule.contains.contains(option)
                                || !labels.insert(option.to_lowercase())
                        })
                        || !rule
                            .selected
                            .as_ref()
                            .is_some_and(|selected| rows.options.contains(selected))
                    {
                        return Err(format!(
                            "{k}/{}: selected_rows needs distinct options from contains, including selected",
                            rule.id
                        ));
                    }
                }
                if let Some(selected) = &rule.selected {
                    s(selected, "selected option")?;
                    if rule.state != "blocked"
                        || !matches!(rule.wait, None | Some(HookWait::Approval))
                        || rule.auto
                        || rule.approve_keys.len() > 1
                        || rule.deny_keys.len() > 1
                        || selected.trim().is_empty()
                        || selected.trim() != selected
                        || (rule.selected_rows.is_none()
                            && styled_selection::option_group(&rule.contains, selected).is_none())
                    {
                        return Err(format!(
                            "{k}/{}: selected needs an option group in contains and only single-key manual choices",
                            rule.id
                        ));
                    }
                }
                match rule.wait {
                    Some(HookWait::Background) if rule.state != "idle" => {
                        return Err(format!(
                            "{k}/{}: background wait needs an idle rule",
                            rule.id
                        ));
                    }
                    Some(HookWait::Approval | HookWait::Input) if rule.state != "blocked" => {
                        return Err(format!(
                            "{k}/{}: approval or input wait needs a blocked rule",
                            rule.id
                        ));
                    }
                    _ => {}
                }
                if rule.state == "failed"
                    && (rule.contains.is_empty()
                        || rule.wait.is_some()
                        || !rule.approve_keys.is_empty()
                        || !rule.deny_keys.is_empty())
                {
                    return Err(format!(
                        "{k}/{}: failed rules need a banner match without answer keys or wait",
                        rule.id
                    ));
                }
                if rule.contains.is_empty() && rule.last_line.is_empty() {
                    return Err(format!("{k}/{}: give contains, last_line or both", rule.id));
                }
                if rule.auto && (rule.last_line.is_empty() || rule.state != "blocked") {
                    return Err(format!(
                        "{k}/{}: auto is for blocked rules anchored with last_line",
                        rule.id
                    ));
                }
                if rule.contains.iter().any(|c| c.is_empty()) {
                    return Err(format!("{k}/{}: contains must be non-empty", rule.id));
                }
                if rule.last_line.len() > MAX_LAST_LINE
                    || rule.last_line.iter().any(|l| l.is_empty() || l.trim() != l)
                    || rule.last_line_contains.len() > MAX_LAST_LINE
                    || rule.last_line_contains.iter().any(|l| l.is_empty() || l.trim() != l)
                {
                    return Err(format!(
                        "{k}/{}: last_line takes up to {MAX_LAST_LINE} trimmed, non-empty lines",
                        rule.id
                    ));
                }
                if rule.tail == 0 || rule.tail > MAX_TAIL {
                    return Err(format!("{k}/{}: tail must be 1..={MAX_TAIL}", rule.id));
                }
                for c in rule
                    .contains
                    .iter()
                    .chain(&rule.last_line)
                    .chain(&rule.last_line_contains)
                    .chain(&rule.approve_keys)
                    .chain(&rule.deny_keys)
                {
                    s(c, "rule string")?;
                }
                if rule.approve_keys.len() > 8 || rule.deny_keys.len() > 8 {
                    return Err(format!("{k}/{}: too many keys", rule.id));
                }
            }
            for p in &m.permissions {
                s(&p.name, "permission")?;
                if p.verified_fallbacks.len() > 4
                    || p.verified_fallbacks
                        .iter()
                        .any(|v| v.is_empty() || v.len() > 8)
                {
                    return Err(format!("{k}: invalid permission fallback arguments"));
                }
                for a in p.args.iter().chain(p.verified_fallbacks.iter().flatten()) {
                    s(a, "permission arg")?;
                }
            }
            if let Some(flag) = &m.private_server_flag
                && (flag.len() > 64
                    || !flag.strip_prefix("--").is_some_and(|s| {
                        !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    }))
            {
                return Err(format!(
                    "{k}: private_server_flag must be a single long option"
                ));
            }
            if let Some(e) = validate_pane_env(k, &m.pane_env) {
                return Err(e);
            }
            if let Some(e) = m.hooks.as_ref().and_then(|h| validate_hooks(k, h)) {
                return Err(e);
            }
            if let Some(e) = m
                .legacy_hooks
                .as_ref()
                .and_then(|l| validate_legacy_hooks(k, l))
            {
                return Err(e);
            }
            if let Some(e) = m
                .transcript
                .as_ref()
                .and_then(|t| validate_transcript(k, &m.command, m.hooks.as_ref(), t))
            {
                return Err(e);
            }
            if let Some(profile) = &m.screen_reply
                && (profile.protocol != "seyal-frame-v1" || m.command.is_empty())
            {
                return Err(format!(
                    "{k}: screen_reply needs a declared seyal-frame-v1 protocol and launch command"
                ));
            }
            if let Some(i) = &m.instructions {
                let plain_part = |x: &String| {
                    !x.is_empty()
                        && x.len() <= 64
                        && x != ".."
                        && x != "."
                        && !x.contains(['/', '\\'])
                        && !x.chars().any(|c| c.is_control())
                };
                if !matches!(i.mode.as_str(), "skill_dir" | "managed_block")
                    || i.path.is_empty()
                    || i.path.len() > 6
                    || !i.path.iter().all(plain_part)
                {
                    return Err(format!(
                        "bad instructions for {k}: mode skill_dir|managed_block and a path of plain names under home"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// A name that is safe in a settings file and a shell word: letters, digits and `_`, plus `-`
/// when `dashes` (event names; payload field names take none).
fn plain(x: &str, dashes: bool) -> bool {
    !x.is_empty()
        && x.len() <= 64
        && x.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || (dashes && c == '-'))
}

/// A hook event name: at most 64 of letters, digits, `_`, `-` and `.`, so it is one shell word
/// and is never expanded (`session.execution.started`, `agent_settled`).
fn event_name(x: &str) -> bool {
    !x.is_empty()
        && x.len() <= 64
        && x.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// A payload field a rule reads: a plain name or a dotted path of at most
/// [`crate::hooks::MAX_PATH_DEPTH`] plain names through objects (`error.message`).
fn field_path(x: &str) -> bool {
    x.len() <= 64
        && x.split('.').count() <= crate::hooks::MAX_PATH_DEPTH
        && x.split('.').all(|part| plain(part, false))
}

/// Whether `v` may be one of a hooks `when`'s `values`: at most 256 bytes and no control
/// character. A payload value that is not can never select a rule; the hook process relies on
/// this when it must leave a compared field out of a report.
pub(crate) fn when_value_ok(v: &str) -> bool {
    v.len() <= MAX_STR && !v.chars().any(|c| c.is_control())
}

#[derive(Clone)]
pub struct Loaded {
    pub manifest: Manifest,
    pub source: String,
    pub sha256: String,
    pub loaded_ms: u64,
}

/// Whether an incoming kind entry names a capability field (`kind`, `field`).
type Named = Box<dyn Fn(&str, &str) -> bool>;

pub struct Store {
    pub active: Loaded,
    pub(crate) active_marker: ActiveMarker,
    pub history: Vec<Loaded>,
    /// TOML profiles loaded through the action, kept across restarts (`profile_store.rs`).
    pub persisted: super::profile_store::Persisted,
    /// Startup files and saved loads that were not accepted, with why.
    pub problems: Vec<String>,
}

/// Why manifest text was not read: it is neither JSON nor an acceptable profile.
#[derive(Debug)]
pub enum IncomingError {
    Json(serde_json::Error),
    Profile(super::profile::ProfileError),
}

impl std::fmt::Display for IncomingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(e) => e.fmt(f),
            Self::Profile(e) => e.fmt(f),
        }
    }
}

impl Default for Store {
    fn default() -> Self {
        let m = Manifest::builtin();
        let sha = sha_hex(&[&serde_json::to_string(&m).unwrap_or_default()]);
        Store {
            active_marker: ActiveMarker::fresh(),
            active: Loaded {
                manifest: m,
                source: "builtin".into(),
                sha256: sha,
                loaded_ms: now_ms(),
            },
            history: vec![],
            persisted: Default::default(),
            problems: vec![],
        }
    }
}

/// True when the entries run, install or read differently.
fn exec_differs(a: &KindManifest, b: &KindManifest) -> bool {
    let perms = |k: &KindManifest| {
        k.permissions
            .iter()
            .map(|p| {
                (
                    p.name.clone(),
                    p.args.clone(),
                    p.verified_fallbacks.clone(),
                    p.weakens,
                )
            })
            .collect::<Vec<_>>()
    };
    a.command != b.command
        || a.resume != b.resume
        || a.private_server_flag != b.private_server_flag
        || a.model_args != b.model_args
        || a.effort_args != b.effort_args
        || a.mcp_list != b.mcp_list
        || a.mcp_add != b.mcp_add
        || a.mcp_remove != b.mcp_remove
        || a.mcp_remove_config != b.mcp_remove_config
        || a.mcp_ownership != b.mcp_ownership
        || a.pane_env != b.pane_env
        || a.default_permission != b.default_permission
        || perms(a) != perms(b)
        || a.hooks != b.hooks
        || a.legacy_hooks != b.legacy_hooks
        || a.transcript != b.transcript
        || a.screen_reply != b.screen_reply
        || a.instructions != b.instructions
}

/// Kinds in `next` that would run, install or read differently from `current`; a kind `current`
/// lacks is compared with an empty entry.
fn exec_changed(current: &Manifest, next: &HashMap<String, KindManifest>) -> Vec<String> {
    let none = KindManifest::default();
    let mut out: Vec<String> = next
        .iter()
        .filter(|(k, new)| exec_differs(current.kinds.get(*k).unwrap_or(&none), new))
        .map(|(k, _)| k.clone())
        .collect();
    out.sort();
    out
}

/// Explicit rules retain priority within each state. Shared rules they replace or drop are
/// omitted, and the remaining defaults follow them.
fn merge_rules(active: &[Rule], incoming: &[Rule], drop: &[String]) -> Vec<Rule> {
    let mut out = incoming.to_vec();
    if !drop.iter().any(|id| id == "*") {
        out.extend(
            active
                .iter()
                .filter(|rule| {
                    !drop.contains(&rule.id) && !incoming.iter().any(|new| new.id == rule.id)
                })
                .cloned(),
        );
    }
    out
}

/// Whether `after` answers prompts of `kind` in a way `before` does not: with other keys, or the
/// same keys on another screen or ahead of a rule that came first. A person who picks deny would
/// send whatever the first matching rule holds.
fn answers_differ(before: &Manifest, after: &Manifest, kind: &str) -> bool {
    let answering = |m: &Manifest| -> Vec<Rule> {
        m.rules_for(kind)
            .filter(|(_, r)| !(r.approve_keys.is_empty() && r.deny_keys.is_empty()))
            .map(|(_, r)| r.clone())
            .collect()
    };
    let mut old = answering(before).into_iter();
    answering(after).iter().any(|new| {
        !old.any(|r| {
            r.state == new.state
                && r.contains == new.contains
                && r.last_line == new.last_line
                && r.last_line_contains == new.last_line_contains
                && r.tail == new.tail
                && r.selected == new.selected
                && r.selected_rows == new.selected_rows
                && r.approve_keys == new.approve_keys
                && r.deny_keys == new.deny_keys
                && r.auto == new.auto
        })
    })
}

/// Losing an effective blocked rule can let automation type into an approval prompt, and a weaker
/// input profile can let it type over a person's draft. Compare both
/// manifests' kinds because removing an entry can also remove its own blocked rules. A change of
/// what an answer types counts as well.
fn weakened_blocking(before: &Manifest, after: &Manifest) -> Vec<String> {
    let mut kinds: Vec<_> = before.kinds.keys().chain(after.kinds.keys()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    kinds
        .into_iter()
        .filter(|kind| {
            if answers_differ(before, after, kind) {
                return true;
            }
            if after.settles_on_composer(kind)
                && (!before.settles_on_composer(kind)
                    || before
                        .rules_for(kind)
                        .filter(|(_, rule)| rule.state == "working")
                        .any(|(_, old)| !after.rules_for(kind).any(|(_, new)| new == old)))
            {
                return true;
            }
            // Fewer marks or borders, or a new placeholder, hides a person's draft from the guard.
            let (was, now) = (before.input_for(kind), after.input_for(kind));
            let boxed = |profile: &InputProfile| {
                profile.rendered_cursor.as_ref()?.boxed.as_ref()
                    .map(|frame| (frame.faint_hint, frame.resting_rail_fill))
            };
            let (old_hint, old_fill) = boxed(&was).unwrap_or_default();
            let (new_hint, new_fill) = boxed(&now).unwrap_or_default();
            if (new_hint && !old_hint) || new_fill < old_fill
                || (was.working_frame.is_some() && was.working_frame != now.working_frame)
                || was.marks.iter().any(|m| !now.marks.contains(m))
                || was.borders.iter().any(|b| !now.borders.contains(b))
                || (now.styled.is_some() && now.styled != was.styled)
                || (now.painted_suggestion.is_some()
                    && now.painted_suggestion != was.painted_suggestion)
                || now
                    .placeholders
                    .iter()
                    .any(|p| !was.placeholders.contains(p))
            {
                return true;
            }
            let next: Vec<_> = after
                .rules_for(kind)
                .filter(|(_, rule)| rule.state == "blocked")
                .collect();
            before
                .rules_for(kind)
                .filter(|(_, rule)| rule.state == "blocked")
                .any(|(_, old)| {
                    !next.iter().any(|(_, new)| {
                        old.id == new.id
                            && old.contains == new.contains
                            && old.last_line == new.last_line
                            && old.last_line_contains == new.last_line_contains
                            && old.tail == new.tail
                    })
                })
        })
        .cloned()
        .collect()
}

/// The capability fields added after the first manifest release. An entry that omits one keeps
/// what the kind already has; an entry that names it (an empty list, `null`) replaces it.
const CAPABILITY_FIELDS: [&str; 10] = [
    "resume",
    "pane_env",
    "mcp_list",
    "mcp_ownership",
    "mcp_add",
    "mcp_remove",
    "hooks",
    "legacy_hooks",
    "transcript",
    "screen_reply",
];

impl Store {
    /// Parses `text` and, for each built-in kind it overrides, keeps the active entry's capability
    /// fields (resume, MCP registration, hook profiles, transcript) that the text leaves out. A
    /// manifest written before they existed would otherwise replace the whole record and silently
    /// drop them after an upgrade. A field the text does name, even emptied, is taken as written.
    /// MCP registration is kept only for an entry that has a launch command, which it needs.
    fn parse_incoming(&self, text: &str) -> Result<Manifest, IncomingError> {
        // JSON is a manifest; anything else must be one TOML agent profile (`profile.rs`).
        let (mut incoming, named): (Manifest, Named) = if text.trim_start().starts_with('{') {
            let incoming: Manifest = serde_json::from_str(text).map_err(IncomingError::Json)?;
            let raw: Value = serde_json::from_str(text).map_err(IncomingError::Json)?;
            (
                incoming,
                Box::new(move |name, field| raw["kinds"][name].get(field).is_some()),
            )
        } else {
            let p = super::profile::parse(text).map_err(IncomingError::Profile)?;
            let n = p.named;
            let incoming = Manifest {
                version: 1,
                kinds: HashMap::from([(p.id, p.kind)]),
                wrappers: p.wrappers,
                interpreters: p.interpreters,
                launchers: p.launchers,
            };
            (
                incoming,
                Box::new(move |_, field| match field {
                    "resume" => n.resume,
                    "pane_env" => n.pane_env,
                    "mcp_list" | "mcp_add" | "mcp_manual_remove" | "mcp_ownership" => n.mcp,
                    // Tracked apart: an `[mcp]` table written before `remove` keeps it.
                    "mcp_remove" | "mcp_remove_config" => n.mcp_remove,
                    "hooks" => n.hooks,
                    "legacy_hooks" => n.legacy_hooks,
                    "transcript" => n.transcript,
                    "screen_reply" => n.screen_reply,
                    _ => false,
                }),
            )
        };
        let stock = Manifest::builtin();
        for (name, kind) in incoming.kinds.iter_mut() {
            let Some(active) = stock
                .kinds
                .contains_key(name)
                .then(|| self.active.manifest.kinds.get(name))
                .flatten()
            else {
                continue;
            };
            let named = |field: &str| named(name.as_str(), field);
            let [
                resume,
                pane_env,
                mcp_list,
                mcp_ownership,
                mcp_add,
                mcp_remove,
                hooks,
                legacy_hooks,
                transcript,
                screen_reply,
            ] = CAPABILITY_FIELDS;
            if !named(resume) {
                kind.resume = active.resume.clone();
            }
            if !named(pane_env) {
                kind.pane_env = active.pane_env.clone();
            }
            if !kind.command.is_empty() {
                if !named(mcp_list) {
                    kind.mcp_list = active.mcp_list.clone();
                }
                if !named(mcp_add) {
                    kind.mcp_add = active.mcp_add.clone();
                }
                if !named("mcp_manual_remove") {
                    kind.mcp_manual_remove = active.mcp_manual_remove.clone();
                }
                // An entry that emptied its listing opted out; a remove form needs the listing.
                if !named(mcp_remove) && !named("mcp_remove_config") && !kind.mcp_list.is_empty() {
                    kind.mcp_remove = active.mcp_remove.clone();
                    if kind.command.first() == active.command.first()
                        && kind.mcp_add == active.mcp_add
                    {
                        kind.mcp_remove_config = active.mcp_remove_config.clone();
                    }
                }
                if !named(mcp_ownership)
                    && kind.command.first() == active.command.first()
                    && kind.mcp_add == active.mcp_add
                    && kind.mcp_list == active.mcp_list
                    && kind.mcp_remove == active.mcp_remove
                {
                    kind.mcp_ownership = active.mcp_ownership.clone();
                }
            }
            if !named(hooks) {
                kind.hooks = active.hooks.clone();
            }
            if !named(legacy_hooks) {
                kind.legacy_hooks = active.legacy_hooks.clone();
            }
            if !named(transcript) {
                kind.transcript = active.transcript.clone().filter(|profile| {
                    profile.command.is_empty() || profile.command.first() == kind.command.first()
                });
                if let Some(transcript) = &mut kind.transcript
                    && let Some(outcome) = &transcript.outcome
                    && !supports_transcript_outcome(kind.hooks.as_ref(), outcome)
                {
                    transcript.outcome = None;
                    if kind
                        .hooks
                        .as_ref()
                        .is_none_or(|hooks| hooks.session_field.is_none())
                    {
                        transcript.session_path = None;
                    }
                }
            }
            if !named(screen_reply) {
                kind.screen_reply = active.screen_reply.clone();
            }
            if name == GENERIC {
                kind.rules = merge_rules(&active.rules, &kind.rules, &kind.drop_rules);
            }
        }
        Ok(incoming)
    }

    /// Kinds whose incoming entry would change what Seyal runs for them, installs for them or reads
    /// for them: a launch field (command, resume form, model/effort/permission arguments), the MCP
    /// registration forms, the `hooks` and `legacy_hooks` profiles or the `transcript` profile,
    /// compared with the active entry, or, for a kind not yet in the manifest, with an empty one
    /// (so a new kind that declares any of them counts). Screen-rule and detection-only fields do
    /// not count. A manifest that does not parse yields no names here; `load` reports that error.
    pub fn exec_changes(&self, text: &str) -> Vec<String> {
        let Ok(incoming) = self.parse_incoming(text) else {
            return Vec::new();
        };
        exec_changed(&self.active.manifest, &incoming.kinds)
    }

    /// Kinds `rollback` would change in the same sense: the previous manifest compared with the
    /// active one. Kinds it would remove run nothing afterwards and do not count.
    pub fn rollback_exec_changes(&self) -> Vec<String> {
        self.history
            .last()
            .map(|previous| exec_changed(&self.active.manifest, &previous.manifest.kinds))
            .unwrap_or_default()
    }

    /// Names whose effective blocked rules would no longer match the same screens after a load.
    pub fn weakened_blocking(&self, text: &str) -> Vec<String> {
        let Ok(incoming) = self.parse_incoming(text) else {
            return Vec::new();
        };
        let before = &self.active.manifest;
        let mut after = before.clone();
        after.kinds.extend(incoming.kinds);
        weakened_blocking(before, &after)
    }

    pub fn rollback_weakened_blocking(&self) -> Vec<String> {
        self.history
            .last()
            .map(|prior| weakened_blocking(&self.active.manifest, &prior.manifest))
            .unwrap_or_default()
    }

    /// Merges `text` over the active manifest (per kind) and activates it if valid.
    pub fn load(
        &mut self,
        text: &str,
        source: &str,
        expect_sha: Option<&str>,
    ) -> Result<(), String> {
        // Plain SHA-256 of the manifest bytes, so anyone can pin it with `shasum -a 256`.
        let sha = crate::work::sha256_hex(text.as_bytes());
        if let Some(e) = expect_sha
            && !e.eq_ignore_ascii_case(&sha)
        {
            return Err(format!("sha256 mismatch: expected {e}, got {sha}"));
        }
        if text.len() > 256 * 1024 {
            return Err("manifest too large".into());
        }
        let incoming = self
            .parse_incoming(text)
            .map_err(|e| format!("malformed manifest: {e}"))?;
        incoming.validate()?;
        let mut merged = self.active.manifest.clone();
        for (k, v) in incoming.kinds {
            merged.kinds.insert(k, v);
        }
        if !incoming.wrappers.is_empty() {
            let mut all_wrappers = merged.wrappers.clone();
            all_wrappers.extend(incoming.wrappers);
            all_wrappers.sort();
            all_wrappers.dedup();
            merged.wrappers = all_wrappers;
        }
        for (mine, new) in [
            (&mut merged.interpreters, incoming.interpreters),
            (&mut merged.launchers, incoming.launchers),
        ] {
            mine.extend(new);
            mine.sort();
            mine.dedup();
        }
        merged.validate()?;
        let old = std::mem::replace(
            &mut self.active,
            Loaded {
                manifest: merged,
                source: source.into(),
                sha256: sha,
                loaded_ms: now_ms(),
            },
        );
        self.history.push(old);
        self.active_marker = ActiveMarker::fresh();
        if self.history.len() > 8 {
            self.history.remove(0);
        }
        Ok(())
    }

    pub fn rollback(&mut self) -> Result<(), String> {
        let undone = self.active.sha256.clone();
        self.active = self.history.pop().ok_or("nothing to roll back to")?;
        self.active_marker = ActiveMarker::fresh();
        self.persisted.forget(&undone);
        Ok(())
    }

    pub fn active_info(&self) -> Value {
        let mut kinds: Vec<String> = self.active.manifest.kinds.keys().cloned().collect();
        kinds.sort();
        json!({"source": self.active.source, "sha256": self.active.sha256, "version": self.active.manifest.version,
            "loaded_ms": self.active.loaded_ms, "kinds": kinds, "rollback_depth": self.history.len(),
            "saved_profiles": self.persisted.entries().len(), "problems": self.problems})
    }
}

/// Replaces secret-looking words so evidence and reads do not leak them.
pub fn redact(s: &str) -> (String, usize) {
    const KEYS: &[&str] = &[
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "authorization",
    ];
    let mut n = 0;
    let mut out = String::new();
    for (i, line) in s.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let mut first = true;
        for w in line.split(' ') {
            if !first {
                out.push(' ');
            }
            first = false;
            let t = w.trim_matches(|c: char| {
                !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '='
            });
            let lower = t.to_lowercase();
            let prefixed = [
                "sk-", "ghp_", "gho_", "ghs_", "xoxb-", "xoxp-", "akia", "eyj",
            ]
            .iter()
            .any(|p| lower.starts_with(p) && t.len() >= 12);
            let longmix = t.len() >= 32
                && t.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '_' | '-' | '='))
                && t.chars().any(|c| c.is_ascii_digit())
                && t.chars().any(|c| c.is_ascii_alphabetic());
            if let Some((k, v)) = t.split_once('=')
                && !v.is_empty()
                && KEYS.iter().any(|x| k.to_lowercase().contains(x))
            {
                out.push_str(&w.replace(v, "[redacted]"));
                n += 1;
            } else if prefixed || longmix {
                out.push_str(&w.replace(t, "[redacted]"));
                n += 1;
            } else {
                out.push_str(w);
            }
        }
    }
    (out, n)
}

/// Whether `rule` matches a screen tail: `joined` is the lower-cased last `rule.tail` lines,
/// `glued` and `spaced` the same in screen order with each row's spaces collapsed and the rows
/// joined with nothing and with a space (a narrow pane wraps a marker over rows), and `last` the
/// lower-cased, trimmed last non-empty line. The one matcher for detection and for counting how
/// many rules match (an ambiguous screen is never answered automatically).
fn rule_hits(rule: &Rule, tail: (&str, &str, &str), last: Option<&str>) -> bool {
    let (joined, glued, spaced) = tail;
    rule.contains.iter().all(|c| {
        let c = c.to_lowercase();
        let w = collapse(&c);
        joined.contains(&c) || glued.contains(&w) || spaced.contains(&w)
    }) && (rule.last_line.is_empty()
        || last.is_some_and(|l| rule.last_line.iter().any(|w| l == w.to_lowercase())))
        && (rule.last_line_contains.is_empty()
            || last.is_some_and(|line| {
                rule.last_line_contains.iter().any(|part| line.contains(&part.to_lowercase()))
            }))
}

/// `text` with each run of whitespace made one space: spaces inside a row stay, so a marker
/// only matches where its words are.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The rows (indices into the newest-first `low`) that together hold `needle` wrapped over up
/// to four rows, trying a join at the row ends with nothing and with a space.
fn wrapped_rows(low: &[String], n: usize, needle: &str) -> Option<Vec<usize>> {
    let order: Vec<usize> = (0..n).rev().collect(); // screen order
    for width in 2..=4usize.min(n) {
        for start in 0..=(n - width) {
            let rows = &order[start..start + width];
            let parts: Vec<String> = rows.iter().map(|&i| collapse(&low[i])).collect();
            if [parts.join(""), parts.join(" ")]
                .iter()
                .any(|j| j.contains(needle))
            {
                return Some(rows.to_vec());
            }
        }
    }
    None
}

impl Loaded {
    /// Whether any kind (or the shared rules) has a blocked rule with this id (and digest).
    pub fn knows_rule(&self, id: &str, digest: Option<&str>) -> bool {
        let mut kinds: Vec<&str> = self.manifest.kinds.keys().map(String::as_str).collect();
        kinds.push("generic");
        kinds.into_iter().any(|k| {
            self.manifest
                .rules_for(k)
                .any(|(_, r)| r.id == id && digest.is_none_or(|d| r.digest() == d))
        })
    }

    /// How many blocked rules of `kind` match `text`. More than one means the screen is
    /// ambiguous: it is attention for a person, never an automated answer.
    pub fn blocked_matches(&self, kind: &str, text: &str) -> usize {
        let low: Vec<String> = text
            .lines()
            .rev()
            .take(MAX_TAIL)
            .map(str::to_lowercase)
            .collect();
        self.manifest
            .rules_for(kind)
            .filter(|(_, r)| r.state == "blocked")
            .filter(|(_, rule)| {
                let n = rule.tail.min(low.len());
                let joined = low[..n].join("\n");
                let last = low[..n].iter().map(|l| l.trim()).find(|l| !l.is_empty());
                let rows: Vec<String> = low[..n].iter().rev().map(|l| collapse(l)).collect();
                rule_hits(rule, (&joined, &rows.join(""), &rows.join(" ")), last)
            })
            .count()
    }

    pub fn kind(&self, kind: &str) -> Option<&KindManifest> {
        self.manifest.kinds.get(kind)
    }
}

#[cfg(test)]
#[path = "manifest/styled_input_review_tests.rs"]
mod styled_input_review_tests;
