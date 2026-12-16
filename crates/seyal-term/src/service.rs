//! The service role of this binary (`seyal-term --service`) and how windows find or start it.
//!
//! One service per session name serves a per-user socket, supervises the shells and raises
//! notifications; a window is a client of it. Socket names carry the service protocol version
//! from version 2 on (`core.sock`, then `core-v2.sock`), so an old service keeps its shells
//! while a new window talks to a new service; `--stop-all` ends every one.

use std::path::{Path, PathBuf};
#[cfg(feature = "embedded")]
use std::{
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_client::{Client, socket};
#[cfg(feature = "embedded")]
use seyal_core::runtime::{ActionSpec, Runtime};
#[cfg(feature = "embedded")]
use seyal_protocol::ErrorBody;

#[cfg(feature = "embedded")]
use super::{diagnostics, notify, windows};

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
    let default = Runtime::default_state_file();
    match name {
        None => default,
        Some(name) => {
            let dir = default
                .parent()
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
                .join("sessions")
                .join(name);
            let _ = std::fs::create_dir_all(&dir);
            dir.join("terminal-runtime.json")
        }
    }
}

#[cfg(feature = "embedded")]
fn log_file_for(name: Option<&str>) -> PathBuf {
    let dir = Runtime::default_state_file()
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    dir.join(format!(
        "service{}.log",
        name.map_or(String::new(), |n| format!("-{n}"))
    ))
}

#[cfg(feature = "embedded")]
fn quit_all_action(rt: &Arc<Runtime>) -> Result<(), ErrorBody> {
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
    if let Some(name) = &name
        && !valid_name(name)
    {
        return Err("session names are 1-32 letters, digits, '-' or '_'".into());
    }
    detach_from_terminal();
    let socket = socket_for(name.as_deref(), SERVICE_PROTOCOL);
    eprintln!(
        "seyal service {} starting on {}",
        env!("CARGO_PKG_VERSION"),
        socket.display()
    );
    // One writer per state directory: a second service on the same state is refused.
    let rt = Runtime::try_with_state(Some(state_file_for(name.as_deref()))).map_err(|e| {
        format!(
            "{}; or start this one with --service --session <name>",
            e.message
        )
    })?;
    let windows = windows::install(&rt).map_err(|e| e.message)?;
    quit_all_action(&rt).map_err(|e| e.message)?;
    diagnostics::install(&rt, windows.clone()).map_err(|e| e.message)?;
    notify::start(rt.clone(), windows, notify::system());
    let mut args = vec!["--service".to_owned()];
    if let Some(name) = &name {
        args.extend(["--session".to_owned(), name.clone()]);
    }
    // The default session is the user's one daemon: another live one on a candidate socket (the
    // old in-window runtime, `seyald`) must be stopped first. Named sessions are separate.
    let others = if name.is_none() {
        socket::candidates()
    } else {
        Vec::new()
    };
    seyal_core::daemon::run(rt, socket, args, None, &others).map_err(|e| format!("{e:#}"))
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
    Client::connect(socket).is_ok_and(|mut c| c.call("core.info", json!({})).is_ok())
}

/// The socket of a running service for this session name, starting one (detached) if needed.
pub(crate) fn ensure(name: Option<&str>) -> Result<PathBuf, String> {
    if let Some(name) = name
        && !valid_name(name)
    {
        return Err("session names are 1-32 letters, digits, '-' or '_'".into());
    }
    let socket = socket_for(name, SERVICE_PROTOCOL);
    crate::trace::mark("service_ensure_begin");
    if live(&socket) {
        crate::trace::mark("service_already_live");
        return Ok(socket);
    }
    let started = start_detached(name, &socket);
    if started.is_ok() {
        crate::trace::mark("service_ready");
    }
    started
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
    let log = log_file_for(name);
    // Keep the log bounded: start a fresh one when it has grown large.
    if std::fs::metadata(&log).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::remove_file(&log);
    }
    let io = |e: std::io::Error| e.to_string();
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .map_err(io)?;
    let mut cmd = Command::new(std::env::current_exe().map_err(io)?);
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
        .map_err(io)?;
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

/// Ends every running service of this user, whatever its version; returns how many answered.
pub(crate) fn stop_all() -> usize {
    let mut stopped = 0;
    for socket in service_sockets() {
        match Client::connect(&socket) {
            Ok(mut c) => {
                if c.call("core.stop", json!({})).is_ok() {
                    println!("stopped {}", socket.display());
                    stopped += 1;
                }
            }
            // A socket nobody listens on is a leftover of a crash.
            Err(_) => {
                let _ = std::fs::remove_file(&socket);
            }
        }
    }
    stopped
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
        let sessions = Runtime::default_state_file()
            .parent()
            .map(|d| d.join("sessions"));
        let saved = sessions
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join("terminal-runtime.json").is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned());
        for name in saved {
            if !rows.iter().any(|(n, _)| *n == name) {
                rows.push((name, "saved"));
            }
        }
        if !rows.iter().any(|(n, _)| n == "default") && Runtime::default_state_file().is_file() {
            rows.push(("default".into(), "saved"));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
