//! Making Seyal the thing agents reach for, by default: register the MCP server with the agent
//! CLIs that are installed, and start the app when a tool call arrives while it is not running.

use std::{
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

use crate::agents::mcp_registration::{
    NAME, current_launch_forms, list_registrations, mcp_binary, missing_registered_program,
    names_entry, other_install_program, ownership::Receipt,
};
pub use crate::agents::mcp_registration::{
    Outcome, Removal, app_launch, manual_removal, unregister_in,
};
use crate::{agent_path, agents::manifest::Manifest, server};

/// Instructions a client adds to the agent's context when it connects (MCP `instructions`), so
/// "open a seyal pane" means these tools, not another multiplexer the agent happens to run in.
pub const INSTRUCTIONS: &str = concat!(
    "Seyal is the user's terminal workspace. Use the Seyal CLI or Seyal MCP tools for its panes, \
    tabs, workspaces and sessions, even when another terminal multiplexer is available.\n\n",
    include_str!("orch_route.md"),
    "\nOn the MCP route, use seyal_agent_start to launch a registered agent with placement=split. \
    Use seyal_pane_new for shells or tabs, and seyal_run_command for a command and its exit code. \
    Do not put a newline in seyal_pane_new text. Use seyal_session_read to inspect a pane and \
    seyal_session_wait to wait for output or exit. Use seyal_agent_prompt, seyal_agent_wait, \
    seyal_agent_task and seyal_agent_await for assignments. For workers, use seyal_agent_guide; \
    use seyal_agent_reply only for an exact task result. Discover other actions through \
    seyal_actions_search and call them with seyal_call. Results distinguish observations from agent claims. \
    If an action explains that the current grant does not allow it, explain that limit to the user; do not try \
    another route or change the grant.",
);

/// The tool server program next to this one, if there is one.
pub(crate) fn mcp_program() -> Option<PathBuf> {
    mcp_binary()
}

/// Why registering `program` would leave a registration that breaks later: it sits in a build
/// output directory or in a linked git worktree, both of which are deleted while the registration
/// stays.
pub(crate) fn fragile_location(program: &std::path::Path) -> Option<&'static str> {
    for dir in program.ancestors().skip(1) {
        if dir.file_name().is_some_and(|n| n == "target") {
            return Some("a build output directory (target/)");
        }
        // A linked worktree has a `.git` file; the main checkout has a `.git` directory.
        if dir.join(".git").is_file() {
            return Some("a linked git worktree");
        }
    }
    None
}

/// What `seyalctl setup` prints after registering: when the adapter holds the shared profile,
/// how to turn it on or off, and what it holds while it is off.
pub const OPT_IN: &str = "seyal-mcp holds the shared mcp profile while `mcp.grant` is on: on by default for a fresh install, while an existing install keeps its earlier choice. Approval-gated actions still ask you. Turn it on or off with Integrate with installed agents in Settings > Agents, or `seyalctl settings.set '{\"key\":\"mcp.grant\",\"value\":true}'` (false turns it off). While the shared mcp profile is off seyal-mcp holds no permissions unless you issue it a token with `token.issue` (profile mcp) and give it as SEYAL_TOKEN; until then every tool call returns 'the mcp profile is off'.";

/// Registers `seyal-mcp` with the agent kind `agent` using the MCP forms its manifest entry
/// declares (`mcp_list`, `mcp_add`), at the scope that form names. Idempotent. The adapter
/// holds the shared profile while `mcp.grant` is on (the default for a fresh install): see
/// [`OPT_IN`]. Kinds come from the built-in manifest.
pub fn register(agent: &str, dry_run: bool, launch: Option<Vec<String>>) -> (Outcome, Vec<String>) {
    register_in(&Manifest::builtin(), agent, dry_run, launch)
}

/// [`register`] against a given manifest.
///
/// An explicit setup also reports a registration that names another program that still exists
/// (an older or other install) and is none of this install's launch forms (BIN-04).
pub fn register_in(
    manifest: &Manifest,
    agent: &str,
    dry_run: bool,
    launch: Option<Vec<String>>,
) -> (Outcome, Vec<String>) {
    register_in_on_path(manifest, agent, dry_run, launch, "")
}

