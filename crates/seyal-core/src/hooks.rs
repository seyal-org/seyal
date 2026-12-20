//! Agent hook installer: `hooks.install` / `hooks.uninstall` add or remove the hooks that make
//! an agent CLI report its state to Seyal (`$SEYAL_CLI agent report <state>`), in the agent's own
//! settings file (named by the kind's manifest `hooks` profile; `~/.claude/settings.json` and
//! `~/.codex/hooks.json` for the built-in ones). Nothing is written without
//! `confirm`; without it the change is shown as a diff. The first edit keeps a `.before-seyal`
//! copy. Reinstall and uninstall remove only groups still matching a private ownership record.
//!
//! Events that need the hook's JSON (`$SEYAL_CLI agent hook <kind> <event>`) are mapped by the
//! kind's `hooks` profile in the agent manifest (`agents::manifest`): which payload value means an
//! approval, a question or background work. Only what the agent's own event says is claimed; an
//! event with no rule changes nothing. Where each agent's settings file is and which events get a
//! hook is the same profile, so a kind with a manifest entry needs no Rust here.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    agent::{State, WaitKind},
    agents::manifest::{HookOut, HookProfile, HookWait},
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, params},
};

/// Ends every profile command we write.
const MARK: &str = "# seyal-hook";
mod json_spans;
pub(crate) use json_spans::Removals;

pub(crate) const MAX_FILE: u64 = 4 * 1024 * 1024;

/// What an installed event runs: `report <state>`, `subagent start|stop`, or `hook`, which maps
/// the event's JSON with the profile's rules.
const HOOK: &str = "hook";

/// The event installed only when `agent.hook_post_tool` is on: it runs a process after every tool
/// call, so it is opt-in. It is the precise signal that a permission request was answered.
const OPT_IN: &str = "PostToolUse";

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

