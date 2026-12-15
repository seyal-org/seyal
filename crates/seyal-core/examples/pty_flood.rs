//! PTY output-flood workload, measured on its own (no GPU). It is the same command as the
//! `--bench` PTY phase of `seyal-term` (`yes ... | head -c 200000000`, 80x24) but reports the
//! stages separately: spawn to visible marker, spawn to full drain/exit, exit status, timeout.
//!
//! `cargo run --release --locked -p seyal-core --example pty_flood -- [--bytes N] [--timeout-secs N]`
//! Prints `key=value` lines. Exit 0 ok, 1 failed, 2 timed out, 64 bad arguments.
//! Run it through `scripts/perf-baseline.sh`; it is not part of `make test`.
use seyal_core::session::Session;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const MARKER: &str = "__SEYAL_PTY_BENCH_DONE__";

fn arg(name: &str, default: u64) -> Result<u64, String> {
    let args: Vec<String> = std::env::args().collect();
    match args.iter().position(|a| a == name) {
        None => Ok(default),
        Some(i) => args
            .get(i + 1)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| format!("{name} needs a positive integer")),
    }
}

fn marker_visible(session: &Session) -> bool {
    let snapshot = session.snapshot();
    snapshot.screen.rows.iter().any(|row| {
        row.iter()
            .map(|cell| cell.text.as_str())
            .collect::<String>()
            .contains(MARKER)
    })
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() -> ExitCode {
    let (bytes, timeout) = match (arg("--bytes", 200_000_000), arg("--timeout-secs", 120)) {
        (Ok(b), Ok(t)) => (b, t),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("pty_flood: {e}");
            return ExitCode::from(64);
        }
    };
    println!("workload_bytes={bytes}");
    println!("workload_mib={:.1}", bytes as f64 / 1_048_576.0);
    println!("cols=80\nrows=24\ntimeout_s={timeout}");
    let command = vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        format!(
            "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678 | head -c {bytes}; printf '\\n{MARKER}\\n'"
        ),
    ];
    let start = Instant::now();
    let mut session = match Session::spawn(&command, 80, 24, || {}) {
        Ok(s) => s,
        Err(e) => {
            println!("status=failed\nlast_stage=spawn");
            eprintln!("pty_flood: spawn failed: {e}");
            return ExitCode::from(1);
        }
    };
    let (mut marker_ms, mut drain_ms) = (None, None);
    let mut generation = session.snapshot().generation;
    let mut timed_out = false;
    loop {
        generation = session.wait_change(generation, Duration::from_millis(5));
        if marker_ms.is_none() && marker_visible(&session) {
            marker_ms = Some(ms(start));
        }
        if session.has_exited() {
            drain_ms = Some(ms(start));
            break;
        }
        if start.elapsed() > Duration::from_secs(timeout) {
            timed_out = true;
            break;
        }
    }
    if marker_ms.is_none() && drain_ms.is_some() && marker_visible(&session) {
        marker_ms = drain_ms;
    }
    let show = |v: Option<f64>| v.map_or("none".to_owned(), |v| format!("{v:.1}"));
    println!("marker_visible_ms={}", show(marker_ms));
    println!("drain_exit_ms={}", show(drain_ms));
    if timed_out {
        println!("status=timeout");
        println!(
            "last_stage={}",
            if marker_ms.is_some() {
                "marker_seen_no_drain"
            } else {
                "no_marker"
            }
        );
        eprintln!(
            "pty_flood: no exit within {timeout}s (marker seen: {}); the child is killed on exit",
            marker_ms.is_some()
        );
        return ExitCode::from(2);
    }
    let code = session.exit_status();
    println!(
        "exit_status={}",
        code.map_or("unknown".to_owned(), |c| c.to_string())
    );
    let secs = drain_ms.unwrap_or_default() / 1000.0;
    println!("throughput_mib_s={:.2}", bytes as f64 / 1_048_576.0 / secs);
    if code != Some(0) || marker_ms.is_none() {
        println!("status=failed\nlast_stage=exit_check");
        eprintln!(
            "pty_flood: exit status {code:?}, marker seen {}",
            marker_ms.is_some()
        );
        return ExitCode::from(1);
    }
    println!("status=ok\nlast_stage=complete");
    ExitCode::SUCCESS
}
