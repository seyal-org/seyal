//! Agent integrations (AGT-018/019/020/036/037/038): what is installed, hook snippets and an
//! idempotent settings merge, native adapter negotiation over the report channel, a disabled
//! mode, a conversation record with source labels, and reported context usage.
//!
//! Nothing here claims a harness works: every entry says `qualified:false` until someone has run
//! it. No user file is edited without `confirm:true` and an explicit path, and a file that is not
//! the expected JSON is never overwritten.

use crate::sync::LockExt;
use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agents::manifest::{LegacyHooks, LegacyMechanism};
use crate::childenv::run_bounded;
use crate::platform::clip;
use crate::private::write_durable;
use crate::redact::scrub;
use crate::runtime::str_arg;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};
use crate::work::now_ms;

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "integration.inventory",
        description: "Known agent harnesses: installed path, optional version (versions:true runs `<exe> --version`), resume support, hook support. Nothing is marked qualified",
        scope: "read",
        params: "{versions?}",
    },
    ActionSpec {
        name: "integration.hook_snippet",
        description: "Hook/notify configuration text that reports state to the report channel, for a known agent. Printed, never applied",
        scope: "read",
        params: "{kind}",
    },
    ActionSpec {
        name: "integration.hook_install",
        description: "Merge (or remove) the report hooks in a JSON settings file (claude) or a managed notify block in a TOML config (codex) you name. Idempotent; leaves other keys; backs up first. Without confirm:true it only shows the change",
        scope: "approve",
        params: "{kind, path, op?:'install'|'uninstall', confirm?}",
    },
    ActionSpec {
        name: "agent.view_save",
        description: "Save a named agent filter {kind?, parent?, state?, label?} for agent.rollup {view}; a view only projects, global counts and notifications are unchanged",
        scope: "control",
        params: "{name, filter}",
    },
    ActionSpec {
        name: "agent.view_list",
        description: "Saved agent views",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "agent.view_delete",
        description: "Delete a saved agent view",
        scope: "control",
        params: "{name}",
    },
    ActionSpec {
        name: "adapter.negotiate",
        description: "An agent declares native capabilities (prompt, events, turn_ids, cancel, approvals, context); the reply lists what Core can honor over the report channel and what is unsupported",
        scope: "task",
        params: "{agent, capabilities:[string]}",
    },
    ActionSpec {
        name: "adapter.get",
        description: "Negotiated adapter capabilities of an agent (claimed)",
        scope: "read",
        params: "{agent}",
    },
    ActionSpec {
        name: "agents.mode",
        description: "Enable or disable all agent features. Disabled: agent.*, adapters, threads, context and dispatch refuse; terminal, PTY and jobs are unaffected",
        scope: "admin",
        params: "{enabled?}",
    },
    ActionSpec {
        name: "thread.append",
        description: "Record a conversation entry with a source label (reported|observed|typed). Bounded, in memory only",
        scope: "task",
        params: "{agent, source, role:'prompt'|'reply'|'edit'|'command', text}",
    },
    ActionSpec {
        name: "thread.get",
        description: "Conversation entries of an agent with their source labels; the raw session is untouched. role keeps only prompts, replies, edits or commands. A child agent may read only its direct parent's last reply (role:reply, limit:1); a parent may read its descendants",
        scope: "read",
        params: "{agent, limit?, role?}",
    },
    ActionSpec {
        name: "thread.transcript",
        description: "The newest assistant messages (limit, default 1, at most 20) from the provider's own transcript file, read on demand: assistant text only, masked, each cut to 8 KiB and 64 KiB in all. A claim from that file, never Seyal's record; the path is never shown. A parent may read its descendants and an agent itself; a child may read only its direct parent, limit 1",
        scope: "read",
        params: "{agent, limit?}",
    },
    ActionSpec {
        name: "thread.recap",
        description: "Fallback for a harness without a structured thread: the agent's current screen text, labelled as an observed recap, not a transcript",
        scope: "read",
        params: "{agent}",
    },
    ActionSpec {
        name: "context.report",
        description: "An adapter reports context used and limit (tokens). Unknown unless reported; never estimated from screen text",
        scope: "task",
        params: "{agent, used, limit}",
    },
    ActionSpec {
        name: "context.get",
        description: "Reported context usage, or unknown",
        scope: "read",
        params: "{agent}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

pub(crate) const MARK: &str = "# seyal-report";
const MAX_THREAD: usize = 500;
const CAPS: &[(&str, &str)] = &[
    ("prompt", "agent.prompt"),
    (
        "events",
        "agent.report (report channel, state/message lines)",
    ),
    (
        "cancel",
        "agent.cancel writes a request line to the agent's control file (SEYAL_AGENT_CONTROL); without the capability it interrupts",
    ),
    (
        "turn_ids",
        "report field `turn` (string up to 64 chars), shown by agent.get and agent.prompt",
    ),
    (
        "approvals",
        "agent.blocked / agent.answer (observed from the screen; native approval events are not supported)",
    ),
    ("context", "context.report"),
];

#[derive(Serialize, Deserialize, Default)]
pub struct Data {
    pub disabled: bool,
    /// Saved agent views (filters only): `agent.rollup {view}` projects with one. A view never
    /// changes the global counts or any notification fact.
    #[serde(default)]
    pub views: BTreeMap<String, Value>,
}

const MAX_VIEWS: usize = 32;

/// Validates a saved-view filter: only known keys, short strings.
fn view_filter(f: &Value) -> Result<Value, crate::proto::ErrorBody> {
    let Some(o) = f.as_object() else {
        return Err(err("invalid_params", "filter must be an object"));
    };
    let mut out = serde_json::Map::new();
    for (k, v) in o {
        let ok = match k.as_str() {
            "kind" | "parent" => v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 64),
            "state" => v.as_str().is_some_and(|s| {
                matches!(
                    s,
                    "idle" | "working" | "blocked" | "done" | "failed" | "unknown"
                )
            }),
            "label" => v.as_object().is_some_and(|l| {
                l.len() <= 8
                    && l.iter().all(|(k, v)| {
                        !k.is_empty() && k.len() <= 32 && v.as_str().is_some_and(|s| s.len() <= 64)
                    })
            }),
            _ => false,
        };
        if !ok {
            return Err(err(
                "invalid_params",
                format!("bad filter key {k}; allowed: kind, parent, state, label{{k:v}}"),
            ));
        }
        out.insert(k.clone(), v.clone());
    }
    Ok(Value::Object(out))
}

