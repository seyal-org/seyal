//! Agent hook installer: `hooks.install` / `hooks.uninstall` add or remove the hooks that make
//! an agent CLI report its state to Seyal (`$SEYAL_CLI agent report <state>`), in the agent's own
//! settings file (named by the kind's manifest `hooks` profile; `~/.claude/settings.json` and
//! `~/.codex/hooks.json` for the built-in ones). Nothing is written without
//! `confirm`; without it the change is shown as a diff. The first edit keeps a `.before-seyal`
//! copy. Reinstall and uninstall remove only groups still matching a private ownership record of
//! the same agent kind. A handler two kinds install identically in one file is shared: each kind
//! records its own claim, and the handler goes with the last claim.
//!
//! Events that need the hook's JSON (`$SEYAL_CLI agent hook <kind> <event>`) are mapped by the
//! kind's `hooks` profile in the agent manifest (`agents::manifest`): which payload value means an
//! approval, a question or background work. Only what the agent's own event says is claimed; an
//! event with no rule changes nothing. Where each agent's settings file is and which events get a
//! hook is the same profile, so a kind with a manifest entry needs no Rust here.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    agent::{State, WaitKind},
    agents::manifest::{HookOut, HookProfile, HookShape, HookWait},
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, params},
};

/// Ends every profile command we write.
const MARK: &str = "# seyal-hook";
mod json_spans;
mod plugin;
mod report;
pub(crate) use json_spans::Removals;
pub use report::{
    Needs, NotReported, SendFailure, fields_read, hook_report, needs_answer, profile_revision,
    send_hook_report,
};

pub(crate) const MAX_FILE: u64 = 4 * 1024 * 1024;

/// What an installed event runs: `report <state>`, `subagent start|stop`, or `hook`, which maps
/// the event's JSON with the profile's rules.
const HOOK: &str = "hook";

/// The state a hook event reports, with its wait (the `wait` of `pane.report`).
#[derive(Debug, PartialEq)]
pub struct Mapped {
    pub state: State,
    pub wait: Option<Value>,
    /// What the agent said ended its turn, when the event carries it: cut to 8 KiB here (the
    /// daemon masks it).
    pub reply: Option<String>,
}

/// Task statuses that mean the task is over, so it is not background work.
const TERMINAL: &[&str] = &[
    "completed",
    "complete",
    "done",
    "failed",
    "error",
    "errored",
    "killed",
    "cancelled",
    "canceled",
    "stopped",
    "exited",
    "finished",
];

/// The deepest dotted path a rule may read (`error.message` is two).
pub(crate) const MAX_PATH_DEPTH: usize = 4;

/// The value a rule names in a hook payload. A key of the payload spelled exactly like `name`
/// wins; otherwise a dotted `name` is a path through objects (never lists), at most
/// [`MAX_PATH_DEPTH`] deep.
pub(crate) fn lookup<'a>(payload: &'a Value, name: &str) -> Option<&'a Value> {
    if let Some(value) = payload.get(name) {
        return Some(value);
    }
    if !name.contains('.') {
        return None;
    }
    let mut current = payload;
    for (depth, key) in name.split('.').enumerate() {
        if depth >= MAX_PATH_DEPTH {
            return None;
        }
        current = current.as_object()?.get(key)?;
    }
    Some(current)
}

/// What the event `event` with this JSON `payload` reports under `profile`; `None` when no row
/// matches (the event is not one we know, or a notification type that says nothing about state).
pub fn map_event(profile: &HookProfile, event: &str, payload: &Value) -> Option<Mapped> {
    let rule = profile.rules.iter().find(|r| {
        r.event == event
            && r.when.as_ref().is_none_or(|w| {
                lookup(payload, &w.field)
                    .and_then(Value::as_str)
                    .is_some_and(|v| w.values.iter().any(|x| x == v))
            })
    })?;
    let field = |f: &str| lookup(payload, f).and_then(Value::as_str);
    Some(match &rule.out {
        HookOut::Working => Mapped {
            state: State::Working,
            wait: None,
            reply: None,
        },
        HookOut::Blocked { wait, detail } => Mapped {
            state: State::Blocked,
            wait: Some(wait_json(
                match wait {
                    HookWait::Approval => WaitKind::Approval,
                    HookWait::Input => WaitKind::Input,
                },
                detail.as_deref().and_then(field),
                None,
            )),
            reply: None,
        },
        HookOut::Failed { fields } => {
            // A payload can be large and the report is one bounded frame: cut it here (the
            // daemon masks and cuts it to the shown bound when it validates the report).
            let text: Option<String> = fields
                .iter()
                .filter_map(|f| field(f))
                .find(|t| !t.trim().is_empty())
                .map(|t| t.chars().take(1024).collect());
            Mapped {
                state: State::Failed,
                wait: Some(wait_json(WaitKind::Error, text.as_deref(), None)),
                reply: None,
            }
        }
        HookOut::Idle { background, reply } => {
            let tasks: Vec<&Value> = background
                .as_deref()
                .and_then(|f| lookup(payload, f)?.as_array())
                .into_iter()
                .flatten()
                .filter(|t| !t["status"].as_str().is_some_and(|s| TERMINAL.contains(&s)))
                .collect();
            Mapped {
                state: State::Idle,
                wait: (!tasks.is_empty()).then(|| {
                    let mut types: Vec<&str> = vec![];
                    for t in &tasks {
                        if let Some(ty) = t["type"].as_str()
                            && !types.contains(&ty)
                        {
                            types.push(ty);
                        }
                    }
                    let summary = tasks
                        .iter()
                        .find_map(|t| t["description"].as_str().or_else(|| t["summary"].as_str()));
                    wait_json(
                        WaitKind::Background,
                        summary,
                        Some(json!({"count": tasks.len(), "types": types})),
                    )
                }),
                reply: reply
                    .as_deref()
                    .and_then(field)
                    .filter(|t| !t.trim().is_empty())
                    .map(|t| crate::platform::clip(t, 8192)),
            }
        }
    })
}

/// The most payload fields, listed tasks, and text a hook's JSON is cut to before it is sent on.
const MAX_FIELDS: usize = 32;
const MAX_TASKS: usize = 32;
const MAX_TEXT: usize = 8192;
const MAX_TASK_TEXT: usize = 256;

