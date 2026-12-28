//! A small, hermetic form of the #134 scale check: many agents each have a caller waiting for
//! them, and one completion must reach its own waiter promptly while the runtime stays
//! responsive. The full gate (100–300 sessions, real harnesses) is run separately.
//!
//! `scale_gate_*` is the opt-in `#[ignore]` form at N agents (`SEYAL_SCALE_AGENTS`, default 100):
//! synthetic stand-in agents, a liveness and latency smoke gate, not a benchmark and not real-provider
//! qualification (docs/performance.md, "Agent scale gate").
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const AGENTS: usize = 20;
/// The screen shows work the whole time, so only a report can end a wait.
const WORKING: &str = "echo 'esc to interrupt'; while :; do sleep 1; done";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// Submits a turn to `agent` and returns its stamp: only a stamped report can finish a turn or
/// publish a reply, whatever the screen shows.
fn submit(r: &Arc<Runtime>, agent: &str) -> Value {
    ok(r, "agent.prompt", json!({"agent": agent, "text": "go"}))["submission"].clone()
}

/// A stamped report of `state` with increasing sequence numbers (working 1, then terminal 2).
fn stamped(r: &Arc<Runtime>, agent: &str, stamp: &Value, state: &str, reply: Option<String>) {
    let seq = if state == "working" { 1 } else { 2 };
    let mut p = json!({"agent": agent, "state": state, "submission": stamp, "seq": seq});
    if let Some(reply) = reply {
        p["reply"] = json!(reply);
    }
    common::report_ok(r, p);
}

#[test]
fn twenty_waiters_each_return_on_their_own_completion_and_the_runtime_stays_responsive() {
    let r = Runtime::new();
    for i in 0..AGENTS {
        ok(
            &r,
            "agent.start",
            json!({"name": format!("a{i}"), "kind": "generic", "argv": ["/bin/sh", "-c", WORKING]}),
        );
    }
    let begun = Instant::now();
    let waiters: Vec<_> = (0..AGENTS)
        .map(|i| {
            let r = r.clone();
            thread::spawn(move || {
                let v = ok(
                    &r,
                    "agent.wait",
                    json!({"agents": [format!("a{i}")], "until": ["idle"], "timeout_ms": 60_000}),
                );
                (Instant::now(), v)
            })
        })
        .collect();
    // Check that all agents remain discoverable while the waiters are active.
    let mut slowest = Duration::ZERO;
    let mut reported_at = vec![];
    for i in 0..AGENTS {
        let t = Instant::now();
        let listed = ok(&r, "agent.list", json!({}));
        slowest = slowest.max(t.elapsed());
        assert_eq!(listed.as_array().unwrap().len(), AGENTS, "{listed}");
        // Which agents have finished is known, so a waiter returning early is visible.
        let name = format!("a{i}");
        let stamp = submit(&r, &name);
        stamped(&r, &name, &stamp, "working", None);
        // Taken before the report, so no waiter can return earlier than this and be right.
        reported_at.push(Instant::now());
        stamped(&r, &name, &stamp, "idle", Some(format!("done {i}")));
    }
    let mut worst = Duration::ZERO;
    for (i, w) in waiters.into_iter().enumerate() {
        let (returned, v) = w.join().unwrap();
        assert_eq!(v["satisfied"], true, "a{i}: {v}");
        assert_eq!(v["agents"][0]["state"], "idle", "a{i}: {v}");
        assert!(
            returned >= reported_at[i],
            "a{i} returned before its own completion"
        );
        worst = worst.max(returned - reported_at[i]);
    }
    eprintln!(
        "scale smoke: {AGENTS} agents, {:?} total, slowest agent.list {slowest:?}, worst completion-to-return {worst:?}",
        begun.elapsed()
    );
}