pub(crate) fn register_in_on_path(
    manifest: &Manifest,
    agent: &str,
    dry_run: bool,
    launch: Option<Vec<String>>,
    command_path: &str,
) -> (Outcome, Vec<String>) {
    register_with(manifest, agent, dry_run, launch, true, command_path)
}

/// [`register_in`]; `report_other` says whether a registration naming another existing program is
/// a failure. App start-up passes false: it runs on every start and must not nag people who keep
/// two installs.
fn register_with(
    manifest: &Manifest,
    agent: &str,
    dry_run: bool,
    launch: Option<Vec<String>>,
    report_other: bool,
    command_path: &str,
) -> (Outcome, Vec<String>) {
    let Some(km) = manifest
        .kinds
        .get(agent)
        .filter(|k| !k.mcp_add.is_empty() && !k.mcp_list.is_empty() && !k.command.is_empty())
    else {
        return (
            Outcome::Failed(format!(
                "{agent} declares no MCP registration; add mcp_list and mcp_add to its manifest entry"
            )),
            vec![],
        );
    };
    let program = km.command[0].clone();
    // How the agent starts our MCP server: `seyal-term --mcp` from the app, `seyal-mcp` from the CLI.
    let from_here = launch.is_none();
    let Some(launch) =
        launch.or_else(|| mcp_binary().map(|p| vec![p.to_string_lossy().to_string()]))
    else {
        return (
            Outcome::Failed("seyal-mcp not found next to this program".into()),
            vec![],
        );
    };
    // A program found next to this one that sits in a place that gets deleted is refused, unless
    // SEYAL_MCP_ALLOW_BUILD_PATH is set for a development checkout.
    if from_here
        && std::env::var_os("SEYAL_MCP_ALLOW_BUILD_PATH").is_none()
        && let Some(why) = fragile_location(std::path::Path::new(&launch[0]))
    {
        return (
            Outcome::Failed(format!(
                "{} is in {why}, which is removed later and would leave a registration that never connects. Run setup from the installed app, or set SEYAL_MCP_ALLOW_BUILD_PATH=1 for a development checkout",
                launch[0]
            )),
            vec![],
        );
    }
    let mut cmd: Vec<String> = std::iter::once(program.clone())
        .chain(km.mcp_add.iter().map(|a| a.replace("{name}", NAME)))
        .collect();
    let launched = launch.first().cloned();
    let forms = if report_other {
        current_launch_forms(&launch)
    } else {
        vec![]
    };
    cmd.extend_from_slice(&launch);
    if dry_run {
        return (Outcome::Registered, cmd);
    }
    let Some(executable) = agent_path::find(&program, command_path) else {
        return (Outcome::NotInstalled, vec![]);
    };
    let path = agent_path::child_path(command_path);
    let receipt = match Receipt::open(km, &executable) {
        Ok(receipt) => receipt,
        Err(why) => return (Outcome::Failed(why.to_string()), cmd),
    };
    let listed = match list_registrations(&executable, &km.mcp_list, path.as_deref()) {
        Ok(listed) => listed,
        Err(outcome) => return (outcome, vec![]),
    };
    if let Some(line) = listed.lines().find(|l| names_entry(l)) {
        // A registration that names a program which is gone (a removed checkout) never connects.
        if let Some(gone) = missing_registered_program(line, launched.as_deref()) {
            return (
                Outcome::Failed(format!(
                    "{NAME} is registered with {program}, but its program {gone} no longer exists. Remove the entry (`seyalctl setup {agent} --remove`, or see `{program} mcp --help`) and run setup again from the installed app or a checkout that still exists"
                )),
                vec![],
            );
        }
        if report_other && let Some(other) = other_install_program(line, &forms) {
            return (
                Outcome::Failed(format!(
                    "{NAME} is registered with {program} using {other}, which is not this install's {}. Remove the entry (`seyalctl setup {agent} --remove --any-install`, or see `{program} mcp --help`) and run setup again",
                    forms[0]
                )),
                vec![],
            );
        }
        return (Outcome::AlreadyRegistered, vec![]);
    }
    if let Some(receipt) = &receipt
        && let Err(error) = receipt.clear()
    {
        return (
            Outcome::Failed(format!(
                "could not clear the MCP ownership receipt: {error}"
            )),
            cmd,
        );
    }
    let mut reg = agent_path::command(&executable, path.as_deref());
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
        Ok(o) if o.success() && o.complete => {
            if let Some((receipt, source)) = receipt.as_ref().zip(km.mcp_ownership.as_ref()) {
                let verification = list_registrations(&executable, &km.mcp_list, path.as_deref())
                    .map_err(|outcome| format!("{outcome:?}"))
                    .and_then(|listed| {
                        receipt
                            .record(source, &listed, &launch)
                            .map_err(|e| e.to_string())
                    });
                if let Err(why) = verification {
                    return (
                        Outcome::Failed(format!(
                            "{program} may have registered {NAME}; could not save its ownership receipt: {why}"
                        )),
                        cmd,
                    );
                }
            }
            (Outcome::Registered, cmd)
        }
        Ok(o) => (
            Outcome::Failed(String::from_utf8_lossy(&o.stderr).trim().to_string()),
            cmd,
        ),
        Err(e) => (Outcome::Failed(e.to_string()), cmd),
    }
}

