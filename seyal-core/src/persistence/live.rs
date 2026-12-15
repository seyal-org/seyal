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
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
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
    engine::api::{BOLD, Cell, ITALIC, STRIKE, Screen, UNDERLINE, WIDE},
    proto::ErrorBody,
    runtime::state::SessMeta,
    runtime::{CallResult, Runtime, err},
};

const SCHEMA: &str = "seyal.handoff.live/1";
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
    let mut o = String::from("\x1b[0m");
    if s.alt_screen {
        o.push_str("\x1b[?1049h");
    }
    o.push_str("\x1b[2J\x1b[H");
    let clean: String = s
        .title
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    if !clean.is_empty() {
        o.push_str(&format!("\x1b]2;{clean}\x07"));
    }
    let blank = |c: &Cell| {
        (c.text.is_empty() || c.text == " ") && c.bg == s.background && c.flags & UNDERLINE == 0
    };
    let mut last: Option<(crate::engine::api::Rgb, crate::engine::api::Rgb, u8)> = None;
    for (i, row) in s.rows.iter().enumerate() {
        if i > 0 {
            o.push_str("\r\n");
        }
        let end = row.iter().rposition(|c| !blank(c)).map_or(0, |p| p + 1);
        let mut skip = false;
        for c in &row[..end] {
            if std::mem::take(&mut skip) && c.text.is_empty() {
                continue;
            }
            let key = (c.fg, c.bg, c.flags & (BOLD | ITALIC | UNDERLINE | STRIKE));
            if last != Some(key) {
                o.push_str(&format!(
                    "\x1b[0{}{}{}{};38;2;{};{};{};48;2;{};{};{}m",
                    if key.2 & BOLD != 0 { ";1" } else { "" },
                    if key.2 & ITALIC != 0 { ";3" } else { "" },
                    if key.2 & UNDERLINE != 0 { ";4" } else { "" },
                    if key.2 & STRIKE != 0 { ";9" } else { "" },
                    c.fg.0,
                    c.fg.1,
                    c.fg.2,
                    c.bg.0,
                    c.bg.1,
                    c.bg.2
                ));
                last = Some(key);
            }
            o.push_str(if c.text.is_empty() { " " } else { &c.text });
            skip = c.flags & WIDE != 0;
        }
    }
    o.push_str("\x1b[0m");
    match s.cursor {
        Some(c) => o.push_str(&format!("\x1b[{};{}H", c.y + 1, c.x + 1)),
        None => o.push_str("\x1b[?25l"),
    }
    o
}

fn send_with_fds(sock: &UnixStream, data: &[u8], fds: &[RawFd]) -> std::io::Result<()> {
    let bytes = std::mem::size_of_val(fds);
    // SAFETY: CMSG_SPACE/CMSG_LEN are pure size computations.
    let (space, len) = unsafe { (libc::CMSG_SPACE(bytes as u32), libc::CMSG_LEN(bytes as u32)) };
    // u64 storage keeps the control buffer aligned for cmsghdr.
    let mut cbuf = vec![0u64; (space as usize).div_ceil(8)];
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut _,
        iov_len: data.len(),
    };
    // SAFETY: all-zero is a valid msghdr; the fields set below point at buffers that outlive the
    // sendmsg call; the cmsg header is written inside `cbuf`, which holds `space` bytes, and the
    // descriptors are copied into its data area of `bytes` bytes.
    let n = unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = cbuf.as_mut_ptr().cast();
        msg.msg_controllen = space as _;
        let c = libc::CMSG_FIRSTHDR(&msg);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = len as _;
        std::ptr::copy_nonoverlapping(fds.as_ptr().cast::<u8>(), libc::CMSG_DATA(c), bytes);
        libc::sendmsg(sock.as_raw_fd(), &msg, 0)
    };
    if n < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if n as usize != data.len() {
        return Err(std::io::Error::other("short sendmsg"));
    }
    Ok(())
}

