//! Core performance measurements with budgets (SEC-012). The daemon is the real `seyald`
//! binary; clients use the real socket. Budgets are deliberately loose multiples of what this
//! machine measures, so a loaded or slower host passes while a regression of an order of
//! magnitude fails. Every run prints the measured figures (`--nocapture`) and the host, and
//! `docs/perf-core.md` records the reference run.
mod common;

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::client::Client;

/// Budgets: (name, limit). Latencies in ms, sizes in KiB, rates in MiB/s.
const STARTUP_MS: f64 = 3000.0;
const RPC_P50_MS: f64 = 2.0;
const RPC_P99_MS: f64 = 50.0;
const ECHO_P50_MS: f64 = 20.0;
const ECHO_P99_MS: f64 = 250.0;
const IDLE_RSS_KIB: u64 = 64 * 1024;
const IDLE_CPU_PCT: f64 = 2.0;
const FLOOD_MIB_S: f64 = 2.0;
const FLOOD_RPC_P99_MS: f64 = 200.0;
const PER_SESSION_RSS_KIB: u64 = 3 * 1024;
const SESSION_CREATE_MS: f64 = 100.0;
/// Growth of the daemon's memory while 120 slow clients each hold four unread `actions.list`.
const SLOW_CLIENTS_RSS_KIB: u64 = 256 * 1024;

/// The measurements run one at a time, so one test's load never shows in another's figures.
static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn alone() -> std::sync::MutexGuard<'static, ()> {
    ALONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sybench-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    d
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() as f64 - 1.0) * p).round() as usize]
}

