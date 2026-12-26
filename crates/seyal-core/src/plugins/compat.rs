//! Scripting surfaces for other tools (SCRIPT-016/026/027/028/029): plugin pane entry points,
//! version-matched skill text generated from the registry, two command shims (`compat-pane`,
//! `compat-mux`) that translate common pane/session verbs into our actions, and an action bridge
//! manifest for external UIs.
//!
//! Shims advertise only what they support; an unknown verb or flag is an explicit error, never a
//! guess. Targets are always explicit (no "current pane"). Verbs carry a scope tier, and each
//! entry point (`compat.read`, `compat.input`, `compat.call`) only runs verbs at or below its own
//! scope, so a shim never grants more than the action it was called through.

use crate::sync::LockExt;
use std::{path::Path, sync::Arc};

use serde_json::{Value, json};

use crate::platform::clip;
use crate::platform::now_ms;
use crate::private::write_durable;
use crate::runtime::str_arg;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "plugin.pane",
        description: "Open a TUI a plugin declares in its manifest (panes) in a real PTY so native terminal protocols work; placement right|down (split next to `pane`) or tab (new tab in the pane's workspace); closing the pane ends it",
        scope: "control",
        params: "{plugin, entry, pane, placement?:'right'|'down'|'tab', dir?:'right'|'down'}",
    },
    ActionSpec {
        name: "skill.topics",
        description: "Topics of the version-matched agent guide, generated from this daemon's action registry",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "skill.get",
        description: "One topic of the guide (or overview) for the installed version",
        scope: "read",
        params: "{topic?}",
    },
    ActionSpec {
        name: "skill.install",
        description: "Write the guide as SKILL.md into a directory you name, or the short orchestration guide where a kind's manifest `instructions` says (kind). Without confirm:true it only shows the diff, path and a digest; confirm:true must repeat that digest and fails if the file changed. Refuses to overwrite a SKILL.md it did not generate",
        scope: "approve",
        params: "{dir?, kind?, mcp?, digest?, confirm?}",
    },
    ActionSpec {
        name: "compat.verbs",
        description: "Verbs the compat-pane or compat-mux shim supports, with required flags and scope tier",
        scope: "read",
        params: "{shim:'compat-pane'|'compat-mux'}",
    },
    ActionSpec {
        name: "compat.read",
        description: "Run a shim verb that only reads (list, capture, status)",
        scope: "read",
        params: "{shim, argv:[string]}",
    },
    ActionSpec {
        name: "compat.input",
        description: "Run a shim verb that reads or types into a session",
        scope: "input",
        params: "{shim, argv:[string]}",
    },
    ActionSpec {
        name: "compat.call",
        description: "Run any supported shim verb, including create, split and close",
        scope: "control",
        params: "{shim, argv:[string]}",
    },
    ActionSpec {
        name: "bridge.manifest",
        description: "Versioned description for an external UI: actions with scopes, default keymap, current topology. Experimental",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "bridge.install",
        description: "Write a bridge descriptor file you name (confirm:true), atomically with a backup; refuses a newer bridge version. Experimental",
        scope: "approve",
        params: "{path, confirm?}",
    },
    ActionSpec {
        name: "bridge.uninstall",
        description: "Remove a bridge descriptor this daemon wrote, restoring the backup if there was one",
        scope: "approve",
        params: "{path, confirm?}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

pub const BRIDGE_VERSION: u64 = 1;
const MARK: &str = "<!-- seyal-skill:generated -->";

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Tier {
    Read,
    Input,
    Control,
}

struct Verb {
    name: &'static str,
    tier: Tier,
    /// flag -> takes a value
    flags: &'static [(&'static str, bool)],
    needs_target: bool,
    usage: &'static str,
}

