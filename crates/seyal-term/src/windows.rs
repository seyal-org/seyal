//! Windows as seen by the service, and the window's side of that link.
//!
//! A window reports `{id, socket, focused, pane, gpu}` every few seconds and on change
//! (`window.report`); a window that stops reporting (closed, or killed) is forgotten after
//! `TTL`. The service uses this to hold back system notifications for an agent a focused window
//! is showing, and to forward `ui.screenshot` to the window that can render it.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use crate::lock::LockExt;
use serde_json::json;
use seyal_client::Client;
use seyal_core::runtime::{ActionSpec, Runtime};
use seyal_protocol::ErrorBody;

const TTL: Duration = Duration::from_secs(10);
const BEAT: Duration = Duration::from_secs(3);

struct Info {
    socket: PathBuf,
    focused: bool,
    session: Option<String>,
    /// The adapter the window renders with, for diagnostics.
    gpu: Option<serde_json::Value>,
    seen: Instant,
}

#[derive(Default)]
pub(crate) struct Windows {
    map: Mutex<HashMap<String, Info>>,
}

fn error(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

impl Windows {
    fn live<R>(&self, f: impl FnOnce(&HashMap<String, Info>) -> R) -> R {
        let mut map = self.map.locked();
        map.retain(|_, w| w.seen.elapsed() < TTL);
        f(&map)
    }

    /// A focused window is showing this pane, so the user is looking at it.
    pub(crate) fn watching(&self, session: Option<&str>) -> bool {
        self.live(|m| {
            m.values()
                .any(|w| w.focused && session.is_some() && w.session.as_deref() == session)
        })
    }

    pub(crate) fn report(
        &self,
        id: &str,
        socket: PathBuf,
        focused: bool,
        session: Option<String>,
        gpu: Option<serde_json::Value>,
    ) {
        self.map.locked().insert(
            id.to_owned(),
            Info {
                socket,
                focused,
                session,
                gpu,
                seen: Instant::now(),
            },
        );
    }

    /// Each attached window with the GPU adapter it reported.
    pub(super) fn gpus(&self) -> Vec<serde_json::Value> {
        self.live(|m| {
            m.iter()
                .map(|(id, w)| json!({"id": id, "gpu": w.gpu}))
                .collect()
        })
    }

    fn detach(&self, id: &str) -> bool {
        self.map.locked().remove(id).is_some()
    }

    /// The window that should render a screenshot: the focused one, else the latest to report.
    fn render_target(&self) -> Option<PathBuf> {
        self.live(|m| {
            m.values()
                .max_by_key(|w| (w.focused, w.seen))
                .map(|w| w.socket.clone())
        })
    }
}

/// A window's socket must be a real socket of ours in a private directory: the service connects
/// to it, so it must not be a link, another user's, or one in a shared directory.
fn own_socket(path: &std::path::Path) -> Result<(), ErrorBody> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    seyal_client::socket::check_dir(path).map_err(|e| error("invalid_params", e.to_string()))?;
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| error("invalid_params", format!("window socket: {e}")))?;
    if !meta.file_type().is_socket() || meta.uid() != nix::unistd::getuid().as_raw() {
        return Err(error(
            "invalid_params",
            "window socket must be your own socket",
        ));
    }
    Ok(())
}

/// Registers the window actions on the service's runtime.
pub(crate) fn install(rt: &Runtime) -> Result<Arc<Windows>, ErrorBody> {
    let windows = Arc::new(Windows::default());
    let w = windows.clone();
    rt.register_untargeted_action(
        ActionSpec {
            name: "window.report",
            description: "A window says it is open, whether it has focus and which terminal it shows; repeat every few seconds",
            // Admin: the service connects to this socket later, which an agent must not steer.
            scope: "admin",
            params: "{id, socket, focused, session?, gpu?}",
        },
        move |p| {
            let id = p["id"].as_str().filter(|s| !s.is_empty() && s.len() <= 64);
            let socket = p["socket"].as_str().filter(|s| s.starts_with('/') && s.len() <= 4096);
            let (Some(id), Some(socket)) = (id, socket) else {
                return Err(error("invalid_params", "id and an absolute socket path are required"));
            };
            own_socket(std::path::Path::new(socket))?;
            let session = p["session"].as_str().map(|s| s.chars().take(64).collect());
            let gpu = super::diagnostics::sanitize_gpu(&p["gpu"]);
            w.report(id, socket.into(), p["focused"].as_bool().unwrap_or(false), session, gpu);
            Ok(json!({"id": id}))
        },
    )?;
    let w = windows.clone();
    rt.register_untargeted_action(
        ActionSpec {
            name: "window.detach",
            description: "A window is closing",
            scope: "admin",
            params: "{id}",
        },
        move |p| Ok(json!({"detached": p["id"].as_str().is_some_and(|id| w.detach(id))})),
    )?;
    let w = windows.clone();
    rt.register_untargeted_action(
        ActionSpec {
            name: "window.list",
            description: "Windows attached to this service",
            scope: "read",
            params: "{}",
        },
        move |_| {
            Ok(w.live(|m| {
                json!(
                    m.iter()
                        .map(|(id, i)| json!({
                            "id": id, "focused": i.focused, "session": i.session, "gpu": i.gpu,
                            "age_ms": i.seen.elapsed().as_millis() as u64,
                        }))
                        .collect::<Vec<_>>()
                )
            }))
        },
    )?;
    let w = windows.clone();
    rt.register_untargeted_action(
        ActionSpec {
            name: "ui.screenshot",
            description: "Save the terminal application's last presented frame to a new PNG and return window metadata.",
            scope: "read",
            params: "{path: string}",
        },
        move |p| {
            let socket = w
                .render_target()
                .ok_or_else(|| error("unavailable", "no window is attached to this service"))?;
            let mut client = Client::connect(&socket)
                .map_err(|e| error("unavailable", format!("window not reachable: {e}")))?;
            client
                .call_checked("ui.screenshot", p)
                .map_err(|e| error("unavailable", format!("window not reachable: {e}")))?
        },
    )?;
    for spec in [super::rewind_ui::spec(), super::rewind_ui::history_spec()] {
        let w = windows.clone();
        let name = spec.name;
        rt.register_untargeted_action(spec, move |p| {
            let socket = w
                .render_target()
                .ok_or_else(|| error("unavailable", "no window is attached to this service"))?;
            let mut client = Client::connect(&socket)
                .map_err(|e| error("unavailable", format!("window not reachable: {e}")))?;
            client
                .call_checked(name, p)
                .map_err(|e| error("unavailable", format!("window not reachable: {e}")))?
        })?;
    }
    Ok(windows)
}