fn ps(pid: u32, field: &str) -> String {
    let o = Command::new("ps")
        .args(["-o", &format!("{field}="), "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn cpu_secs(pid: u32) -> f64 {
    let t = ps(pid, "cputime");
    t.split(':').fold(0.0, |a, p| {
        a * 60.0 + p.replace(',', ".").parse::<f64>().unwrap_or(0.0)
    })
}

struct Daemon {
    child: Child,
    sock: PathBuf,
}
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(name: &str) -> (Daemon, f64) {
    let d = tmp(name);
    let sock = d.join("core.sock");
    let t = Instant::now();
    let child = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(&sock)
        .env("XDG_STATE_HOME", &d)
        .env("HOME", &d)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    loop {
        if let Ok(mut c) = Client::connect(&sock)
            && c.call("core.info", json!({})).is_ok()
        {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "daemon did not start"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    (Daemon { child, sock }, t.elapsed().as_secs_f64() * 1000.0)
}

fn rpc_latencies(c: &mut Client, n: usize) -> Vec<f64> {
    (0..n)
        .map(|_| {
            let t = Instant::now();
            c.call("core.info", json!({})).unwrap();
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect()
}

#[test]
fn the_daemon_meets_its_startup_latency_idle_flood_and_many_session_budgets() {
    let _alone = alone();
    let (d, startup) = start("main");
    let pid = d.child.id();
    let mut c = Client::connect(&d.sock).unwrap();
    println!("host: {} {}", std::env::consts::OS, std::env::consts::ARCH);
    println!("startup_ms {startup:.1}");
    assert!(startup < STARTUP_MS, "startup {startup} ms");

    // Idle: RSS and CPU over a quiet window.
    let rss0: u64 = ps(pid, "rss").parse().unwrap();
    let (cpu_a, t_a) = (cpu_secs(pid), Instant::now());
    std::thread::sleep(Duration::from_secs(4));
    let idle_pct = (cpu_secs(pid) - cpu_a) / t_a.elapsed().as_secs_f64() * 100.0;
    println!("idle_rss_kib {rss0}  idle_cpu_pct {idle_pct:.2}");
    assert!(rss0 < IDLE_RSS_KIB, "idle rss {rss0} KiB");
    assert!(idle_pct < IDLE_CPU_PCT, "idle cpu {idle_pct}%");

    // Request round trip.
    let mut l = rpc_latencies(&mut c, 2000);
    let (p50, p99) = (pct(&mut l, 0.5), pct(&mut l, 0.99));
    println!("rpc_p50_ms {p50:.3}  rpc_p99_ms {p99:.3}");
    assert!(p50 < RPC_P50_MS && p99 < RPC_P99_MS, "rpc {p50} / {p99}");

    // Input latency: a key typed into `cat` comes back on the screen.
    let s = c
        .call("session.create", json!({"argv":["/bin/cat"]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    std::thread::sleep(Duration::from_millis(300));
    let mut echo = vec![];
    for i in 0..60 {
        let tag = format!("k{i:03}");
        let gen_ = c.call("session.read", json!({"session": s})).unwrap()["generation"]
            .as_u64()
            .unwrap();
        let t = Instant::now();
        c.call("session.send_text", json!({"session": s, "text": tag}))
            .unwrap();
        let r = c
            .call(
                "session.wait",
                json!({"session": s, "contains": tag, "after": gen_, "timeout_ms": 5000}),
            )
            .unwrap();
        assert!(r["timed_out"] != true, "{tag} never showed");
        echo.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let (e50, e99) = (pct(&mut echo, 0.5), pct(&mut echo, 0.99));
    println!("input_echo_p50_ms {e50:.2}  input_echo_p99_ms {e99:.2}");
    assert!(e50 < ECHO_P50_MS && e99 < ECHO_P99_MS, "echo {e50} / {e99}");
    c.call("session.close", json!({"session": s})).unwrap();

    // Heavy output: 64 MiB through a PTY while the API stays responsive.
    let flood = c
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","head -c 67108864 /dev/zero | tr '\\0' 'x'"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let t = Instant::now();
    let mut during = vec![];
    let mut c2 = Client::connect(&d.sock).unwrap();
    loop {
        during.extend(rpc_latencies(&mut c2, 20));
        let r = c
            .call(
                "session.wait",
                json!({"session": flood, "until_exit": true, "timeout_ms": 50}),
            )
            .unwrap();
        if r["timed_out"] != true {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(120),
            "flood did not finish"
        );
    }
    let secs = t.elapsed().as_secs_f64();
    let rate = 64.0 / secs;
    let f99 = pct(&mut during, 0.99);
    println!(
        "flood_mib_s {rate:.1}  rpc_during_flood_p99_ms {f99:.2}  samples {}",
        during.len()
    );
    assert!(rate > FLOOD_MIB_S, "flood {rate} MiB/s");
    assert!(f99 < FLOOD_RPC_P99_MS, "rpc during flood p99 {f99}");
    c.call("session.close", json!({"session": flood})).unwrap();

    // Many sessions: creation time and memory per session.
    std::thread::sleep(Duration::from_millis(500));
    let before: u64 = ps(pid, "rss").parse().unwrap();
    let mut create = vec![];
    for _ in 0..64 {
        let t = Instant::now();
        c.call(
            "session.create",
            json!({"argv":["/bin/sh","-c","sleep 60"]}),
        )
        .unwrap();
        create.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    std::thread::sleep(Duration::from_millis(500));
    let after: u64 = ps(pid, "rss").parse().unwrap();
    let per = (after.saturating_sub(before)) / 64;
    let c99 = pct(&mut create, 0.99);
    let list_t = Instant::now();
    let n = c
        .call("session.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .len();
    println!(
        "sessions {n}  per_session_rss_kib {per}  create_p99_ms {c99:.1}  list_ms {:.2}",
        list_t.elapsed().as_secs_f64() * 1000.0
    );
    assert!(n >= 64);
    assert!(per < PER_SESSION_RSS_KIB, "per session {per} KiB");
    assert!(c99 < SESSION_CREATE_MS, "create p99 {c99}");
    // A window's 5 s restore poll at 64 sessions (#147): always one `session.list`; the full set
    // (`settings.get`, `restore.summary`, `resume.list` as well) only while a pane is
    // agent_unavailable. Measured, not budgeted: daemon CPU per poll and its share of 5 s.
    const POLLS: usize = 200;
    const POLL_EVERY_MS: f64 = 5000.0;
    let mut timed = |calls: &[(&str, Value)]| {
        let cpu = cpu_secs(pid);
        let mut ms = Vec::with_capacity(POLLS);
        for _ in 0..POLLS {
            let t = Instant::now();
            for (method, params) in calls {
                let _: Value = c.call(method, params.clone()).unwrap();
            }
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let cpu_ms = (cpu_secs(pid) - cpu) * 1000.0 / POLLS as f64;
        (pct(&mut ms, 0.5), pct(&mut ms, 0.99), cpu_ms)
    };
    let (list50, list99, list_cpu) = timed(&[("session.list", json!({}))]);
    let (full50, full99, full_cpu) = timed(&[
        ("session.list", json!({})),
        ("settings.get", json!({"key": "core.restore_card"})),
        ("restore.summary", json!({})),
        ("resume.list", json!({})),
    ]);
    println!(
        "poll_list_p50_ms {list50:.3}  poll_list_p99_ms {list99:.3}  poll_full_p50_ms {full50:.3}  poll_full_p99_ms {full99:.3}  cpu_ms_per_poll {list_cpu:.3}  cpu_ms_per_full_poll {full_cpu:.3}  duty_pct {:.4}  full_duty_pct {:.4}",
        list_cpu / POLL_EVERY_MS * 100.0,
        full_cpu / POLL_EVERY_MS * 100.0
    );
    // Background load: 64 idle sessions, 16 idle connections and one client sleeping in a
    // long poll cost (almost) nothing: the daemon wakes only for its own sweepers.
    let idle: Vec<Client> = (0..16).map(|_| Client::connect(&d.sock).unwrap()).collect();
    let sock = d.sock.clone();
    let poller = std::thread::spawn(move || {
        let mut c = Client::connect(&sock).unwrap();
        let _ = c.poll_events(u64::MAX / 2, 4000);
    });
    std::thread::sleep(Duration::from_millis(500));
    let (cpu_a, t_a) = (cpu_secs(pid), Instant::now());
    std::thread::sleep(Duration::from_secs(4));
    let busy_idle = (cpu_secs(pid) - cpu_a) / t_a.elapsed().as_secs_f64() * 100.0;
    println!("idle_cpu_pct_with_64_sessions_16_clients_1_long_poll {busy_idle:.2}");
    assert!(busy_idle < IDLE_CPU_PCT, "background idle cpu {busy_idle}%");
    let _ = poller.join();
    drop(idle);
    let _: Value = c.call("core.health", json!({})).unwrap();
}

/// A raw connection to the daemon's socket (no negotiation), retrying a full listen queue.
fn raw(sock: &std::path::Path) -> std::os::unix::net::UnixStream {
    let t = Instant::now();
    loop {
        match std::os::unix::net::UnixStream::connect(sock) {
            Ok(c) => return c,
            Err(e) => {
                assert!(t.elapsed() < Duration::from_secs(30), "connect: {e}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

fn frame(id: u64, method: &str, params: Value) -> Vec<u8> {
    let body = serde_json::to_vec(&json!({"id": id, "method": method, "params": params})).unwrap();
    let mut w = (body.len() as u32).to_be_bytes().to_vec();
    w.extend_from_slice(&body);
    w
}

/// Time from typing `tag` into `s` (a `cat`) to seeing it on screen, observed by reading the
/// screen (a control request) rather than `session.wait`, whose wait slots are all taken here.
fn echo_ms(c: &mut Client, s: &str, tag: &str) -> f64 {
    let t = Instant::now();
    // A line each, so a tag never wraps across the screen edge.
    c.call(
        "session.send_text",
        json!({"session": s, "text": format!("{tag}\n")}),
    )
    .unwrap();
    loop {
        let r = c.call("session.read", json!({"session": s})).unwrap();
        if r["text"].as_str().is_some_and(|x| x.contains(tag)) {
            return t.elapsed().as_secs_f64() * 1000.0;
        }
        assert!(t.elapsed() < Duration::from_secs(10), "{tag} never showed");
    }
}

/// F10 fairness: a small control request and terminal output stay inside the same budgets as on
/// an idle daemon (`RPC_P50_MS`/`RPC_P99_MS`, `ECHO_P50_MS`/`ECHO_P99_MS`) while, all at once,
/// 8 clients pipeline `actions.list` (about 340 KiB each) and never read, 8 clients trickle a
/// frame one byte at a time, a client pastes 1 MiB through `bulk.transfer` in a loop, and every
/// waiting slot (96) holds a screen wait. `docs/perf-core.md` records the reference run.
#[test]
fn control_and_terminal_output_keep_their_budgets_under_slow_bulk_and_waiting_clients() {
    let _alone = alone();
    use std::{
        io::Write,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        },
    };
    let (d, _) = start("fair");
    let stop = Arc::new(AtomicBool::new(false));
    let pastes = Arc::new(AtomicU64::new(0));
    let mut load = vec![];
    // Slow readers: their replies fill the socket and wait on the write deadline.
    for _ in 0..8 {
        let (sock, stop) = (d.sock.clone(), stop.clone());
        load.push(std::thread::spawn(move || {
            while !stop.load(Relaxed) {
                let mut c = raw(&sock);
                for id in 0..64u64 {
                    if stop.load(Relaxed)
                        || c.write_all(&frame(id, "actions.list", json!({}))).is_err()
                    {
                        break;
                    }
                }
                // Held unread until just after the service's write deadline (15 s) cuts it, then
                // a fresh one, so the load lasts the whole run.
                let held = Instant::now();
                while !stop.load(Relaxed) && held.elapsed() < Duration::from_secs(16) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                drop(c);
            }
        }));
    }
    // Slow frame writers: a header, then one byte every 100 ms, until the frame deadline.
    for _ in 0..8 {
        let (sock, stop) = (d.sock.clone(), stop.clone());
        load.push(std::thread::spawn(move || {
            while !stop.load(Relaxed) {
                let mut c = raw(&sock);
                let whole = frame(1, "core.info", json!({"pad": "x".repeat(900)}));
                for b in whole.iter().take(whole.len() - 1) {
                    if stop.load(Relaxed) || c.write_all(std::slice::from_ref(b)).is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }));
    }
    // Every waiting slot: screen waits on a quiet session for text that never comes (an event
    // poll would be answered by the first event the load emits).
    let quiet = Client::connect(&d.sock)
        .unwrap()
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 600"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let mut pollers = vec![];
    for i in 0..96u64 {
        let mut c = raw(&d.sock);
        c.write_all(&frame(
            i,
            "session.wait",
            json!({"session": quiet, "contains": "never-shown", "timeout_ms": 60_000}),
        ))
        .unwrap();
        pollers.push(c);
    }
    // Bulk: 1 MiB pastes through chunked transfers, one after another.
    let mut setup = Client::connect(&d.sock).unwrap();
    let sink = setup
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "cat > /dev/null"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    {
        let (sock, stop, pastes) = (d.sock.clone(), stop.clone(), pastes.clone());
        load.push(std::thread::spawn(move || {
            let mut c = Client::connect(&sock).unwrap();
            let text = "p".repeat(1024 * 1024 - 64);
            while !stop.load(Relaxed) {
                let r = seyal_client::bulk::paste(
                    &mut |m, p| {
                        c.call(m, p).map_err(|e| match e {
                            seyal_client::ClientError::Service(b) => b,
                            other => seyal_protocol::ErrorBody::new("link", other.to_string()),
                        })
                    },
                    &sink,
                    &text,
                    true,
                );
                if r.is_ok() {
                    pastes.fetch_add(1, Relaxed);
                }
            }
        }));
    }
    let echo_s = setup
        .call("session.create", json!({"argv": ["/bin/cat"]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    // Let the load settle: the waiting pool is full and the slow clients hold their slots.
    let t = Instant::now();
    loop {
        let h = setup.call("core.health", json!({})).unwrap();
        let waiting = h["limits"]["in_flight"]["waiting_now"]
            .as_u64()
            .unwrap_or(0);
        if waiting >= 96 && pastes.load(Relaxed) >= 1 {
            break;
        }
        assert!(
            // The waits ask for 60 s: settling (at most 20 s) and the 20 s window stay inside.
            t.elapsed() < Duration::from_secs(20),
            "load did not build: {h}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // Sample for 20 s, past the service's 15 s write and frame deadlines, so the slow clients'
    // connections are cut and replaced while measuring.
    let mut c = Client::connect(&d.sock).unwrap();
    let (mut l, mut echo, window) = (vec![], vec![], Instant::now());
    let pastes_before = pastes.load(Relaxed);
    let mut i = 0;
    while window.elapsed() < Duration::from_secs(20) {
        l.extend(rpc_latencies(&mut c, 100));
        echo.push(echo_ms(&mut c, &echo_s, &format!("e{i:05}")));
        i += 1;
        std::thread::sleep(Duration::from_millis(5));
    }
    let health = c.call("core.health", json!({})).unwrap();
    let frames = &health["limits"]["frames"];
    // The load was real: slow writers hit the frame deadline, slow readers the write deadline,
    // and the wait slots stayed full.
    assert!(frames["read_timeouts"].as_u64() > Some(0), "{health}");
    assert!(frames["write_timeouts"].as_u64() > Some(0), "{health}");
    assert_eq!(health["limits"]["in_flight"]["waiting_now"], 96, "{health}");
    stop.store(true, Relaxed);
    drop(pollers);
    let (p50, p99) = (pct(&mut l, 0.5), pct(&mut l, 0.99));
    let (e50, e99) = (pct(&mut echo, 0.5), pct(&mut echo, 0.99));
    println!(
        "under_load rpc_p50_ms {p50:.3} rpc_p99_ms {p99:.3} (n {}) echo_p50_ms {e50:.2} echo_p99_ms {e99:.2} (n {}) pastes_in_window {} limits {}",
        l.len(),
        echo.len(),
        pastes.load(Relaxed) - pastes_before,
        health["limits"]
    );
    assert!(
        p50 < RPC_P50_MS && p99 < RPC_P99_MS,
        "rpc under load {p50} / {p99}"
    );
    assert!(
        e50 < ECHO_P50_MS && e99 < ECHO_P99_MS,
        "echo under load {e50} / {e99}"
    );
    drop(d);
    for h in load {
        let _ = h.join();
    }
}

/// Peak resident memory of `pid` in KiB: the high-water mark on Linux, the current size elsewhere
/// (macOS `ps` reports no peak, so read it while the load is held).
fn peak_rss(pid: u32) -> u64 {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("VmHWM:"))
                .and_then(|v| v.split_whitespace().next()?.parse().ok())
        })
        .unwrap_or_else(|| ps(pid, "rss").parse().unwrap_or(0))
}

/// F10 memory under slow clients, on the real service binary: with 16 sessions already running
/// (more than eight threads before the load, which is when glibc would fix its arena limit), 120
/// clients each pipeline four `actions.list` requests and never read. The daemon's peak memory
/// stays bounded (`docs/limits.md`); on Linux with glibc that needs the arena cap `seyald` sets
/// first in `main`, without which this load kept about 630 MiB of freed replies resident.
#[test]
fn the_service_binary_keeps_slow_clients_memory_bounded() {
    use std::io::Write;
    let _alone = alone();
    let (d, _) = start("slowmem");
    let pid = d.child.id();
    let mut c = Client::connect(&d.sock).unwrap();
    for _ in 0..16 {
        c.call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 600"]}),
        )
        .unwrap();
    }
    let before = peak_rss(pid);
    let clients: Vec<_> = (0..120)
        .map(|_| {
            let mut s = raw(&d.sock);
            for id in 0..4u64 {
                s.write_all(&frame(id, "actions.list", json!({}))).unwrap();
            }
            s
        })
        .collect();
    // Held until every client's first reply is parked unsent and the queue stops growing.
    let t = Instant::now();
    let mut last = (0u64, Instant::now());
    // While up to 32 `actions.list` are being built, a health call may be told `busy`: retried.
    let health = |c: &mut Client| loop {
        match c.call("core.health", json!({})) {
            Ok(h) => return h,
            Err(e) => {
                assert!(t.elapsed() < Duration::from_secs(60), "health: {e}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    loop {
        let h = health(&mut c);
        let high = h["limits"]["bytes"]["high_water"].as_u64().unwrap_or(0);
        if high != last.0 {
            last = (high, Instant::now());
        } else if high > 0 && last.1.elapsed() > Duration::from_secs(2) {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "load did not settle: {h}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let peak = peak_rss(pid);
    let h = health(&mut c);
    println!(
        "slow_clients 120 sessions 16 rss_before_kib {before} peak_rss_kib {peak} (+{} KiB) queued_high_water {}",
        peak.saturating_sub(before),
        h["limits"]["bytes"]["high_water"]
    );
    assert!(
        peak.saturating_sub(before) < SLOW_CLIENTS_RSS_KIB,
        "the daemon grew by {} KiB under slow clients",
        peak.saturating_sub(before)
    );
    drop(clients);
}