const MUX: &[Verb] = &[
    Verb {
        name: "new-session",
        tier: Tier::Control,
        flags: &[("-d", false), ("-s", true), ("-x", true), ("-y", true)],
        needs_target: false,
        usage: "new-session -d [-s name] [-x cols] [-y rows] [command...]",
    },
    Verb {
        name: "list-sessions",
        tier: Tier::Read,
        flags: &[],
        needs_target: false,
        usage: "list-sessions",
    },
    Verb {
        name: "has-session",
        tier: Tier::Read,
        flags: &[("-t", true)],
        needs_target: true,
        usage: "has-session -t session",
    },
    Verb {
        name: "send-keys",
        tier: Tier::Input,
        flags: &[("-t", true), ("-l", false)],
        needs_target: true,
        usage: "send-keys -t session [-l] key...",
    },
    Verb {
        name: "capture-pane",
        tier: Tier::Read,
        flags: &[("-t", true), ("-p", false)],
        needs_target: true,
        usage: "capture-pane -p -t session",
    },
    Verb {
        name: "kill-session",
        tier: Tier::Control,
        flags: &[("-t", true)],
        needs_target: true,
        usage: "kill-session -t session",
    },
    Verb {
        name: "rename-session",
        tier: Tier::Control,
        flags: &[("-t", true)],
        needs_target: true,
        usage: "rename-session -t session new-name",
    },
    Verb {
        name: "split-window",
        tier: Tier::Control,
        flags: &[("-t", true), ("-h", false), ("-v", false)],
        needs_target: true,
        usage: "split-window -t pane [-h|-v] [command...]",
    },
    Verb {
        name: "kill-pane",
        tier: Tier::Control,
        flags: &[("-t", true)],
        needs_target: true,
        usage: "kill-pane -t pane",
    },
    Verb {
        name: "select-pane",
        tier: Tier::Control,
        flags: &[("-t", true)],
        needs_target: true,
        usage: "select-pane -t pane",
    },
    Verb {
        name: "list-panes",
        tier: Tier::Read,
        flags: &[],
        needs_target: false,
        usage: "list-panes",
    },
];

const PANE: &[Verb] = &[
    Verb {
        name: "workspace-list",
        tier: Tier::Read,
        flags: &[],
        needs_target: false,
        usage: "workspace-list",
    },
    Verb {
        name: "pane-list",
        tier: Tier::Read,
        flags: &[],
        needs_target: false,
        usage: "pane-list",
    },
    Verb {
        name: "pane-read",
        tier: Tier::Read,
        flags: &[("--session", true)],
        needs_target: true,
        usage: "pane-read --session id",
    },
    Verb {
        name: "pane-send",
        tier: Tier::Input,
        flags: &[("--session", true), ("--enter", false)],
        needs_target: true,
        usage: "pane-send --session id [--enter] text...",
    },
    Verb {
        name: "pane-split",
        tier: Tier::Control,
        flags: &[("--pane", true), ("--direction", true)],
        needs_target: true,
        usage: "pane-split --pane id --direction right|down [command...]",
    },
    Verb {
        name: "pane-close",
        tier: Tier::Control,
        flags: &[("--pane", true)],
        needs_target: true,
        usage: "pane-close --pane id",
    },
    Verb {
        name: "pane-focus",
        tier: Tier::Control,
        flags: &[("--pane", true)],
        needs_target: true,
        usage: "pane-focus --pane id",
    },
    Verb {
        name: "wait",
        tier: Tier::Read,
        flags: &[
            ("--session", true),
            ("--contains", true),
            ("--timeout", true),
        ],
        needs_target: true,
        usage: "wait --session id --contains text --timeout ms",
    },
    Verb {
        name: "agent-status",
        tier: Tier::Read,
        flags: &[("--agent", true)],
        needs_target: false,
        usage: "agent-status [--agent name]",
    },
    Verb {
        name: "agent-send",
        tier: Tier::Input,
        flags: &[("--agent", true)],
        needs_target: true,
        usage: "agent-send --agent name text...",
    },
];

fn table(shim: &str) -> Result<&'static [Verb], crate::proto::ErrorBody> {
    match shim {
        "compat-mux" => Ok(MUX),
        "compat-pane" => Ok(PANE),
        _ => Err(err("invalid_params", "shim is compat-pane or compat-mux")),
    }
}

struct Parsed {
    flags: Vec<(String, Option<String>)>,
    rest: Vec<String>,
}
impl Parsed {
    fn get(&self, f: &str) -> Option<&str> {
        self.flags
            .iter()
            .find(|(k, _)| k == f)
            .and_then(|(_, v)| v.as_deref())
    }
    fn has(&self, f: &str) -> bool {
        self.flags.iter().any(|(k, _)| k == f)
    }
}

