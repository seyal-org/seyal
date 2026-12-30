//! Local IPC server: Unix socket, owner-only, one thread per connection.

use std::{
    fs,
    os::unix::{
        fs::{FileTypeExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
};

use anyhow::{Result, bail};
use serde_json::json;

use crate::{
    access::Caller,
    access_notice::{Reason, actionable},
    limits::{self, Gauges},
    proto::{ErrorBody, Frame, FrameError, Response, write_frame},
    runtime::Runtime,
};
use seyal_protocol::{
    encode_frame,
    limits::{CONTROL_FRAME_BYTES, reply_class},
    read_frame_gated,
};

/// Longest a peer may take to finish a frame once it has started one, and to accept a reply. An
/// idle connection between requests is not timed out (subscribers wait long).
static FRAME_TIMEOUT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(15_000);

/// Sets the per-frame read and reply write timeout (tests shorten it).
pub fn set_frame_timeout(d: std::time::Duration) {
    FRAME_TIMEOUT_MS.store(
        d.as_millis().clamp(1, u64::MAX as u128) as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Largest reply body this service sends (the contract's limit; tests lower it).
static REPLY_LIMIT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(usize::MAX);

/// Sets the reply size limit (tests shorten it).
#[doc(hidden)]
pub fn set_reply_limit(bytes: usize) {
    REPLY_LIMIT.store(bytes, std::sync::atomic::Ordering::Relaxed);
}

fn reply_limit() -> usize {
    REPLY_LIMIT.load(std::sync::atomic::Ordering::Relaxed)
}

fn frame_timeout() -> std::time::Duration {
    std::time::Duration::from_millis(FRAME_TIMEOUT_MS.load(std::sync::atomic::Ordering::Relaxed))
}

/// A stream whose reads and writes share one deadline: each call is given only the time left, so a
/// peer that trickles bytes cannot hold a frame (or a reply) open past `frame_timeout`.
struct Deadline<'a> {
    conn: &'a UnixStream,
    until: std::time::Instant,
}

impl Deadline<'_> {
    fn left(&self) -> std::io::Result<std::time::Duration> {
        let left = self
            .until
            .saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            Err(std::io::Error::from(std::io::ErrorKind::TimedOut))
        } else {
            Ok(left)
        }
    }
}

impl std::io::Read for Deadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        set_timeout(self.conn.set_read_timeout(Some(self.left()?)))?;
        std::io::Read::read(&mut &*self.conn, buf)
    }
}

impl std::io::Write for Deadline<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        set_timeout(self.conn.set_write_timeout(Some(self.left()?)))?;
        std::io::Write::write(&mut &*self.conn, buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Setting a socket timeout fails with InvalidInput on macOS once the peer has closed. What the
/// peer sent before it left is still buffered and the read that follows reports the end of the
/// stream, so a frame cut short is seen as truncated (and counted) instead of as an I/O error.
fn set_timeout(r: std::io::Result<()>) -> std::io::Result<()> {
    match r {
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => Ok(()),
        other => other,
    }
}

fn is_timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    )
}

/// What a request read leaves behind: the frame, and the buffer budget it holds until dropped.
type Admitted = (Frame, Option<limits::Reserved>);

/// Waits without limit for a frame to begin (an idle subscriber is not timed out), then requires
/// the whole frame within `frame_timeout`. A request body is limited to the control budget and
/// must fit the shared byte budget before any of it is read.
fn next_frame(conn: &mut UnixStream, g: &Arc<Gauges>) -> Result<Option<Admitted>, FrameError> {
    use std::io::Read;
    set_timeout(conn.set_read_timeout(None)).map_err(FrameError::Io)?;
    let mut first = [0u8; 1];
    loop {
        match conn.read(&mut first) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(FrameError::Io(e)),
        }
    }
    let mut held = None;
    let until = std::time::Instant::now() + frame_timeout();
    let mut r = (&first[..]).chain(Deadline { conn, until });
    let frame = read_frame_gated(&mut r, CONTROL_FRAME_BYTES, |n| {
        held = Some(g.reserve(n).ok_or(FrameError::Busy)?);
        Ok(())
    })?;
    Ok(frame.map(|f| (f, held)))
}

pub use crate::socket::*;