/// The saved filter for `view`, if there is one.
pub(crate) fn saved_view(rt: &Runtime, view: &str) -> Option<Value> {
    rt.more.d.locked().integ.views.get(view).cloned()
}

#[derive(Default)]
pub struct Live {
    pub adapters: BTreeMap<String, Value>,
    pub threads: BTreeMap<String, Vec<Value>>,
    pub context: BTreeMap<String, Value>,
    /// Worktree directory -> the one agent it was made for (provenance for attribution).
    pub leases: BTreeMap<String, String>,
}

/// Refuses agent-feature actions while agent features are disabled.
pub fn intercept(rt: &Arc<Runtime>, m: &str) -> Option<CallResult> {
    let agentish = m.starts_with("agent.")
        || m.starts_with("adapter.")
        || m.starts_with("thread.")
        || m.starts_with("context.")
        || m.starts_with("integration.")
        || m.starts_with("dispatch.")
        || m.starts_with("fan.")
        || matches!(m, "review.comment" | "review.list" | "review.send")
        || m.starts_with("gate.");
    (agentish && rt.more.d.locked().integ.disabled)
        .then(|| Err(err("disabled", "agent features are disabled (agents.mode {enabled:true}); terminals and jobs still work")))
}

/// Appends one scrubbed, bounded entry to an agent's conversation thread; returns its length.
/// Used by `thread.append` and by the actions that see a prompt or a report go by.
pub(crate) fn thread_push(
    rt: &Arc<Runtime>,
    agent: &str,
    source: &str,
    role: &str,
    text: &str,
) -> usize {
    let literals = rt.redactions();
    let text = scrub(&clip(text, 8192), &literals);
    let mut g = rt.more.live.locked();
    let t = g.threads.entry(agent.to_string()).or_default();
    t.push(json!({"at_ms": now_ms(), "source": source, "role": role, "text": text}));
    if t.len() > MAX_THREAD {
        t.remove(0);
    }
    t.len()
}

/// Forgets an agent's thread (its name is free again).
pub(crate) fn thread_drop(rt: &Runtime, agent: &str) {
    rt.more.live.locked().threads.remove(agent);
}

fn find_on_path(exe: &str) -> Option<String> {
    crate::platform::find_on_path(exe).map(|p| p.display().to_string())
}

fn report_cmd(state: &str) -> String {
    // A pending approval says so: the event is a permission request, nothing less.
    let wait = if state == "blocked" {
        ",\"wait\":{\"kind\":\"approval\",\"confidence\":\"high\"}"
    } else {
        ""
    };
    format!(
        "[ -n \"$SEYAL_AGENT_REPORT\" ] && printf '{{\"token\":\"%s\",\"seq\":%s,\"state\":\"{state}\"{wait}}}\\n' \"$SEYAL_AGENT_TOKEN\" \"$(date +%s)\" >> \"$SEYAL_AGENT_REPORT\" {MARK}"
    )
}