/// No report at all: each agent's screen shows work, then a recognised prompt once its flag file
/// appears, and every waiter returns on the observed idle (the settle window set short).
#[test]
fn observed_only_agents_complete_without_any_report() {
    let n = if std::env::var_os("SEYAL_SCALE_AGENTS").is_some() {
        gate_agents()
    } else {
        5
    };
    let dir = std::env::temp_dir().join(format!("syobs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let r = Runtime::new();
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.settle_ms", "value": 200}),
    );
    for i in 0..n {
        let flag = dir.join(format!("o{i}"));
        let script = format!(
            "echo 'esc to interrupt'; while [ ! -e '{}' ]; do sleep 0.05; done; clear; printf '> '; sleep 600",
            flag.display()
        );
        ok(
            &r,
            "agent.start",
            json!({"name": format!("o{i}"), "kind": "generic", "argv": ["/bin/sh", "-c", script]}),
        );
    }
    let waiters: Vec<_> = (0..n)
        .map(|i| {
            let r = r.clone();
            thread::spawn(move || {
                let v = ok(
                    &r,
                    "agent.wait",
                    json!({"agents": [format!("o{i}")], "until": ["idle"], "timeout_ms": 30_000}),
                );
                (Instant::now(), v)
            })
        })
        .collect();
    thread::sleep(Duration::from_millis(300));
    let mut finished_at = vec![];
    for i in 0..n {
        finished_at.push(Instant::now());
        std::fs::write(dir.join(format!("o{i}")), b"").unwrap();
    }
    let mut early = 0;
    for (i, w) in waiters.into_iter().enumerate() {
        let (returned, v) = w.join().unwrap();
        assert_eq!(v["satisfied"], true, "o{i}: {v}");
        assert_eq!(v["agents"][0]["source"], "observed", "o{i}: {v}");
        early += usize::from(returned < finished_at[i]);
    }
    eprintln!(
        "observed-only: {early} early returns out of {n} controlled busy-to-ready transitions"
    );
    assert_eq!(early, 0, "a waiter returned before its worker was released");
    for i in 0..n {
        ok(
            &r,
            "agent.close",
            json!({"agent":format!("o{i}"),"confirm":true}),
        );
    }
}

/// Agents the scale gate starts when `SEYAL_SCALE_AGENTS` is not set.
const GATE_DEFAULT: usize = 100;
/// The most the gate accepts. The runtime holds at most 256 sessions (`MAX_SESSIONS`); the
/// gate keeps headroom for the churn step's replacements. The 300-agent target of #134 is not met:
/// raising the cap needs measured per-session fds, threads and memory first (docs/performance.md).
const GATE_MAX: usize = 240;
const SAMPLES: usize = 100;

fn gate_agents() -> usize {
    match std::env::var("SEYAL_SCALE_AGENTS") {
        Ok(v) => v
            .trim()
            .parse::<usize>()
            .unwrap_or_else(|_| panic!("SEYAL_SCALE_AGENTS={v:?} is not a number"))
            .clamp(1, GATE_MAX),
        Err(_) => GATE_DEFAULT,
    }
}

/// Nearest-rank percentile of an ascending list.
fn pct(sorted: &[Duration], p: f64) -> Duration {
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

type Waited = (Instant, Result<Value, String>);

/// An outstanding `agent.wait` for idle on `agents` (`mode:"all"` for the combined one).
fn wait_idle(r: &Arc<Runtime>, agents: Vec<String>, all: bool) -> thread::JoinHandle<Waited> {
    let r = r.clone();
    thread::spawn(move || {
        let mut p = json!({"agents": agents, "until": ["idle"], "timeout_ms": 120_000});
        if all {
            p["mode"] = json!("all");
        }
        let v = r.call("agent.wait", p).map_err(|e| e.code);
        (Instant::now(), v)
    })
}

fn start_working(r: &Arc<Runtime>, name: &str) {
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": "generic", "placement": "tab", "argv": ["/bin/sh", "-c", WORKING]}),
    );
}

/// 100 timed calls of `m`, one agent per call in turn. `thread.get` of an agent that has said
/// nothing yet may answer `not_found`; any other refusal fails the gate.
fn sample(r: &Arc<Runtime>, m: &str, names: &[String], p: impl Fn(&str) -> Value) -> Vec<Duration> {
    let mut t = vec![];
    for i in 0..SAMPLES {
        let n = &names[i % names.len()];
        let at = Instant::now();
        let out = r.call(m, p(n));
        t.push(at.elapsed());
        if let Err(e) = out {
            assert!(
                m == "thread.get" && e.code == "not_found",
                "{m} {n}: {} {}",
                e.code,
                e.message
            );
        }
    }
    t.sort();
    t
}

/// User plus system CPU time of this process in clock ticks, and ticks per second (Linux only).
fn cpu_ticks() -> Option<(u64, f64)> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // Fields after the command name, which may hold spaces and parentheses: state is the first.
    let rest = stat.get(stat.rfind(')')? + 1..)?;
    let f: Vec<&str> = rest.split_whitespace().collect();
    let used = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    let hz = std::process::Command::new("getconf")
        .arg("CLK_TCK")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok()?.trim().parse::<f64>().ok())
        .unwrap_or(100.0);
    Some((used, hz))
}

