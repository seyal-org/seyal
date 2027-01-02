//! Agent integrations (AGT-018/019/020/036/037/038): what is installed, hook snippets and an
//! idempotent settings merge, native adapter negotiation over the report channel, a disabled
//! mode, a conversation record with source labels, and reported context usage.
//!
//! Nothing here claims a harness works: every entry says `qualified:false` until someone has run
//! it. No user file is edited without `confirm:true` and an explicit path, and a file that is not
//! the expected JSON is never overwritten.

use crate::hooks::{commit_locked_settings, lock_settings, open_settings_parent, read_settings_at};
use crate::sync::LockExt;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agents::manifest::{LegacyHooks, LegacyMechanism};
use crate::platform::clip;
use crate::platform::now_ms;
use crate::redact::scrub;
use crate::runtime::str_arg;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "integration.inventory",
        description: "Known agent harnesses (source: builtin or manifest): installed path, optional version (versions:true runs `<exe> --version` for a caller with control; a read caller gets the last answer kept), resume support, hook support. Nothing is marked qualified",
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
        description: "Merge (or remove) the report hooks in a JSON settings file, or a managed notify block in a TOML config, that you name, for a kind whose profile declares this installer (the error names them). Idempotent; leaves other keys; backs up first. Without confirm:true it only shows the change",
        scope: "approve",
        params: "{kind, path, op?:'install'|'uninstall', confirm?}",
    },
    ActionSpec {
        name: "integration.unregister",
        description: "Remove Seyal's MCP server from an agent CLI with the mcp_remove form of its manifest entry. Without confirm:true it only shows the command. Removing needs mcp.grant on; an entry that starts another existing install is kept unless any_install:true",
        scope: "approve",
        params: "{kind, any_install?, confirm?}",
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
        description: "Conversation entries of an agent with their source labels; the raw session is untouched. role keeps only prompts, replies, edits or commands. A pane agent may read its own thread and its descendants’ threads",
        scope: "read",
        params: "{agent, limit?, role?}",
    },
    ActionSpec {
        name: "thread.transcript",
        description: "The newest assistant messages (limit, default 1, at most 20) from the provider's transcript file or CLI export. Reading an export runs the provider's CLI on demand. Returns masked assistant text only, each entry cut to 8 KiB and 64 KiB in all. The source is labelled and the file path is never shown. A pane agent may read its own transcript and its descendants’ transcripts",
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

const MARK: &str = "# seyal-report";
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
    rt.more.core.d.locked().integ.views.get(view).cloned()
}

#[derive(Default)]
pub struct Live {
    pub adapters: BTreeMap<String, Value>,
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
        || (m.starts_with("review.")
            && !matches!(m, "review.decide" | "review.link" | "review.summary"))
        || m.starts_with("gate.");
    (agentish && rt.more.core.d.locked().integ.disabled)
        .then(|| Err(err("disabled", "agent features are disabled (agents.mode {enabled:true}); terminals and jobs still work")))
}

/// `context.*`'s answer for `usage`, named `name`: the current name of the record it was read
/// from, never the name it was reported under.
fn context_json(name: &str, usage: crate::agent::ContextUsage) -> Value {
    json!({"agent": name, "known": true, "used": usage.used, "limit": usage.limit,
        "source": "reported", "at_ms": usage.at_ms})
}

/// Appends one scrubbed, bounded entry to the thread of `occupant`; returns its length. The
/// caller holds the agents lock and has checked that `occupant` is the record it means. Used by
/// `thread.append` and by the actions that see a prompt or a report go by.
pub(crate) fn thread_push(
    rt: &Runtime,
    occupant: &mut crate::agent::Agent,
    source: &str,
    role: &str,
    text: &str,
) -> usize {
    let literals = rt.redactions();
    let text = scrub(&clip(text, 8192), &literals);
    let t = &mut occupant.conversation.thread;
    t.push(json!({"at_ms": now_ms(), "source": source, "role": role, "text": text}));
    if t.len() > MAX_THREAD {
        t.remove(0);
    }
    t.len()
}

pub(crate) fn report_cmd(state: &str) -> String {
    file_report_cmd(state, false)
}

fn old_report_cmd(state: &str) -> String {
    file_report_cmd(state, true)
}

