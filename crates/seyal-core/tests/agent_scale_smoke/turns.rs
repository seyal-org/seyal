//! Completion correctness (#134): scripted full-screen stand-ins whose turn ends are known, so a
//! wait that returns early (false idle) or not at all (missed) can be counted for each source.
use super::*;
use std::{fs::File, io::Write, path::Path};

/// Draws what the test tells it to. `prompt` is the only screen the profile recognises as idle.
const STAND_IN: &str = r#"printf '\033[?1049h'
while IFS= read -r c; do case "$c" in
work) printf '\033[2J\033[HWorking, esc to interrupt';;
other) printf '\033[2J\033[HReading files';;
prompt) printf '\033[2J\033[H> ';;
esac; done"#;

struct StandIn {
    name: String,
    screen: File,
}

impl StandIn {
    fn start(r: &Arc<Runtime>, dir: &Path, i: usize) -> StandIn {
        let fifo = dir.join(format!("t{i}"));
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        let name = format!("t{i}");
        let script = format!("exec <'{}'; {STAND_IN}", fifo.display());
        ok(
            r,
            "agent.start",
            json!({"name": name, "kind": "generic", "argv": ["/bin/sh", "-c", script]}),
        );
        // Read and write: opening does not block, and the reader never sees end of file.
        let screen = File::options().read(true).write(true).open(fifo).unwrap();
        StandIn { name, screen }
    }

    fn draw(&mut self, screen: &str) -> Instant {
        let at = Instant::now();
        writeln!(self.screen, "{screen}").unwrap();
        at
    }
}

/// What the screens show in the middle of a turn.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pause {
    /// The busy marker stays, with no output for two quiet windows.
    Silent,
    /// Text no rule recognises, for two quiet windows.
    Unrecognised,
    /// The idle prompt, for a quarter of the quiet window.
    ShortPrompt,
    /// The idle prompt, for two quiet windows: the screen of a finished turn.
    LongPrompt,
}

#[derive(Default)]
struct Outcome {
    turns: usize,
    false_idle: usize,
    missed: usize,
    /// Pauses the machine stretched past half the quiet window (not counted as turns).
    stretched: usize,
    lag: Vec<Duration>,
}

/// One turn of every agent at once. With `reported` the agents stamp working and idle reports.
fn turn(
    r: &Arc<Runtime>,
    agents: &mut [StandIn],
    pause: Pause,
    reported: bool,
    settle: Duration,
    out: &mut Outcome,
) {
    let stamps: Vec<_> = agents
        .iter()
        .map(|a| {
            reported.then(|| {
                let stamp = submit(r, &a.name);
                stamped(r, &a.name, &stamp, "working", None);
                stamp
            })
        })
        .collect();
    for a in agents.iter_mut() {
        a.draw("work");
    }
    let begun: Vec<_> = agents
        .iter()
        .map(|a| {
            let r = r.clone();
            let p = json!({"agents": [a.name], "until": ["working"], "timeout_ms": 10_000});
            thread::spawn(move || ok(&r, "agent.wait", p)["satisfied"] == true)
        })
        .collect();
    let seen_working: Vec<bool> = begun.into_iter().map(|h| h.join().unwrap()).collect();
    let waits: Vec<_> = agents
        .iter()
        .map(|a| {
            let r = r.clone();
            let p = json!({"agents": [a.name], "until": ["idle"], "timeout_ms": 30_000});
            thread::spawn(move || {
                let v = ok(&r, "agent.wait", p);
                (Instant::now(), v)
            })
        })
        .collect();
    thread::sleep(settle / 4);
    let screen = match pause {
        Pause::Silent => "work",
        Pause::Unrecognised => "other",
        Pause::ShortPrompt | Pause::LongPrompt => "prompt",
    };
    let hold = if pause == Pause::ShortPrompt {
        settle / 4
    } else {
        settle * 2
    };
    let paused = Instant::now();
    for a in agents.iter_mut() {
        a.draw(screen);
    }
    thread::sleep(hold);
    for a in agents.iter_mut() {
        a.draw("work");
    }
    let stretched = pause == Pause::ShortPrompt && paused.elapsed() > settle / 2;
    thread::sleep(settle / 4);
    let ended: Vec<_> = agents
        .iter_mut()
        .zip(&stamps)
        .map(|(a, stamp)| {
            let at = a.draw("prompt");
            if let Some(stamp) = stamp {
                stamped(r, &a.name, stamp, "idle", Some("done".into()));
            }
            at
        })
        .collect();
    let source = if reported { "reported" } else { "observed" };
    for ((wait, at), working) in waits.into_iter().zip(ended).zip(seen_working) {
        let (returned, v) = common::join_within(wait, Duration::from_secs(40));
        if stretched {
            out.stretched += 1;
            continue;
        }
        out.turns += 1;
        if v["satisfied"] != true || !working {
            out.missed += 1;
        } else if returned < at {
            out.false_idle += 1;
        } else {
            assert_eq!(v["agents"][0]["source"], source, "{v}");
            out.lag.push(returned - at);
        }
    }
}

