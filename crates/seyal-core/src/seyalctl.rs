//! The seyalctl command-line client as a library function, so both the `seyalctl` binary and the
//! app's `--ctl` mode run the same code. `seyalctl <action> [json-params]` calls any action. `seyalctl <action> [json-params]` calls any action.
//!
//! Exit codes: 0 ok, 1 action error, 2 usage, 3 daemon unreachable, 4 denied, 5 not found.
use crate::{
    client::{Client, ClientError, ToolEndpoint},
    runtime::scripting,
};
use serde_json::Value;

const USAGE: &str = "usage: seyalctl [--json] [--standalone] <action> [json-params]\n       seyalctl work <create|list|get|link|decide|close|archive|search> ...   (work records)\n       seyalctl config init|check|print|path|reload   |   seyalctl hook install|uninstall <kind> [--yes]\n       --standalone (or SEYAL_STANDALONE=1) runs the action in this process with no daemon: nothing persists, no detach/attach\n       seyalctl help [action] [--json]   describe actions (works without a daemon)\n       seyalctl completion bash|zsh|fish | events [after-seq] | skill | compat-pane <verb...> | compat-mux <verb...> | --version\nexit codes: 0 ok, 1 action error, 2 usage, 3 daemon unreachable, 4 denied, 5 not found, 6 incompatible service (upgrade seyalctl or seyald)";

/// Exit code when the running service and this `seyalctl` share no protocol major (or the service
/// lacks a required feature). Documented in docs/cli.md; stable.
const INCOMPATIBLE: i32 = 6;

fn code_for(msg: &str) -> i32 {
    match msg.split(':').next().unwrap_or("") {
        "denied" | "missing_scope" => 4,
        "not_found" | "unknown_method" => 5,
        "incompatible_protocol" | "missing_feature" => INCOMPATIBLE,
        "invalid_params" => 2,
        _ => 1,
    }
}

/// A hook's JSON from stdin, at most 1 MiB (exit 2 over that or when it cannot be read).
fn read_hook_stdin() -> Vec<u8> {
    // One byte past the cap tells an oversize payload from one that fits exactly.
    const CAP: u64 = 1 << 20;
    let mut raw = Vec::new();
    if let Err(e) = std::io::Read::read_to_end(
        &mut std::io::Read::take(std::io::stdin(), CAP + 1),
        &mut raw,
    ) {
        eprintln!("cannot read stdin: {e}");
        std::process::exit(2);
    }
    if raw.len() as u64 > CAP {
        eprintln!("stdin is over 1 MiB");
        std::process::exit(2);
    }
    raw
}