/// The kind's older-installer data from the active manifest; `None` when it has none.
fn legacy_hooks(rt: &Arc<Runtime>, kind: &str) -> Option<LegacyHooks> {
    rt.x_inner(|i| {
        i.manifest
            .active
            .kind(kind)
            .and_then(|k| k.legacy_hooks.clone())
    })
}

fn snippet(kind: &str, l: &LegacyHooks) -> Value {
    let approval = "yes: you apply it (integration.hook_install with confirm) or paste it yourself";
    match l.mechanism {
        LegacyMechanism::Json => {
            let hooks: serde_json::Map<String, Value> = l
                .events
                .iter()
                .map(|(e, s)| {
                    (
                        e.clone(),
                        json!([{"hooks": [{"type": "command", "command": report_cmd(s)}]}]),
                    )
                })
                .collect();
            json!({"kind": kind, "format": "json", "target_hint": "the 'hooks' key of the agent's settings.json", "content": {"hooks": hooks},
                "events": l.events, "verified": false, "needs_approval": approval})
        }
        LegacyMechanism::TomlNotify => {
            json!({"kind": kind, "format": "toml", "target_hint": "config.toml: a top-level notify entry",
            "content": format!("notify = [\"/bin/sh\", \"-c\", {:?}]", report_cmd("idle")), "events": l.events, "verified": false,
            "needs_approval": approval})
        }
    }
}

/// What a kind's manifest `hooks` profile would install, for `integration.hook_snippet`
/// (`hooks.install` applies it): the `hooks` object of its settings file.
fn profile_snippet(rt: &Arc<Runtime>, kind: &str) -> Option<Value> {
    let profile = rt.x_inner(|i| i.manifest.active.kind(kind).and_then(|k| k.hooks.clone()))?;
    let doc = crate::hooks::merge(&json!({}), kind, &profile, true, true).ok()?;
    let events: Vec<(&str, &str)> = profile
        .events
        .iter()
        .map(|e| (e.event.as_str(), e.report.as_str()))
        .collect();
    Some(
        json!({"kind": kind, "format": "json", "target_hint": format!("~/{}", profile.settings.join("/")),
        "content": doc, "events": events, "verified": false,
        "needs_approval": "yes: hooks.install with confirm applies it (the diff is shown first), or paste it yourself"}),
    )
}

const TOML_BEGIN: &str = "# seyal-managed:begin";
const TOML_END: &str = "# seyal-managed:end";

/// Whether the user's own config (outside our managed block) already has a top-level `notify`,
/// in any spelling TOML allows. `None` when that text is not valid TOML at all.
fn root_notify(outside: &str) -> Option<bool> {
    let doc: toml_edit::DocumentMut = outside.parse().ok()?;
    Some(doc.contains_key("notify"))
}

