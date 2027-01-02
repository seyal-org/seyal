//! The service role of this binary (`seyal-term --service`) and how windows find or start it.
//!
//! One service per session name serves a per-user socket, supervises the shells and raises
//! notifications; a window is a client of it. Socket names carry the service protocol version
//! from version 2 on (`core.sock`, then `core-v2.sock`), so an old service keeps its shells
//! while a new window talks to a new service; `--stop-all` ends every service in the current channel.

use std::path::{Path, PathBuf};
#[cfg(feature = "embedded")]
use std::{
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_client::ClientError;
use seyal_client::{Client, socket};
#[cfg(feature = "embedded")]
use seyal_core::runtime::{ActionSpec, Runtime};
#[cfg(feature = "embedded")]
use seyal_protocol::ErrorBody;

#[cfg(feature = "embedded")]
use super::{diagnostics, notify, windows};

/// The alert client ID for this window's process, also used by its detach reporter.
pub(crate) fn alert_focus_client() -> String {
    format!("term-{}", std::process::id())
}

pub(crate) const ALERT_CLAIM_ACTION: &str = "window.alerts";

/// Urgent in-app notifications have a desktop fallback on macOS when no window is attached.
pub(crate) fn has_notification_fallback(alert: &serde_json::Value) -> bool {
    cfg!(target_os = "macos")
        && alert["channel"] == "in_app"
        && matches!(alert["kind"].as_str(), Some("request" | "failed"))
}

#[cfg(all(target_os = "macos", feature = "embedded"))]
const BUNDLED_SERVICE: &str = "Helpers/SeyalService.app/Contents/MacOS/seyal-term-service";

#[cfg(feature = "embedded")]
fn current_role_exe() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    // macOS can report the CLI symlink through which the bundle executable was invoked.
    #[cfg(target_os = "macos")]
    let exe = exe.canonicalize()?;
    Ok(exe)
}

/// Launch Services must see different bundle identities for the window and service. Keep the
/// executable unchanged for unbundled builds and when already running in the helper.
#[cfg(feature = "embedded")]
fn service_executable(exe: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(contents) = exe.parent().and_then(Path::parent)
        && exe.ends_with("Contents/MacOS/seyal-term")
        && contents
            .parent()
            .is_some_and(|bundle| bundle.extension().is_some_and(|ext| ext == "app"))
    {
        return contents.join(BUNDLED_SERVICE);
    }
    exe.to_path_buf()
}