/// Registers with every installed agent CLI. Safe to call at every app start.
pub fn ensure_registered(dry_run: bool, launch: Option<Vec<String>>) -> Vec<(String, Outcome)> {
    ensure_registered_in(&Manifest::builtin(), dry_run, launch)
}

/// Decode the registration recipes returned by the active runtime.
pub(crate) fn registration_manifest(mut reply: serde_json::Value) -> anyhow::Result<Manifest> {
    let projection = reply
        .get_mut("registration")
        .map_or(serde_json::Value::Null, serde_json::Value::take);
    checked_registration_manifest(&projection)
}

fn checked_registration_manifest(projection: &serde_json::Value) -> anyhow::Result<Manifest> {
    if !projection
        .get("version")
        .is_some_and(serde_json::Value::is_number)
        || !projection
            .get("kinds")
            .is_some_and(serde_json::Value::is_object)
    {
        anyhow::bail!("active agent registration manifest is unavailable or invalid");
    }
    let manifest: Manifest = serde_json::from_value(projection.clone()).map_err(|error| {
        anyhow::anyhow!("active agent registration manifest is invalid: {error}")
    })?;
    manifest.validate().map_err(|error| {
        anyhow::anyhow!("active agent registration manifest is invalid: {error}")
    })?;
    Ok(manifest)
}

/// Automatic desktop registration reads its gate, recipes and path through the window's client.
/// A disabled or unreadable gate skips registration. A runtime that cannot return the recipes
/// never falls back to the bundled manifest.
pub fn auto_register(
    launch: Vec<String>,
    call: impl Fn(&str, serde_json::Value) -> crate::runtime::CallResult,
) -> Result<Option<Vec<(String, Outcome)>>, crate::proto::ErrorBody> {
    use serde_json::json;

    for key in ["integrations.auto_register", "mcp.grant"] {
        if !call("settings.get", json!({"key": key})).is_ok_and(|reply| reply["value"] == true) {
            return Ok(None);
        }
    }
    let manifest = registration_manifest(call("agent.manifest", json!({"registration": true}))?)
        .map_err(|error| crate::runtime::err("invalid_reply", error.to_string()))?;
    let path = call("settings.get", json!({"key": "agents.command_path"}))?;
    let command_path = path["value"].as_str().ok_or_else(|| {
        crate::runtime::err("invalid_reply", "agents.command_path is not a string")
    })?;
    Ok(Some(ensure_registered_with(
        &manifest,
        false,
        Some(launch),
        command_path,
    )))
}

