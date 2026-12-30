//! Windows as seen by the service, and the window's side of that link.
//!
//! A window reports `{id, socket, focused, pane, gpu, theme}` every few seconds and on change
//! (`window.report`); a window that stops reporting (closed, or killed) is forgotten after
//! `TTL`. The service uses this to hold back system notifications for an agent a focused window
//! is showing, and to forward `ui.screenshot` to the window that can render it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use crate::lock::LockExt;
use serde_json::{Value, json};
use seyal_client::Client;
use seyal_core::runtime::{ActionSpec, Runtime};
use seyal_protocol::ErrorBody;

const TTL: Duration = Duration::from_secs(10);
const BEAT: Duration = Duration::from_secs(3);
const ALERT_BATCH: usize = 128;
// Core only replays its most recent 4096 events. There can be at most one claim per event.
const ALERT_HISTORY: usize = 4096;

struct Info {
    socket: PathBuf,
    focused: bool,
    session: Option<String>,
    /// The adapter the window renders with, for diagnostics.
    gpu: Option<Value>,
    /// The colours the window gives its terminals, for diagnostics.
    theme: Option<Value>,
    seen: Instant,
}

#[derive(Default)]
pub(crate) struct Windows {
    state: Mutex<WindowRegistry>,
}

#[derive(Default)]
struct WindowRegistry {
    map: HashMap<String, Info>,
    alerts: BTreeMap<u64, AlertRoute>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AlertRoute {
    Window,
    Desktop,
}

impl WindowRegistry {
    fn prune_windows(&mut self) {
        self.map.retain(|_, w| w.seen.elapsed() < TTL);
    }