/// A direct invocation of the bundled CLI keeps its PID and exit status across delegation.
/// In particular, a live handoff predecessor owns and monitors this process.
#[cfg(all(target_os = "macos", feature = "embedded"))]
pub(crate) fn dispatch_bundle_role(args: &[String]) -> Result<(), ServiceError> {
    let exe = current_role_exe().map_err(|error| ServiceError(error.to_string()))?;
    let runs_service = matches!(
        args.first().map(String::as_str),
        Some("--service" | "--adopt")
    );
    if runs_service {
        let helper = service_executable(&exe);
        if helper != exe {
            use std::os::unix::process::CommandExt;
            let error = Command::new(&helper)
                .args(std::env::args_os().skip(1))
                .exec();
            return Err(format!("could not start {}: {error}", helper.display()).into());
        }
    } else if exe.ends_with(BUNDLED_SERVICE) {
        // The helper app's other job: notifications. `--notify` takes what the service handed
        // over; a bare start is macOS opening it for a click on one of its notices.
        match args.first().map(String::as_str) {
            None => crate::app::notify::run_helper(None, true),
            Some("--notify") => crate::app::notify::run_helper(notify_dir(), false),
            Some(_) => {}
        }
        return Err("the bundled service helper requires --service or --adopt".into());
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct ServiceError(String);

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ServiceError {}

impl From<&'static str> for ServiceError {
    fn from(message: &'static str) -> Self {
        Self(message.into())
    }
}

impl From<String> for ServiceError {
    fn from(message: String) -> Self {
        Self(message)
    }
}

/// Bumped when a window and a service of different builds can no longer talk (screen sync, the
/// window actions). Version 1 keeps the plain socket name so `seyalctl` finds it unchanged.
pub(crate) const SERVICE_PROTOCOL: u32 = 1;

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// `<dir>/<stem>[-v<N>][-<name>].sock` beside the per-user default socket.
pub(crate) fn socket_for(name: Option<&str>, protocol: u32) -> PathBuf {
    let base = socket::default_socket();
    let stem = base
        .file_stem()
        .map_or_else(|| "core".to_owned(), |s| s.to_string_lossy().into_owned());
    let mut file = stem;
    if protocol > 1 {
        file.push_str(&format!("-v{protocol}"));
    }
    if let Some(name) = name {
        file.push_str(&format!("-{name}"));
    }
    base.with_file_name(format!("{file}.sock"))
}

#[cfg(feature = "embedded")]
fn state_file_for(name: Option<&str>) -> PathBuf {
    let default = Runtime::default_state_path();
    match name {
        None => default,
        Some(name) => {
            let dir = default
                .parent()
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
                .join("sessions")
                .join(name);
            dir.join("terminal-runtime.json")
        }
    }
}

#[cfg(feature = "embedded")]
fn log_file_for(name: Option<&str>) -> PathBuf {
    let dir = Runtime::default_state_path()
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    dir.join(format!(
        "service{}.log",
        name.map_or(String::new(), |n| format!("-{n}"))
    ))
}

#[cfg(feature = "embedded")]
pub(crate) fn quit_all_action(rt: &Arc<Runtime>) -> Result<(), ErrorBody> {
    let weak = Arc::downgrade(rt);
    rt.register_untargeted_action(
        ActionSpec {
            name: "app.quit_all",
            description: "Quit Seyal and end all shells: stops the service (the layout is kept and comes back with fresh shells)",
            scope: "admin",
            params: "{confirm: bool}",
        },
        move |p| {
            if p["confirm"] != true {
                return Err(ErrorBody {
                    code: "needs_confirm".into(),
                    message: "this ends every shell; pass confirm:true".into(),
                });
            }
            let rt = weak.upgrade().ok_or_else(|| ErrorBody {
                code: "unavailable".into(),
                message: "service is stopping".into(),
            })?;
            rt.call("core.stop", json!({}))
        },
    )
}

/// Runs the service until it is stopped. Does not return while serving.
#[cfg(feature = "embedded")]
pub(crate) fn run(name: Option<String>) -> Result<(), String> {
    let socket = socket_for(name.as_deref(), SERVICE_PROTOCOL);
    run_on_socket(name, socket, None).map_err(|error| error.to_string())
}

#[cfg(feature = "embedded")]
pub(crate) fn adopt(handoff: PathBuf, public: PathBuf) -> Result<(), ServiceError> {
    let name = session_for_socket(&public)?;
    run_on_socket(name, public, Some(handoff))
}

#[cfg(feature = "embedded")]
fn run_on_socket(
    name: Option<String>,
    socket: PathBuf,
    adopt: Option<PathBuf>,
) -> Result<(), ServiceError> {
    if adopt.is_some() && seyal_protocol::release_policy::manual_service_restart_for_this_build() {
        return Err("A service restart is required for stable macOS releases. Live handoff adoption is unavailable.".into());
    }
    if let Some(name) = &name
        && !valid_name(name)
    {
        return Err("session names are 1-32 letters, digits, '-' or '_'".into());
    }
    let adoption = adopt
        .as_deref()
        .map(seyal_core::daemon::preflight_adoption)
        .transpose()
        .map_err(|error| ServiceError(error.to_string()))?;
    socket::check_channel_path(&socket).map_err(|error| ServiceError(error.to_string()))?;
    detach_from_terminal();
    eprintln!(
        "seyal service {} starting on {}",
        env!("CARGO_PKG_VERSION"),
        socket.display()
    );
    // Claim the channel root before resolving named sessions beneath it.
    Runtime::claim_default_state_channel().map_err(|error| ServiceError(error.to_string()))?;
    // One writer per state directory: a second service on the same state is refused.
    let state_file = Some(state_file_for(name.as_deref()));
    let runtime = if adoption.is_some() {
        Runtime::try_with_state_for_adoption(state_file)
    } else {
        Runtime::try_with_state(state_file)
    };
    let rt = runtime.map_err(|e| {
        ServiceError(format!(
            "{}; or start this one with --service --session <name>",
            e.message
        ))
    })?;
    let windows = windows::install(&rt).map_err(|e| ServiceError(e.message))?;
    quit_all_action(&rt).map_err(|e| ServiceError(e.message))?;
    diagnostics::install(&rt, windows.clone()).map_err(|e| ServiceError(e.message))?;
    notify::start(
        rt.clone(),
        windows,
        notify::system(),
        name.clone(),
        notify_dir(),
    );
    let mut args = vec!["--service".to_owned()];
    if let Some(name) = &name {
        args.extend(["--session".to_owned(), name.clone()]);
    }
    // The default session is the user's one daemon: another live one on a candidate socket (the
    // old in-window runtime, `seyald`) must be stopped first. Named sessions are separate.
    let others = if name.is_none() && adoption.is_none() {
        socket::candidates()
    } else {
        Vec::new()
    };
    seyal_core::daemon::run(rt, socket, args, adoption, &others)
        .map_err(|e| ServiceError(format!("{e:#}")))
}

/// Where the service hands notifications to the helper app: one folder for the channel.
#[cfg(feature = "embedded")]
fn notify_dir() -> Option<PathBuf> {
    Some(Runtime::default_state_path().parent()?.join("notify"))
}

/// Outlives the terminal or window that started it: its own session, and no hangup.
#[cfg(feature = "embedded")]
fn detach_from_terminal() {
    // A failing setsid (already a session leader) is harmless.
    let _ = nix::unistd::setsid();
    // SAFETY: signal(SIGHUP, SIG_IGN) takes no pointers and has no preconditions. The standard
    // library and `nix` offer no safe way to ignore a signal.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
}

fn live(socket: &Path) -> bool {
    Client::connect_local(socket).is_ok()
}

/// Whether the service's `workspace.create` requires `name`: `Some(true)` is the legacy contract,
/// `Some(false)` the current one, `None` an answer this build does not recognise.
fn name_required_by_service(client: &mut Client) -> Option<bool> {
    let schema = client
        .call("api.schema", json!({"action": "workspace.create"}))
        .ok()?;
    workspace_name_required(&schema)
}

fn workspace_name_required(schema: &serde_json::Value) -> Option<bool> {
    let method = schema["methods"].as_array()?.first()?;
    if method["name"] != "workspace.create" {
        return None;
    }
    method["inputs"]
        .as_array()?
        .iter()
        .find(|input| input["name"] == "name")?["required"]
        .as_bool()
}

#[cfg(feature = "embedded")]
fn session_for_socket(public: &Path) -> Result<Option<String>, ServiceError> {
    session_for_socket_at(&socket::default_socket(), public)
}

#[cfg(any(feature = "embedded", test))]
fn session_for_socket_at(base: &Path, public: &Path) -> Result<Option<String>, ServiceError> {
    let stem = base
        .file_stem()
        .ok_or("cannot identify the service socket name")?
        .to_string_lossy();
    let default = base.with_file_name(format!("{stem}.sock"));
    if public == default {
        return Ok(None);
    }
    let prefix = format!("{stem}-");
    let session = public
        .file_stem()
        .and_then(|file| file.to_str())
        .and_then(|file| file.strip_prefix(&prefix))
        .filter(|name| valid_name(name))
        .ok_or("handoff target is not a valid Seyal service socket")?;
    let expected = base.with_file_name(format!("{stem}-{session}.sock"));
    if expected != public {
        return Err("handoff target does not match this service's socket configuration".into());
    }
    Ok(Some(session.to_owned()))
}

/// `path` as one POSIX shell word, safe to paste whatever characters it holds.
#[cfg(any(feature = "embedded", test))]
fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

#[cfg(any(feature = "embedded", test))]
/// Why the legacy service could not be upgraded and what to do next. The stop command it may
/// suggest names only this session's service, never the others and their shells.
fn upgrade_failure(error: &ClientError, exe: &Path, session: Option<&str>) -> String {
    let next = match error {
        ClientError::Service(e) if e.code == "busy" && e.message.contains("job(s) running") => {
            "Finish or stop the running jobs, then relaunch. Stopping or restarting the older service ends its shells, so do that only if it is acceptable.".to_owned()
        }
        ClientError::Service(e)
            if e.code == "not_found" && e.message.contains("no live sessions") =>
        {
            format!(
                "The older service was left running because it cannot hand off with no live terminals. If no shells need preserving, stop only that service with `{}{} --ctl core.stop '{{}}'`, then relaunch.",
                shell_quote(exe),
                session.map_or_else(String::new, |name| format!(" --session {name}"))
            )
        }
        _ => {
            "Check whether the older service is still reachable. Do not stop it unless you are willing to end its shells; resolve the reported problem and relaunch.".to_owned()
        }
    };
    format!(
        "the running service requires a workspace name and could not be upgraded safely: {error}. {next}"
    )
}

/// The socket of a running service for this session name, starting one (detached) if needed.
pub(crate) fn ensure(name: Option<&str>) -> Result<PathBuf, String> {
    if let Some(name) = name
        && !valid_name(name)
    {
        return Err("session names are 1-32 letters, digits, '-' or '_'".into());
    }
    let socket = socket_for(name, SERVICE_PROTOCOL);
    ensure_on_socket(name, socket).map_err(|error| error.to_string())
}

fn ensure_on_socket(name: Option<&str>, socket: PathBuf) -> Result<PathBuf, ServiceError> {
    crate::trace::mark("service_ensure_begin");
    socket::check_channel_path(&socket).map_err(|error| ServiceError(error.to_string()))?;
    let connected = match Client::connect_local(&socket) {
        Ok(client) => Some(client),
        Err(seyal_client::ClientError::Connect(error))
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            None
        }
        Err(error) => return Err(ServiceError(error.to_string())),
    };
    if let Some(mut client) = connected {
        // Only an explicit legacy answer starts an upgrade: an unrecognised or failed check keeps
        // the pre-check behaviour of using the live service.
        let required = name_required_by_service(&mut client);
        if required.is_none() {
            crate::trace::mark("service_schema_unrecognised");
        }
        if required != Some(true) {
            crate::trace::mark("service_already_live");
            return Ok(socket);
        }

        crate::trace::mark("service_legacy_workspace_schema");
        #[cfg(feature = "embedded")]
        if seyal_protocol::release_policy::manual_service_restart_for_this_build() {
            let exe = current_role_exe();
            let exe = exe.map_err(|e| ServiceError(e.to_string()))?;
            return Err(ServiceError(manual_restart_guidance(&exe, name)));
        }
        #[cfg(feature = "embedded")]
        {
            let exe = current_role_exe().map_err(|e| ServiceError(e.to_string()))?;
            let successor = service_executable(&exe);
            match client.call("handoff.live", json!({"exe": successor})) {
                Ok(_) => {}
                Err(ClientError::Link(_) | ClientError::OutcomeUnknown(_)) => {
                    crate::trace::mark("service_handoff_outcome_unknown");
                }
                Err(error) => {
                    return Err(ServiceError(upgrade_failure(&error, &exe, name)));
                }
            }

            let deadline = Instant::now() + Duration::from_secs(15);
            let mut last_error = "the successor did not become ready".to_owned();
            while Instant::now() < deadline {
                match Client::connect_local(&socket) {
                    Ok(mut successor) => match successor.call("core.info", json!({})) {
                        Ok(_) => match name_required_by_service(&mut successor) {
                            Some(false) => {
                                crate::trace::mark("service_handoff_complete");
                                return Ok(socket);
                            }
                            Some(true) => last_error = "the old service is still answering".into(),
                            None => {
                                last_error =
                                    "the service's workspace.create schema was not recognised"
                                        .into();
                            }
                        },
                        Err(error) => last_error = error.to_string(),
                    },
                    Err(error) => last_error = error.to_string(),
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            return Err(ServiceError(format!(
                "the running service requires a workspace name and its safe upgrade did not complete; the service was not stopped: {last_error}"
            )));
        }
        #[cfg(not(feature = "embedded"))]
        {
            return Err(
                "the running service requires a workspace name, but this client-only build cannot host a successor; relaunch with the embedded Seyal app to upgrade it safely"
                    .into(),
            );
        }
    }
    let started = start_detached(name, &socket).map_err(ServiceError)?;
    crate::trace::mark("service_ready");
    Ok(started)
}

#[cfg(any(feature = "embedded", test))]
fn manual_restart_guidance(exe: &Path, session: Option<&str>) -> String {
    format!(
        "This stable macOS release needs a service restart to open the workspace. Save or finish work in its terminals. Run the following command to stop only this service.\n\n{}{} --ctl core.stop '{{}}'\n\nStopping ends this service's shell processes and jobs. Relaunch Seyal to reopen the saved layout with fresh shells.",
        shell_quote(exe),
        session.map_or_else(String::new, |name| format!(" --session {name}"))
    )
}

/// Without the embedded runtime this binary cannot host a service: only an already running one
/// (`seyald`, or another build's `seyal-term --service`) can be used.
#[cfg(not(feature = "embedded"))]
fn start_detached(_: Option<&str>, socket: &Path) -> Result<PathBuf, String> {
    Err(format!(
        "no Seyal service is listening on {}; this build does not host one (start seyald)",
        socket.display()
    ))
}

#[cfg(feature = "embedded")]
fn start_detached(name: Option<&str>, socket: &Path) -> Result<PathBuf, String> {
    Runtime::claim_default_state_channel().map_err(|error| error.to_string())?;
    let log = log_file_for(name);
    // Keep the log bounded: start a fresh one when it has grown large.
    if std::fs::symlink_metadata(&log).is_ok_and(|m| m.is_file() && m.len() > 1 << 20) {
        let _ = std::fs::remove_file(&log);
    }
    let io = |e: std::io::Error| e.to_string();
    use std::os::unix::fs::OpenOptionsExt;
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&log)
        .map_err(io)?;
    let exe = service_executable(&current_role_exe().map_err(io)?);
    let mut cmd = Command::new(&exe);
    cmd.arg("--service");
    if let Some(name) = name {
        cmd.args(["--session", name]);
    }
    use std::os::unix::process::CommandExt;
    cmd.stdin(Stdio::null())
        .stdout(out.try_clone().map_err(io)?)
        .stderr(out)
        .process_group(0)
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", exe.display()))?;
    crate::trace::mark("service_spawned");
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if live(socket) {
            return Ok(socket.to_path_buf());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("the service did not start; see {}", log.display()))
}

/// Sockets of services in the socket directory, of every protocol version and name.
fn service_sockets() -> Vec<PathBuf> {
    let base = socket::default_socket();
    let (Some(dir), Some(stem)) = (base.parent(), base.file_stem()) else {
        return vec![];
    };
    let stem = stem.to_string_lossy().into_owned();
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| e == "sock")
                && p.file_stem().is_some_and(|f| {
                    let f = f.to_string_lossy();
                    f == stem || f.starts_with(&format!("{stem}-"))
                })
        })
        .collect();
    found.sort();
    found
}