/// Registers the kinds from the `agent.manifest {registration:true}` projection returned by the
/// active runtime. Desktop clients use this instead of consulting their bundled manifest, so a
/// custom kind or approved override follows the same registry as `seyalctl setup`.
pub fn ensure_registered_from_projection(
    projection: &serde_json::Value,
    launch: Vec<String>,
    command_path: &str,
) -> anyhow::Result<Vec<(String, Outcome)>> {
    if !projection
        .get("version")
        .is_some_and(serde_json::Value::is_number)
        || !projection
            .get("kinds")
            .is_some_and(serde_json::Value::is_object)
    {
        anyhow::bail!("active agent registration manifest is unavailable or invalid");
    }
    let manifest = checked_registration_manifest(projection)?;
    Ok(ensure_registered_with(
        &manifest,
        false,
        Some(launch),
        command_path,
    ))
}

/// [`ensure_registered`] against a given manifest. Silent about a registration that names
/// another existing program (see [`register_in`]).
pub fn ensure_registered_in(
    manifest: &Manifest,
    dry_run: bool,
    launch: Option<Vec<String>>,
) -> Vec<(String, Outcome)> {
    ensure_registered_with(manifest, dry_run, launch, "")
}

fn ensure_registered_with(
    manifest: &Manifest,
    dry_run: bool,
    launch: Option<Vec<String>>,
    command_path: &str,
) -> Vec<(String, Outcome)> {
    registrable(manifest)
        .into_iter()
        .map(|a| {
            let outcome =
                register_with(manifest, &a, dry_run, launch.clone(), false, command_path).0;
            (a, outcome)
        })
        .collect()
}

/// The kinds of `manifest` that declare an MCP registration, in listing order.
pub fn registrable(manifest: &Manifest) -> Vec<String> {
    let mut kinds: Vec<(&String, &crate::agents::manifest::KindManifest)> = manifest
        .kinds
        .iter()
        .filter(|(_, k)| !k.mcp_add.is_empty())
        .collect();
    kinds.sort_by_key(|(n, k)| (if k.order == 0 { u32::MAX } else { k.order }, (*n).clone()));
    kinds.into_iter().map(|(n, _)| n.clone()).collect()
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
        .or_else(|| Some(dir.join("seyal-term")).filter(|p| p.is_file()))
        .or_else(|| {
            // An inherited app override may name a different install. Preview tools
            // autostart only the app bundled with them or their build's sibling binary.
            seyal_client::channel::RELEASE
                .then(|| std::env::var_os("SEYAL_APP").map(PathBuf::from))
                .flatten()
        });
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

/// The token this adapter's environment binds it to (inside a pane, the pane's own), if any.
fn env_token() -> Option<String> {
    std::env::var("SEYAL_TOKEN")
        .ok()
        .or_else(crate::client::pane_token)
}

/// What the MCP client narrowed itself to with `core.restrict`, and the token it bound itself to
/// with `core.auth`, so the connections that carry its waits (and any reconnection) hold no more
/// than the routine one. Bounded: repeats are not stored, the number of distinct restrictions is
/// capped, and at most one token is kept. A restriction or token that was refused, or sent with no
/// trustworthy reply, may have left the routine connection holding something later connections
/// cannot reproduce, so later connections stay closed rather than hold more. Only a request that
/// was provably never run leaves the record as it was.
#[derive(Default)]
struct Narrowing {
    applied: Vec<serde_json::Value>,
    /// The parameters of the MCP client's own accepted `core.auth`: every later connection
    /// presents them before anything else, as the routine connection holds that grant.
    auth: Option<serde_json::Value>,
    failed: bool,
}

impl Narrowing {
    const MAX: usize = 32;
    const CLOSED: &str = "a restriction or token was refused or may not have applied earlier in this session; restart the adapter";

    const FULL: &str = "too many distinct restrictions in one session";

    const BOUND: &str =
        "denied: this adapter is already bound to a token; restart the adapter to present another";

    /// Largest `core.auth` parameters kept (a token secret and an optional subject).
    const MAX_AUTH_BYTES: usize = 4096;

    /// Whether this restriction may be sent: a repeat always may, a new one while there is room.
    fn admits(&self, params: &serde_json::Value) -> bool {
        self.applied.contains(params) || self.applied.len() < Self::MAX
    }

    fn record(
        &mut self,
        params: serde_json::Value,
        result: &Result<serde_json::Value, crate::client::ClientError>,
    ) {
        use crate::client::ClientError;
        match result {
            Ok(_) if !self.applied.contains(&params) => self.applied.push(params),
            Ok(_) => {}
            // Never run: no connection, or the frame was not written whole (a service never runs
            // an incomplete frame). The grant is as it was; the caller was told it failed.
            Err(ClientError::Connect(_) | ClientError::Link(_)) => {}
            // Refused (the daemon then clears the connection's grant), or sent whole with no
            // trustworthy reply: the daemon may hold less than this record says.
            Err(_) => self.failed = true,
        }
    }

    /// Why the MCP client's `core.auth` is not sent, if it is not: the adapter is closed, or it
    /// already holds a token (from its environment or an earlier `core.auth`; a connection takes
    /// one), or the parameters are not a token presentation it can keep and present again.
    fn refuses_auth(&self, env_bound: bool, params: &serde_json::Value) -> Option<&'static str> {
        if self.failed {
            return Some(Self::CLOSED);
        }
        if env_bound || self.auth.is_some() {
            return Some(Self::BOUND);
        }
        let shaped = params.as_object().is_some_and(|o| {
            o.get("token").is_some_and(serde_json::Value::is_string)
                && o.iter()
                    .all(|(k, v)| k == "token" || (k == "subject" && v.is_string()))
        });
        if !shaped || params.to_string().len() > Self::MAX_AUTH_BYTES {
            return Some(
                "invalid_params: core.auth through the adapter takes {token, subject?} of at most 4096 bytes",
            );
        }
        None
    }

    /// Records the outcome of the MCP client's own `core.auth`. True when the adapter is now
    /// closed: a refusal or an answer that cannot be trusted leaves the routine connection bound
    /// to something no later connection could present.
    fn record_auth(
        &mut self,
        params: serde_json::Value,
        result: &Result<serde_json::Value, crate::client::ClientError>,
    ) -> bool {
        use crate::client::ClientError;
        match result {
            Ok(_) => {
                self.auth = Some(params);
                false
            }
            Err(ClientError::Connect(_) | ClientError::Link(_)) => false,
            Err(_) => {
                self.failed = true;
                true
            }
        }
    }
}