/// Runs the CLI with `argv` (without the program name).
pub fn run(argv: Vec<String>) -> anyhow::Result<()> {
    let mut args: Vec<String> = argv;
    let json = args.iter().any(|a| a == "--json");
    args.retain(|a| a != "--json");
    let standalone = args.iter().any(|a| a == "--standalone")
        || std::env::var_os("SEYAL_STANDALONE").is_some_and(|v| v == "1");
    args.retain(|a| a != "--standalone");
    // `work <verb> ...` is argv sugar over the work.* actions; the daemon does the work.
    if args.first().is_some_and(|a| a == "work") {
        match crate::work_cli::translate(&args[1..]) {
            Ok((method, params)) => args = vec![method, params.to_string()],
            Err(m) => {
                eprintln!("invalid_params: {m}");
                std::process::exit(2);
            }
        }
    }
    // `agent <verb> ...` is argv sugar over the agent.* actions (`agent report` is handled below).
    if args.first().is_some_and(|a| a == "agent")
        && args.get(1).is_some_and(|v| crate::agent_cli::handles(v))
    {
        match crate::agent_cli::translate(&args[1..]) {
            Ok((method, params)) => args = vec![method, params.to_string()],
            Err(m) => {
                eprintln!("invalid_params: {m}");
                std::process::exit(2);
            }
        }
    }
    let mut sugar: Option<String> = None;
    if args
        .first()
        .is_some_and(|a| matches!(a.as_str(), "config" | "hook"))
    {
        match crate::ctl_cfg::translate(&args[0], &args[1..]) {
            Ok((method, params)) => {
                sugar = Some(method.clone());
                args = vec![method, params.to_string()];
            }
            Err(m) => {
                eprintln!("{m}");
                std::process::exit(2);
            }
        }
    }
    let limits = take_limits(&mut args);
    let mut args = args.into_iter();
    let socket = ToolEndpoint::discover();
    let Some(method) = args.next() else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    if let Some(message) = seyal_client::channel::foreign_pane_refusal() {
        exit_action_error(
            json,
            &format!("foreign_channel: {message}"),
            3,
            "not_dispatched",
            false,
        );
    }
    if let Some(limits) = limits {
        return run_action(&method, args.next(), &socket, json, Some(&limits));
    }
    if standalone
        && matches!(
            method.as_str(),
            "run" | "events" | "compat-pane" | "compat-mux" | "setup"
        )
    {
        eprintln!("{method} needs a running daemon and is not available in standalone mode");
        std::process::exit(2);
    }
    match method.as_str() {
        "--version" | "version" => {
            println!("seyalctl {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        "--help" | "-h" => {
            println!("{USAGE}");
            return Ok(());
        }
        "help" => {
            let which = args.next();
            let help = if !standalone && let Ok(mut client) = socket.connect_negotiated() {
                client
                    .call("help", serde_json::json!({"action": which}))
                    .map_err(|e| {
                        let message = e.to_string();
                        let (code, detail) =
                            message.split_once(": ").unwrap_or(("error", &message));
                        (code.to_string(), detail.to_string())
                    })
            } else {
                scripting::help_json(which.as_deref())
            };
            return match help {
                Ok(v) if json => {
                    println!("{v}");
                    Ok(())
                }
                Ok(Value::Array(all)) => {
                    for a in &all {
                        println!(
                            "{:<28} [{}] {}",
                            a["name"].as_str().unwrap_or(""),
                            a["scope"].as_str().unwrap_or(""),
                            a["description"].as_str().unwrap_or("")
                        );
                    }
                    println!("\nseyalctl help <action> for params and an example");
                    Ok(())
                }
                Ok(one) => {
                    print!("{}", scripting::help_text(&one));
                    Ok(())
                }
                Err((c, m)) => {
                    if json {
                        println!(
                            "{}",
                            serde_json::json!({"error": {"code": c, "message": m}})
                        );
                    } else {
                        eprintln!("{}: {}", printable(&c), printable(&m));
                    }
                    std::process::exit(code_for(&c))
                }
            };
        }
        "completion" => {
            // seyalctl completion bash|zsh|fish: print a completion script generated from the registry.
            let shell = args.next().unwrap_or_default();
            return match crate::completion::script(&shell, &crate::runtime::ACTIONS) {
                Ok(s) => {
                    print!("{s}");
                    Ok(())
                }
                Err(e) => {
                    eprintln!("{}", printable(&e.to_string()));
                    std::process::exit(2)
                }
            };
        }
        "setup" => {
            // seyalctl setup [<kind>] [--dry-run]: register Seyal's MCP server with the
            // installed agent CLIs (idempotent). seyal-term does this on its own at start.
            // seyalctl setup [<kind>] --remove [--any-install] [--dry-run]: unregister it, through
            // `integration.unregister`.
            let rest: Vec<String> = args.collect();
            let remove = rest.iter().any(|a| a == "--remove");
            let any_install = rest.iter().any(|a| a == "--any-install");
            let dry = rest.iter().any(|a| a == "--dry-run");
            let only = rest.iter().find(|a| !a.starts_with("--")).cloned();
            let mut client = match socket.connect_negotiated() {
                Ok(client) => Some(client),
                Err(e) if crate::client::incompatible_message("seyalctl", &e).is_some() => {
                    eprintln!(
                        "{}",
                        crate::client::incompatible_message("seyalctl", &e).unwrap_or_default()
                    );
                    std::process::exit(INCOMPATIBLE)
                }
                Err(crate::client::ClientError::Connect(e))
                    if e.kind() == std::io::ErrorKind::NotFound =>
                {
                    None
                }
                Err(e) => return Err(e.into()),
            };
            if let Some(c) = client.as_mut()
                && let Some(token) = std::env::var("SEYAL_TOKEN")
                    .ok()
                    .or_else(crate::client::pane_token)
                && let Err(e) = c.call("core.auth", serde_json::json!({"token": token}))
                && !seyal_client::channel::refused_elsewhere(&token, &e)
            {
                return Err(e.into());
            }
            let manifest = match client.as_mut() {
                Some(c) => {
                    let info =
                        c.call("agent.manifest", serde_json::json!({"registration": true}))?;
                    crate::integrations::registration_manifest(info)?
                }
                None => {
                    let state_dir = match crate::runtime::Runtime::check_default_state_channel() {
                        Ok(()) => Some(crate::runtime::Runtime::default_state_dir()),
                        Err(error) => {
                            eprintln!("cannot read saved registration profiles: {error}");
                            None
                        }
                    };
                    let config_agents = crate::userconfig::path()
                        .and_then(|p| p.parent().map(|d| d.join("agents")));
                    crate::agents::manifest::Store::with_read_only_overrides(
                        state_dir.as_deref(),
                        config_agents.as_deref(),
                    )
                    .active
                    .manifest
                }
            };
            let agents = match only {
                Some(a) => vec![a],
                None => crate::integrations::registrable(&manifest),
            };
            if remove {
                return remove_registrations(client, &manifest, &agents, any_install, dry);
            }
            if !dry
                && agents
                    .iter()
                    .any(|a| manifest.kinds.get(a).is_some_and(|k| !k.mcp_add.is_empty()))
            {
                let grant = match client.as_mut() {
                    Some(c) => {
                        c.call("settings.get", serde_json::json!({"key": "mcp.grant"}))?["value"]
                            .as_bool()
                    }
                    None => None,
                };
                if grant != Some(true) {
                    anyhow::bail!("denied: MCP registration requires consent (mcp.grant)");
                }
            }
            let command_path = match client.as_mut() {
                Some(c) if !dry => c.call(
                    "settings.get",
                    serde_json::json!({"key": "agents.command_path"}),
                )?["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                _ => String::new(),
            };
            for a in agents {
                let (outcome, cmd) = crate::integrations::register_in_on_path(
                    &manifest,
                    &a,
                    dry,
                    None,
                    &command_path,
                );
                println!(
                    "{a}: {outcome:?}{}",
                    if cmd.is_empty() {
                        String::new()
                    } else {
                        format!("  ({})", cmd.join(" "))
                    }
                );
            }
            if !dry {
                println!("{}", crate::integrations::OPT_IN);
                let sb = crate::security::secure::sandbox_status();
                println!(
                    "isolation: these integrations run as your user and are not isolated from it; OS sandbox for isolation.run children here: {} ({})",
                    sb["status"].as_str().unwrap_or("unknown"),
                    sb["mechanism"].as_str().unwrap_or("none")
                );
            }
            return Ok(());
        }
        "run" => {
            // seyalctl run [--label L] [--split right|below|tab] [--wait] [--timeout MS] [--text T] -- cmd args...
            // Starts a command in a new pane of the live Seyal window; with --wait, blocks until it
            // ends and exits with its status.
            let rest: Vec<String> = args.collect();
            let (mut label, mut split, mut wait, mut timeout, mut text) =
                (None, "right".to_string(), false, 600_000u64, None);
            let mut i = 0;
            let mut argv: Vec<String> = vec![];
            while i < rest.len() {
                match rest[i].as_str() {
                    "--label" => {
                        label = rest.get(i + 1).cloned();
                        i += 2;
                    }
                    "--split" => {
                        split = rest.get(i + 1).cloned().unwrap_or_default();
                        i += 2;
                    }
                    "--timeout" => {
                        timeout = rest
                            .get(i + 1)
                            .and_then(|t| t.parse().ok())
                            .unwrap_or(timeout);
                        i += 2;
                    }
                    "--text" => {
                        text = rest.get(i + 1).cloned();
                        i += 2;
                    }
                    "--wait" => {
                        wait = true;
                        i += 1;
                    }
                    "--" => {
                        argv = rest[i + 1..].to_vec();
                        break;
                    }
                    other => anyhow::bail!(
                        "unknown option {other}; usage: seyalctl run [--label L] [--split right|below|tab] [--wait] -- cmd args..."
                    ),
                }
            }
            let mut p = serde_json::json!({"argv": argv, "title": label});
            match split.as_str() {
                "right" => p["dir"] = "right".into(),
                "below" | "down" => p["dir"] = "down".into(),
                "tab" => p["tab"] = true.into(),
                other => anyhow::bail!("--split must be right, below or tab (got {other})"),
            }
            if let Some(t) = text {
                p["text"] = t.into();
            }
            if socket.can_start_default() {
                crate::integrations::ensure_running(std::time::Duration::from_secs(15), None)
                    .map_err(anyhow::Error::msg)?;
            }
            let mut c = connect(&socket);
            let made = c.call("pane.new", p)?;
            if crate::agents::lifecycle::placement_refused(&made) {
                if json {
                    println!("{made}");
                }
                let placement = &made["placement"];
                let needed = &placement["needed"];
                let available = &placement["available"];
                anyhow::bail!(
                    "pane placement needs {} columns and {} lines, available {} columns and {} lines",
                    needed["columns"],
                    needed["lines"],
                    available["columns"],
                    available["lines"]
                );
            }
            let session = made["session"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| anyhow::anyhow!("pane.new returned no session"))?;
            if json {
                println!("{made}");
            } else {
                println!(
                    "pane {} (session {session})",
                    made["pane"].as_str().unwrap_or("?")
                );
            }
            if wait {
                let w = c.call(
                    "session.wait",
                    serde_json::json!({"session": session, "timeout_ms": timeout, "until_exit": true}),
                )?;
                if w["timed_out"] == true {
                    eprintln!("timed out");
                    std::process::exit(124);
                }
                std::process::exit(w["exit_code"].as_i64().unwrap_or(0) as i32);
            }
            return Ok(());
        }
        "skill" if args.clone().any(|a| a == "--short") => {
            print!("{}", crate::orch_skill::guide());
            return Ok(());
        }
        "skill" => {
            // Version-matched agent guide, generated from the action registry (never hand-written drift).
            println!(
                "# Seyal control guide (seyal-core {})\n",
                env!("CARGO_PKG_VERSION")
            );
            println!(
                "Call any action with `seyalctl <action> '<json params>'` or via the MCP tool of the same name (dots become underscores). `seyalctl help <action>` shows one."
            );
            println!(
                "State is observed from the terminal screen; reported agent states are claims. Waits are bounded; always pass timeout_ms."
            );
            println!(
                "Raw input is `session.send_text`; submitting a command and waiting is `session.run`; background argv execution is `job.start`.\n"
            );
            for a in crate::runtime::ACTIONS.iter() {
                println!(
                    "- `{}` [{}] {} Params: `{}`",
                    a.name, a.scope, a.description, a.params
                );
            }
            return Ok(());
        }
        "compat-pane" | "compat-mux" => {
            // Command shim: verbs of other tools mapped onto our actions. Unsupported verbs and
            // flags fail with an explicit error; nothing is guessed.
            let argv: Vec<String> = args.collect();
            let mut c = connect(&socket);
            let mut last = Ok(Value::Null);
            for action in ["compat.read", "compat.input", "compat.call"] {
                last = c.call(action, serde_json::json!({"shim": method, "argv": argv}));
                // A denial for a too-low tier tries the next tier; every other outcome is final.
                if !matches!(&last, Err(e) if e.to_string().starts_with("denied")) {
                    break;
                }
            }
            match last {
                Ok(v) => {
                    println!("{}", serde_json::to_string_pretty(&v)?);
                    return Ok(());
                }
                Err(e) => {
                    let msg = e.to_string();
                    eprintln!("{}", printable(&msg));
                    std::process::exit(code_for(&msg));
                }
            }
        }
        "agent" if args.as_slice().first().is_some_and(|a| a == "report") => {
            // seyalctl agent report <state> [message...]: this pane's own status (needs $SEYAL_PANE).
            let rest: Vec<String> = args.skip(1).collect();
            let (Some(state), Some(pane)) = (rest.first(), seyal_client::channel::pane_id()) else {
                eprintln!(
                    "usage: seyalctl agent report <working|idle|blocked|done|failed> [message]  (run inside a Seyal pane)"
                );
                std::process::exit(2);
            };
            let message = (rest.len() > 1).then(|| rest[1..].join(" "));
            let mut c = connect_with(&socket, None, false, false);
            return match c.call(
                "pane.report",
                serde_json::json!({"pane": pane, "state": state, "message": message}),
            ) {
                Ok(v) => {
                    println!("{v}");
                    Ok(())
                }
                Err(e) => {
                    let msg = e.to_string();
                    eprintln!("{}", printable(&msg));
                    std::process::exit(code_for(&msg));
                }
            };
        }
        "agent" if args.as_slice().first().is_some_and(|a| a == "hook") => {
            // seyalctl agent hook <kind> <event>: an agent hook's JSON arrives on stdin and the
            // event table in `hooks` says what it means for this pane. An event that says nothing
            // about state (most notification types) changes nothing and exits 0.
            let rest: Vec<String> = args.skip(1).collect();
            let (Some(kind), Some(event)) = (rest.first(), rest.get(1)) else {
                eprintln!("usage: seyalctl agent hook <kind> <event>  (hook JSON on stdin)");
                std::process::exit(2);
            };
            if crate::hooks::ancestry::suppress(kind, rest.get(2).map(String::as_str)) {
                use std::io::Read;
                let _ = std::io::copy(
                    &mut std::io::stdin().take((1 << 20) + 1),
                    &mut std::io::sink(),
                );
                if let Some(pane) = seyal_client::channel::pane_id()
                    && let Ok(mut client) = socket.connect_with_timeout(Some(HOOK_DEADLINE))
                {
                    let _ = client.set_reply_timeout(Some(HOOK_DEADLINE / 3));
                    let auth = crate::client::pane_token().is_none_or(|token| {
                        client
                            .call("core.auth", serde_json::json!({"token":token}))
                            .is_ok()
                    });
                    if auth {
                        let _ = client.call(
                            "pane.report",
                            serde_json::json!({"pane":pane,
                            "hook":{"kind":kind,"event":event,"ancestry_suppressed":true}}),
                        );
                    }
                }
                return Ok(());
            }
            let Some(pane) = seyal_client::channel::pane_id() else {
                eprintln!(
                    "usage: seyalctl agent hook <kind> <event>  (hook JSON on stdin; inside a Seyal pane)"
                );
                std::process::exit(2);
            };
            let raw = read_hook_stdin();
            // A payload that is not JSON still tells which event fired, but nothing more.
            let payload: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
            // The daemon maps every kind, built in or not, with the `hooks` profile of the manifest
            // in effect (the one the installer wrote the hook from, overrides included), which this
            // short-lived process does not have: it forwards bounded fields of the payload.
            // No `core.hello` here (nor in `agent report` and `agent subagent`, which agents fire
            // from hooks too): the `core.info` channel check that every local connection makes is
            // the only extra round trip, and these never block an agent. They fail open as
            // before; a service that does not agree refuses or ignores the report, and the next
            // `seyalctl` command says why.
            // The hook runs before the agent's dialog and agents give their hooks a second or two:
            // connecting, authenticating and reporting share one deadline, so a stuck daemon
            // cannot hold the agent up. Nothing is printed (some agents put a hook's output in
            // front of the model).
            let begun = std::time::Instant::now();
            let mut c = connect_with(&socket, Some(HOOK_DEADLINE), false, false);
            let left = || {
                HOOK_DEADLINE
                    .saturating_sub(begun.elapsed())
                    .max(std::time::Duration::from_millis(1))
            };
            let _ = c.set_reply_timeout(Some(left()));
            // A payload with more fields than are forwarded whole, or too big for one control
            // frame, is cut only where the cut cannot change the mapped state. Which fields the
            // event's rules read, and how, only the daemon knows, so it is asked only then. An
            // event that cannot be cut so is not reported (exit 1); the installed command
            // discards the status and the message, so the agent never sees them.
            // If the kind's profile is reloaded between the probe and the report, Seyal refuses
            // the fitted report and it is fitted again, within the same deadline.
            let mut call = |request: serde_json::Value| {
                let _ = c.set_reply_timeout(Some(left()));
                c.call("pane.report", request)
            };
            let sent =
                crate::hooks::send_hook_report(&pane, kind, event, &payload, &mut call, &|| {
                    begun.elapsed() < HOOK_DEADLINE
                });
            return match sent {
                Ok(_) => Ok(()),
                Err(crate::hooks::SendFailure::NotReported(not_reported)) => {
                    eprintln!("{}", not_reported.message());
                    std::process::exit(not_reported.exit_code());
                }
                Err(crate::hooks::SendFailure::Call(e)) => {
                    let msg = e.to_string();
                    eprintln!("{}", printable(&msg));
                    std::process::exit(code_for(&msg));
                }
            };
        }
        "agent" if args.as_slice().first().is_some_and(|a| a == "subagent") => {
            // seyalctl agent subagent start|stop: an agent hook's JSON arrives on stdin.
            let rest: Vec<String> = args.skip(1).collect();
            let (Some(event), Some(pane)) = (rest.first(), seyal_client::channel::pane_id()) else {
                eprintln!(
                    "usage: seyalctl agent subagent <start|stop>  (hook JSON on stdin; inside a Seyal pane)"
                );
                std::process::exit(2);
            };
            let raw = read_hook_stdin();
            #[derive(serde::Deserialize)]
            struct Hook {
                agent_id: String,
                agent_type: Option<String>,
            }
            let hook: Hook = match serde_json::from_slice(&raw) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("invalid hook JSON on stdin: {e}");
                    std::process::exit(2);
                }
            };
            let mut c = connect_with(&socket, None, false, false);
            return match c.call(
                "pane.subagent",
                serde_json::json!({"pane": pane, "event": event, "id": hook.agent_id, "kind": hook.agent_type}),
            ) {
                Ok(v) => {
                    println!("{v}");
                    Ok(())
                }
                Err(e) => {
                    let msg = e.to_string();
                    eprintln!("{}", printable(&msg));
                    std::process::exit(code_for(&msg));
                }
            };
        }
        "events" => {
            // seyalctl events [after-seq]: follow the event stream as JSON lines.
            let mut after: u64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(0);
            let mut c = connect(&socket);
            loop {
                let r = c.poll_events(after, 30_000)?;
                for e in r["events"].as_array().into_iter().flatten() {
                    println!("{e}");
                    after = after.max(e["seq"].as_u64().unwrap_or(after));
                }
            }
        }
        _ => {}
    }
    if let Some(m) = &sugar {
        return run_sugar(m, args.next(), &socket, standalone, json);
    }
    if standalone {
        return run_standalone(&method, args.next(), json);
    }
    run_action(&method, args.next(), &socket, json, None)
}

