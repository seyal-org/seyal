//! seyald: the headless runtime daemon. `seyald [socket]` runs it; `--status` and `--stop` talk
//! to a running one (exit 0 ok, 3 not running, 4 refused).
#![deny(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;
use seyal_core::{runtime::Runtime, server};

const HELP: &str = "usage: seyald [socket-path]
       seyald --status [socket-path]    show the running daemon (exit 3 if none)
       seyald --stop [options] [socket-path]
           --wait         wait for the service socket to close
           --if-idle      refuse (exit 4) while jobs run or screens are changing
           --restart      stop and start again
           --no-restore   do not recreate the saved layout at the next start
           --discard --yes  delete the saved layout (destructive; both flags required)
       seyald --reload [socket-path]    re-read the config file; a bad file leaves the last good settings
       seyald --print-unit systemd|launchd [socket-path]   print a service-manager unit (installs nothing)
       seyald --version
       seyald --adopt <handoff-socket> [socket-path]   (started by handoff.live; takes over running terminals)
Without a socket path the per-user socket is discovered (SEYAL_SOCKET, runtime dir, data dir).";

fn main() -> anyhow::Result<()> {
    // First, while this is the only thread (see the function).
    seyal_core::platform::limit_allocator_arenas();
    seyal_core::redact::install_panic_hook();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let first = argv.first().map(String::as_str);
    match first {
        Some("--help" | "-h") => {
            println!("{HELP}");
            return Ok(());
        }
        Some("--version") => {
            println!("seyald {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--supervise") => {
            let sock = argv
                .get(1)
                .map(Into::into)
                .unwrap_or_else(server::default_socket);
            return seyal_core::service::supervise(std::env::current_exe()?, &sock);
        }
        Some("--print-unit") => {
            let kind = argv.get(1).map(String::as_str).unwrap_or("");
            let sock = argv
                .get(2)
                .map(Into::into)
                .unwrap_or_else(server::default_socket);
            let exe = std::env::current_exe()?;
            return match seyal_core::service::unit(
                kind,
                &exe.to_string_lossy(),
                &sock.to_string_lossy(),
            ) {
                Ok(u) => {
                    print!("{u}");
                    Ok(())
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(2)
                }
            };
        }
        Some(flag @ ("--status" | "--stop" | "--reload")) => {
            let rest = &argv[1..];
            let has = |f: &str| rest.iter().any(|a| a == f);
            if flag == "--stop" && has("--wait") && has("--restart") {
                anyhow::bail!("--wait and --restart cannot be combined");
            }
            let path: std::path::PathBuf = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .map(Into::into)
                .unwrap_or_else(|| server::discover().socket);
            let (method, params) = if flag == "--stop" {
                let mut p = json!({"if_idle": has("--if-idle"), "restart": has("--restart")});
                if has("--no-restore") {
                    p["restore"] = json!(false);
                }
                if has("--discard") {
                    p["discard"] = json!(true);
                    if has("--yes") {
                        p["confirm"] = json!("discard");
                    }
                }
                ("core.stop", p)
            } else if flag == "--reload" {
                ("config.reload", json!({}))
            } else {
                ("core.status", json!({}))
            };
            return match seyal_core::client::connect_negotiated(&path) {
                Err(e) if seyal_core::client::incompatible_message("seyald", &e).is_some() => {
                    eprintln!(
                        "{}",
                        seyal_core::client::incompatible_message("seyald", &e).unwrap_or_default()
                    );
                    std::process::exit(6)
                }
                Err(e) => {
                    eprintln!("seyald is not running at {} ({e})", path.display());
                    std::process::exit(3)
                }
                Ok(mut c) => match c.call(method, params) {
                    Ok(v) => {
                        if flag == "--stop" && has("--wait") {
                            seyal_core::service::wait_for_stop(&path)?;
                        }
                        println!("{v}");
                        Ok(())
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(4)
                    }
                },
            };
        }
        _ => {}
    }
    let adopt_path: Option<std::path::PathBuf> = (first == Some("--adopt"))
        .then(|| argv.get(1).map(Into::into))
        .flatten();
    if first == Some("--adopt") && adopt_path.is_none() {
        eprintln!("--adopt needs the handoff socket path");
        std::process::exit(2);
    }
    if adopt_path.is_some()
        && seyal_protocol::release_policy::manual_service_restart_for_this_build()
    {
        eprintln!("seyald: stable macOS releases do not accept live handoff adoption");
        std::process::exit(2);
    }
    let adoption = match adopt_path
        .as_deref()
        .map(seyal_core::persistence::live::preflight)
        .transpose()
    {
        Ok(adoption) => adoption,
        Err(error) => {
            eprintln!("live handoff preflight failed: {error}");
            std::process::exit(2);
        }
    };
    // A successor must not repeat --adopt if it is later restarted.
    let argv: Vec<String> = if adopt_path.is_some() {
        argv[2..].to_vec()
    } else {
        argv
    };
    // The one-daemon-per-user check across candidate sockets applies only to the discovered
    // default; an explicit socket path is checked on that path alone.
    let explicit = !argv.is_empty();
    let path = argv
        .first()
        .map(Into::into)
        .unwrap_or_else(server::default_socket);
    seyal_client::socket::check_channel_path(&path)?;
    let state = path.with_file_name("layout.json");
    // One writer per state directory: another live process on it (a service, a window's own
    // runtime) refuses this start with a clear message instead of racing it for the files.
    let runtime = if adoption.is_some() {
        Runtime::try_with_state_for_adoption(Some(state))
    } else {
        Runtime::try_with_state(Some(state))
    };
    let rt = match runtime {
        Ok(rt) => rt,
        Err(e) => {
            // `seyald` takes its state directory from the socket's directory (SEYAL_STATE_DIR
            // does not apply to it), so the way to a second daemon is another socket path.
            eprintln!(
                "seyald: {}; to run a second daemon give it a socket path in another directory",
                e.message
            );
            std::process::exit(2);
        }
    };
    // "listening" is said by `daemon::run` once the socket is bound, not before: a refused
    // second daemon, or a bind that fails, never claims it.
    let shown = path.clone();
    seyal_core::daemon::run(
        rt,
        path,
        argv,
        adoption,
        &if explicit {
            Vec::new()
        } else {
            server::candidates()
        },
    )
    .map_err(|e| e.context(format!("seyald: serving on the socket {}", shown.display())))
}