fn file_report_cmd(state: &str, old: bool) -> String {
    // A pending approval says so: the event is a permission request, nothing less.
    let wait = if state == "blocked" {
        ",\"wait\":{\"kind\":\"approval\",\"confidence\":\"high\"}"
    } else {
        ""
    };
    if !old {
        return format!(
            "[ -n \"$SEYAL_AGENT_REPORT\" ] && printf '{{\"token\":\"%s\",\"ordering\":\"append\",\"state\":\"{state}\"{wait}}}\\n' \"$SEYAL_AGENT_TOKEN\" >> \"$SEYAL_AGENT_REPORT\" {MARK}"
        );
    }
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

/// The state a TOML `notify` entry reports (its manifest data has one row).
pub(crate) fn is_legacy_command(command: &str) -> bool {
    ["working", "blocked", "idle"]
        .iter()
        .any(|state| report_cmd(state) == command || old_report_cmd(state) == command)
}

fn notify_state(l: &LegacyHooks) -> &str {
    l.events.first().map_or("idle", |(_, s)| s.as_str())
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
            "content": format!("notify = [\"/bin/sh\", \"-c\", {:?}]", report_cmd(notify_state(l))), "events": l.events, "verified": false,
            "needs_approval": approval})
        }
    }
}

/// What a kind's manifest `hooks` profile would install, for `integration.hook_snippet`
/// (`hooks.install` applies it): the `hooks` object of its settings file.
fn profile_snippet(rt: &Arc<Runtime>, kind: &str) -> Option<Value> {
    let profile = rt.x_inner(|i| i.manifest.active.kind(kind).and_then(|k| k.hooks.clone()))?;
    if let Some(plugin) = &profile.plugin {
        // The events a plugin reports are those its text handles; it is installed as written.
        return Some(
            json!({"kind": kind, "format": "plugin", "target_hint": format!("~/{}", plugin.path.join("/")),
            "content": plugin.text, "events": profile.events.iter().map(|e| e.event.as_str()).collect::<Vec<_>>(),
            "verified": false,
            "needs_approval": "yes: hooks.install with confirm writes it (the diff is shown first), or save it yourself"}),
        );
    }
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

const TOML_LIMIT: u64 = 1024 * 1024;
const TOML_BEGIN: &str = "# seyal-managed:begin";
const TOML_END: &str = "# seyal-managed:end";

/// The managed block for a TOML config: one top-level `notify` entry between marker lines.
/// Only that block is ever added or removed; a `notify` the user wrote is never replaced.
fn toml_install(
    pp: &Path,
    install: bool,
    confirm: bool,
    state: &str,
    ownership_state: &Path,
) -> CallResult {
    toml_install_with(
        pp,
        install,
        confirm,
        state,
        ownership_state,
        crate::hooks::HookOwnership::save,
    )
}

fn toml_install_with(
    pp: &Path,
    install: bool,
    confirm: bool,
    state: &str,
    ownership_state: &Path,
    finalize: impl FnOnce(Option<(PathBuf, Vec<u8>)>) -> Result<(), crate::proto::ErrorBody>,
) -> CallResult {
    use crate::hooks::{
        HookOwnership, SettingsIdentity, SettingsPrior, commit_locked_settings_with,
        read_settings_with_identity_at,
    };

    let snippet = |command| format!("notify = [\"/bin/sh\", \"-c\", {command:?}]");
    let snippet_new = snippet(report_cmd(state));
    let snippet_old = snippet(old_report_cmd(state));
    if !pp.is_absolute() || pp.extension().and_then(|e| e.to_str()) != Some("toml") {
        return Err(err(
            "invalid_params",
            "path must be an absolute path to a .toml config file",
        ));
    }
    let parent = open_settings_parent(pp, false)?;
    let _lock = if confirm {
        parent.as_ref().map(lock_settings).transpose()?
    } else {
        None
    };
    let snapshot = match &parent {
        Some(dir) => read_settings_with_identity_at(
            dir,
            Path::new(pp.file_name().unwrap_or_default()),
            TOML_LIMIT,
        )?,
        None => None,
    };
    let text = snapshot
        .as_ref()
        .map_or("", |snapshot| snapshot.text.as_str());
    let prior_file = snapshot.as_ref().map(|snapshot| snapshot.identity);
    let parsed = toml_edit::Document::parse(text).map_err(|e| {
        err(
            "refused",
            format!("invalid TOML: {e}; the file was not touched"),
        )
    })?;
    let block = format!("{TOML_BEGIN}\n{snippet_new}\n{TOML_END}\n");
    let old_block = format!("{TOML_BEGIN}\n{snippet_old}\n{TOML_END}\n");
    let mut ownership = HookOwnership::load(ownership_state, pp, parent.as_ref())?;
    let mut existing = None;
    let mut inserted = None;
    let new = if let Some(notify) = parsed.as_table().get("notify") {
        // The parser's value span ties the exact three lines to the actual root entry.
        // Identical text inside a multiline string cannot own that entry.
        let managed = [&block, &old_block]
            .into_iter()
            .flat_map(|b| ["\n", "\r\n"].map(|newline| (b, newline)))
            .find_map(|(b, newline)| {
                let candidate = b.replace('\n', newline);
                let prefix = TOML_BEGIN.len() + newline.len() + "notify = ".len();
                let start = notify.span()?.start.checked_sub(prefix)?;
                let end = start + candidate.len();
                ((start == 0 || text.as_bytes().get(start - 1) == Some(&b'\n'))
                    && text.get(start..end) == Some(candidate.as_str()))
                .then_some((start..end, newline))
            });
        let (range, newline) = managed.ok_or_else(|| err(
            "refused",
            "the config has its own notify entry or an edited managed notify; the file was not touched",
        ))?;
        let prior_block = &text[range.clone()];
        if !ownership.owns_notify(prior_block, text, prior_file) {
            // Clear a stale record when the exact block no longer matches it.
            if let Some(dir) = parent.as_ref().filter(|_| confirm) {
                ownership.set_notify(None);
                HookOwnership::save(ownership.prepare(ownership_state, pp, dir)?)?;
            }
            return Ok(json!({
                "applied": false, "would_change": false, "changes": [],
                "kept_user_entries": [{"key": "notify"}],
                "ownership_note": "Kept the unrecorded notify block as your own entry."
            }));
        }
        existing = Some(prior_block);
        let mut new = text.to_owned();
        let replacement = if install {
            block.replace('\n', newline)
        } else {
            String::new()
        };
        new.replace_range(range, &replacement);
        inserted = install.then_some(replacement);
        new
    } else if install {
        let new = format!("{block}{text}");
        inserted = Some(block);
        new
    } else {
        text.to_owned()
    };
    crate::hooks::check_output_size(&new, TOML_LIMIT)?;
    new.parse::<toml_edit::DocumentMut>().map_err(|e| {
        err(
            "refused",
            format!("the proposed TOML is invalid: {e}; the file was not touched"),
        )
    })?;
    let unchanged = text == new;
    let changes = vec![
        json!({"op": if install { "set" } else { "remove" }, "key": "notify", "event": "agent-turn-complete"}),
    ];
    if !confirm {
        return Ok(
            json!({"applied": false, "would_change": !unchanged, "changes": changes, "needs": "repeat with confirm:true to write and keep a backup of existing settings"}),
        );
    }
    if unchanged {
        if let Some(dir) = parent.as_ref() {
            finalize_notify(
                pp,
                ownership_state,
                dir,
                ownership,
                existing,
                existing.and(prior_file).map(|identity| (text, identity)),
                finalize,
            )?;
        }
    } else {
        let parent = match parent {
            Some(dir) => dir,
            None => open_settings_parent(pp, true)?
                .ok_or_else(|| err("io", "could not create settings directory"))?,
        };
        let _new_lock = if _lock.is_none() {
            Some(lock_settings(&parent)?)
        } else {
            None
        };
        // Bind each staged record to the file that can still be published at the target.
        let mut published = None;
        commit_locked_settings_with(
            &parent,
            pp,
            SettingsPrior {
                snapshot: snapshot
                    .as_ref()
                    .map(|snapshot| (snapshot.text.as_str(), snapshot.mode)),
                identity: prior_file,
            },
            &new,
            TOML_LIMIT,
            ".seyal.bak",
            |prepared| {
                ownership.set_notify(None);
                if let (Some(block), Some(file)) = (existing, prior_file) {
                    ownership.stage_notify(block, text, file);
                }
                if let Some(block) = inserted.as_deref() {
                    let identity = SettingsIdentity::of(prepared)?;
                    published = Some((new.as_str(), identity));
                    ownership.stage_notify(block, &new, identity);
                }
                ownership.prepare(ownership_state, pp, &parent)
            },
        )?;
        finalize_notify(
            pp,
            ownership_state,
            &parent,
            ownership,
            inserted.as_deref(),
            published,
            finalize,
        )
        .map_err(|e| {
            err(
                &e.code,
                format!(
                    "settings were written. Retry to finalize hook ownership: {}",
                    e.message
                ),
            )
        })?;
    }
    Ok(json!({"applied": !unchanged, "changes": changes, "idempotent": true}))
}

fn finalize_notify(
    target: &Path,
    state: &Path,
    dir: &std::fs::File,
    mut ownership: crate::hooks::HookOwnership,
    block: Option<&str>,
    published: Option<(&str, crate::hooks::SettingsIdentity)>,
    finalize: impl FnOnce(Option<(PathBuf, Vec<u8>)>) -> Result<(), crate::proto::ErrorBody>,
) -> Result<(), crate::proto::ErrorBody> {
    use crate::hooks::{HookOwnership, MAX_FILE, verify_settings};
    ownership.set_notify(block);
    let Some((ledger, new_record)) = ownership.prepare(state, target, dir)? else {
        return Ok(());
    };
    let check = || {
        if let Some((text, file)) = published {
            verify_settings(dir, target, Some(text), Some(file), TOML_LIMIT)?;
        }
        Ok(())
    };
    let pending = published
        .map(|_| {
            crate::private::read_bounded_following(&ledger, MAX_FILE)
                .map_err(|e| err("io", format!("could not read pending hook ownership: {e}")))
        })
        .transpose()?;
    check()?;
    finalize(Some((ledger.clone(), new_record)))?;
    if let Err(error) = check() {
        if let Some(pending) = pending {
            HookOwnership::save(Some((ledger, pending)))?;
        }
        return Err(error);
    }
    Ok(())
}

fn merge_hooks(
    doc: &mut Value,
    removals: &mut crate::hooks::Removals,
    ownership: &mut crate::hooks::HookOwnership,
    legacy: &LegacyHooks,
    install: bool,
    kind: &str,
) -> Result<Vec<Value>, crate::proto::ErrorBody> {
    let rows = legacy
        .events
        .iter()
        .map(|(event, state)| (event.clone(), install.then(|| report_cmd(state))))
        .chain(
            legacy
                .remove
                .iter()
                .filter(|event| !legacy.events.iter().any(|(e, _)| e == *event))
                .map(|event| (event.clone(), None)),
        );
    crate::hooks::edit_json_hooks(
        doc,
        removals,
        rows,
        ownership,
        |_, cmd| is_legacy_command(cmd),
        |event, cmd| {
            install && crate::hooks::profile_commands(kind, event).any(|generated| generated == cmd)
        },
    )
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "integration.inventory" => {
            let versions = p["versions"] == true;
            // Every kind the active detection manifest names with a launch command or a
            // process name (a user's manifest adds agents here), in manifest order.
            let active = rt.x_inner(|i| i.manifest.active.clone());
            let mut kinds: Vec<(&String, &crate::agents::manifest::KindManifest)> = active
                .manifest
                .kinds
                .iter()
                .filter(|(n, k)| {
                    n.as_str() != "generic" && !(k.command.is_empty() && k.process_names.is_empty())
                })
                .collect();
            kinds.sort_by_key(|(n, k)| {
                (if k.order == 0 { u32::MAX } else { k.order }, (*n).clone())
            });
            let shipped = crate::agents::manifest::Manifest::builtin();
            let setting = rt.setting_str("agents.command_path");
            let items: Vec<Value> = kinds
                .into_iter()
                .map(|(k, km)| {
                    let k = k.as_str();
                    let program = km.command.first().or(km.process_names.first());
                    let exe = program.and_then(|p| crate::agent_path::find_for_inventory(p, &setting));
                    // Only a kind's own launch command is ever run for its version; a program
                    // named only by a process-name entry is detection data, so it is never executed.
                    let launch = exe.as_ref().filter(|_| versions && !km.command.is_empty());
                    let version = launch.and_then(|e| rt.probe_output(format!("version:{}", e.display()), || {
                        crate::agent_path::probe(e, &["--version"], &setting, Duration::from_secs(3), 4096)
                            .map(|out| clip(out.lines().next().unwrap_or("").trim(), 100))
                    }));
                    // "builtin" while the kind still launches what the shipped manifest says;
                    // "manifest" for a user-defined kind or a user override of a built-in command.
                    let source = if shipped.kinds.get(k).is_some_and(|b| b.command == km.command) { "builtin" } else { "manifest" };
                    json!({"kind": k, "source": source, "installed": exe.is_some(), "path": exe, "version": version, "version_source": version.as_ref().map(|_| "observed: --version output"),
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
        "integration.unregister" => crate::agents::mcp_registration::unregister(rt, &p),
        "integration.hook_install" => {
            let kind = str_arg(&p, "kind")?;
            let Some(legacy) = legacy_hooks(rt, kind) else {
                let mut with_installer: Vec<String> = rt.x_inner(|i| {
                    i.manifest
                        .active
                        .manifest
                        .kinds
                        .iter()
                        .filter(|(_, k)| k.legacy_hooks.is_some())
                        .map(|(name, _)| name.clone())
                        .collect()
                });
                with_installer.sort();
                return Err(err(
                    "unsupported",
                    format!(
                        "automatic install here exists for these kinds: {}; a kind whose manifest entry has a `hooks` profile installs with hooks.install, and integration.hook_snippet shows what any kind would get",
                        if with_installer.is_empty() {
                            "none".to_string()
                        } else {
                            with_installer.join(", ")
                        }
                    ),
                ));
            };
            let path = str_arg(&p, "path")?;
            let pp = Path::new(path);
            if legacy.mechanism == LegacyMechanism::TomlNotify {
                return toml_install(
                    pp,
                    p["op"].as_str() != Some("uninstall"),
                    p["confirm"] == true,
                    notify_state(&legacy),
                    &rt.hook_ownership_state(),
                );
            }
            if !pp.is_absolute() || pp.extension().and_then(|e| e.to_str()) != Some("json") {
                return Err(err(
                    "invalid_params",
                    "path must be an absolute path to a .json settings file",
                ));
            }
            let install = p["op"].as_str().unwrap_or("install") != "uninstall";
            let parent = open_settings_parent(pp, false)?;
            let _lock = if p["confirm"] == true {
                parent.as_ref().map(lock_settings).transpose()?
            } else {
                None
            };
            let snapshot = match &parent {
                Some(dir) => read_settings_at(
                    dir,
                    Path::new(pp.file_name().unwrap_or_default()),
                    crate::hooks::MAX_FILE,
                )?,
                None => None,
            };
            let original = snapshot.as_ref().map(|(text, _)| text.as_str());
            let mut doc = crate::hooks::parse_json_settings(original)?;
            let before = doc.clone();
            let mut removals = crate::hooks::Removals::new();
            let state = rt.hook_ownership_state();
            let mut ownership = crate::hooks::HookOwnership::load(&state, pp, parent.as_ref())?;
            let changes = merge_hooks(
                &mut doc,
                &mut removals,
                &mut ownership,
                &legacy,
                install,
                kind,
            )?;
            let proposed = crate::hooks::rewrite_json_settings(
                original,
                &before,
                &doc,
                &removals,
                false,
                crate::agents::manifest::HookShape::Nested,
            )?;
            let unchanged = doc == before;
            let mut result = json!({"applied": false, "changes": changes, "idempotent": true});
            if !ownership.kept_user_entries.is_empty() {
                result["kept_user_entries"] = json!(ownership.kept_user_entries);
                result["ownership_note"] = json!(crate::hooks::UNRECORDED_HOOKS_NOTE);
            }
            if p["confirm"] != true {
                result["would_change"] = json!(!unchanged);
                result["needs"] = json!(
                    "repeat with confirm:true to write and keep a backup of existing settings"
                );
                return Ok(result);
            }
            if !unchanged {
                let parent = match parent {
                    Some(dir) => dir,
                    None => open_settings_parent(pp, true)?
                        .ok_or_else(|| err("io", "could not create settings directory"))?,
                };
                let _new_lock = if _lock.is_none() {
                    Some(lock_settings(&parent)?)
                } else {
                    None
                };
                let prepared = ownership.prepare(&state, pp, &parent)?;
                commit_locked_settings(
                    &parent,
                    pp,
                    snapshot.as_ref(),
                    &proposed,
                    crate::hooks::MAX_FILE,
                    ".seyal.bak",
                    prepared,
                )?;
                result["applied"] = json!(true);
            } else if let Some(parent) = &parent {
                crate::hooks::HookOwnership::save(ownership.prepare(&state, pp, parent)?)?;
            }
            Ok(result)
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
                let mut g = rt.more.core.edit()?;
                if !g.integ.views.contains_key(name) && g.integ.views.len() >= MAX_VIEWS {
                    return Err(err("limit", "too many saved views"));
                }
                g.integ.views.insert(name.to_string(), f.clone());
            }
            rt.more.core.commit()?;
            Ok(json!({"name": name, "filter": f}))
        }
        "agent.view_list" => {
            let g = rt.more.core.d.locked();
            Ok(
                json!({"views": g.integ.views.iter().map(|(k, v)| json!({"name": k, "filter": v})).collect::<Vec<_>>()}),
            )
        }
        "agent.view_delete" => {
            let name = str_arg(&p, "name")?;
            let had = rt.more.core.edit()?.integ.views.remove(name).is_some();
            if !had {
                return Err(err("not_found", format!("no view {name}")));
            }
            rt.more.core.commit()?;
            Ok(json!({"deleted": name}))
        }
        "agents.mode" => {
            if let Some(e) = p["enabled"].as_bool() {
                rt.more.core.edit()?.integ.disabled = !e;
                rt.more.core.commit()?;
            }
            Ok(json!({"enabled": !rt.more.core.d.locked().integ.disabled}))
        }
        "thread.append" => {
            let agent = str_arg(&p, "agent")?;
            let (source, role) = (str_arg(&p, "source")?, str_arg(&p, "role")?);
            if !matches!(source, "reported" | "observed" | "typed")
                || !matches!(role, "prompt" | "reply" | "edit" | "command")
            {
                return Err(err(
                    "invalid_params",
                    "source: reported|observed|typed; role: prompt|reply|edit|command",
                ));
            }
            // Only a person may record what was observed or typed; any other caller reports (HNB-11).
            if source != "reported" && !crate::access::current().has("approve") {
                return Err(err(
                    "denied",
                    "thread.append from this caller records source reported only",
                ));
            }
            let text = str_arg(&p, "text")?;
            let occupant = rt
                .reachable_occupant(agent)?
                .ok_or_else(|| err("not_found", format!("no agent {agent}")))?;
            let entries =
                rt.with_occupant(agent, &occupant, |a| thread_push(rt, a, source, role, text))?;
            Ok(json!({"entries": entries}))
        }
        "thread.get" => {
            let a = str_arg(&p, "agent")?;
            let lim = p["limit"].as_u64().unwrap_or(100).min(MAX_THREAD as u64) as usize;
            let role = p["role"].as_str();
            if role.is_some_and(|r| !matches!(r, "prompt" | "reply" | "edit" | "command")) {
                return Err(err(
                    "invalid_params",
                    "role is prompt, reply, edit or command",
                ));
            }
            let pick = |thread: &[Value]| {
                let matching: Vec<&Value> = thread
                    .iter()
                    .filter(|e| role.is_none_or(|r| e["role"] == r))
                    .collect();
                let skip = matching.len().saturating_sub(lim);
                let entries: Vec<Value> = matching.into_iter().skip(skip).cloned().collect();
                (!thread.is_empty(), entries)
            };
            // An unknown name keeps its old answer: an empty, unstructured thread.
            let (structured, entries) = match rt.reachable_occupant(a)? {
                Some(occupant) => {
                    rt.with_occupant(a, &occupant, |agent| pick(&agent.conversation.thread))?
                }
                None => (false, Vec::new()),
            };
            Ok(
                json!({"agent": a, "entries": entries, "raw_session": "unchanged; read it with agent.read or attach",
                "structured": structured}),
            )
        }
        "thread.transcript" => crate::agents::transcript::thread_transcript(rt, &p),
        "thread.recap" => {
            let a = str_arg(&p, "agent")?;
            let v = rt.call("agent.get", json!({"agent": a}))?;
            if v["text_withheld"] == "private" {
                return Err(err("private", "this agent's output is marked private"));
            }
            Ok(
                json!({"agent": a, "kind": "recap", "source": "observed", "text": clip(v["text"].as_str().unwrap_or(""), 8192),
                "note": "what the screen shows now; it is not a transcript and may omit earlier turns"}),
            )
        }
        "context.report" => {
            let agent = str_arg(&p, "agent")?;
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
            let occupant = rt
                .reachable_occupant(agent)?
                .ok_or_else(|| err("not_found", format!("no agent {agent}")))?;
            let usage = crate::agent::ContextUsage {
                used,
                limit,
                at_ms: now_ms(),
            };
            rt.with_occupant(agent, &occupant, |a| {
                a.conversation.context = Some(usage);
                context_json(&a.name, usage)
            })
        }
        "context.get" => {
            let a = str_arg(&p, "agent")?;
            let context = match rt.reachable_occupant(a)? {
                Some(occupant) => rt.with_occupant(a, &occupant, |agent| {
                    agent
                        .conversation
                        .context
                        .map(|usage| context_json(&agent.name, usage))
                })?,
                None => None,
            };
            Ok(context.unwrap_or(json!({"agent": a, "known": false, "note": "unknown: no adapter has reported it; it is never estimated"})))
        }
        other => Err(err("unknown_method", other.to_string())),
    }
}

#[cfg(test)]
mod hook_tests {
    use super::*;

    #[test]
    fn interrupted_notify_install_can_finish_or_uninstall_without_claiming_other_bytes() {
        let original = "\r\nmodel = \"stand-in\"\r\n";
        for (name, retry, external_edit) in [
            ("uninstall", false, false),
            ("retry", true, false),
            ("foreign-change", false, true),
            ("foreign-copy", false, false),
        ] {
            let root = crate::test_support::unique_dir(&format!("notify-recovery-{name}"));
            std::fs::create_dir_all(&root).unwrap();
            let root = root.canonicalize().unwrap();
            let target = root.join("config.toml");
            let ownership = root.join("state");
            std::fs::write(&target, original).unwrap();

            let interrupted = toml_install_with(&target, true, true, "idle", &ownership, |_| {
                Err(err(
                    "io",
                    "injected interruption before finishing ownership",
                ))
            })
            .unwrap_err();
            assert_eq!(interrupted.code, "io");
            let installed = std::fs::read_to_string(&target).unwrap();
            assert!(installed.starts_with(TOML_BEGIN));
            assert!(installed.ends_with(original));

            if retry {
                let result = toml_install(&target, true, true, "idle", &ownership).unwrap();
                assert_eq!(result["applied"], false);
                assert_eq!(std::fs::read_to_string(&target).unwrap(), installed);
            }
            let edited = format!("{installed}extra = true\r\n");
            if external_edit || retry {
                std::fs::write(&target, &edited).unwrap();
            }
            let copied = name == "foreign-copy";
            if copied {
                let copy = root.join("user-copy.toml");
                std::fs::write(&copy, &installed).unwrap();
                std::fs::rename(copy, &target).unwrap();
            }
            let result = toml_install(&target, false, true, "idle", &ownership).unwrap();
            if external_edit || copied {
                assert_eq!(result["applied"], false);
                assert_eq!(result["kept_user_entries"][0]["key"], "notify");
                let expected = if copied { installed } else { edited.clone() };
                assert_eq!(std::fs::read_to_string(&target).unwrap(), expected);
            } else {
                assert_eq!(result["applied"], true);
                let expected = if retry {
                    format!("{original}extra = true\r\n")
                } else {
                    original.to_owned()
                };
                assert_eq!(std::fs::read_to_string(&target).unwrap(), expected);
            }
            let _ = crate::test_support::remove_own(&root);
        }
    }

    #[test]
    fn interrupted_notify_uninstall_does_not_adopt_a_copied_block() {
        let root = crate::test_support::unique_dir("notify-recovery-uninstall-finalize");
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let target = root.join("config.toml");
        let ownership = root.join("state");
        let original = "model = \"stand-in\"\n";
        std::fs::write(&target, original).unwrap();
        toml_install(&target, true, true, "idle", &ownership).unwrap();
        let installed = std::fs::read_to_string(&target).unwrap();
        let error = toml_install_with(&target, false, true, "idle", &ownership, |_| {
            Err(err(
                "io",
                "injected interruption before finishing ownership",
            ))
        })
        .unwrap_err();
        assert_eq!(error.code, "io");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), original);

        std::fs::write(&target, &installed).unwrap();
        let kept = toml_install(&target, false, true, "idle", &ownership).unwrap();
        assert_eq!(kept["applied"], false);
        assert_eq!(kept["kept_user_entries"][0]["key"], "notify");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), installed);
        let _ = crate::test_support::remove_own(&root);
    }

    #[test]
    fn a_byte_identical_replacement_during_notify_finalization_is_not_claimed() {
        for retry in [false, true] {
            let root = crate::test_support::unique_dir("notify-finalization-replace");
            std::fs::create_dir_all(&root).unwrap();
            let root = root.canonicalize().unwrap();
            let target = root.join("config.toml");
            let ownership = root.join("state");
            std::fs::write(&target, "model = \"stand-in\"\n").unwrap();
            if retry {
                toml_install_with(&target, true, true, "idle", &ownership, |_| {
                    Err(err("io", "injected interruption"))
                })
                .unwrap_err();
            }
            let error = toml_install_with(&target, true, true, "idle", &ownership, |record| {
                let replacement = root.join("editor-copy.toml");
                std::fs::copy(&target, &replacement).unwrap();
                std::fs::rename(replacement, &target).unwrap();
                crate::hooks::HookOwnership::save(record)
            })
            .unwrap_err();
            assert_eq!(error.code, "conflict");
            let installed = std::fs::read_to_string(&target).unwrap();
            let kept = toml_install(&target, false, true, "idle", &ownership).unwrap();
            assert_eq!(kept["applied"], false);
            assert_eq!(kept["kept_user_entries"][0]["key"], "notify");
            assert_eq!(std::fs::read_to_string(&target).unwrap(), installed);
            let _ = crate::test_support::remove_own(&root);
        }
    }

    fn ours(state: &str) -> Value {
        json!([{"hooks": [{"type": "command", "command": report_cmd(state)}]}])
    }

    fn legacy_of(kind: &str) -> LegacyHooks {
        crate::agents::manifest::Manifest::builtin().kinds[kind]
            .legacy_hooks
            .clone()
            .unwrap()
    }

    #[test]
    fn unrecorded_legacy_hooks_are_kept_and_reported() {
        let old = json!({"model": "x", "hooks": {"Notification": ours("blocked")}});
        let mut doc = old.clone();
        let kind = "claude";
        let legacy = legacy_of(kind);
        let mut ownership = crate::hooks::HookOwnership::default();
        for install in [true, true, false] {
            merge_hooks(
                &mut doc,
                &mut crate::hooks::Removals::new(),
                &mut ownership,
                &legacy,
                install,
                kind,
            )
            .unwrap();
            assert!(
                ownership
                    .kept_user_entries
                    .iter()
                    .any(|entry| entry["event"] == "Notification")
            );
            if install {
                assert!(
                    doc["hooks"]["PermissionRequest"][0]
                        .to_string()
                        .contains("approval")
                );
            }
        }
        assert_eq!(doc, old);
    }

    #[test]
    fn legacy_hooks_use_append_order_and_preserve_approval() {
        assert!(report_cmd("working").contains(r#""ordering":"append""#));
        assert!(report_cmd("blocked").contains(r#""kind":"approval""#));
        for state in ["working", "blocked", "idle"] {
            assert!(is_legacy_command(&old_report_cmd(state)));
            assert!(is_legacy_command(&report_cmd(state)));
        }
    }
}

#[cfg(test)]
mod occupant_tests {
    use super::*;
    use crate::access::{self, Caller, SPAWN_SCOPE};

    fn record(name: &str, session: &str) -> crate::agent::Agent {
        let now = std::time::Instant::now();
        crate::agent::Agent {
            run: crate::agents::runs::Identity::observed(),
            name: name.into(),
            kind: "x".into(),
            pane: None,
            session: session.into(),
            unplaced_start: false,
            discovered_pgid: None,
            parent: None,
            role: None,
            lifetime: Default::default(),
            report: None,
            approval_guard: None,
            submission_generation: 0,
            report_generation: 0,
            submission_report: None,
            submission_seq: 0,
            awaiting_reported_idle: false,
            reported_work: None,
            completion_emitted: false,
            provider_session: None,
            observed_provider_session: None,
            transcript: None,
            created: now,
            state_since: now,
            state_since_ms: crate::agents::now_ms(),
            observed_work_ended: None,
            last_state: crate::agent::State::Unknown,
            last_display_state: crate::agent::State::Unknown,
            last_wait: None,
            wait_since: now,
            turn_record: Default::default(),
            conversation: Default::default(),
        }
    }

    /// A pane token's caller for `session`.
    fn pane(session: &str) -> Caller {
        let mut c = Caller::full();
        c.scopes = vec!["read".into(), "input".into(), SPAWN_SCOPE.into()];
        c.panes = Some(vec![format!("p-{session}")]);
        c.sessions = Some(vec![session.into()]);
        c
    }

    #[test]
    fn a_pane_read_is_decided_for_the_record_it_returns() {
        let rt = Runtime::new();
        {
            let mut agents = rt.agents.locked();
            for (name, session, text) in [("me", "s-me", "mine"), ("other", "s-other", "theirs")] {
                let mut a = record(name, session);
                thread_push(&rt, &mut a, "typed", "reply", text);
                a.conversation.context = Some(crate::agent::ContextUsage {
                    used: if text == "mine" { 1 } else { 2 },
                    limit: 10,
                    at_ms: 0,
                });
                agents.insert(name.into(), a);
            }
        }
        // The handler alone, with no gate: what a gate decision for an earlier holder of the
        // name would leave behind.
        let as_me = |m: &str, name: &str| {
            access::with_caller(Some(pane("s-me")), || {
                call(&rt, m, json!({"agent": name})).unwrap()
            })
        };
        assert_eq!(
            as_me("thread.get", "me").unwrap()["entries"][0]["text"],
            "mine"
        );
        for m in ["thread.get", "thread.transcript"] {
            assert_eq!(as_me(m, "other").unwrap_err().code, "denied", "{m}");
        }
        // The name moves to the other record, as a rename and reuse between gate and read would.
        rt.call("agent.rename", json!({"agent": "me", "to": "moved"}))
            .unwrap();
        rt.call("agent.rename", json!({"agent": "other", "to": "me"}))
            .unwrap();
        for m in ["thread.get", "thread.transcript"] {
            assert_eq!(as_me(m, "me").unwrap_err().code, "denied", "{m}");
        }
        // Thread and context moved with their record, in the same step as the name.
        assert_eq!(
            as_me("thread.get", "moved").unwrap()["entries"][0]["text"],
            "mine"
        );
        // Context answers name the record's holder now, not the name it was reported under.
        let moved = rt.call("context.get", json!({"agent": "moved"})).unwrap();
        assert_eq!(
            (moved["agent"].as_str(), moved["used"].as_u64()),
            (Some("moved"), Some(1)),
            "{moved}"
        );
        let reused = rt.call("context.get", json!({"agent": "me"})).unwrap();
        assert_eq!(
            (reused["agent"].as_str(), reused["used"].as_u64()),
            (Some("me"), Some(2)),
            "{reused}"
        );
        assert_eq!(
            rt.call("thread.get", json!({"agent": "me"})).unwrap()["entries"][0]["text"],
            "theirs"
        );
        // A record that goes takes its conversation with it; the next one under the name is empty.
        rt.agents.locked().remove("moved");
        rt.agents
            .locked()
            .insert("moved".into(), record("moved", "s-new"));
        let fresh = rt.call("thread.get", json!({"agent": "moved"})).unwrap();
        assert_eq!(fresh["entries"].as_array().unwrap().len(), 0, "{fresh}");
        assert_eq!(fresh["structured"], false);
        assert_eq!(
            rt.call("context.get", json!({"agent": "moved"})).unwrap()["known"],
            false
        );
    }
}