fn parse(v: &Verb, args: &[String]) -> Result<Parsed, crate::proto::ErrorBody> {
    let (mut flags, mut rest, mut i) = (vec![], vec![], 0);
    while i < args.len() {
        let a = &args[i];
        if rest.is_empty() && a.starts_with('-') && a.len() > 1 {
            let Some((_, takes)) = v.flags.iter().find(|(f, _)| f == a) else {
                return Err(err(
                    "unsupported_flag",
                    format!(
                        "{} does not support {a}; supported: {}",
                        v.name,
                        v.flags.iter().map(|f| f.0).collect::<Vec<_>>().join(" ")
                    ),
                ));
            };
            if *takes {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| err("invalid_params", format!("{a} needs a value")))?;
                flags.push((a.clone(), Some(val.clone())));
            } else {
                flags.push((a.clone(), None));
            }
        } else {
            rest.push(a.clone());
        }
        i += 1;
    }
    Ok(Parsed { flags, rest })
}

fn key_call(session: &str, k: &str) -> (String, Value) {
    let key = match k {
        "Enter" | "Tab" | "Escape" | "Up" | "Down" | "Left" | "Right" => {
            Some((k.to_string(), false))
        }
        "BSpace" => Some(("Backspace".to_string(), false)),
        _ if k.len() == 3 && k.starts_with("C-") => Some((k[2..].to_lowercase(), true)),
        _ => None,
    };
    match key {
        Some((key, ctrl)) => (
            "session.send_key".into(),
            json!({"session": session, "key": key, "ctrl": ctrl}),
        ),
        None => (
            "session.type_text".into(),
            json!({"session": session, "text": if k == "Space" { " " } else { k }}),
        ),
    }
}