/// A payload value a profile can read, bounded: a string cut to 8 KiB, or a list of tasks (see
/// `bound_tasks`). `None` for any other value, which no rule reads.
fn bound_value(value: &Value) -> Option<Value> {
    match value {
        Value::String(t) => Some(json!(crate::platform::clip(t, MAX_TEXT))),
        Value::Array(list) => Some(bound_tasks(list)),
        _ => None,
    }
}

/// A list of tasks, bounded. Finished ones (a `TERMINAL` status) are left out first, so the cap
/// never hides running work listed after them; then at most 32 objects, each keeping only its
/// short `type`, `status`, `description` and `summary` strings.
fn bound_tasks(list: &[Value]) -> Value {
    let keep = ["type", "status", "description", "summary"];
    Value::Array(
        list.iter()
            .filter_map(Value::as_object)
            .filter(|o| {
                !o.get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|s| TERMINAL.contains(&s))
            })
            .take(MAX_TASKS)
            .map(|o| {
                Value::Object(
                    keep.iter()
                        .filter_map(|f| {
                            let t = o.get(*f)?.as_str()?;
                            Some((
                                f.to_string(),
                                json!(crate::platform::clip(t, MAX_TASK_TEXT)),
                            ))
                        })
                        .collect(),
                )
            })
            .collect(),
    )
}

/// The part of a hook's JSON a profile can read, bounded: top-level string fields (cut to 8 KiB)
/// and lists of tasks (unfinished ones only, at most 32, keeping only their short `type`,
/// `status`, `description` and `summary` strings), at most 32 fields. Nothing else of a payload
/// (raw tool input, transcript contents) is carried on. A nested tool path is promoted to the
/// scalar `tool_input.path`. A transcript's path is a string field like any other.
pub fn bound_fields(payload: &Value) -> Value {
    Value::Object(bounded(payload).0)
}

/// `bound_fields` as a map, and whether it holds every field a profile could name: `false` when
/// string or list fields were left out past the 32nd.
fn bounded(payload: &Value) -> (Map<String, Value>, bool) {
    let mut out = Map::new();
    for (k, v) in payload.as_object().into_iter().flatten() {
        if k.len() > 64 || !matches!(v, Value::String(_) | Value::Array(_)) {
            continue;
        }
        if out.len() >= MAX_FIELDS {
            return (out, false);
        }
        if let Some(b) = bound_value(v) {
            out.insert(k.clone(), b);
        }
    }
    if let Some(path) = nested_path(payload) {
        if out.len() >= MAX_FIELDS {
            return (out, false);
        }
        out.insert("tool_input.path".into(), json!(path));
    }
    (out, true)
}

// Never forward the raw tool input. Use the same projection on the full and fitted paths.
fn nested_path(payload: &Value) -> Option<&str> {
    if payload.get("tool_input.path").is_some() {
        return None;
    }
    payload
        .get("tool_input")?
        .get("path")?
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 2048 && !s.chars().any(char::is_control))
}

/// The fields `names` of a hook payload, bounded like `bound_fields` but with no field cap: what
/// the rules of one event read (`fields_read`), wherever they are in the payload. The daemon maps
/// an event from these alone, and the hook process keeps them first when it must cut.
pub fn bound_named(payload: &Value, names: &[String]) -> Map<String, Value> {
    names
        .iter()
        .filter_map(|name| {
            let v = if name == "tool_input.path"
                && let Some(path) = nested_path(payload)
            {
                json!(path)
            } else {
                bound_value(lookup(payload, name)?)?
            };
            Some((name.clone(), v))
        })
        .collect()
}

/// The transcript path a hook payload names, when the profile's `transcript_field` says which
/// field holds it: a string of a sane length with no control character. Only a hook the agent's
/// own pane sends through `pane.report` is ever read for it; nothing validates the path here (the
/// read re-checks it every time against the kind's `transcript.roots`).
pub fn transcript_field_value(profile: &HookProfile, payload: &Value) -> Option<String> {
    let field = profile.transcript_field.as_deref()?;
    let v = payload.get(field)?.as_str()?;
    (!v.is_empty() && v.len() <= 4096 && !v.chars().any(|c| c.is_control())).then(|| v.to_string())
}

/// A hook event is a precise statement of what happened, so its confidence is high.
fn wait_json(kind: WaitKind, detail: Option<&str>, background: Option<Value>) -> Value {
    let mut w = json!({"kind": kind, "confidence": "high"});
    if let Some(d) = detail {
        w["detail"] = json!(d);
    }
    if let Some(b) = background {
        w["background"] = b;
    }
    w
}

/// The settings file of an agent under `home`.
pub fn target(profile: &HookProfile, home: &Path) -> PathBuf {
    profile
        .settings
        .iter()
        .fold(home.to_path_buf(), |p, s| p.join(s))
}

/// `what` is a reported state, `subagent start|stop` (the hook's JSON on stdin names it) or
/// `hook` (the JSON is mapped by `RULES`).
fn command(agent: &str, event: &str, what: &str) -> String {
    let verb = if what == HOOK {
        format!("hook {agent} {event}")
    } else if what.starts_with("subagent ") {
        what.to_string()
    } else {
        format!("report {what}")
    };
    format!("[ -z \"$SEYAL_CLI\" ] || \"$SEYAL_CLI\" agent {verb} >/dev/null 2>&1 || true {MARK}")
}

mod commit_settings;
pub(crate) use commit_settings::{
    SettingsIdentity, SettingsPrior, SettingsSnapshot, commit_locked_settings,
    commit_locked_settings_with, verify_settings,
};

/// Open without following a final symlink or blocking on a special file. Bound the read
/// itself in case the file grows after opening.
pub(crate) fn read_settings_at(
    dir: impl std::os::fd::AsFd,
    path: &Path,
    limit: u64,
) -> Result<Option<(String, u32)>, ErrorBody> {
    Ok(read_settings_with_identity_at(dir, path, limit)?
        .map(|snapshot| (snapshot.text, snapshot.mode)))
}