/// What the event `event` with this JSON `payload` reports under `profile`; `None` when no row
/// matches (the event is not one we know, or a notification type that says nothing about state).
pub fn map_event(profile: &HookProfile, event: &str, payload: &Value) -> Option<Mapped> {
    let rule = profile.rules.iter().find(|r| {
        r.event == event
            && r.when.as_ref().is_none_or(|w| {
                payload[w.field.as_str()]
                    .as_str()
                    .is_some_and(|v| w.values.iter().any(|x| x == v))
            })
    })?;
    let field = |f: &str| payload[f].as_str();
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
                .and_then(|f| payload[f].as_array())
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

/// The part of a hook's JSON a profile can read, bounded: top-level string fields (cut to 8 KiB)
/// and lists of objects (at most 32, keeping only their short `type`, `status`, `description` and
/// `summary` strings), at most 32 fields. Nothing else of a payload (tool input, transcript contents) is
/// carried on; a transcript's path is a string field like any other. The hook process cuts it before sending and the daemon cuts it again on receipt.
pub fn bound_fields(payload: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for (k, v) in payload.as_object().into_iter().flatten() {
        if out.len() >= MAX_FIELDS {
            break;
        }
        match v {
            Value::String(t) if k.len() <= 64 => {
                out.insert(k.clone(), json!(crate::platform::clip(t, MAX_TEXT)));
            }
            Value::Array(list) if k.len() <= 64 => {
                let tasks: Vec<Value> = list
                    .iter()
                    .filter_map(Value::as_object)
                    .take(MAX_TASKS)
                    .map(|o| {
                        let keep = ["type", "status", "description", "summary"];
                        let m: serde_json::Map<String, Value> = keep
                            .iter()
                            .filter_map(|f| {
                                let t = o.get(*f)?.as_str()?;
                                Some((
                                    f.to_string(),
                                    json!(crate::platform::clip(t, MAX_TASK_TEXT)),
                                ))
                            })
                            .collect();
                        Value::Object(m)
                    })
                    .collect();
                out.insert(k.clone(), Value::Array(tasks));
            }
            _ => {}
        }
    }
    Value::Object(out)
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

/// Open without following a final symlink or blocking on a special file. Bound the read
/// itself in case the file grows after opening.
pub(crate) fn read_settings_at(
    dir: impl std::os::fd::AsFd,
    path: &Path,
    limit: u64,
) -> Result<Option<(String, u32)>, ErrorBody> {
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
        .map(|text| Some((text, metadata.permissions().mode() & 0o777)))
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
) -> Result<String, ErrorBody> {
    json_spans::rewrite(
        original.filter(|text| !text.is_empty()).unwrap_or("{}"),
        before,
        after,
        removals,
        final_newline,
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

fn hook_command(value: &Value) -> Option<&str> {
    (value.get("type")?.as_str()? == "command")
        .then(|| value.get("command")?.as_str())
        .flatten()
}

#[derive(serde::Serialize, Deserialize, PartialEq, Eq)]
struct OwnedGroup {
    event: String,
    command: String,
    fingerprint: String,
    #[serde(default)]
    created_event: bool,
    #[serde(default)]
    created_hooks: bool,
}

#[derive(Default)]
pub(crate) struct HookOwnership {
    groups: Vec<OwnedGroup>,
    changed: bool,
    pub(crate) kept_user_entries: Vec<Value>,
}

impl HookOwnership {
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
        let groups = match crate::private::read_bounded(&path, MAX_FILE) {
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

fn validate_json_hooks(doc: &Value) -> Result<(), ErrorBody> {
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
            let commands = group
                .get("hooks")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    err(
                        "refused",
                        format!("hooks.{event}[{group_index}].hooks must be an array"),
                    )
                })?;
            for (command_index, command) in commands.iter().enumerate() {
                if command.get("type").and_then(Value::as_str).is_none()
                    || command.get("command").and_then(Value::as_str).is_none()
                {
                    return Err(err(
                        "refused",
                        format!(
                            "hooks.{event}[{group_index}].hooks[{command_index}] must be an object with string type and command fields"
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Validate the entire hook layout before editing. Only remove a container when removing
/// an owned command emptied it. Retain the first current command in place on reinstall.
pub(crate) fn edit_json_hooks(
    doc: &mut Value,
    removals: &mut Removals,
    rows: impl IntoIterator<Item = (String, Option<String>)>,
    ownership: &mut HookOwnership,
    known: impl Fn(&str, &str) -> bool,
    conflict: impl Fn(&str, &str) -> bool,
) -> Result<Vec<Value>, ErrorBody> {
    validate_json_hooks(doc)?;
    let root = doc.as_object_mut().expect("validated settings object");
    if let Some(hooks) = root.get("hooks").and_then(Value::as_object) {
        for (event, groups) in hooks {
            let commands = groups
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|group| group["hooks"].as_array().into_iter().flatten());
            if commands
                .filter_map(hook_command)
                .any(|cmd| conflict(event, cmd))
            {
                return Err(err(
                    "refused",
                    "the other installer already configured report hooks; uninstall those first",
                ));
            }
        }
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
            ownership.retain(|record| record.event != event || !known(&event, &record.command));
            continue;
        }
        let owned_event = !hooks.contains_key(&event)
            || ownership
                .groups
                .iter()
                .any(|record| record.event == event && record.created_event);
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
        let mut group_index = 0;
        list.retain(|group| {
            let index = group_index;
            group_index += 1;
            let fingerprint = &fingerprints[index];
            let Some(commands) = group.get("hooks").and_then(Value::as_array) else {
                return true;
            };
            let mut remove = false;
            for cmd in commands
                .iter()
                .filter_map(hook_command)
                .filter(|cmd| known(&event, cmd))
            {
                let recorded = counts[fingerprint] == 1
                    && ownership.groups.iter().any(|record| {
                        record.event == event
                            && record.command == cmd
                            && record.fingerprint == *fingerprint
                    });
                if recorded && wanted.as_deref() != Some(cmd) {
                    remove = true;
                } else {
                    kept |= wanted.as_deref() == Some(cmd);
                    if !recorded {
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
                changes.push(json!({"event": event, "command": group["hooks"][0]["command"], "action": "removed"}));
            }
            !remove
        });
        ownership.retain(|record| {
            record.event != event
                || !known(&event, &record.command)
                || (wanted.as_deref() == Some(&record.command)
                    && counts.get(&record.fingerprint) == Some(&1))
        });
        if let Some(wanted) = wanted {
            if !kept {
                let group = json!({"hooks": [{"type": "command", "command": wanted}]});
                ownership.changed = true;
                ownership.groups.push(OwnedGroup {
                    event: event.clone(),
                    command: wanted.clone(),
                    created_event: owned_event,
                    created_hooks: owned_hooks,
                    fingerprint: group_fingerprint(&group),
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
        &mut Removals::new(),
        &mut HookOwnership::default(),
    )
    .map(|(doc, _)| doc)
}

fn merge_with_spans(
    doc: &Value,
    agent: &str,
    profile: &HookProfile,
    install: bool,
    post_tool: bool,
    removals: &mut Removals,
    ownership: &mut HookOwnership,
) -> Result<(Value, Vec<Value>), ErrorBody> {
    let mut out = doc.clone();
    let rows = profile.events.iter().map(|e| {
        let wanted = install && (post_tool || e.event != OPT_IN);
        (
            e.event.clone(),
            wanted.then(|| command(agent, &e.event, &e.report)),
        )
    });
    let changes = edit_json_hooks(
        &mut out,
        removals,
        rows,
        ownership,
        |event, cmd| profile_commands(agent, event).any(|generated| generated == cmd),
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
pub(crate) const NO_CLI_WARNING: &str = "no seyalctl was found next to this program and SEYAL_CLI is not set, so the installed hooks cannot report anything yet; install seyalctl (it ships with the app) or set SEYAL_CLI to its path";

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

fn run(
    home: &Path,
    state: &Path,
    profile: Option<&HookProfile>,
    a: &A,
    install: bool,
    post_tool: bool,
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
        &mut removals,
        &mut ownership,
    )?;
    let would_change = merged != doc;
    let after_text = rewrite_json_settings(original, &doc, &merged, &removals, true)?;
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
            r["note"] = json!("already up to date");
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

pub(crate) fn commit_locked_settings(
    dir: &std::fs::File,
    path: &Path,
    snapshot: Option<&(String, u32)>,
    proposed: &str,
    limit: u64,
    suffix: &str,
    ownership: Option<(PathBuf, Vec<u8>)>,
) -> Result<bool, ErrorBody> {
    use std::os::unix::fs::MetadataExt;
    let name = path
        .file_name()
        .ok_or_else(|| err("invalid_params", "missing settings filename"))?;
    check_output_size(proposed, limit)?;
    let hash = |snapshot: Option<&(String, u32)>| {
        snapshot.map(|(text, _)| crate::work::sha256_hex(text.as_bytes()))
    };
    let expected = hash(snapshot);
    let conflict = || {
        err(
            "conflict",
            "settings changed during the edit; nothing was written",
        )
    };
    let check = || {
        let current_parent = open_settings_parent(path, false)?.ok_or_else(conflict)?;
        let metadata = |file: &std::fs::File| file.metadata().map_err(|e| err("io", e.to_string()));
        let original_dir = metadata(dir)?;
        let current_dir = metadata(&current_parent)?;
        if (original_dir.dev(), original_dir.ino()) != (current_dir.dev(), current_dir.ino()) {
            return Err(conflict());
        }
        let current = read_settings_at(dir, Path::new(name), limit).map_err(|_| conflict())?;
        if hash(current.as_ref()) != expected {
            return Err(conflict());
        }
        Ok(())
    };
    check()?;
    let previous = ownership
        .as_ref()
        .map(
            |(path, _)| match crate::private::read_bounded(path, MAX_FILE) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(err("io", format!("could not read hook ownership: {e}"))),
            },
        )
        .transpose()?;
    let mut backup = name.to_owned();
    backup.push(suffix);
    let backed_up = if let Some((original, _)) = snapshot {
        let created =
            write_settings_at(dir, &backup, original.as_bytes(), 0o600, false, || Ok(()))?;
        if created {
            if let Err(e) = dir.sync_all() {
                let _ = rustix::fs::unlinkat(dir, &backup, rustix::fs::AtFlags::empty());
                return Err(err("io", e.to_string()));
            }
        } else {
            read_settings_at(dir, Path::new(&backup), limit)?.ok_or_else(conflict)?;
        }
        created
    } else {
        false
    };
    let result = (|| {
        HookOwnership::save(ownership.clone())?;
        if !write_settings_at(
            dir,
            name,
            proposed.as_bytes(),
            snapshot.map_or(0o600, |(_, mode)| *mode),
            snapshot.is_some(),
            check,
        )? {
            return Err(conflict());
        }
        Ok(())
    })();
    if let Err(error) = result {
        let backup_rollback = if backed_up {
            rustix::fs::unlinkat(dir, &backup, rustix::fs::AtFlags::empty())
        } else {
            Ok(())
        };
        if let (Some((path, bytes)), Some(previous)) = (ownership, previous)
            && crate::private::read_bounded(&path, MAX_FILE).is_ok_and(|current| current == bytes)
        {
            let rollback = match previous {
                Some(old) => crate::private::write_durable(&path, &old),
                None => std::fs::remove_file(&path),
            };
            rollback.map_err(|e| {
                err(
                    "io",
                    format!("{}; ownership rollback failed: {e}", error.message),
                )
            })?;
        }
        backup_rollback.map_err(|e| {
            err(
                "io",
                format!("{}; backup rollback failed: {e}", error.message),
            )
        })?;
        return Err(error);
    }
    dir.sync_all().map_err(|e| err("io", e.to_string()))?;
    Ok(backed_up)
}

fn write_settings_at(
    dir: &std::fs::File,
    name: &std::ffi::OsStr,
    bytes: &[u8],
    mode: u32,
    replace: bool,
    check: impl FnOnce() -> Result<(), ErrorBody>,
) -> Result<bool, ErrorBody> {
    use rustix::fs::{AtFlags, Mode, OFlags, fchmod, linkat, openat, renameat, unlinkat};
    use rustix::io::Errno;
    use std::io::Write;
    let io_error = |e: std::io::Error| err("io", e.to_string());
    let temp = format!(
        ".seyal-hooks-{}",
        crate::private::random_hex(16).map_err(io_error)?
    );
    let fd = openat(
        dir,
        temp.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::from_raw_mode(0o600),
    )
    .map_err(|e| io_error(e.into()))?;
    let mut file = std::fs::File::from(fd);
    let result = (|| {
        file.write_all(bytes).map_err(io_error)?;
        fchmod(&file, Mode::from_raw_mode(mode as _)).map_err(|e| io_error(e.into()))?;
        file.sync_all().map_err(io_error)?;
        check()?;
        if replace {
            renameat(dir, temp.as_str(), dir, name).map_err(|e| io_error(e.into()))?;
        } else {
            match linkat(dir, temp.as_str(), dir, name, AtFlags::empty()) {
                Ok(()) => {}
                Err(Errno::EXIST) => return Ok(false),
                Err(e) => return Err(io_error(e.into())),
            }
        }
        Ok(true)
    })();
    let _ = unlinkat(dir, temp.as_str(), AtFlags::empty());
    result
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
        let profile = self.x_inner(|i| {
            i.manifest
                .active
                .kind(&a.agent)
                .and_then(|k| k.hooks.clone())
        });
        let install = m == "hooks.install";
        let state = self.hook_ownership_state();
        let mut result = run(&home()?, &state, profile.as_ref(), &a, install, post_tool)?;
        if let Some(warning) =
            install_warning(install, crate::platform::process::cli_path().as_deref())
        {
            result["warning"] = json!(warning);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn tmp(name: &str) -> PathBuf {
        let d = crate::test_support::root().join(format!("syhook-{}-{name}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A built-in kind's hook profile (what the manifest ships); `None` for any other name.
    fn prof(agent: &str) -> Option<HookProfile> {
        crate::agents::manifest::Manifest::builtin()
            .kinds
            .get(agent)
            .and_then(|k| k.hooks.clone())
    }

    fn call(home: &Path, agent: &str, confirm: bool, install: bool, post: bool) -> CallResult {
        run(
            home,
            &home.join("state"),
            prof(agent).as_ref(),
            &A {
                agent: agent.into(),
                confirm,
            },
            install,
            post,
        )
    }

    fn go(home: &Path, agent: &str, install: bool, confirm: bool) -> Value {
        go_with(home, agent, install, confirm, false)
    }

    fn go_with(home: &Path, agent: &str, install: bool, confirm: bool, post_tool: bool) -> Value {
        call(home, agent, confirm, install, post_tool).unwrap()
    }

    fn map(agent: &str, event: &str, payload: Value) -> Option<(State, Option<Value>)> {
        prof(agent)
            .and_then(|p| map_event(&p, event, &payload))
            .map(|m| (m.state, m.wait))
    }

    #[test]
    fn an_install_with_no_cli_to_run_warns_and_one_with_a_cli_does_not() {
        assert_eq!(install_warning(true, None), Some(NO_CLI_WARNING));
        assert_eq!(install_warning(true, Some("/app/seyalctl")), None);
        assert_eq!(install_warning(false, None), None, "removing needs none");
        assert!(NO_CLI_WARNING.contains("seyalctl") && NO_CLI_WARNING.contains("SEYAL_CLI"));
    }

    #[test]
    fn the_notification_hook_does_not_report_every_notification_as_blocked() {
        let doc = merge(&json!({}), "claude", &prof("claude").unwrap(), true, false).unwrap();
        let cmd = doc["hooks"]["Notification"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(!cmd.contains("report blocked"), "{cmd}");
        assert!(cmd.contains("agent hook claude Notification"), "{cmd}");
        assert!(doc["hooks"]["PermissionRequest"].is_array());
    }

    #[test]
    fn each_notification_type_maps_to_its_own_state() {
        let note = |ty: &str| {
            map(
                "claude",
                "Notification",
                json!({"notification_type": ty, "message": "m"}),
            )
        };
        let (st, wait) = note("permission_prompt").unwrap();
        assert_eq!(st, State::Blocked);
        assert_eq!(wait.unwrap()["kind"], "approval");
        for ty in ["elicitation_dialog", "elicitation_url_dialog"] {
            let (st, wait) = note(ty).unwrap();
            assert_eq!(st, State::Blocked, "{ty}");
            assert_eq!(wait.unwrap()["kind"], "input", "{ty}");
        }
        // The turn is over: idle, with no wait.
        assert_eq!(note("idle_prompt"), Some((State::Idle, None)));
        // A dialog that was answered or dismissed: the agent is working again.
        for ty in ["elicitation_response", "elicitation_complete"] {
            assert_eq!(note(ty), Some((State::Working, None)), "{ty}");
        }
        // Everything else says nothing about state.
        for ty in ["auth_success", "something_new", ""] {
            assert_eq!(note(ty), None, "{ty}");
        }
        assert_eq!(map("claude", "Notification", json!({})), None);
        assert_eq!(
            map("claude", "Notification", json!({"notification_type": 5})),
            None
        );
        assert_eq!(map("claude", "Notification", Value::Null), None);
    }

    #[test]
    fn a_permission_request_is_an_approval_naming_the_tool() {
        for agent in ["claude", "codex"] {
            let (st, wait) = map(
                agent,
                "PermissionRequest",
                json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
            )
            .unwrap();
            let wait = wait.unwrap();
            assert_eq!(
                (st, &wait["kind"], &wait["detail"], &wait["confidence"]),
                (
                    State::Blocked,
                    &json!("approval"),
                    &json!("Bash"),
                    &json!("high")
                ),
                "{agent}"
            );
            assert!(wait.get("background").is_none());
            // The tool input is never carried.
            assert!(!wait.to_string().contains("ls"));
        }
        let (_, wait) = map("claude", "PermissionRequest", json!({})).unwrap();
        assert!(wait.unwrap().get("detail").is_none());
    }

    #[test]
    fn stop_with_live_background_tasks_is_idle_with_background_work() {
        let tasks = json!({"background_tasks": [
            {"type": "bash", "status": "running", "description": "npm run dev"},
            {"type": "subagent", "status": "running"},
            {"type": "bash", "status": "pending"},
            {"type": "bash", "status": "completed", "description": "done long ago"},
            {"type": "monitor", "status": "failed"},
        ]});
        let (st, wait) = map("claude", "Stop", tasks).unwrap();
        let w = wait.unwrap();
        assert_eq!(st, State::Idle);
        assert_eq!(w["kind"], "background");
        assert_eq!(
            w["background"],
            json!({"count": 3, "types": ["bash", "subagent"]})
        );
        assert_eq!(w["detail"], "npm run dev");
        // Absent, empty, all finished or malformed: plain idle.
        for p in [
            json!({}),
            json!({"background_tasks": []}),
            json!({"background_tasks": [{"type": "bash", "status": "completed"}, {"status": "killed"}]}),
            json!({"background_tasks": "none"}),
        ] {
            assert_eq!(
                map("claude", "Stop", p.clone()),
                Some((State::Idle, None)),
                "{p}"
            );
        }
        // An entry with no status is not known to be finished, so it counts.
        let (_, wait) = map(
            "claude",
            "Stop",
            json!({"background_tasks": [{"type": "bash"}]}),
        )
        .unwrap();
        assert_eq!(wait.unwrap()["background"]["count"], 1);
    }

    #[test]
    fn codex_never_claims_input_or_background() {
        let tasks = json!({"background_tasks": [{"type": "bash", "status": "running"}],
            "notification_type": "elicitation_dialog"});
        assert_eq!(
            map("codex", "Stop", tasks.clone()),
            Some((State::Idle, None))
        );
        assert_eq!(map("codex", "Notification", tasks), None);
        assert!(prof("codex").unwrap().rules.iter().all(|r| matches!(
            r.out,
            HookOut::Blocked {
                wait: HookWait::Approval,
                ..
            } | HookOut::Idle {
                background: None,
                reply: None,
            } | HookOut::Working
        )));
        // Claude-only events: rows for claude, none for codex.
        assert_eq!(
            map("claude", "StopFailure", json!({})),
            Some((
                State::Failed,
                Some(json!({"kind": "error", "confidence": "high"}))
            ))
        );
        assert_eq!(
            map("claude", "PermissionDenied", json!({})),
            Some((State::Working, None))
        );
        assert_eq!(map("codex", "StopFailure", json!({})), None);
        assert_eq!(map("codex", "PermissionDenied", json!({})), None);
        assert_eq!(map("vim", "Stop", json!({})), None);
        assert_eq!(map("claude", "SessionStart", json!({})), None);
    }

    #[test]
    fn a_stop_failure_carries_its_error_text_bounded() {
        let detail = |p: Value| {
            map("claude", "StopFailure", p)
                .and_then(|m| m.1)
                .and_then(|w| w["detail"].as_str().map(String::from))
        };
        assert_eq!(
            detail(json!({"error": "rate_limit", "error_details": "429 too many"})).as_deref(),
            Some("429 too many")
        );
        assert_eq!(
            detail(json!({"error": "rate_limit"})).as_deref(),
            Some("rate_limit")
        );
        assert_eq!(detail(json!({"error_details": "  "})), None);
        assert_eq!(detail(json!({"error_details": 7})), None);
        let long = detail(json!({"error_details": "x".repeat(60_000)})).unwrap();
        assert_eq!(long.len(), 1024);
    }

    #[test]
    fn a_stop_event_carries_what_the_agent_said_bounded() {
        let (claude, codex) = ("claude", "codex");
        let said = |agent: &str, payload: Value| {
            map_event(&prof(agent).unwrap(), "Stop", &payload)
                .unwrap()
                .reply
        };
        assert_eq!(
            said(claude, json!({"last_assistant_message": "done: 3 files"})).as_deref(),
            Some("done: 3 files")
        );
        let long = "é".repeat(20_000);
        let cut = said(claude, json!({"last_assistant_message": long})).unwrap();
        assert!(cut.len() <= 8192 && cut.chars().all(|c| c == 'é'));
        assert_eq!(said(claude, json!({"last_assistant_message": 7})), None);
        assert_eq!(said(claude, json!({"last_assistant_message": "  "})), None);
        assert_eq!(said(claude, json!({})), None);
        // Codex is not claimed to send it.
        assert_eq!(said(codex, json!({"last_assistant_message": "x"})), None);
    }

    #[test]
    fn a_second_installer_is_refused_where_the_other_one_already_reports() {
        let claude = "claude";
        let h = tmp("twice");
        let f = target(&prof(claude).unwrap(), &h);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let theirs = json!({"hooks":{"Stop":[{"hooks":[{"type":"command",
            "command":crate::agents::integ::report_cmd("idle")}]}]}})
        .to_string();
        std::fs::write(&f, &theirs).unwrap();
        let e = call(&h, claude, true, true, false).unwrap_err();
        assert_eq!(e.code, "refused");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), theirs);
    }

    #[test]
    fn symlinked_settings_directory_is_refused() {
        let home = tmp("linked-home");
        let outside = tmp("linked-outside");
        let manifest = crate::agents::manifest::Manifest::builtin();
        let (agent, profile) = manifest
            .kinds
            .iter()
            .find_map(|(name, kind)| {
                kind.hooks
                    .as_ref()
                    .filter(|p| p.settings.len() == 2)
                    .map(|p| (name, p))
            })
            .unwrap();
        let settings = target(profile, &home);
        let outside_settings = outside.join(settings.file_name().unwrap());
        std::fs::write(&outside_settings, "{}").unwrap();
        std::os::unix::fs::symlink(&outside, settings.parent().unwrap()).unwrap();

        let e = call(&home, agent, true, true, false).unwrap_err();
        assert_eq!(e.code, "refused");
        assert_eq!(std::fs::read_to_string(outside_settings).unwrap(), "{}");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1);
    }

    const JSON_HOOK_KIND: &str = "claude";

    #[test]
    fn backup_failure_does_not_install_or_record_hooks() {
        let home = tmp("failed-backup");
        let file = target(&prof(JSON_HOOK_KIND).unwrap(), &home);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let original = r#"{"theme":"blue"}"#;
        std::fs::write(&file, original).unwrap();
        std::fs::create_dir(file.with_extension("json.before-seyal")).unwrap();
        assert!(call(&home, JSON_HOOK_KIND, true, true, false).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        assert!(!home.join("state/hook-ownership").exists());
    }

    #[test]
    fn ledger_write_failure_does_not_install_hooks() {
        let home = tmp("failed-ledger");
        let file = target(&prof(JSON_HOOK_KIND).unwrap(), &home);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let original = r#"{"theme":"blue"}"#;
        std::fs::write(&file, original).unwrap();
        use std::os::unix::fs::PermissionsExt;
        let ledger_dir = home.join("state/hook-ownership");
        std::fs::create_dir_all(&ledger_dir).unwrap();
        std::fs::set_permissions(&ledger_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let error = call(&home, JSON_HOOK_KIND, true, true, false).unwrap_err();
        std::fs::set_permissions(&ledger_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            error.message.contains("could not save hook ownership"),
            "{error:?}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        assert!(!file.with_extension("json.before-seyal").exists());
    }

    #[test]
    fn a_held_settings_lock_returns_busy_without_writing() {
        let home = tmp("busy");
        let file = target(&prof(JSON_HOOK_KIND).unwrap(), &home);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{}").unwrap();
        let dir = open_settings_parent(&file, false).unwrap().unwrap();
        let _held = lock_settings(&dir).unwrap();
        let start = std::time::Instant::now();
        assert_eq!(
            call(&home, JSON_HOOK_KIND, true, true, false)
                .unwrap_err()
                .code,
            "busy"
        );
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        assert!(!file.with_extension("json.before-seyal").exists());
        assert!(!home.join("state").exists());
    }

    #[test]
    fn uninstall_preserves_preexisting_empty_hook_containers() {
        let home = tmp("empty-container");
        let file = target(&prof(JSON_HOOK_KIND).unwrap(), &home);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let original = r#"{"hooks":{"Stop":[]}}"#;
        std::fs::write(&file, original).unwrap();
        go(&home, JSON_HOOK_KIND, true, true);
        go(&home, JSON_HOOK_KIND, false, true);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);

        std::fs::write(&file, "{}").unwrap();
        go(&home, JSON_HOOK_KIND, true, true);
        go(&home, JSON_HOOK_KIND, false, true);
        let actual: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(actual, json!({}));
    }

    #[test]
    fn an_empty_settings_file_is_invalid_but_a_missing_file_can_be_created() {
        let home = tmp("zero-byte");
        let file = target(&prof(JSON_HOOK_KIND).unwrap(), &home);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "").unwrap();
        assert_eq!(
            call(&home, JSON_HOOK_KIND, true, true, false)
                .unwrap_err()
                .code,
            "refused"
        );
        assert!(std::fs::read(&file).unwrap().is_empty());
        assert!(!home.join("state").exists());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(go(&home, JSON_HOOK_KIND, true, true)["applied"], true);
    }

    #[test]
    fn dry_run_shows_only_hook_changes_and_writes_nothing() {
        let h = tmp("dry");
        let file = target(&prof(JSON_HOOK_KIND).unwrap(), &h);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let original = r#"{"token":"synthetic-secret-value"}"#;
        std::fs::write(&file, original).unwrap();
        let r = go(&h, JSON_HOOK_KIND, true, false);
        assert_eq!(r["would_change"], true);
        assert_eq!(r["applied"], false);
        assert_eq!(r["changes"][0]["action"], "added");
        assert!(!r.to_string().contains("synthetic-secret-value"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        assert!(!file.with_extension("json.before-seyal").exists());
    }

    #[test]
    fn install_is_idempotent_keeps_others_and_backs_up_once() {
        let h = tmp("inst");
        let f = h.join(".claude/settings.json");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let theirs = json!({"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "afplay done.aiff"}]}],
            "PreToolUse": [{"matcher": "Bash", "hooks": []}]}});
        std::fs::write(&f, serde_json::to_string(&theirs).unwrap()).unwrap();
        let a = go(&h, "claude", true, true);
        assert_eq!(a["applied"], true);
        let backup = h.join(".claude/settings.json.before-seyal");
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            serde_json::to_string(&theirs).unwrap()
        );
        let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(doc["model"], "x");
        assert_eq!(doc["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(
            doc["hooks"]["Stop"][0]["hooks"][0]["command"],
            "afplay done.aiff"
        );
        assert!(
            doc["hooks"]["Notification"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .contains("agent hook claude Notification")
        );
        // Again: nothing changes, the backup is the original still.
        let b = go(&h, "claude", true, true);
        assert_eq!(
            (b["would_change"].clone(), b["applied"].clone()),
            (json!(false), json!(false))
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap(),
            doc
        );
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            serde_json::to_string(&theirs).unwrap()
        );
        // Uninstall removes only ours and restores the user's content.
        let c = go(&h, "claude", false, true);
        assert_eq!(c["applied"], true);
        let back: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(back, theirs);
        assert_eq!(go(&h, "claude", false, true)["would_change"], false);
    }

    #[test]
    fn a_missing_file_is_created_and_removed_cleanly_for_codex() {
        let h = tmp("codex");
        let f = h.join(".codex/hooks.json");
        go(&h, "codex", true, true);
        let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert!(doc["hooks"]["PermissionRequest"].is_array());
        assert!(
            !h.join(".codex/hooks.json.before-seyal").exists(),
            "nothing to back up"
        );
        go(&h, "codex", false, true);
        let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(doc, json!({}));
    }

    #[test]
    fn damaged_files_and_unknown_agents_are_refused_untouched() {
        let h = tmp("bad");
        let f = h.join(".claude/settings.json");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "{ not json").unwrap();
        let e = call(&h, "claude", true, true, false).unwrap_err();
        assert_eq!(e.code, "refused");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ not json");
        std::fs::write(&f, r#"{"hooks": {"Stop": "oops"}}"#).unwrap();
        assert_eq!(
            call(&h, "claude", true, true, false).unwrap_err().code,
            "refused"
        );
        assert_eq!(
            call(&h, "vim", true, true, false).unwrap_err().code,
            "invalid_params"
        );
    }

    #[test]
    fn the_post_tool_hook_is_installed_only_on_request_and_follows_the_setting() {
        for agent in ["claude", "codex"] {
            let h = tmp(&format!("pt-{agent}"));
            let f = target(&prof(agent).unwrap(), &h);
            let read = || serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap();
            let mine = |d: &Value| {
                d["hooks"]["PostToolUse"][0]["hooks"][0]["command"]
                    .as_str()
                    .map(String::from)
            };
            go_with(&h, agent, true, true, false);
            assert!(
                read()["hooks"].get("PostToolUse").is_none(),
                "{agent}: off by default"
            );
            // Turning it on adds it; the entry maps to working and runs the hook command.
            go_with(&h, agent, true, true, true);
            let cmd = mine(&read()).unwrap();
            assert!(
                cmd.contains(&format!("agent hook {agent} PostToolUse")),
                "{cmd}"
            );
            assert_eq!(go_with(&h, agent, true, true, true)["would_change"], false);
            // Turning it off again removes only that entry, and uninstall removes it too.
            go_with(&h, agent, true, true, false);
            assert!(read()["hooks"].get("PostToolUse").is_none());
            assert!(read()["hooks"]["Stop"].is_array());
            go_with(&h, agent, true, true, true);
            go_with(&h, agent, false, true, false);
            assert_eq!(read(), json!({}), "{agent}");
        }
        assert_eq!(
            map("claude", "PostToolUse", json!({"tool_name": "Bash"})),
            Some((State::Working, None))
        );
        assert_eq!(
            map("codex", "PostToolUse", json!({})),
            Some((State::Working, None))
        );
    }

    /// What a pre-wait install of ours looked like.
    fn old_install(agent: &str) -> Value {
        let cmd = |what: &str| {
            json!([{"hooks": [{"type": "command",
            "command": format!("[ -z \"$SEYAL_CLI\" ] || \"$SEYAL_CLI\" agent report {what} >/dev/null 2>&1 || true {MARK}")}]}])
        };
        let mut hooks = json!({"UserPromptSubmit": cmd("working"), "Stop": cmd("idle")});
        hooks[if agent == "claude" {
            "Notification"
        } else {
            "PermissionRequest"
        }] = cmd("blocked");
        json!({"hooks": hooks})
    }

    #[test]
    fn older_unrecorded_profile_hooks_survive_reinstall_and_uninstall() {
        for agent in ["claude", "codex"] {
            let h = tmp(&format!("up-{agent}"));
            let f = target(&prof(agent).unwrap(), &h);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            let old = old_install(agent);
            std::fs::write(&f, old.to_string()).unwrap();
            let r = go(&h, agent, true, true);
            assert_eq!(r["applied"], true, "{agent}");
            assert!(!r["kept_user_entries"].as_array().unwrap().is_empty());
            let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
            assert_eq!(doc["hooks"]["Stop"][0], old["hooks"]["Stop"][0]);
            assert!(
                doc["hooks"]["Stop"][1]
                    .to_string()
                    .contains(&format!("agent hook {agent} Stop"))
            );
            assert_eq!(go(&h, agent, true, true)["would_change"], false, "{agent}");
            let removed = go(&h, agent, false, true);
            assert_eq!(removed["applied"], true);
            assert!(
                removed["ownership_note"]
                    .as_str()
                    .unwrap()
                    .contains("by hand")
            );
            let back: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
            assert_eq!(back, old);
        }
    }

    #[test]
    fn the_shipped_profiles_are_valid_and_forwarded_fields_are_bounded() {
        crate::agents::manifest::Manifest::builtin()
            .validate()
            .unwrap();
        let mut p = serde_json::Map::new();
        for i in 0..100 {
            p.insert(format!("a{i:03}"), json!("x"));
        }
        p.insert("zlong".into(), json!("é".repeat(20_000)));
        p.insert("num".into(), json!(7));
        let kept = bound_fields(&Value::Object(p));
        assert_eq!(kept.as_object().unwrap().len(), MAX_FIELDS);
        assert_eq!(kept["a000"], "x");
        assert!(kept.get("num").is_none() && kept.get("zlong").is_none());
        let tasks: Vec<Value> = (0..100)
            .map(|_| json!({"type": "t", "status": "running", "tool_input": "secret", "description": "d".repeat(999)}))
            .collect();
        let kept = bound_fields(
            &json!({"background_tasks": tasks, "last_assistant_message": "é".repeat(20_000)}),
        );
        let list = kept["background_tasks"].as_array().unwrap();
        assert_eq!(list.len(), MAX_TASKS);
        assert!(list[0].get("tool_input").is_none());
        assert!(list[0]["description"].as_str().unwrap().len() <= MAX_TASK_TEXT);
        assert!(kept["last_assistant_message"].as_str().unwrap().len() <= MAX_TEXT);
        assert_eq!(bound_fields(&Value::Null), json!({}));
        // What was forwarded maps like the original payload did.
        let m = map_event(
            &prof("claude").unwrap(),
            "Stop",
            &bound_fields(
                &json!({"background_tasks": [{"type": "bash", "status": "running", "x": 1}]}),
            ),
        )
        .unwrap();
        assert_eq!(m.wait.unwrap()["background"]["count"], 1);
    }

    #[test]
    fn installed_files_are_owner_only_and_an_existing_mode_is_kept() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let h = tmp("mode");
        go(&h, "claude", true, true);
        assert_eq!(mode(&h.join(".claude/settings.json")) & 0o077, 0);
        // An existing file keeps the owner's own choice, whatever it is.
        for (file, agent, preset) in [
            (".codex/hooks.json", "codex", 0o644),
            (".codex/hooks.json", "codex", 0o600),
        ] {
            let f = h.join(file);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, "{}").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(preset)).unwrap();
            go(&h, agent, true, true);
            assert_eq!(mode(&f), preset);
            go(&h, agent, false, true);
            assert_eq!(mode(&f), preset);
        }
    }
}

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