/// The managed block for a TOML config: one top-level `notify` entry between marker lines.
/// Only that block is ever added or removed; a `notify` the user wrote is never replaced.
fn toml_install(pp: &Path, install: bool, confirm: bool, snippet: &str) -> CallResult {
    if !pp.is_absolute() || pp.extension().and_then(|e| e.to_str()) != Some("toml") {
        return Err(err(
            "invalid_params",
            "path must be an absolute path to a .toml config file",
        ));
    }
    let existed = pp.exists();
    let text = if existed {
        String::from_utf8(std::fs::read(pp).map_err(|e| err("io", e.to_string()))?)
            .map_err(|_| err("refused", "the file is not UTF-8; it was not touched"))?
    } else {
        String::new()
    };
    // Nothing is decided from raw lines until the whole file is known to be valid TOML.
    let Ok(original) = text.parse::<toml_edit::DocumentMut>() else {
        return Err(err(
            "refused",
            "the config is not valid TOML; it was not touched",
        ));
    };
    // Locate the block by byte range in the original text; nothing is split or rejoined.
    let (mut outside, mut inside, mut in_block) = (String::new(), Vec::new(), false);
    let (mut begins, mut ends) = (0, 0);
    let (mut start, mut stop, mut at) = (0, 0, 0);
    for raw in text.split_inclusive('\n') {
        let line = raw.trim();
        let (from, to) = (at, at + raw.len());
        at = to;
        match line {
            TOML_BEGIN if !in_block => {
                in_block = true;
                begins += 1;
                start = from;
            }
            TOML_END if in_block => {
                in_block = false;
                ends += 1;
                stop = to;
            }
            _ if in_block => inside.push(line),
            _ => outside.push_str(raw),
        }
    }
    if in_block || begins != ends || begins > 1 {
        return Err(err(
            "refused",
            "the managed block is damaged or duplicated; it was not touched",
        ));
    }
    // A block is ours only when it holds exactly our one line and that line is a root `notify`
    // of the parsed file (a marker pair inside a string, or a block after a table header, is not).
    if begins == 1 && (inside != [snippet] || !original.contains_key("notify")) {
        return Err(err(
            "refused",
            "the managed block was edited; it was not touched",
        ));
    }
    let changes = vec![
        json!({"op": if install { "set" } else { "remove" }, "key": "notify", "event": "agent-turn-complete"}),
    ];
    // No block to remove: nothing to do, whatever else the file holds.
    if !install && begins == 0 {
        return Ok(if confirm {
            json!({"applied": false, "changes": changes, "idempotent": true})
        } else {
            json!({"applied": false, "would_change": false, "changes": changes, "needs": "repeat with confirm:true to write; the file is backed up first"})
        });
    }
    // A notify of the user's own (outside our block) is theirs: refuse rather than shadow it.
    // TOML forbids a duplicate key, so adding ours next to it would break their config.
    if install {
        match root_notify(&outside) {
            Some(false) => {}
            Some(true) => {
                return Err(err(
                    "refused",
                    "the config already has its own notify entry; it was not touched (combine them by hand using integration.hook_snippet)",
                ));
            }
            None => {
                return Err(err(
                    "refused",
                    "the config is not valid TOML outside the managed block; it was not touched",
                ));
            }
        }
    }
    // Only the block's own lines are added or removed; every other byte is the original's.
    let new = if install && begins == 1 {
        text.clone()
    } else if install {
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        format!("{TOML_BEGIN}{eol}{snippet}{eol}{TOML_END}{eol}{text}")
    } else {
        format!("{}{}", &text[..start], &text[stop..])
    };
    // Every proposed write is checked: it must parse, and carry our root `notify` exactly when
    // installing and none when uninstalling.
    let valid = new
        .parse::<toml_edit::DocumentMut>()
        .is_ok_and(|d| d.contains_key("notify") == install);
    if !valid {
        return Err(err(
            "refused",
            "the change would not be valid TOML; it was not touched",
        ));
    }
    let unchanged = text == new;
    if !confirm {
        return Ok(
            json!({"applied": false, "would_change": !unchanged, "changes": changes, "needs": "repeat with confirm:true to write; the file is backed up first"}),
        );
    }
    if !unchanged {
        if existed {
            let mut b = pp.as_os_str().to_owned();
            b.push(".seyal.bak");
            if !Path::new(&b).exists() {
                std::fs::copy(pp, &b).map_err(|e| err("io", e.to_string()))?;
            }
        }
        write_durable(pp, new.as_bytes()).map_err(|e| err("io", e.to_string()))?;
    }
    Ok(json!({"applied": !unchanged, "changes": changes, "idempotent": true}))
}

/// The states `report_cmd` is ever called with: the only commands Seyal writes.
const OUR_STATES: [&str; 3] = ["working", "blocked", "idle"];

/// Whether a command is exactly one Seyal generates (a mere mention of the marker is not).
fn is_ours(command: &str) -> bool {
    OUR_STATES.iter().any(|s| report_cmd(s) == command)
}

/// Removes every command Seyal generates exactly from one event's groups, whatever the event is called.
/// A group keeps the user's own commands and goes only when this emptied it. Returns whether
/// anything was removed.
fn strip_ours(list: &mut Vec<Value>) -> bool {
    let mut removed = false;
    list.retain_mut(|g| {
        let Some(cmds) = g.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let n = cmds.len();
        cmds.retain(|h| !h["command"].as_str().is_some_and(is_ours));
        removed |= cmds.len() != n;
        !(cmds.is_empty() && cmds.len() != n)
    });
    removed
}