fn completion_correctness(n: usize, turns: usize) {
    let r = Runtime::new();
    if n > 240 {
        ok(
            &r,
            "settings.set",
            json!({"key": "core.max_sessions", "value": 320}),
        );
    }
    let settle = ok(&r, "settings.get", json!({"key": "agent.settle_ms"}))["value"]
        .as_u64()
        .map(Duration::from_millis)
        .expect("agent.settle_ms");
    let dir = common::unique_dir("scale-turns");
    std::fs::create_dir_all(&dir).unwrap();
    let mut agents: Vec<_> = (0..n).map(|i| StandIn::start(&r, &dir, i)).collect();

    // Observed turns first: a submission changes how the later screens of an agent are judged.
    for (pause, reported) in [
        (Pause::Silent, false),
        (Pause::Unrecognised, false),
        (Pause::ShortPrompt, false),
        (Pause::LongPrompt, false),
        (Pause::Silent, true),
        (Pause::LongPrompt, true),
    ] {
        let mut out = Outcome::default();
        for _ in 0..turns {
            turn(&r, &mut agents, pause, reported, settle, &mut out);
        }
        let source = if reported { "reported" } else { "observed" };
        eprintln!(
            "completion: n={n} {source} {pause:?}: {} turns, false idle {}, missed {}, stretched {}, quiet window {settle:?}, machine load {}",
            out.turns,
            out.false_idle,
            out.missed,
            out.stretched,
            resources::machine_load(),
        );
        if !out.lag.is_empty() {
            out.lag.sort();
            eprintln!(
                "completion: n={n} {source} {pause:?}: turn end to return p50 {:?} p95 {:?} p99 {:?}",
                pct(&out.lag, 50.0),
                pct(&out.lag, 95.0),
                pct(&out.lag, 99.0)
            );
        }
        assert_eq!(out.missed, 0, "{source} {pause:?}");
        // The documented limit of screen detection: a prompt that stays still for the whole
        // quiet window in the middle of a turn cannot be told from the end of the turn.
        if reported || pause != Pause::LongPrompt {
            assert_eq!(out.false_idle, 0, "{source} {pause:?}");
        }
    }
    burst(&r, &agents);
    r.shutdown(Duration::from_secs(5));
}

/// Every agent finishes at once while a subscriber is not reading: how far it falls behind, and
/// that it catches up without a gap.
fn burst(r: &Arc<Runtime>, agents: &[StandIn]) {
    let n = agents.len();
    let mut subscriber = event_subscriber(r);
    let stamps: Vec<_> = agents.iter().map(|a| submit(r, &a.name)).collect();
    let mut cursor = r.last_seq();
    let from = cursor;
    let at = Instant::now();
    for (a, stamp) in agents.iter().zip(&stamps) {
        stamped(r, &a.name, stamp, "working", None);
        stamped(r, &a.name, stamp, "idle", Some("done".into()));
    }
    let took = at.elapsed();
    let depth = r.last_seq() - from;
    let at = Instant::now();
    let (mut finished, mut bytes) = (0, 0);
    while finished < n {
        assert!(at.elapsed() < Duration::from_secs(30), "{finished} of {n}");
        let batch = subscriber.poll_events(cursor, 1_000).unwrap();
        assert_ne!(batch["gap"], true, "the subscriber lost its position");
        for event in batch["events"].as_array().unwrap() {
            cursor = event["seq"].as_u64().unwrap();
            bytes += event.to_string().len();
            finished += usize::from(
                event["kind"] == "agent.state" && event["data"]["turn_finished"] == true,
            );
        }
    }
    eprintln!(
        "event backlog: {n} completions in {took:?}: {depth} events, {bytes} bytes as JSON, drained in {:?}",
        at.elapsed()
    );
}

#[test]
fn completions_are_neither_early_nor_missed() {
    let _alone = alone();
    completion_correctness(5, 1);
}

#[test]
#[ignore = "completion correctness at SEYAL_SCALE_AGENTS: run by extended CI or with --ignored"]
fn completion_correctness_at_scale() {
    let _alone = alone();
    completion_correctness(gate_agents(), 3);
}
