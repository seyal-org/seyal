//! Agent profiles v1 (AGT-052, ADR-0006): one TOML file describes one agent kind, and the profile
//! becomes the `KindManifest` every consumer already reads. Unknown keys are errors, never
//! ignored: a key the engine cannot honour must not silently weaken a rule.
//!
//! Keys the engine reads today: `[detect]`, `[launch]`, `[mcp]`, `[capabilities].queue`,
//! `[integration.hooks]` / `[integration.legacy]` (the hook tables the installers use now) and
//! `[transcript]`. Keys stored for later slices and not acted on yet: `aliases`, `[drivers.acp]`,
//! the ADR-0006 keys of `[integration]` and the other `[capabilities]`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use toml::de::{DeTable, DeValue};

use super::manifest::{
    GENERIC, HookPlugin, HookProfile, InputProfile, Instructions, KindManifest, LegacyHooks,
    Manifest, McpRemoveConfig, NativeHookRelaunch, Perm, Rule, ScreenReplyProfile,
    TranscriptProfile,
};

/// The profile engine version this build implements (`engine` in a profile).
pub const ENGINE: u32 = 1;
/// The largest profile file read (ADR-0006 bounds).
pub const MAX_FILE: usize = 16 * 1024;

/// Why a profile was not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileError {
    TooLarge {
        bytes: usize,
    },
    /// The text is not TOML (the parser's own message, with line and column).
    Syntax(String),
    /// A key the schema does not define; `path` is the dotted key, `allowed` what is accepted there.
    UnknownKey {
        path: String,
        line: usize,
        allowed: String,
    },
    /// A key that is defined, with a value that is not acceptable.
    Invalid {
        field: String,
        why: String,
    },
    /// The profile needs a newer engine.
    Engine {
        need: u32,
    },
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge { bytes } => {
                write!(f, "profile is {bytes} bytes; the limit is {MAX_FILE}")
            }
            Self::Syntax(m) => write!(f, "profile is not valid TOML: {m}"),
            Self::UnknownKey {
                path,
                line,
                allowed,
            } => write!(
                f,
                "line {line}: unknown key `{path}` (allowed here: {allowed})"
            ),
            Self::Invalid { field, why } => write!(f, "{field}: {why}"),
            Self::Engine { need } => write!(
                f,
                "profile needs engine {need}; this build implements engine {ENGINE}"
            ),
        }
    }
}

impl std::error::Error for ProfileError {}

fn invalid(field: &str, why: impl Into<String>) -> ProfileError {
    ProfileError::Invalid {
        field: field.into(),
        why: why.into(),
    }
}

// ------------------------------------------------------------------ the key schema

/// A node of the schema: what keys a table may hold.
enum N {
    Leaf,
    /// A table whose keys are the profile author's own (`drivers.acp.meta`).
    Free,
    T(&'static [(&'static str, N)]),
    /// An array of tables.
    A(&'static [(&'static str, N)]),
}
use N::{A, Free, Leaf, T};

const PLAIN_FAILURE_NOTICE: &[(&str, N)] = &[
    ("last_line", Leaf),
    ("mode_prefix", Leaf),
    ("header_prefix", Leaf),
    ("section_heading", Leaf),
    ("lookback", Leaf),
    ("rule", Leaf),
];