/// Install or remove Seyal's entries. Cleanup visits every event in the file and touches only
/// commands Seyal generates exactly, so an entry an earlier manifest placed under another name goes too.
fn merge_hooks(doc: &mut Value, legacy: &LegacyHooks, install: bool) -> Vec<Value> {
    let mut changes = vec![];
    let Some(root) = doc.as_object_mut() else {
        return changes;
    };
    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    let Some(hooks) = hooks.as_object_mut() else {
        return changes;
    };
    let mut had: Vec<String> = vec![];
    for (event, list) in hooks.iter_mut() {
        if list.as_array_mut().is_some_and(strip_ours) {
            had.push(event.clone());
        }
    }
    if install {
        for (event, state) in &legacy.events {
            let list = hooks.entry(event.clone()).or_insert_with(|| json!([]));
            let Some(list) = list.as_array_mut() else {
                continue;
            };
            list.push(json!({"hooks": [{"type": "command", "command": report_cmd(state)}]}));
            let action = if had.contains(event) {
                "updated"
            } else {
                "added"
            };
            changes.push(json!({"event": event, "action": action}));
        }
    }
    for event in &had {
        if !(install && legacy.events.iter().any(|(e, _)| e == event)) {
            changes.push(json!({"event": event, "action": "removed"}));
        }
    }
    hooks.retain(|_, v| v.as_array().is_none_or(|a| !a.is_empty()));
    if hooks.is_empty()
        && !install
        && let Some(root) = doc.as_object_mut()
    {
        root.remove("hooks");
    }
    changes
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "integration.inventory" => {
            let versions = p["versions"] == true;
            let active = rt.x_inner(|i| i.manifest.active.clone());
            let mut kinds: Vec<(&String, &crate::agents::manifest::KindManifest)> = active
                .manifest
                .kinds
                .iter()
                .filter(|(_, k)| !k.command.is_empty())
                .collect();
            kinds.sort_by_key(|(n, k)| {
                (if k.order == 0 { u32::MAX } else { k.order }, (*n).clone())
            });
            let items: Vec<Value> = kinds
                .into_iter()
                .map(|(k, km)| {
                    let k = k.as_str();
                    let exe = find_on_path(&km.command[0]);
                    let version = exe.as_ref().filter(|_| versions).and_then(|e| run_bounded(&[e, "--version"], None, Duration::from_secs(3), 4096)).map(|r| clip(r.out.lines().next().unwrap_or("").trim(), 100));
                    json!({"kind": k, "installed": exe.is_some(), "path": exe, "version": version, "version_source": version.as_ref().map(|_| "observed: --version output"),
                        "resume": !km.resume.is_empty(), "hook_snippet": km.legacy_hooks.is_some() || km.hooks.is_some(),
                        "qualified": false, "structured_state": "only through the report channel if the harness is configured to send it (claimed)"})
                })
                .collect();
            Ok(
                json!({"harnesses": items, "note": "installed is a PATH lookup; qualified:false everywhere until each harness is exercised. No universal structured state is claimed."}),
            )
        }
        "integration.hook_snippet" => {
            let kind = str_arg(&p, "kind")?;
            legacy_hooks(rt, kind)
                .map(|l| snippet(kind, &l))
                .or_else(|| profile_snippet(rt, kind))
                .ok_or_else(|| err("unsupported", "no snippet for that kind"))
        }
        "integration.hook_install" => {
            let kind = str_arg(&p, "kind")?;
            let Some(legacy) = legacy_hooks(rt, kind) else {
                return Err(err(
                    "unsupported",
                    "automatic install here exists for claude (JSON settings) and codex (TOML notify); a kind whose manifest entry has a `hooks` profile installs with hooks.install, and integration.hook_snippet shows what any kind would get",
                ));
            };
            let path = str_arg(&p, "path")?;
            let pp = Path::new(path);
            if legacy.mechanism == LegacyMechanism::TomlNotify {
                let line = snippet(kind, &legacy);
                return toml_install(
                    pp,
                    p["op"].as_str() != Some("uninstall"),
                    p["confirm"] == true,
                    line["content"].as_str().unwrap_or_default(),
                );
            }
            if !pp.is_absolute() || pp.extension().and_then(|e| e.to_str()) != Some("json") {
                return Err(err(
                    "invalid_params",
                    "path must be an absolute path to a .json settings file",
                ));
            }
            let install = p["op"].as_str().unwrap_or("install") != "uninstall";
            let existed = pp.exists();
            let mut doc: Value = if existed {
                serde_json::from_slice(&std::fs::read(pp).map_err(|e| err("io", e.to_string()))?)
                    .map_err(|_| err("refused", "the file is not valid JSON; it was not touched"))?
            } else {
                json!({})
            };
            if !doc.is_object() || doc.get("hooks").is_some_and(|h| !h.is_object()) {
                return Err(err(
                    "refused",
                    "unexpected settings layout; it was not touched",
                ));
            }
            if install
                && existed
                && std::fs::read_to_string(pp).is_ok_and(|t| t.contains(crate::hooks::MARK))
            {
                return Err(err(
                    "refused",
                    "this file already has hooks from `seyal agent hooks`, and a second set would report every event twice; uninstall those first, then install here. The file was not touched",
                ));
            }
            let before = doc.clone();
            let changes = merge_hooks(&mut doc, &legacy, install);
            let unchanged = doc == before;
            if p["confirm"] != true {
                return Ok(
                    json!({"applied": false, "would_change": !unchanged, "changes": changes, "needs": "repeat with confirm:true to write; the file is backed up first"}),
                );
            }
            if !unchanged {
                if existed {
                    let mut b = pp.as_os_str().to_owned();
                    b.push(".seyal.bak");
                    if !Path::new(&b).exists() {
                        std::fs::copy(pp, &b).map_err(|e| err("io", e.to_string()))?;
                    }
                }
                write_durable(
                    pp,
                    serde_json::to_string_pretty(&doc)
                        .unwrap_or_default()
                        .as_bytes(),
                )
                .map_err(|e| err("io", e.to_string()))?;
            }
            Ok(json!({"applied": !unchanged, "changes": changes, "idempotent": true}))
        }
        "adapter.negotiate" => {
            let agent = str_arg(&p, "agent")?.to_string();
            let asked: Vec<String> = serde_json::from_value(p["capabilities"].clone())
                .map_err(|_| err("invalid_params", "capabilities:[string]"))?;
            rt.call("agent.get", json!({"agent": agent}))?;
            let (mut agreed, mut unsupported) = (vec![], vec![]);
            for c in asked.iter().take(16) {
                match CAPS.iter().find(|(n, _)| n == c) {
                    Some((n, how)) => agreed.push(json!({"capability": n, "via": how})),
                    None => {
                        unsupported.push(json!({"capability": c, "reason": "unknown to this core"}))
                    }
                }
            }
            let v = json!({"agent": agent, "protocol": "report-channel/1", "agreed": agreed, "unsupported": unsupported, "source": "claimed",
                "note": "native agent protocols (ACP and similar) were evaluated and are not implemented; see ADR-0003"});
            rt.more.live.locked().adapters.insert(agent, v.clone());
            Ok(v)
        }
        "adapter.get" => {
            let a = str_arg(&p, "agent")?;
            Ok(rt
                .more
                .live
                .locked()
                .adapters
                .get(a)
                .cloned()
                .unwrap_or(json!({"agent": a, "negotiated": false})))
        }
        "agent.view_save" => {
            let name = str_arg(&p, "name")?;
            if !crate::agent::valid_name(name) {
                return Err(err("invalid_params", "name must match [a-z][a-z0-9_-]*"));
            }
            let f = view_filter(&p["filter"])?;
            {
                let mut g = rt.more.d.locked();
                if !g.integ.views.contains_key(name) && g.integ.views.len() >= MAX_VIEWS {
                    return Err(err("limit", "too many saved views"));
                }
                g.integ.views.insert(name.to_string(), f.clone());
            }
            rt.more.save();
            Ok(json!({"name": name, "filter": f}))
        }
        "agent.view_list" => {
            let g = rt.more.d.locked();
            Ok(
                json!({"views": g.integ.views.iter().map(|(k, v)| json!({"name": k, "filter": v})).collect::<Vec<_>>()}),
            )
        }
        "agent.view_delete" => {
            let name = str_arg(&p, "name")?;
            let had = rt.more.d.locked().integ.views.remove(name).is_some();
            if !had {
                return Err(err("not_found", format!("no view {name}")));
            }
            rt.more.save();
            Ok(json!({"deleted": name}))
        }
        "agents.mode" => {
            if let Some(e) = p["enabled"].as_bool() {
                rt.more.d.locked().integ.disabled = !e;
                rt.more.save();
            }
            Ok(json!({"enabled": !rt.more.d.locked().integ.disabled}))
        }
        "thread.append" => {
            let agent = str_arg(&p, "agent")?.to_string();
            let (source, role) = (str_arg(&p, "source")?, str_arg(&p, "role")?);
            if !matches!(source, "reported" | "observed" | "typed")
                || !matches!(role, "prompt" | "reply" | "edit" | "command")
            {
                return Err(err(
                    "invalid_params",
                    "source: reported|observed|typed; role: prompt|reply|edit|command",
                ));
            }
            rt.call("agent.get", json!({"agent": agent}))?;
            Ok(json!({"entries": thread_push(rt, &agent, source, role, str_arg(&p, "text")?)}))
        }
        "thread.get" => {
            let a = str_arg(&p, "agent")?;
            let lim = p["limit"].as_u64().unwrap_or(100).min(MAX_THREAD as u64) as usize;
            let g = rt.more.live.locked();
            let mut t = g.threads.get(a).cloned().unwrap_or_default();
            if let Some(role) = p["role"].as_str() {
                if !matches!(role, "prompt" | "reply" | "edit" | "command") {
                    return Err(err(
                        "invalid_params",
                        "role is prompt, reply, edit or command",
                    ));
                }
                t.retain(|e| e["role"] == role);
            }
            let skip = t.len().saturating_sub(lim);
            Ok(
                json!({"agent": a, "entries": t.into_iter().skip(skip).collect::<Vec<_>>(), "raw_session": "unchanged; read it with agent.read or attach",
                "structured": !g.threads.get(a).is_none_or(|t| t.is_empty())}),
            )
        }
        "thread.transcript" => crate::agents::transcript::thread_transcript(rt, &p),
        "thread.recap" => {
            let a = str_arg(&p, "agent")?;
            let v = rt.call("agent.get", json!({"agent": a}))?;
            Ok(
                json!({"agent": a, "kind": "recap", "source": "observed", "text": clip(v["text"].as_str().unwrap_or(""), 8192),
                "note": "what the screen shows now; it is not a transcript and may omit earlier turns"}),
            )
        }
        "context.report" => {
            let agent = str_arg(&p, "agent")?.to_string();
            let (used, limit) = (p["used"].as_u64(), p["limit"].as_u64());
            let (Some(used), Some(limit)) = (used, limit) else {
                return Err(err(
                    "invalid_params",
                    "used and limit must be non-negative integers",
                ));
            };
            if limit == 0 || used > limit {
                return Err(err(
                    "invalid_params",
                    "limit must be positive and used must not exceed it",
                ));
            }
            rt.call("agent.get", json!({"agent": agent}))?;
            let v = json!({"agent": agent, "known": true, "used": used, "limit": limit, "source": "reported", "at_ms": now_ms()});
            rt.more.live.locked().context.insert(agent, v.clone());
            Ok(v)
        }
        "context.get" => {
            let a = str_arg(&p, "agent")?;
            Ok(rt.more.live.locked().context.get(a).cloned().unwrap_or(json!({"agent": a, "known": false, "note": "unknown: no adapter has reported it; it is never estimated"})))
        }
        other => Err(err("unknown_method", other.to_string())),
    }
}