/// Before binding `path`: a live daemon on another candidate path means two daemons would split
/// the user's state, so refuse; a stale socket file there is a leftover and is removed.
fn migrate_legacy(path: &Path, others: &[PathBuf]) -> Result<()> {
    for other in others.iter().filter(|c| c.as_path() != path) {
        if !other.exists() || check_dir(other).is_err() {
            continue;
        }
        if seyal_client::socket::check_channel_path(other).is_err()
            || !fs::symlink_metadata(other).is_ok_and(|meta| meta.file_type().is_socket())
        {
            continue;
        }
        match UnixStream::connect(other) {
            Ok(_) => bail!(
                "a seyal-core daemon is already listening on {}; stop it first to avoid two daemons for one channel",
                other.display(),
            ),
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                fs::remove_file(other)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Serves on `path`. The rival-daemon check across the per-user candidates applies only when
/// `path` is this user's default socket; an explicit other path (a test, a private instance) is
/// checked per socket path alone, so a live service elsewhere never blocks it.
pub fn serve(rt: Arc<Runtime>, path: &Path) -> Result<()> {
    let cands = candidates();
    let others = if cands.first().map(PathBuf::as_path) == Some(path) {
        cands
    } else {
        vec![]
    };
    serve_with(rt, path, &others)
}

/// The lock file that makes starting a service for `path` exclusive.
pub fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".lock");
    path.with_file_name(name)
}

/// Takes the exclusive start lock for `path`; held (by the returned file) until the process ends.
/// Two services starting at once cannot both pass the stale-socket check and bind.
fn lock_start(path: &Path) -> Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(lock_path(path))?;
    if rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_err() {
        bail!(
            "a seyal-core daemon is already listening on {} (or is starting)",
            path.display()
        );
    }
    Ok(file)
}

/// `serve_with`, then `after_bind` runs once the socket is bound and exclusively ours.
pub fn serve_after_bind(
    rt: Arc<Runtime>,
    path: &Path,
    others: &[PathBuf],
    after_bind: impl FnOnce(&Arc<Runtime>) + 'static,
) -> Result<()> {
    let rt2 = rt.clone();
    serve_inner(
        rt,
        path,
        others,
        None::<fn() -> Result<()>>,
        None,
        Some(Box::new(move || after_bind(&rt2))),
    )
}

/// `serve` with an explicit list of other socket paths to check for a rival daemon.
pub fn serve_with(rt: Arc<Runtime>, path: &Path, others: &[PathBuf]) -> Result<()> {
    serve_inner(rt, path, others, None::<fn() -> Result<()>>, None, None)
}

/// Serve as the successor of a live handoff: the predecessor still answers on `path`, so take
/// the path over instead of refusing. `bound` runs once the new socket exists and may wait for
/// the predecessor's ownership release; `after_bind` then runs before queued clients are served.
pub fn serve_takeover(
    rt: Arc<Runtime>,
    path: &Path,
    bound: impl FnOnce() -> Result<()>,
    after_bind: impl FnOnce(&Arc<Runtime>) + 'static,
) -> Result<()> {
    serve_takeover_marked(rt, path, None, bound, after_bind)
}

pub(crate) fn serve_takeover_marked(
    rt: Arc<Runtime>,
    path: &Path,
    rollback_marker: Option<&Path>,
    bound: impl FnOnce() -> Result<()>,
    after_bind: impl FnOnce(&Arc<Runtime>) + 'static,
) -> Result<()> {
    let rt2 = rt.clone();
    serve_inner(
        rt,
        path,
        &[],
        Some(bound),
        rollback_marker,
        Some(Box::new(move || after_bind(&rt2))),
    )
}

/// Bind a new, independent socket and signal readiness. Existing paths are
/// preserved, even if they are stale. Intended for embedded runtimes and tests.
pub fn serve_new(rt: Arc<Runtime>, path: &Path, bound: impl FnOnce()) -> Result<()> {
    serve_new_with(rt, path, limits::global(), bound)
}

/// [`serve_new`] with its own budgets and counters (a test, or an instance with other limits).
pub fn serve_new_with(
    rt: Arc<Runtime>,
    path: &Path,
    gauges: Arc<Gauges>,
    bound: impl FnOnce(),
) -> Result<()> {
    check_dir(path)?;
    let listener = bind_private(path, false, None)?;
    bound();
    serve_listener_with(rt, listener, gauges)
}

/// Binds `path` so that it appears all at once, already owner-only and listening: bound under a
/// temporary name, restricted to 0600, then renamed into place. A client that finds the path can
/// always connect (no window between bind and listen) and never sees a socket with looser
/// permissions. A path too long for the temporary name falls back to binding in place.
///
/// With `replace` (a live handoff successor) the rename swaps the new socket over the
/// predecessor's, so the path always names a listener and a failed bind leaves the old one alone;
/// a path too long for the temporary name is refused rather than bound in place.
/// Without it, an existing path (even a stale socket) is never replaced silently.
fn bind_private(
    path: &Path,
    replace: bool,
    rollback_marker: Option<&Path>,
) -> Result<UnixListener> {
    if !replace && fs::symlink_metadata(path).is_ok() {
        return Err(std::io::Error::from(std::io::ErrorKind::AddrInUse).into());
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}", std::process::id()));
    let tmp = path.with_file_name(name);
    let _ = fs::remove_file(&tmp);
    let listener = match UnixListener::bind(&tmp) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
            if replace {
                // Binding in place would first have to remove the predecessor's socket.
                bail!(
                    "{} is too long to take over beside the running daemon",
                    path.display()
                );
            }
            let l = UnixListener::bind(path)?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            return Ok(l);
        }
        Err(e) => return Err(e.into()),
    };
    let placed = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).and_then(|()| {
        if let Some(marker) = rollback_marker {
            // Identify which socket the incumbent may replace on rollback before we swap it in.
            fs::hard_link(&tmp, marker)?;
        }
        fs::rename(&tmp, path)
    });
    if let Err(e) = placed {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(listener)
}

