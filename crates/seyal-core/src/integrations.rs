//! Making Seyal the thing agents reach for, by default: register the MCP server with the agent
//! CLIs that are installed, and start the app when a tool call arrives while it is not running.

use std::{
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

use crate::server;

const NAME: &str = "seyal";

/// Instructions a client adds to the agent's context when it connects (MCP `instructions`), so
/// "open a seyal pane" means these tools, not another multiplexer the agent happens to run in.
pub const INSTRUCTIONS: &str = "Seyal is the user's terminal workspace. When the user says seyal \
(a seyal pane, tab, terminal, window or session), use these seyal_* tools; do not use any other terminal \
multiplexer or pane tool you may be running inside for that request. Open a pane or tab: seyal_pane_new \
(can run a program, or type a command with text + submit=true, never put \\n in text). Run a command and get its output and exit code: seyal_run_command. \
Look at a pane: seyal_session_read; wait for text or exit: seyal_session_wait. Agents: seyal_agent_start, \
seyal_agent_prompt, seyal_agent_wait, seyal_agent_handover. Anything else: find it with \
seyal_actions_search and run it with seyal_call. Results mark what was observed versus what an agent claimed. If a tool answers \"the mcp profile is off\", \
the shared MCP profile is off: ask the user whether they want to turn it on (Settings > Agents > Integrate with installed agents, or `seyalctl settings.set '{\"key\":\"mcp.grant\",\"value\":true}'`; no restart needed); do not change it for them.";

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Newly registered.
    Registered,
    AlreadyRegistered,
    /// The agent CLI is not installed.
    NotInstalled,
    Failed(String),
}

fn on_path(program: &str) -> bool {
    let mut c = crate::childenv::command("sh");
    c.args(["-c", &format!("command -v {program} >/dev/null 2>&1")]);
    crate::childenv::run_output(c, crate::childenv::PS_TIMEOUT, 4096)
        .is_ok_and(|o| o.success() && o.complete)
}

fn mcp_binary() -> Option<PathBuf> {
    let p = std::fs::canonicalize(std::env::current_exe().ok()?)
        .ok()?
        .with_file_name("seyal-mcp");
    p.exists().then_some(p)
}

/// What `seyalctl setup` prints after registering: when the adapter holds the shared profile,
/// how to turn it on or off, and what it holds while it is off.
pub const OPT_IN: &str = "seyal-mcp holds the shared mcp profile while `mcp.grant` is on: on by default for a fresh install, while an existing install keeps its earlier choice. Approval-gated actions still ask you. Turn it on or off with Integrate with installed agents in Settings > Agents, or `seyalctl settings.set '{\"key\":\"mcp.grant\",\"value\":true}'` (false turns it off). While the shared mcp profile is off seyal-mcp holds no permissions unless you issue it a token with `token.issue` (profile mcp) and give it as SEYAL_TOKEN; until then every tool call returns 'the mcp profile is off'.";