#[cfg(test)]
mod hook_tests {
    use super::*;

    fn ours(state: &str) -> Value {
        json!([{"hooks": [{"type": "command", "command": report_cmd(state)}]}])
    }

    /// The built-in kind these tests exercise.
    const KIND: &str = "claude";

    fn legacy_of(kind: &str) -> LegacyHooks {
        crate::agents::manifest::Manifest::builtin().kinds[kind]
            .legacy_hooks
            .clone()
            .unwrap()
    }

    /// An install made before approvals had their own event: `Notification` reported blocked.
    #[test]
    fn reinstalling_replaces_the_old_notification_entry_and_uninstall_is_clean() {
        let theirs = json!({"hooks": [{"type": "command", "command": "notify-send hi"}]});
        let mut doc = json!({"model": "x", "hooks": {
            "UserPromptSubmit": ours("working"),
            "Notification": [theirs.clone(), ours("blocked")[0].clone()],
            "Stop": ours("idle"),
        }});
        let legacy = legacy_of(KIND);
        let changes = merge_hooks(&mut doc, &legacy, true);
        assert!(
            changes.contains(&json!({"event": "Notification", "action": "removed"})),
            "{changes:?}"
        );
        // Only the user's own notification hook is left; ours moved to the permission event.
        assert_eq!(doc["hooks"]["Notification"], json!([theirs]));
        assert!(
            doc["hooks"]["PermissionRequest"][0]
                .to_string()
                .contains("approval")
        );
        assert_eq!(doc["model"], "x");
        // Again: the same document.
        let once = doc.clone();
        merge_hooks(&mut doc, &legacy, true);
        assert_eq!(doc, once);
        // Uninstall leaves the user's entries and nothing of ours.
        merge_hooks(&mut doc, &legacy, false);
        assert_eq!(
            doc,
            json!({"model": "x", "hooks": {"Notification": [theirs]}})
        );
        // A legacy-only entry (nothing else of theirs) goes without leaving an empty list.
        let mut old = json!({"hooks": {"Notification": ours("blocked")}});
        merge_hooks(&mut old, &legacy, true);
        assert!(old["hooks"].get("Notification").is_none(), "{old}");
    }

