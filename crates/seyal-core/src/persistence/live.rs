//! Live daemon handoff (STATE-009/025, ADR-0004): the running daemon passes each terminal master
//! descriptor to a successor process over a private socket with SCM_RIGHTS. The children never
//! notice: same pids, same controlling terminals. The successor redraws each screen from a VT
//! replay and takes over the public socket. The old daemon pauses terminal I/O before capture and
//! resumes it on failure before socket takeover. The successor waits for release before it reads.
//!
//! The handoff carries visible screens and bracketed paste mode. It cannot preserve all terminal
//! modes or scrollback. Adopted child exit codes are unknown. Running jobs prevent handoff.

use crate::sync::LockExt;
use std::{
    io::{IoSlice, IoSliceMut, Read, Write},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::{
            fs::MetadataExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    engine::{api::Screen, vt::history},
    proto::ErrorBody,
    runtime::state::SessMeta,
    runtime::{CallResult, Runtime, err},
};

#[path = "live_socket.rs"]
mod socket_rollback;
use crate::managed_service as managed;
use socket_rollback::SocketRollback;

const SCHEMA: &str = "seyal.handoff.live/5";
const MAX_FDS: usize = 200;
const MAX_MSG: usize = 16 << 20;
const STEP: Duration = Duration::from_secs(15);

static SOCKET: OnceLock<PathBuf> = OnceLock::new();

/// A compatibility-checked handoff frame held before the successor claims shared state.
pub struct PendingAdoption {
    conn: UnixStream,
    msg: Value,
    fds: Vec<OwnedFd>,
}

impl PendingAdoption {
    pub(crate) fn rollback_marker(&self, public: &Path) -> std::io::Result<Option<PathBuf>> {
        self.msg
            .get("socket_rollback")
            .map(|value| {
                let name = value
                    .as_str()
                    .ok_or_else(|| std::io::Error::other("invalid handoff rollback directory"))?;
                socket_rollback::marker(public, name)
            })
            .transpose()
    }
}

struct SessionFence {
    prepared: Vec<Arc<crate::session::Session>>,
    committed: bool,
}

impl SessionFence {
    fn new() -> Self {
        Self {
            prepared: Vec::new(),
            committed: false,
        }
    }

    fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for SessionFence {
    fn drop(&mut self) {
        if !self.committed {
            for session in &self.prepared {
                session.resume_handoff();
            }
        }
    }
}

/// Records the public socket a successor must take over (set once by seyald).
pub fn set_socket(path: &Path) {
    let _ = SOCKET.set(path.to_path_buf());
}

/// VT text that redraws `s` on a blank terminal of the same size.
pub fn replay(s: &Screen) -> String {
    history::replay_screen(s, false, |_, _| None)
}

fn send_with_fds(
    mut sock: &UnixStream,
    data: &[u8],
    fds: &[BorrowedFd<'_>],
) -> std::io::Result<()> {
    if fds.is_empty() {
        return sock.write_all(data);
    }
    use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
    let mut space = vec![MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(fds.len()))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !control.push(SendAncillaryMessage::ScmRights(fds)) {
        return Err(std::io::Error::other(
            "descriptors do not fit the control buffer",
        ));
    }
    let n = sendmsg(
        sock,
        &[IoSlice::new(data)],
        &mut control,
        SendFlags::empty(),
    )?;
    if n != data.len() {
        return Err(std::io::Error::other("short sendmsg"));
    }
    Ok(())
}

fn recv_with_fds(sock: &UnixStream, buf: &mut [u8]) -> std::io::Result<(usize, Vec<OwnedFd>)> {
    use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, recvmsg};
    let mut space = vec![MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(MAX_FDS))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    // Linux closes the received descriptors on exec atomically; elsewhere the `fcntl_setfd`
    // below does it a moment later (a fork in between could inherit one).
    #[cfg(target_os = "linux")]
    let recv_flags = RecvFlags::CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let recv_flags = RecvFlags::empty();
    let got = recvmsg(sock, &mut [IoSliceMut::new(buf)], &mut control, recv_flags)?;
    let mut fds = vec![];
    // Every SCM_RIGHTS descriptor the kernel installed arrives as an `OwnedFd`, so each is closed
    // on every path.
    for message in control.drain() {
        if let RecvAncillaryMessage::ScmRights(received) = message {
            for fd in received {
                let _ = rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC);
                fds.push(fd);
            }
        }
    }
    if got.flags.contains(ReturnFlags::CTRUNC) {
        return Err(std::io::Error::other("descriptors were truncated"));
    }
    Ok((got.bytes, fds))
}

fn write_msg(s: &mut UnixStream, v: &Value) -> std::io::Result<()> {
    let b = serde_json::to_vec(v)?;
    s.write_all(&(b.len() as u32).to_be_bytes())?;
    s.write_all(&b)
}

fn read_body(s: &mut UnixStream, len: usize) -> std::io::Result<Value> {
    if len > MAX_MSG {
        return Err(std::io::Error::other("handoff message too large"));
    }
    let mut b = vec![0u8; len];
    s.read_exact(&mut b)?;
    serde_json::from_slice(&b).map_err(std::io::Error::other)
}

fn read_msg(s: &mut UnixStream) -> std::io::Result<Value> {
    let mut h = [0u8; 4];
    s.read_exact(&mut h)?;
    read_body(s, u32::from_be_bytes(h) as usize)
}

fn bad(m: impl Into<String>) -> ErrorBody {
    err("handoff_failed", m)
}

/// Checks the successor binary: absolute, a regular file we own, executable, not writable by
/// group or others.
fn check_exe(p: &Path) -> Result<(), ErrorBody> {
    let m = std::fs::metadata(p).map_err(|e| bad(format!("{}: {e}", p.display())))?;
    let me = crate::platform::sys::uid();
    if !p.is_absolute()
        || !m.is_file()
        || m.uid() != me
        || m.mode() & 0o022 != 0
        || m.mode() & 0o100 == 0
    {
        return Err(bad(
            "successor must be an absolute path to an executable file you own that others cannot write",
        ));
    }
    Ok(())
}

/// Old daemon: hand every live session to a freshly started successor.
pub fn start(rt: &Arc<Runtime>, exe: Option<PathBuf>) -> CallResult {
    // Hold the current request as the sole admitted unit while fresh requests are refused. This
    // keeps the snapshot and state-lock transfer stable without changing shutdown/DRAINING.
    let mut admission_pause = rt.life.pause_for_handoff(Instant::now() + STEP)?;
    if rt.pane_tree.locked().blocks_live_handoff() {
        return Err(err(
            "busy",
            "pane spawn ancestry is active; close the spawned sessions before handing off",
        ));
    }
    // Keep this decision serialized with saved-host PTY startup through publication. The
    // handoff wire format cannot safely transfer a saved-host process's execution identity or
    // grant ownership to an older successor.
    let _origin_guard = rt.origin_handoff.try_lock().map_err(|_| {
        err(
            "busy",
            "saved-host pane startup overlaps live handoff; retry when handoff finishes",
        )
    })?;
    // The successor would not know a `kube.open_pane` pane's front kubeconfig, and could remove it
    // under the live shell (which would then fall back to the global current context). The guard
    // above is held by `kube.open_pane` until its record is set, so none is half-started here.
    let has_kube_pane = {
        let sessions = rt.sessions.locked();
        let meta = rt.st.meta.locked();
        sessions.iter().any(|(id, session)| {
            !session.snapshot().exited
                && meta
                    .get(id)
                    .is_some_and(|m| m.kube.is_some() || m.kube_job.is_some())
        })
    };
    if has_kube_pane {
        return Err(err(
            "busy",
            "live handoff is unavailable while a Kubernetes pane is live; use a cold restart",
        ));
    }
    if rt.state_lock_status() != "held" {
        return Err(err(
            "busy",
            "this daemon no longer owns its state directory; live handoff is already in progress",
        ));
    }
    let has_saved_host = {
        let sessions = rt.sessions.locked();
        let meta = rt.st.meta.locked();
        sessions.iter().any(|(id, session)| {
            !session.snapshot().exited && meta.get(id).is_some_and(|m| m.pane_origin.is_some())
        })
    };
    if has_saved_host {
        return Err(err(
            "busy",
            "live handoff is unavailable while a saved-host SSH pane is live; use a cold restart",
        ));
    }
    if rt.sx.shutdown.locked().is_none() {
        return Err(err(
            "unsupported",
            "not running under seyald; nothing to hand off",
        ));
    }
    let public = SOCKET
        .get()
        .cloned()
        .ok_or_else(|| err("unsupported", "daemon socket unknown"))?;
    let dir = rt
        .state_file
        .as_ref()
        .and_then(|f| f.parent())
        .map(Path::to_path_buf)
        .ok_or_else(|| err("unsupported", "no state directory"))?;
    crate::socket::check_dir(&dir.join("x")).map_err(|e| bad(e.to_string()))?;
    let exe = match exe {
        Some(e) => e,
        None => std::env::current_exe().map_err(|e| bad(e.to_string()))?,
    };
    check_exe(&exe)?;
    let running = rt
        .call("job.list", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|j| j["state"] == "running")
        .count();
    if running > 0 {
        return Err(err(
            "busy",
            format!(
                "{running} job(s) running; jobs are not handed off. Wait for them or use core.stop restart (a cold restart)"
            ),
        ));
    }
    if rt.has_live_acp() {
        return Err(err(
            "busy",
            "a structured agent still owns its adapter connection. Stop the agent before handing off the service",
        ));
    }
    if let Some(why) = rt.packs.handoff_blockers(rt).first() {
        return Err(err("busy", why.clone()));
    }
    let rollback = SocketRollback::prepare(&public)
        .map_err(|e| bad(format!("could not prepare public socket rollback: {e}")))?;
    let mut parts = vec![];
    let mut sessions = vec![];
    let live: Vec<(String, Arc<crate::session::Session>)> = rt
        .sessions
        .locked()
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut session_fence = SessionFence::new();
    let io_deadline = Instant::now() + STEP;
    for (_, session) in &live {
        if !session.snapshot().exited {
            session.prepare_handoff(io_deadline)?;
            session_fence.prepared.push(session.clone());
        }
    }
    let meta = rt.st.meta.locked().clone();
    for (id, s) in &live {
        rt.discard_screen_reply(id, None);
        let snap = s.snapshot();
        if snap.exited {
            continue;
        }
        let (fd, cols, rows, pid) = s.live_handoff_parts().ok_or_else(|| {
            bad(format!(
                "cannot transfer live terminal session {id}: PTY descriptor, size or process ID is unavailable"
            ))
        })?;
        parts.push(fd);
        let mut session = json!({"session": id, "pid": pid, "cols": cols, "rows": rows,
            "generation": snap.generation, "login_shell": s.is_login_shell()});
        let replay_state = s
            .history_replay()
            .map_err(|_| bad("could not read the history of a live session"))?;
        let (field, mut text) = match replay_state {
            Some(current) if current.marked => ("history_replay", current.text),
            Some(current) => ("replay", current.text),
            None => ("replay", replay(&snap.screen)),
        };
        // The program will not ask for these again: how it wants keys, pastes and the mouse
        // sent, and the colours it chose.
        text.push_str(
            &s.carried_state()
                .map_err(|_| bad("could not read the terminal modes of a live session"))?,
        );
        session[field] = json!(text);
        endpoint_to_wire(meta.get(id), &mut session);
        sessions.push(session);
    }
    if sessions.len() > MAX_FDS {
        return Err(bad(format!(
            "more than {MAX_FDS} sessions cannot be handed off in one step"
        )));
    }
    let offered_ids = sessions
        .iter()
        .filter_map(|row| row["session"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    let pane_bindings = token_bindings(rt, &offered_ids);
    let pane_grants = rt
        .tokens()
        .snapshot_pane_handoff(&pane_bindings)
        .map_err(|e| bad(e.message))?;
    let agent_adoption = crate::agents::live_adoption::snapshot_for_sessions(rt, &offered_ids)
        .map_err(|e| bad(e.message))?;
    let grant_work =
        crate::grant_work::handoff::HandoffWork::snapshot(rt, &offered_ids, &|name, session| {
            agent_adoption.contains(name, session)
        })
        .map_err(|e| bad(e.message))?;
    rt.save_layout();
    crate::persistence::restore::save_all(rt);

    let history = super::restore::history_to_wire(rt);
    let mut envelope = json!({"schema": SCHEMA, "daemon": {"version": env!("CARGO_PKG_VERSION"),
        "protocol": crate::proto::VERSION, "pid": std::process::id(),
        "channel": seyal_client::channel::DIR}, "sessions": sessions,
        "pane_grants": pane_grants, "agent_adoption": agent_adoption, "history": history,
        "socket_rollback": rollback.name()});
    if !grant_work.is_empty() {
        envelope["grant_work"] =
            serde_json::to_value(&grant_work).map_err(|e| bad(e.to_string()))?;
    }
    let body = serde_json::to_vec(&envelope).map_err(|e| bad(e.to_string()))?;
    if body.len() > MAX_MSG {
        return Err(bad(format!(
            "live handoff envelope exceeds {MAX_MSG} bytes"
        )));
    }

    let hs = dir.join(format!("handoff-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&hs);
    let listener = UnixListener::bind(&hs).map_err(|e| bad(e.to_string()))?;
    let cleanup = || {
        let _ = std::fs::remove_file(&hs);
    };
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&hs, std::fs::Permissions::from_mode(0o600));
    }
    listener
        .set_nonblocking(true)
        .map_err(|e| bad(e.to_string()))?;
    // Keep the incumbent state claim while the child performs a stateless protocol probe. A
    // legacy successor may otherwise start its runtime, prune `.rep`, and only then reject /2.
    let mut child = crate::childenv::command(&exe)
        .arg("--adopt")
        .arg(&hs)
        .arg(&public)
        .stdin(std::process::Stdio::null())
        .spawn()
        .map_err(|e| {
            cleanup();
            bad(format!("could not start successor: {e}"))
        })?;
    let abort = |child: &mut std::process::Child, why: String| {
        let _ = child.kill();
        let _ = child.wait();
        cleanup();
        bad(why)
    };
    let deadline = Instant::now() + STEP;
    let mut conn = loop {
        match listener.accept() {
            Ok((c, _)) => break c,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if let Ok(Some(st)) = child.try_wait() {
                    cleanup();
                    return Err(bad(format!("successor exited early ({st})")));
                }
                if Instant::now() > deadline {
                    return Err(abort(&mut child, "successor did not connect".into()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(abort(&mut child, e.to_string())),
        }
    };
    let _ = conn.set_nonblocking(false);
    let _ = conn.set_read_timeout(Some(STEP));
    let _ = conn.set_write_timeout(Some(STEP));
    if crate::peer::peer_uid_of(&conn) != Some(crate::platform::sys::uid())
        || crate::peer::peer_pid_of(&conn) != Some(child.id())
    {
        return Err(abort(&mut child, "handoff peer is another user".into()));
    }
    let hello = read_msg(&mut conn)
        .map_err(|e| abort(&mut child, format!("no compatibility hello: {e}")))?;
    check_peer(&hello, "hello", "successor")
        .map_err(|error| abort(&mut child, error.to_string()))?;
    // Exchange identities without any descriptors while the incumbent owns state. Wait for
    // the successor to accept the predecessor's channel before transferring anything.
    write_msg(
        &mut conn,
        &json!({"schema": SCHEMA, "channel": seyal_client::channel::DIR,
            "protocol": crate::proto::VERSION}),
    )
    .map_err(|e| {
        abort(
            &mut child,
            format!("could not send compatibility offer: {e}"),
        )
    })?;
    let ready = read_msg(&mut conn)
        .map_err(|e| abort(&mut child, format!("no compatibility acknowledgment: {e}")))?;
    if ready["ready"] != true {
        return Err(abort(
            &mut child,
            ready["error"]
                .as_str()
                .unwrap_or("successor did not accept the compatibility offer")
                .to_owned(),
        ));
    }
    let supervised = managed::enabled();
    if supervised && hello["managed_service"] != true {
        return Err(abort(
            &mut child,
            "successor does not support managed service handoff".into(),
        ));
    }
    if !grant_work.is_empty() && hello["grant_work"] != true {
        return Err(abort(
            &mut child,
            "successor does not preserve grant-owned work".into(),
        ));
    }
    // The compatibility probe is complete while this process still owns state. Only now may a
    // matching successor acquire it; any failure retakes it before this call returns.
    struct Relock<'a>(&'a Runtime, bool);
    impl Drop for Relock<'_> {
        fn drop(&mut self) {
            if self.1 {
                self.0.retake_state_lock();
            }
        }
    }
    rt.release_state_lock();
    let mut relock = Relock(rt, true);
    let go: Result<Option<Value>, String> = (|| {
        let borrowed: Vec<_> = parts.iter().map(|fd| fd.as_ref().as_fd()).collect();
        send_with_fds(&conn, &(body.len() as u32).to_be_bytes(), &borrowed)
            .map_err(|e| e.to_string())?;
        conn.write_all(&body).map_err(|e| e.to_string())?;
        let r = read_msg(&mut conn).map_err(|e| format!("no answer from successor: {e}"))?;
        if let Some(e) = r["error"].as_str() {
            return Err(format!("successor refused: {e}"));
        }
        let mut got: Vec<&str> = r["adopted"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut want: Vec<&str> = sessions
            .iter()
            .filter_map(|s| s["session"].as_str())
            .collect();
        got.sort();
        want.sort();
        if got != want {
            return Err("successor did not adopt every session".into());
        }
        let verification = r.get("verification");
        check_verification(verification, want.is_empty())?;
        let verification = verification.cloned();
        write_msg(&mut conn, &json!({"go": true})).map_err(|e| e.to_string())?;
        let r = read_msg(&mut conn).map_err(|e| format!("successor never started serving: {e}"))?;
        if r["serving"] != true {
            return Err("successor failed to take over the socket".into());
        }
        if supervised && !managed::in_service_group(child.id()) {
            return Err("successor detached from the managed service".into());
        }
        write_msg(&mut conn, &json!({"release": true}))
            .map_err(|e| format!("could not release PTY ownership to the successor: {e}"))?;
        Ok(verification)
    })();
    let verification = match go {
        Ok(verification) => verification,
        Err(why) => {
            // Reap the tentative owner before retaking state or making a pathname reachable.
            let _ = child.kill();
            if let Err(e) = child.wait() {
                cleanup();
                // The child may still take the socket or state. Keep admission and I/O fenced.
                relock.1 = false;
                admission_pause.commit();
                session_fence.commit();
                return Err(bad(format!("{why}; could not reap successor: {e}")));
            }
            relock.1 = false;
            rt.retake_state_lock();
            if rt.state_lock_status() != "held" {
                cleanup();
                admission_pause.commit();
                session_fence.commit();
                return Err(bad(format!(
                    "{why}; could not retake the state directory; the predecessor remains paused"
                )));
            }
            let restored = rollback.restore();
            cleanup();
            return Err(bad(match restored {
                Ok(()) => format!("{why}; this daemon keeps running on the public socket"),
                Err(e) => format!("{why}; could not restore the predecessor's public socket: {e}"),
            }));
        }
    };
    // A complete release frame commits PTY ownership. The predecessor must not resume I/O
    // after this point, even if the successor subsequently dies.
    relock.1 = false;
    // What the programs run from is the successor's too. (The paths above that leave this
    // process paused keep both, and so does an abort.)
    for session in &session_fence.prepared {
        session.give_up_held();
    }
    admission_pause.commit();
    session_fence.commit();
    cleanup();
    let handed: Vec<Value> = sessions
        .iter()
        .map(|s| json!({"session": s["session"], "pid": s["pid"]}))
        .collect();
    // Leave without running destructors: dropping a session would signal its child.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(150));
        std::process::exit(0);
    });
    let mut reply = json!({"handed_off": handed, "successor_pid": child.id(),
        "predecessor_pid": std::process::id(),
        "note": "old daemon exits now; processes kept their pids. This is a live handoff, not a cold restart"});
    if let Some(verification) = verification {
        reply["verification"] = verification;
    }
    Ok(reply)
}

/// A compatible peer may omit continuity evidence. A supplied verdict must match before takeover.
fn check_verification(verification: Option<&Value>, no_sessions: bool) -> Result<(), &'static str> {
    let expected = if no_sessions {
        "no_sessions"
    } else {
        "continuous"
    };
    if verification.is_some_and(|report| report["verdict"] != expected) {
        return Err("successor did not verify the offered sessions");
    }
    Ok(())
}

fn check_peer(msg: &Value, schema_key: &str, role: &str) -> anyhow::Result<()> {
    if msg[schema_key] != SCHEMA {
        anyhow::bail!(
            "unsupported handoff schema {} from {role}; a cold restart is required",
            msg[schema_key]
        );
    }
    check_channel(&msg["channel"], role)?;
    let protocol = msg["protocol"].as_u64().ok_or_else(|| {
        anyhow::anyhow!("handoff {role} did not provide a valid native protocol version")
    })?;
    if protocol != u64::from(crate::proto::VERSION) {
        anyhow::bail!(
            "protocol mismatch: {role} {protocol}, this build {}",
            crate::proto::VERSION
        );
    }
    Ok(())
}

fn check_channel(theirs: &Value, role: &str) -> anyhow::Result<()> {
    let ours = seyal_client::channel::DIR;
    if theirs == ours {
        Ok(())
    } else {
        anyhow::bail!(
            "handoff channel mismatch: {role} {:?}, this build {ours}",
            theirs.as_str().unwrap_or("unknown")
        );
    }
}

/// The /5 envelope adds a channel handshake before descriptors can be sent.
pub fn check_compat(msg: &Value) -> Result<(), String> {
    if msg["schema"] != SCHEMA {
        return Err(format!("unsupported handoff schema {}", msg["schema"]));
    }
    check_channel(&msg["daemon"]["channel"], "predecessor").map_err(|error| error.to_string())?;
    let theirs = msg["daemon"]["protocol"].as_u64();
    if theirs != Some(u64::from(crate::proto::VERSION)) {
        return Err(format!(
            "protocol mismatch: predecessor {theirs:?}, this build {}",
            crate::proto::VERSION
        ));
    }
    if !super::restore::supports_handoff_history(msg) {
        return Err("this history format needs a cold restart".into());
    }
    Ok(())
}

/// Connects and rejects incompatible handoff frames before the successor claims shared state.
pub fn preflight(hs: &Path) -> anyhow::Result<PendingAdoption> {
    let mut conn = UnixStream::connect(hs)
        .map_err(|error| anyhow::anyhow!("connect {}: {error}", hs.display()))?;
    let _ = conn.set_read_timeout(Some(STEP));
    let _ = conn.set_write_timeout(Some(STEP));
    let fail = |conn: &mut UnixStream, why: &str| {
        let _ = write_msg(conn, &json!({"error": why}));
        anyhow::Error::msg(why.to_owned())
    };
    write_msg(
        &mut conn,
        &json!({"hello": SCHEMA, "channel": seyal_client::channel::DIR,
            "protocol": crate::proto::VERSION,
            "grant_work": true, "managed_service": managed::enabled()}),
    )?;
    // This offer carries no descriptors, so a wrong-channel predecessor is refused before
    // the successor accepts custody of any PTY.
    let offer = read_msg(&mut conn)?;
    check_peer(&offer, "schema", "predecessor")
        .map_err(|error| fail(&mut conn, &error.to_string()))?;
    write_msg(&mut conn, &json!({"ready": true}))?;
    let mut h = [0u8; 4];
    let (n, fds) = recv_with_fds(&conn, &mut h)?;
    if n != 4 {
        return Err(fail(&mut conn, "short header"));
    }
    let msg = read_body(&mut conn, u32::from_be_bytes(h) as usize)?;
    if let Some(error) = msg["error"].as_str() {
        anyhow::bail!("{error}");
    }
    check_compat(&msg).map_err(|why| fail(&mut conn, &why))?;
    Ok(PendingAdoption { conn, msg, fds })
}

/// Successor: take the preflighted sessions and return the connection to report on.
pub fn adopt_pending(rt: &Arc<Runtime>, pending: PendingAdoption) -> Result<UnixStream, String> {
    let PendingAdoption {
        mut conn,
        msg,
        mut fds,
    } = pending;
    let fail = |conn: &mut UnixStream, why: String| {
        let _ = write_msg(conn, &json!({"error": why}));
        why
    };
    let list = msg["sessions"].as_array().cloned().unwrap_or_default();
    if list.len() != fds.len() {
        return Err(fail(
            &mut conn,
            "descriptor count does not match sessions".into(),
        ));
    }
    let mut adopted = vec![];
    for (s, fd) in list.iter().zip(fds.drain(..)) {
        let id = s["session"].as_str().unwrap_or("");
        let pid = s["pid"].as_i64().unwrap_or(0) as i32;
        let (cols, rows) = (
            s["cols"].as_u64().unwrap_or(0) as u16,
            s["rows"].as_u64().unwrap_or(0) as u16,
        );
        let ok = !id.is_empty()
            && id.len() <= 128
            && pid > 1
            && cols > 0
            && rows > 0
            && rustix::termios::isatty(&fd)
            && crate::platform::sys::exists(pid);
        if !ok {
            return Err(fail(
                &mut conn,
                format!("session {id:?} is not a live terminal"),
            ));
        }
        // An out-of-bound size is a bad record, handled like the other bad records above: the
        // handoff fails with an error to the predecessor, which keeps its sessions.
        crate::runtime::check_grid(cols, rows).map_err(|e| fail(&mut conn, e.message))?;
        let owned_replay = s["history_replay"]
            .as_str()
            .map(|template| {
                crate::engine::vt::history::adopt(template).ok_or_else(|| {
                    fail(
                        &mut conn,
                        "cannot identify the source of replayed history".into(),
                    )
                })
            })
            .transpose()?;
        let replay = owned_replay
            .as_deref()
            .or_else(|| s["replay"].as_str())
            .unwrap_or("");
        rt.adopt_session(
            id,
            fd,
            pid,
            cols,
            rows,
            replay.as_bytes(),
            s["generation"].as_u64().unwrap_or(0),
            s["login_shell"].as_bool().unwrap_or(false),
            endpoint_from_wire(
                s,
                SessMeta {
                    origin: Some("handed_off"),
                    note: Some("live handoff; the original process continues".into()),
                    ..Default::default()
                },
            ),
        )
        .map_err(|e| fail(&mut conn, e.message))?;
        adopted.push(id.to_string());
    }
    let verification = if adopted.is_empty() {
        json!({"verdict": "no_sessions", "sessions": []})
    } else {
        super::handoff::verify(rt, &msg, false)
    };
    check_verification(Some(&verification), adopted.is_empty())
        .map_err(|why| fail(&mut conn, why.to_owned()))?;
    let pane_grants: crate::security::token::PaneGrantHandoff = serde_json::from_value(
        msg.get("pane_grants")
            .cloned()
            .ok_or_else(|| fail(&mut conn, "pane grant receipt is missing".into()))?,
    )
    .map_err(|_| fail(&mut conn, "pane grant receipt is invalid".into()))?;
    let bindings = token_bindings(rt, &adopted);
    rt.tokens()
        .validate_pane_handoff(&pane_grants, &bindings)
        .map_err(|e| fail(&mut conn, e.message))?;
    let agent_adoption: crate::agents::live_adoption::LiveAgentAdoption = serde_json::from_value(
        msg.get("agent_adoption")
            .cloned()
            .ok_or_else(|| fail(&mut conn, "agent adoption receipt is missing".into()))?,
    )
    .map_err(|_| fail(&mut conn, "agent adoption receipt is invalid".into()))?;
    if let Some(grant_work) = msg.get("grant_work") {
        serde_json::from_value::<crate::grant_work::handoff::HandoffWork>(grant_work.clone())
            .map_err(|_| fail(&mut conn, "grant ownership receipt is invalid".into()))?
            .restore(rt, &adopted, &|name, session| {
                agent_adoption.contains(name, session)
            })
            .map_err(|e| fail(&mut conn, e.message))?;
    }
    crate::agents::live_adoption::restore_for_accepted_sessions(rt, agent_adoption, &adopted)
        .map_err(|e| fail(&mut conn, e.message))?;
    crate::persistence::restore::history_from_wire(rt, &msg, &adopted);
    write_msg(
        &mut conn,
        &json!({"adopted": adopted, "verification": verification}),
    )
    .map_err(|e| e.to_string())?;
    let go = read_msg(&mut conn).map_err(|e| e.to_string())?;
    if go["go"] != true {
        return Err("predecessor cancelled the handoff".into());
    }
    Ok(conn)
}

fn token_bindings(rt: &Runtime, sessions: &[String]) -> Vec<(String, Option<String>)> {
    let model = rt.model.locked();
    sessions
        .iter()
        .map(|session| {
            let pane = model
                .panes
                .iter()
                .find(|pane| pane.session == session.as_str())
                .map(|pane| pane.id.clone());
            (session.clone(), pane)
        })
        .collect()
}

/// Where a handed-off session runs, for the successor (#431). A session with no launch metadata
/// is sent as unknown: the successor must never take it for one on this machine.
fn endpoint_to_wire(meta: Option<&SessMeta>, session: &mut Value) {
    session["endpoint"] = json!(meta.map_or("unknown", SessMeta::endpoint));
    if let Some(host) = meta.and_then(|m| m.host.as_deref()) {
        session["host"] = json!(host);
    }
    // CONN-004: the label travels with the session, so protection survives the handoff.
    if let Some(environment) = meta.and_then(|m| m.environment.as_deref()) {
        session["environment"] = json!(environment);
    }
}

/// The successor's side of [`endpoint_to_wire`]. Only an explicit `local` is this machine; a
/// message without an endpoint (an older predecessor) or with one it cannot read is unknown.
fn endpoint_from_wire(session: &Value, mut meta: SessMeta) -> SessMeta {
    let host = session["host"]
        .as_str()
        .filter(|h| crate::remote::valid_host(h));
    match (session["endpoint"].as_str(), host) {
        (Some("local"), _) => {}
        (Some("remote"), Some(host)) => meta.host = Some(host.to_owned()),
        _ => meta.endpoint_unknown = true,
    }
    meta.environment = session["environment"]
        .as_str()
        .filter(|e| crate::remote::environments::valid_name(e))
        .map(str::to_owned);
    meta
}

/// Successor: announce socket takeover and wait for the predecessor's positive PTY release.
pub fn serving(conn: &mut UnixStream) -> bool {
    if write_msg(conn, &json!({"serving": true})).is_err() {
        return false;
    }
    read_msg(conn).is_ok_and(|reply| reply["release"] == true)
}

impl Runtime {
    /// Successor, once the handoff is committed: takes ownership of the private copies the
    /// adopted programs run from. Not before, so that an aborted handoff leaves them with the
    /// predecessor.
    pub(crate) fn claim_pane_copies(&self) {
        let sessions: Vec<_> = self.sessions.locked().values().cloned().collect();
        for s in sessions {
            if let Some(pid) = s.leader_pid()
                && let Some(copy) = self.px().host.claim_pane_copy(pid)
            {
                copy.hand_to(&s);
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per adopted PTY field plus the metadata published with it"
    )]
    pub(crate) fn adopt_session(
        &self,
        id: &str,
        fd: OwnedFd,
        pid: i32,
        cols: u16,
        rows: u16,
        replay: &[u8],
        generation: u64,
        login_shell: bool,
        metadata: SessMeta,
    ) -> Result<(), ErrorBody> {
        let wake = self.session_wake.locked().clone();
        let bell = Arc::clone(&self.screens.bell);
        // The same colours a new terminal starts with: without them an adopted pane is drawn on
        // the engine's own black until a client happens to send its theme.
        let start = crate::session::Start {
            theme: self.start_theme(),
            cursor: Some(self.cursor_default()),
            ..Default::default()
        };
        let s = crate::session::Session::adopt_deferred(
            fd,
            pid,
            (cols, rows),
            replay,
            generation,
            start,
            move || {
                bell.ring();
                if let Some(w) = &wake {
                    w();
                }
            },
        )
        .map_err(|e| err("spawn_failed", e.to_string()))?;
        // The predecessor's default shell stays one, so `exit` still closes its pane.
        let mut s = s;
        s.set_login_shell(login_shell);
        let mut sessions = self.sessions.locked();
        sessions.insert(id.to_string(), Arc::new(s));
        self.st.meta.locked().insert(id.to_string(), metadata);
        Ok(())
    }
}

#[cfg(test)]
mod endpoint_tests {
    use super::*;

    #[test]
    fn a_reported_handoff_verification_mismatch_cannot_advance_to_takeover() {
        let rt = Runtime::new();
        let created = rt
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 60"]}))
            .unwrap();
        let id = created["session"].as_str().unwrap();
        let session = rt.session(id).unwrap();
        let (pid, _) = session.pids();
        let offer = |generation| json!({"sessions": [{"session": id, "pid": pid, "generation": generation}]});
        let before = session.generation();
        let matched = super::super::handoff::verify(&rt, &offer(before), false);
        assert!(check_verification(Some(&matched), false).is_ok());
        let ahead = super::super::handoff::verify(&rt, &offer(before + 100), false);
        assert_eq!(ahead["sessions"][0]["attached_to_same_pid"], true);
        assert_eq!(ahead["sessions"][0]["output_continues"], false);
        assert!(check_verification(Some(&ahead), false).is_err());
        assert!(
            check_verification(None, false).is_ok(),
            "a compatible peer without a continuity report"
        );
        assert!(check_verification(Some(&json!({"verdict": "no_sessions"})), true).is_ok());
        assert!(check_verification(Some(&json!({"verdict": "no_sessions"})), false).is_err());
        let _ = rt.shutdown(Duration::from_secs(1));
    }

    #[test]
    fn only_v5_with_exact_history_clearance_and_channel_is_accepted() {
        let valid = json!({"schema":SCHEMA,"daemon":{"protocol":crate::proto::VERSION,"channel":seyal_client::channel::DIR},
            "history":{"cleared":[],"cleared_through":0,"others":{}}});
        assert!(check_compat(&valid).is_ok());
        let rt = Runtime::new();
        let actual = json!({"schema":SCHEMA,"daemon":{"protocol":crate::proto::VERSION,"channel":seyal_client::channel::DIR},"history":super::super::restore::history_to_wire(&rt)});
        assert!(check_compat(&actual).is_ok());
        for schema in [
            "seyal.handoff.live/1",
            "seyal.handoff.live/2",
            "seyal.handoff.live/3",
            "seyal.handoff.live/4",
        ] {
            let mut old = valid.clone();
            old["schema"] = json!(schema);
            assert!(check_compat(&old).unwrap_err().contains("schema"));
        }
        let mut missing = valid.clone();
        missing.as_object_mut().unwrap().remove("history");
        assert!(check_compat(&missing).is_err());
        let mut wrong_channel = valid.clone();
        wrong_channel["daemon"]["channel"] = json!("other");
        assert!(
            check_compat(&wrong_channel)
                .unwrap_err()
                .contains("channel mismatch")
        );
        wrong_channel["daemon"]
            .as_object_mut()
            .unwrap()
            .remove("channel");
        assert!(
            check_compat(&wrong_channel)
                .unwrap_err()
                .contains("channel mismatch")
        );
        let mut malformed = valid;
        malformed["history"]["cleared_ranges"] = json!([[3, 2]]);
        assert!(check_compat(&malformed).is_err());
    }

    fn meta(endpoint: Value, host: Option<&str>) -> SessMeta {
        let mut s = json!({"session": "s1", "endpoint": endpoint});
        if let Some(h) = host {
            s["host"] = json!(h);
        }
        endpoint_from_wire(&s, SessMeta::default())
    }

    #[test]
    fn a_handoff_hello_requires_the_same_native_protocol() {
        let mut hello = json!({"hello": SCHEMA, "channel": seyal_client::channel::DIR});
        assert!(check_peer(&hello, "hello", "successor").is_err());
        hello["protocol"] = json!({"unexpected": "fixture"});
        assert!(check_peer(&hello, "hello", "successor").is_err());
        hello["protocol"] = json!(0);
        assert!(
            check_peer(&hello, "hello", "successor")
                .unwrap_err()
                .to_string()
                .contains("protocol mismatch")
        );
        hello["protocol"] = json!(crate::proto::VERSION);
        assert!(check_peer(&hello, "hello", "successor").is_ok());
    }

    #[test]
    fn old_predecessors_are_refused_before_runtime_adoption() {
        let path = std::env::temp_dir().join(format!(
            "seyal-handoff-compat-{}-{}.sock",
            std::process::id(),
            crate::security::token::random_hex(6).unwrap()
        ));
        let listener = UnixListener::bind(&path).unwrap();
        let peer = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let hello = read_msg(&mut conn).unwrap();
            assert_eq!(hello["hello"], SCHEMA);
            assert_eq!(hello["protocol"], crate::proto::VERSION);
            write_msg(
                &mut conn,
                &json!({"schema":"seyal.handoff.live/1", "daemon":{"protocol":crate::proto::VERSION,"channel":seyal_client::channel::DIR}, "sessions":[]}),
            )
            .unwrap();
            read_msg(&mut conn).unwrap()
        });
        assert!(preflight(&path).is_err());
        assert!(peer.join().unwrap()["error"].as_str().is_some());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn wrong_channel_predecessor_never_receives_ready() {
        let path = std::env::temp_dir().join(format!(
            "seyal-handoff-channel-{}-{}.sock",
            std::process::id(),
            crate::security::token::random_hex(6).unwrap()
        ));
        let listener = UnixListener::bind(&path).unwrap();
        let peer = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let hello = read_msg(&mut conn).unwrap();
            assert_eq!(hello["channel"], seyal_client::channel::DIR);
            write_msg(&mut conn, &json!({"schema": SCHEMA, "channel": "other"})).unwrap();
            read_msg(&mut conn).unwrap()
        });
        assert!(preflight(&path).is_err());
        let refusal = peer.join().unwrap();
        assert!(
            refusal["error"]
                .as_str()
                .unwrap()
                .contains("channel mismatch")
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn wrong_channel_successor_fails_the_hello() {
        let hello = json!({"hello": SCHEMA, "channel": "other"});
        assert!(
            check_peer(&hello, "hello", "successor")
                .unwrap_err()
                .to_string()
                .contains("channel mismatch")
        );
    }

    #[test]
    fn a_successor_requires_the_predecessors_release_acknowledgment() {
        let (mut successor, mut peer) = UnixStream::pair().unwrap();
        let peer = std::thread::spawn(move || {
            let frame = read_msg(&mut peer).unwrap();
            assert_eq!(frame["serving"], true);
            write_msg(&mut peer, &json!({"release": false})).unwrap();
        });
        assert!(!serving(&mut successor));
        peer.join().unwrap();
    }

    #[test]
    fn a_successor_accepts_only_a_positive_release_acknowledgment() {
        let (mut successor, mut peer) = UnixStream::pair().unwrap();
        let peer = std::thread::spawn(move || {
            assert_eq!(read_msg(&mut peer).unwrap()["serving"], true);
            write_msg(&mut peer, &json!({"release": true})).unwrap();
        });
        assert!(serving(&mut successor));
        peer.join().unwrap();
    }

    /// An adopted terminal starts with the configured cursor, and a shape its program chooses
    /// stays until the program resets it. A socket stands in for the terminal.
    #[test]
    fn an_adopted_session_starts_with_the_configured_cursor() {
        use std::os::unix::process::CommandExt;
        let rt = Runtime::new();
        for (key, value) in [
            ("term.cursor_style", json!("underline")),
            ("term.cursor_blink", json!(false)),
        ] {
            rt.call("settings.set", json!({"key": key, "value": value}))
                .unwrap();
        }
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let (theirs, mut ours) = UnixStream::pair().unwrap();
        let pid = i32::try_from(child.id()).unwrap();
        rt.adopt_session(
            "s1",
            theirs.into(),
            pid,
            80,
            24,
            b"",
            0,
            false,
            SessMeta::default(),
        )
        .unwrap();
        rt.sessions
            .locked()
            .get("s1")
            .unwrap()
            .activate_after_handoff();
        let mut shown = |bytes: &str, marker: &str| {
            ours.write_all(bytes.as_bytes()).unwrap();
            let waited = rt
                .call(
                    "session.wait",
                    json!({"session": "s1", "contains": marker, "timeout_ms": 30000}),
                )
                .unwrap();
            assert_eq!(waited["matched"], true, "no {marker}: {}", waited["text"]);
            let v = rt.call("session.screen", json!({"session": "s1"})).unwrap();
            (v["cursor_style"].clone(), v["cursor_blink"].clone())
        };
        assert_eq!(shown("FIRST", "FIRST"), (json!("underline"), json!(false)));
        assert_eq!(shown("\x1b[5 qOWN", "OWN"), (json!("bar"), json!(true)));
        assert_eq!(
            shown("\x1b[0 qBACK", "BACK"),
            (json!("underline"), json!(false))
        );
        drop(ours);
        let _ = child.kill();
        let _ = child.wait();
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    /// #667: a pane taken over by a new service is drawn in the configured theme, as a new pane
    /// is, and a colour its own program sets still wins.
    #[test]
    fn an_adopted_session_starts_with_the_configured_theme() {
        use std::os::unix::process::CommandExt;
        let rt = Runtime::new();
        rt.call(
            "settings.set",
            json!({"key": "term.theme", "value": "porcelain"}),
        )
        .unwrap();
        let light = crate::engine::api::Theme::seyal_light();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let (theirs, mut ours) = UnixStream::pair().unwrap();
        rt.adopt_session(
            "s1",
            theirs.into(),
            i32::try_from(child.id()).unwrap(),
            80,
            24,
            b"$ ",
            0,
            false,
            SessMeta::default(),
        )
        .unwrap();
        let session = rt.session("s1").unwrap();
        session.activate_after_handoff();
        let mut shown = |bytes: &str, marker: &str| {
            ours.write_all(bytes.as_bytes()).unwrap();
            let waited = rt
                .call(
                    "session.wait",
                    json!({"session": "s1", "contains": marker, "timeout_ms": 30000}),
                )
                .unwrap();
            assert_eq!(waited["matched"], true, "no {marker}: {}", waited["text"]);
            session.snapshot().screen.background
        };
        assert_eq!(shown("FIRST", "FIRST"), light.background);
        assert_eq!(
            shown("\x1b]11;#102030\x07OWN", "OWN"),
            crate::engine::api::Rgb(0x10, 0x20, 0x30)
        );
        assert_eq!(shown("\x1b]111\x07BACK", "BACK"), light.background);
        drop(ours);
        let _ = child.kill();
        let _ = child.wait();
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    /// CONN-004: a pane's environment label survives the handoff; a bad one is dropped.
    #[test]
    fn the_environment_label_travels_with_the_session() {
        let mut out = json!({});
        let labelled = SessMeta {
            environment: Some("prod".into()),
            ..Default::default()
        };
        endpoint_to_wire(Some(&labelled), &mut out);
        assert_eq!(out["environment"], "prod");
        let back = endpoint_from_wire(&out, SessMeta::default());
        assert_eq!(back.environment.as_deref(), Some("prod"));
        let bad = json!({"endpoint": "local", "environment": "Prod!"});
        assert_eq!(
            endpoint_from_wire(&bad, SessMeta::default()).environment,
            None
        );
    }

    #[test]
    fn the_handoff_message_says_where_each_session_runs() {
        let mut out = json!({});
        endpoint_to_wire(Some(&SessMeta::default()), &mut out);
        assert_eq!(out, json!({"endpoint": "local"}));
        let remote = SessMeta {
            host: Some("me@a.example".into()),
            ..Default::default()
        };
        let mut out = json!({});
        endpoint_to_wire(Some(&remote), &mut out);
        assert_eq!(out, json!({"endpoint": "remote", "host": "me@a.example"}));
        // No launch metadata: not known to be this machine.
        let mut out = json!({});
        endpoint_to_wire(None, &mut out);
        assert_eq!(out, json!({"endpoint": "unknown"}));
        let unknown = SessMeta {
            endpoint_unknown: true,
            ..Default::default()
        };
        let mut out = json!({});
        endpoint_to_wire(Some(&unknown), &mut out);
        assert_eq!(
            out["endpoint"], "unknown",
            "a second handoff keeps it unknown"
        );
    }

    #[test]
    fn the_successor_takes_only_an_explicit_local_as_this_machine() {
        let local = meta(json!("local"), None);
        assert!(!local.off_this_machine() && local.endpoint() == "local");
        let remote = meta(json!("remote"), Some("me@a.example"));
        assert_eq!(remote.host.as_deref(), Some("me@a.example"));
        assert_eq!(remote.endpoint(), "remote");
        // An older predecessor sends no endpoint; a remote one without a usable host, or a word
        // this build does not know, is just as unknown.
        for (endpoint, host) in [
            (Value::Null, None),
            (json!("remote"), None),
            (json!("remote"), Some("-oProxyCommand=x")),
            (json!("elsewhere"), None),
        ] {
            let m = meta(endpoint.clone(), host);
            assert!(m.endpoint_unknown && m.off_this_machine(), "{endpoint}");
            assert_eq!(m.endpoint(), "unknown");
            assert!(m.host.is_none());
        }
    }

    #[test]
    fn sidebar_agent_rows_use_the_sessions_known_host_or_unknown() {
        let rt = Runtime::new();
        let agent = rt
            .call(
                "agent.start",
                json!({"name": "worker", "kind": "standin", "placement": "tab",
                "argv": ["/bin/sh", "-c", "sleep 30"]}),
            )
            .unwrap();
        let session = agent["session"].as_str().unwrap();
        rt.call(
            "settings.set",
            json!({"key": "ui.sidebar_row", "value": "{host}"}),
        )
        .unwrap();
        let agent_host = || {
            let sidebar = rt.call("sidebar.rows", json!({})).unwrap();
            sidebar["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["kind"] == "agent" && row["id"] == "worker")
                .unwrap()["text"]
                .clone()
        };

        assert_eq!(agent_host(), "local");
        rt.st
            .meta
            .locked()
            .get_mut(session)
            .unwrap()
            .endpoint_unknown = true;
        assert_eq!(agent_host(), "unknown");

        {
            let mut metadata = rt.st.meta.locked();
            let record = metadata.get_mut(session).unwrap();
            record.endpoint_unknown = false;
            record.host = Some("build-box".into());
        }
        assert_eq!(agent_host(), "build-box");
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    /// An adopted pane whose location is unknown is never shown, inspected or grouped as local.
    #[test]
    fn an_unknown_endpoint_is_not_local_anywhere_core_decides() {
        let rt = Runtime::new();
        let local = rt
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
            .unwrap();
        let other = rt
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
            .unwrap();
        let (sid, pane) = (
            other["session"].as_str().unwrap().to_owned(),
            other["pane"].as_str().unwrap().to_owned(),
        );
        rt.st.meta.locked().get_mut(&sid).unwrap().endpoint_unknown = true;

        let state = rt.call("panel.state", json!({})).unwrap();
        let row = |p: &str| {
            state["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["pane"] == p)
                .cloned()
                .unwrap()
        };
        let unknown = row(&pane);
        assert_eq!(unknown["endpoint"], "unknown", "{unknown}");
        assert!(unknown["host"].is_null() && unknown["repo"].is_null());
        assert!(unknown["process"].is_null(), "no local process read");
        assert_eq!(unknown["identity"]["connection"], "unknown");
        assert_ne!(unknown["identity"]["cwd_source"], "process");
        assert!(row(local["pane"].as_str().unwrap())["endpoint"].is_null());

        let list = rt.call("session.list", json!({})).unwrap();
        let listed = list
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["session"] == sid.as_str());
        assert_eq!(listed.unwrap()["endpoint"], "unknown");
        assert!(rt.inherited_cwd(&pane).is_none());
        rt.call(
            "settings.set",
            json!({"key": "term.title_template", "value": "{host}"}),
        )
        .unwrap();
        let titles = rt.call("pane.titles", json!({})).unwrap();
        let title = |p: &str| {
            titles
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["pane"] == p)
                .unwrap()["title"]
                .clone()
        };
        assert_eq!(title(&pane), "unknown", "the {{host}} title is never local");
        assert_eq!(title(local["pane"].as_str().unwrap()), "local");

        // A broadcast that reaches it asks first and names it.
        for p in [local["pane"].as_str().unwrap(), pane.as_str()] {
            rt.call("pane.multifocus", json!({"pane": p, "selected": true}))
                .unwrap();
        }
        let w = rt
            .call("pane.broadcast_text", json!({"text": "uptime"}))
            .unwrap();
        assert_eq!(w["needs_confirm"], true, "{w}");
        let reasons = w["reasons"].to_string();
        assert!(reasons.contains("unknown_location") && reasons.contains("multi_host"));
        assert!(w["hosts"].to_string().contains("unknown location"), "{w}");
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }
}
