//! Where the window gets terminals from: its own runtime (tests, `--bench`, `--snapshot`) or a
//! service it is a client of (the normal case). Every call is a Core action either way; the
//! screens come from the runtime's sessions, or from `screen.sync` mirrors.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use crate::lock::LockExt;
use serde_json::{Value, json};
use seyal_client::{
    Client, ClientError,
    screen_client::{ImageFetch, ScreenFollower},
};
#[cfg(feature = "embedded")]
use seyal_core::runtime::Runtime;
use seyal_protocol::{
    ErrorBody, FrameError,
    screen::{Screen, Theme},
};

pub(crate) type CallResult = Result<Value, ErrorBody>;

#[derive(Clone)]
pub(crate) enum Backend {
    #[cfg(feature = "embedded")]
    Local(Arc<Runtime>),
    Remote(Arc<Remote>),
}

/// Windows name themselves with this prefix; any other client (an agent, the CLI) is not a window.
pub(crate) const WINDOW_CLIENT_PREFIX: &str = "window-";

pub(crate) struct Remote {
    pub socket: PathBuf,
    /// Named in `session.resize` so one window at a time sizes a terminal.
    pub client: String,
    conn: Mutex<Option<Client>>,
    narrowed: AtomicBool,
    changing_authority: AtomicBool,
    follower: ScreenFollower,
    /// Window connections opened since the first: the service keeps some state per connection.
    reopened: AtomicU64,
}

/// The majors this window speaks. The service picks the highest it shares; with none in common
/// the window refuses the connection and says which side to upgrade.
fn window_hello() -> seyal_protocol::Hello {
    // This is optional because an older service can still safely host the window. New
    // confirmation queries are attempted only at the point of use and fail closed there.
    seyal_protocol::Hello::new(1, seyal_protocol::version::VERSION)
}

/// Connects and negotiates (`core.hello`); a connection that did not agree is never returned.
fn connect_window(path: &std::path::Path) -> Result<Client, ClientError> {
    let mut client = Client::connect_negotiated(path, &window_hello())?;
    client.verify_local_channel()?;
    Ok(client)
}

/// Why a window could not use the service. A version or feature mismatch keeps its typed code
/// (`incompatible_protocol`, `missing_feature`) and the upgrade advice; the rest is `unavailable`.
fn connect_refusal(error: ClientError) -> ErrorBody {
    match error {
        ClientError::Negotiation(e) => ErrorBody::new(
            e.code.as_str(),
            format!("this window cannot use the running service: {}", e.message),
        ),
        ClientError::Service(e)
            if matches!(
                e.code.as_str(),
                "incompatible_protocol"
                    | "missing_feature"
                    | "foreign_channel"
                    | "unverified_channel"
            ) =>
        {
            ErrorBody::new(
                e.code,
                format!("this window cannot use the running service: {}", e.message),
            )
        }
        other => unavailable(other),
    }
}

fn unavailable(message: impl std::fmt::Display) -> ErrorBody {
    ErrorBody {
        code: "unavailable".into(),
        message: format!("service not reachable: {message}"),
    }
}

impl Remote {
    /// `wake` runs (on a worker thread) whenever a followed screen changes or the link changes.
    /// `revive` starts the service again when it cannot be reached (it exited or crashed); the
    /// window then shows its restored layout.
    pub(crate) fn connect(
        socket: PathBuf,
        wake: impl Fn() + Send + Sync + 'static,
        revive: impl Fn() + Send + Sync + 'static,
    ) -> Remote {
        let path = socket.clone();
        Remote {
            client: format!("{WINDOW_CLIENT_PREFIX}{}", std::process::id()),
            conn: Mutex::new(Client::connect(&socket).ok()),
            narrowed: AtomicBool::new(false),
            changing_authority: AtomicBool::new(false),
            reopened: AtomicU64::new(0),
            follower: ScreenFollower::start(
                move || {
                    connect_window(&path).or_else(|_| {
                        revive();
                        connect_window(&path)
                    })
                },
                wake,
            ),
            socket,
        }
    }

    /// Another name for this window (two windows of one process, in tests).
    #[cfg(test)]
    pub fn named(mut self, client: String) -> Remote {
        self.client = client;
        self
    }

