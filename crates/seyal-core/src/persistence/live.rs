//! Live daemon handoff (STATE-009/025, ADR-0004): the running daemon passes each terminal master
//! descriptor to a successor process over a private socket with SCM_RIGHTS. The children never
//! notice: same pids, same controlling terminals. The successor redraws each screen from a VT
//! replay and takes over the public socket; any failed step leaves the old daemon serving.
//!
//! Limits (stated, not hidden): terminal modes beyond the visible screen (mouse, bracketed paste,
//! scrollback) are not carried; output printed in the instant between the successor starting to
//! read and the old daemon exiting can be read by the old daemon and is lost; exit codes of
//! adopted children are unknown; running jobs are not handed off, so a handoff is refused while
//! any run.

use crate::sync::LockExt;
use std::{
    io::{IoSlice, IoSliceMut, Read, Write},
    mem::MaybeUninit,
    os::{
        fd::{BorrowedFd, OwnedFd},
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

const SCHEMA: &str = "seyal.handoff.live/1";
// Marked cells or history clears need a successor that understands history ownership.
const HISTORY_SCHEMA: &str = "seyal.handoff.live/2";
// A long run of exact history clears may require the compressed range format.
const CLEARANCE_SCHEMA: &str = "seyal.handoff.live/3";
const MAX_FDS: usize = 200;
const MAX_MSG: usize = 16 << 20;
const STEP: Duration = Duration::from_secs(15);

static SOCKET: OnceLock<PathBuf> = OnceLock::new();

/// Records the public socket a successor must take over (set once by seyald).
pub fn set_socket(path: &Path) {
    let _ = SOCKET.set(path.to_path_buf());
}

/// VT text that redraws `s` on a blank terminal of the same size.
pub fn replay(s: &Screen) -> String {
    history::replay_screen(s, |_, _| None)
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
    if let Some(why) = rt.packs.handoff_blockers(rt).first() {
        return Err(err("busy", why.clone()));
    }
    let mut parts = vec![];
    let mut sessions = vec![];
    let live: Vec<(String, Arc<crate::session::Session>)> = rt
        .sessions
        .locked()
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let meta = rt.st.meta.locked().clone();
    for (id, s) in &live {
        let snap = s.snapshot();
        if snap.exited {
            continue;
        }
        let Some((fd, cols, rows, pid)) = s.handoff_parts() else {
            continue;
        };
        parts.push(fd);
        let mut session = json!({"session": id, "pid": pid, "cols": cols, "rows": rows,
            "generation": s.generation(), "login_shell": s.is_login_shell()});
        match s
            .history_replay()
            .map_err(|_| bad("could not read the history of a live session"))?
        {
            Some(current) if current.marked => session["history_replay"] = json!(current.text),
            Some(current) => session["replay"] = json!(current.text),
            None => session["replay"] = json!(replay(&snap.screen)),
        }
        endpoint_to_wire(meta.get(id), &mut session);
        sessions.push(session);
    }
    if sessions.len() > MAX_FDS {
        return Err(bad(format!(
            "more than {MAX_FDS} sessions cannot be handed off in one step"
        )));
    }
    rt.save_layout();
    crate::persistence::restore::save_all(rt);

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
    // The successor opens the same state directory: let go of it for the handoff, and take it
    // back if the handoff does not happen. (On success this process exits.)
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
    if crate::peer::peer_uid_of(&conn) != Some(crate::platform::sys::uid()) {
        return Err(abort(&mut child, "handoff peer is another user".into()));
    }
    let history = super::restore::history_to_wire(rt);
    let schema = handoff_schema(&sessions, &history);
    let body = serde_json::to_vec(
        &json!({"schema": schema, "daemon": {"version": env!("CARGO_PKG_VERSION"),
        "protocol": crate::proto::VERSION, "pid": std::process::id()}, "sessions": sessions,
        "history": history}),
    )
    .map_err(|e| bad(e.to_string()))?;
    let go: Result<(), String> = (|| {
        // SAFETY: each descriptor is a session's PTY master; the sessions are held in `live`,
        // which outlives this closure, so none can be closed while it is borrowed here.
        let borrowed: Vec<BorrowedFd<'_>> = parts
            .iter()
            .map(|fd| unsafe { BorrowedFd::borrow_raw(*fd) })
            .collect();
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
        write_msg(&mut conn, &json!({"go": true})).map_err(|e| e.to_string())?;
        let r = read_msg(&mut conn).map_err(|e| format!("successor never started serving: {e}"))?;
        if r["serving"] == true {
            Ok(())
        } else {
            Err("successor failed to take over the socket".into())
        }
    })();
    if let Err(why) = go {
        let _ = write_msg(&mut conn, &json!({"go": false}));
        return Err(abort(
            &mut child,
            format!("{why}; this daemon keeps running and no process was touched"),
        ));
    }
    cleanup();
    // The successor owns the state directory now; this process only exits.
    relock.1 = false;
    admission_pause.commit();
    let handed: Vec<Value> = sessions
        .iter()
        .map(|s| json!({"session": s["session"], "pid": s["pid"]}))
        .collect();
    // Leave without running destructors: dropping a session would signal its child.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(150));
        std::process::exit(0);
    });
    Ok(
        json!({"handed_off": handed, "successor_pid": child.id(), "predecessor_pid": std::process::id(),
        "note": "old daemon exits now; processes kept their pids. This is a live handoff, not a cold restart"}),
    )
}

