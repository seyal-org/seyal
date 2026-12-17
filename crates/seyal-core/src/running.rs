//! What a person would lose by quitting or closing everything: the programs and agents running
//! across all panes, in one typed call, and the one-time notice marker the first background
//! close shows. Read-only apart from the marker; a client builds its confirmation from this and
//! nothing here is UI-only.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::sync::LockExt;

use crate::{
    keyactions,
    runtime::{ActionSpec, CallResult, Runtime, err, params},
};

pub(crate) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "session.running",
        description: "Everything running across all panes, in one call: items of kind agent (with its state: working, blocked when it needs a person, idle, done or failed) or program (a foreground program other than the shell), each with its session, pane, tab and workspace, plus how many idle shells there are and how many agent requests are waiting. The program comes from the terminal's foreground process, so it cannot see inside ssh, tmux or a container (they show as ssh, tmux or the container tool), nor jobs the shell runs in the background",
        scope: "read",
        params: "{}",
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

/// The most busy sessions looked at by name (each name is one `ps`); the rest count as idle.
const MAX_NAMED: usize = 64;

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
                params::<serde_json::Map<String, Value>>(p)?;
                self.running_items()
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

    fn running_items(self: &Arc<Self>) -> CallResult {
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
                        if let Some(p) = m.panes.iter().find(|p| p.id == pane) {
                            out.push((p.session.clone(), pane, t.id.clone(), w.id.clone()));
                        }
                    }
                }
            }
            out
        };
        let pending: Vec<Option<String>> = {
            let mut rq = self.requests.locked();
            rq.expire();
            rq.items
                .values()
                .filter(|r| r.status == crate::requests::Status::Pending)
                .map(|r| r.agent.clone())
                .collect()
        };
        let mut names: Vec<String> = self.agents.locked().keys().cloned().collect();
        names.sort();
        let mut items = vec![];
        let mut with_agent: Vec<String> = vec![];
        for n in &names {
            let Ok(v) = self.agent_json(n, false, None) else {
                continue;
            };
            let session = v["session"].as_str().unwrap_or("").to_owned();
            let waiting = pending
                .iter()
                .filter(|a| a.as_deref() == v["agent"].as_str())
                .count();
            items.push(json!({"kind": "agent", "agent": v["agent"], "name": v["kind"],
                "state": v["state"], "session": session, "pane": v["pane"],
                "tab": v["tab"]["id"], "workspace": v["workspace"], "pending_requests": waiting}));
            with_agent.push(session);
        }
        let mut idle_shells = 0usize;
        let mut named = 0usize;
        for (sid, pane, tab, ws) in &places {
            if with_agent.contains(sid) {
                continue;
            }
            let Ok(session) = self.get(sid) else { continue };
            // A pane started with its own command (not the login shell) is that program running,
            // even though it holds its own terminal, unless that command is itself a shell.
            let child = session.pids().0;
            let own_name = (!session.is_login_shell()
                && session.process_evidence().1.is_none()
                && named < MAX_NAMED)
                .then(|| child.and_then(|c| keyactions::command_name(c as i32)))
                .flatten()
                .filter(|n| !is_shell(n));
            let (busy, name) = if named >= MAX_NAMED {
                (false, None)
            } else if own_name.is_some() {
                (true, own_name)
            } else {
                keyactions::foreground_of(&session)
            };
            if busy {
                named += 1;
                items.push(json!({"kind": "program", "name": name, "session": sid,
                    "pane": pane, "tab": tab, "workspace": ws}));
            } else {
                idle_shells += 1;
            }
        }
        Ok(json!({"items": items, "idle_shells": idle_shells,
            "pending_requests": pending.len(),
            "limits": "foreground programs only: ssh, tmux and containers show as themselves, and background jobs are not seen"}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_names_are_bounded() {
        assert!(valid_notice("background-notice_1"));
        assert!(!valid_notice(""));
        assert!(!valid_notice("../x"));
        assert!(!valid_notice(&"a".repeat(33)));
    }
}