    fn claim(&mut self, seq: u64, route: AlertRoute) -> AlertRoute {
        let route = *self.alerts.entry(seq).or_insert(route);
        if self.alerts.len() > ALERT_HISTORY {
            self.alerts.pop_first();
        }
        route
    }
}

fn error(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

impl Windows {
    fn live<R>(&self, f: impl FnOnce(&HashMap<String, Info>) -> R) -> R {
        let mut state = self.state.locked();
        state.prune_windows();
        f(&state.map)
    }

    /// Any attached window can show in-app alerts, even when it lacks focus.
    pub(crate) fn has_attached(&self) -> bool {
        self.live(|m| !m.is_empty())
    }

    /// Selects the desktop fallback only once, and only if no window can show this alert.
    pub(crate) fn claim_desktop_alert(&self, seq: u64) -> bool {
        let mut state = self.state.locked();
        state.prune_windows();
        if !state.map.is_empty() || state.alerts.contains_key(&seq) {
            return false;
        }
        state.claim(seq, AlertRoute::Desktop);
        true
    }

    fn claim_window_alerts(&self, seqs: impl Iterator<Item = u64>) -> Vec<u64> {
        let mut state = self.state.locked();
        seqs.filter(|&seq| state.claim(seq, AlertRoute::Window) == AlertRoute::Desktop)
            .collect()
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
        gpu: Option<Value>,
        theme: Option<Value>,
    ) {
        self.state.locked().map.insert(
            id.to_owned(),
            Info {
                socket,
                focused,
                session,
                gpu,
                theme,
                seen: Instant::now(),
            },
        );
    }

    /// Each attached window with the GPU adapter and terminal colours it reported.
    pub(super) fn diagnostics(&self) -> Vec<Value> {
        self.live(|m| {
            m.iter()
                .map(|(id, w)| json!({"id": id, "gpu": w.gpu, "theme": w.theme}))
                .collect()
        })
    }

    fn detach(&self, id: &str) -> bool {
        self.state.locked().map.remove(id).is_some()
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
    Client::connect_local(path)
        .map(|_| ())
        .map_err(|e| error("invalid_params", format!("window socket: {e}")))
}

/// Registers the window actions on the service's runtime.
pub(crate) fn install(rt: &Arc<Runtime>) -> Result<Arc<Windows>, ErrorBody> {
    let windows = Arc::new(Windows::default());
    let w = windows.clone();
    rt.register_untargeted_action(
        ActionSpec {
            name: "window.report",
            description: "A window says it is open, whether it has focus and which terminal it shows; repeat every few seconds",
            // Admin: the service connects to this socket later, which an agent must not steer.
            scope: "admin",
            params: "{id, socket, focused, session?, gpu?, theme?}",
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
            let theme = super::diagnostics::sanitize_theme(&p["theme"]);
            w.report(id, socket.into(), p["focused"].as_bool().unwrap_or(false), session, gpu, theme);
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
            let mut client = Client::connect_local(&socket)
                .map_err(|e| error("unavailable", format!("window not reachable: {e}")))?;
            client
                .call_checked("ui.screenshot", p)
                .map_err(|e| error("unavailable", format!("window not reachable: {e}")))?
        },
    )?;
    if cfg!(target_os = "macos") {
        let w = windows.clone();
        let rt_weak = Arc::downgrade(rt);
        rt.register_untargeted_action(
            ActionSpec {
                name: super::service::ALERT_CLAIM_ACTION,
                description: "Coordinate urgent in-app alert delivery with the desktop notifier",
                scope: "admin",
                params: "{seqs: event sequence numbers, up to 128}",
            },
            move |p| {
                let seqs = p["seqs"]
                    .as_array()
                    .filter(|seqs| seqs.len() <= ALERT_BATCH)
                    .and_then(|seqs| {
                        seqs.iter()
                            .map(|seq| seq.as_u64().filter(|&seq| seq > 0))
                            .collect::<Option<BTreeSet<_>>>()
                    })
                    .ok_or_else(|| {
                        error("invalid_params", "provide up to 128 event sequence numbers")
                    })?;
                let Some(&first) = seqs.first() else {
                    return Ok(json!({"desktop_attempted": []}));
                };
                let rt = rt_weak
                    .upgrade()
                    .ok_or_else(|| error("unavailable", "service is stopping"))?;
                let events = rt.events_after(first - 1, Duration::ZERO);
                let eligible = events.iter().filter_map(|event| {
                    (seqs.contains(&event.seq)
                        && event.kind == "alert.new"
                        && super::service::has_notification_fallback(&event.data))
                    .then_some(event.seq)
                });
                Ok(json!({"desktop_attempted": w.claim_window_alerts(eligible)}))
            },
        )?;
    }
    Ok(windows)
}

/// What a window tells the service about itself.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct WindowState {
    pub focused: bool,
    pub session: Option<String>,
    pub gpu: Option<Value>,
    pub theme: Option<Value>,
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
                        if first || g.1 {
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
                        client = Client::connect_local(&service).ok();
                    }
                    let Some(c) = client.as_mut() else {
                        if closing {
                            return;
                        }
                        continue;
                    };
                    let sent = if closing {
                        // Closing can end the event loop before the last focus change renders.
                        // Remove this window's focused tab before its presence disappears.
                        let _ = c.call(
                            "alert.focus",
                            json!({"client": super::service::alert_focus_client()}),
                        );
                        c.call("window.detach", json!({"id": window_id}))
                    } else {
                        c.call(
                            "window.report",
                            json!({
                                "id": window_id, "socket": bridge,
                                "focused": state.focused, "session": state.session,
                                "gpu": state.gpu, "theme": state.theme,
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
    fn a_first_window_and_the_desktop_notifier_cannot_both_claim_an_alert() {
        let windows = Windows::default();
        for seq in 1..=16 {
            let barrier = std::sync::Barrier::new(2);
            std::thread::scope(|scope| {
                let native = scope.spawn(|| {
                    barrier.wait();
                    windows.claim_desktop_alert(seq)
                });
                barrier.wait();
                let attempted = windows.claim_window_alerts([seq].into_iter());
                assert_eq!(attempted.contains(&seq), native.join().unwrap());
            });
            assert!(!windows.claim_desktop_alert(seq));
        }
    }

    #[test]
    fn alert_claims_keep_the_most_recent_sequences_and_stay_bounded() {
        let windows = Windows::default();
        assert!(windows.claim_desktop_alert(1));
        assert!(windows.claim_desktop_alert(2));
        windows.claim_window_alerts(3..=(ALERT_HISTORY as u64 + 1));
        let state = windows.state.locked();
        assert_eq!(state.alerts.len(), ALERT_HISTORY);
        assert!(!state.alerts.contains_key(&1));
        assert!(state.alerts.get(&2) == Some(&AlertRoute::Desktop));
    }

    #[test]
    fn only_a_focused_window_showing_the_pane_suppresses_notifications() {
        let w = Windows::default();
        assert!(!w.watching(Some("s1")));
        w.report("a", "/tmp/a".into(), false, Some("s1".into()), None, None);
        assert!(!w.watching(Some("s1")), "unfocused window");
        w.report("a", "/tmp/a".into(), true, Some("s2".into()), None, None);
        assert!(!w.watching(Some("s1")), "focused on another pane");
        assert!(w.watching(Some("s2")));
        assert!(!w.watching(None));
        assert!(w.detach("a"));
        assert!(w.render_target().is_none());
    }

    #[test]
    fn a_window_that_stops_reporting_is_forgotten() {
        let w = Windows::default();
        w.report("a", "/tmp/a".into(), true, Some("s1".into()), None, None);
        w.state.locked().map.get_mut("a").unwrap().seen =
            Instant::now() - TTL - Duration::from_secs(1);
        assert!(!w.watching(Some("s1")));
        assert!(w.render_target().is_none());
    }

    #[test]
    fn screenshots_go_to_the_focused_window() {
        let w = Windows::default();
        w.report("a", "/tmp/a".into(), true, None, None, None);
        w.report("b", "/tmp/b".into(), false, None, None, None);
        assert_eq!(w.render_target(), Some("/tmp/a".into()));
    }
}
