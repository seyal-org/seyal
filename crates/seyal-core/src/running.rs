//! What a person would lose by quitting or closing everything: the programs and agents running
//! across all panes, in one typed call, and the one-time notice marker the first background
//! close shows. Read-only apart from the marker; a client builds its confirmation from this and
//! nothing here is UI-only.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::sync::LockExt;

use crate::runtime::{ActionSpec, CallResult, Runtime, err, params};

pub(crate) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "session.running",
        description: "Everything that would end with a stop, in one call: agents (with their state: working, blocked when it needs a person, idle, done or failed), programs in front of a shell, work the shell left running behind its prompt (a command ending in &), a pane's own command, and managed jobs, each with its session, pane, tab and workspace where it has one; plus how many idle shells there are and how many agent requests are waiting. Optional pane limits it to one pane. It reads the shared process table, so it cannot see inside another login session, a terminal multiplexer or a container (they show as the tool itself). Program names are printable and bounded; at most one item per session plus 64 jobs",
        scope: "read",
        params: "{pane?}",
    },
    ActionSpec {
        name: "notice.claim",
        description: "Record that a one-time notice (letters, digits, - or _) is being shown: first is true for the first caller only, ever, and is kept in Seyal's state directory (not in config). Without a state directory first is always true",
        scope: "control",
        params: "{notice}",
    },
];

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