fn translate(
    shim: &str,
    argv: &[String],
) -> Result<(Tier, Vec<(String, Value)>), crate::proto::ErrorBody> {
    let verbs = table(shim)?;
    let name = argv
        .first()
        .ok_or_else(|| err("invalid_params", "argv is empty"))?;
    let v = verbs.iter().find(|v| v.name == name).ok_or_else(|| {
        err(
            "unsupported",
            format!(
                "{shim} does not support {name}; supported: {}",
                verbs.iter().map(|v| v.name).collect::<Vec<_>>().join(", ")
            ),
        )
    })?;
    let p = parse(v, &argv[1..])?;
    let target_flag = v.flags.first().map(|f| f.0).unwrap_or("-t");
    let target = p.get(target_flag).map(String::from);
    if v.needs_target && target.is_none() {
        return Err(err(
            "invalid_params",
            format!("{name} needs an explicit {target_flag}; there is no implicit current target"),
        ));
    }
    let t = target.clone().unwrap_or_default();
    let calls: Vec<(String, Value)> = match (shim, v.name) {
        ("compat-mux", "new-session") => {
            if !p.has("-d") {
                return Err(err(
                    "unsupported_flag",
                    "new-session needs -d: attaching is a terminal client's job",
                ));
            }
            let mut c = vec![(
                "session.create".to_string(),
                json!({"argv": p.rest, "cols": p.get("-x").and_then(|x| x.parse::<u16>().ok()), "rows": p.get("-y").and_then(|x| x.parse::<u16>().ok())}),
            )];
            if let Some(n) = p.get("-s") {
                c.push((
                    "session.rename".into(),
                    json!({"session": "$created", "name": n}),
                ));
            }
            c
        }
        ("compat-mux", "list-sessions") => vec![("session.list".into(), json!({}))],
        ("compat-mux", "has-session") => vec![("session.list".into(), json!({"match": t}))],
        ("compat-mux", "send-keys") => {
            if p.rest.is_empty() {
                return Err(err("invalid_params", "send-keys needs keys"));
            }
            if p.has("-l") {
                // Typing is a stream: text over one message is sent as consecutive messages.
                let text = p.rest.join(" ");
                seyal_protocol::limits::split_input(&text)
                    .into_iter()
                    .map(|part| {
                        (
                            "session.type_text".into(),
                            json!({"session": t, "text": part}),
                        )
                    })
                    .collect()
            } else {
                p.rest.iter().map(|k| key_call(&t, k)).collect()
            }
        }
        ("compat-mux", "capture-pane") => {
            if !p.has("-p") {
                return Err(err(
                    "unsupported_flag",
                    "capture-pane needs -p (print); buffers are not supported",
                ));
            }
            vec![("session.read".into(), json!({"session": t}))]
        }
        ("compat-mux", "kill-session") => vec![("session.close".into(), json!({"session": t}))],
        ("compat-mux", "rename-session") => vec![(
            "session.rename".into(),
            json!({"session": t, "name": p.rest.first().ok_or_else(|| err("invalid_params", "a new name is required"))?}),
        )],
        ("compat-mux", "split-window") => vec![(
            "pane.split".into(),
            json!({"pane": t, "dir": if p.has("-v") { "down" } else { "right" }, "argv": p.rest}),
        )],
        ("compat-mux", "kill-pane") => {
            vec![("pane.close".into(), json!({"pane": t, "confirm": true}))]
        }
        ("compat-mux", "select-pane") => vec![("pane.focus".into(), json!({"pane": t}))],
        ("compat-mux", "list-panes")
        | ("compat-pane", "pane-list")
        | ("compat-pane", "workspace-list") => vec![("layout.get".into(), json!({}))],
        ("compat-pane", "pane-read") => vec![("session.read".into(), json!({"session": t}))],
        ("compat-pane", "pane-send") => {
            let mut c = vec![(
                "session.type_text".to_string(),
                json!({"session": t, "text": p.rest.join(" ")}),
            )];
            if p.has("--enter") {
                c.push((
                    "session.send_key".into(),
                    json!({"session": t, "key": "Enter"}),
                ));
            }
            c
        }
        ("compat-pane", "pane-split") => {
            let d = p.get("--direction").unwrap_or("right");
            if !matches!(d, "right" | "down") {
                return Err(err("invalid_params", "direction is right or down"));
            }
            vec![(
                "pane.split".into(),
                json!({"pane": t, "dir": d, "argv": p.rest}),
            )]
        }
        ("compat-pane", "pane-close") => {
            vec![("pane.close".into(), json!({"pane": t, "confirm": true}))]
        }
        ("compat-pane", "pane-focus") => vec![("pane.focus".into(), json!({"pane": t}))],
        ("compat-pane", "wait") => vec![(
            "session.wait".into(),
            json!({"session": t, "contains": p.get("--contains"), "timeout_ms": p.get("--timeout").and_then(|x| x.parse::<u64>().ok()).unwrap_or(10_000).min(60_000)}),
        )],
        ("compat-pane", "agent-status") => match p.get("--agent") {
            Some(a) => vec![("agent.get".into(), json!({"agent": a}))],
            None => vec![("agent.list".into(), json!({}))],
        },
        ("compat-pane", "agent-send") => vec![(
            "agent.prompt".into(),
            json!({"agent": t, "text": p.rest.join(" ")}),
        )],
        _ => return Err(err("unsupported", "no translation")),
    };
    Ok((v.tier, calls))
}

/// Error codes callers can branch on. Each is returned by at least one action in this build
/// (checked against the source by a test), so the guide cannot list codes that do not exist.
pub const ERROR_CODES: &[(&str, &str)] = &[
    (
        "invalid_params",
        "a parameter is missing, mistyped or out of bounds",
    ),
    (
        "not_found",
        "the session, pane, plugin or file does not exist",
    ),
    (
        "denied",
        "the action is not allowed here (scope, root or policy)",
    ),
    (
        "conflict",
        "the request clashes with current state (already exists, duplicate key)",
    ),
    (
        "confirmation_required",
        "repeat the call with confirm:true after reviewing it",
    ),
    (
        "not_approved",
        "the approval request has not been answered yes",
    ),
    (
        "timeout",
        "the action exceeded its time bound and was stopped",
    ),
    ("busy", "a concurrency bound is reached; retry later"),
    ("too_large", "the result or input exceeds its size cap"),
    (
        "unknown_method",
        "no such action; `help` and `actions.list` show what exists",
    ),
    (
        "incompatible",
        "a plugin manifest does not fit this platform or core version",
    ),
    (
        "unsupported",
        "a compatibility shim does not implement that verb",
    ),
    (
        "hash_mismatch",
        "a pinned file no longer matches its recorded hash",
    ),
    (
        "migration_failed",
        "a plugin's state migration failed; the plugin stays inactive",
    ),
    ("disabled", "the plugin is not active"),
];