    fn call(&self, method: &str, params: Value) -> CallResult {
        if self.changing_authority.load(Ordering::Acquire) {
            return Err(authority_pending());
        }
        let mut conn = match self.conn.try_lock() {
            Ok(conn) => conn,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err(ErrorBody::new(
                    "busy",
                    "The window's service connection is busy",
                ));
            }
        };
        self.call_available(&mut conn, method, params)
    }

    fn call_available(&self, conn: &mut Option<Client>, method: &str, params: Value) -> CallResult {
        if self.changing_authority.load(Ordering::Acquire) {
            return Err(authority_pending());
        }
        let reconnect = !self.narrowed.load(Ordering::Acquire);
        self.call_on(conn, method, params, reconnect, Some(&self.reopened))
    }

    fn call_in_worker(&self, method: &str, params: Value) -> CallResult {
        self.call_available(&mut self.conn.locked(), method, params)
    }

    fn call_on(
        &self,
        conn: &mut Option<Client>,
        method: &str,
        params: Value,
        reconnect: bool,
        opened: Option<&AtomicU64>,
    ) -> CallResult {
        // One retry on a fresh connection: the service may have restarted since the last call.
        for attempt in 0..2 {
            if conn.is_none() {
                if !reconnect {
                    return Err(unavailable(
                        "restricted connection closed; reopen the window",
                    ));
                }
                match connect_window(&self.socket) {
                    Ok(c) => {
                        *conn = Some(c);
                        if let Some(opened) = opened {
                            opened.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(e) => return Err(connect_refusal(e)),
                }
            }
            let Some(client) = conn.as_mut() else {
                return Err(unavailable("no connection"));
            };
            // The first request on a connection is `core.hello`; one that does not agree is
            // dropped and never used (the typed refusal tells the person which side to upgrade).
            if let Err(e) = client
                .ensure_negotiated(&window_hello())
                .and_then(|()| client.verify_local_channel())
            {
                *conn = None;
                if matches!(e, ClientError::Negotiation(_) | ClientError::Service(_)) {
                    return Err(connect_refusal(e));
                }
                if !reconnect || !matches!(e, ClientError::Link(_)) || attempt == 1 {
                    return Err(unavailable(e));
                }
                continue;
            }
            match client.call_checked(method, params.clone()) {
                Ok(answer) => return answer,
                // Refused before it was sent (over the control frame): nothing reached the service
                // and the stream is still in step, so the connection stays and the answer is the
                // same `too_large` the in-process backend gives.
                Err(ClientError::Frame(e @ FrameError::TooLarge { .. })) if !client.is_broken() => {
                    return Err(e.refusal());
                }
                Err(e) => {
                    *conn = None;
                    // Only a definite link failure (the request was never fully sent) is retried.
                    // After a lost reply, or a reply that broke the protocol, the request may
                    // have run: sending it again could repeat a non-idempotent action (pane.new,
                    // session.write, job.start), so the caller gets the error instead.
                    if !reconnect || !matches!(e, ClientError::Link(_)) || attempt == 1 {
                        return Err(unavailable(e));
                    }
                }
            }
        }
        unreachable!("the loop returns on its last attempt")
    }
}

fn authority_pending() -> ErrorBody {
    ErrorBody::new(
        "busy",
        "Waiting for the window's service permissions to change",
    )
}

#[cfg(test)]
thread_local! {
    /// Every method this thread's window called on Core, for tests of what Return may do.
    pub(crate) static CALLED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) struct ConnectionChange(Arc<Remote>);

impl ConnectionChange {
    pub(crate) fn call(self, method: &str, params: Value) -> CallResult {
        let result = self.0.call_on(
            &mut self.0.conn.locked(),
            method,
            params,
            !self.0.narrowed.load(Ordering::Acquire),
            Some(&self.0.reopened),
        );
        // The service may have changed permissions even if it did not deliver a reply.
        self.0.narrowed.store(true, Ordering::Release);
        result
    }
}

impl Drop for ConnectionChange {
    fn drop(&mut self) {
        self.0.changing_authority.store(false, Ordering::Release);
    }
}

#[cfg_attr(
    not(feature = "embedded"),
    allow(
        irrefutable_let_patterns,
        reason = "the service-only build has the Remote variant alone"
    )
)]
impl Backend {
    pub(crate) fn call(&self, method: &str, params: Value) -> CallResult {
        #[cfg(test)]
        CALLED.with(|log| log.borrow_mut().push(method.to_owned()));
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(rt) => rt.call_within_class(method, params),
            Backend::Remote(r) => match self.begin_connection_change(method)? {
                Some(change) => change.call(method, params),
                None => r.call(method, params),
            },
        }
    }

    pub(crate) fn call_on_window_connection(&self, method: &str, params: Value) -> CallResult {
        #[cfg(test)]
        CALLED.with(|log| log.borrow_mut().push(method.to_owned()));
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(rt) => rt.call_within_class(method, params),
            Backend::Remote(remote) => remote.call_in_worker(method, params),
        }
    }

    pub(crate) fn begin_connection_change(
        &self,
        method: &str,
    ) -> Result<Option<ConnectionChange>, ErrorBody> {
        if matches!(method, "core.auth" | "core.restrict")
            && let Backend::Remote(remote) = self
        {
            if remote.changing_authority.swap(true, Ordering::AcqRel) {
                return Err(authority_pending());
            }
            return Ok(Some(ConnectionChange(remote.clone())));
        }
        Ok(None)
    }

    /// Arbitrary palette commands keep the window connection, including commands that share
    /// transfers, buffers or other connection-scoped state. These independent actions can be slow
    /// (they run `ssh`, `kubectl` or a key tool), so they must not hold the lock the window's own
    /// calls need. Core keeps nothing of them on the connection that asked: what they open or
    /// start belongs to the daemon, or to the grant that asked.
    pub(crate) fn independent_action(method: &str) -> bool {
        matches!(
            method,
            "changes.get"
                | "diff.view"
                | "files.list"
                | "agent.list"
                | "core.health"
                | "session.wait"
                | "job.wait"
                | "kube.contexts"
                | "kube.pane_context"
                | "activity.remote_list"
                | "sshkey.list"
                | "host.read_address"
                | "host.import_ssh_config"
                | "host.export_ssh_config"
                | "host.check"
                | "host.connect"
                | "host.status"
                | "host.known_hosts_path"
                | "host.install_key"
                | "forward.open"
                | "forward.close"
                | "kube.pods"
                | "kube.namespaces"
                | "kube.open_pane"
                | "kube.exec_pane"
                | "kube.logs_pane"
                | "kube.port_forward"
                // Read by the window's own surfaces, and a pane's reopen.
                | "host.list"
                | "token.list"
                | "forward.rule_list"
                | "forward.list"
                | "connections.environments"
                | "remote.reopen_session"
        )
    }

    /// The reads of the window's surfaces and a pane's reopen wait in a queue of their own, so
    /// that none waits behind a slow action. A names-only config page reads local files, while an
    /// effective or confirmed import stays ordered with other actions.
    pub(crate) fn read_queue_action(method: &str, params: &Value) -> bool {
        if method == "host.import_ssh_config" {
            return params["names_only"] == true && params["confirm"] != true;
        }
        matches!(
            method,
            "host.list"
                | "token.list"
                | "forward.rule_list"
                | "forward.list"
                | "connections.environments"
                | "activity.remote_list"
                | "remote.reopen_session"
        )
    }

    /// A worker has its own connection so slow actions don't hold the window's connection lock.
    pub(crate) fn call_background(&self, method: &str, params: Value) -> CallResult {
        self.call_background_with(&mut None, method, params)
    }

    pub(crate) fn call_background_with(
        &self,
        conn: &mut Option<Client>,
        method: &str,
        params: Value,
    ) -> CallResult {
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(rt) => rt.call_within_class(method, params),
            Backend::Remote(remote) if remote.changing_authority.load(Ordering::Acquire) => {
                Err(authority_pending())
            }
            Backend::Remote(remote) if !remote.narrowed.load(Ordering::Acquire) => {
                remote.call_on(conn, method, params, true, None)
            }
            Backend::Remote(remote) => {
                *conn = None;
                remote.call_in_worker(method, params)
            }
        }
    }

    /// Keeps the window's connection in use, as an action running on a worker thread does.
    #[cfg(test)]
    pub(crate) fn hold_connection(&self) -> std::sync::MutexGuard<'_, Option<Client>> {
        match self {
            Backend::Remote(remote) => remote.conn.locked(),
            #[cfg(feature = "embedded")]
            Backend::Local(_) => panic!("a window with its own runtime has no connection"),
        }
    }

    /// The latest screen of a session and its generation.
    pub(crate) fn screen(&self, session: &str) -> Option<(Arc<Screen>, u64)> {
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(rt) => rt.session(session).map(|s| {
                let snap = s.snapshot();
                (snap.screen, snap.generation)
            }),
            // Before its first frame a followed terminal is an empty screen, as a new one is
            // in a window's own runtime: it can be laid out and sized at once.
            Backend::Remote(r) => r
                .follower
                .held(session)
                .map(|h| (h.screen, h.generation))
                .or_else(|| r.follower.follows(session).then(|| (Arc::default(), 0))),
        }
    }

    pub(crate) fn generation(&self, session: &str) -> Option<u64> {
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(rt) => rt.session(session).map(|s| s.generation()),
            Backend::Remote(r) => r
                .follower
                .generation(session)
                .or_else(|| r.follower.follows(session).then_some(0)),
        }
    }

    /// True once the terminal has the theme and its default cursor (shape: block, bar or
    /// underline; and whether it blinks).
    pub(crate) fn set_theme(
        &self,
        session: &str,
        theme: Option<Theme>,
        cursor: (&'static str, bool),
    ) -> bool {
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(rt) => rt.session(session).is_some_and(|s| {
                s.set_theme(theme);
                s.set_default_cursor(
                    match cursor.0 {
                        "bar" => seyal_protocol::screen::CursorStyle::Bar,
                        "underline" => seyal_protocol::screen::CursorStyle::Underline,
                        _ => seyal_protocol::screen::CursorStyle::Block,
                    },
                    cursor.1,
                );
                true
            }),
            Backend::Remote(r) => r
                .call(
                    "session.theme",
                    json!({"session": session, "theme": theme, "cursor_style": cursor.0, "cursor_blink": cursor.1}),
                )
                .is_ok(),
        }
    }

    /// The runtime of a window that hosts its own (tests, `--snapshot`, `--local`).
    #[cfg(feature = "embedded")]
    pub(crate) fn local(&self) -> Option<&Arc<Runtime>> {
        match self {
            Backend::Local(rt) => Some(rt),
            Backend::Remote(_) => None,
        }
    }

    /// The sessions the window shows; a service sends only these.
    pub(crate) fn follow(&self, sessions: Vec<String>) {
        if let Backend::Remote(r) = self {
            r.follower.follow(sessions);
        }
    }

    /// The pixels of an inline image a screen's placement names. A service's are fetched in the
    /// background (the window is woken when they land); a window's own runtime answers at once.
    pub(crate) fn image(&self, session: &str, id: u32, generation: u64) -> ImageFetch {
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(rt) => rt
                .session(session)
                .and_then(|s| s.image(id).ok().flatten())
                .map_or(ImageFetch::Failed, |i| ImageFetch::Ready(Arc::new(i))),
            Backend::Remote(r) => r.follower.image(session, id, generation),
        }
    }

    /// Resize call parameters: a service sizes a terminal for one named window. `cell` is the
    /// size of a cell in pixels, which sizes inline images.
    pub(crate) fn resize_params(
        &self,
        session: &str,
        cols: u16,
        rows: u16,
        cell: (u32, u32),
    ) -> Value {
        let mut p = json!({
            "session": session, "cols": cols, "rows": rows,
            "cell_w": cell.0, "cell_h": cell.1,
        });
        if let Backend::Remote(r) = self {
            p["client"] = json!(r.client);
        }
        p
    }

    /// The name a window gives a service when it sizes terminals.
    pub(crate) fn client_name(&self) -> String {
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(_) => String::new(),
            Backend::Remote(r) => r.client.clone(),
        }
    }

    pub(crate) fn is_remote(&self) -> bool {
        matches!(self, Backend::Remote(_))
    }

    /// Changes when the window's connection was reopened or the service restarted, so whatever
    /// the service held for this window has to be told again (both stay 0 for its own runtime).
    pub(crate) fn link_generation(&self) -> (u64, u64) {
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(_) => (0, 0),
            Backend::Remote(r) => (r.reopened.load(Ordering::Relaxed), r.follower.restarts()),
        }
    }

    /// Breaks the window's connection, as a service that drops it would.
    #[cfg(test)]
    pub(crate) fn break_window_link(&self) {
        if let Backend::Remote(r) = self
            && let Some(client) = r.conn.locked().as_ref()
            && let Ok(socket) = client.cancellation_socket()
        {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Counts service runs seen (always 0 for a window's own runtime).
    pub(crate) fn restarts(&self) -> u64 {
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(_) => 0,
            Backend::Remote(r) => r.follower.restarts(),
        }
    }

    pub(crate) fn events(&self) -> EventSource {
        match self {
            #[cfg(feature = "embedded")]
            Backend::Local(rt) => EventSource::Local(rt.clone(), rt.last_seq()),
            Backend::Remote(r) => EventSource::Remote(r.socket.clone(), None, None, None, 0),
        }
    }
}

/// The kind of the event standing for events the window did not receive.
pub(crate) const GAP_KIND: &str = "events.gap";

/// One `events.poll` answer (bare list or object) as the list the window applies, with `*after`
/// advanced by a [`seyal_protocol::Cursor`] so it can never stand still: an explicit gap (the
/// window stalled past the service's bounded history), or a hole in the sequence (embedded
/// answers carry no gap flag), moves `*after` to what the service holds now and yields one
/// `events.gap` event, on which the window reloads its state instead of missing changes silently.
pub(crate) fn normalize_poll(v: &Value, after: &mut u64) -> Value {
    let mut cursor = seyal_protocol::Cursor {
        last: *after,
        boot: None,
    };
    let applied = cursor.apply(v);
    if applied.error.is_some() {
        // A refused answer must not become a tight loop.
        std::thread::sleep(Duration::from_millis(500));
        return Value::Null;
    }
    *after = cursor.last;
    // The events as the service sent them (consumers read their own fields), minus duplicates.
    let mut out: Vec<Value> = v
        .get("events")
        .unwrap_or(v)
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|e| {
                    applied
                        .fresh
                        .iter()
                        .any(|f| Some(f.seq) == e["seq"].as_u64())
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if applied.gap {
        out.push(json!({"seq": cursor.last, "kind": GAP_KIND}));
    }
    Value::Array(out)
}

/// Polls `events.poll` for one thread, on its own connection when remote.
pub(crate) enum EventSource {
    #[cfg(feature = "embedded")]
    Local(Arc<Runtime>, u64),
    Remote(PathBuf, Option<Client>, Option<String>, Option<u64>, u64),
}

/// Tag replayed alerts so they can still update the UI without requesting native attention.
fn mark_replayed_alerts(mut batch: Value, live_after: &mut u64) -> Value {
    if let Some(events) = batch.as_array_mut() {
        for event in events {
            let Some(seq) = event["seq"].as_u64() else {
                continue;
            };
            // A replayed clipboard event must never put old text back on the clipboard.
            if matches!(
                event["kind"].as_str(),
                Some(
                    "alert.new"
                        | "clipboard.written"
                        | "clipboard.denied"
                        | "connections.show"
                        | "agent.access_denied"
                )
            ) && seq <= *live_after
            {
                event["replayed"] = Value::Bool(true);
            }
            *live_after = (*live_after).max(seq);
        }
    }
    batch
}

/// A startup storage warning is relevant even if it was raised before the desktop attached.
/// Skip warnings already shown by this event stream when reconnecting to the same service.
fn new_storage_warnings(mut batch: Value, latest: &mut u64) -> Value {
    if let Some(events) = batch.as_array_mut() {
        events.retain(|event| {
            if event["kind"] != "closed.storage_warning" {
                return true;
            }
            let Some(seq) = event["seq"].as_u64().filter(|seq| *seq > *latest) else {
                return false;
            };
            *latest = seq;
            true
        });
    }
    batch
}

// An older or Core-only service will refuse this optional action. Keep its normal toasts.
fn coordinate_desktop_alerts(mut batch: Value, client: &mut Client) -> Value {
    let Some(events) = batch.as_array_mut() else {
        return batch;
    };
    let urgent = |event: &Value| {
        event["kind"] == "alert.new"
            && crate::app::service::has_notification_fallback(&event["data"])
    };
    let seqs: Vec<_> = events
        .iter()
        .filter(|event| urgent(event))
        .filter_map(|event| event["seq"].as_u64())
        .collect();
    if !seqs.is_empty()
        && let Ok(Ok(reply)) = client.call_checked(
            crate::app::service::ALERT_CLAIM_ACTION,
            json!({"seqs": seqs}),
        )
        && let Some(attempted) = reply["desktop_attempted"].as_array()
    {
        for event in events.iter_mut().filter(|event| urgent(event)) {
            if attempted.contains(&event["seq"]) {
                event["desktop_attempted"] = Value::Bool(true);
            }
        }
    }
    batch
}

impl EventSource {
    /// Events after `*after`. A new connection to a service (it may have restarted, and its
    /// sequence numbers with it) starts over from 0.
    pub(crate) fn poll(&mut self, after: &mut u64) -> Value {
        match self {
            #[cfg(feature = "embedded")]
            EventSource::Local(rt, live_after) => rt
                .call(
                    "events.poll",
                    json!({"after": *after, "timeout_ms": 30000, "limit": 128}),
                )
                .map_or_else(
                    |_| {
                        // A failed poll must not become a tight loop either.
                        std::thread::sleep(Duration::from_millis(500));
                        Value::Null
                    },
                    |v| mark_replayed_alerts(normalize_poll(&v, after), live_after),
                ),
            EventSource::Remote(path, conn, boot, live_after, storage_after) => {
                if conn.is_none() {
                    *conn = connect_window(path).ok();
                    *after = 0;
                }
                let params = json!({"after": *after, "timeout_ms": 30000, "limit": 128});
                let Some(c) = conn.as_mut() else {
                    std::thread::sleep(Duration::from_millis(500));
                    return Value::Null;
                };
                match c.call_checked("events.poll", params) {
                    Ok(Ok(v)) => {
                        // Over the socket the events come with the service's boot id: a new
                        // one means a restarted service, whose sequence numbers began again.
                        let id = v["boot"].as_str().map(str::to_owned);
                        if id != *boot {
                            if live_after.is_some() {
                                *live_after = Some(0);
                            }
                            *boot = id;
                            *after = 0;
                            *storage_after = 0;
                        }
                        let batch = normalize_poll(&v, after);
                        let live_after = live_after
                            .get_or_insert_with(|| v["last_seq"].as_u64().unwrap_or(*after));
                        let batch = new_storage_warnings(batch, storage_after);
                        coordinate_desktop_alerts(mark_replayed_alerts(batch, live_after), c)
                    }
                    Ok(Err(_)) => {
                        std::thread::sleep(Duration::from_millis(500));
                        Value::Null
                    }
                    Err(_) => {
                        *conn = None;
                        std::thread::sleep(Duration::from_millis(500));
                        Value::Null
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod poll_tests {
    use super::*;

    fn ev(seq: u64) -> Value {
        json!({"seq": seq, "kind": "k", "data": {}})
    }

    #[test]
    fn recently_closed_storage_warning_is_delivered_once_per_service() {
        let warning = json!({"seq": 1, "kind": "closed.storage_warning", "replayed": true});
        let mut latest = 0;
        assert_eq!(
            new_storage_warnings(json!([warning, ev(2)]), &mut latest),
            json!([warning, ev(2)])
        );
        assert_eq!(
            new_storage_warnings(json!([warning, ev(2)]), &mut latest),
            json!([ev(2)])
        );
    }

    #[test]
    fn historical_and_replayed_alerts_keep_their_data_and_are_marked() {
        let mut live_after = 10;
        let alerts = json!([
            {"seq": 10, "kind": "alert.new", "data": {"kind": "request"}},
            {"seq": 11, "kind": "alert.new", "data": {"kind": "request"}}
        ]);
        let batch = mark_replayed_alerts(alerts.clone(), &mut live_after);
        assert_eq!(batch[0]["replayed"], true);
        assert_eq!(batch[0]["data"], alerts[0]["data"]);
        assert!(batch[1]["replayed"].is_null());
        let replay = mark_replayed_alerts(alerts, &mut live_after);
        assert_eq!(replay[1]["replayed"], true);
        assert_eq!(live_after, 11);
    }

    #[test]
    fn replayed_clipboard_events_are_marked_so_old_text_never_returns_to_the_clipboard() {
        let mut live_after = 5;
        let batch = mark_replayed_alerts(
            json!([
                {"seq": 4, "kind": "clipboard.written", "data": {"bytes": 3}},
                {"seq": 5, "kind": "clipboard.denied", "data": {"session": "s1"}},
                {"seq": 6, "kind": "clipboard.written", "data": {"bytes": 3}}
            ]),
            &mut live_after,
        );
        assert_eq!(batch[0]["replayed"], true);
        assert_eq!(batch[1]["replayed"], true);
        assert!(batch[2]["replayed"].is_null());
    }

    #[test]
    fn a_contiguous_batch_advances_the_position_without_a_gap() {
        let mut after = 10;
        let out = normalize_poll(
            &json!({"events": [ev(11), ev(12)], "last_seq": 12, "gap": false, "boot": "b"}),
            &mut after,
        );
        assert_eq!(after, 12);
        assert_eq!(out.as_array().unwrap().len(), 2);
        assert!(
            out.as_array()
                .unwrap()
                .iter()
                .all(|e| e["kind"] != GAP_KIND)
        );
    }

    #[test]
    fn an_evicted_gap_moves_the_position_so_the_next_poll_does_not_spin() {
        // The window stalled past the 4096-event history: the service answers an explicit gap
        // with no events. The position must jump to the service's last sequence.
        let mut after = 5;
        let gap = json!({"events": [], "last_seq": 9000, "gap": true, "gap_reason": "evicted", "boot": "b"});
        let out = normalize_poll(&gap, &mut after);
        assert_eq!(
            after, 9000,
            "the next poll asks for events after 9000, not after 5"
        );
        let items = out.as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0]["kind"], GAP_KIND,
            "and the window is told to reload"
        );
        // Polling again from there is an ordinary answer.
        let out = normalize_poll(
            &json!({"events": [], "last_seq": 9000, "gap": false, "boot": "b"}),
            &mut after,
        );
        assert_eq!(out, json!([]));
    }

    #[test]
    fn an_embedded_list_with_a_hole_is_reported_as_a_gap_not_swallowed() {
        let mut after = 100;
        let out = normalize_poll(&json!([ev(300), ev(301)]), &mut after);
        assert_eq!(after, 301);
        let kinds: Vec<_> = out
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["kind"].clone())
            .collect();
        assert_eq!(kinds, [json!("k"), json!("k"), json!(GAP_KIND)]);
    }

    #[test]
    fn duplicates_and_a_rewind_never_move_the_position_back() {
        let mut after = 50;
        let out = normalize_poll(&json!([ev(49), ev(50), ev(51)]), &mut after);
        assert_eq!((after, out.as_array().unwrap().len()), (51, 1));
        let out = normalize_poll(
            &json!({"events": [], "last_seq": 10, "gap": false}),
            &mut after,
        );
        assert_eq!((after, out), (51, Value::Null));
    }
}

#[cfg(test)]
mod lost_reply_tests {
    use super::*;
    use seyal_protocol::{Frame, Response, read_frame, write_frame};
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Answers the `core.hello` every window connection opens with.
    fn answer_hello(conn: &mut std::os::unix::net::UnixStream) {
        let Some(Frame::Request(q)) = read_frame(conn).unwrap() else {
            panic!("expected core.hello first");
        };
        assert_eq!(q.method, "core.hello");
        write_frame(
            conn,
            &Response::success(
                q.id,
                json!({"negotiated": 1, "channel": seyal_client::channel::DIR}),
            ),
        )
        .unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fresh_window_uses_desktop_attempts_only_when_the_service_reports_them() {
        for supports_claims in [false, true] {
            let path = crate::test_support::unique_socket("window-alert-replay");
            let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
            let service = std::thread::spawn(move || {
                let (mut conn, _) = listener.accept().unwrap();
                answer_hello(&mut conn);
                let Some(Frame::Request(poll)) = read_frame(&mut conn).unwrap() else {
                    panic!("expected events.poll");
                };
                assert_eq!(poll.method, "events.poll");
                assert_eq!(poll.params["after"], 0);
                let result = json!({
                    "boot": "test", "last_seq": 3, "gap": false,
                    "events": [
                        {"seq": 1, "kind": "alert.new", "data": {"kind": "request", "channel": "in_app"}},
                        {"seq": 2, "kind": "alert.new", "data": {"kind": "failed", "channel": "in_app"}},
                        {"seq": 3, "kind": "alert.new", "data": {"kind": "turn", "channel": "in_app"}}
                    ]
                });
                write_frame(&mut conn, &Response::success(poll.id, result)).unwrap();
                let Some(Frame::Request(claim)) = read_frame(&mut conn).unwrap() else {
                    panic!("expected window.alerts");
                };
                assert_eq!(claim.method, crate::app::service::ALERT_CLAIM_ACTION);
                assert_eq!(claim.params["seqs"], json!([1, 2]));
                let reply = if supports_claims {
                    Response::success(claim.id, json!({"desktop_attempted": [1]}))
                } else {
                    Response::failure(claim.id, ErrorBody::new("unknown_method", "unsupported"))
                };
                write_frame(&mut conn, &reply).unwrap();
            });

            let mut source = EventSource::Remote(path.clone(), None, None, None, 0);
            let batch = source.poll(&mut 0);
            service.join().unwrap();
            assert_eq!(batch[0]["replayed"], true);
            assert_eq!(batch[0]["desktop_attempted"] == true, supports_claims);
            assert!(batch[1]["desktop_attempted"].is_null());
            assert!(batch[2]["desktop_attempted"].is_null());
            std::fs::remove_file(path).unwrap();
        }
    }

    /// A stand-in service speaking majors `min..=max`, with the strict session.running contract
    /// from an older build.
    fn stand_in(min: u32, max: u32, other: Arc<AtomicU64>) -> (PathBuf, PathBuf) {
        let dir =
            crate::test_support::root().join(format!("hello-{min}-{max}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let path = dir.join("svc.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            let offer = seyal_protocol::version::Offer {
                min,
                max,
                features: &[],
            };
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let other = other.clone();
                std::thread::spawn(move || {
                    while let Ok(Some(Frame::Request(q))) = read_frame(&mut conn) {
                        let reply = if q.method == "core.hello" {
                            seyal_protocol::Hello::from_params(&q.params)
                                .and_then(|h| {
                                    seyal_protocol::version::negotiate(&offer, &h)
                                        .map_err(ErrorBody::from)
                                })
                                .map(|v| json!({"negotiated": v, "channel": seyal_client::channel::DIR}))
                        } else if q.method == "session.running"
                            && q.params["include_ignored"] == true
                        {
                            Err(ErrorBody::new(
                                "invalid_params",
                                "unknown parameter include_ignored",
                            ))
                        } else {
                            other.fetch_add(1, Ordering::SeqCst);
                            Ok(json!({"ok": true}))
                        };
                        let r = match reply {
                            Ok(v) => Response::success(q.id, v),
                            Err(e) => Response::failure(q.id, e),
                        };
                        if write_frame(&mut conn, &r).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (dir, path)
    }

    /// A service that speaks only a newer major, or only an older one, is refused with its typed
    /// code and the upgrade advice, and no request other than `core.hello` reaches it. One that
    /// shares a major is used.
    #[test]
    fn the_window_refuses_a_service_it_shares_no_protocol_major_with() {
        let this = seyal_protocol::version::VERSION;
        for (min, max, advice) in [
            (this + 1, this + 2, "upgrade the client"),
            (0, 0, "upgrade seyald"),
        ] {
            let other = Arc::new(AtomicU64::new(0));
            let (dir, path) = stand_in(min, max, other.clone());
            let remote = Remote::connect(path.clone(), || {}, || {});
            let e = remote.call("core.info", json!({})).unwrap_err();
            assert_eq!(e.code, "incompatible_protocol", "{e}");
            assert!(e.message.contains(advice), "{e}");
            assert_eq!(
                other.load(Ordering::SeqCst),
                0,
                "a request reached the service"
            );
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_dir(&dir);
        }
        let other = Arc::new(AtomicU64::new(0));
        let (dir, path) = stand_in(1, this + 3, other.clone());
        let remote = Remote::connect(path.clone(), || {}, || {});
        assert_eq!(remote.call("core.info", json!({})).unwrap()["ok"], true);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn an_older_service_keeps_working_but_rejects_the_optional_confirmation_query() {
        let other = Arc::new(AtomicU64::new(0));
        let (dir, path) = stand_in(1, seyal_protocol::version::VERSION, other.clone());
        let remote = Remote::connect(path.clone(), || {}, || {});
        assert_eq!(remote.call("core.info", json!({})).unwrap()["ok"], true);
        let e = remote
            .call("session.running", json!({"include_ignored":true}))
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{e}");
        assert_eq!(
            other.load(Ordering::SeqCst),
            1,
            "ordinary requests still work"
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    /// How the fake service answers `pane.new` after running it.
    #[derive(Clone, Copy)]
    enum Bad {
        Drop,
        OkWithError,
        NotJson,
        Oversized,
    }

    /// A service that counts runs of `pane.new`, then misbehaves; `Remote::call` must not send
    /// the request a second time.
    fn runs_after(how: Bad) -> u64 {
        let dir =
            crate::test_support::root().join(format!("sbk-{}-{}", std::process::id(), how as u8));
        std::fs::create_dir_all(&dir).unwrap();
        // The client refuses a socket directory open to group or others (umask 002 makes 775).
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let path = dir.join("lost.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let runs = Arc::new(AtomicU64::new(0));
        let r2 = runs.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let (Ok(mut conn), r) = (conn, r2.clone()) else {
                    continue;
                };
                std::thread::spawn(move || {
                    while let Ok(Some(Frame::Request(q))) = read_frame(&mut conn) {
                        if q.method != "pane.new" {
                            // Answers `core.hello` (the window negotiates first) and everything else.
                            let _ = write_frame(
                                &mut conn,
                                &Response::success(
                                    q.id,
                                    json!({"negotiated": 1, "channel": seyal_client::channel::DIR}),
                                ),
                            );
                            continue;
                        }
                        r.fetch_add(1, Ordering::SeqCst);
                        match how {
                            Bad::Drop => return,
                            Bad::OkWithError => {
                                let mut bad = Response::success(q.id, json!({}));
                                bad.error = Some(ErrorBody::new("x", "ok and error together"));
                                let _ = write_frame(&mut conn, &bad);
                            }
                            Bad::NotJson => {
                                let body = b"this is not json";
                                let _ = conn.write_all(&(body.len() as u32).to_be_bytes());
                                let _ = conn.write_all(body);
                            }
                            Bad::Oversized => {
                                let _ = conn.write_all(&u32::MAX.to_be_bytes());
                            }
                        }
                        return;
                    }
                });
            }
        });
        let remote = Remote::connect(path.clone(), || {}, || {});
        let e = remote.call("pane.new", json!({})).unwrap_err();
        assert_eq!(e.code, "unavailable");
        let n = runs.load(Ordering::SeqCst);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
        n
    }

    /// The window's Remote backend against a service: an oversized request is refused by the client
    /// as `too_large` (what the in-process backend answers), not as `unavailable`, nothing is sent,
    /// and the same connection still answers the next call.
    #[test]
    fn an_oversized_request_is_too_large_not_unavailable_and_the_connection_stays() {
        use seyal_protocol::limits::CONTROL_FRAME_BYTES;
        let dir = crate::test_support::root().join(format!("oversized-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let path = dir.join("svc.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let seen = Arc::new(AtomicU64::new(0));
        let counted = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let counted = counted.clone();
                std::thread::spawn(move || {
                    while let Ok(Some(Frame::Request(q))) = read_frame(&mut conn) {
                        if q.method != "core.hello" {
                            counted.fetch_add(1, Ordering::SeqCst);
                        }
                        let _ = write_frame(
                            &mut conn,
                            &Response::success(
                                q.id,
                                json!({"protocol": 1, "negotiated": 1, "channel": seyal_client::channel::DIR}),
                            ),
                        );
                    }
                });
            }
        });
        let remote = Remote::connect(path.clone(), || {}, || {});
        let big = "x".repeat(CONTROL_FRAME_BYTES);
        let e = remote
            .call("session.rename", json!({"session": "s404", "name": big}))
            .unwrap_err();
        assert_eq!(e.code, "too_large", "{e}");
        assert!(e.message.contains("frame too large"), "{e}");
        assert_eq!(
            seen.load(Ordering::SeqCst),
            0,
            "the oversized request was sent"
        );
        let info = remote.call("core.info", json!({})).unwrap();
        assert_eq!(info["protocol"], 1);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    /// A reply the client cannot read (its header is over the control limit) breaks the stream: the
    /// window drops that connection and reports `unavailable` (the request may have run), and the
    /// next call reconnects. `is_broken` keeps the request-side refusal from taking this path.
    #[test]
    fn an_unreadable_reply_drops_the_connection_and_the_next_call_reconnects() {
        use seyal_protocol::limits::CONTROL_FRAME_BYTES;
        let dir = crate::test_support::root().join(format!("badreply-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let path = dir.join("svc.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let connections = Arc::new(AtomicU64::new(0));
        let counted = connections.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                // The first connection answers with a header over the control limit; later ones
                // answer properly.
                let first = counted.fetch_add(1, Ordering::SeqCst) == 0;
                std::thread::spawn(move || {
                    while let Ok(Some(Frame::Request(q))) = read_frame(&mut conn) {
                        if first && q.method != "core.hello" {
                            let _ =
                                conn.write_all(&((CONTROL_FRAME_BYTES as u32) + 1).to_be_bytes());
                            return;
                        }
                        let _ = write_frame(
                            &mut conn,
                            &Response::success(
                                q.id,
                                json!({"protocol": 1, "negotiated": 1, "channel": seyal_client::channel::DIR}),
                            ),
                        );
                    }
                });
            }
        });
        let remote = Remote::connect(path.clone(), || {}, || {});
        let e = remote.call("core.info", json!({})).unwrap_err();
        assert_eq!(e.code, "unavailable", "{e}");
        let info = remote.call("core.info", json!({})).unwrap();
        assert_eq!(info["protocol"], 1);
        assert_eq!(
            connections.load(Ordering::SeqCst),
            2,
            "the broken stream was not replaced"
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn typing_can_complete_while_a_background_reply_is_held() {
        use std::{os::unix::net::UnixListener, sync::mpsc, thread};

        let path = crate::test_support::root().join("background.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let backend = Backend::Remote(Arc::new(Remote::connect(path, || {}, || {})));
        let (mut input, _) = listener.accept().unwrap();
        listener.set_nonblocking(true).unwrap();
        let (started, pending) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let (done, typed) = mpsc::channel();
        let deadline = Duration::from_secs(10);

        thread::scope(|scope| {
            scope.spawn(move || {
                let until = std::time::Instant::now() + deadline;
                let mut panels = loop {
                    match listener.accept() {
                        Ok((panels, _)) => break panels,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                std::time::Instant::now() < until,
                                "no background connection"
                            );
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(e) => panic!("background connection: {e}"),
                    }
                };
                // A socket accepted from a non-blocking listener is itself non-blocking on BSD
                // systems (macOS); the read below must wait for the request.
                panels.set_nonblocking(false).unwrap();
                panels.set_read_timeout(Some(deadline)).unwrap();
                answer_hello(&mut panels);
                let Some(Frame::Request(request)) = read_frame(&mut panels).unwrap() else {
                    panic!("expected a panel request");
                };
                assert_eq!(request.method, "panel.state");
                started.send(()).unwrap();
                released.recv_timeout(deadline).unwrap();
                write_frame(&mut panels, &Response::success(request.id, Value::Null)).unwrap();
            });
            scope.spawn(move || {
                input.set_read_timeout(Some(deadline)).unwrap();
                answer_hello(&mut input);
                let Some(Frame::Request(request)) = read_frame(&mut input).unwrap() else {
                    panic!("expected an input request");
                };
                assert_eq!(request.method, "session.type_text");
                assert_eq!(request.params["text"], "hello");
                write_frame(&mut input, &Response::success(request.id, Value::Null)).unwrap();
            });
            let background = backend.clone();
            let panel = scope.spawn(move || background.call_background("panel.state", json!({})));
            pending.recv_timeout(deadline).unwrap();
            scope.spawn(move || {
                let result =
                    backend.call("session.type_text", json!({"session":"s1","text":"hello"}));
                done.send(result).unwrap();
            });
            let result = typed.recv_timeout(deadline);
            release.send(()).unwrap();
            assert_eq!(result.unwrap().unwrap(), Value::Null);
            assert_eq!(panel.join().unwrap().unwrap(), Value::Null);
        });
    }

    #[test]
    fn queued_authority_changes_block_other_requests_and_lost_restrictions_fail_closed() {
        let path = crate::test_support::root().join("authority-change.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let backend = Backend::Remote(Arc::new(Remote::connect(path, || {}, || {})));
        let (mut peer, _) = listener.accept().unwrap();
        let change = backend
            .begin_connection_change("core.restrict")
            .unwrap()
            .unwrap();
        assert_eq!(
            backend
                .call_background("session.type_text", json!({}))
                .unwrap_err()
                .code,
            "busy"
        );
        assert_eq!(
            backend.call("layout.get", json!({})).unwrap_err().code,
            "busy"
        );
        std::thread::scope(|scope| {
            scope.spawn(move || {
                answer_hello(&mut peer);
                let Some(Frame::Request(request)) = read_frame(&mut peer).unwrap() else {
                    panic!("expected the restriction request");
                };
                assert_eq!(request.method, "core.restrict");
                // Lose the original connection before returning any reply.
            });
            assert!(
                change
                    .call("core.restrict", json!({"profile":"read"}))
                    .is_err()
            );
        });
        let error = backend
            .call_background("layout.get", json!({}))
            .unwrap_err();
        assert!(error.message.contains("restricted connection closed"));
    }

    #[test]
    fn a_call_whose_reply_was_lost_or_broken_is_not_sent_again() {
        for (name, how) in [
            ("connection dropped", Bad::Drop),
            ("ok reply carrying an error", Bad::OkWithError),
            ("reply that is not json", Bad::NotJson),
            ("oversized reply", Bad::Oversized),
        ] {
            assert_eq!(runs_after(how), 1, "{name}: replayed to the service");
        }
    }
}