/// Ends every running service in this channel, whatever its version; returns how many answered.
pub(crate) fn stop_all() -> Result<usize, ServiceError> {
    let base = socket::default_socket();
    socket::check_channel_path(&base).map_err(|error| ServiceError(error.to_string()))?;
    if std::env::var_os("SEYAL_SOCKET").is_some() {
        match Client::connect_local(&base) {
            Ok(_) => {}
            Err(ClientError::Connect(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                ) => {}
            Err(error) => return Err(ServiceError(error.to_string())),
        }
    }
    let mut stopped = 0;
    for socket in service_sockets() {
        match Client::connect_local(&socket) {
            Ok(mut c) => {
                if c.call("core.stop", json!({})).is_ok() {
                    println!("stopped {}", socket.display());
                    stopped += 1;
                }
            }
            Err(error) => eprintln!("could not stop {}: {error}", socket.display()),
        }
    }
    Ok(stopped)
}

/// Running services, then saved sessions that are not running.
pub(crate) fn list() -> Vec<(String, &'static str)> {
    let base = socket::default_socket();
    let stem = base
        .file_stem()
        .map_or_else(|| "core".to_owned(), |s| s.to_string_lossy().into_owned());
    let mut rows: Vec<(String, &'static str)> = Vec::new();
    for socket in service_sockets() {
        if !live(&socket) {
            continue;
        }
        let file = socket
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let rest = file
            .strip_prefix(&stem)
            .unwrap_or("")
            .trim_start_matches('-');
        let rest = match rest.strip_prefix('v') {
            Some(r)
                if r.split('-')
                    .next()
                    .is_some_and(|v| v.parse::<u32>().is_ok()) =>
            {
                r.split_once('-').map_or("", |(_, n)| n)
            }
            _ => rest,
        };
        rows.push((
            if rest.is_empty() {
                "default".into()
            } else {
                rest.into()
            },
            "running",
        ));
    }
    // Saved sessions are the runtime's state files; a client-only build does not know them.
    #[cfg(feature = "embedded")]
    {
        if let Err(error) = Runtime::check_default_state_channel() {
            eprintln!("cannot read saved sessions: {error}");
            return rows;
        }
        let default = Runtime::default_state_path();
        let sessions = default.parent().map(|d| d.join("sessions")).filter(|dir| {
            std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_dir())
        });
        let saved = sessions
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter(|e| {
                std::fs::symlink_metadata(e.path().join("terminal-runtime.json"))
                    .is_ok_and(|meta| meta.file_type().is_file())
            })
            .map(|e| e.file_name().to_string_lossy().into_owned());
        for name in saved {
            if !rows.iter().any(|(n, _)| *n == name) {
                rows.push((name, "saved"));
            }
        }
        if !rows.iter().any(|(n, _)| n == "default")
            && std::fs::symlink_metadata(default).is_ok_and(|meta| meta.file_type().is_file())
        {
            rows.push(("default".into(), "saved"));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[cfg(feature = "embedded")]
    use std::{
        os::unix::net::UnixListener,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    #[cfg(all(target_os = "macos", feature = "embedded"))]
    #[test]
    fn routes_only_the_bundled_window_executable_to_the_service_helper() {
        let bundle = Path::new("/tmp/Seyal Dev.app/Contents");
        let helper = bundle.join(BUNDLED_SERVICE);
        assert_eq!(service_executable(&bundle.join("MacOS/seyal-term")), helper);
        assert_eq!(service_executable(&helper), helper);
        let standalone = Path::new("/tmp/target/release/seyal-term");
        assert_eq!(service_executable(standalone), standalone);
    }

    #[cfg(feature = "embedded")]
    fn mock_legacy_service(
        socket: &Path,
        refuse_empty_handoff: bool,
    ) -> (thread::JoinHandle<()>, Arc<AtomicUsize>) {
        let listener = UnixListener::bind(socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let handoffs = Arc::new(AtomicUsize::new(0));
        let observed_handoffs = handoffs.clone();
        let server = thread::spawn(move || {
            // The initial connection checks ownership and requests handoff. The second
            // connection checks the successor, or confirms the old service stayed up.
            for _ in 0..2 {
                let deadline = Instant::now() + Duration::from_secs(10);
                let (mut stream, _) = loop {
                    match listener.accept() {
                        Ok(accepted) => break accepted,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(error) => panic!("mock service accept failed: {error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                while let Some(seyal_protocol::Frame::Request(request)) =
                    seyal_protocol::read_frame(&mut stream).unwrap()
                {
                    let handoff = request.method == "handoff.live";
                    let response = match request.method.as_str() {
                        "api.schema" => {
                            let required = refuse_empty_handoff
                                || observed_handoffs.load(Ordering::SeqCst) == 0;
                            seyal_protocol::Response::success(
                                request.id,
                                json!({
                                    "methods": [{
                                        "name": "workspace.create",
                                        "inputs": [{"name": "name", "required": required}]
                                    }]
                                }),
                            )
                        }
                        "handoff.live" => {
                            observed_handoffs.fetch_add(1, Ordering::SeqCst);
                            if refuse_empty_handoff {
                                seyal_protocol::Response::failure(
                                    request.id,
                                    seyal_protocol::ErrorBody::new(
                                        "not_found",
                                        "no live sessions to hand off",
                                    ),
                                )
                            } else {
                                seyal_protocol::Response::success(request.id, json!({}))
                            }
                        }
                        "core.info" => seyal_protocol::Response::success(
                            request.id,
                            json!({"channel": seyal_client::channel::DIR}),
                        ),
                        _ => seyal_protocol::Response::success(request.id, json!({})),
                    };
                    seyal_protocol::write_frame(&mut stream, &response).unwrap();
                    if handoff && !refuse_empty_handoff {
                        break;
                    }
                }
            }
        });
        (server, handoffs)
    }

    #[test]
    fn session_names_are_short_and_safe_in_file_names() {
        assert!(valid_name("work-1_a"));
        assert!(!valid_name(""));
        assert!(!valid_name("../x"));
        assert!(!valid_name("a b"));
        assert!(!valid_name(&"x".repeat(33)));
    }

    #[test]
    fn sockets_are_named_by_protocol_version_and_session() {
        let d = socket_for(None, 1);
        assert_eq!(
            d.file_name().unwrap(),
            socket::default_socket().file_name().unwrap()
        );
        let named = socket_for(Some("work"), 1);
        assert!(named.to_string_lossy().ends_with("-work.sock"));
        let v2 = socket_for(Some("work"), 2);
        assert!(v2.to_string_lossy().ends_with("-v2-work.sock"));
        assert_eq!(v2.parent(), d.parent());
    }

    #[test]
    fn service_schema_requires_an_upgrade_only_for_legacy_workspace_names() {
        let legacy = json!({
            "methods": [{
                "name": "workspace.create",
                "inputs": [{"name": "name", "required": true}]
            }]
        });
        let current = json!({
            "methods": [{
                "name": "workspace.create",
                "inputs": [{"name": "name", "required": false}]
            }]
        });
        assert_eq!(workspace_name_required(&legacy), Some(true));
        assert_eq!(workspace_name_required(&current), Some(false));
        // Unrecognised answers are not treated as the legacy contract.
        assert_eq!(workspace_name_required(&json!({"methods": []})), None);
        let renamed = json!({
            "methods": [{"name": "workspace.create", "inputs": [{"name": "title", "required": true}]}]
        });
        assert_eq!(workspace_name_required(&renamed), None);
    }

    #[test]
    fn failed_legacy_upgrade_reports_safe_next_steps() {
        let empty = ClientError::Service(seyal_protocol::ErrorBody::new(
            "not_found",
            "no live sessions to hand off",
        ));
        let exe = Path::new("/opt/seyal app/seyal-term");
        let default = upgrade_failure(&empty, exe, None);
        assert!(default.contains("no live terminals"), "{default}");
        assert!(
            default.contains("`'/opt/seyal app/seyal-term' --ctl core.stop '{}'`"),
            "{default}"
        );
        // Only the blocked service is named: stopping every service could end other shells.
        assert!(!default.contains("--stop-all"), "{default}");
        let named = upgrade_failure(&empty, exe, Some("work"));
        assert!(
            named.contains("`'/opt/seyal app/seyal-term' --session work --ctl core.stop '{}'`"),
            "{named}"
        );
        assert_eq!(
            shell_quote(Path::new("/tmp/it's $HOME/seyal-term")),
            r"'/tmp/it'\''s $HOME/seyal-term'"
        );

        let busy = ClientError::Service(seyal_protocol::ErrorBody::new(
            "busy",
            "1 job(s) running; jobs are not handed off. Wait for them or use core.stop restart (a cold restart)",
        ));
        let busy = upgrade_failure(&busy, exe, None);
        assert!(
            busy.contains("Finish or stop the running jobs, then relaunch."),
            "{busy}"
        );
        assert!(
            busy.contains("ends its shells, so do that only if it is acceptable"),
            "{busy}"
        );
        assert!(!busy.contains("--stop-all"), "{busy}");

        // A full worker pool also answers `busy`, but no job is to blame: use the generic advice.
        let pool = ClientError::Service(seyal_protocol::ErrorBody::new(
            "busy",
            "the worker pool is full (8 running, 64 queued)",
        ));
        let pool = upgrade_failure(&pool, exe, None);
        assert!(!pool.contains("running jobs"), "{pool}");
        assert!(
            pool.contains("Check whether the older service is still reachable"),
            "{pool}"
        );
        assert!(!pool.contains("was left running"), "{pool}");
        assert!(
            pool.contains("Do not stop it unless you are willing to end its shells"),
            "{pool}"
        );
    }

    #[cfg(feature = "embedded")]
    #[test]
    fn legacy_empty_service_upgrade_refuses_without_stopping_the_service() {
        let dir = crate::test_support::unique_dir("service-upgrade");
        let socket = dir.join("core.sock");
        let (server, handoffs) = mock_legacy_service(&socket, true);

        let error = ensure_on_socket(None, socket.clone()).unwrap_err();
        let error = error.to_string();
        assert!(
            error.contains("cannot hand off with no live terminals"),
            "{error}"
        );
        assert!(error.contains("service was left running"), "{error}");
        {
            let mut client = Client::connect(&socket).unwrap();
            client.call("core.info", json!({})).unwrap();
        }
        server.join().unwrap();
        assert_eq!(handoffs.load(Ordering::SeqCst), 1);
        crate::test_support::remove_own(&dir).unwrap();
    }

    #[cfg(feature = "embedded")]
    #[test]
    fn legacy_service_upgrade_verifies_the_successor_schema() {
        let dir = crate::test_support::unique_dir("service-upgrade-success");
        let socket = dir.join("core.sock");
        let (server, handoffs) = mock_legacy_service(&socket, false);

        assert_eq!(ensure_on_socket(None, socket.clone()).unwrap(), socket);
        server.join().unwrap();
        assert_eq!(handoffs.load(Ordering::SeqCst), 1);
        crate::test_support::remove_own(&dir).unwrap();
    }

    #[test]
    fn stable_restart_guidance_scopes_stop_and_explains_restore() {
        let text = manual_restart_guidance(
            Path::new("/Applications/Seyal.app/Contents/MacOS/seyal-term"),
            Some("work"),
        );
        assert!(
            text.contains("--session work --ctl core.stop '{}'"),
            "{text}"
        );
        assert!(
            text.contains("\n\n'/Applications/Seyal.app/Contents/MacOS/seyal-term' --session work --ctl core.stop '{}'\n\n"),
            "{text}"
        );
        assert!(
            text.contains("Relaunch Seyal to reopen the saved layout with fresh shells."),
            "{text}"
        );
        assert!(
            text.contains("Stopping ends this service's shell processes and jobs."),
            "{text}"
        );
    }

    #[test]
    fn handoff_target_recovers_default_and_named_service_names() {
        let base = PathBuf::from("/tmp/seyal/core.sock");
        assert_eq!(session_for_socket_at(&base, &base).unwrap(), None);
        assert_eq!(
            session_for_socket_at(&base, Path::new("/tmp/seyal/core-work_1.sock")).unwrap(),
            Some("work_1".into())
        );
        assert!(session_for_socket_at(&base, Path::new("/tmp/seyal/core-../x.sock")).is_err());
        assert!(session_for_socket_at(&base, Path::new("/tmp/other/core-work.sock")).is_err());
    }
}