/// `setup --remove`: one result line per kind, through `integration.unregister` on the service.
/// Without a service only a preview is possible: consent cannot be read, so nothing is removed.
fn remove_registrations(
    mut client: Option<Client>,
    manifest: &crate::agents::manifest::Manifest,
    agents: &[String],
    any_install: bool,
    dry: bool,
) -> anyhow::Result<()> {
    if client.is_none() && !dry {
        anyhow::bail!("denied: removing an MCP registration requires consent (mcp.grant)");
    }
    let named = agents.len() == 1;
    let (mut failed, mut returns) = (false, false);
    for kind in agents {
        let (outcome, command, why) = match client.as_mut() {
            Some(c) => {
                let v = c.call(
                    "integration.unregister",
                    serde_json::json!({"kind": kind, "any_install": any_install, "confirm": !dry}),
                )?;
                returns |= v["returns_at_start"] == true;
                let command: Vec<String> = serde_json::from_value(v["command"].clone())?;
                (
                    v["outcome"].as_str().unwrap_or("failed").to_string(),
                    command,
                    v["why"].as_str().map(str::to_string),
                )
            }
            None => {
                let (removal, command) =
                    crate::integrations::unregister_in(manifest, kind, any_install, true);
                let why = removal.detail().map(str::to_owned).or_else(|| {
                    (removal == crate::integrations::Removal::NotRemovable)
                        .then(|| crate::integrations::manual_removal(manifest, kind))
                });
                (removal.name().to_string(), command, why)
            }
        };
        failed |= matches!(outcome.as_str(), "failed" | "other_install")
            || (named && outcome == "not_removable");
        let detail = match outcome.as_str() {
            "other_install" => {
                " (kept: it starts another install; add --any-install to remove it)".to_string()
            }
            _ => why.map(|w| format!(" ({w})")).unwrap_or_default(),
        };
        let command = if command.is_empty() {
            String::new()
        } else {
            format!("  ({})", command.join(" "))
        };
        println!(
            "{kind}: {}{command}",
            printable(&format!("{outcome}{detail}"))
        );
    }
    if returns && !dry {
        println!(
            "The app registers again at its next start. To stay unregistered: seyalctl settings.set '{{\"key\":\"integrations.auto_register\",\"value\":false}}'"
        );
    }
    if failed {
        anyhow::bail!("not every registration was removed");
    }
    Ok(())
}