/// Registers `seyal-mcp` with `agent` (`claude` or `codex`) at user scope. Idempotent. The adapter
/// holds the shared profile while `mcp.grant` is on (the default for a fresh install): see [`OPT_IN`].
pub fn register(agent: &str, dry_run: bool, launch: Option<Vec<String>>) -> (Outcome, Vec<String>) {
    if !matches!(agent, "claude" | "codex") {
        return (Outcome::Failed(format!("unknown agent {agent}")), vec![]);
    }
    if !on_path(agent) {
        return (Outcome::NotInstalled, vec![]);
    }
    let mut list = crate::childenv::command(agent);
    list.args(["mcp", "list"]);
    let listed = match crate::childenv::run_output(list, crate::childenv::LOCAL_TIMEOUT, 1 << 20) {
        Ok(o) if o.success() && o.complete => String::from_utf8_lossy(&o.stdout).to_string(),
        Ok(o) if o.timed_out => {
            return (
                Outcome::Failed(format!(
                    "{} mcp list did not finish within {} s",
                    agent,
                    crate::childenv::LOCAL_TIMEOUT.as_secs()
                )),
                vec![],
            );
        }
        Ok(_) => {
            return (
                Outcome::Failed(format!("{agent} mcp list did not return a complete result")),
                vec![],
            );
        }
        Err(e) => return (Outcome::Failed(e.to_string()), vec![]),
    };
    if listed.lines().any(|l| l.trim_start().starts_with(NAME)) {
        return (Outcome::AlreadyRegistered, vec![]);
    }
    // How the agent starts our MCP server: `seyal-term --mcp` from the app, `seyal-mcp` from the CLI.
    let Some(launch) =
        launch.or_else(|| mcp_binary().map(|p| vec![p.to_string_lossy().to_string()]))
    else {
        return (
            Outcome::Failed("seyal-mcp not found next to this program".into()),
            vec![],
        );
    };
    let mut cmd: Vec<String> = if agent == "claude" {
        vec!["claude", "mcp", "add", "--scope", "user", NAME, "--"]
    } else {
        vec!["codex", "mcp", "add", NAME, "--"]
    }
    .into_iter()
    .map(String::from)
    .collect();
    cmd.extend(launch);
    if dry_run {
        return (Outcome::Registered, cmd);
    }
    let mut reg = crate::childenv::command(&cmd[0]);
    reg.args(&cmd[1..]);
    match crate::childenv::run_output(reg, crate::childenv::LOCAL_TIMEOUT, 1 << 20) {
        Ok(o) if o.timed_out => (
            Outcome::Failed(format!(
                "{} did not finish within {} s",
                cmd[0],
                crate::childenv::LOCAL_TIMEOUT.as_secs()
            )),
            cmd,
        ),
        Ok(o) if !o.complete && o.code == Some(0) => (
            Outcome::Failed(format!(
                "{} may have registered Seyal but its output was incomplete; check the agent's MCP list before retrying",
                cmd[0]
            )),
            cmd,
        ),
        Ok(o) if o.success() && o.complete => (Outcome::Registered, cmd),
        Ok(o) => (
            Outcome::Failed(String::from_utf8_lossy(&o.stderr).trim().to_string()),
            cmd,
        ),
        Err(e) => (Outcome::Failed(e.to_string()), cmd),
    }
}

/// Registers with every installed agent CLI. Safe to call at every app start.
pub fn ensure_registered(
    dry_run: bool,
    launch: Option<Vec<String>>,
) -> Vec<(&'static str, Outcome)> {
    ["claude", "codex"]
        .into_iter()
        .map(|a| (a, register(a, dry_run, launch.clone()).0))
        .collect()
}