pub(crate) fn read_settings_with_identity_at(
    dir: impl std::os::fd::AsFd,
    path: &Path,
    limit: u64,
) -> Result<Option<SettingsSnapshot>, ErrorBody> {
    use rustix::fs::{Mode, OFlags, openat};
    use rustix::io::Errno;
    use std::{io::Read, os::unix::fs::PermissionsExt};

    let file = match openat(
        dir,
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => std::fs::File::from(fd),
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP) => {
            return Err(err(
                "refused",
                "the settings file is a symlink; it was not touched",
            ));
        }
        Err(e) => return Err(err("io", e.to_string())),
    };
    let metadata = file.metadata().map_err(|e| err("io", e.to_string()))?;
    if !metadata.is_file() {
        return Err(err("refused", "the settings file is not a regular file"));
    }
    if metadata.len() > limit {
        return Err(err("refused", "the settings file is too large"));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| err("io", e.to_string()))?;
    if bytes.len() as u64 > limit {
        return Err(err("refused", "the settings file is too large"));
    }
    String::from_utf8(bytes)
        .map(|text| {
            Some(SettingsSnapshot {
                text,
                mode: metadata.permissions().mode() & 0o777,
                identity: SettingsIdentity::from_metadata(&metadata),
            })
        })
        .map_err(|_| err("refused", "the settings file is not UTF-8"))
}

pub(crate) fn check_output_size(text: &str, limit: u64) -> Result<(), ErrorBody> {
    if text.len() as u64 > limit {
        return Err(err(
            "refused",
            format!("proposed settings exceed the {limit}-byte limit"),
        ));
    }
    Ok(())
}

pub(crate) fn rewrite_json_settings(
    original: Option<&str>,
    before: &Value,
    after: &Value,
    removals: &Removals,
    final_newline: bool,
    shape: HookShape,
) -> Result<String, ErrorBody> {
    json_spans::rewrite(
        original.filter(|text| !text.is_empty()).unwrap_or("{}"),
        before,
        after,
        removals,
        final_newline,
        shape,
    )
}

pub(crate) fn parse_json_settings(text: Option<&str>) -> Result<Value, ErrorBody> {
    Ok(match text {
        Some(text) => serde_json::from_str(text).map_err(|e| {
            err(
                "refused",
                format!("invalid JSON: {e}; the file was not touched"),
            )
        })?,
        _ => json!({}),
    })
}

pub(crate) fn profile_commands(agent: &str, event: &str) -> impl Iterator<Item = String> {
    [
        "working",
        "idle",
        "blocked",
        "done",
        "failed",
        "subagent start",
        "subagent stop",
        HOOK,
    ]
    .into_iter()
    .map(move |report| command(agent, event, report))
}

fn hook_command(value: &Value, shape: HookShape) -> Option<&str> {
    (value.get("type")?.as_str()? == "command")
        .then(|| value.get(shape.command_key())?.as_str())
        .flatten()
}

/// The handlers of one entry of `hooks.<event>`: a nested entry holds a list of them, a flat
/// entry is the handler itself.
fn handlers(entry: &Value, shape: HookShape) -> &[Value] {
    match shape {
        HookShape::Nested => entry
            .get("hooks")
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice),
        HookShape::Flat => std::slice::from_ref(entry),
    }
}

/// The entry that installs `command` for an event.
fn new_entry(command: &str, shape: HookShape) -> Value {
    let handler = json!({"type": "command", shape.command_key(): command});
    match shape {
        HookShape::Nested => json!({"hooks": [handler]}),
        HookShape::Flat => handler,
    }
}

/// One kind's claim on one group it installed. A group two kinds install identically has one
/// record per kind (the same event, command and fingerprint); it is removed only with the last.
#[derive(serde::Serialize, Deserialize, PartialEq, Eq)]
struct OwnedGroup {
    event: String,
    command: String,
    fingerprint: String,
    #[serde(default)]
    created_event: bool,
    #[serde(default)]
    created_hooks: bool,
    /// The agent kind whose profile installed the group. Absent for the older installer, whose
    /// commands name no kind, and in records written before kinds were recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    /// A notify transaction awaiting finalization is tied to the entire settings snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notify_snapshot: Option<NotifySnapshot>,
}

#[derive(serde::Serialize, Deserialize, PartialEq, Eq)]
struct NotifySnapshot {
    fingerprint: String,
    file: SettingsIdentity,
}

/// Whose ownership records an edit of a JSON settings file acts on.
#[derive(Clone, Copy)]
pub(crate) enum Owner<'a> {
    /// The older installer (`integration.hook_install`): its commands name no kind.
    Legacy,
    /// The profile installer of kind `name`. `shared` says another kind's profile in the active
    /// manifest names the same settings file.
    Kind {
        name: &'a str,
        shared: bool,
        shape: HookShape,
    },
}

impl<'a> Owner<'a> {
    fn shape(self) -> HookShape {
        match self {
            Owner::Legacy => HookShape::Nested,
            Owner::Kind { shape, .. } => shape,
        }
    }

    fn kind(self) -> Option<&'a str> {
        match self {
            Owner::Legacy => None,
            Owner::Kind { name, .. } => Some(name),
        }
    }
}

impl OwnedGroup {
    fn is_notify(&self) -> bool {
        self.command == "notify"
            && matches!(self.event.as_str(), "toml_notify" | "toml_notify_pending")
    }