/// Takes `--as-caller <json>` off the front of `args`: what another Seyal sends with a call it makes
/// for a caller that holds less than everything (`host.api`). `core.restrict` parameters; they
/// must name scopes and actions, so a malformed one never means "no limits".
fn take_limits(args: &mut Vec<String>) -> Option<Value> {
    use crate::remote::host_calls::LIMITS;
    if args.first().is_none_or(|a| a != LIMITS) {
        return None;
    }
    let limits = args
        .get(1)
        .and_then(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|l| l["scopes"].is_array() && l["actions"].is_array());
    let Some(limits) = limits else {
        eprintln!("invalid_params: {LIMITS} takes a JSON object with scopes and actions");
        std::process::exit(2);
    };
    args.drain(..2);
    Some(limits)
}

/// One action over the socket, held to `limits` when given.
fn run_action(
    method: &str,
    params: Option<String>,
    socket: &ToolEndpoint,
    json: bool,
    limits: Option<&Value>,
) -> anyhow::Result<()> {
    let params: Value = match params {
        Some(p) => match serde_json::from_str(&p) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("invalid_params: params must be JSON: {e}");
                std::process::exit(2);
            }
        },
        None => Value::Object(Default::default()),
    };
    let mut c = connect_with(socket, None, true, json);
    if let Some(limits) = limits {
        use crate::remote::host_calls::{LIMITS_HELD, NOT_CALLED, narrow};
        if let Err(e) = narrow(&mut c, limits) {
            eprintln!("{}: {}", printable(&e.code), printable(&e.message));
            std::process::exit(NOT_CALLED);
        }
        eprintln!("{LIMITS_HELD}");
    }
    // `call_listing` only walks registered read-only listing methods without explicit page params.
    match seyal_client::Calls::call_listing(&mut c, method, params) {
        Ok(v) => {
            println!(
                "{}",
                if json {
                    v.to_string()
                } else {
                    serde_json::to_string_pretty(&v)?
                }
            );
            Ok(())
        }
        Err(e) => {
            let message = e.to_string();
            let outcome = if matches!(e, ClientError::Service(_)) {
                "service_error"
            } else {
                "unknown"
            };
            exit_action_error(json, &message, code_for(&message), outcome, false);
        }
    }
}