/// Cores this process used over `secs` with nothing changing; `None` where /proc is absent.
fn cpu_cores(secs: u64) -> Option<f64> {
    let (a, hz) = cpu_ticks()?;
    let at = Instant::now();
    thread::sleep(Duration::from_secs(secs));
    let (b, _) = cpu_ticks()?;
    Some((b - a) as f64 / hz / at.elapsed().as_secs_f64())
}

fn threads() -> Option<usize> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("Threads:")?.trim().parse().ok())
}

fn list_len(r: &Arc<Runtime>) -> usize {
    ok(r, "agent.list", json!({})).as_array().unwrap().len()
}

/// Use the normal service connection loop with one private socket. The accept source
/// ends after this subscription so teardown never leaves a listener waiting for a peer.
fn event_subscriber(rt: &Arc<Runtime>) -> seyal_core::client::Client {
    use seyal_core::{client::Client, limits::Gauges, server};
    use std::{
        cell::RefCell,
        os::unix::net::{UnixListener, UnixStream},
    };

    struct Once(RefCell<Option<UnixListener>>);
    impl server::Accept for Once {
        fn accept(&self) -> std::io::Result<Option<UnixStream>> {
            self.0
                .take()
                .map(|l| l.accept().map(|(s, _)| s))
                .transpose()
        }
    }

    let socket = common::unique_socket("scale-events");
    let listener = Once(RefCell::new(Some(UnixListener::bind(&socket).unwrap())));
    let service = thread::spawn({
        let rt = rt.clone();
        move || server::serve_accepting(rt, &listener, Arc::new(Gauges::default())).unwrap()
    });
    let client = Client::connect(&socket).unwrap();
    common::join_within(service, Duration::from_secs(5));
    client
}

