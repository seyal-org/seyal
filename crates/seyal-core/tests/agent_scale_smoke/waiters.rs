//! What an outstanding wait costs (#134): the same quiet agents are measured with no wait, then
//! with one and two waits for each agent, embedded and over the service socket.
use super::*;
use seyal_core::{
    client::Client,
    limits::{Gauges, ServerLimits},
    server,
};
use std::{
    cell::RefCell,
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
};

/// Accepts a fixed number of connections, so the accept thread ends before teardown.
struct Exactly(RefCell<(UnixListener, usize)>);
impl server::Accept for Exactly {
    fn accept(&self) -> std::io::Result<Option<UnixStream>> {
        let (listener, left) = &mut *self.0.borrow_mut();
        if *left == 0 {
            return Ok(None);
        }
        *left -= 1;
        listener.accept().map(|(stream, _)| Some(stream))
    }
}

/// `count` connections to the normal service loop of `rt`.
pub(super) fn clients(rt: &Arc<Runtime>, count: usize, gauges: &Arc<Gauges>) -> Vec<Client> {
    let socket = common::unique_socket("scale");
    let source = Exactly(RefCell::new((UnixListener::bind(&socket).unwrap(), count)));
    let service = thread::spawn({
        let (rt, gauges) = (rt.clone(), gauges.clone());
        move || server::serve_accepting(rt, &source, gauges).unwrap()
    });
    let clients = (0..count)
        .map(|_| Client::connect(&socket).unwrap())
        .collect();
    common::join_within(service, Duration::from_secs(10));
    clients
}

/// Shows work at once. While `go` exists it redraws every second, like a running timer.
fn start_timer_agent(r: &Arc<Runtime>, name: &str, go: &Path) {
    let script = format!(
        "echo 'esc to interrupt'; n=0; while :; do if [ -e '{}' ]; then n=$((n+1)); printf '\\r%s s, esc to interrupt' $n; fi; sleep 1; done",
        go.display()
    );
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": "generic", "argv": ["/bin/sh", "-c", script]}),
    );
}

fn quiet_wait(agent: &str) -> Value {
    json!({"agents": [agent], "until": ["done"], "timeout_ms": 600_000})
}

fn measure(n: usize, what: &str, waits: usize, secs: u64) -> resources::Load {
    let load = resources::load(secs);
    eprintln!(
        "waiter cost: n={n} {what}, {waits} waits: {} cores, {} wakeups/s, machine load {}",
        load.cores
            .map_or("unavailable".into(), |c| format!("{c:.4}")),
        load.wakeups
            .map_or("unavailable".into(), |w| format!("{w:.0}")),
        resources::machine_load(),
    );
    load
}

/// Runs the phases at `n` agents. The wakeup bound does not depend on how busy the machine is:
/// a waiting call that polls shows as at least one wakeup a second. The process may add
/// a few of its own in a phase.
fn waiter_cost(n: usize, secs: u64) {
    let r = Runtime::new();
    if n > 240 {
        ok(
            &r,
            "settings.set",
            json!({"key": "core.max_sessions", "value": 320}),
        );
    }
    let dir = common::unique_dir("scale-go");
    std::fs::create_dir_all(&dir).unwrap();
    let go = dir.join("go");
    let names: Vec<String> = (0..n).map(|i| format!("w{i}")).collect();
    for name in &names {
        start_timer_agent(&r, name, &go);
    }
    // Past the launch burst and the quiet window of `agent.settle_ms`.
    thread::sleep(Duration::from_secs(3));
    let base = measure(n, "quiet agents", 0, secs);
    std::fs::write(&go, b"").unwrap();
    thread::sleep(Duration::from_secs(2));
    measure(n, "agents redrawing every second", 0, secs);
    std::fs::remove_file(&go).unwrap();
    thread::sleep(Duration::from_secs(4));

    let mut callers: Vec<thread::JoinHandle<()>> = vec![];
    let mut waits = 0;
    let mut phases = vec![];
    for _ in 0..2 {
        for name in &names {
            let (r, p) = (r.clone(), quiet_wait(name));
            callers.push(thread::spawn(move || {
                let _ = r.call("agent.wait", p);
            }));
        }
        waits += n;
        thread::sleep(Duration::from_secs(3));
        phases.push((
            "embedded",
            waits,
            measure(n, "quiet agents, embedded callers", waits, secs),
        ));
    }

    let gauges = Arc::new(Gauges::new(ServerLimits {
        max_connections: 2 * n + 8,
        max_waiting: 2 * n + 8,
        ..ServerLimits::default()
    }));
    let mut hangup = None;
    for _ in 0..2 {
        for (name, mut client) in names.iter().zip(clients(&r, n, &gauges)) {
            hangup.get_or_insert_with(|| client.cancellation_socket().unwrap());
            let p = quiet_wait(name);
            callers.push(thread::spawn(move || {
                let _ = client.call("agent.wait", p);
            }));
        }
        waits += n;
        thread::sleep(Duration::from_secs(3));
        phases.push((
            "socket",
            waits,
            measure(n, "quiet agents, added socket callers", waits, secs),
        ));
    }
    assert!(
        callers.iter().all(|c| !c.is_finished()),
        "a wait returned while every agent was working"
    );
    assert_eq!(gauges.in_flight().1, 2 * n, "socket waits outstanding");

    // An unrelated call on a connection of its own.
    let mut other = clients(&r, 1, &gauges).remove(0);
    let mut quick: Vec<_> = (0..SAMPLES)
        .map(|_| {
            let at = Instant::now();
            other.call("agent.list", json!({})).unwrap();
            at.elapsed()
        })
        .collect();
    quick.sort();
    eprintln!(
        "waiter cost: n={n} agent.list on another connection with {waits} waits: p50 {:?} p99 {:?}",
        pct(&quick, 50.0),
        pct(&quick, 99.0)
    );

    // A caller that hangs up gives its slot back while its agent stays silent.
    let at = Instant::now();
    hangup.unwrap().shutdown(std::net::Shutdown::Both).unwrap();
    while gauges.in_flight().1 != 2 * n - 1 {
        assert!(
            at.elapsed() < Duration::from_secs(3),
            "the wait of a closed connection kept its slot"
        );
        thread::sleep(Duration::from_millis(5));
    }
    eprintln!(
        "waiter cost: n={n} closed caller noticed in {:?}",
        at.elapsed()
    );

    std::fs::write(&go, b"").unwrap();
    thread::sleep(Duration::from_secs(2));
    measure(n, "agents redrawing every second", waits - 1, secs);
    std::fs::remove_file(&go).unwrap();

    r.shutdown(Duration::from_secs(5));
    for caller in callers {
        common::join_within(caller, Duration::from_secs(10));
    }

    // One thread watches all socket callers; the rest is the runtime's own variation.
    const SHARED_WAKEUPS: f64 = 10.0;
    let mut before = base.wakeups;
    for (what, waits, load) in phases {
        if let (Some(old), Some(new)) = (before, load.wakeups) {
            let each = (new - old - SHARED_WAKEUPS) / n as f64;
            assert!(
                each < 0.5,
                "each {what} wait added {each:.2} wakeups/s at {waits} waits"
            );
        }
        before = load.wakeups;
    }
}

#[test]
fn an_outstanding_wait_does_not_poll() {
    let _alone = alone();
    waiter_cost(30, 3);
}

#[test]
#[ignore = "waiter cost at SEYAL_SCALE_AGENTS: run by extended CI or with --ignored"]
fn waiter_cost_at_scale() {
    let _alone = alone();
    waiter_cost(gate_agents(), 10);
}