    fn cmd(c: &str) -> Value {
        json!({"type": "command", "command": c})
    }

    /// A custom manifest that moves its event leaves nothing marked under the old name, and the
    /// user's own hook under that name stays.
    #[test]
    fn cleanup_scans_every_event_so_a_renamed_custom_event_is_not_stranded() {
        let theirs = json!({"hooks": [cmd("mine")]});
        let alpha = LegacyHooks {
            events: vec![("Alpha".into(), "working".into())],
            ..legacy_of(KIND)
        };
        let beta = LegacyHooks {
            events: vec![("Beta".into(), "working".into())],
            ..alpha.clone()
        };
        let mut doc = json!({"hooks": {"Alpha": [theirs.clone()]}});
        merge_hooks(&mut doc, &alpha, true);
        merge_hooks(&mut doc, &beta, true);
        assert_eq!(doc["hooks"]["Alpha"], json!([theirs]), "{doc}");
        assert_eq!(doc["hooks"]["Beta"].as_array().unwrap().len(), 1);
        merge_hooks(&mut doc, &beta, false);
        assert_eq!(doc, json!({"hooks": {"Alpha": [theirs]}}), "{doc}");
    }

    /// A user command that only mentions the marker is never Seyal's.
    #[test]
    fn a_command_merely_mentioning_the_marker_survives() {
        let mine = json!({"hooks": [{"type": "command", "command": format!("echo '{MARK}'")}]});
        let before = json!({"hooks": {"PreToolUse": [mine]}});
        let mut doc = before.clone();
        merge_hooks(&mut doc, &legacy_of(KIND), true);
        assert_eq!(doc["hooks"]["PreToolUse"], before["hooks"]["PreToolUse"]);
        merge_hooks(&mut doc, &legacy_of(KIND), false);
        assert_eq!(doc, before);
    }