/// How long `agent hook` may take in all, from connecting to the daemon's answer.
const HOOK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(2);

fn connect(socket: &ToolEndpoint) -> Client {
    connect_with(socket, None, true, false)
}

/// Connects. `negotiate` sends `core.hello` first (once; it is the first request on the
/// connection). An incompatible service exits with [`INCOMPATIBLE`] and a plain message.
/// `reply` bounds all the calls made here together (`None`: the client's default for each).
fn connect_with(
    socket: &ToolEndpoint,
    reply: Option<std::time::Duration>,
    negotiate: bool,
    json: bool,
) -> Client {
    let begun = std::time::Instant::now();
    let opened = if negotiate {
        socket.connect_negotiated()
    } else {
        socket.connect_with_timeout(reply)
    };
    let mut c = opened.unwrap_or_else(|e| {
        if let Some(message) = crate::client::incompatible_message("seyalctl", &e) {
            exit_action_error(json, &message, INCOMPATIBLE, "not_dispatched", false);
        }
        let fallback = matches!(
            &e,
            ClientError::Connect(io)
                if matches!(io.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused)
        );
        let recovery = if socket.can_start_default() {
            "start the service if it is stopped"
        } else {
            "check that the selected service is running"
        };
        let message = format!(
            "connection_failed: cannot reach seyald at {}: {e} ({recovery})",
            socket.display()
        );
        exit_action_error(json, &message, 3, "not_dispatched", fallback);
    });
    if let Some(reply) = reply {
        let left = reply.saturating_sub(begun.elapsed());
        let _ = c.set_reply_timeout(Some(left.max(std::time::Duration::from_millis(1))));
    }
    // Inside a pane: the pane's own token limits this connection to that pane and session.
    if let Some(token) = crate::client::pane_token()
        && let Err(e) = c.call("core.auth", serde_json::json!({"token": token}))
        && !seyal_client::channel::refused_elsewhere(&token, &e)
    {
        exit_action_error(json, &e.to_string(), 4, "not_dispatched", false);
    }
    c
}