/// One connection's worth of adapter state: the daemon client and whether it has been restricted.
/// Connecting is serialized across connections, so two requests arriving together while nothing
/// is listening start Seyal once.
fn adapter_call(
    socket: crate::client::ToolEndpoint,
    app: Option<std::path::PathBuf>,
    cancellation: Option<std::sync::Arc<crate::mcp::WaitCancellation>>,
    narrowed: std::sync::Arc<std::sync::Mutex<Narrowing>>,
) -> crate::mcp::CallFn {
    use crate::client::Client;
    use serde_json::Value;
    static CONNECT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let mut client: Option<Client> = None;
    let mut restricted = false;
    Box::new(
        move |action: &str, params: Value| -> Result<Value, String> {
            if cancellation.as_ref().is_some_and(|c| c.is_cancelled()) {
                return Err("wait cancelled".into());
            }
            if narrowed.lock().unwrap_or_else(|e| e.into_inner()).failed {
                client = None;
                restricted = false;
                return Err(Narrowing::CLOSED.into());
            }
            if client.is_none() {
                let _one_at_a_time = CONNECT.lock().unwrap_or_else(|e| e.into_inner());
                // Nothing listening: start Seyal (the app if installed) so "open a pane" just works.
                if socket.can_start_default()
                    && let Err(e) = ensure_running(std::time::Duration::from_secs(15), app.clone())
                {
                    return Err(e);
                }
                // `core.hello` is the first request on every connection; a service that does not
                // agree is refused with a typed message naming which side to upgrade.
                let conn = socket.connect_negotiated().map_err(|e| {
                    crate::client::incompatible_message("seyal-mcp", &e).unwrap_or_else(|| {
                        format!("cannot reach seyald at {}: {e}", socket.display())
                    })
                })?;
                if let Some(cancellation) = &cancellation {
                    cancellation
                        .attach(conn.cancellation_socket().map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?;
                }
                client = Some(conn);
            }
            // An agent adapter is not a person: by default it holds read, input, task and control, never
            // admin or approve (it cannot approve its own requests, change roots, issue tokens).
            // SEYAL_SCOPES can only narrow that; SEYAL_TOKEN presents a scoped token
            // whose scopes and targets (sessions, panes, hosts) then bind this adapter too.
            if let Some(c) = client.as_mut()
                && !restricted
            {
                // What the MCP client did in-band binds this connection too; a refused or
                // ambiguous step earlier in the session closes every new connection.
                let (earlier, in_band) = {
                    let n = narrowed.lock().unwrap_or_else(|e| e.into_inner());
                    if n.failed {
                        client = None;
                        return Err(Narrowing::CLOSED.into());
                    }
                    (n.applied.clone(), n.auth.clone())
                };
                // A handshake can stop a mutation before it reaches the service. Tell the
                // service which action needs attention, while keeping inventory and reads quiet.
                let notice_for = crate::access_notice::actionable(action).then_some(action);
                // Inside a pane, its own token (the one the CLI uses) binds this adapter too.
                let mut authenticated = None;
                let mut token = env_token();
                if let Some(t) = &token {
                    match c.call("core.auth", serde_json::json!({"token": t})) {
                        Ok(granted) => authenticated = Some(granted),
                        Err(e) if seyal_client::channel::refused_elsewhere(t, &e) => token = None,
                        Err(e) => return Err(e.to_string()),
                    }
                }
                if token.is_none()
                    && let Some(auth) = &in_band
                {
                    // The token the MCP client presented in-band, first, as the routine connection
                    // holds it: nothing on this connection runs on the wider shared grant.
                    if let Err(e) = c.call("core.auth", auth.clone()) {
                        client = None;
                        return Err(e.to_string());
                    }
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
                if let Some(action) = notice_for {
                    restrict["notice_for"] = serde_json::json!(action);
                }
                if in_band.is_some() {
                    // The original profile was restricted before a token named any hosts. Keep
                    // that action ceiling when presenting the token first on a fresh socket.
                    restrict["actions"] = serde_json::json!(
                        crate::profiles::find("mcp")
                            .map(|p| p.actions())
                            .unwrap_or_default()
                    );
                }
                if let Ok(sc) = std::env::var("SEYAL_SCOPES") {
                    let list: Vec<_> = sc
                        .split(',')
                        .map(str::trim)
                        .filter(|scope| in_band.is_none() || *scope != crate::access::SPAWN_SCOPE)
                        .collect();
                    restrict["scopes"] = serde_json::json!(list);
                } else if in_band.is_some() {
                    // A token presented first could add spawn. The routine connection was
                    // already restricted when it accepted the token.
                    restrict["scopes"] = serde_json::json!(
                        crate::profiles::find("mcp")
                            .map(|p| p.scopes)
                            .unwrap_or_default()
                    );
                }
                if let Err(e) = c.call("core.restrict", restrict) {
                    // Refused (not opted in): this connection now holds nothing. Drop it so the next
                    // call reconnects and asks again; turning the opt-in on then just works.
                    client = None;
                    return Err(e.to_string());
                }
                restricted = true;
                // What the MCP client already narrowed itself to binds this connection too: a
                // wait must not see more than the routine calls beside it.
                for restrict in earlier {
                    if let Err(e) = c.call("core.restrict", restrict) {
                        client = None;
                        restricted = false;
                        return Err(e.to_string());
                    }
                }
            }
            if action == "core.restrict"
                && !narrowed
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .admits(&params)
            {
                return Err(Narrowing::FULL.into());
            }
            if action == "core.auth"
                && let Some(refusal) = narrowed
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .refuses_auth(env_token().is_some(), &params)
            {
                return Err(refusal.into());
            }
            let Some(c) = client.as_mut() else {
                return Err("not connected to seyald".to_string());
            };
            // Typed until the decision: a refusal, a lost reply and an unsent request differ.
            let r = c.call(action, params.clone());
            // The opt-in this connection held has ended, so nothing was run and this connection
            // stays refused. The next call connects and asks for the profile again.
            let ended = matches!(&r, Err(crate::client::ClientError::Service(e)) if crate::server::opt_in_ended(e));
            match action {
                _ if ended => {}
                "core.restrict" => narrowed
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .record(params, &r),
                "core.auth" => {
                    let closed = narrowed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .record_auth(params, &r);
                    if closed {
                        // The routine connection goes too, so every later call meets the latch.
                        client = None;
                        restricted = false;
                    }
                }
                _ => {}
            }
            if ended || r.as_ref().is_err_and(crate::client::ClientError::is_link) {
                client = None;
                restricted = false;
            }
            r.map_err(|e| e.to_string())
        },
    )
}

/// Runs the MCP server on stdio until stdin closes. `app` is what to start when no Seyal is
/// listening (the terminal app, normally); None means look next to this program.
///
/// Requests run concurrently, each on its own daemon connection (see
/// [`mcp::serve_concurrent`]), so one long wait does not delay the calls behind it.
pub fn mcp_stdio(app: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    use crate::{client::ToolEndpoint, mcp};
    let socket = ToolEndpoint::discover();
    let narrowed = std::sync::Arc::new(std::sync::Mutex::new(Narrowing::default()));
    // Bounded lines: nothing past `mcp::MAX_LINE_BYTES` is buffered, however the peer behaves.
    Ok(mcp::serve_concurrent(
        &mut std::io::stdin().lock(),
        std::io::stdout(),
        mcp::MAX_IN_FLIGHT,
        |cancellation| adapter_call(socket.clone(), app.clone(), cancellation, narrowed.clone()),
    )?)
}

#[cfg(test)]
mod narrowing_tests {
    #[test]
    fn an_in_band_token_is_kept_once_and_a_refused_or_lost_one_closes_the_adapter() {
        use crate::{client::ClientError, proto::ErrorBody};
        let t = json!({"token": "s3cr3t"});
        let mut n = Narrowing::default();
        assert_eq!(n.refuses_auth(false, &t), None);
        assert!(!n.record_auth(t.clone(), &Ok(json!({}))));
        assert_eq!(n.auth, Some(t.clone()));
        // One token per adapter, and none on top of the environment's.
        assert_eq!(n.refuses_auth(false, &t), Some(Narrowing::BOUND));
        assert_eq!(
            Narrowing::default().refuses_auth(true, &t),
            Some(Narrowing::BOUND)
        );
        // Only a token presentation that can be presented again is kept.
        for bad in [
            json!({}),
            json!({"token": 1}),
            json!({"token": "t", "x": 1}),
            json!({"token": "t", "subject": 5}),
            json!({"token": "x".repeat(5000)}),
        ] {
            assert!(
                Narrowing::default().refuses_auth(false, &bad).is_some(),
                "{bad}"
            );
        }
        // Never sent: nothing changes.
        for e in [
            ClientError::Link("broken pipe".into()),
            ClientError::Connect(std::io::Error::other("refused")),
        ] {
            let mut n = Narrowing::default();
            assert!(!n.record_auth(t.clone(), &Err(e)));
            assert!(!n.failed && n.auth.is_none());
        }
        // Refused, or no trustworthy reply: closed.
        for e in [
            ClientError::Service(ErrorBody::new("auth_failed", "unknown token")),
            ClientError::OutcomeUnknown("lost".into()),
        ] {
            let mut n = Narrowing::default();
            assert!(n.record_auth(t.clone(), &Err(e)));
            assert!(n.failed && n.auth.is_none());
            assert_eq!(n.refuses_auth(false, &t), Some(Narrowing::CLOSED));
        }
    }

    use super::Narrowing;
    use serde_json::json;

    #[test]
    fn repeats_are_stored_once_and_new_ones_stop_at_the_cap() {
        let mut n = Narrowing::default();
        for _ in 0..1000 {
            assert!(n.admits(&json!({"scopes": ["read"]})));
            n.record(json!({"scopes": ["read"]}), &Ok(json!({})));
        }
        assert_eq!(n.applied.len(), 1);
        for i in 1..Narrowing::MAX {
            n.record(json!({"scopes": [format!("s{i}")]}), &Ok(json!({})));
        }
        assert_eq!(n.applied.len(), Narrowing::MAX);
        assert!(!n.admits(&json!({"scopes": ["new"]})));
        assert!(n.admits(&json!({"scopes": ["read"]})));
    }

    #[test]
    fn only_a_restriction_never_sent_leaves_later_connections_open() {
        use crate::{client::ClientError, proto::ErrorBody, proto::FrameError};
        let unsent = [
            ClientError::Link("broken pipe".into()),
            ClientError::Connect(std::io::Error::other("connection refused")),
        ];
        for e in unsent {
            let mut n = Narrowing::default();
            n.record(json!({"scopes": ["read"]}), &Err(e));
            assert!(!n.failed);
            assert!(n.applied.is_empty());
        }
        // A refusal whose text reads like a lost daemon, a reply lost after sending, and a broken
        // reply stream all close later connections.
        let closing = [
            ClientError::Service(ErrorBody::new(
                "invalid_params",
                "no profile daemon closed the connection",
            )),
            ClientError::OutcomeUnknown("daemon closed the connection before replying".into()),
            ClientError::Frame(FrameError::Truncated),
        ];
        for e in closing {
            let label = e.to_string();
            let mut n = Narrowing::default();
            n.record(json!({"profile": "daemon closed"}), &Err(e));
            assert!(n.failed, "{label}");
            assert!(n.applied.is_empty(), "{label}");
        }
    }
}

#[cfg(test)]
mod registered_program_tests {
    use super::{fragile_location, missing_registered_program};

    #[test]
    fn a_registration_naming_a_removed_program_is_found() {
        let line = "seyal: /nonexistent-dir-for-seyal/worktrees/x/../../target/debug/seyal-mcp - ! Failed to connect";
        assert!(
            missing_registered_program(line, None)
                .unwrap()
                .contains("nonexistent-dir-for-seyal")
        );
        assert_eq!(
            missing_registered_program("seyal: /bin/sh - ok", None),
            None
        );
        assert_eq!(
            missing_registered_program("seyal: seyal-mcp - ok", None),
            None
        );
        // A path with a space that exists is not reported; the one this setup registers never is.
        let dir = std::env::temp_dir().join(format!("seyal mcp {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let prog = dir.join("seyal-mcp");
        std::fs::write(&prog, "").unwrap();
        let spaced = format!("seyal: {} - ok", prog.display());
        assert_eq!(missing_registered_program(&spaced, None), None);
        assert_eq!(
            missing_registered_program("seyal: /gone/seyal-mcp - x", Some("/gone/seyal-mcp")),
            None
        );
        crate::test_support::remove_own(&dir).unwrap();
        assert!(fragile_location(std::path::Path::new("/a/target/debug/seyal-mcp")).is_some());
        assert!(fragile_location(std::path::Path::new("/usr/local/bin/seyal-mcp")).is_none());
    }
}

#[cfg(test)]
mod app_launch_tests {
    use super::app_launch;

    #[test]
    fn launch_path_is_absolute_without_dot_dot_and_missing_binary_is_an_error() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("seyal-app-launch-{}", std::process::id()));
        let bin = root.join("target/debug");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(root.join("worktrees/w")).unwrap();
        std::fs::write(bin.join("seyal-term"), b"").unwrap();
        let via_worktree = root.join("worktrees/w/../../target/debug/seyal-term");
        let launch = app_launch(&via_worktree).unwrap();
        assert_eq!(launch[0], bin.join("seyal-term").to_string_lossy());
        assert_eq!(launch[1], "--mcp");
        let err = app_launch(&root.join("worktrees/gone/../../target/debug/none")).unwrap_err();
        assert!(err.to_string().contains("cannot be resolved"), "{err}");
    }
}
