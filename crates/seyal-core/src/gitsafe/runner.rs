#[cfg(test)]
use std::cell::Cell;
use std::sync::Mutex;
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[cfg(test)]
thread_local! {
    static TEST_SPAWN_DELAY: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

#[cfg(test)]
pub(super) fn with_test_spawn_delay<T>(delay: Duration, f: impl FnOnce() -> T) -> T {
    TEST_SPAWN_DELAY.with(|cell| {
        let old = cell.replace(delay);
        let result = f();
        cell.set(old);
        result
    })
}

pub(super) const SCAN_DEADLINE: Duration = Duration::from_secs(5);
const OUT_CAP: usize = 8 << 20;

pub(super) enum Run {
    Ok(Vec<u8>),
    Failed,
    TimedOut,
}

pub(super) fn before_deadline(deadline: Option<Instant>) -> bool {
    deadline.is_none_or(|at| Instant::now() < at)
}

static GIT_VERSION: Mutex<Option<(u32, u32)>> = Mutex::new(None);

pub(super) fn git_version_until(
    program: &std::ffi::OsStr,
    deadline: Option<Instant>,
) -> Option<(u32, u32)> {
    git_version_from_cache(&GIT_VERSION, program, deadline)
}

pub(super) fn git_version_from_cache(
    cache: &Mutex<Option<(u32, u32)>>,
    program: &std::ffi::OsStr,
    deadline: Option<Instant>,
) -> Option<(u32, u32)> {
    // A budgeted caller never waits for the lock: held for a moment, it reads as not cached yet.
    let cached = if deadline.is_some() {
        cache.try_lock().ok().and_then(|entry| *entry)
    } else {
        *cache.lock().unwrap_or_else(|e| e.into_inner())
    };
    if let Some(version) = cached {
        return Some(version);
    }
    if deadline.is_some_and(|at| Instant::now() >= at) {
        return None;
    }
    let mut c = crate::childenv::command(program);
    c.arg("--version");
    let Run::Ok(out) = run_bounded_out_until(c, deadline) else {
        return None;
    };
    let text = String::from_utf8_lossy(&out);
    let ver = text
        .split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))
        .unwrap_or("");
    let mut n = ver.split('.').map(|x| {
        x.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse::<u32>()
            .unwrap_or(0)
    });
    let version = (n.next().unwrap_or(0), n.next().unwrap_or(0));
    if version == (0, 0) || deadline.is_some_and(|at| Instant::now() >= at) {
        return None;
    }
    if let Ok(mut entry) = cache.try_lock() {
        *entry = Some(version);
    }
    Some(version)
}

pub(super) fn run_bounded_out(c: Command) -> Run {
    run_bounded_out_until(c, None)
}

pub(super) fn run_bounded_out_until(c: Command, deadline: Option<Instant>) -> Run {
    run_bounded_filtered_until(c, None, deadline)
}

pub(super) fn run_bounded_filtered_until(
    mut c: Command,
    keep: Option<fn(&[u8]) -> bool>,
    deadline: Option<Instant>,
) -> Run {
    let local_end = Instant::now() + SCAN_DEADLINE;
    let end = deadline.map_or(local_end, |deadline| deadline.min(local_end));
    if Instant::now() >= end {
        return Run::TimedOut;
    }
    #[cfg(test)]
    let delayed = TEST_SPAWN_DELAY.with(|cell| cell.get());
    #[cfg(test)]
    if !delayed.is_zero() {
        std::thread::sleep(delayed.min(end.saturating_duration_since(Instant::now())));
        if Instant::now() >= end {
            return Run::TimedOut;
        }
    }
    crate::childenv::own_group(&mut c);
    let Ok(mut child) = c
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Run::TimedOut;
    };
    let Some(mut out) = child.stdout.take() else {
        crate::childenv::kill_group(&mut child);
        return Run::TimedOut;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut buf, mut rec, mut chunk) = (Vec::new(), Vec::new(), [0u8; 65536]);
        let (mut over, mut cut) = (false, false);
        while let Ok(n) = out.read(&mut chunk) {
            if n == 0 {
                break;
            }
            match keep {
                Some(f) => {
                    for &b in &chunk[..n] {
                        if b == 0 {
                            if f(&rec) {
                                // Cut short, or past the cap: not the listing git has.
                                over |= cut || buf.len() + rec.len() > OUT_CAP;
                                if !over {
                                    buf.extend_from_slice(&rec);
                                    buf.push(0);
                                }
                            }
                            rec.clear();
                            cut = false;
                        } else if rec.len() < 8192 {
                            rec.push(b);
                        } else {
                            cut = true;
                        }
                    }
                }
                None if buf.len() + n <= OUT_CAP => buf.extend_from_slice(&chunk[..n]),
                None => over = true,
            }
        }
        let _ = tx.send((buf, over));
    });
    let Ok((buf, over)) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) else {
        crate::childenv::kill_group(&mut child);
        return Run::TimedOut;
    };
    let ok = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                crate::childenv::kill_group(&mut child);
                return Run::TimedOut;
            }
        }
    };
    match (ok, over) {
        (_, true) => Run::TimedOut,
        (true, false) => Run::Ok(buf),
        (false, false) => Run::Failed,
    }
}
