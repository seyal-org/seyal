//! Running a runtime as a service: the lifecycle `seyald` and `seyal-term --service` share.

pub use crate::persistence::live::preflight as preflight_adoption;

use std::{path::PathBuf, sync::Arc};

use anyhow::Result;

use crate::{runtime::Runtime, server};

/// Serves `rt` on `socket` until it is stopped. `restart_args` are what `core.stop` with
/// `restart` runs `current_exe` with. With `adopt`, takes over the terminals of a predecessor
/// that is handing off live (`handoff.live`). `others` are sockets of other daemons of the same
/// user that must not be running (one daemon per user's state): a live one refuses the start.
/// Does not return while serving.
pub fn run(
    rt: Arc<Runtime>,
    socket: PathBuf,
    restart_args: Vec<String>,
    adopt: Option<crate::persistence::live::PendingAdoption>,
    others: &[PathBuf],
) -> Result<()> {
    // Panes and their helpers hold many descriptors: ask for more than the 256 a service starts with.
    crate::platform::sys::raise_open_files_limit();
    crate::persistence::live::set_socket(&socket);
    let weak = Arc::downgrade(&rt);
    let sock = socket.clone();
    rt.set_shutdown_hook(move || {
        let (sock, args, weak) = (sock.clone(), restart_args.clone(), weak.clone());
        // Let the reply reach the caller first.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            // Ordered stop (admission, state flush, jobs, PTYs) before the socket goes away.
            if let Some(rt) = weak.upgrade() {
                let _ = rt.shutdown(crate::runtime::SHUTDOWN_BOUND);
            }
            let _ = std::fs::remove_file(&sock);
            let _ = std::fs::remove_file(server::lock_path(&sock));
            if weak.upgrade().is_some_and(|r| r.restart_requested())
                && let Ok(exe) = std::env::current_exe()
            {
                // State is flushed: the successor opens the same directory, so let go of it.
                if let Some(rt) = weak.upgrade() {
                    rt.release_state_lock();
                }
                let replacement = crate::childenv::command(exe)
                    .args(&args)
                    .stdin(std::process::Stdio::null())
                    .spawn();
                if crate::service::managed::enabled()
                    && let Err(error) = replacement.and_then(|mut child| {
                        crate::service::managed::wait_for_restart(&mut child, &sock)
                    })
                {
                    eprintln!("managed service restart failed: {error}");
                    std::process::exit(1);
                }
            }
            std::process::exit(0);
        });
    });
    // A bad config file never stops startup: it is reported (config.issues) and defaults stay.
    let _ = rt.call("config.reload_if_changed", serde_json::json!({}));
    rt.start_config_watcher(std::time::Duration::from_secs(2));
    let weak = Arc::downgrade(&rt);
    rt.life.spawn("cwd-persist", move |life| {
        let mut history_at = std::time::Instant::now();
        while let Some(rt) = weak.upgrade() {
            rt.save_if_cwd_changed();
            if history_at.elapsed() >= std::time::Duration::from_secs(60) {
                // This is off unless the person already enabled redacted history persistence.
                crate::persistence::restore::save_all(&rt);
                history_at = std::time::Instant::now();
            }
            drop(rt);
            if !life.sleep(std::time::Duration::from_secs(3)) {
                break;
            }
        }
    });
    if let Some(pending) = adopt {
        let rollback_marker = pending.rollback_marker(&socket)?;
        let mut conn = match crate::persistence::live::adopt_pending(&rt, pending) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("handoff failed: {e}");
                // Exit without dropping sessions: dropping one would signal its child.
                std::process::exit(1)
            }
        };
        eprintln!("handoff adopted");
        let shown = socket.clone();
        let routed = socket.clone();
        // Said once the socket is ours; the restore then runs while clients wait in the queue, so
        // a slow restore cannot outlast the predecessor's wait after the swap.
        let served = server::serve_takeover_marked(
            rt.clone(),
            &socket,
            rollback_marker.as_deref(),
            || {
                eprintln!("seyald listening on {}", shown.display());
                if crate::persistence::live::serving(&mut conn) {
                    Ok(())
                } else {
                    anyhow::bail!("predecessor did not release PTY ownership")
                }
            },
            move |rt| {
                crate::pane_route::publish(rt, &routed);
                // The socket is already ours: keep serving if cleanup panics, and leave the
                // adoption supervisor gate closed because the method clears it only at the end.
                crate::runtime::state::contain(rt, "handoff cleanup", || {
                    rt.finish_adoption_startup();
                });
                // A panic is recorded (core.health) and the service keeps serving: this process
                // now owns the handed-over terminals, so it must not die here.
                crate::runtime::state::contain(rt, "cold restore", || {
                    eprintln!("restore: {}", rt.cold_restore());
                });
            },
        );
        if let Err(e) = served {
            eprintln!("handoff failed: {e}");
            // Exit without dropping sessions: the predecessor still owns these terminals, and
            // dropping one would hang up its shell.
            std::process::exit(1)
        }
        return Ok(());
    }
    // Bind first: restoring starts shells, which must not happen in a second, losing service.
    let shown = socket.clone();
    server::serve_after_bind(rt, &socket, others, move |rt| {
        crate::pane_route::publish(rt, &shown);
        eprintln!("seyald listening on {}", shown.display());
        let restored = rt.cold_restore();
        eprintln!("restore: {restored}");
    })
}