    /// A group holding both a Seyal command and the user's own keeps the user's.
    #[test]
    fn a_group_shared_with_the_users_own_command_keeps_it() {
        let mine = cmd("echo mine");
        let legacy = legacy_of(KIND);
        let mixed = json!({"hooks": [mine.clone(), report_cmd_entry("idle")]});
        let mut doc = json!({"hooks": {"Stop": [mixed.clone()]}});
        merge_hooks(&mut doc, &legacy, true);
        let stop = doc["hooks"]["Stop"].as_array().unwrap();
        let all: Vec<&Value> = stop
            .iter()
            .flat_map(|g| g["hooks"].as_array().unwrap())
            .collect();
        assert!(all.contains(&&mine), "{doc}");
        assert_eq!(
            all.iter()
                .filter(|h| h["command"].as_str().unwrap().contains(MARK))
                .count(),
            1
        );
        let mut doc = json!({"hooks": {"Stop": [mixed]}});
        merge_hooks(&mut doc, &legacy, false);
        assert_eq!(
            doc,
            json!({"hooks": {"Stop": [{"hooks": [mine]}]}}),
            "{doc}"
        );
    }

    /// The user's own top-level `notify` is seen in every TOML spelling, and only at the root:
    /// a `notify` inside another table does not clash with ours.
    #[test]
    fn a_users_root_notify_is_seen_in_every_toml_spelling() {
        for text in [
            "notify = [\"x\"]\n",
            "  notify=[\"x\"]\n",
            "\"notify\" = [\"x\"]\n",
            "\"not\\u0069fy\" = [\"x\"]\n",
            "'notify' = [\"x\"]\n",
            "\"notify\" . enabled = true\n",
            "notify.enabled = true\n",
            "[notify]\nenabled = true\n",
        ] {
            assert_eq!(super::root_notify(text), Some(true), "{text}");
        }
        for text in [
            "notifications = true\n",
            "# notify = nope\n",
            "text = \"\"\"\nnotify = 1\n\"\"\"\n",
            "\"notify.enabled\" = true\n",
            "[other]\n  notify = [\"x\"]\n",
            "",
        ] {
            assert_eq!(super::root_notify(text), Some(false), "{text}");
        }
        assert_eq!(super::root_notify("this is = not [valid"), None);
    }

    /// Entries the cleanup does not own (scalars, groups without `hooks`) are left as they were,
    /// and nothing is inserted into them.
    #[test]
    fn foreign_entries_under_any_event_are_left_untouched() {
        let legacy = legacy_of(KIND);
        let foreign = json!({"hooks": {
            "Custom": [42, {"note": "x"}, {"hooks": "not a list"}],
            "Stop": [{"hooks": [cmd("echo mine")]}],
        }});
        let mut doc = foreign.clone();
        merge_hooks(&mut doc, &legacy, true);
        merge_hooks(&mut doc, &legacy, false);
        assert_eq!(doc["hooks"]["Custom"], foreign["hooks"]["Custom"], "{doc}");
        assert_eq!(doc["hooks"]["Stop"], foreign["hooks"]["Stop"], "{doc}");
    }

    fn report_cmd_entry(state: &str) -> Value {
        cmd(&report_cmd(state))
    }

    #[test]
    fn a_blocked_report_line_says_it_is_an_approval() {
        let d = crate::test_support::root().join(format!("syinteg-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("report");
        let run = |state: &str| {
            let ok = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(report_cmd(state))
                .env("SEYAL_AGENT_REPORT", &file)
                .env("SEYAL_AGENT_TOKEN", "t")
                .status()
                .unwrap()
                .success();
            assert!(ok);
        };
        run("blocked");
        run("idle");
        let text = std::fs::read_to_string(&file).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines[0]["state"], "blocked");
        assert_eq!(lines[0]["wait"]["kind"], "approval");
        assert_eq!(lines[1]["state"], "idle");
        assert!(lines[1].get("wait").is_none());
    }
}
