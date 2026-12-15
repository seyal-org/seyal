use std::collections::HashMap;

use serde_json::Value;

use crate::{activity, engine::ShellPhase};

/// The first surviving member of each group is a fallback when a pipeline's leader has exited.
pub(super) fn foreground_members(table: &[activity::Row]) -> HashMap<i32, i32> {
    let mut members = HashMap::new();
    for row in table
        .iter()
        .filter(|r| r.pgid > 0 && !r.stat.starts_with('Z'))
    {
        members
            .entry(row.pgid)
            .and_modify(|pid: &mut i32| {
                if *pid != row.pgid {
                    *pid = if row.pid == row.pgid {
                        row.pid
                    } else {
                        (*pid).min(row.pid)
                    };
                }
            })
            .or_insert(row.pid);
    }
    members
}

pub(super) fn foreground_name(group: i32, members: &HashMap<i32, i32>) -> Option<String> {
    let name = |pid| {
        // SAFETY: getpgid accepts any positive PID, and a process that has gone away returns -1.
        let current_group = unsafe { libc::getpgid(pid) };
        // A cached process-table PID might have been recycled since the capture.
        (current_group == group)
            .then(|| executable_name(pid))
            .flatten()
    };
    name(group)
        .or_else(|| name(*members.get(&group)?))
        .map(|s| activity::plain(&s, 120))
        .filter(|s| !s.trim().is_empty())
}

#[cfg(target_os = "linux")]
fn executable_name(pid: i32) -> Option<String> {
    let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    let name = path.file_name()?.to_string_lossy();
    Some(name.strip_suffix(" (deleted)").unwrap_or(&name).to_owned())
}

#[cfg(target_os = "macos")]
fn executable_name(pid: i32) -> Option<String> {
    let mut path = [0u8; 4096];
    // SAFETY: path is writable for its advertised length and lives for the duration of the call.
    let size = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    if size <= 0 {
        return None;
    }
    let path = std::ffi::CStr::from_bytes_until_nul(&path)
        .ok()?
        .to_string_lossy();
    std::path::Path::new(path.as_ref())
        .file_name()?
        .to_str()
        .map(str::to_owned)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn executable_name(_pid: i32) -> Option<String> {
    None
}

/// A foreground label identifies an executable. Status needs separate lifecycle evidence.
pub(super) fn status(
    shell: ShellPhase,
    exit: Option<u32>,
    foreground_job: bool,
    agent: Option<&Value>,
    approval: bool,
) -> Option<(&'static str, &'static str)> {
    if let Some(code) = exit {
        return Some((
            if code == 0 { "succeeded" } else { "failed" },
            "session_exit",
        ));
    }
    if approval {
        return Some(("approval", "runtime_approval"));
    }
    if let Some(agent) = agent {
        // Read the current report directly. Agent activity also shows screen-text heuristics,
        // which cannot establish an approval, waiting state or completion.
        if agent["process"]["exited"] == false && agent["report"]["stale"] == false {
            return Some((
                match agent["report"]["state"].as_str()? {
                    "working" => "working",
                    "blocked" => "awaiting_input",
                    "done" => "completed",
                    "idle" => "idle",
                    _ => return None,
                },
                "agent_report",
            ));
        }
        // A shell starting an agent does not establish the agent's current phase.
        return None;
    }
    let lifecycle = match shell {
        ShellPhase::Running => "running",
        ShellPhase::Prompt if !foreground_job => "idle",
        ShellPhase::Completed(Some(0)) if !foreground_job => "succeeded",
        ShellPhase::Completed(Some(_)) if !foreground_job => "failed",
        ShellPhase::Completed(None) if !foreground_job => "completed",
        _ => return None,
    };
    Some((lifecycle, "shell_integration"))
}