fn handoff_schema(sessions: &[Value], history: &Value) -> &'static str {
    if history.get("cleared_ranges").is_some() {
        CLEARANCE_SCHEMA
    } else if history["cleared_through"].as_u64().is_some_and(|id| id > 0)
        || history["cleared"]
            .as_array()
            .is_some_and(|ids| !ids.is_empty())
        || sessions
            .iter()
            .any(|session| session["history_replay"].is_string())
    {
        HISTORY_SCHEMA
    } else {
        SCHEMA
    }
}

/// A successor only takes over from a predecessor speaking a supported wire protocol; anything
/// else is refused so the predecessor keeps serving (and a cold restart stays the fallback).
pub fn check_compat(msg: &Value) -> Result<(), String> {
    let extended = match msg["schema"].as_str() {
        Some(SCHEMA | HISTORY_SCHEMA) => false,
        Some(CLEARANCE_SCHEMA) => true,
        _ => return Err(format!("unsupported handoff schema {}", msg["schema"])),
    };
    let theirs = msg["daemon"]["protocol"].as_u64();
    if theirs != Some(u64::from(crate::proto::VERSION)) {
        return Err(format!(
            "protocol mismatch: predecessor {theirs:?}, this build {}",
            crate::proto::VERSION
        ));
    }
    if !super::restore::supports_handoff_history(msg, extended) {
        return Err("this history format needs a cold restart".into());
    }
    Ok(())
}

/// Successor: take the sessions the old daemon sends. Returns the connection to report on.
pub fn adopt(rt: &Arc<Runtime>, hs: &Path) -> Result<UnixStream, String> {
    let mut conn = UnixStream::connect(hs).map_err(|e| format!("connect {}: {e}", hs.display()))?;
    let _ = conn.set_read_timeout(Some(STEP));
    let _ = conn.set_write_timeout(Some(STEP));
    let fail = |conn: &mut UnixStream, why: String| {
        let _ = write_msg(conn, &json!({"error": why}));
        why
    };
    let mut h = [0u8; 4];
    let (n, mut fds) = recv_with_fds(&conn, &mut h).map_err(|e| e.to_string())?;
    if n != 4 {
        return Err(fail(&mut conn, "short header".into()));
    }
    let msg = read_body(&mut conn, u32::from_be_bytes(h) as usize).map_err(|e| e.to_string())?;
    check_compat(&msg).map_err(|e| fail(&mut conn, e))?;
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
    crate::persistence::restore::history_from_wire(rt, &msg, &adopted);
    write_msg(&mut conn, &json!({"adopted": adopted})).map_err(|e| e.to_string())?;
    let go = read_msg(&mut conn).map_err(|e| e.to_string())?;
    if go["go"] != true {
        return Err("predecessor cancelled the handoff".into());
    }
    Ok(conn)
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

/// Successor: tell the predecessor the public socket is ours.
pub fn serving(conn: &mut UnixStream) {
    let _ = write_msg(conn, &json!({"serving": true}));
}

impl Runtime {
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
        login_shell: bool,
        metadata: SessMeta,
    ) -> Result<(), ErrorBody> {
        let wake = self.session_wake.locked().clone();
        let bell = Arc::clone(&self.screens.bell);
        let start = crate::session::Start {
            cursor: Some(self.cursor_default()),
            ..Default::default()
        };
        let s = crate::session::Session::adopt(fd, pid, cols, rows, replay, start, move || {
            bell.ring();
            if let Some(w) = &wake {
                w();
            }
        })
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
    fn history_clears_require_a_compatible_successor_even_without_marked_cells() {
        let empty = json!({"cleared": [], "cleared_through": 0, "others": {}});
        let named = json!({"cleared": [2], "cleared_through": 0, "others": {}});
        let all = json!({"cleared": [], "cleared_through": 2, "others": {}});
        let extended = json!({"cleared": [], "cleared_through": 0,
            "cleared_ranges": [[2, 4098]], "others": {}});

        assert_eq!(handoff_schema(&[], &empty), SCHEMA);
        assert_eq!(handoff_schema(&[], &named), HISTORY_SCHEMA);
        assert_eq!(handoff_schema(&[], &all), HISTORY_SCHEMA);
        assert_eq!(handoff_schema(&[], &extended), CLEARANCE_SCHEMA);
        assert_eq!(
            handoff_schema(&[json!({"history_replay": ""})], &empty),
            HISTORY_SCHEMA
        );

        for history in [empty, named, all, extended.clone()] {
            let schema = handoff_schema(&[], &history);
            check_compat(&json!({"schema": schema, "daemon": {"protocol": crate::proto::VERSION}, "history": history})).unwrap();
        }
        for (schema, history) in [
            (HISTORY_SCHEMA, extended),
            (
                CLEARANCE_SCHEMA,
                json!({"cleared": [], "cleared_through": 0, "others": {}}),
            ),
            (
                CLEARANCE_SCHEMA,
                json!({"cleared": [], "cleared_through": 0,
                "cleared_ranges": [[2, 4098], [4098, 4099]], "others": {}}),
            ),
        ] {
            assert!(check_compat(&json!({"schema": schema, "daemon": {"protocol": crate::proto::VERSION}, "history": history})).is_err());
        }
    }

    fn meta(endpoint: Value, host: Option<&str>) -> SessMeta {
        let mut s = json!({"session": "s1", "endpoint": endpoint});
        if let Some(h) = host {
            s["host"] = json!(h);
        }
        endpoint_from_wire(&s, SessMeta::default())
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
            false,
            SessMeta::default(),
        )
        .unwrap();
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