fn errors_text() -> String {
    let mut t = format!(
        "# Error codes (seyal-core {})

An action failure is `{{code, message}}`; branch on `code`, show `message`.

",
        env!("CARGO_PKG_VERSION")
    );
    for (c, m) in ERROR_CODES {
        t.push_str(&format!("- `{c}`: {m}\n"));
    }
    t
}

fn topics() -> Vec<(String, Vec<&'static ActionSpec>)> {
    let mut m: std::collections::BTreeMap<String, Vec<&'static ActionSpec>> = Default::default();
    for a in crate::runtime::ACTIONS.iter() {
        m.entry(a.name.split('.').next().unwrap_or("").to_string())
            .or_default()
            .push(a);
    }
    m.into_iter().collect()
}

fn overview() -> String {
    format!(
        "# Seyal control guide (seyal-core {})\n\nCall any action with `seyalctl <action> '<json params>'`; `seyalctl help <action>` shows one. Reported states are claims; screen reads are observed. Waits are bounded: pass timeout_ms. Topics: {}.\nFetch a topic with `seyalctl skill.get '{{\"topic\":\"<name>\"}}'`; this text is generated from the installed daemon, so it matches its version.\n",
        env!("CARGO_PKG_VERSION"),
        topics()
            .iter()
            .map(|t| t.0.clone())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn topic_text(name: &str) -> Option<String> {
    let t = topics().into_iter().find(|t| t.0 == name)?;
    Some(
        t.1.iter()
            .map(|a| {
                format!(
                    "- `{}` [{}] {} Params: `{}`",
                    a.name, a.scope, a.description, a.params
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

/// The context a plugin pane program receives: the pane it opens beside, its tab and workspace
/// (only for a caller that is not limited to particular targets). `plugin.pane` takes no agent or
/// selection, so those two are omitted, never filled in. See `plugins::context`.
fn pane_context(rt: &Runtime, pane: &str) -> Vec<(&'static str, String)> {
    use crate::plugins::context;
    let mut env = Vec::new();
    context::set(&mut env, "pane", pane);
    if !crate::access::current().restricted() {
        let m = rt.model.locked();
        let found = m.workspaces.iter().find_map(|w| {
            w.tabs.iter().find_map(|t| {
                let mut ids = vec![];
                if let Some(root) = &t.root {
                    root.panes(&mut ids);
                }
                ids.iter()
                    .any(|i| i == pane)
                    .then(|| (w.id.clone(), t.id.clone()))
            })
        });
        if let Some((w, t)) = found {
            context::set(&mut env, "workspace", &w);
            context::set(&mut env, "tab", &t);
        }
    }
    env
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "plugin.pane" => {
            let (plugin, entry, pane) = (
                str_arg(&p, "plugin")?,
                str_arg(&p, "entry")?,
                str_arg(&p, "pane")?,
            );
            let argv = {
                let pl = rt.px().table.locked();
                let s = pl
                    .items
                    .iter()
                    .find(|s| s.manifest.name == plugin)
                    .ok_or_else(|| err("not_found", format!("no plugin {plugin}")))?;
                if !s.active {
                    return Err(err("not_active", "the plugin is staged but not approved"));
                }
                s.manifest
                    .panes
                    .iter()
                    .find(|e| e.name == entry)
                    .ok_or_else(|| err("not_found", format!("{plugin} declares no pane {entry}")))?
                    .argv
                    .clone()
            };
            // Drop the copies of panes that have closed, then run the reviewed bytes from a fresh
            // private copy (like every other plugin run path), never the live directory. The copy
            // lives as long as the pane and is reaped when the pane is gone. Refuses on integrity
            // failure, so a plugin whose files changed since review cannot run here.
            let live: Vec<String> = rt
                .model
                .locked()
                .panes
                .iter()
                .map(|p| p.id.clone())
                .collect();
            rt.px()
                .host
                .reap_pane_copies(|p| live.iter().any(|x| x == p));
            let (copy_root, argv) = rt
                .px()
                .host
                .stage_pane_copy(plugin, &argv)
                .map_err(|(c, m)| err(c, m))?;
            let ctx = pane_context(rt, pane);
            let held = crate::plugins::focus::mark(rt, pane);
            let placement = p["placement"]
                .as_str()
                .or(p["dir"].as_str())
                .unwrap_or("right");
            let spawn: CallResult = (|| {
                Ok(match placement {
                    "right" | "down" => {
                        let env: serde_json::Map<String, Value> = ctx
                            .iter()
                            .map(|(k, v)| ((*k).to_string(), json!(v)))
                            .collect();
                        rt.call(
                            "pane.split",
                            json!({"pane": pane, "dir": placement, "argv": argv, "env": env}),
                        )?
                    }
                    "tab" => {
                        let workspace = {
                            let m = rt.model.locked();
                            m.workspaces
                                .iter()
                                .find(|w| {
                                    w.tabs.iter().any(|t| {
                                        let mut ids = vec![];
                                        if let Some(root) = &t.root {
                                            root.panes(&mut ids);
                                        }
                                        ids.iter().any(|i| i == pane)
                                    })
                                })
                                .map(|w| w.id.clone())
                                .ok_or_else(|| err("not_found", format!("no pane {pane}")))?
                        };
                        // `tab.create` takes no environment, so the context goes by `env`, which runs
                        // the same program with the same argv.
                        let mut wrapped = vec!["/usr/bin/env".to_string()];
                        wrapped.extend(ctx.iter().map(|(k, v)| format!("{k}={v}")));
                        wrapped.extend(argv.iter().cloned());
                        rt.call(
                        "tab.create",
                        json!({"workspace": workspace, "name": format!("{plugin}:{entry}"), "argv": if ctx.is_empty() { argv.clone() } else { wrapped }}),
                    )?
                    }
                    o => {
                        return Err(err(
                            "invalid_params",
                            format!("placement {o}: use right, down or tab"),
                        ));
                    }
                })
            })();
            let r = match spawn {
                Ok(r) => r,
                // Nothing opened: the private copy (if any) is not needed and is removed at once.
                Err(e) => {
                    if let Some(root) = &copy_root {
                        let _ = std::fs::remove_dir_all(root);
                    }
                    return Err(e);
                }
            };
            // A linked plugin's copy must outlive this call: the pane's process runs from it. Tie
            // it to the new pane so it is reaped when that pane closes; if no pane id came back,
            // drop it now. An inline plugin has no copy (it runs its approved argv directly).
            if let Some(root) = copy_root {
                match r["pane"].as_str() {
                    Some(new_pane) => rt.px().host.keep_pane_copy(new_pane, root),
                    None => {
                        let _ = std::fs::remove_dir_all(&root);
                    }
                }
            }
            // A plugin pane never takes the focus of a person who may be typing elsewhere.
            if let Some(h) = &held {
                let new_pane = r["pane"].as_str().unwrap_or_default();
                crate::plugins::focus::restore(rt, h, new_pane, r["tab"].as_str());
            }
            Ok(
                json!({"opened": r, "plugin": plugin, "entry": entry, "placement": placement, "cleanup": "the process runs in the pane's PTY and ends when the pane closes"}),
            )
        }
        "skill.topics" => Ok(
            json!({"version": env!("CARGO_PKG_VERSION"), "topics": topics().iter().map(|t| json!({"topic": t.0, "actions": t.1.len()})).chain(std::iter::once(json!({"topic": "errors", "actions": 0}))).collect::<Vec<_>>(), "generated": true}),
        ),
        "skill.get" => {
            let topic = p["topic"].as_str().unwrap_or("overview");
            let text = if topic == "overview" {
                overview()
            } else if topic == "orchestrate" {
                crate::orch_skill::guide()
            } else if topic == "errors" {
                errors_text()
            } else {
                topic_text(topic).ok_or_else(|| {
                    err(
                        "not_found",
                        format!("no topic {topic}; skill.topics lists them"),
                    )
                })?
            };
            Ok(
                json!({"version": env!("CARGO_PKG_VERSION"), "topic": topic, "text": text, "generated": true, "external_instructions": false}),
            )
        }
        "skill.install" if !p["kind"].is_null() => rt.install_orchestration_guide(&p),
        "skill.install" => {
            let dir = str_arg(&p, "dir")?;
            if !Path::new(dir).is_absolute() || !Path::new(dir).is_dir() {
                return Err(err(
                    "invalid_params",
                    "dir must be an existing absolute directory",
                ));
            }
            let file = Path::new(dir).join("SKILL.md");
            let existing = std::fs::read_to_string(&file).ok();
            if existing.as_deref().is_some_and(|t| !t.contains(MARK)) {
                return Err(err(
                    "refused",
                    "a SKILL.md that Seyal did not generate is there; it was not touched",
                ));
            }
            let body = format!(
                "---\nname: seyal\ndescription: Control the Seyal terminal workspace (sessions, panes, jobs, agents) through its installed daemon; version {}\n---\n{MARK}\n{}\nTopic guides: `seyalctl skill.topics`.\n",
                env!("CARGO_PKG_VERSION"),
                overview()
            );
            if p["confirm"] != true {
                return Ok(
                    json!({"written": false, "path": file, "would_replace": existing.is_some(), "needs": "repeat with confirm:true"}),
                );
            }
            write_durable(&file, body.as_bytes()).map_err(|e| err("io", e.to_string()))?;
            Ok(json!({"written": true, "path": file, "version": env!("CARGO_PKG_VERSION")}))
        }
        "compat.verbs" => {
            let t = table(str_arg(&p, "shim")?)?;
            Ok(
                json!({"verbs": t.iter().map(|v| json!({"verb": v.name, "usage": v.usage, "scope": match v.tier { Tier::Read => "read", Tier::Input => "input", Tier::Control => "control" }})).collect::<Vec<_>>(),
                "unsupported": "any other verb or flag returns unsupported / unsupported_flag; targets must be explicit"}),
            )
        }
        "compat.read" | "compat.input" | "compat.call" => {
            let shim = str_arg(&p, "shim")?;
            let argv: Vec<String> = serde_json::from_value(p["argv"].clone())
                .map_err(|_| err("invalid_params", "argv:[string]"))?;
            if argv.len() > 64 || argv.iter().any(|a| a.len() > 4096) {
                return Err(err("invalid_params", "too many or too long arguments"));
            }
            let (tier, calls) = translate(shim, &argv)?;
            let ceiling = match m {
                "compat.read" => Tier::Read,
                "compat.input" => Tier::Input,
                _ => Tier::Control,
            };
            if tier > ceiling {
                return Err(err(
                    "denied",
                    format!(
                        "{} needs a higher scope than {m}; use compat.input or compat.call",
                        argv[0]
                    ),
                ));
            }
            let mut results = vec![];
            let mut created: Option<String> = None;
            for (action, mut params) in calls {
                if params["session"] == "$created" {
                    params["session"] = json!(created.clone().unwrap_or_default());
                }
                let v = rt.call(&action, params)?;
                if let Some(s) = v["session"].as_str().filter(|_| action == "session.create") {
                    created = Some(s.to_string());
                }
                results.push(json!({"action": action, "result": v}));
            }
            // verbs that answer a question get a plain answer too
            let answer = match (shim, argv[0].as_str()) {
                ("compat-mux", "has-session") => {
                    let want = argv
                        .iter()
                        .position(|a| a == "-t")
                        .and_then(|i| argv.get(i + 1))
                        .cloned()
                        .unwrap_or_default();
                    let found = results[0]["result"].as_array().is_some_and(|l| {
                        l.iter()
                            .any(|s| s["session"] == want.as_str() || s["name"] == want.as_str())
                    });
                    json!({"exists": found})
                }
                (_, "agent-status") => {
                    json!({"status_names": "working|idle|blocked|done|failed|unknown", "source": "see each agent's source field (observed or reported)"})
                }
                _ => Value::Null,
            };
            Ok(json!({"shim": shim, "verb": argv[0], "calls": results, "answer": answer}))
        }
        "bridge.manifest" => {
            let topo = rt.call("layout.get", json!({})).ok();
            Ok(
                json!({"bridge_version": BRIDGE_VERSION, "experimental": true, "core_version": env!("CARGO_PKG_VERSION"), "protocol": crate::proto::VERSION,
                "actions": crate::runtime::ACTIONS.iter().map(|a| json!({"name": a.name, "scope": a.scope, "params": a.params})).collect::<Vec<_>>(),
                "keymap": rt.call("keys.list", json!({})).ok(), "topology": topo.map(|t| t["model"].clone()), "at_ms": now_ms(),
                "note": "an external UI maps its own actions and keys onto these; nothing is synchronized unless the UI polls topology"}),
            )
        }
        "bridge.install" => {
            let path = str_arg(&p, "path")?;
            let pp = Path::new(path);
            if !pp.is_absolute() {
                return Err(err("invalid_params", "path must be absolute"));
            }
            if let Some(old) = std::fs::read(pp)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                && old["bridge_version"]
                    .as_u64()
                    .is_some_and(|v| v > BRIDGE_VERSION)
            {
                return Err(err(
                    "version",
                    "the existing descriptor is from a newer bridge version; not overwritten",
                ));
            }
            let doc = json!({"seyal_bridge": true, "experimental": true, "bridge_version": BRIDGE_VERSION, "core_version": env!("CARGO_PKG_VERSION"), "socket": crate::socket::discover().socket, "installed_ms": now_ms()});
            if p["confirm"] != true {
                return Ok(json!({"written": false, "would_write": doc, "replaces": pp.exists()}));
            }
            if pp.exists() {
                let existing = std::fs::read(pp).unwrap_or_default();
                if serde_json::from_slice::<Value>(&existing)
                    .ok()
                    .is_none_or(|v| v["seyal_bridge"] != true)
                {
                    return Err(err(
                        "refused",
                        "a file that is not a Seyal bridge descriptor is there; not touched",
                    ));
                }
                let mut b = pp.as_os_str().to_owned();
                b.push(".bak");
                write_durable(Path::new(&b), &existing).map_err(|e| err("io", e.to_string()))?;
            }
            write_durable(pp, doc.to_string().as_bytes()).map_err(|e| err("io", e.to_string()))?;
            Ok(json!({"written": true, "path": path, "experimental": true}))
        }
        "bridge.uninstall" => {
            let path = str_arg(&p, "path")?;
            let pp = Path::new(path);
            let doc: Value = std::fs::read(pp)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .ok_or_else(|| err("not_found", "no descriptor there"))?;
            if doc["seyal_bridge"] != true {
                return Err(err("refused", "not a Seyal bridge descriptor; not touched"));
            }
            if p["confirm"] != true {
                return Err(err("confirm_required", "repeat with confirm:true"));
            }
            let mut b = pp.as_os_str().to_owned();
            b.push(".bak");
            let b = std::path::PathBuf::from(b);
            if b.exists() {
                std::fs::rename(&b, pp).map_err(|e| err("io", e.to_string()))?;
                Ok(json!({"removed": true, "restored_backup": true}))
            } else {
                std::fs::remove_file(pp).map_err(|e| err("io", clip(&e.to_string(), 100)))?;
                Ok(json!({"removed": true, "restored_backup": false}))
            }
        }
        other => Err(err("unknown_method", other.to_string())),
    }
}

#[cfg(test)]
mod error_topic_tests {
    #[test]
    fn every_listed_error_code_exists_in_the_source() {
        fn read(path: &std::path::Path, out: &mut String) {
            if path.is_dir() {
                let mut entries: Vec<_> = std::fs::read_dir(path).unwrap().flatten().collect();
                entries.sort_by_key(|e| e.path());
                for e in entries {
                    read(&e.path(), out);
                }
            } else {
                out.push_str(&std::fs::read_to_string(path).unwrap());
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut src = String::new();
        for rel in [
            "runtime",
            "plugins.rs",
            "plugins/directory.rs",
            "terminal",
            "workspace/config.rs",
            "workspace/config_calls.rs",
            "redact.rs",
            "requests.rs",
            "access.rs",
            "pool.rs",
            "jobs.rs",
            "layout",
            "plugins/market.rs",
            "runtime/mod.rs",
            "childenv.rs",
            "gitsafe.rs",
            "private.rs",
            "security/secure.rs",
        ] {
            read(&root.join(rel), &mut src);
        }
        // compat.rs holds the list itself; blank its entries so they cannot vouch for themselves.
        src += &include_str!("compat.rs").replace(" (\"", " (\u{0}");
        for (code, _) in super::ERROR_CODES {
            assert!(
                src.contains(&format!("err(\"{code}\"")) || src.contains(&format!("\"{code}\"")),
                "error code {code} is not returned anywhere"
            );
        }
    }
}