/// Starts Seyal when nothing is listening: the app (so the user sees the pane) when it is
/// installed next to this program, else the headless daemon. Waits for the socket.
/// Returns what was started, or None if something was already listening.
pub fn ensure_running(
    timeout: Duration,
    app: Option<PathBuf>,
) -> Result<Option<&'static str>, String> {
    if server::discover().live {
        return Ok(None);
    }
    let dir = std::fs::canonicalize(std::env::current_exe().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let dir = dir.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let app = app
        .or_else(|| std::env::var_os("SEYAL_APP").map(PathBuf::from))
        .or_else(|| Some(dir.join("seyal-term")).filter(|p| p.exists()));
    let mut started = None;
    if let Some(app) = app
        && crate::childenv::command(&app)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    {
        started = Some("seyal-term");
    }
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if server::discover().live {
            return Ok(started);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // The window did not serve the socket in time: fall back to the headless daemon.
    let daemon = dir.join("seyald");
    if daemon.exists()
        && crate::childenv::command(&daemon)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if server::discover().live {
                return Ok(Some("seyald"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Err("could not start Seyal (is seyal-term or seyald installed next to seyal-mcp?)".into())
}

/// Runs the MCP server on stdio until stdin closes. `app` is what to start when no Seyal is
/// listening (the terminal app, normally); None means look next to this program.
pub fn mcp_stdio(app: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    use crate::{client::Client, mcp, server};
    use serde_json::Value;
    let socket = std::env::var_os("SEYAL_SOCKET")
        .map(Into::into)
        .unwrap_or_else(|| server::discover().socket);
    let mut client: Option<Client> = None;
    let mut restricted = false;
    let mut call = |action: &str, params: Value| -> Result<Value, String> {
        if client.is_none() {
            // Nothing listening: start Seyal (the app if installed) so "open a pane" just works.
            if std::env::var_os("SEYAL_SOCKET").is_none()
                && let Err(e) = ensure_running(std::time::Duration::from_secs(15), app.clone())
            {
                return Err(e);
            }
            client = Some(
                Client::connect(&socket)
                    .map_err(|e| format!("cannot reach seyald at {}: {e}", socket.display()))?,
            );
        }
        // An agent adapter is not a person: by default it holds read, input, task and control, never
        // admin or approve (it cannot approve its own requests, change roots, issue tokens).
        // SEYAL_SCOPES can only narrow that; SEYAL_TOKEN presents a scoped token
        // whose scopes and targets (sessions, panes, hosts) then bind this adapter too.
        if let Some(c) = client.as_mut()
            && !restricted
        {
            // Inside a pane, its own token (the one the CLI uses) binds this adapter too.
            let mut authenticated = None;
            if let Some(t) = std::env::var("SEYAL_TOKEN")
                .ok()
                .or_else(|| std::env::var("SEYAL_PANE_TOKEN").ok())
            {
                authenticated = Some(
                    c.call("core.auth", serde_json::json!({"token": t}))
                        .map_err(|e| e.to_string())?,
                );
            }
            // By default the adapter holds the `mcp` profile (profiles.rs). One explicitly
            // issued, single-action saved-host grant keeps only that action and its own targets.
            // Without a token the daemon grants the shared profile only while `mcp.grant` is on.
            // SEYAL_SCOPES can only narrow either grant, never widen it.
            let saved_host_grant = authenticated.as_ref().is_some_and(|grant| {
                grant["profile"].is_null()
                    && grant["actions"].as_array().is_some_and(|actions| {
                        actions.len() == 1 && actions[0] == "remote.open_session"
                    })
                    && grant["scopes"].as_array().is_some_and(|scopes| {
                        scopes.iter().any(|scope| scope == "read")
                            && scopes.iter().any(|scope| scope == "control")
                    })
                    && grant["panes"]
                        .as_array()
                        .is_some_and(|panes| !panes.is_empty())
                    && grant["hosts"]
                        .as_array()
                        .is_some_and(|hosts| !hosts.is_empty())
            });
            let mut restrict = if saved_host_grant {
                serde_json::json!({"scopes": ["read", "control"], "actions": ["remote.open_session"]})
            } else {
                serde_json::json!({"profile": "mcp"})
            };
            if let Ok(sc) = std::env::var("SEYAL_SCOPES") {
                let list: Vec<&str> = sc.split(',').map(str::trim).collect();
                restrict["scopes"] = serde_json::json!(list);
            }
            if let Err(e) = c.call("core.restrict", restrict) {
                // Refused (not opted in): this connection now holds nothing. Drop it so the next
                // call reconnects and asks again; turning the opt-in on then just works.
                client = None;
                return Err(e.to_string());
            }
            restricted = true;
        }
        let r = match client.as_mut() {
            Some(c) => c.call(action, params).map_err(|e| e.to_string()),
            None => Err("not connected to seyald".to_string()),
        };
        // Either way the next call connects and asks for the profile again.
        if r.as_ref()
            .is_err_and(|e| e.contains("daemon closed") || server::opt_in_ended(e))
        {
            client = None;
            restricted = false;
        }
        r
    };
    // Bounded lines: nothing past `mcp::MAX_LINE_BYTES` is buffered, however the peer behaves.
    Ok(mcp::serve_lines(
        &mut std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
        &mut call,
    )?)
}