const RULE: &[(&str, N)] = &[
    ("id", Leaf),
    ("state", Leaf),
    ("contains", Leaf),
    ("last_line", Leaf),
    ("last_line_contains", Leaf),
    (
        "footer_count",
        T(&[
            ("offset", Leaf),
            ("menu_footer", Leaf),
            ("queue_rows", Leaf),
            ("item_prefix", Leaf),
            ("prefix", Leaf),
            ("suffix", Leaf),
        ]),
    ),
    (
        "background_row",
        T(&[
            ("offset", Leaf),
            ("before", Leaf),
            ("after", Leaf),
            ("alternate_after", Leaf),
            ("text", Leaf),
        ]),
    ),
    ("tail", Leaf),
    ("confidence", Leaf),
    ("approve_keys", Leaf),
    ("deny_keys", Leaf),
    ("selected", Leaf),
    (
        "selected_rows",
        T(&[
            ("options", Leaf),
            ("style", Leaf),
            ("escape_on_other_selection", Leaf),
        ]),
    ),
    ("auto", Leaf),
    ("wait", Leaf),
    ("detail", Leaf),
];
const PERM: &[(&str, N)] = &[
    ("name", Leaf),
    ("args", Leaf),
    ("weakens", Leaf),
    ("verified_fallbacks", Leaf),
    ("about", Leaf),
];
const EVENT: &[(&str, N)] = &[("event", Leaf), ("report", Leaf)];
const HOOK_RULE: &[(&str, N)] = &[
    ("event", Leaf),
    ("when", T(&[("field", Leaf), ("values", Leaf)])),
    (
        "out",
        T(&[
            ("state", Leaf),
            ("wait", Leaf),
            ("detail", Leaf),
            ("fields", Leaf),
            ("background", Leaf),
            ("reply", Leaf),
        ]),
    ),
];
const FIELDS: &[(&str, N)] = &[
    ("session", Leaf),
    ("transcript", Leaf),
    ("reply", Leaf),
    ("cwd", Leaf),
    ("file", Leaf),
    ("subagent", Leaf),
    ("worktree", Leaf),
    ("tool", Leaf),
    ("tool_id", Leaf),
    ("prompt", Leaf),
];
const ACP: &[(&str, N)] = &[
    ("command", Leaf),
    ("takeover", Leaf),
    ("meta", Free),
    ("permissions", A(PERM)),
    ("edit", T(&[("event", Leaf), ("path_field", Leaf)])),
];
const TOP: &[(&str, N)] = &[
    ("id", Leaf),
    ("version", Leaf),
    ("engine", Leaf),
    ("aliases", Leaf),
    ("display", Leaf),
    ("order", Leaf),
    (
        "detect",
        T(&[
            ("process_names", Leaf),
            ("hook_launcher_scripts", Leaf),
            ("hook_relaunch_env", Leaf),
            (
                "hook_native_relaunch",
                T(&[("parent_arg", Leaf), ("child_args", Leaf)]),
            ),
            ("identify", Leaf),
            ("drop_rules", Leaf),
            ("wrappers", Leaf),
            ("interpreters", Leaf),
            ("launchers", Leaf),
            ("rules", A(RULE)),
        ]),
    ),
    (
        "launch",
        T(&[
            ("command", Leaf),
            ("resume", Leaf),
            ("private_server_flag", Leaf),
            ("model_args", Leaf),
            ("models", Leaf),
            ("effort_args", Leaf),
            ("efforts", Leaf),
            ("default_permission", Leaf),
            ("hide_presets", Leaf),
            ("pane_env", Leaf),
            ("permissions", A(PERM)),
        ]),
    ),
    ("drivers", T(&[("acp", T(ACP))])),
    (
        "integration",
        T(&[
            ("mechanism", Leaf),
            ("config", Leaf),
            ("shape", Leaf),
            ("authority", Leaf),
            ("screen_reply", T(&[("protocol", Leaf)])),
            ("min_version", Leaf),
            ("events", A(EVENT)),
            ("fields", T(FIELDS)),
            (
                "hooks",
                T(&[
                    ("settings", Leaf),
                    ("shape", Leaf),
                    ("events", A(EVENT)),
                    ("rules", A(HOOK_RULE)),
                    ("transcript_field", Leaf),
                    ("session_field", Leaf),
                    ("opt_in_events", Leaf),
                    ("matcher_events", Leaf),
                    ("legacy_omit_field", Leaf),
                    ("shared_server", T(&[("executable", Leaf), ("argv", Leaf)])),
                    (
                        "edit",
                        T(&[
                            ("event", Leaf),
                            ("path_field", Leaf),
                            ("when", T(&[("field", Leaf), ("values", Leaf)])),
                        ]),
                    ),
                    (
                        "correlation",
                        T(&[
                            ("submit_event", Leaf),
                            ("stop_event", Leaf),
                            ("session_field", Leaf),
                            ("submit_key_field", Leaf),
                            ("prompt_field", Leaf),
                            ("reply_field", Leaf),
                            ("prompt_envelope", Leaf),
                        ]),
                    ),
                ]),
            ),
            ("plugin", T(&[("path", Leaf), ("text", Leaf)])),
            (
                "legacy",
                T(&[("mechanism", Leaf), ("events", Leaf), ("remove", Leaf)]),
            ),
        ]),
    ),
    (
        "instructions",
        T(&[("mechanism", Leaf), ("path", Leaf), ("verified", Leaf)]),
    ),
    (
        "input",
        T(&[
            ("marks", Leaf),
            ("borders", Leaf),
            ("placeholders", Leaf),
            ("paste_submit_delay_ms", Leaf),
            (
                "approval_cancelled",
                T(&[
                    ("detail_prefix", Leaf),
                    ("summary", Leaf),
                    ("right_border", Leaf),
                ]),
            ),
            ("working_frame", T(&[("footer", Leaf), ("separator", Leaf)])),
            (
                "boxed_activity",
                T(&[
                    ("mode_prefix", Leaf),
                    ("interrupt_suffix", Leaf),
                    ("hint", Leaf),
                ]),
            ),
            (
                "painted_suggestion",
                T(&[("border", Leaf), ("plain_foreground", Leaf)]),
            ),
            (
                "rendered_cursor",
                T(&[
                    ("column", Leaf),
                    ("footer", Leaf),
                    ("footer_rows", Leaf),
                    ("footer_rows_max", Leaf),
                    ("footer_indent", Leaf),
                    ("separators", Leaf),
                    ("blank", Leaf),
                    ("footer_gap", Leaf),
                    ("inverted_hint", Leaf),
                    ("settle_on_composer", Leaf),
                    (
                        "boxed",
                        T(&[
                            ("corners", Leaf),
                            ("side", Leaf),
                            ("rows", Leaf),
                            ("markless", Leaf),
                            ("rail_labels", Leaf),
                            ("resting_rail_fill", Leaf),
                            ("faint_hint", Leaf),
                        ]),
                    ),
                ]),
            ),
            (
                "failure",
                T(&[
                    ("chrome", Leaf),
                    ("optional_chrome", Leaf),
                    ("notice", Leaf),
                    ("notice_id_prefix", Leaf),
                    ("plain_before", Leaf),
                    ("plain_notice", T(PLAIN_FAILURE_NOTICE)),
                    ("plain_notices", A(PLAIN_FAILURE_NOTICE)),
                ]),
            ),
            (
                "styled",
                T(&[
                    ("mark", Leaf),
                    ("gap", Leaf),
                    ("prefix", Leaf),
                    ("suffix", Leaf),
                    ("quote", Leaf),
                    ("mode_label", Leaf),
                    ("rule", Leaf),
                    ("rule_fill", Leaf),
                    ("rule_fill_cells", Leaf),
                    ("footer_key", Leaf),
                    ("footer_caption", Leaf),
                    ("footer_right", Leaf),
                    ("footer_from_rule", Leaf),
                ]),
            ),
        ]),
    ),
    (
        "mcp",
        T(&[
            ("register", Leaf),
            ("list", Leaf),
            ("remove", Leaf),
            (
                "remove_config",
                T(&[("directory", Leaf), ("files", Leaf), ("servers", Leaf)]),
            ),
            ("manual_remove", Leaf),
            (
                "ownership",
                T(&[
                    ("source", Leaf),
                    ("scope_suffix", Leaf),
                    ("home_override", Leaf),
                    ("home_directory", Leaf),
                    ("file", Leaf),
                    ("servers", Leaf),
                ]),
            ),
        ]),
    ),
    (
        "capabilities",
        T(&[
            ("queue", Leaf),
            ("cancel", Leaf),
            ("turn_ids", Leaf),
            ("subagents", Leaf),
            ("reply", Leaf),
        ]),
    ),
    (
        "transcript",
        T(&[
            ("roots", Leaf),
            ("command", Leaf),
            ("messages_path", Leaf),
            ("session_path", Leaf),
            ("session_file", Leaf),
            (
                "outcome",
                T(&[
                    ("event", Leaf),
                    ("anchor_field", Leaf),
                    ("record", T(&[("path", Leaf), ("equals", Leaf)])),
                    ("started", T(&[("path", Leaf), ("equals", Leaf)])),
                    ("hook_event", Leaf),
                    ("anchor_id", Leaf),
                    ("anchor_parent", Leaf),
                    ("answer_id", Leaf),
                    ("turn_id", Leaf),
                    ("reason", Leaf),
                    ("completed", Leaf),
                    ("failed", Leaf),
                    ("completed_when", T(&[("path", Leaf), ("equals", Leaf)])),
                ]),
            ),
            ("select", T(&[("path", Leaf), ("equals", Leaf)])),
            (
                "text",
                T(&[("path", Leaf), ("item_types", Leaf), ("field", Leaf)]),
            ),
        ]),
    ),
];

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())]
        .bytes()
        .filter(|b| *b == b'\n')
        .count()
        + 1
}