fn exit_action_error(
    json: bool,
    message: &str,
    status: i32,
    outcome: &str,
    mcp_fallback: bool,
) -> ! {
    if json {
        let (code, detail) = message.split_once(": ").unwrap_or(("error", message));
        println!(
            "{}",
            serde_json::json!({"error": {
                "code": code, "message": detail, "outcome": outcome, "mcp_fallback": mcp_fallback
            }})
        );
    } else {
        eprintln!("{}", printable(message));
    }
    std::process::exit(status)
}

/// One action against an in-process runtime: no socket is bound, no daemon is started.
fn run_standalone(method: &str, params: Option<String>, json: bool) -> anyhow::Result<()> {
    let params: Value = match params {
        Some(p) => serde_json::from_str(&p).unwrap_or_else(|e| {
            eprintln!("invalid_params: params must be JSON: {e}");
            std::process::exit(2)
        }),
        None => Value::Object(Default::default()),
    };
    let s = crate::standalone::open();
    eprintln!("{}", s.explain());
    match s.rt.call(method, params) {
        Ok(v) => {
            println!(
                "{}",
                if json {
                    v.to_string()
                } else {
                    serde_json::to_string_pretty(&v)?
                }
            );
            Ok(())
        }
        Err(e) => {
            let msg = format!("{}: {}", e.code, e.message);
            eprintln!("{}", printable(&msg));
            std::process::exit(code_for(&msg));
        }
    }
}

