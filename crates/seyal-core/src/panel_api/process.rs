use std::collections::HashMap;

use serde_json::Value;

use crate::engine::ShellPhase;

/// The first surviving member of each group is a fallback when a pipeline's leader has exited.
pub(super) fn foreground_members(table: impl Iterator<Item = (i32, i32)>) -> HashMap<i32, i32> {
    let mut members = HashMap::new();
    for (group, member) in table {
        members
            .entry(group)
            .and_modify(|pid: &mut i32| {
                if *pid != group {
                    *pid = if member == group {
                        member
                    } else {
                        (*pid).min(member)
                    };
                }
            })
            .or_insert(member);
    }
    members
}

pub(super) fn foreground_name(
    group: i32,
    fallback: impl FnOnce() -> Option<i32>,
) -> Option<String> {
    let checked_group = u32::try_from(group).ok()?;
    let name = |pid| {
        let pid = u32::try_from(pid).ok()?;
        crate::platform::process::foreground_executable(pid, checked_group)
    };
    name(group).or_else(|| name(fallback()?))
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
            // The report's own wait says why; without one the old values apply.
            let wait = agent["report"]["wait"]["kind"].as_str();
            return Some((
                match (agent["report"]["state"].as_str()?, wait) {
                    ("working", _) => "working",
                    ("blocked", Some("approval")) => "approval",
                    ("blocked", _) => "awaiting_input",
                    ("done", _) => "completed",
                    ("failed", _) => "failed",
                    // Background work is in the row's `wait`; this old field stays `idle` so a
                    // client that predates waits still shows the agent as idle.
                    ("idle", _) => "idle",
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_report_decides_the_status_unless_it_is_stale() {
        let got = |report: Value, exited: bool| {
            let agent = json!({"process": {"exited": exited}, "report": report});
            status(ShellPhase::Running, None, false, Some(&agent), false)
        };
        let reported = Some("agent_report");
        for (state, wait, want) in [
            ("blocked", None, "awaiting_input"),
            ("blocked", Some("input"), "awaiting_input"),
            ("blocked", Some("approval"), "approval"),
            ("idle", None, "idle"),
            ("idle", Some("background"), "idle"),
            ("working", None, "working"),
            ("done", None, "completed"),
            ("failed", Some("error"), "failed"),
        ] {
            let report =
                json!({"state": state, "stale": false, "wait": wait.map(|k| json!({"kind": k}))});
            assert_eq!(
                got(report, false),
                reported.map(|r| (want, r)),
                "{state} {wait:?}"
            );
        }
        // A stale report (the library marks an old pending approval as still fresh) or an exited
        // process shows nothing from the report.
        assert_eq!(got(json!({"state": "working", "stale": true}), false), None);
        assert_eq!(got(json!({"state": "blocked", "stale": false}), true), None);
    }
}