/// A TOML value as JSON (profiles use strings, whole numbers, booleans, arrays and tables).
fn scalar(v: &DeValue<'_>) -> Result<Value, &'static str> {
    Ok(match v {
        DeValue::String(s) => Value::String(s.as_ref().to_string()),
        DeValue::Integer(i) => Value::from(
            i64::from_str_radix(i.as_str(), i.radix()).map_err(|_| "integer too large")?,
        ),
        DeValue::Boolean(b) => Value::Bool(*b),
        DeValue::Array(a) => Value::Array(
            a.iter()
                .map(|x| scalar(x.get_ref()))
                .collect::<Result<_, _>>()?,
        ),
        DeValue::Table(t) => Value::Object(
            t.iter()
                .map(|(k, x)| Ok((k.get_ref().to_string(), scalar(x.get_ref())?)))
                .collect::<Result<_, &'static str>>()?,
        ),
        _ => return Err("floats and dates are not used in profiles"),
    })
}

/// Converts `t` to JSON while checking every key against `schema`: an unknown key is an error
/// naming its dotted path and line.
fn walk(
    t: &DeTable<'_>,
    schema: &[(&str, N)],
    at: &str,
    text: &str,
) -> Result<Value, ProfileError> {
    let mut out = serde_json::Map::new();
    for (k, v) in t.iter() {
        let key = k.get_ref().as_ref();
        let path = if at.is_empty() {
            key.to_string()
        } else {
            format!("{at}.{key}")
        };
        let line = line_of(text, k.span().start);
        let Some((_, node)) = schema.iter().find(|(name, _)| *name == key) else {
            let allowed = schema
                .iter()
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(ProfileError::UnknownKey {
                path,
                line,
                allowed,
            });
        };
        let value = match (node, v.get_ref()) {
            (N::T(sub), DeValue::Table(inner)) => walk(inner, sub, &path, text)?,
            (N::A(sub), DeValue::Array(rows)) => Value::Array(
                rows.iter()
                    .enumerate()
                    .map(|(i, row)| match row.get_ref() {
                        DeValue::Table(inner) => walk(inner, sub, &format!("{path}[{i}]"), text),
                        _ => Err(invalid(&path, format!("line {line}: expected tables"))),
                    })
                    .collect::<Result<_, _>>()?,
            ),
            (_, other) => {
                scalar(other).map_err(|why| invalid(&path, format!("line {line}: {why}")))?
            }
        };
        out.insert(key.to_string(), value);
    }
    Ok(Value::Object(out))
}

// ------------------------------------------------------------------ the typed document

#[derive(Deserialize, Default)]
struct Detect {
    #[serde(default)]
    process_names: Vec<String>,
    #[serde(default)]
    hook_launcher_scripts: Option<Vec<String>>,
    #[serde(default)]
    hook_relaunch_env: Option<String>,
    hook_native_relaunch: Option<NativeHookRelaunch>,
    #[serde(default)]
    identify: Vec<String>,
    #[serde(default)]
    drop_rules: Vec<String>,
    #[serde(default)]
    wrappers: Vec<String>,
    #[serde(default)]
    interpreters: Vec<String>,
    #[serde(default)]
    launchers: Vec<String>,
    #[serde(default)]
    rules: Vec<RuleDoc>,
}

#[derive(Deserialize)]
struct RuleDoc {
    id: String,
    state: String,
    #[serde(default)]
    contains: Vec<String>,
    #[serde(default)]
    last_line: Vec<String>,
    #[serde(default)]
    last_line_contains: Vec<String>,
    footer_count: Option<super::manifest::FooterCount>,
    tail: Option<usize>,
    confidence: Option<String>,
    #[serde(default)]
    approve_keys: Vec<String>,
    #[serde(default)]
    deny_keys: Vec<String>,
    selected: Option<String>,
    selected_rows: Option<super::manifest::SelectedRows>,
    #[serde(default)]
    auto: bool,
    wait: Option<super::manifest::HookWait>,
    background_row: Option<super::manifest::BackgroundRow>,
    detail: Option<String>,
}

#[derive(Deserialize, Default)]
struct Launch {
    #[serde(default)]
    command: Vec<String>,
    #[serde(default)]
    resume: Vec<String>,
    private_server_flag: Option<String>,
    #[serde(default)]
    model_args: Vec<String>,
    #[serde(default)]
    models: Vec<String>,
    #[serde(default)]
    effort_args: Vec<String>,
    #[serde(default)]
    efforts: Vec<String>,
    default_permission: Option<String>,
    #[serde(default)]
    hide_presets: bool,
    #[serde(default)]
    pane_env: Option<Vec<String>>,
    #[serde(default)]
    permissions: Vec<Perm>,
}

#[derive(Deserialize, Default)]
struct Drivers {
    acp: Option<super::acp::Profile>,
}

#[derive(Deserialize, Default)]
struct Integration {
    mechanism: Option<String>,
    config: Option<String>,
    shape: Option<String>,
    authority: Option<String>,
    min_version: Option<String>,
    #[serde(default)]
    events: Vec<EventDoc>,
    fields: Option<Value>,
    hooks: Option<HookProfile>,
    plugin: Option<HookPlugin>,
    legacy: Option<LegacyHooks>,
    screen_reply: Option<ScreenReplyProfile>,
}

#[derive(Deserialize, Serialize, Clone)]
struct EventDoc {
    event: String,
    report: String,
}

#[derive(Deserialize, Default)]
struct Mcp {
    #[serde(default)]
    register: Vec<String>,
    #[serde(default)]
    list: Vec<String>,
    /// Absent keeps the built-in form; an empty list removes it.
    remove: Option<Vec<String>>,
    remove_config: Option<McpRemoveConfig>,
    ownership: Option<super::manifest::McpOwnership>,
    manual_remove: Option<String>,
}

#[derive(Deserialize)]
struct Doc {
    id: String,
    version: String,
    engine: u32,
    #[serde(default)]
    aliases: Vec<String>,
    display: Option<String>,
    #[serde(default)]
    order: u32,
    #[serde(default)]
    detect: Detect,
    #[serde(default)]
    launch: Launch,
    #[serde(default)]
    drivers: Drivers,
    integration: Option<Integration>,
    instructions: Option<Value>,
    input: Option<InputProfile>,
    mcp: Option<Mcp>,
    capabilities: Option<Value>,
    transcript: Option<TranscriptProfile>,
}

/// What a profile declares that this engine stores and does not act on yet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileMeta {
    pub id: String,
    pub version: String,
    pub engine: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp: Option<super::acp::Profile>,
    /// The ADR-0006 keys of `[integration]` as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Value>,
}

