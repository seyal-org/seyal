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

/// Most words of a foreground command line a client is given.
const ARGV_WORDS: usize = 8;
/// Most characters kept of each word.
const ARGV_WORD_CHARS: usize = 64;

/// The first words of the foreground group leader's command line, so a client can see what a
/// launcher (`uv run`, `sudo`, `npx`) runs. The line is untrusted: credentials are masked, every
/// word is printable and bounded, and the list is short. Keep the executable's basename so a
/// long installation path does not hide its name. It is for resolving a program only; clients must
/// not display it.
pub(super) fn foreground_argv(
    table: &[crate::activity::Row],
    group: i32,
    fallback: Option<i32>,
) -> Vec<String> {
    let Some(row) = leader(table, group, fallback) else {
        return Vec::new();
    };
    crate::activity::redact(&row.args)
        .split_whitespace()
        .take(ARGV_WORDS)
        .enumerate()
        .map(|(index, word)| {
            let word = if index == 0 {
                word.rsplit('/').next().unwrap_or(word)
            } else {
                word
            };
            crate::activity::plain(word, ARGV_WORD_CHARS)
        })
        .collect()
}

/// The foreground group's leader in the process table, else the surviving member.
pub(super) fn leader(
    table: &[crate::activity::Row],
    group: i32,
    fallback: Option<i32>,
) -> Option<&crate::activity::Row> {
    table
        .iter()
        .find(|row| row.pid == group)
        .or_else(|| fallback.and_then(|pid| table.iter().find(|row| row.pid == pid)))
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
    fn the_foreground_argv_is_short_masked_and_printable() {
        let row = |pid, args: &str| crate::activity::Row {
            pid,
            ppid: 1,
            pgid: pid,
            stat: "S+".into(),
            args: args.into(),
            secs: 0,
        };
        let long = "x".repeat(500);
        let table = [
            row(10, "uv run --token hunter2 pytest a b c d e f g h i j"),
            row(11, &format!("tool {long}")),
            row(12, "other"),
        ];
        let argv = foreground_argv(&table, 10, None);
        assert_eq!(argv.len(), ARGV_WORDS);
        assert_eq!(&argv[..5], ["uv", "run", "--token", "***", "pytest"]);
        let long_argv = foreground_argv(&table, 11, None);
        assert_eq!(long_argv[1].chars().count(), ARGV_WORD_CHARS);
        assert_eq!(foreground_argv(&table, 99, Some(12)), ["other"]);
        assert!(foreground_argv(&table, 99, None).is_empty());
    }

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

    /// The timeline records these words as states. Every word `status` can return, from every
    /// kind of evidence, must map, so renaming one here cannot silently drop a state there.
    #[test]
    fn every_status_word_maps_to_a_timeline_state() {
        use crate::timeline::State;
        let mut words = std::collections::BTreeSet::new();
        let mut note = |got: Option<(&'static str, &'static str)>| {
            if let Some((word, _)) = got {
                words.insert(word);
            }
        };
        for exit in [Some(0), Some(1), None] {
            for approval in [false, true] {
                for foreground_job in [false, true] {
                    for shell in [
                        ShellPhase::Running,
                        ShellPhase::Prompt,
                        ShellPhase::Completed(Some(0)),
                        ShellPhase::Completed(Some(2)),
                        ShellPhase::Completed(None),
                    ] {
                        note(status(shell, exit, foreground_job, None, approval));
                        for state in ["working", "blocked", "idle", "done"] {
                            for wait in [None, Some("input"), Some("approval"), Some("background")]
                            {
                                let agent = json!({"process": {"exited": false},
                                    "report": {"state": state, "stale": false,
                                        "wait": {"kind": wait}}});
                                note(status(shell, exit, foreground_job, Some(&agent), approval));
                            }
                        }
                    }
                }
            }
        }
        assert!(
            words.len() >= 7,
            "the enumeration reached few words: {words:?}"
        );
        for word in words {
            assert!(
                State::from_status(word).is_some(),
                "{word} has no timeline state"
            );
        }
    }
}