/// `config ...` and `hook ...`: through the daemon when one is running (so a running app sees
/// the change), else in this process for the verbs that only touch the user's files.
fn run_sugar(
    method: &str,
    params: Option<String>,
    socket: &ToolEndpoint,
    standalone: bool,
    json: bool,
) -> anyhow::Result<()> {
    let params: Value = params
        .and_then(|p| serde_json::from_str(&p).ok())
        .unwrap_or_default();
    let live = if standalone {
        None
    } else {
        match socket.connect_negotiated() {
            Ok(c) => Some(c),
            Err(e) => {
                if let Some(message) = crate::client::incompatible_message("seyalctl", &e) {
                    eprintln!("{}", printable(&message));
                    std::process::exit(INCOMPATIBLE);
                }
                if !matches!(&e, ClientError::Connect(io) if matches!(
                    io.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                )) {
                    exit_action_error(json, &e.to_string(), 3, "not_dispatched", false);
                }
                None
            }
        }
    };
    let result = match live {
        Some(mut c) => c.call(method, params).map_err(|e| e.to_string()),
        None if crate::ctl_cfg::offline_ok(method) => crate::standalone::open()
            .rt
            .call(method, params)
            .map_err(|e| format!("{}: {}", e.code, e.message)),
        None => {
            eprintln!(
                "cannot reach seyald at {} (start it, or run Seyal)",
                socket.display()
            );
            std::process::exit(3)
        }
    };
    match result {
        Ok(v) => {
            let (text, code) = crate::ctl_cfg::render(method, &v);
            println!("{}", if json { v.to_string() } else { text });
            if code != 0 {
                std::process::exit(code);
            }
            Ok(())
        }
        Err(msg) => {
            eprintln!("{}", printable(&msg));
            std::process::exit(code_for(&msg));
        }
    }
}

/// An error text with every control character (an escape sequence a child process or a remote
/// printed) shown as `\u{..}`, so it cannot move the cursor or fake output on the person's
/// terminal. Newlines and tabs stay.
pub(crate) fn printable(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                format!("\\u{{{:x}}}", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}

#[cfg(test)]
mod printable_tests {
    #[test]
    fn escapes_leave_no_control_character() {
        assert_eq!(super::printable("a\u{1b}[2Jb\n"), "a\\u{1b}[2Jb\n");
    }
}