fn serve_inner(
    rt: Arc<Runtime>,
    path: &Path,
    others: &[PathBuf],
    takeover: Option<impl FnOnce() -> Result<()>>,
    rollback_marker: Option<&Path>,
    after_bind: Option<Box<dyn FnOnce() + 'static>>,
) -> Result<()> {
    seyal_client::socket::check_channel_path(path)?;
    if let Some(dir) = path.parent() {
        // Lock down only a directory we create; never chmod a shared one such as /tmp.
        if !dir.exists() {
            fs::create_dir_all(dir)?;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    check_dir(path)?;
    // Held until the process ends; a takeover starts beside a live predecessor, so it does not.
    let _start_lock = if takeover.is_none() {
        Some(lock_start(path)?)
    } else {
        None
    };
    migrate_legacy(path, others)?;
    // A takeover leaves the predecessor's socket in place until `bind_private` swaps it.
    let mut interrupted = false;
    if takeover.is_none()
        && let Ok(meta) = fs::symlink_metadata(path)
    {
        if meta.file_type().is_symlink() {
            // Remove only the alias in our own directory. Do not open or change its target.
            fs::remove_file(path)?;
        } else {
            if !meta.file_type().is_socket() {
                bail!(
                    "refusing to replace a non-socket path at {}",
                    path.display()
                );
            }
            match UnixStream::connect(path) {
                Ok(_) => bail!(
                    "a seyal-core daemon is already listening on {}",
                    path.display()
                ),
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {}
                Err(error) => return Err(error.into()),
            }
            // Only count a stale socket created on this boot as an interrupted service.
            if let Ok(modified) = meta.modified()
                && let Some(boot) = crate::platform::process::boot_time()
            {
                interrupted = modified >= boot;
            }
            fs::remove_file(path)?;
        }
    }
    let listener = bind_private(path, takeover.is_some(), rollback_marker)?;
    if let Some(bound) = takeover {
        bound()?;
    }
    if let Some(after) = after_bind {
        // Clients that connect meanwhile wait in the listen queue.
        rt.st
            .service_interruption
            .store(interrupted, std::sync::atomic::Ordering::Relaxed);
        after();
    }
    serve_listener(rt, listener)
}

fn serve_listener(rt: Arc<Runtime>, listener: UnixListener) -> Result<()> {
    serve_listener_with(rt, listener, limits::global())
}

/// Tells a peer it was refused, once, without waiting for it: the error is a few bytes into an
/// empty socket buffer.
fn refuse(mut conn: UnixStream, error: ErrorBody) {
    let _ = conn.set_write_timeout(Some(std::time::Duration::from_millis(100)));
    let _ = write_frame(&mut conn, &Response::failure(0, error));
}

/// Where connections come from. The service loop is generic over it, so a test can supply the
/// failures a real listener only shows under resource exhaustion (EMFILE, aborted handshakes, a
/// thread that cannot be created) without exhausting anything; for a `UnixListener` the generic
/// code compiles to the plain accept loop.
#[doc(hidden)]
pub trait Accept {
    /// The next connection; `Ok(None)` ends the loop (a listener never returns it).
    fn accept(&self) -> std::io::Result<Option<UnixStream>>;
    /// True when the connection thread for this connection must be treated as not creatable.
    fn fail_spawn(&self) -> bool {
        false
    }
}

impl Accept for UnixListener {
    fn accept(&self) -> std::io::Result<Option<UnixStream>> {
        UnixListener::accept(self).map(|(c, _)| Some(c))
    }
}

/// The longest pause after failed accepts in a row (it doubles from 1 ms): descriptor or memory
/// exhaustion leaves the connection in the queue, so retrying at once would spin a core.
const ACCEPT_BACKOFF_MAX: std::time::Duration = std::time::Duration::from_millis(100);

fn serve_listener_with(
    rt: Arc<Runtime>,
    listener: UnixListener,
    gauges: Arc<Gauges>,
) -> Result<()> {
    serve_accepting(rt, &listener, gauges)
}

/// The service loop over any source of connections (see [`Accept`]). Returns when the source
/// ends; connections already running finish on their own threads.
#[doc(hidden)]
pub fn serve_accepting<A: Accept>(rt: Arc<Runtime>, source: &A, gauges: Arc<Gauges>) -> Result<()> {
    let mut failures = 0u32;
    loop {
        let conn = match source.accept() {
            Ok(Some(conn)) => conn,
            Ok(None) => return Ok(()),
            // A peer that left before we accepted it costs nothing and is not pressure.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => {
                gauges
                    .accept_errors
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let pause =
                    std::time::Duration::from_millis(1 << failures.min(7)).min(ACCEPT_BACKOFF_MAX);
                failures = failures.saturating_add(1);
                thread::sleep(pause);
                continue;
            }
        };
        failures = 0;
        if !same_user(&conn) {
            continue;
        }
        // Over the cap: say so and drop the connection instead of growing threads.
        let (conns, waits) = rt.limit_overrides();
        gauges.set_caps(conns, waits);
        let Some(permit) = gauges.open_connection() else {
            refuse(
                conn,
                ErrorBody::new(
                    "busy",
                    format!(
                        "the service holds {} connections already",
                        gauges.max_connections()
                    ),
                ),
            );
            continue;
        };
        // The connection waits in a shared slot: the thread takes it, and if the thread cannot be
        // created it is still here to be told "busy" (no descriptor is duplicated for this). The
        // closure owns the permit, so a failed spawn drops (releases) it.
        let slot = Arc::new(Mutex::new(Some(conn)));
        let (rt, gauges, taken) = (rt.clone(), gauges.clone(), slot.clone());
        let job = move || {
            let Some(conn) = taken.lock().unwrap_or_else(|e| e.into_inner()).take() else {
                return;
            };
            // A panic here ends this connection only (SEC-011).
            let rt2 = rt.clone();
            crate::runtime::state::contain(&rt2, "connection", || {
                let _ = handle(rt, conn, gauges);
            });
            drop(permit);
        };
        let started = if source.fail_spawn() {
            Err(std::io::Error::from(std::io::ErrorKind::WouldBlock))
        } else {
            thread::Builder::new()
                .name("seyal-conn".into())
                .spawn(job)
                .map(drop)
        };
        if started.is_err()
            && let Some(c) = slot.lock().unwrap_or_else(|e| e.into_inner()).take()
        {
            refuse(
                c,
                ErrorBody::new(
                    "busy",
                    "the service cannot start another connection thread".to_string(),
                ),
            );
        }
    }
}

/// What a connection may do (`core.auth`/`core.restrict` only narrow it), plus its identity.
struct Access {
    caller: Caller,
    /// The token this connection authenticated with; rechecked on every request.
    token: Option<String>,
    /// Holds the `mcp` profile on the strength of the `mcp.grant` opt-in (no token): rechecked on
    /// every request, so turning the opt-in off cuts it off at its next call.
    mcp_opt_in: bool,
    client: String,
    /// Set when the peer program runs inside a pane or a managed job (see `pane_peer`): its grant
    /// can never exceed what that place allows, whatever it presents.
    origin: Option<crate::pane_peer::Origin>,
}

/// What a connection from inside `origin` starts with: a pane token's scopes on that pane's
/// session (and pane), or a job's read.
fn capped_caller(origin: &crate::pane_peer::Origin) -> Caller {
    let mut caller = Caller::full();
    caller.scopes = origin.scopes();
    match origin {
        crate::pane_peer::Origin::Pane { session, pane } => {
            caller.sessions = Some(vec![session.clone()]);
            caller.panes = pane.as_ref().map(|p| vec![p.clone()]);
            caller.hosts = Some(vec![]);
        }
        // Could not be placed (the peer already left, or the process table could not be read):
        // read only, and bounded to no target so it cannot read sessions it was never shown to
        // belong to — it reaches only the open/untargeted actions. A real token still resets it.
        crate::pane_peer::Origin::Unplaced => {
            caller.sessions = Some(vec![]);
            caller.panes = Some(vec![]);
            caller.hosts = Some(vec![]);
        }
        crate::pane_peer::Origin::Job => {}
    }
    caller
}

const DENIAL_RECOVERY: &str =
    "Run the command from a terminal outside Seyal, or make the change in the Seyal window.";
const PANE_TOOL_HINT: &str =
    "A tool started in a pane should keep the pane's environment, including SEYAL_PANE_TOKEN.";

fn strings(v: &serde_json::Value) -> Option<Vec<String>> {
    v.as_array().map(|a| {
        a.iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect()
    })
}

fn failure(id: u64, code: &str, message: String) -> Response {
    Response {
        id,
        ok: false,
        result: json!(null),
        error: Some(ErrorBody {
            code: code.into(),
            message,
        }),
    }
}

pub use crate::peer::{peer_allowed, peer_uid_of, rejected_peers};

fn same_user(conn: &UnixStream) -> bool {
    let ok = peer_allowed(peer_uid_of(conn), crate::platform::sys::uid());
    if !ok {
        crate::peer::note_rejected();
    }
    ok
}

fn handle(rt: Arc<Runtime>, mut conn: UnixStream, g: Arc<Gauges>) -> std::io::Result<()> {
    static CLIENTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = format!(
        "c{}",
        CLIENTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    );
    rt.st.conns.open(crate::persistence::conn::Conn {
        id: id.clone(),
        since_ms: crate::platform::now_ms(),
        peer_uid: peer_uid_of(&conn),
        scopes: crate::access::ALL_SCOPES
            .iter()
            .map(|s| s.to_string())
            .collect(),
        ..Default::default()
    });
    let r = handle_inner(&rt, &mut conn, id.clone(), &g);
    // Whatever the peer left half-uploaded goes with it.
    crate::bulk::drop_owner(&rt, &id);
    // A window that ends while showing a tab must not mute that tab's alerts for good (#536).
    crate::events::alerts::forget_connection(&rt, &id);
    let why = match &r {
        Ok(()) => "client closed".to_string(),
        Err(e) => format!("io: {:?}", e.kind()),
    };
    rt.st.conns.close(&id, &why, crate::platform::now_ms());
    r
}

fn handle_inner(
    rt: &Arc<Runtime>,
    conn: &mut UnixStream,
    client: String,
    g: &Arc<Gauges>,
) -> std::io::Result<()> {
    // A connection starts with every scope (same-user socket) and can only narrow itself.
    let peer_pid = crate::peer::peer_pid_of(conn);
    let socket_peer = peer_pid.and_then(|pid| {
        crate::platform::process::start_identity(pid)
            .map(|start| crate::runtime::state::SocketPeer { pid, start })
    });
    let origin = crate::pane_peer::classify(rt, peer_pid);
    let mut acc = Access {
        caller: origin.as_ref().map_or_else(Caller::full, capped_caller),
        token: None,
        mcp_opt_in: false,
        client,
        origin,
    };
    let pane_origin = matches!(&acc.origin, Some(crate::pane_peer::Origin::Pane { .. }));
    loop {
        let (frame, held) = match next_frame(conn, g) {
            Ok(Some(f)) => f,
            Ok(None) => return Ok(()),
            Err(FrameError::Io(e)) => {
                if is_timeout(&e) {
                    g.frame_timeouts
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                return Err(e);
            }
            Err(e) => {
                let counter = match &e {
                    FrameError::TooLarge { .. } => Some(&g.frames_too_large),
                    FrameError::Truncated => Some(&g.frames_truncated),
                    FrameError::Malformed(_) => Some(&g.frames_malformed),
                    _ => None,
                };
                if let Some(c) = counter {
                    c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                // Garbage, truncation, oversize or no budget: say so once (id 0: no request could
                // be read), then close. The body was never read, so the stream cannot go on.
                let until = std::time::Instant::now() + frame_timeout();
                let _ = write_frame(
                    &mut Deadline { conn, until },
                    &Response::failure(0, e.refusal()),
                );
                return Ok(());
            }
        };
        let Frame::Request(req) = frame else { continue };
        let is_hello = req.method == "core.hello";
        let method_name = req.method.clone();
        let wants_notice = req.params["notice_for"].as_str().is_some_and(actionable);
        let mut access_notice = None;
        // One request at a time per connection; this is the slot all connections share.
        let slot = g.slot(limits::waits(&req.method, &req.params));
        let ended = ended_grant(rt, &acc);
        // An observing wait (`limits::CANCELLED_WITH_CALLER`) is cancelled when its caller leaves
        // (closes the socket) or its grant ends (a token is revoked or expires, the MCP opt-in is
        // turned off): it ends within
        // `lifecycle::WAIT_SLICE`, releasing the slot, the thread and the byte budget. Anything
        // that changes something (remote and host calls, scripts) runs on regardless.
        let waited = slot.is_some() && limits::ends_with_caller(&req.method);
        let probe = waited
            .then(|| gone_probe(rt, conn, acc.caller.grant().map(String::from)))
            .flatten();
        let resp = if let Some((grant, why)) = ended {
            if actionable(&method_name) {
                access_notice = Some(match why {
                    OPT_IN_OFF => Reason::SharedMcpOff,
                    _ if pane_origin => Reason::PaneCredential,
                    _ if acc.token.is_some() => Reason::ConnectionCredential,
                    _ => Reason::OutsideGrant,
                });
            }
            rt.stop_work_of(&[grant]);
            failure(req.id, "auth_failed", why.into())
        } else if slot.is_none() {
            failure(
                req.id,
                "busy",
                "the service is serving as many requests as it allows; retry".into(),
            )
        // A bound connection may always discard its own authority. This operation only
        // intersects scopes and targets and cannot restore the shared opt-in grant. Stale
        // tokens have already been rejected above.
        } else if (req.method != "core.restrict" || acc.token.is_none())
            && let Err(e) = rt.gate(&acc.caller, &req.method, &req.params)
        {
            if e.code == "denied"
                && actionable(&method_name)
                && (pane_origin || acc.token.is_some() || acc.mcp_opt_in)
            {
                access_notice = Some(if pane_origin && acc.token.is_none() {
                    Reason::PaneCredential
                } else {
                    Reason::OutsideGrant
                });
            }
            failure(req.id, &e.code, e.message)
        } else if req.method == "events.poll" {
            // Wire form: an object with gap detection (the in-process call returns the bare list).
            let polled = within(probe, || {
                crate::events::poll::poll_as(rt, &req.params, &acc.caller)
            });
            match polled {
                Ok(result) => Response {
                    id: req.id,
                    ok: true,
                    result,
                    error: None,
                },
                Err(ErrorBody { code, message }) => failure(req.id, &code, message),
            }
        } else if req.method == "core.restrict" {
            // A profile (F09) narrows to its scopes and resolved actions; an untokened `mcp`
            // adapter holds it only while `mcp.grant` is on, else it holds nothing.
            let profile = req.params["profile"].as_str();
            let mut refused = None;
            let opt_in = rt.mcp_opt_in();
            if let Some(name) = profile {
                match crate::profiles::find(name) {
                    None => {
                        refused = Some(("invalid_params".to_string(), format!("no profile {name}")))
                    }
                    Some(_) if name == "mcp" && acc.token.is_none() && opt_in.is_none() => {
                        if wants_notice {
                            access_notice = Some(if pane_origin {
                                Reason::PaneCredential
                            } else {
                                Reason::SharedMcpOff
                            });
                        }
                        refused = Some((
                            "denied".to_string(),
                            "the mcp profile is off (mcp.grant false): nothing is granted until a person turns it on (Settings > Agents, or seyalctl) or issues a token with profile mcp; the adapter re-checks on its next call, no restart needed".to_string(),
                        ));
                    }
                    Some(p) => {
                        p.narrow(&mut acc.caller);
                        // Sticky: restricting further (to another profile) must not escape the
                        // cut-off. The marker also travels into anything this caller stores.
                        if name == "mcp" && acc.token.is_none() {
                            acc.mcp_opt_in = true;
                            acc.caller.token = opt_in;
                        }
                    }
                }
            }
            if let Some(l) = strings(&req.params["actions"]) {
                acc.caller.actions = Some(match acc.caller.actions.take() {
                    Some(prev) => prev.into_iter().filter(|a| l.contains(a)).collect(),
                    None => l,
                });
            }
            // Only ever set: what a person alone may do is given up, not taken back.
            if refused.is_none()
                && !req.params["grant"].is_null()
                && let Err(e) =
                    crate::remote::grants::mark(rt, &mut acc.caller, &req.params["grant"])
            {
                refused = Some((e.code, e.message));
            }
            if refused.is_some() {
                // Fail closed: a refused grant leaves the connection with no scope at all.
                acc.caller.scopes.clear();
                acc.caller.actions = Some(vec![]);
            }
            // Naming neither scopes, targets nor a profile drops every scope (fail closed).
            let want = strings(&req.params["scopes"]);
            if want.is_some() || (req.params["target"].is_null() && profile.is_none()) {
                let want = want.unwrap_or_default();
                acc.caller.scopes.retain(|s| want.contains(s));
            }
            let target = &req.params["target"];
            if let Some(l) = strings(&target["sessions"]) {
                Caller::narrow(&mut acc.caller.sessions, l);
            }
            if let Some(l) = strings(&target["panes"]) {
                Caller::narrow(&mut acc.caller.panes, l);
            }
            if let Some(l) = strings(&target["hosts"]) {
                Caller::narrow(&mut acc.caller.hosts, l);
            }
            if let Some(l) = strings(&target["kube_contexts"]) {
                Caller::narrow(&mut acc.caller.kube_contexts, l);
            }
            match refused {
                Some((code, message)) => failure(req.id, &code, message),
                None => Response {
                    id: req.id,
                    ok: true,
                    result: json!({"scopes": acc.caller.scopes, "actions": acc.caller.actions, "target": {"sessions": acc.caller.sessions, "panes": acc.caller.panes, "hosts": acc.caller.hosts}, "grant": crate::remote::grants::marked(&acc.caller)}),
                    error: None,
                },
            }
        } else if req.method == "core.auth" && acc.token.is_some() {
            // One grant per connection: a second would replace the identity that revocation and
            // expiry are checked against, leaving the first grant's revoke without effect.
            failure(
                req.id,
                "denied",
                "this connection is already bound to a token; open a new connection to present another".into(),
            )
        } else if req.method == "core.auth" {
            // Bind this connection to a token's grant. Only ever narrows.
            'bind: {
                match rt.call("core.auth", req.params) {
                    Ok(v) => {
                        // A valid token is the grant, from anywhere: inside a pane it replaces the
                        // cap that applies to a client with no token, and its scopes are exactly
                        // what it was issued with (a token never carries `approve`; dropped here
                        // as well so the cap holds even if one ever did).
                        // A pane's own session token, or one of a spawn ancestor, is the only pane
                        // credential a program in a pane may present (ARC-03): a sibling's or an
                        // unrelated pane's is refused. Tokens a person issued carry another subject.
                        if let Some(crate::pane_peer::Origin::Pane { session, .. }) = &acc.origin
                            && let Some(owner) = v["subject"]
                                .as_str()
                                .and_then(|s| s.strip_prefix(crate::pane_env::SUBJECT))
                            && owner != session
                            && !rt
                                .pane_tree
                                .locked()
                                .ancestors_of(session)
                                .iter()
                                .any(|a| a == owner)
                        {
                            access_notice = Some(Reason::PaneCredential);
                            break 'bind failure(
                                req.id,
                                "denied",
                                "this token belongs to another pane's session, not this pane or one that started it".into(),
                            );
                        }
                        // The token replaces the pane's cap only on a connection that still holds
                        // exactly that cap; one that already narrowed itself (`core.restrict`) is
                        // intersected with the token and never reset to full (SEC-06).
                        if let Some(o) = &acc.origin
                            && acc.caller == capped_caller(o)
                        {
                            acc.caller = Caller::full();
                        }
                        acc.caller.bind(&v);
                        if acc.origin.is_some() {
                            acc.caller.scopes.retain(|s| s != "approve");
                        }
                        acc.token = v["token_id"].as_str().map(String::from);
                        // A token is now the grant: the opt-in no longer is.
                        acc.mcp_opt_in = false;
                        Response {
                            id: req.id,
                            ok: true,
                            result: json!({"scopes": acc.caller.scopes, "sessions": acc.caller.sessions, "panes": acc.caller.panes, "hosts": acc.caller.hosts, "kube_contexts": acc.caller.kube_contexts, "families": acc.caller.families, "actions": acc.caller.actions, "profile": v["profile"], "token_id": v["token_id"], "expires": v["expires"]}),
                            error: None,
                        }
                    }
                    Err(ErrorBody { code, message }) => {
                        if code == "auth_failed" {
                            access_notice = Some(if pane_origin {
                                Reason::PaneCredential
                            } else {
                                Reason::ConnectionCredential
                            });
                        }
                        failure(req.id, &code, message)
                    }
                }
            }
        } else {
            let ctx = json!({"client": acc.client, "origin": "socket", "token": acc.token});
            let (method, params) = (req.method.clone(), req.params);
            let caller = Some(acc.caller.clone());
            // One request's panic becomes an error reply; the daemon and this connection go on.
            let out = within(probe, || {
                crate::runtime::state::contain(rt, &format!("action {method}"), || {
                    crate::access::with_caller(caller, || {
                        crate::runtime::state::with_socket_peer(socket_peer, || {
                            crate::runtime::state::with_ctx(ctx, || rt.call(&method, params))
                        })
                    })
                })
            });
            match out {
                Some(Ok(result)) => Response {
                    id: req.id,
                    ok: true,
                    result,
                    error: None,
                },
                Some(Err(ErrorBody { code, message })) => failure(req.id, &code, message),
                None => failure(
                    req.id,
                    "internal",
                    format!("{method} failed internally; the daemon is running (see core.health)"),
                ),
            }
        };
        let mut resp = resp;
        if acc.origin.is_some()
            && let Some(error) = resp.error.as_mut()
            && error.code == "denied"
        {
            let reason = error.message.trim_end_matches('.');
            error.message = format!("{reason}. {DENIAL_RECOVERY}");
            if pane_origin && acc.token.is_none() {
                error.message.push(' ');
                error.message.push_str(PANE_TOOL_HINT);
            }
        }
        // A wait during which the grant ended answers as that, never as a result.
        let resp = match waited.then(|| ended_grant(rt, &acc)).flatten() {
            Some((grant, why)) => {
                rt.stop_work_of(&[grant]);
                failure(resp.id, "auth_failed", why.into())
            }
            None => resp,
        };
        // Counts and the current reach only: never what was asked or answered.
        let (scopes, targets) = (
            acc.caller.scopes.clone(),
            [
                acc.caller.sessions.as_ref().map_or(0, Vec::len),
                acc.caller.panes.as_ref().map_or(0, Vec::len),
                acc.caller.hosts.as_ref().map_or(0, Vec::len),
            ],
        );
        let (ok, code) = (resp.ok, resp.error.as_ref().map(|e| e.code.clone()));
        let subject = acc.token.as_deref().and_then(|t| rt.token_subject(t));
        rt.st.conns.update(&acc.client, |c| {
            c.calls += 1;
            c.last_call_ms = crate::platform::now_ms();
            if !ok {
                c.errors += 1;
                if matches!(code.as_deref(), Some("denied" | "auth_failed")) {
                    c.denied += 1;
                }
            }
            c.scopes = scopes;
            c.targets = targets;
            if subject.is_some() {
                c.token_subject = subject;
            }
        });
        // The request is done: its slot and buffer budget go back before the reply is written,
        // so a peer that will not read cannot hold either.
        drop((slot, held));
        if let Some(reason) = access_notice {
            reason.emit(rt);
        }
        let negotiation_failed = is_hello && !resp.ok;
        send_reply(g, conn, resp, &method_name)?;
        // A failed negotiation ends the connection: the peer must not go on as if it had agreed
        // on a version. (A client that never says hello is served as the current major, so this
        // is a courtesy to a well-behaved client, not enforcement.)
        if negotiation_failed {
            return Ok(());
        }
    }
}

const OPT_IN_RENEWED: &str = "mcp.grant was turned off and on again since this connection got the mcp profile, so it no longer holds it; the adapter asks again on its next call";
const OPT_IN_OFF: &str = "the mcp profile is off (mcp.grant is now false), so this connection no longer holds it; a person can turn it on in Settings > Agents or with seyalctl, and the adapter re-checks on its next call";

/// Whether `e` says that the opt-in a connection held has ended, so that only a new connection can
/// hold the next one. The code alone does not say it: a remote login that fails has the same.
pub(crate) fn opt_in_ended(e: &crate::proto::ErrorBody) -> bool {
    e.code == "auth_failed" && [OPT_IN_RENEWED, OPT_IN_OFF].contains(&e.message.as_str())
}

/// The grant this connection acts under (its token, or the opt-in that gave it the mcp profile),
/// when it has ended, and what to tell the client. An opt-in turned off and on again is a new one,
/// which this connection has not asked for.
fn ended_grant(rt: &Runtime, acc: &Access) -> Option<(String, &'static str)> {
    let grant = acc
        .caller
        .grant()
        .filter(|t| !rt.grant_alive(t))?
        .to_string();
    let why = if !acc.mcp_opt_in {
        "token expired or revoked; this connection is closed to further requests"
    } else if rt.mcp_grant_enabled() {
        OPT_IN_RENEWED
    } else {
        OPT_IN_OFF
    };
    Some((grant, why))
}

/// The "caller is gone" check of one waiting request: its connection has closed, or the grant it
/// acts under has ended. `None` when the stream cannot be duplicated (the wait then ends on its
/// own).
fn gone_probe(
    rt: &Arc<Runtime>,
    conn: &UnixStream,
    grant: Option<String>,
) -> Option<impl Fn() -> bool + 'static> {
    let conn = conn.try_clone().ok()?;
    let rt = Arc::clone(rt);
    Some(move || {
        crate::peer::peer_gone(&conn) || grant.as_deref().is_some_and(|g| !rt.grant_alive(g))
    })
}