/// Which of the capability fields a profile names (an unnamed one keeps what a built-in kind has
/// when the profile overrides it, like a JSON manifest entry).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub hook_launcher_scripts: bool,
    pub hook_relaunch_env: bool,
    pub hook_native_relaunch: bool,
    pub resume: bool,
    pub pane_env: bool,
    pub mcp: bool,
    pub mcp_remove: bool,
    pub hooks: bool,
    pub legacy_hooks: bool,
    pub transcript: bool,
    pub screen_reply: bool,
}

/// One accepted profile.
pub struct Parsed {
    pub id: String,
    pub kind: KindManifest,
    pub wrappers: Vec<String>,
    pub interpreters: Vec<String>,
    pub launchers: Vec<String>,
    pub named: Named,
}

const MECHANISMS: &[&str] = &["json-hooks", "toml-block", "command", "plugin-file"];
const REPORTS: &[&str] = &[
    "session",
    "session_end",
    "working",
    "blocked",
    "idle",
    "turn_end",
    "tool_start",
    "tool_end",
    "compaction",
    "subagent_start",
    "subagent_stop",
    "file_edit",
    "worktree_create",
    "worktree_remove",
];

fn one_of(field: &str, v: &Option<String>, allowed: &[&str]) -> Result<(), ProfileError> {
    match v {
        Some(s) if !allowed.contains(&s.as_str()) => {
            Err(invalid(field, format!("one of {}", allowed.join(", "))))
        }
        _ => Ok(()),
    }
}

