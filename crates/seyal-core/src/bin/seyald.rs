//! seyald: the headless runtime daemon. `seyald [socket]` runs it; `--status` and `--stop` talk
//! to a running one (exit 0 ok, 3 not running, 4 refused).
#![deny(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;
use seyal_core::{client::Client, runtime::Runtime, server};

const HELP: &str = "usage: seyald [socket-path]
       seyald --status [socket-path]    show the running daemon (exit 3 if none)
       seyald --stop [options] [socket-path]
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
    seyal_core::redact::install_panic_hook();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let first = argv.first().map(String::as_str);
    match first {
        Some("--handoff-compat") => {
            println!(
                "{{\"schema\":\"seyal.handoff.live/2\",\"protocol\":{}}}",
                seyal_core::proto::VERSION
            );
            return Ok(());
        }
        Some("--help" | "-h") => {
            println!("{HELP}");
            return Ok(());
        }
        Some("--version") => {
            println!("seyald {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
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
            return match Client::connect(&path) {
                Err(e) => {
                    eprintln!("seyald is not running at {} ({e})", path.display());
                    std::process::exit(3)
                }
                Ok(mut c) => match c.call(method, params) {
                    Ok(v) => {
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
    let adopt: Option<std::path::PathBuf> = (first == Some("--adopt"))
        .then(|| argv.get(1).map(Into::into))
        .flatten();
    if first == Some("--adopt") && adopt.is_none() {
        eprintln!("--adopt needs the handoff socket path");
        std::process::exit(2);
    }
    // A successor must not repeat --adopt if it is later restarted.
    let argv: Vec<String> = if adopt.is_some() {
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
    let state = path.with_file_name("layout.json");
    let incoming = adopt
        .as_deref()
        .map(seyal_core::persistence::live::receive)
        .transpose()
        .unwrap_or_else(|error| {
            eprintln!("handoff failed: {}", error.message);
            std::process::exit(1);
        });
    // One writer per state directory: another live process on it (a service, a window's own
    // runtime) refuses this start with a clear message instead of racing it for the files.
    let rt = match Runtime::try_with_state(Some(state)) {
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
    // Said only once the state directory is ours: a refused second daemon never "listens".
    eprintln!("seyald listening on {}", path.display());
    seyal_core::daemon::run(
        rt,
        path,
        argv,
        incoming,
        &if explicit {
            Vec::new()
        } else {
            server::candidates()
        },
    )
}