    /// Whether `owner` may act on this record. A record names its kind. An older one without a
    /// kind is a kind's only when that is established apart from command text other kinds share:
    /// its command names the kind (a mapped `hook` event), or no other kind's profile uses the
    /// file. The older installer's records never carry a kind.
    fn owned_by(&self, owner: Owner<'_>) -> bool {
        match (owner, self.kind.as_deref()) {
            (Owner::Legacy, kind) => kind.is_none(),
            (Owner::Kind { name, .. }, Some(kind)) => kind == name,
            (Owner::Kind { name, shared, .. }, None) => {
                !shared || self.command == command(name, &self.event, HOOK)
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct HookOwnership {
    groups: Vec<OwnedGroup>,
    changed: bool,
    pub(crate) kept_user_entries: Vec<Value>,
}

impl HookOwnership {
    pub(crate) fn owns_notify(
        &self,
        block: &str,
        settings: &str,
        file: Option<SettingsIdentity>,
    ) -> bool {
        let fingerprint = crate::work::sha256_hex(block.as_bytes());
        self.groups.iter().any(|record| {
            record.is_notify()
                && record.fingerprint == fingerprint
                && if record.event == "toml_notify" {
                    true
                } else {
                    record.notify_snapshot.as_ref().is_some_and(|snapshot| {
                        Some(snapshot.file) == file
                            && snapshot.fingerprint == crate::work::sha256_hex(settings.as_bytes())
                    })
                }
        })
    }

    fn notify_record(block: &str, snapshot: Option<NotifySnapshot>) -> OwnedGroup {
        OwnedGroup {
            event: if snapshot.is_some() {
                "toml_notify_pending"
            } else {
                "toml_notify"
            }
            .into(),
            command: "notify".into(),
            fingerprint: crate::work::sha256_hex(block.as_bytes()),
            created_event: false,
            created_hooks: false,
            kind: None,
            notify_snapshot: snapshot,
        }
    }

    pub(crate) fn set_notify(&mut self, block: Option<&str>) {
        let record = block.map(|block| Self::notify_record(block, None));
        if self
            .groups
            .iter()
            .filter(|record| record.is_notify())
            .eq(record.iter())
        {
            return;
        }
        self.retain(|record| !record.is_notify());
        if let Some(record) = record {
            self.groups.push(record);
            self.changed = true;
        }
    }

    pub(crate) fn stage_notify(&mut self, block: &str, settings: &str, file: SettingsIdentity) {
        self.groups.push(Self::notify_record(
            block,
            Some(NotifySnapshot {
                fingerprint: crate::work::sha256_hex(settings.as_bytes()),
                file,
            }),
        ));
        self.changed = true;
    }

    /// The events this ledger records a handler of kind `agent` for that `known` says its profile
    /// could have generated, in recorded order. An older record without a kind counts only when
    /// its command names the kind (a mapped `hook` event): a `report` or `subagent` command is the
    /// same text for every kind, so such a record is left alone rather than guessed.
    fn recorded_events(&self, agent: &str, known: impl Fn(&str, &str) -> bool) -> Vec<String> {
        let mut events: Vec<String> = Vec::new();
        for record in &self.groups {
            let named = match &record.kind {
                Some(kind) => kind == agent,
                None => record.command == command(agent, &record.event, HOOK),
            };
            if !record.is_notify()
                && named
                && known(&record.event, &record.command)
                && !events.contains(&record.event)
            {
                events.push(record.event.clone());
            }
        }
        events
    }

    /// Writes the kind into an older record (none recorded) that `owner` has just kept as its own
    /// for `event`, so later edits need not establish it again.
    fn adopt(&mut self, event: &str, owner: Owner<'_>, known: impl Fn(&str, &str) -> bool) {
        let Owner::Kind { name, .. } = owner else {
            return;
        };
        for record in &mut self.groups {
            if record.kind.is_none()
                && record.event == event
                && known(event, &record.command)
                && record.owned_by(owner)
            {
                record.kind = Some(name.to_owned());
                self.changed = true;
            }
        }
    }

    fn path(state: &Path, target: &Path, parent: &std::fs::File) -> Result<PathBuf, ErrorBody> {
        use std::os::unix::fs::MetadataExt;
        let io = |e: std::io::Error| err("io", format!("hook ownership: {e}"));
        let canonical = target
            .parent()
            .unwrap_or(Path::new("."))
            .canonicalize()
            .map_err(io)?;
        let named = std::fs::metadata(&canonical).map_err(io)?;
        let verified = parent.metadata().map_err(io)?;
        if (named.dev(), named.ino()) != (verified.dev(), verified.ino()) {
            return Err(err(
                "refused",
                "hook settings directory changed during the edit",
            ));
        }
        let key = canonical.join(target.file_name().unwrap_or_default());
        let hash = crate::work::sha256_hex(key.as_os_str().as_encoded_bytes());
        Ok(state.join("hook-ownership").join(format!("{hash}.json")))
    }

    pub(crate) fn load(
        state: &Path,
        target: &Path,
        parent: Option<&std::fs::File>,
    ) -> Result<Self, ErrorBody> {
        let Some(parent) = parent else {
            return Ok(Self::default());
        };
        let path = Self::path(state, target, parent)?;
        let groups = match crate::private::read_bounded_following(&path, MAX_FILE) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| err("io", format!("invalid hook ownership record: {e}")))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(err("io", format!("could not read hook ownership: {e}"))),
        };
        Ok(Self {
            groups,
            ..Self::default()
        })
    }

    pub(crate) fn prepare(
        &self,
        state: &Path,
        target: &Path,
        parent: &std::fs::File,
    ) -> Result<Option<(PathBuf, Vec<u8>)>, ErrorBody> {
        if !self.changed {
            return Ok(None);
        }
        let path = Self::path(state, target, parent)?;
        let bytes = serde_json::to_vec(&self.groups)
            .map_err(|e| err("io", format!("could not encode hook ownership: {e}")))?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(err("limit", "hook ownership record exceeds size limit"));
        }
        Ok(Some((path, bytes)))
    }

    pub(crate) fn save(prepared: Option<(PathBuf, Vec<u8>)>) -> Result<(), ErrorBody> {
        if let Some((path, bytes)) = prepared {
            crate::private::write_durable(&path, &bytes)
                .map_err(|e| err("io", format!("could not save hook ownership: {e}")))?;
        }
        Ok(())
    }

    fn retain(&mut self, keep: impl FnMut(&OwnedGroup) -> bool) {
        let count = self.groups.len();
        self.groups.retain(keep);
        self.changed |= count != self.groups.len();
    }
}

pub(crate) const UNRECORDED_HOOKS_NOTE: &str = "Kept unrecorded hooks as your own entries. This includes hooks installed by older Seyal builds. To remove one, edit the listed event in the settings file and delete its command by hand.";

fn group_fingerprint(group: &Value) -> String {
    crate::work::sha256_hex(group.to_string().as_bytes())
}

fn validate_json_hooks(doc: &Value, shape: HookShape) -> Result<(), ErrorBody> {
    let root = doc
        .as_object()
        .ok_or_else(|| err("refused", "settings must be a JSON object"))?;
    let Some(hooks) = root.get("hooks") else {
        return Ok(());
    };
    let hooks = hooks
        .as_object()
        .ok_or_else(|| err("refused", "hooks must be an object"))?;
    for (event, list) in hooks {
        let list = list
            .as_array()
            .ok_or_else(|| err("refused", format!("hooks.{event} must be an array")))?;
        for (group_index, group) in list.iter().enumerate() {
            let group = group.as_object().ok_or_else(|| {
                err(
                    "refused",
                    format!("hooks.{event}[{group_index}] must be an object"),
                )
            })?;
            let commands: &[Value] = match shape {
                HookShape::Nested => group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        err(
                            "refused",
                            format!("hooks.{event}[{group_index}].hooks must be an array"),
                        )
                    })?,
                HookShape::Flat => std::slice::from_ref(&list[group_index]),
            };
            let key = shape.command_key();
            for (command_index, command) in commands.iter().enumerate() {
                let at = match shape {
                    HookShape::Nested => {
                        format!("hooks.{event}[{group_index}].hooks[{command_index}]")
                    }
                    HookShape::Flat => format!("hooks.{event}[{group_index}]"),
                };
                // Only a command handler is read here. Others (http, prompt, agent, whatever the
                // agent adds next) keep their own fields and pass through untouched.
                let handler = command
                    .as_object()
                    .ok_or_else(|| err("refused", format!("{at} must be an object")))?;
                let kind = handler.get("type").map(Value::as_str);
                let runs_command = match kind {
                    Some(Some(kind)) => kind == "command",
                    Some(None) => false,
                    None => handler.contains_key(key),
                };
                // A flat handler may name its command for another shell only, so a missing key
                // is allowed there; a present one must be text.
                let bad_command = match shape {
                    HookShape::Nested => !handler.get(key).is_some_and(Value::is_string),
                    HookShape::Flat => handler.get(key).is_some_and(|v| !v.is_string()),
                };
                // A handler that names a command must also say it is one; one with neither a
                // type nor a command is some other agent's own entry and passes through.
                if kind == Some(None) || runs_command && kind.is_none() || runs_command && bad_command
                {
                    return Err(err(
                        "refused",
                        format!(
                            "{at} must have a string type, and a string {key} when it runs a command"
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// `edit_json_hooks_for` as the older installer (`Owner::Legacy`).
pub(crate) fn edit_json_hooks(
    doc: &mut Value,
    removals: &mut Removals,
    rows: impl IntoIterator<Item = (String, Option<String>)>,
    ownership: &mut HookOwnership,
    known: impl Fn(&str, &str) -> bool,
    conflict: impl Fn(&str, &str) -> bool,
) -> Result<Vec<Value>, ErrorBody> {
    edit_json_hooks_for(
        doc,
        removals,
        rows,
        ownership,
        Owner::Legacy,
        known,
        conflict,
    )
}

/// Validate the entire hook layout before editing. Only remove a container when removing
/// an owned command emptied it. Retain the first current command in place on reinstall.
/// `owner` decides which ownership records this edit may act on (see `OwnedGroup::owned_by`).
pub(crate) fn edit_json_hooks_for(
    doc: &mut Value,
    removals: &mut Removals,
    rows: impl IntoIterator<Item = (String, Option<String>)>,
    ownership: &mut HookOwnership,
    owner: Owner<'_>,
    known: impl Fn(&str, &str) -> bool,
    conflict: impl Fn(&str, &str) -> bool,
) -> Result<Vec<Value>, ErrorBody> {
    let shape = owner.shape();
    validate_json_hooks(doc, shape)?;
    let rows: Vec<(String, Option<String>)> = rows.into_iter().collect();
    let root = doc
        .as_object_mut()
        .ok_or_else(|| err("refused", "settings must be a JSON object"))?;
    if let Some(hooks) = root.get("hooks").and_then(Value::as_object) {
        for (event, groups) in hooks {
            let commands = groups
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|group| handlers(group, shape));
            if commands
                .filter_map(|handler| hook_command(handler, shape))
                .any(|cmd| conflict(event, cmd))
            {
                return Err(err(
                    "refused",
                    "the other installer already configured report hooks; uninstall those first",
                ));
            }
        }
    }
    // A flat layout is versioned. It is added with the first hook and left in place afterwards,
    // since the file's other settings may depend on it.
    if shape == HookShape::Flat
        && rows.iter().any(|(_, wanted)| wanted.is_some())
        && !root.contains_key("version")
    {
        root.insert("version".to_owned(), json!(1));
    }
    let created = !root.contains_key("hooks");
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| err("refused", "hooks must be an object"))?;
    let mut changes = Vec::new();
    let owned_hooks = created || ownership.groups.iter().any(|record| record.created_hooks);
    for (event, wanted) in rows {
        if wanted.is_none() && !hooks.contains_key(&event) {
            ownership.retain(|record| {
                record.event != event || !known(&event, &record.command) || !record.owned_by(owner)
            });
            continue;
        }
        let owned_event = !hooks.contains_key(&event)
            || ownership.groups.iter().any(|record| {
                record.event == event && record.created_event && record.owned_by(owner)
            });
        let list = hooks
            .entry(event.clone())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| err("refused", format!("hooks.{event} must be an array")))?;
        // Only an unambiguous match can be removed. A user may have copied the entire
        // group, in which case its fingerprint matches both groups.
        let fingerprints: Vec<_> = list.iter().map(group_fingerprint).collect();
        let mut counts = std::collections::HashMap::new();
        for fingerprint in &fingerprints {
            *counts.entry(fingerprint).or_insert(0) += 1;
        }
        let mut kept = false;
        let mut removed = false;
        let mut claims: Vec<OwnedGroup> = Vec::new();
        let mut group_index = 0;
        list.retain(|group| {
            let index = group_index;
            group_index += 1;
            let fingerprint = &fingerprints[index];
            let commands = handlers(group, shape);
            let mut remove = false;
            for cmd in commands
                .iter()
                .filter_map(|handler| hook_command(handler, shape))
                .filter(|cmd| known(&event, cmd))
            {
                let matching = |record: &&OwnedGroup| {
                    record.event == event
                        && record.command == cmd
                        && record.fingerprint == *fingerprint
                };
                let recorded = counts[fingerprint] == 1
                    && ownership
                        .groups
                        .iter()
                        .filter(matching)
                        .any(|record| record.owned_by(owner));
                // Another kind's recorded entry is neither ours nor the user's. A handler both
                // kinds want is shared: each records its own claim, and the group goes only with
                // the last one.
                let theirs = ownership
                    .groups
                    .iter()
                    .filter(matching)
                    .any(|record| record.kind.is_some() && !record.owned_by(owner));
                let wants = wanted.as_deref() == Some(cmd);
                if recorded && !wants && !theirs {
                    remove = true;
                } else {
                    kept |= wants;
                    if recorded && !wants {
                        changes.push(
                            json!({"event": event, "command": cmd, "action": "released"}),
                        );
                    } else if wants
                        && !recorded
                        && theirs
                        && counts[fingerprint] == 1
                        && let Some(kind) = owner.kind()
                    {
                        // The claim inherits whether the event list and `hooks` were created by
                        // Seyal, so the last owner removes what the first one created.
                        claims.push(OwnedGroup {
                            event: event.clone(),
                            command: cmd.to_owned(),
                            fingerprint: fingerprint.clone(),
                            created_event: ownership
                                .groups
                                .iter()
                                .filter(matching)
                                .any(|record| record.created_event),
                            created_hooks: ownership
                                .groups
                                .iter()
                                .filter(matching)
                                .any(|record| record.created_hooks),
                            kind: Some(kind.to_owned()),
                            notify_snapshot: None,
                        });
                        changes.push(json!({"event": event, "command": cmd, "action": "shared"}));
                    }
                    if !recorded && !theirs {
                        let entry = json!({"event": event, "command": cmd});
                        if !ownership.kept_user_entries.contains(&entry) {
                            ownership.kept_user_entries.push(entry);
                        }
                    }
                }
            }
            if remove {
                // Inserted groups contain only the single recorded command. The matching
                // fingerprint therefore also verifies that no group metadata will be lost.
                removals
                    .entry(vec!["hooks".to_owned(), event.clone()])
                    .or_default()
                    .push(index);
                removed = true;
                changes.push(json!({"event": event, "command": commands.first().and_then(|h| h.get(shape.command_key())), "action": "removed"}));
            }
            !remove
        });
        ownership.changed |= !claims.is_empty();
        ownership.groups.extend(claims);
        ownership.retain(|record| {
            record.event != event
                || !known(&event, &record.command)
                || !record.owned_by(owner)
                || (wanted.as_deref() == Some(&record.command)
                    && counts.get(&record.fingerprint) == Some(&1))
        });
        ownership.adopt(&event, owner, &known);
        if let Some(wanted) = wanted {
            if !kept {
                let group = new_entry(&wanted, shape);
                ownership.changed = true;
                ownership.groups.push(OwnedGroup {
                    event: event.clone(),
                    command: wanted.clone(),
                    created_event: owned_event,
                    created_hooks: owned_hooks,
                    fingerprint: group_fingerprint(&group),
                    kind: owner.kind().map(str::to_owned),
                    notify_snapshot: None,
                });
                list.push(group);
                changes.push(json!({"event": event, "command": wanted, "action": "added"}));
            }
        } else if owned_event && removed && list.is_empty() {
            hooks.remove(&event);
        }
    }
    if hooks.is_empty() && owned_hooks {
        root.remove("hooks");
    }
    Ok(changes)
}

/// Installing without the opt-in event removes any previously installed copy of it.
pub fn merge(
    doc: &Value,
    agent: &str,
    profile: &HookProfile,
    install: bool,
    post_tool: bool,
) -> Result<Value, ErrorBody> {
    merge_with_spans(
        doc,
        agent,
        profile,
        install,
        post_tool,
        false,
        &mut Removals::new(),
        &mut HookOwnership::default(),
    )
    .map(|(doc, _)| doc)
}

/// `shared`: another kind's profile names the same settings file (see `Owner::Kind`).
#[allow(clippy::too_many_arguments, reason = "one edit, every input named")]
fn merge_with_spans(
    doc: &Value,
    agent: &str,
    profile: &HookProfile,
    install: bool,
    post_tool: bool,
    shared: bool,
    removals: &mut Removals,
    ownership: &mut HookOwnership,
) -> Result<(Value, Vec<Value>), ErrorBody> {
    let mut out = doc.clone();
    let known = |event: &str, cmd: &str| profile_commands(agent, event).any(|c| c == cmd);
    let mut rows: Vec<(String, Option<String>)> = profile
        .events
        .iter()
        .map(|e| {
            let wanted = install && (post_tool || !profile.opt_in(&e.event));
            (
                e.event.clone(),
                wanted.then(|| command(agent, &e.event, &e.report)),
            )
        })
        .collect();
    // An event an earlier profile of this kind installed and this one dropped still has its
    // recorded handler in the file: it stays on the list so that handler is removed, never left
    // running. Another kind's records sharing the file are not this kind's to remove.
    for event in ownership.recorded_events(agent, known) {
        if !rows.iter().any(|(e, _)| *e == event) {
            rows.push((event, None));
        }
    }
    let owner = Owner::Kind {
        name: agent,
        shared,
        shape: profile.shape,
    };
    let changes = edit_json_hooks_for(
        &mut out,
        removals,
        rows,
        ownership,
        owner,
        known,
        |_, cmd| install && crate::agents::integ::is_legacy_command(cmd),
    )?;
    Ok((out, changes))
}

#[derive(Deserialize)]
struct A {
    agent: String,
    #[serde(default)]
    confirm: bool,
}

/// What `hooks.install` says when no command-line client can be resolved: the hooks it writes run
/// `$SEYAL_CLI`, so without one they do nothing and the agent's state is only what its screen
/// shows.
pub(crate) const NO_CLI_WARNING: &str = "no seyalctl was found next to this program or at the path in SEYAL_CLI, so the installed hooks cannot report anything yet; install seyalctl (it ships with the app) or set SEYAL_CLI to its path";

/// The warning an install carries: hooks that cannot find a CLI report nothing.
fn install_warning(install: bool, cli: Option<&str>) -> Option<&'static str> {
    (install && cli.is_none()).then_some(NO_CLI_WARNING)
}

fn home() -> Result<PathBuf, ErrorBody> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| err("invalid_state", "HOME is not set"))
}

/// Opens the home directory without following a symlink at any component.
fn open_home(home: &Path) -> Result<std::fs::File, ErrorBody> {
    let anchor = rustix::fs::open(
        if home.is_absolute() { "/" } else { "." },
        settings_directory_flags(),
        rustix::fs::Mode::empty(),
    )
    .map(std::fs::File::from)
    .map_err(settings_dir_error)?;
    let mut components = Vec::new();
    for component in home.components() {
        match component {
            std::path::Component::RootDir | std::path::Component::CurDir => {}
            std::path::Component::Normal(name) => components.push(name),
            _ => return Err(err("refused", "invalid hook settings home path")),
        }
    }
    let home = settings_parent(&anchor, components, false)?
        .ok_or_else(|| err("io", "hook settings home directory does not exist"))?;
    Ok(home)
}

fn run(
    home: &Path,
    state: &Path,
    profile: Option<&HookProfile>,
    a: &A,
    install: bool,
    post_tool: bool,
    shared: bool,
) -> CallResult {
    let profile = profile.ok_or_else(|| {
        err(
            "invalid_params",
            "that agent kind has no hook profile; add `hooks` to its manifest entry",
        )
    })?;
    let file = target(profile, home);
    let (name, directories) = profile
        .settings
        .split_last()
        .ok_or_else(|| err("invalid_params", "missing hook settings filename"))?;
    let home = open_home(home)?;
    let directories = directories.iter().map(std::ffi::OsStr::new);
    let parent = settings_parent(&home, directories.clone(), false)?;
    let _lock = if a.confirm {
        parent.as_ref().map(lock_settings).transpose()?
    } else {
        None
    };
    let before = match &parent {
        Some(dir) => read_settings_at(dir, Path::new(name), MAX_FILE)?,
        None => None,
    };
    let original = before.as_ref().map(|(text, _)| text.as_str());
    let doc = parse_json_settings(original)?;
    let mut removals = Removals::new();
    let mut ownership = HookOwnership::load(state, &file, parent.as_ref())?;
    let (merged, changes) = merge_with_spans(
        &doc,
        &a.agent,
        profile,
        install,
        post_tool,
        shared,
        &mut removals,
        &mut ownership,
    )?;
    let would_change = merged != doc;
    // A claim on a handler another kind installed, a release of one it still uses, or a kind
    // written into an older record changes only Seyal's private ledger.
    let would_record = !would_change && ownership.changed && parent.is_some();
    let after_text =
        rewrite_json_settings(original, &doc, &merged, &removals, true, profile.shape)?;
    let mut r = json!({"agent": a.agent, "file": file.display().to_string(), "would_change": would_change,
        "applied": false, "changes": changes});
    if !ownership.kept_user_entries.is_empty() {
        r["kept_user_entries"] = json!(ownership.kept_user_entries);
        r["ownership_note"] = json!(UNRECORDED_HOOKS_NOTE);
    }
    if !a.confirm || !would_change {
        if a.confirm {
            if let Some(parent) = &parent {
                HookOwnership::save(ownership.prepare(state, &file, parent)?)?;
            }
            if would_record {
                r["recorded"] = json!(true);
                r["note"] = json!("settings already up to date; ownership recorded");
            } else {
                r["note"] = json!("already up to date");
            }
        } else if would_record {
            r["would_record"] = json!(true);
            r["note"] = json!(
                "dry run: the settings file would not change, but Seyal's record of which kinds use its hooks would; repeat with confirm:true to record it"
            );
        } else {
            r["note"] = json!("dry run: nothing written; repeat with confirm:true to apply");
        }
        return Ok(r);
    }
    let parent = match parent {
        Some(dir) => dir,
        None => settings_parent(&home, directories, true)?
            .ok_or_else(|| err("io", "could not create settings directory"))?,
    };
    let _new_lock = if _lock.is_none() {
        Some(lock_settings(&parent)?)
    } else {
        None
    };
    let prepared = ownership.prepare(state, &file, &parent)?;
    if commit_locked_settings(
        &parent,
        &file,
        before.as_ref(),
        &after_text,
        MAX_FILE,
        ".before-seyal",
        prepared,
    )? {
        r["backup"] = json!(
            file.with_file_name(format!("{name}.before-seyal"))
                .display()
                .to_string()
        );
    }
    r["applied"] = json!(true);
    Ok(r)
}

fn settings_directory_flags() -> rustix::fs::OFlags {
    use rustix::fs::OFlags;
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

fn settings_dir_error(e: rustix::io::Errno) -> ErrorBody {
    use rustix::io::Errno;
    let code = if matches!(e, Errno::LOOP | Errno::NOTDIR) {
        "refused"
    } else {
        "io"
    };
    err(code, format!("could not open hook settings directory: {e}"))
}

fn settings_parent<'a>(
    home: &std::fs::File,
    directories: impl IntoIterator<Item = &'a std::ffi::OsStr>,
    create: bool,
) -> Result<Option<std::fs::File>, ErrorBody> {
    use rustix::fs::{Mode, mkdirat, openat};
    use rustix::io::Errno;
    let mut dir = home.try_clone().map_err(|e| err("io", e.to_string()))?;
    for name in directories {
        let open = || openat(&dir, name, settings_directory_flags(), Mode::empty());
        let fd = match open() {
            Err(Errno::NOENT) if !create => return Ok(None),
            Err(Errno::NOENT) => {
                match mkdirat(&dir, name, Mode::from_raw_mode(0o700)) {
                    Ok(()) | Err(Errno::EXIST) => {}
                    Err(e) => return Err(settings_dir_error(e)),
                }
                open()
            }
            result => result,
        };
        dir = std::fs::File::from(fd.map_err(settings_dir_error)?);
    }
    Ok(Some(dir))
}

pub(crate) fn open_settings_parent(
    path: &Path,
    create: bool,
) -> Result<Option<std::fs::File>, ErrorBody> {
    use std::path::Component;
    let anchor = rustix::fs::open(
        if path.is_absolute() { "/" } else { "." },
        settings_directory_flags(),
        rustix::fs::Mode::empty(),
    )
    .map(std::fs::File::from)
    .map_err(settings_dir_error)?;
    let parent = path
        .parent()
        .ok_or_else(|| err("invalid_params", "missing settings parent"))?;
    let mut directories = Vec::new();
    for component in parent.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(name) => directories.push(name),
            _ => return Err(err("refused", "invalid settings parent path")),
        }
    }
    settings_parent(&anchor, directories, create)
}