/// `{value}` is the preset value placeholder of a profile; the engine's own form is `{}`.
fn placeholders(args: Vec<String>) -> Vec<String> {
    args.into_iter()
        .map(|a| a.replace("{value}", "{}"))
        .collect()
}

/// Parses and validates one profile file.
pub fn parse(text: &str) -> Result<Parsed, ProfileError> {
    if text.len() > MAX_FILE {
        return Err(ProfileError::TooLarge { bytes: text.len() });
    }
    let parsed = DeTable::parse(text).map_err(|e| ProfileError::Syntax(e.to_string()))?;
    let value = walk(parsed.get_ref(), TOP, "", text)?;
    let doc: Doc = serde_json::from_value(value).map_err(|e| invalid("profile", e.to_string()))?;
    convert(doc)
}

fn convert(doc: Doc) -> Result<Parsed, ProfileError> {
    let id = doc.id.clone();
    if !crate::agent::valid_name(&id) || id.contains('_') {
        return Err(invalid("id", "must match [a-z][a-z0-9-]{0,31}"));
    }
    if doc.engine == 0 || doc.engine > ENGINE {
        return Err(ProfileError::Engine { need: doc.engine });
    }
    if doc.version.is_empty() || doc.version.len() > 64 {
        return Err(invalid("version", "must be 1 to 64 characters"));
    }
    let Doc {
        detect,
        launch,
        drivers,
        integration,
        mcp,
        capabilities,
        transcript,
        input,
        ..
    } = doc;
    if let Some(acp) = &drivers.acp {
        acp.validate()
            .map_err(|why| invalid("drivers.acp", why.to_string()))?;
    }
    let instructions = doc
        .instructions
        .as_ref()
        .map(|v| {
            let mode = v.get("mechanism").and_then(Value::as_str).unwrap_or("");
            let path = v
                .get("path")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|p| p.as_str().map(String::from))
                        .collect::<Option<Vec<_>>>()
                })
                .unwrap_or(None)
                .ok_or_else(|| invalid("instructions.path", "must be a list of names"))?;
            Ok::<_, ProfileError>(Instructions {
                mode: mode.into(),
                path,
                verified: v.get("verified").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .transpose()?;
    let queue = capabilities
        .as_ref()
        .and_then(|c| c.get("queue"))
        .map(|q| {
            q.as_bool()
                .ok_or_else(|| invalid("capabilities.queue", "must be true or false"))
        })
        .transpose()?
        .unwrap_or(false);
    if let Some(r) = capabilities.as_ref().and_then(|c| c.get("reply")) {
        let ok = r
            .as_str()
            .is_some_and(|s| ["protocol", "result", "hook", "transcript", "screen"].contains(&s));
        if !ok {
            return Err(invalid(
                "capabilities.reply",
                "one of protocol, result, hook, transcript, screen",
            ));
        }
    }
    let mut resume = launch.resume;
    if !resume.is_empty() {
        // The engine appends the conversation id to a prefix, so only that form is expressible.
        if resume.last().map(String::as_str) != Some("{session}")
            || resume[..resume.len() - 1].iter().any(|a| a.contains('{'))
        {
            return Err(invalid(
                "launch.resume",
                "must end with the single placeholder \"{session}\"",
            ));
        }
        resume.pop();
        if resume.first() != launch.command.first() {
            return Err(invalid(
                "launch.resume",
                "must start with launch.command[0]",
            ));
        }
    }
    let (mut mcp_add, mut mcp_list, mut mcp_remove) = (vec![], vec![], vec![]);
    let mcp_manual_remove = mcp.as_ref().and_then(|m| m.manual_remove.clone());
    let mcp_remove_config = mcp.as_ref().and_then(|m| m.remove_config.clone());
    let mcp_ownership = mcp.as_ref().and_then(|m| m.ownership.clone());
    let named_mcp = mcp.is_some();
    let named_remove = mcp
        .as_ref()
        .is_some_and(|m| m.remove.is_some() || m.remove_config.is_some());
    if let Some(m) = mcp {
        let program = launch.command.first();
        if !m.register.is_empty() {
            let mut r = m.register;
            if r.last().map(String::as_str) != Some("{launch...}") || Some(&r[0]) != program {
                return Err(invalid(
                    "mcp.register",
                    "must start with launch.command[0] and end with \"{launch...}\"",
                ));
            }
            r.pop();
            r.remove(0);
            mcp_add = r;
        }
        if !m.list.is_empty() {
            if Some(&m.list[0]) != program {
                return Err(invalid("mcp.list", "must start with launch.command[0]"));
            }
            mcp_list = m.list[1..].to_vec();
        }
        if let Some(r) = m.remove.filter(|r| !r.is_empty()) {
            if Some(&r[0]) != program || r[1..].iter().filter(|a| *a == "{name}").count() != 1 {
                return Err(invalid(
                    "mcp.remove",
                    "must start with launch.command[0] and take \"{name}\" as exactly one argument",
                ));
            }
            mcp_remove = r[1..].to_vec();
        }
    }
    let rules = detect
        .rules
        .into_iter()
        .map(|r| Rule {
            confidence: r.confidence.unwrap_or_else(|| {
                if r.state == "blocked" {
                    "high"
                } else {
                    "medium"
                }
                .into()
            }),
            id: r.id,
            state: r.state,
            contains: r.contains,
            last_line: r.last_line,
            last_line_contains: r.last_line_contains,
            footer_count: r.footer_count,
            tail: r.tail.unwrap_or(25),
            approve_keys: r.approve_keys,
            deny_keys: r.deny_keys,
            selected: r.selected,
            selected_rows: r.selected_rows,
            auto: r.auto,
            wait: r.wait,
            background_row: r.background_row,
            detail: r.detail,
        })
        .collect();
    let screen_reply = integration.as_ref().and_then(|i| i.screen_reply.clone());
    if screen_reply
        .as_ref()
        .is_some_and(|p| p.protocol != "seyal-frame-v1")
    {
        return Err(invalid(
            "integration.screen_reply.protocol",
            "must be seyal-frame-v1",
        ));
    }
    let (mut hooks, mut legacy, mut declared) = (None, None, None);
    if let Some(i) = integration {
        one_of("integration.mechanism", &i.mechanism, MECHANISMS)?;
        one_of("integration.shape", &i.shape, &["nested", "flat", "simple"])?;
        one_of(
            "integration.authority",
            &i.authority,
            &["session", "lifecycle"],
        )?;
        let mut seen = std::collections::HashSet::new();
        for e in &i.events {
            if !REPORTS.contains(&e.report.as_str()) || !seen.insert(e.event.clone()) {
                return Err(invalid(
                    "integration.events",
                    format!(
                        "{:?}: unique event with a report from the vocabulary",
                        e.event
                    ),
                ));
            }
        }
        declared = Some(serde_json::json!({
            "mechanism": i.mechanism, "config": i.config, "shape": i.shape,
            "authority": i.authority, "min_version": i.min_version,
            "events": i.events, "fields": i.fields, "screen_reply": i.screen_reply,
        }));
        hooks = i.hooks;
        if let Some(plugin) = i.plugin {
            let Some(h) = hooks.as_mut() else {
                return Err(invalid(
                    "integration.plugin",
                    "needs [integration.hooks] with the events it reports",
                ));
            };
            h.plugin = Some(plugin);
        }
        legacy = i.legacy;
    }
    let named = Named {
        hook_launcher_scripts: detect.hook_launcher_scripts.is_some(),
        hook_relaunch_env: detect.hook_relaunch_env.is_some(),
        hook_native_relaunch: detect.hook_native_relaunch.is_some(),
        resume: !resume.is_empty(),
        pane_env: launch.pane_env.is_some(),
        mcp: named_mcp,
        mcp_remove: named_remove,
        hooks: hooks.is_some(),
        legacy_hooks: legacy.is_some(),
        transcript: transcript.is_some(),
        screen_reply: screen_reply.is_some(),
    };
    let kind = KindManifest {
        process_names: detect.process_names,
        hook_launcher_scripts: detect.hook_launcher_scripts.unwrap_or_default(),
        hook_relaunch_env: detect.hook_relaunch_env,
        hook_native_relaunch: detect.hook_native_relaunch,
        identify: detect.identify,
        rules,
        drop_rules: detect.drop_rules,
        queue,
        command: launch.command,
        resume,
        private_server_flag: launch.private_server_flag,
        mcp_list,
        mcp_add,
        mcp_remove,
        mcp_remove_config,
        mcp_ownership,
        mcp_manual_remove,
        hide_presets: launch.hide_presets,
        pane_env: launch.pane_env.unwrap_or_default(),
        order: doc.order,
        models: launch.models,
        efforts: launch.efforts,
        model_args: placeholders(launch.model_args),
        effort_args: placeholders(launch.effort_args),
        permissions: launch.permissions,
        default_permission: launch.default_permission,
        hooks,
        legacy_hooks: legacy,
        screen_reply,
        transcript,
        instructions,
        input,
        profile: Some(ProfileMeta {
            id: id.clone(),
            version: doc.version,
            engine: doc.engine,
            display: doc.display,
            aliases: doc.aliases,
            acp: drivers.acp,
            integration: declared,
            instructions: doc.instructions,
            capabilities,
        }),
    };
    let one = Manifest {
        version: 1,
        kinds: HashMap::from([(id.clone(), kind.clone())]),
        wrappers: detect.wrappers.clone(),
        interpreters: detect.interpreters.clone(),
        launchers: detect.launchers.clone(),
    };
    one.validate().map_err(|why| invalid(&id, why))?;
    Ok(Parsed {
        id,
        kind,
        wrappers: detect.wrappers,
        interpreters: detect.interpreters,
        launchers: detect.launchers,
        named,
    })
}

// ------------------------------------------------------------------ the built-in registry

/// The built-in profiles: every `profiles/*.toml`, compiled in by `build.rs` (`generic` first, the
/// shared one; the rest by file name).
const BUNDLED: &[&str] = include!(concat!(env!("OUT_DIR"), "/bundled_profiles.rs"));

/// The manifest the bundled profiles make. They are compiled-in data checked by tests, so one
/// that does not parse is a build defect and stops loudly rather than running without a kind.
pub fn bundled() -> Manifest {
    let mut m = Manifest {
        version: 1,
        kinds: HashMap::new(),
        wrappers: vec![],
        interpreters: vec![],
        launchers: vec![],
    };
    for text in BUNDLED {
        let p = parse(text).unwrap_or_else(|e| panic!("bundled profile: {e}"));
        m.wrappers.extend(p.wrappers);
        m.interpreters.extend(p.interpreters);
        m.launchers.extend(p.launchers);
        m.kinds.insert(p.id, p.kind);
    }
    debug_assert!(m.kinds.contains_key(GENERIC));
    m
}

/// The generic rules that ship with Seyal: a loaded `generic` entry may hold these on top of its
/// own budget of rules.
pub(crate) fn stock_generic_rules() -> &'static [Rule] {
    static STOCK: std::sync::LazyLock<Vec<Rule>> =
        std::sync::LazyLock::new(|| match parse(BUNDLED[0]) {
            Ok(p) if p.id == GENERIC => p.kind.rules,
            _ => panic!("the first bundled profile is the shared one"),
        });
    &STOCK
}

