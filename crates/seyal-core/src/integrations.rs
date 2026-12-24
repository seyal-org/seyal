//! Making Seyal the thing agents reach for, by default: register the MCP server with the agent
//! CLIs that are installed, and start the app when a tool call arrives while it is not running.

use std::{
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

use crate::{agents::manifest::Manifest, server};

const NAME: &str = "seyal";

/// Instructions a client adds to the agent's context when it connects (MCP `instructions`), so
/// "open a seyal pane" means these tools, not another multiplexer the agent happens to run in.
pub const INSTRUCTIONS: &str = "Seyal is the user's terminal workspace. When the user says seyal \
(a seyal pane, tab, terminal, window or session), use these seyal_* tools; do not use any other terminal \
multiplexer or pane tool you may be running inside for that request. Open a pane or tab: seyal_pane_new \
(can run a program, or type a command with text + submit=true, never put \\n in text). Run a command and get its output and exit code: seyal_run_command. \
Look at a pane: seyal_session_read; wait for text or exit: seyal_session_wait. Agents: seyal_agent_start, \
seyal_agent_prompt, seyal_agent_wait, seyal_agent_task (then seyal_agent_await), seyal_agent_handover. Anything else: find it with \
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

fn mcp_binary() -> Option<PathBuf> {
    let p = std::fs::canonicalize(std::env::current_exe().ok()?)
        .ok()?
        .with_file_name("seyal-mcp");
    p.exists().then_some(p)
}

/// The tool server program next to this one, if there is one.
pub(crate) fn mcp_program() -> Option<PathBuf> {
    mcp_binary()
}

/// Whether a listing line is the entry named exactly [`NAME`]: the name, then `:` or a space or
/// the end. Another server whose name only starts with it (`seyal-other`) is not ours (BIN-04).
fn names_entry(line: &str) -> bool {
    line.trim_start().strip_prefix(NAME).is_some_and(|rest| {
        rest.is_empty() || rest.starts_with(|c: char| c == ':' || c.is_whitespace())
    })
}

/// The program path a registration listing line names when that path no longer exists. A line
/// reads `name: <program and arguments> - <status>`; the program may contain spaces, so the
/// longest prefix of the text that is a path is taken, never a split on whitespace. A line that
/// names `current` (the path this setup would register) is never stale.
fn missing_registered_program(line: &str, current: Option<&str>) -> Option<String> {
    let rest = &line[line.find('/')?..];
    let rest = rest.split(" - ").next().unwrap_or(rest).trim();
    if current.is_some_and(|c| rest.starts_with(c)) {
        return None;
    }
    let words: Vec<&str> = rest.split(' ').collect();
    let exists = (1..=words.len())
        .rev()
        .any(|n| std::path::Path::new(&words[..n].join(" ")).exists());
    (!exists).then(|| words[0].to_string())
}

/// The registration texts (program and arguments, joined by spaces) that start this install's
/// MCP server: the explicit launch, the canonical `seyal-mcp`, and the canonical `seyal-term --mcp`
/// (what the app registers, see [`app_launch`]).
fn current_launch_forms(launch: &[String]) -> Vec<String> {
    let mut forms = vec![launch.join(" ")];
    if let Some(p) = mcp_binary() {
        forms.push(p.to_string_lossy().into_owned());
    }
    if let Ok(exe) = std::env::current_exe()
        && let Ok(real) = std::fs::canonicalize(exe)
        && let Ok(l) = app_launch(&real.with_file_name("seyal-term"))
    {
        forms.push(l.join(" "));
    }
    forms
}

/// The program a registration listing line names, in full with its arguments, when it still
/// exists but is none of `forms`: an older or other install. Same text rules as
/// [`missing_registered_program`].
fn other_install_program(line: &str, forms: &[String]) -> Option<String> {
    let rest = &line[line.find('/')?..];
    let rest = rest.split(" - ").next().unwrap_or(rest);
    // A listing may align its columns with runs of spaces; compare on single spaces.
    let rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    let rest = rest.as_str();
    let is_form = |f: &String| {
        let f = f.split_whitespace().collect::<Vec<_>>().join(" ");
        rest == f
            || rest
                .strip_prefix(f.as_str())
                .is_some_and(|t| t.starts_with(' '))
    };
    if forms.iter().any(is_form) {
        return None;
    }
    let words: Vec<&str> = rest.split(' ').collect();
    let exists = (1..=words.len())
        .rev()
        .any(|n| std::path::Path::new(&words[..n].join(" ")).exists());
    exists.then(|| rest.to_string())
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

/// The command an agent runs to start the app's MCP server: the absolute, symlink-free path of
/// `exe` plus `--mcp`. `current_exe` can be relative or reach the binary through a worktree
/// (`worktrees/x/../../target/debug/..`); a path stored in an agent's config must not, so it is
/// resolved now and a binary that is gone is reported instead of registered.
pub fn app_launch(exe: &std::path::Path) -> std::io::Result<Vec<String>> {
    let path = std::fs::canonicalize(exe).map_err(|e| {
        std::io::Error::new(
            e.kind(),
            format!("the Seyal binary {} cannot be resolved: {e}", exe.display()),
        )
    })?;
    Ok(vec![path.to_string_lossy().into_owned(), "--mcp".into()])
}

/// What `seyalctl setup` prints after registering: when the adapter holds the shared profile,
/// how to turn it on or off, and what it holds while it is off.
pub const OPT_IN: &str = "seyal-mcp holds the shared mcp profile while `mcp.grant` is on: on by default for a fresh install, while an existing install keeps its earlier choice. Approval-gated actions still ask you. Turn it on or off with Integrate with installed agents in Settings > Agents, or `seyalctl settings.set '{\"key\":\"mcp.grant\",\"value\":true}'` (false turns it off). While the shared mcp profile is off seyal-mcp holds no permissions unless you issue it a token with `token.issue` (profile mcp) and give it as SEYAL_TOKEN; until then every tool call returns 'the mcp profile is off'.";

/// The agent CLI's listing of its MCP servers. Anything but a complete successful run is an
/// outcome, so nothing is added or removed on a partial list.
fn list_registrations(program: &str, args: &[String]) -> Result<String, Outcome> {
    let mut list = crate::childenv::command(program);
    list.args(args);
    match crate::childenv::run_output(list, crate::childenv::LOCAL_TIMEOUT, 1 << 20) {
        Ok(o) if o.success() && o.complete => Ok(String::from_utf8_lossy(&o.stdout).to_string()),
        Ok(o) if o.timed_out => Err(Outcome::Failed(format!(
            "{program} mcp list did not finish within {} s",
            crate::childenv::LOCAL_TIMEOUT.as_secs()
        ))),
        Ok(_) => Err(Outcome::Failed(format!(
            "{program} mcp list did not return a complete result"
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Outcome::NotInstalled),
        Err(e) => Err(Outcome::Failed(e.to_string())),
    }
}

/// What [`unregister_in`] did, or would do.
#[derive(Debug, PartialEq, Eq)]
pub enum Removal {
    /// The command that would run; nothing was run.
    Preview,
    Removed,
    /// There is no `seyal` registration to remove.
    NotRegistered,
    /// The agent CLI is not installed.
    NotInstalled,
    /// The kind declares no remove form.
    NotRemovable,
    /// The registration starts another program that still exists, or one that cannot be told
    /// from the listing; `any_install` removes it anyway.
    OtherInstall,
    Failed(String),
}

impl Removal {
    pub fn name(&self) -> &'static str {
        match self {
            Removal::Preview => "preview",
            Removal::Removed => "removed",
            Removal::NotRegistered => "not_registered",
            Removal::NotInstalled => "not_installed",
            Removal::NotRemovable => "not_removable",
            Removal::OtherInstall => "other_install",
            Removal::Failed(_) => "failed",
        }
    }
}

/// Whether a listing line's program is this install's, or is gone. The program must read as an
/// absolute path; anything else cannot be told apart and is left alone.
fn ours_or_gone(line: &str, forms: &[String]) -> bool {
    let after = line.trim_start().strip_prefix(NAME).unwrap_or_default();
    let after = after.trim_start_matches(|c: char| c == ':' || c.is_whitespace());
    after.starts_with('/')
        && (missing_registered_program(line, None).is_some()
            || other_install_program(line, forms).is_none())
}

/// Unregisters the `seyal` MCP server from the agent kind `agent` with the `mcp_remove` form of its
/// manifest entry. An entry that starts another existing install is kept unless `any_install`.
/// `preview` returns the command and runs nothing. Consent (`mcp.grant`) is the caller's check.
pub fn unregister_in(
    manifest: &Manifest,
    agent: &str,
    any_install: bool,
    preview: bool,
) -> (Removal, Vec<String>) {
    let Some(km) = manifest
        .kinds
        .get(agent)
        .filter(|k| !k.mcp_remove.is_empty() && !k.mcp_list.is_empty() && !k.command.is_empty())
    else {
        return (Removal::NotRemovable, vec![]);
    };
    let program = km.command[0].clone();
    let cmd: Vec<String> = std::iter::once(program.clone())
        .chain(km.mcp_remove.iter().map(|a| a.replace("{name}", NAME)))
        .collect();
    if preview {
        return (Removal::Preview, cmd);
    }
    let entry = || match list_registrations(&program, &km.mcp_list) {
        Ok(listed) => Ok(listed.lines().find(|l| names_entry(l)).map(str::to_string)),
        Err(Outcome::NotInstalled) => Err(Removal::NotInstalled),
        Err(Outcome::Failed(why)) => Err(Removal::Failed(why)),
        Err(other) => Err(Removal::Failed(format!("{other:?}"))),
    };
    let line = match entry() {
        Ok(Some(line)) => line,
        Ok(None) => return (Removal::NotRegistered, vec![]),
        Err(removal) => return (removal, vec![]),
    };
    let launch: Vec<String> = mcp_binary()
        .map(|p| p.to_string_lossy().into_owned())
        .into_iter()
        .collect();
    let mut forms = current_launch_forms(&launch);
    forms.retain(|f| !f.is_empty());
    if !any_install && !ours_or_gone(&line, &forms) {
        return (Removal::OtherInstall, cmd);
    }
    let mut remove = crate::childenv::command(&cmd[0]);
    remove.args(&cmd[1..]);
    let ran = crate::childenv::run_output(remove, crate::childenv::LOCAL_TIMEOUT, 1 << 20);
    let outcome = match ran {
        Ok(o) if o.timed_out => Removal::Failed(format!(
            "{program} did not finish within {} s",
            crate::childenv::LOCAL_TIMEOUT.as_secs()
        )),
        Ok(o) if !o.success() => {
            Removal::Failed(String::from_utf8_lossy(&o.stderr).trim().to_string())
        }
        // The listing, not the exit status, says whether the entry is gone.
        Ok(_) => match entry() {
            Ok(None) => Removal::Removed,
            Ok(Some(_)) => Removal::Failed(format!(
                "{NAME} is still listed by {program}, perhaps registered in another scope"
            )),
            Err(removal) => removal,
        },
        Err(e) => Removal::Failed(e.to_string()),
    };
    (outcome, cmd)
}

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
    register_with(manifest, agent, dry_run, launch, true)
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
    cmd.extend(launch);
    if dry_run {
        return (Outcome::Registered, cmd);
    }
    let listed = match list_registrations(&program, &km.mcp_list) {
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
pub fn ensure_registered(dry_run: bool, launch: Option<Vec<String>>) -> Vec<(String, Outcome)> {
    ensure_registered_in(&Manifest::builtin(), dry_run, launch)
}

/// [`ensure_registered`] against a given manifest. Silent about a registration that names
/// another existing program (see [`register_in`]).
pub fn ensure_registered_in(
    manifest: &Manifest,
    dry_run: bool,
    launch: Option<Vec<String>>,
) -> Vec<(String, Outcome)> {
    registrable(manifest)
        .into_iter()
        .map(|a| {
            let outcome = register_with(manifest, &a, dry_run, launch.clone(), false).0;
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

/// The token this adapter's environment binds it to (inside a pane, the pane's own), if any.
fn env_token() -> Option<String> {
    std::env::var("SEYAL_TOKEN")
        .ok()
        .or_else(|| std::env::var("SEYAL_PANE_TOKEN").ok())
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
    socket: std::path::PathBuf,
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
                if std::env::var_os("SEYAL_SOCKET").is_none()
                    && let Err(e) = ensure_running(std::time::Duration::from_secs(15), app.clone())
                {
                    return Err(e);
                }
                // `core.hello` is the first request on every connection; a service that does not
                // agree is refused with a typed message naming which side to upgrade.
                let conn = crate::client::connect_negotiated(&socket).map_err(|e| {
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
                // Inside a pane, its own token (the one the CLI uses) binds this adapter too.
                let mut authenticated = None;
                if let Some(t) = env_token() {
                    authenticated = Some(
                        c.call("core.auth", serde_json::json!({"token": t}))
                            .map_err(|e| e.to_string())?,
                    );
                } else if let Some(auth) = &in_band {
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
    use crate::{mcp, server};
    let socket: std::path::PathBuf = std::env::var_os("SEYAL_SOCKET")
        .map(Into::into)
        .unwrap_or_else(|| server::discover().socket);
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
