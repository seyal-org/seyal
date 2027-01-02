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
    io::Write,
    os::{
        fd::{AsFd, OwnedFd},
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
#[path = "live_wire.rs"]
mod wire;
use crate::managed_service as managed;
use socket_rollback::SocketRollback;
use wire::{read_body, read_msg, recv_with_fds, send_with_fds, write_msg};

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
    // A workflow run in its pane is followed by a worker of this process and its reports are
    // read from a private directory; neither can cross to a successor.
    if rt
        .workflows
        .pane_sessions()
        .iter()
        .any(|session| rt.session(session).is_some_and(|s| !s.snapshot().exited))
    {
        return Err(err(
            "busy",
            "live handoff is unavailable while a workflow run is live in a pane; use a cold restart",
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
        if let Some(reporting) = s
            .reporting_handoff()
            .map_err(|_| bad("could not read shell reporting state of a live session"))?
        {
            session["command_reporting"] = serde_json::to_value(reporting)
                .map_err(|_| bad("could not encode shell reporting state"))?;
        }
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
    let held_panes: Vec<Value> = {
        let model = rt.model.locked();
        offered_ids
            .iter()
            .filter_map(|id| {
                model
                    .reserved_pane(id)
                    .map(|pane| json!({"session": id, "pane": pane}))
            })
            .collect()
    };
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
    // What waits for agents and was not sent is on disk before the successor starts.
    rt.persist_waiting();

    let history = super::restore::history_to_wire(rt);
    let mut envelope = json!({"schema": SCHEMA, "daemon": {"version": env!("CARGO_PKG_VERSION"),
        "protocol": crate::proto::VERSION, "pid": std::process::id(),
        "channel": seyal_client::channel::DIR}, "sessions": sessions,
        "pane_grants": pane_grants, "held_panes": held_panes, "agent_adoption": agent_adoption, "history": history,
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
    if agent_adoption.needs_receipt_support() && hello["agent_receipts"] != true {
        return Err(abort(
            &mut child,
            "The new service cannot carry the current task receipts or renamed agents. The current service is still running. Read any task results you need, then use a cold restart.".into(),
        ));
    }
    if agent_adoption.has_task_reply_parents() && hello["task_reply_parents"] != true {
        return Err(abort(
            &mut child,
            "The new service cannot preserve the submitting panes’ access to task replies. The current service is still running.".into(),
        ));
    }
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
    if sessions
        .iter()
        .any(|s| s.get("command_reporting").is_some())
        && hello["command_reporting"] != true
    {
        return Err(abort(
            &mut child,
            "successor does not preserve shell reporting".into(),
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
            "grant_work": true, "command_reporting": true, "agent_receipts": true,
            "task_reply_parents": true, "managed_service": managed::enabled()}),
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
            (
                s["generation"].as_u64().unwrap_or(0),
                s.get("command_reporting")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(|_| fail(&mut conn, "invalid shell reporting state".into()))?,
            ),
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
    // The ids held for hidden agents travel with them (an older predecessor sends none, and
    // the receipts of their tokens then refuse the handoff as before).
    if let Some(held) = msg["held_panes"].as_array() {
        let mut model = rt.model.locked();
        for row in held.iter().take(adopted.len()) {
            if let (Some(session), Some(pane)) = (row["session"].as_str(), row["pane"].as_str())
                && adopted.iter().any(|a| a == session)
                && pane.len() <= 24
            {
                model.adopt_held(session, pane);
            }
        }
    }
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
                .map(|pane| pane.id.clone())
                // A hidden agent keeps the id held for it; its token names that id.
                .or_else(|| model.reserved_pane(session).map(str::to_owned));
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
        handoff: (u64, Option<crate::session::ReportingHandoff>),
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
            handoff,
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
mod endpoint_tests;