#[test]
#[ignore = "scale gate: run by extended CI (soak-smoke) or with --ignored"]
fn scale_gate_n_agents_with_outstanding_waits_stay_live_and_responsive() {
    let n = gate_agents();
    let r = Runtime::new();
    let names: Vec<String> = (0..n).map(|i| format!("s{i}")).collect();

    // 1. Every start succeeds and the list shows them all.
    let begun = Instant::now();
    for name in &names {
        start_working(&r, name);
    }
    let started = begun.elapsed();
    assert_eq!(list_len(&r), n, "agent.list after {n} starts");

    // 4a. CPU with nothing waiting.
    thread::sleep(Duration::from_secs(1));
    let quiet = cpu_cores(5);

    // 2. One wait per agent plus one for all of them, all outstanding.
    let singles: Vec<_> = names
        .iter()
        .map(|name| wait_idle(&r, vec![name.clone()], false))
        .collect();
    let everyone = wait_idle(&r, names.clone(), true);
    thread::sleep(Duration::from_secs(1));
    assert!(
        singles.iter().all(|w| !w.is_finished()) && !everyone.is_finished(),
        "a wait returned while every agent was working"
    );
    let waiting_threads = threads();

    // 3. Ordinary calls stay quick with every wait outstanding.
    let mut worst = Duration::ZERO;
    let mut rows = vec![];
    for (m, p) in [
        ("agent.list", (|_: &str| json!({})) as fn(&str) -> Value),
        ("agent.get", |a| json!({"agent": a})),
        ("agent.read", |a| json!({"agent": a})),
        ("thread.get", |a| json!({"agent": a, "limit": 1})),
    ] {
        let t = sample(&r, m, &names, p);
        let (p50, p99, max) = (pct(&t, 50.0), pct(&t, 99.0), *t.last().unwrap());
        eprintln!("scale gate: n={n} {m}: p50 {p50:?} p99 {p99:?} max {max:?}");
        rows.push((m, p99, max));
        worst = worst.max(max);
    }

    // 4b. CPU with every wait outstanding.
    let busy = cpu_cores(5);
    match (quiet, busy) {
        (Some(q), Some(b)) => {
            eprintln!(
                "scale gate: n={n} cpu no waiters {q:.3} cores, {} waiters {b:.3} cores, ratio {:.2}, threads with waiters {:?}",
                n + 1,
                b / q.max(0.001),
                waiting_threads
            );
            assert!(q < 0.5, "{q:.3} cores with no waiters");
            assert!(b < 0.5, "{b:.3} cores with {} waiters", n + 1);
        }
        _ => common::skipped("scale gate: CPU needs /proc (Linux); CPU assertions skipped"),
    }
    for (m, p99, max) in rows {
        assert!(p99 < Duration::from_millis(250), "{m} p99 {p99:?}");
        assert!(max < Duration::from_secs(1), "{m} max {max:?}");
    }

    // 5. Each agent works, then reports idle with a reply, last agent first.
    // Measure an actual service consumer independently of agent.wait. Start its cursor
    // after the launch burst, and acknowledge only events actually received.
    let mut subscriber = event_subscriber(&r);
    let mut cursor = r.last_seq();
    let events = thread::spawn(move || {
        let mut receipts = std::collections::HashMap::new();
        let deadline = Instant::now() + Duration::from_secs(120);
        while receipts.len() < n {
            assert!(
                Instant::now() < deadline,
                "received {} of {n} completions",
                receipts.len()
            );
            let batch = subscriber.poll_events(cursor, 1_000).unwrap();
            let at = Instant::now();
            assert_ne!(batch["gap"], true, "consumer lost its event position");
            for event in batch["events"].as_array().unwrap() {
                let seq = event["seq"].as_u64().unwrap();
                assert!(seq > cursor);
                cursor = seq;
                let data = &event["data"];
                if event["kind"] == "agent.state" && data["turn_finished"] == true {
                    let key = data["agent"].as_str().unwrap().to_owned();
                    let receipt = (data["submission"].clone(), at);
                    assert!(
                        receipts.insert(key, receipt).is_none(),
                        "duplicate completion"
                    );
                }
            }
        }
        receipts
    });
    let mut stamps = vec![Value::Null; n];
    let mut reported_at = vec![Instant::now(); n];
    let mut reported_done = vec![Instant::now(); n];
    for i in (0..n).rev() {
        let stamp = submit(&r, &names[i]);
        stamped(&r, &names[i], &stamp, "working", None);
        // Taken before the report, so no waiter can return earlier than this and be right.
        reported_at[i] = Instant::now();
        stamped(&r, &names[i], &stamp, "idle", Some(format!("done {i}")));
        reported_done[i] = Instant::now();
        stamps[i] = stamp;
        thread::sleep(Duration::from_millis(10));
    }
    let mut receipts = common::join_within(events, Duration::from_secs(10));
    let mut delivery = Vec::with_capacity(n);
    for (i, name) in names.iter().enumerate() {
        let (stamp, at) = receipts.remove(name).unwrap();
        assert_eq!(stamp, stamps[i], "{name}: stale completion");
        assert!(at >= reported_at[i], "{name} finished before its report");
        delivery.push(at.duration_since(reported_at[i]));
    }
    delivery.sort();
    eprintln!(
        "scale gate: n={n} terminal report start to socket event p50 {:?} p99 {:?} max {:?}",
        pct(&delivery, 50.0),
        pct(&delivery, 99.0),
        delivery.last().unwrap()
    );
    let mut lag = vec![];
    for (i, w) in singles.into_iter().enumerate() {
        let (returned, v) = common::join_within(w, Duration::from_secs(5));
        let v = v.unwrap_or_else(|e| panic!("{}: wait failed: {e}", names[i]));
        assert_eq!(v["satisfied"], true, "{}: {v}", names[i]);
        assert_eq!(v["agents"][0]["state"], "idle", "{}: {v}", names[i]);
        assert!(
            returned >= reported_at[i],
            "{} returned before its own report",
            names[i]
        );
        lag.push(returned.saturating_duration_since(reported_done[i]));
    }
    let (returned, v) = common::join_within(everyone, Duration::from_secs(5));
    let v = v.unwrap_or_else(|e| panic!("mode all wait failed: {e}"));
    assert_eq!(v["satisfied"], true, "{v}");
    assert!(
        returned >= reported_at[0],
        "the mode all wait returned before the last report"
    );
    for (i, name) in names.iter().enumerate() {
        let got = ok(
            &r,
            "thread.get",
            json!({"agent": name, "role": "reply", "limit": 1}),
        );
        assert_eq!(
            got["entries"][0]["text"],
            format!("done {i}"),
            "{name}: {got}"
        );
    }
    lag.sort();
    let (p50, p99) = (pct(&lag, 50.0), pct(&lag, 99.0));
    eprintln!("scale gate: n={n} completion-to-return p50 {p50:?} p99 {p99:?}");
    assert!(p50 < Duration::from_millis(300), "p50 {p50:?}");
    assert!(p99 < Duration::from_secs(1), "p99 {p99:?}");

    // 6. Churn: closing agents that are being waited on ends their waits; replacements start.
    let churn = 10.min(n);
    for name in &names[..churn] {
        common::report_ok(&r, json!({"agent": name, "state": "working"}));
        let at = Instant::now();
        while ok(&r, "agent.get", json!({"agent": name}))["state"] != "working" {
            assert!(at.elapsed() < Duration::from_secs(5), "{name} never worked");
            thread::sleep(Duration::from_millis(20));
        }
    }
    let waits: Vec<_> = names[..churn]
        .iter()
        .map(|name| wait_idle(&r, vec![name.clone()], false))
        .collect();
    thread::sleep(Duration::from_millis(500));
    assert!(waits.iter().all(|w| !w.is_finished()), "a wait ended early");
    for name in &names[..churn] {
        ok(&r, "agent.close", json!({"agent": name, "confirm": true}));
    }
    let closed = Instant::now();
    for (w, name) in waits.into_iter().zip(&names) {
        // An error (the agent is gone) or an exit both end the wait; hanging does not.
        let (returned, out) = common::join_within(w, Duration::from_secs(2));
        eprintln!(
            "scale gate: {name} wait ended {:?} after close: {}",
            returned.saturating_duration_since(closed),
            out.map_or_else(|e| e, |v| format!("satisfied={}", v["satisfied"]))
        );
    }
    assert_eq!(list_len(&r), n - churn);
    for i in 0..churn {
        start_working(&r, &format!("c{i}"));
    }
    assert_eq!(list_len(&r), n, "agent.list after churn");

    // 7. Teardown leaves nothing behind.
    let begun = Instant::now();
    let all: Vec<String> = ok(&r, "agent.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["agent"].as_str().unwrap().to_string())
        .collect();
    for name in &all {
        ok(&r, "agent.close", json!({"agent": name, "confirm": true}));
    }
    while list_len(&r) != 0 {
        assert!(begun.elapsed() < Duration::from_secs(5), "agents remain");
        thread::sleep(Duration::from_millis(50));
    }
    r.shutdown(Duration::from_secs(5));
    eprintln!(
        "scale gate: n={n} ok, starts {started:?} ({:?} each), teardown {:?}, worst sampled call {worst:?}",
        started / n as u32,
        begun.elapsed()
    );
}
