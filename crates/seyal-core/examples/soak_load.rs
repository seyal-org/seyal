//! Sustained-load driver for `scripts/soak.sh` (F17). It runs ONE scenario against a running
//! service for a fixed amount of work (not a fixed time, so two runs do the same thing) and prints
//! one `key=value` summary line. `scripts/soak.sh` measures the service's memory, descriptors,
//! threads and disk around each run and fails on growth past the documented budget.
//!
//! `cargo run --release --locked -p seyal-core --example soak_load -- <scenario> --socket PATH [--scale N]`
//!
//! Scenarios: session-churn, client-churn, event-churn, job-spool, hook-storm, bulk. And
//! `pane-cycles [--cycles N] [--undo-secs N] --pid PID --out CSV`, which samples the service's
//! memory itself because the slope per closed pane is the result (#390).
//! Exit 0: every operation either worked or was refused with a typed, expected error (`busy`,
//! `too_large`). Exit 1: an unexpected failure (a dropped link, an untyped error, a leftover).
//! Exit 64: bad arguments. Not part of `make test`.
use std::{
    io::Write,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc, Barrier,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use seyal_client::{ClientError, screen_client::ScreenFollower};
use seyal_core::client::Client;
use seyal_protocol::{
    Cursor, Frame, Request, encode_frame, limits::BULK_CHUNK_BYTES, screen_sync::b64_encode,
};

#[derive(Default)]
struct Tally {
    ops: AtomicU64,
    expected_refusals: AtomicU64,
    unexpected: AtomicU64,
}

impl Tally {
    /// Counts one call: fine, refused as expected, or a failure worth failing the soak for.
    fn note<T>(&self, what: &str, r: Result<T, ClientError>) -> Option<T> {
        self.ops.fetch_add(1, Relaxed);
        match r {
            Ok(v) => Some(v),
            Err(ClientError::Service(e)) if matches!(e.code.as_str(), "busy" | "too_large") => {
                self.expected_refusals.fetch_add(1, Relaxed);
                None
            }
            Err(e) => {
                self.unexpected.fetch_add(1, Relaxed);
                eprintln!("soak_load: unexpected failure in {what}: {e}");
                None
            }
        }
    }
}

fn connect(sock: &Path) -> Client {
    Client::connect(sock).unwrap_or_else(|e| panic!("connect {}: {e}", sock.display()))
}

fn sleeper() -> Value {
    json!({"argv": ["/bin/sh", "-c", "sleep 100000"]})
}

/// Create and close sessions in waves: hundreds per round.
fn session_churn(sock: &Path, scale: usize, t: &Tally) {
    let mut c = connect(sock);
    let mut open: Vec<String> = vec![];
    for i in 0..60 * scale {
        if let Some(v) = t.note("session.create", c.call("session.create", sleeper()))
            && let Some(id) = v["session"].as_str()
        {
            open.push(id.to_owned());
            // Resizes in a cycle of sizes, including 1x1 and a large grid, on a live shell.
            let (cols, rows) = [(80, 24), (1, 1), (200, 60), (3, 2), (132, 43)][i % 5];
            t.note(
                "session.resize",
                c.call(
                    "session.resize",
                    json!({"session": id, "cols": cols, "rows": rows}),
                ),
            );
            if i % 3 == 0 {
                t.note(
                    "session.send_text",
                    c.call(
                        "session.send_text",
                        json!({"session": id, "text": "echo x\n"}),
                    ),
                );
            }
        }
        if open.len() > 24 {
            let id = open.remove(0);
            t.note(
                "session.close",
                c.call("session.close", json!({"session": id})),
            );
        }
        if i % 25 == 0 {
            t.note("session.list", c.call("session.list", json!({})));
        }
    }
    for id in open {
        t.note(
            "session.close",
            c.call("session.close", json!({"session": id})),
        );
    }
}

/// An abandoned request is still run by the service (its reply fails at the write). Sent faster
/// than it finishes them, they pile up to the in-flight cap and every client then gets `busy`: a
/// pile this driver makes, not a leak. Hold abandoned requests back while the service reports
/// half of its in-flight cap (32) busy, at most 2 s, so the storm stays below the cap.
fn backlog_below_cap(inflight: &AtomicU64) {
    let end = std::time::Instant::now() + Duration::from_secs(2);
    while inflight.load(Relaxed) >= 16 && std::time::Instant::now() < end {
        thread::sleep(Duration::from_millis(2));
    }
}

/// Many clients connecting and disconnecting at once, some abruptly: half a frame, a request
/// whose reply is never read, a long poll abandoned. Threads start each wave together
/// (a reconnect storm).
fn client_churn(sock: &Path, scale: usize, t: &Arc<Tally>) {
    const THREADS: usize = 8;
    let waves = 1000 * scale;
    let gate = Arc::new(Barrier::new(THREADS));
    // The service's own connection gauge (`core.health`), sampled while the storm runs: how many
    // connections it held at most, against its cap, and how many it refused.
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // The last sampled in-flight count: abandoned requests wait for it to fall (below).
    let inflight = Arc::new(AtomicU64::new(0));
    let sampler = {
        let (sock, stop, inflight) = (sock.to_path_buf(), stop.clone(), inflight.clone());
        thread::spawn(move || {
            let mut c = connect(&sock);
            let mut g = [0u64; 6]; // peak open, cap, refused, peak in flight, peak waiting, busy
            while !stop.load(Relaxed) {
                if let Ok(h) = c.call("core.health", json!({})) {
                    let (conn, fl) = (&h["limits"]["connections"], &h["limits"]["in_flight"]);
                    let n = |v: &Value, d: u64| v.as_u64().unwrap_or(d);
                    g[0] = g[0].max(n(&conn["open"], 0));
                    g[1] = n(&conn["max"], g[1]);
                    g[2] = n(&conn["refused"], g[2]);
                    g[3] = g[3].max(n(&fl["now"], 0));
                    inflight.store(n(&fl["now"], 0), Relaxed);
                    g[4] = g[4].max(n(&fl["waiting_now"], 0));
                    g[5] = n(&fl["refused_busy"], g[5]);
                }
                thread::sleep(Duration::from_millis(20));
            }
            eprintln!(
                "client-churn gauge: open connections at most {} of {} (refused {}); in flight at most {}; waiting at most {}; refused busy {}",
                g[0], g[1], g[2], g[3], g[4], g[5]
            );
        })
    };
    let handles: Vec<_> = (0..THREADS)
        .map(|n| {
            let (sock, t, gate, inflight) = (
                sock.to_path_buf(),
                t.clone(),
                gate.clone(),
                inflight.clone(),
            );
            thread::spawn(move || {
                for wave in 0..waves {
                    gate.wait();
                    match (wave + n) % 6 {
                        0 | 1 => {
                            let mut c = connect(&sock);
                            t.note("core.info", c.call("core.info", json!({})));
                        }
                        2 => {
                            // Half a frame, then gone.
                            if let Ok(mut s) = UnixStream::connect(&sock) {
                                let w = encode_frame(
                                    &Frame::Request(Request {
                                        id: 1,
                                        method: "core.info".into(),
                                        params: json!({}),
                                    }),
                                    1 << 20,
                                )
                                .unwrap_or_default();
                                let _ = s.write_all(&w[..w.len() / 2]);
                            }
                            t.ops.fetch_add(1, Relaxed);
                        }
                        3 => {
                            // A request sent and the reply never read.
                            backlog_below_cap(&inflight);
                            if let Ok(mut s) = UnixStream::connect(&sock) {
                                let w = encode_frame(
                                    &Frame::Request(Request {
                                        id: 1,
                                        method: "actions.list".into(),
                                        params: json!({}),
                                    }),
                                    1 << 20,
                                )
                                .unwrap_or_default();
                                let _ = s.write_all(&w);
                            }
                            t.ops.fetch_add(1, Relaxed);
                        }
                        4 => {
                            // A long poll abandoned.
                            backlog_below_cap(&inflight);
                            if let Ok(mut s) = UnixStream::connect(&sock) {
                                let w = encode_frame(
                                    &Frame::Request(Request {
                                        id: 1,
                                        method: "events.poll".into(),
                                        params: json!({"after": 1u64 << 40, "timeout_ms": 30_000}),
                                    }),
                                    1 << 20,
                                )
                                .unwrap_or_default();
                                let _ = s.write_all(&w);
                            }
                            t.ops.fetch_add(1, Relaxed);
                        }
                        _ => {
                            let mut c = connect(&sock);
                            t.note("session.list", c.call("session.list", json!({})));
                        }
                    }
                }
            })
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
    stop.store(true, Relaxed);
    let _ = sampler.join();
}

/// A producer makes events (jobs, sessions) while consumers poll: two keep up and check their
/// cursor; three are slow, asking and never reading, or reading late.
fn event_churn(sock: &Path, scale: usize, t: &Arc<Tally>) {
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut consumers = vec![];
    for _ in 0..2 {
        let (sock, t, done) = (sock.to_path_buf(), t.clone(), done.clone());
        consumers.push(thread::spawn(move || {
            let mut c = connect(&sock);
            let mut cur = Cursor::default();
            while !done.load(Relaxed) {
                if let Some(r) = t.note(
                    "events.poll",
                    c.call("events.poll", cur.resume_params(200, Some(64))),
                ) {
                    let a = cur.apply(&r);
                    if let Some(e) = a.error {
                        t.unexpected.fetch_add(1, Relaxed);
                        eprintln!("soak_load: cursor refused a result: {e}");
                    }
                }
            }
        }));
    }
    for _ in 0..3 {
        let (sock, t, done) = (sock.to_path_buf(), t.clone(), done.clone());
        consumers.push(thread::spawn(move || {
            // Never reads: the replies pile up in the socket until the producer is done.
            let mut held = vec![];
            while !done.load(Relaxed) {
                if let Ok(mut s) = UnixStream::connect(&sock) {
                    let w = encode_frame(
                        &Frame::Request(Request {
                            id: 1,
                            method: "events.poll".into(),
                            params: json!({"after": 0, "limit": 128}),
                        }),
                        1 << 20,
                    )
                    .unwrap_or_default();
                    let _ = s.write_all(&w);
                    held.push(s);
                    t.ops.fetch_add(1, Relaxed);
                }
                if held.len() > 6 {
                    held.remove(0);
                }
                thread::sleep(std::time::Duration::from_millis(20));
            }
        }));
    }
    let mut c = connect(sock);
    for i in 0..40 * scale {
        t.note(
            "job.start",
            c.call(
                "job.start",
                json!({"argv": ["/bin/sh", "-c", "true"], "retain_secs": 1}),
            ),
        );
        if let Some(v) = t.note("session.create", c.call("session.create", sleeper()))
            && let Some(id) = v["session"].as_str()
            && i % 2 == 0
        {
            t.note(
                "session.close",
                c.call("session.close", json!({"session": id})),
            );
        }
        if i % 20 == 0 {
            t.note("session.list", c.call("session.list", json!({})));
        }
    }
    // Close what the producer left.
    if let Some(list) = t.note("session.list", c.call("session.list", json!({})))
        && let Some(a) = list.as_array()
    {
        for s in a {
            if let Some(id) = s["session"].as_str() {
                t.note(
                    "session.close",
                    c.call("session.close", json!({"session": id})),
                );
            }
        }
    }
    done.store(true, Relaxed);
    for h in consumers {
        let _ = h.join();
    }
}

/// Jobs that write more than a spool file keeps (compaction) and more than the whole spool keeps.
fn job_spool(sock: &Path, scale: usize, t: &Tally) {
    let mut c = connect(sock);
    // ~3 MB per job, past the 2 MiB file cap.
    let script = "head -c 3000000 /dev/zero | tr '\\0' 'x' | fold -w 100";
    for i in 0..20 * scale {
        let started = t.note(
            "job.start",
            c.call(
                "job.start",
                json!({"argv": ["/bin/sh", "-c", script], "retain_secs": 1}),
            ),
        );
        if let Some(id) = started.as_ref().and_then(|v| v["job"].as_str()) {
            t.note(
                "job.wait",
                c.call("job.wait", json!({"job": id, "timeout_ms": 20_000})),
            );
            if i % 4 == 0 {
                t.note(
                    "job.log",
                    c.call("job.log", json!({"job": id, "limit": 50})),
                );
            }
        }
        // Each finished job's 3 MB log stays for its `retain_secs` (1 s), so the disk peak is the
        // job rate times that: unpaced, a fast machine kept 25 to 35 logs (75 to 106 MB). Pacing
        // keeps at most about 17 (52 MB) whatever the speed.
        thread::sleep(Duration::from_millis(60));
    }
}

/// Agent hook calls (a subagent starting and stopping) at a rate no agent reaches, with
/// unique ids so unbounded claim tracking would show, and activity reads in between.
fn hook_storm(sock: &Path, scale: usize, t: &Tally) {
    let mut c = connect(sock);
    let made = t.note("pane.new", c.call("pane.new", json!({})));
    let pane = made
        .as_ref()
        .and_then(|v| v["pane"].as_str().map(str::to_owned));
    let session = made
        .as_ref()
        .and_then(|v| v["session"].as_str().map(str::to_owned));
    let (Some(pane), Some(session)) = (pane, session) else {
        t.unexpected.fetch_add(1, Relaxed);
        return;
    };
    for i in 0..1500 * scale {
        let id = format!("sub{}", if i % 5 == 0 { i } else { i % 16 });
        t.note(
            "pane.subagent",
            c.call(
                "pane.subagent",
                json!({"pane": pane, "event": "start", "id": id}),
            ),
        );
        if i % 2 == 0 {
            t.note(
                "pane.subagent",
                c.call(
                    "pane.subagent",
                    json!({"pane": pane, "event": "stop", "id": id}),
                ),
            );
        }
        if i % 40 == 0 {
            t.note("activity.state", c.call("activity.state", json!({})));
        }
    }
    for i in 0..1500 * scale {
        let id = format!("sub{}", if i % 5 == 0 { i } else { i % 16 });
        t.note(
            "pane.subagent",
            c.call(
                "pane.subagent",
                json!({"pane": pane, "event": "stop", "id": id}),
            ),
        );
    }
    // The session, not the pane: closing a pane keeps its session for ten seconds (undo).
    t.note(
        "session.close",
        c.call("session.close", json!({"session": session})),
    );
}

/// Bulk transfers: finished and pasted, cancelled, abandoned mid-way by a dropped connection, and
/// refused for size. None may remain open afterwards.
fn bulk(sock: &Path, scale: usize, t: &Tally) {
    let mut c = connect(sock);
    let session = t
        .note(
            "session.create",
            c.call("session.create", json!({"argv": ["/bin/cat"]})),
        )
        .and_then(|v| v["session"].as_str().map(str::to_owned));
    let Some(session) = session else {
        t.unexpected.fetch_add(1, Relaxed);
        return;
    };
    let chunk = vec![b'a'; BULK_CHUNK_BYTES];
    let data = b64_encode(&chunk);
    for i in 0..120 * scale {
        let total = BULK_CHUNK_BYTES * 3;
        let Some(b) = t.note(
            "bulk begin",
            c.call(
                "bulk.transfer",
                json!({"op": "begin", "kind": "paste", "total": total}),
            ),
        ) else {
            continue;
        };
        let id = b["bulk"].as_str().unwrap_or_default().to_owned();
        match i % 4 {
            0 | 1 => {
                for seq in 0..3 {
                    t.note(
                        "bulk chunk",
                        c.call(
                            "bulk.transfer",
                            json!({"op": "chunk", "bulk": id, "seq": seq, "data": data}),
                        ),
                    );
                }
                t.note(
                    "bulk end",
                    c.call("bulk.transfer", json!({"op": "end", "bulk": id})),
                );
                if i % 4 == 0 {
                    t.note(
                        "session.paste",
                        c.call("session.paste", json!({"session": session, "bulk": id})),
                    );
                } else {
                    t.note(
                        "bulk cancel",
                        c.call("bulk.transfer", json!({"op": "cancel", "bulk": id})),
                    );
                }
            }
            2 => {
                t.note(
                    "bulk chunk",
                    c.call(
                        "bulk.transfer",
                        json!({"op": "chunk", "bulk": id, "seq": 0, "data": data}),
                    ),
                );
                t.note(
                    "bulk cancel",
                    c.call("bulk.transfer", json!({"op": "cancel", "bulk": id})),
                );
            }
            _ => {
                // A second connection starts one and vanishes.
                let mut d = connect(sock);
                if let Some(b2) = t.note(
                    "bulk begin",
                    d.call(
                        "bulk.transfer",
                        json!({"op": "begin", "kind": "paste", "total": total}),
                    ),
                ) {
                    t.note(
                        "bulk chunk",
                        d.call(
                            "bulk.transfer",
                            json!({"op": "chunk", "bulk": b2["bulk"], "seq": 0, "data": data}),
                        ),
                    );
                }
                drop(d);
                t.note(
                    "bulk cancel",
                    c.call("bulk.transfer", json!({"op": "cancel", "bulk": id})),
                );
            }
        }
    }
    t.note(
        "session.close",
        c.call("session.close", json!({"session": session})),
    );
}

/// The value after `name` on the command line.
fn flag(name: &str) -> Option<String> {
    let mut args = std::env::args().skip_while(|a| a != name);
    args.next();
    args.next()
}

fn rss_kb(pid: &str) -> Option<u64> {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", pid])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// Panes made and closed in every cycle, and the lines each one prints (#390).
const CYCLE_PANES: usize = 9;
const CYCLE_LINES: usize = 3000;

/// The workload of #390: open nine panes that each print 3000 lines, close them, sample. One
/// follower stays connected for the whole run and mirrors and sizes every pane, as a window does. Even
/// panes run the program directly, odd ones have it typed into the default shell. One pane stays
/// open throughout, so the tab the others are split from is never closed.
fn pane_cycles(sock: &Path, t: &Tally) {
    let number = |name: &str, or: usize| flag(name).map_or(or, |v| v.parse().expect(name));
    let cycles = number("--cycles", 1100);
    let pid = flag("--pid").expect("--pid");
    let mut out = std::fs::File::create(flag("--out").expect("--out")).expect("sample file");
    writeln!(out, "cycle,rss_kb,sessions,panes,tabs").expect("write sample");
    let mut c = connect(sock);
    if flag("--undo-secs").is_some() {
        let value = number("--undo-secs", 10);
        t.note(
            "settings.set",
            c.call(
                "settings.set",
                json!({"key": "mux.undo_close_secs", "value": value}),
            ),
        );
    }
    let follower = {
        let sock = sock.to_path_buf();
        ScreenFollower::start(move || Client::connect(&sock), || {})
    };
    // The end marker is not spelled in the typed text, whose echo would match otherwise.
    let print = format!(
        "awk 'BEGIN {{ for (i = 0; i < {CYCLE_LINES}; i++) print \"line\", i, \"the quick brown fox jumps over the lazy dog\" }}'; printf 'cycle%s\\n' -printed"
    );
    // `(panes, tabs)` in the layout: both must stay where they started.
    let layout = |c: &mut Client| {
        let v = t.note("layout.get", c.call("layout.get", json!({})));
        let model = v.map(|mut v| v["model"].take()).unwrap_or_default();
        let len = |v: &Value| v.as_array().map_or(0, Vec::len);
        let tabs = model["workspaces"].as_array();
        let tabs = tabs.map_or(0, |w| w.iter().map(|w| len(&w["tabs"])).sum::<usize>());
        (len(&model["panes"]), tabs)
    };
    // A second run against the same service finds the first one's.
    if layout(&mut c).0 == 0 {
        t.note("pane.new", c.call("pane.new", sleeper()));
    }
    for cycle in 1..=cycles {
        let mut open = vec![];
        for n in 0..CYCLE_PANES {
            let params = if n % 2 == 0 {
                json!({"argv": ["/bin/sh", "-c", format!("{print}; exec sleep 100000")]})
            } else {
                json!({})
            };
            let Some(made) = t.note("pane.new", c.call("pane.new", params)) else {
                continue;
            };
            let id = |k: &str| made[k].as_str().unwrap_or_default().to_owned();
            // A window sizes each pane it draws, which also makes it the pane's resize owner.
            t.note(
                "session.resize",
                c.call(
                    "session.resize",
                    json!({"session": id("session"), "cols": 100, "rows": 30, "client": "soak-window"}),
                ),
            );
            if n % 2 != 0 {
                t.note(
                    "session.send_text",
                    c.call(
                        "session.send_text",
                        json!({"session": id("session"), "text": format!("{print}\n")}),
                    ),
                );
            }
            open.push((id("pane"), id("session")));
        }
        if open.is_empty() {
            // Not a cycle to measure, and the next ones would fail the same way.
            eprintln!("soak_load: cycle {cycle}: no pane could be opened");
            return;
        }
        follower.follow(open.iter().map(|(_, s)| s.clone()).collect());
        for (_, session) in &open {
            let waited = t.note(
                "session.wait",
                c.call(
                    "session.wait",
                    json!({"session": session, "contains": "cycle-printed", "timeout_ms": 10_000}),
                ),
            );
            if waited.is_some_and(|w| w["matched"] != true) {
                t.unexpected.fetch_add(1, Relaxed);
                eprintln!("soak_load: cycle {cycle}: {session} did not finish printing");
            }
        }
        follower.follow(vec![]);
        for (pane, _) in open {
            t.note(
                "pane.close",
                c.call("pane.close", json!({"pane": pane, "confirm": true})),
            );
        }
        if cycle % 5 == 0 || cycle == cycles {
            let listed = t.note("session.list", c.call("session.list", json!({})));
            let sessions = listed.map_or(0, |v| v.as_array().map_or(0, Vec::len));
            let (panes, tabs) = layout(&mut c);
            let Some(rss) = rss_kb(&pid) else {
                t.unexpected.fetch_add(1, Relaxed);
                eprintln!("soak_load: no process {pid} at cycle {cycle}");
                return;
            };
            writeln!(out, "{cycle},{rss},{sessions},{panes},{tabs}").expect("write sample");
        }
    }
}

/// What must be true after every scenario, whatever it did.
fn leftovers(sock: &Path, t: &Tally) {
    let mut c = connect(sock);
    // Dropped connections are cleaned up by the service on its own schedule: give it a bounded
    // number of polls, not a fixed sleep.
    for _ in 0..200 {
        let h = c.call("core.health", json!({})).unwrap_or(Value::Null);
        if h["bulk_transfers"].as_u64() == Some(0) {
            return;
        }
        thread::sleep(std::time::Duration::from_millis(50));
    }
    t.unexpected.fetch_add(1, Relaxed);
    eprintln!("soak_load: bulk transfers still open after the scenario");
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(scenario), Some(sock)) = (
        args.first().filter(|a| !a.starts_with("--")),
        args.iter()
            .position(|a| a == "--socket")
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from),
    ) else {
        eprintln!(
            "usage: soak_load <session-churn|client-churn|event-churn|job-spool|hook-storm|bulk|pane-cycles> --socket PATH [--scale N]"
        );
        return ExitCode::from(64);
    };
    let scale: usize = args
        .iter()
        .position(|a| a == "--scale")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .max(1);
    let t = Arc::new(Tally::default());
    match scenario.as_str() {
        "session-churn" => session_churn(&sock, scale, &t),
        "client-churn" => client_churn(&sock, scale, &t),
        "event-churn" => event_churn(&sock, scale, &t),
        "job-spool" => job_spool(&sock, scale, &t),
        "hook-storm" => hook_storm(&sock, scale, &t),
        "bulk" => bulk(&sock, scale, &t),
        "pane-cycles" => pane_cycles(&sock, &t),
        other => {
            eprintln!("unknown scenario {other}");
            return ExitCode::from(64);
        }
    }
    leftovers(&sock, &t);
    let (ops, refused, bad) = (
        t.ops.load(Relaxed),
        t.expected_refusals.load(Relaxed),
        t.unexpected.load(Relaxed),
    );
    println!("scenario={scenario} scale={scale} ops={ops} refused={refused} unexpected={bad}");
    if bad == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