fn recv_with_fds(sock: &UnixStream, buf: &mut [u8]) -> std::io::Result<(usize, Vec<OwnedFd>)> {
    // SAFETY: pure size computation.
    let space = unsafe { libc::CMSG_SPACE((MAX_FDS * std::mem::size_of::<RawFd>()) as u32) };
    let mut cbuf = vec![0u64; (space as usize).div_ceil(8)];
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: buf.len(),
    };
    let mut fds = vec![];
    // SAFETY: as in send; the kernel fills `cbuf`; every SCM_RIGHTS descriptor it installed is
    // wrapped in an OwnedFd exactly once, so each is closed on every path.
    let (n, flags) = unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = cbuf.as_mut_ptr().cast();
        msg.msg_controllen = space as _;
        // Linux closes the received descriptors on exec atomically; elsewhere the fcntl below
        // does it a moment later (a fork in between could inherit one).
        #[cfg(target_os = "linux")]
        let recv_flags = libc::MSG_CMSG_CLOEXEC;
        #[cfg(not(target_os = "linux"))]
        let recv_flags = 0;
        let n = libc::recvmsg(sock.as_raw_fd(), &mut msg, recv_flags);
        if n < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let count = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize)
                    / std::mem::size_of::<RawFd>();
                let data = libc::CMSG_DATA(c).cast::<RawFd>();
                for i in 0..count {
                    let fd = std::ptr::read_unaligned(data.add(i));
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                    fds.push(OwnedFd::from_raw_fd(fd));
                }
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
        (n as usize, msg.msg_flags)
    };
    if flags & libc::MSG_CTRUNC != 0 {
        return Err(std::io::Error::other("descriptors were truncated"));
    }
    Ok((n, fds))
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
    // SAFETY: getuid has no preconditions.
    let me = unsafe { libc::getuid() };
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
    let mut parts = vec![];
    let mut sessions = vec![];
    let live: Vec<(String, Arc<crate::session::Session>)> = rt
        .sessions
        .locked()
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (id, s) in &live {
        let snap = s.snapshot();
        if snap.exited {
            continue;
        }
        let Some((fd, cols, rows, pid)) = s.handoff_parts() else {
            continue;
        };
        parts.push(fd);
        sessions.push(
            json!({"session": id, "pid": pid, "cols": cols, "rows": rows,
            "generation": s.generation(), "replay": replay(&snap.screen)}),
        );
    }
    if sessions.is_empty() {
        return Err(err(
            "not_found",
            "no live sessions to hand off; core.stop {restart:true} is the cold restart",
        ));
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
    // SAFETY: getuid has no preconditions.
    if crate::peer::peer_uid_of(&conn) != Some(unsafe { libc::getuid() }) {
        return Err(abort(&mut child, "handoff peer is another user".into()));
    }
    let body = serde_json::to_vec(
        &json!({"schema": SCHEMA, "daemon": {"version": env!("CARGO_PKG_VERSION"),
        "protocol": crate::proto::VERSION, "pid": std::process::id()}, "sessions": sessions}),
    )
    .map_err(|e| bad(e.to_string()))?;
    let go: Result<(), String> = (|| {
        send_with_fds(&conn, &(body.len() as u32).to_be_bytes(), &parts)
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

/// A successor only takes over from a predecessor speaking the same wire protocol; anything
/// else is refused so the predecessor keeps serving (and a cold restart stays the fallback).
pub fn check_compat(msg: &Value) -> Result<(), String> {
    if msg["schema"] != SCHEMA {
        return Err(format!("unsupported handoff schema {}", msg["schema"]));
    }
    let theirs = msg["daemon"]["protocol"].as_u64();
    if theirs != Some(u64::from(crate::proto::VERSION)) {
        return Err(format!(
            "protocol mismatch: predecessor {theirs:?}, this build {}",
            crate::proto::VERSION
        ));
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
        // SAFETY: isatty and kill(…, 0) only inspect a valid descriptor / existence.
        let ok = !id.is_empty()
            && id.len() <= 128
            && pid > 1
            && cols > 0
            && rows > 0
            && unsafe { libc::isatty(fd.as_raw_fd()) == 1 && libc::kill(pid, 0) == 0 };
        if !ok {
            return Err(fail(
                &mut conn,
                format!("session {id:?} is not a live terminal"),
            ));
        }
        rt.adopt_session(
            id,
            fd,
            pid,
            cols,
            rows,
            s["replay"].as_str().unwrap_or("").as_bytes(),
        )
        .map_err(|e| fail(&mut conn, e.message))?;
        rt.st.meta.locked().insert(
            id.to_string(),
            SessMeta {
                origin: Some("handed_off"),
                note: Some("live handoff; the original process continues".into()),
                ..Default::default()
            },
        );
        adopted.push(id.to_string());
    }
    write_msg(&mut conn, &json!({"adopted": adopted})).map_err(|e| e.to_string())?;
    let go = read_msg(&mut conn).map_err(|e| e.to_string())?;
    if go["go"] != true {
        return Err("predecessor cancelled the handoff".into());
    }
    Ok(conn)
}

/// Successor: tell the predecessor the public socket is ours.
pub fn serving(conn: &mut UnixStream) {
    let _ = write_msg(conn, &json!({"serving": true}));
}

impl Runtime {
    pub(crate) fn adopt_session(
        &self,
        id: &str,
        fd: OwnedFd,
        pid: i32,
        cols: u16,
        rows: u16,
        replay: &[u8],
    ) -> Result<(), ErrorBody> {
        let wake = self.session_wake.locked().clone();
        let bell = Arc::clone(&self.screens.bell);
        let s = crate::session::Session::adopt(fd, pid, cols, rows, replay, move || {
            bell.ring();
            if let Some(w) = &wake {
                w();
            }
        })
        .map_err(|e| err("spawn_failed", e.to_string()))?;
        self.sessions.locked().insert(id.to_string(), Arc::new(s));
        Ok(())
    }
}