/// Runs `f` under `probe` when there is one.
fn within<T>(probe: Option<impl Fn() -> bool + 'static>, f: impl FnOnce() -> T) -> T {
    match probe {
        Some(p) => crate::runtime::lifecycle::with_gone_probe(p, f),
        None => f(),
    }
}

/// Writes `resp` within the reply budget of `method`'s class and the frame deadline. A reply over
/// its class is replaced by a typed `too_large` error; one that finds the shared byte budget used
/// up by a typed `busy`. Either way the connection goes on.
fn send_reply(
    g: &Arc<Gauges>,
    conn: &UnixStream,
    resp: Response,
    method: &str,
) -> std::io::Result<()> {
    use std::sync::atomic::Ordering::Relaxed;
    let limit = reply_class(method).limit().min(reply_limit());
    let wire = match encode_frame(&resp, limit) {
        Ok(w) => w,
        Err(e) if FrameError::is_too_large(&e) => {
            g.replies_too_large.fetch_add(1, Relaxed);
            encode_frame(
                &failure(
                    resp.id,
                    "too_large",
                    format!("the reply to {method} exceeds the {limit} byte frame limit"),
                ),
                CONTROL_FRAME_BYTES,
            )?
        }
        Err(e) => return Err(e),
    };
    // The parsed result is released once it is encoded: while a slow reader holds the connection
    // only the encoded bytes remain, and those are what the shared budget counts.
    let id = resp.id;
    drop(resp);
    let _held;
    let wire = match g.reserve(wire.len()) {
        Some(r) => {
            _held = r;
            wire
        }
        None => encode_frame(
            &failure(id, "busy", "no buffer budget for this reply; retry".into()),
            CONTROL_FRAME_BYTES,
        )?,
    };
    let until = std::time::Instant::now() + frame_timeout();
    let mut out = Deadline { conn, until };
    let sent = std::io::Write::write_all(&mut out, &wire);
    if let Err(e) = &sent
        && is_timeout(e)
    {
        g.write_timeouts.fetch_add(1, Relaxed);
    }
    sent
}

#[cfg(test)]
mod capped_tests {
    use super::capped_caller;
    use crate::pane_peer::Origin;

    /// An unplaced client is read-only and bounded to no target, so it cannot read sessions it was
    /// never shown to belong to; a placed pane is bounded to its own session.
    #[test]
    fn an_unplaced_client_reaches_no_session_and_a_job_is_unbounded_read() {
        let unplaced = capped_caller(&Origin::Unplaced);
        assert_eq!(unplaced.scopes, ["read"]);
        assert_eq!(unplaced.sessions.as_deref(), Some(&[][..]));
        assert_eq!(unplaced.panes.as_deref(), Some(&[][..]));
        assert!(
            unplaced.restricted(),
            "an unplaced client must be target-restricted, not reach every session"
        );
        // It cannot read an arbitrary session.
        assert!(
            unplaced
                .authorize(
                    "session.read",
                    "read",
                    &serde_json::json!({"session": "s1"})
                )
                .is_err()
        );
        let pane = capped_caller(&Origin::Pane {
            session: "s1".into(),
            pane: Some("p1".into()),
        });
        assert_eq!(pane.sessions.as_deref(), Some(&["s1".to_string()][..]));
    }
}