/// What a window tells the service about itself.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct WindowState {
    pub focused: bool,
    pub session: Option<String>,
    pub gpu: Option<serde_json::Value>,
}

/// The window's reporter: sends its state on change and every `BEAT`, and says goodbye on drop.
pub(crate) struct Reporter {
    shared: Arc<(Mutex<(WindowState, bool)>, Condvar)>,
}

impl Reporter {
    pub(crate) fn start(service: PathBuf, bridge: PathBuf) -> Reporter {
        let window_id = format!("window-{}", std::process::id());
        let shared = Arc::new((Mutex::new((WindowState::default(), false)), Condvar::new()));
        let s = shared.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("window-report".into())
            .spawn(move || {
                let mut client: Option<Client> = None;
                let (lock, cv) = &*s;
                let mut first = true;
                loop {
                    let (state, closing) = {
                        let g = lock.locked();
                        if first {
                            first = false;
                            g.clone()
                        } else {
                            cv.wait_timeout(g, BEAT)
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .0
                                .clone()
                        }
                    };
                    if client.is_none() {
                        client = Client::connect(&service).ok();
                    }
                    let Some(c) = client.as_mut() else {
                        if closing {
                            return;
                        }
                        continue;
                    };
                    let sent = if closing {
                        c.call("window.detach", json!({"id": window_id}))
                    } else {
                        c.call(
                            "window.report",
                            json!({
                                "id": window_id, "socket": bridge,
                                "focused": state.focused, "session": state.session,
                                "gpu": state.gpu,
                            }),
                        )
                    };
                    if sent.is_err() {
                        client = None;
                    }
                    if closing {
                        return;
                    }
                }
            })
        {
            eprintln!("window reporter unavailable: {error}");
        }
        Reporter { shared }
    }

    /// Records the state; a change is sent at once.
    pub(crate) fn set(&self, state: WindowState) {
        let (lock, cv) = &*self.shared;
        let mut g = lock.locked();
        if g.0 != state {
            g.0 = state;
            cv.notify_all();
        }
    }
}

impl Drop for Reporter {
    fn drop(&mut self) {
        let (lock, cv) = &*self.shared;
        lock.locked().1 = true;
        cv.notify_all();
        // Give the goodbye a moment to leave; the service forgets us after TTL anyway.
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_focused_window_showing_the_pane_suppresses_notifications() {
        let w = Windows::default();
        assert!(!w.watching(Some("s1")));
        w.report("a", "/tmp/a".into(), false, Some("s1".into()), None);
        assert!(!w.watching(Some("s1")), "unfocused window");
        w.report("a", "/tmp/a".into(), true, Some("s2".into()), None);
        assert!(!w.watching(Some("s1")), "focused on another pane");
        assert!(w.watching(Some("s2")));
        assert!(!w.watching(None));
        assert!(w.detach("a"));
        assert!(w.render_target().is_none());
    }

    #[test]
    fn a_window_that_stops_reporting_is_forgotten() {
        let w = Windows::default();
        w.report("a", "/tmp/a".into(), true, Some("s1".into()), None);
        w.map.lock().unwrap().get_mut("a").unwrap().seen =
            Instant::now() - TTL - Duration::from_secs(1);
        assert!(!w.watching(Some("s1")));
        assert!(w.render_target().is_none());
    }

    #[test]
    fn screenshots_go_to_the_focused_window() {
        let w = Windows::default();
        w.report("a", "/tmp/a".into(), true, None, None);
        w.report("b", "/tmp/b".into(), false, None, None);
        assert_eq!(w.render_target(), Some("/tmp/a".into()));
    }
}