pub(crate) fn lock_settings(dir: &std::fs::File) -> Result<std::os::fd::OwnedFd, ErrorBody> {
    use rustix::fs::{FlockOperation, Mode, OFlags, flock, fstat, openat};
    let io = |e: rustix::io::Errno| err("io", e.to_string());
    let fd = openat(
        dir,
        ".seyal-settings.lock",
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(io)?;
    let stat = fstat(&fd).map_err(io)?;
    if rustix::fs::FileType::from_raw_mode(stat.st_mode) != rustix::fs::FileType::RegularFile {
        return Err(err("refused", "settings lock is not a regular file"));
    }
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match flock(&fd, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(fd),
            Err(rustix::io::Errno::WOULDBLOCK | rustix::io::Errno::INTR) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(err("busy", "hook settings are locked by another action"));
                }
                std::thread::sleep(remaining.min(Duration::from_millis(50)));
            }
            Err(e) => return Err(io(e)),
        }
    }
}

impl Runtime {
    pub(crate) fn hook_ownership_state(&self) -> PathBuf {
        self.st.dir.clone().unwrap_or_else(Self::default_state_dir)
    }

    pub(crate) fn hooks_call(&self, m: &str, p: Value) -> CallResult {
        let a: A = params(p)?;
        let post_tool = self
            .settings
            .locked()
            .get("agent.hook_post_tool")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let (profile, shared) = self.x_inner(|i| {
            let kinds = &i.manifest.active.manifest.kinds;
            let profile = kinds.get(&a.agent).and_then(|k| k.hooks.clone());
            // Another kind's profile writes the same file: the commands both generate cannot tell
            // an older ownership record without a kind apart.
            let shared = profile.as_ref().is_some_and(|p| {
                !p.settings.is_empty()
                    && kinds.iter().any(|(name, k)| {
                    *name != a.agent && k.hooks.as_ref().is_some_and(|o| o.settings == p.settings)
                })
            });
            (profile, shared)
        });
        let install = m == "hooks.install";
        let state = self.hook_ownership_state();
        let mut result = match profile.as_ref().and_then(|p| p.plugin.as_ref()) {
            Some(plugin) => plugin::run(&home()?, &state, &a.agent, plugin, a.confirm, install)?,
            None => run(
                &home()?,
                &state,
                profile.as_ref(),
                &a,
                install,
                post_tool,
                shared,
            )?,
        };
        if let Some(warning) =
            install_warning(install, crate::platform::process::cli_path().as_deref())
        {
            result["warning"] = json!(warning);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod settings_transaction_tests {
    use super::*;

    #[test]
    fn legacy_commit_refuses_a_swapped_parent_for_json_and_toml() {
        let root = super::tests::tmp("transaction-parent")
            .canonicalize()
            .unwrap();
        let parent = root.join("settings");
        let moved = root.join("moved");
        let other = root.join("other");
        for dir in [&parent, &other] {
            std::fs::create_dir(dir).unwrap();
            std::fs::write(dir.join("settings.json"), "{}").unwrap();
            std::fs::write(dir.join("settings.toml"), "value = 1").unwrap();
        }
        let dir = open_settings_parent(&parent.join("settings.json"), false)
            .unwrap()
            .unwrap();
        let _lock = lock_settings(&dir).unwrap();
        let files = [("settings.json", "{}"), ("settings.toml", "value = 1")];
        let snapshots =
            files.map(|(name, _)| read_settings_at(&dir, Path::new(name), MAX_FILE).unwrap());
        std::fs::rename(&parent, &moved).unwrap();
        std::os::unix::fs::symlink(&other, &parent).unwrap();
        for ((name, contents), snapshot) in files.into_iter().zip(snapshots) {
            let error = commit_locked_settings(
                &dir,
                &parent.join(name),
                snapshot.as_ref(),
                "changed",
                MAX_FILE,
                ".seyal.bak",
                None,
            )
            .unwrap_err();
            assert_eq!(error.code, "refused");
            for directory in [&moved, &other] {
                assert_eq!(
                    std::fs::read_to_string(directory.join(name)).unwrap(),
                    contents
                );
                assert!(!directory.join(format!("{name}.seyal.bak")).exists());
            }
        }
    }

    #[test]
    fn tracked_commit_refuses_a_byte_identical_replacement_during_preparation() {
        let root = super::tests::tmp("transaction-identity")
            .canonicalize()
            .unwrap();
        let target = root.join("settings.toml");
        let original = "value = 1";
        std::fs::write(&target, original).unwrap();
        let dir = open_settings_parent(&target, false).unwrap().unwrap();
        let _lock = lock_settings(&dir).unwrap();
        let snapshot = read_settings_with_identity_at(&dir, Path::new("settings.toml"), MAX_FILE)
            .unwrap()
            .unwrap();
        let error = commit_locked_settings_with(
            &dir,
            &target,
            SettingsPrior {
                snapshot: Some((snapshot.text.as_str(), snapshot.mode)),
                identity: Some(snapshot.identity),
            },
            "value = 2",
            MAX_FILE,
            ".seyal.bak",
            |_| {
                let replacement = root.join("editor-copy.toml");
                std::fs::write(&replacement, original).unwrap();
                std::fs::rename(replacement, &target).unwrap();
                Ok(None)
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "conflict");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), original);
        assert!(!root.join("settings.toml.seyal.bak").exists());
    }

    #[test]
    fn commit_preserves_an_external_edit_after_the_snapshot() {
        let root = super::tests::tmp("transaction-update")
            .canonicalize()
            .unwrap();
        let path = root.join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        let dir = open_settings_parent(&path, false).unwrap().unwrap();
        let _lock = lock_settings(&dir).unwrap();
        let snapshot = read_settings_at(&dir, Path::new("settings.json"), MAX_FILE).unwrap();
        let provider_edit = r#"{"preference":true}"#;
        std::fs::write(&path, provider_edit).unwrap();
        let error = commit_locked_settings(
            &dir,
            &path,
            snapshot.as_ref(),
            r#"{"hooks":{}}"#,
            MAX_FILE,
            ".before-seyal",
            None,
        )
        .unwrap_err();
        assert_eq!(
            error.message,
            "settings changed during the edit; nothing was written"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), provider_edit);
        assert!(!path.with_file_name("settings.json.before-seyal").exists());
    }
}