/// The shared input profile of the bundled `generic` profile.
pub(crate) fn stock_generic_input() -> InputProfile {
    static STOCK: std::sync::LazyLock<InputProfile> =
        std::sync::LazyLock::new(|| match parse(BUNDLED[0]) {
            Ok(p) if p.id == GENERIC => p.kind.input.unwrap_or_default(),
            _ => panic!("the first bundled profile is the shared one"),
        });
    STOCK.clone()
}

/// The `.toml` files directly in `dir` (not symlinks, at most [`MAX_FILE`] bytes), by name, each
/// as `(path text, contents)`; a file that cannot be used is listed in the second value.
pub fn read_dir(dir: &std::path::Path) -> (Vec<(String, String)>, Vec<String>) {
    let (mut found, mut problems) = (vec![], vec![]);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (found, problems);
    };
    let mut paths: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("toml"))
        .collect();
    paths.sort();
    for p in paths.into_iter().take(64) {
        let name = p.display().to_string();
        let regular = std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file());
        if !regular {
            problems.push(format!("{name}: not a regular file"));
            continue;
        }
        match std::fs::read_to_string(&p) {
            Ok(t) if t.len() <= MAX_FILE => {
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                match parse(&t) {
                    Ok(parsed) if parsed.id == stem => found.push((name, t)),
                    Ok(parsed) => problems.push(format!(
                        "{name}: the file name must match the id {:?}",
                        parsed.id
                    )),
                    Err(e) => problems.push(format!("{name}: {e}")),
                }
            }
            Ok(_) => problems.push(format!("{name}: larger than {MAX_FILE} bytes")),
            Err(e) => problems.push(format!("{name}: {e}")),
        }
    }
    (found, problems)
}