/// Managed jobs listed (the rest are counted).
const MAX_JOBS: usize = 64;
/// Notices kept in the state directory.
const MAX_NOTICES: usize = 32;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Running {
    pane: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Notice {
    notice: String,
}

/// Whether a command name is a shell: any entry of the system's list of login shells, or the
/// user's own login shell (discovered, not a list of ours).
fn is_shell(name: &str) -> bool {
    let base = |p: &str| p.rsplit('/').next().unwrap_or(p).to_owned();
    if base(&crate::pty::login_shell()) == name {
        return true;
    }
    std::fs::read_to_string("/etc/shells").is_ok_and(|t| {
        t.lines()
            .map(str::trim)
            .filter(|l| l.starts_with('/'))
            .any(|l| base(l) == name)
    })
}

fn valid_notice(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Runtime {
    pub(crate) fn running_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "session.running" => {
                let a: Running = params(p)?;
                self.running_items(a.pane.as_deref())
            }
            "notice.claim" => {
                let a: Notice = params(p)?;
                if !valid_notice(&a.notice) {
                    return Err(err(
                        "invalid_params",
                        "notice is 1 to 32 letters, digits, - or _",
                    ));
                }
                let Some(dir) = self
                    .state_file
                    .as_ref()
                    .and_then(|f| f.parent())
                    .map(|d| d.join("notices"))
                else {
                    return Ok(json!({"first": true, "kept": false}));
                };
                crate::private::create_dir(&dir)
                    .map_err(|e| err("internal", format!("notice state: {:?}", e.kind())))?;
                // A bounded store: only a notice already kept may be asked after the cap.
                let kept = std::fs::read_dir(&dir).map_or(0, Iterator::count);
                if kept >= MAX_NOTICES && !dir.join(&a.notice).exists() {
                    return Err(err("limit", "too many one-time notices are recorded"));
                }
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(dir.join(&a.notice))
                {
                    Ok(_) => Ok(json!({"first": true, "kept": true})),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        Ok(json!({"first": false, "kept": true}))
                    }
                    Err(e) => Err(err("internal", format!("notice state: {:?}", e.kind()))),
                }
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    fn running_items(self: &Arc<Self>, only_pane: Option<&str>) -> CallResult {
        // Where each pane is: (session, pane, tab, workspace).
        let places: Vec<(String, String, String, String)> = {
            let m = self.model.locked();
            let mut out = vec![];
            for w in &m.workspaces {
                for t in &w.tabs {
                    let mut ids = vec![];
                    if let Some(r) = &t.root {
                        r.panes(&mut ids);
                    }
                    for pane in ids {
                        if only_pane.is_some_and(|o| o != pane) {
                            continue;
                        }
                        if let Some(p) = m.panes.iter().find(|p| p.id == pane) {
                            out.push((p.session.clone(), pane, t.id.clone(), w.id.clone()));
                        }
                    }
                }
            }
            out
        };
        if let Some(pane) = only_pane
            && places.is_empty()
        {
            return Err(err("not_found", format!("no pane {pane}")));
        }
        let (pending, swept): (Vec<Option<String>>, Vec<String>) = {
            let mut rq = self.requests.locked();
            let swept = rq.expire();
            let pending = rq
                .items
                .values()
                .filter(|r| r.status == crate::requests::Status::Pending)
                .map(|r| r.agent.clone())
                .collect();
            (pending, swept)
        };
        // An overdue request is withdrawn for every client, as the sweeper would.
        for id in swept {
            self.emit("request.withdrawn", json!({"id": id, "reason": "expired"}));
        }
        let mut names: Vec<String> = self.agents.locked().keys().cloned().collect();
        names.sort();
        let mut items = vec![];
        let mut with_agent: Vec<String> = vec![];
        for n in &names {
            let Ok(v) = self.agent_json(n, false, None) else {
                continue;
            };
            let session = v["session"].as_str().unwrap_or("").to_owned();
            if only_pane.is_some() && !places.iter().any(|p| p.0 == session) {
                continue;
            }
            let waiting = pending
                .iter()
                .filter(|a| a.as_deref() == v["agent"].as_str())
                .count();
            items.push(
                json!({"kind": "agent", "agent": v["agent"], "name": v["kind"],
                "state": v["state"], "session": session, "pane": v["pane"],
                "tab": v["tab"]["id"], "workspace": v["workspace"], "pending_requests": waiting}),
            );
            with_agent.push(session);
        }
        // One read of the shared process table for every pane (at most one `ps` a second).
        let table = crate::activity::process_snapshot();
        let ignore = crate::activity::list_setting(self, "activity.ignore");
        let tree = table
            .as_ref()
            .map(|t| crate::activity::Tree::new(t.as_slice()));
        let mut idle_shells = 0usize;
        for (sid, pane, tab, ws) in &places {
            if with_agent.contains(sid) {
                continue;
            }
            let Ok(session) = self.get(sid) else { continue };
            // A pane whose program has exited is neither running nor an idle shell.
            if session.process_evidence().1.is_some() || session.snapshot().exited {
                continue;
            }
            let (child, front) = session.pids();
            let Some(child) = child.map(|c| c as i32) else {
                continue;
            };
            let row = |pid: i32| {
                table
                    .as_ref()
                    .and_then(|t| t.iter().find(|r| r.pid == pid))
                    .cloned()
            };
            // A program started after the cached table was read has no row yet: ask for it.
            let label = |pid: i32, r: Option<&crate::activity::Row>| {
                r.map(|r| crate::activity::process_label(&r.args, false))
                    .filter(|n| !n.trim().is_empty())
                    .or_else(|| crate::keyactions::command_name(pid))
            };
            let child_row = row(child);
            let mut found: Option<Option<String>> = None;
            // 1. The pane's own command (not the login shell, not an interactive shell).
            if !session.is_login_shell()
                && child_row
                    .as_ref()
                    .is_none_or(|r| !interactive_shell(&r.args))
            {
                // A shell given a command (`sh -c "sleep 30"`) is only a wrapper unless it
                // replaced itself with that command: name what it is running.
                let inner = tree
                    .as_ref()
                    .zip(child_row.as_ref())
                    .and_then(|(t, r)| t.running_under(child, &r.args, shell_wrapper));
                found = Some(match inner {
                    Some(r) => label(r.pid, Some(&r)),
                    None => label(child, child_row.as_ref()),
                });
            }
            // 2. A program holding the terminal in front of the shell.
            if found.is_none()
                && let Some(front) = front
                && front != child
                && i64::from(front) != i64::from(child)
            {
                found = Some(label(front, row(front).as_ref()));
            }
            // 3. Work the shell left behind its prompt (`cmd &`).
            if found.is_none()
                && let Some(tree) = &tree
            {
                let behind = tree.background(child, front, &ignore, 1);
                if let Some(first) = behind.first() {
                    found = Some(label(first.pid, Some(first)));
                }
            }
            match found {
                Some(name) => items.push(json!({"kind": "program", "name": name, "session": sid,
                    "pane": pane, "tab": tab, "workspace": ws})),
                None => idle_shells += 1,
            }
        }
        // Managed jobs end with the service too.
        let mut jobs_total = 0usize;
        if only_pane.is_none() {
            let jobs = self
                .call("job.list", json!({}))
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default();
            for j in jobs.iter().filter(|j| j["state"] == "running") {
                jobs_total += 1;
                if jobs_total <= MAX_JOBS {
                    items.push(
                        json!({"kind": "job", "id": j["job"], "name": crate::activity::plain(
                        &crate::activity::redact(j["command"].as_str().unwrap_or("")),
                        crate::activity::MAX_LABEL)}),
                    );
                }
            }
        }
        Ok(json!({"items": items, "idle_shells": idle_shells,
            "pending_requests": pending.len(),
            "jobs_not_listed": jobs_total.saturating_sub(MAX_JOBS),
            "process_table": table.is_some(),
            "limits": "programs in front of the shell, work it left running behind the prompt and managed jobs are listed; nothing inside another login session, a terminal multiplexer or a container can be seen (they show as the tool itself)"}))
    }
}

/// Whether a command line is an interactive shell: a shell with no command to run (`-c`) and no
/// script operand, or with `-i`. A shell started with a command (`sh -c "a; b"`) or a script is
/// the program the pane runs, not an idle prompt.
fn interactive_shell(args: &str) -> bool {
    interactive_shell_by(args, is_shell)
}

/// [`interactive_shell`] with the test for a shell name given.
fn interactive_shell_by(args: &str, known: impl Fn(&str) -> bool) -> bool {
    shell_flags(args, known)
        .is_some_and(|(command, interactive, operand)| !command && (interactive || !operand))
}

/// Whether a command line is a shell given a command to run (`sh -c "cmd"`) and not asked to be
/// interactive: a wrapper whose own children are what it runs. A script (`bash build.sh`) is the
/// program itself and is not followed.
fn shell_wrapper(args: &str) -> bool {
    shell_wrapper_by(args, is_shell)
}

/// [`shell_wrapper`] with the test for a shell name given.
fn shell_wrapper_by(args: &str, known: impl Fn(&str) -> bool) -> bool {
    shell_flags(args, known).is_some_and(|(command, interactive, _)| command && !interactive)
}

/// (has `-c`, has `-i`, has an operand) of a shell's command line; None when it is not a shell.
fn shell_flags(args: &str, known: impl Fn(&str) -> bool) -> Option<(bool, bool, bool)> {
    let mut words = args.split_whitespace();
    let name = words
        .next()
        .map(|w| w.trim_start_matches('-').rsplit('/').next().unwrap_or(w))
        .unwrap_or("");
    if !known(name) {
        return None;
    }
    let (mut command, mut interactive, mut operand) = (false, false, false);
    for w in words {
        if let Some(flags) = w.strip_prefix('-').filter(|f| !f.starts_with('-')) {
            command |= flags.contains('c');
            interactive |= flags.contains('i');
        } else if !w.starts_with("--") {
            operand = true;
        }
    }
    Some((command, interactive, operand))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_with_a_command_or_a_script_is_not_an_interactive_prompt() {
        // A fixed list of shell names, so the result does not depend on the shells this
        // machine happens to have installed.
        let known = |n: &str| matches!(n, "sh" | "bash" | "zsh");
        let interactive_shell = |a: &str| interactive_shell_by(a, known);
        for idle in ["/bin/sh", "-zsh", "bash -i", "sh -i", "/bin/bash --norc"] {
            assert!(interactive_shell(idle), "{idle}");
        }
        for busy in [
            "/bin/sh -c sleep 1; sleep 30",
            "bash -lc make",
            "sh script.sh",
            "sleep 30",
            "node server.js",
        ] {
            assert!(!interactive_shell(busy), "{busy}");
        }
    }

    #[test]
    fn only_a_shell_given_a_command_is_a_wrapper() {
        let known = |n: &str| matches!(n, "sh" | "bash" | "zsh");
        for wrapper in ["/bin/sh -c sleep 30", "bash -lc make", "sh -ec ls"] {
            assert!(shell_wrapper_by(wrapper, known), "{wrapper}");
        }
        for not in [
            "bash build.sh",
            "/bin/sh",
            "-zsh",
            "bash -ic x",
            "node -c x",
            "make",
        ] {
            assert!(!shell_wrapper_by(not, known), "{not}");
        }
    }

    #[test]
    fn notice_names_are_bounded() {
        assert!(valid_notice("background-notice_1"));
        assert!(!valid_notice(""));
        assert!(!valid_notice("../x"));
        assert!(!valid_notice(&"a".repeat(33)));
    }
}
