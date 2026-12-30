//! Process-only samples for the opt-in scale gate. Excludes the stand-in subprocesses.
use std::time::{Duration, Instant};

pub(super) fn cpu_cores(secs: u64) -> Option<f64> {
    let start = cpu_seconds()?;
    let at = Instant::now();
    std::thread::sleep(Duration::from_secs(secs));
    let end = cpu_seconds()?;
    (end >= start).then(|| (end - start) / at.elapsed().as_secs_f64())
}

/// Process CPU and voluntary context switches over the same window.
pub(super) struct Load {
    pub cores: Option<f64>,
    pub wakeups: Option<f64>,
}

pub(super) fn load(secs: u64) -> Load {
    let (start, at) = (wakeups(), Instant::now());
    let cores = cpu_cores(secs);
    let wakeups = start
        .zip(wakeups())
        .and_then(|(a, b)| Some(b.checked_sub(a)? as f64 / at.elapsed().as_secs_f64()));
    Load { cores, wakeups }
}

/// How often the threads of this process have gone to sleep, summed. Each wakeup of a thread that
/// waits ends in one. Linux only; elsewhere the caller prints it as unavailable.
fn wakeups() -> Option<u64> {
    let tasks = std::fs::read_dir("/proc/self/task").ok()?;
    let mut sum = 0;
    for task in tasks.flatten() {
        // A thread may end between the listing and the read.
        let status = std::fs::read_to_string(task.path().join("status")).unwrap_or_default();
        sum += status
            .lines()
            .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"))
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0);
    }
    Some(sum)
}

/// The one-minute load average of the machine, for reading the figures next to it.
pub(super) fn machine_load() -> String {
    let text = std::fs::read_to_string("/proc/loadavg").unwrap_or_else(|_| {
        let out = std::process::Command::new("sysctl")
            .args(["-n", "vm.loadavg"])
            .output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).replace(['{', '}'], ""))
            .unwrap_or_default()
    });
    let first = text.split_whitespace().next();
    first.unwrap_or("unavailable").to_owned()
}

#[cfg(not(target_os = "macos"))]
fn cpu_seconds() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The command name can include spaces and parentheses. The next field is the state.
    let fields: Vec<_> = stat
        .get(stat.rfind(')')? + 1..)?
        .split_whitespace()
        .collect();
    let ticks = fields
        .get(11)?
        .parse::<u64>()
        .ok()?
        .checked_add(fields.get(12)?.parse().ok()?)?;
    let out = std::process::Command::new("getconf")
        .arg("CLK_TCK")
        .output()
        .ok()?;
    let hz = std::str::from_utf8(&out.stdout)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    (out.status.success() && hz > 0).then(|| ticks as f64 / hz as f64)
}

#[cfg(target_os = "macos")]
fn sample(tool: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(tool)
        .args(args)
        .arg("-p")
        .arg(std::process::id().to_string())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).ok())?
}

#[cfg(target_os = "macos")]
fn cpu_seconds() -> Option<f64> {
    parse_time(&sample("ps", &["-o", "cputime="])?)
}

// ps prints minutes:seconds with an optional day and hour prefix.
#[cfg(target_os = "macos")]
fn parse_time(value: &str) -> Option<f64> {
    let value = value.trim();
    let (days, clock) = match value.split_once('-') {
        Some((days, clock)) => (Some(days.parse::<u32>().ok()?), clock),
        None => (None, value),
    };
    let fields: Vec<_> = clock.split(':').collect();
    let (hours, minutes, seconds) = match fields.as_slice() {
        [minutes, seconds] if days.is_none() => (0, minutes, seconds),
        [hours, minutes, seconds] => (hours.parse::<u32>().ok()?, minutes, seconds),
        _ => return None,
    };
    let minutes = minutes.parse::<u32>().ok()?;
    let seconds = seconds.parse::<f64>().ok()?;
    if (days.is_some() && hours >= 24)
        || (fields.len() == 3 && minutes >= 60)
        || !(0.0..60.0).contains(&seconds)
    {
        return None;
    }
    Some(
        f64::from(days.unwrap_or(0)) * 86400.0
            + f64::from(hours) * 3600.0
            + f64::from(minutes) * 60.0
            + seconds,
    )
}

#[cfg(target_os = "macos")]
#[test]
fn cumulative_process_times_do_not_treat_days_as_hours_or_missing_data_as_idle() {
    assert_eq!(parse_time(" 0:12.25\n"), Some(12.25));
    assert_eq!(parse_time("75:01.00"), Some(4501.0));
    assert_eq!(parse_time("1:03:02.5"), Some(3782.5));
    assert_eq!(parse_time("2-04:03:02"), Some(187382.0));
    for bad in [
        "",
        "-",
        "nan",
        "00:NaN",
        "00:60",
        "1:65:00",
        "1-24:00:00",
        "1-01:30",
    ] {
        assert_eq!(parse_time(bad), None, "{bad}");
    }
}

#[derive(Default)]
pub(super) struct Resources {
    rss_kib: Option<usize>,
    threads: Option<usize>,
    fds: Option<usize>,
}

#[cfg(target_os = "macos")]
fn resources() -> Resources {
    Resources {
        rss_kib: sample("ps", &["-o", "rss="]).and_then(|text| text.trim().parse().ok()),
        threads: sample("ps", &["-M"]).map(|text| text.lines().skip(1).count()),
        fds: sample("lsof", &["-nP", "-a", "-Ff"]).map(|text| {
            text.lines()
                .filter_map(|line| line.strip_prefix('f')?.parse::<u32>().ok())
                .count()
        }),
    }
}

#[cfg(not(target_os = "macos"))]
fn resources() -> Resources {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let metric = |key: &str| {
        status
            .lines()
            .find_map(|s| s.strip_prefix(key)?.split_whitespace().next()?.parse().ok())
    };
    Resources {
        rss_kib: metric("VmRSS:"),
        threads: metric("Threads:"),
        // The directory iterator temporarily owns a descriptor.
        fds: std::fs::read_dir("/proc/self/fd")
            .ok()
            .and_then(|d| d.count().checked_sub(1)),
    }
}

pub(super) fn report(n: usize, phase: &str) {
    let Resources {
        rss_kib,
        threads,
        fds,
    } = resources();
    let display = |v: Option<usize>| {
        v.filter(|x| *x > 0)
            .map_or_else(|| "unavailable".into(), |x| x.to_string())
    };
    eprintln!(
        "scale gate: n={n} process {phase} RSS_KiB={} threads={} fds={}",
        display(rss_kib),
        display(threads),
        display(fds)
    );
}
