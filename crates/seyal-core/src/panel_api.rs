//! Accessors for the window's information panels: what the sidebar lists (a row per pane with
//! its folder, git branch, foreground process and agent) and the pager pane that shows one file's diff. Both are
//! built from existing actions and observed state; nothing here is a claim.

use crate::sync::LockExt;
use std::{
    collections::HashMap,
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    activity::process_snapshot,
    proto::ErrorBody,
    runtime::{ActionSpec, CallResult, Runtime, err, params},
    vcs::repo_of,
};

mod attention;
mod identity;
mod process;
pub(crate) mod project;
mod typed_record;
pub(crate) mod typed_ssh;
mod workflow_target;

pub(crate) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "panel.state",
        description: "Rows for panes in workspace and tab order, the focused pane, and activity. Each row may have a foreground process label and a separate lifecycle status with a source. A row's title_source says where its title came from: manual (set by a person), template (expanded from the title template) or none (no title was set; title is then the pane id). An agent on a row carries its kind, stable run and lineage IDs, driver, and the current explicit managed task when available; task attention is included only when Core reports it. An agent row carries the display label in agent_title and its provenance in agent_title_source (manual or generated). processes:false skips process-table inspection; by default background processes are included while the sidebar is shown. Each row's attention has class, text, source, inferred, code (an exit code where stated), key and hidden: an outcome (failed, exited, success) with stated evidence has a key that inbox.dismiss, inbox.snooze and inbox.restore take, and new evidence gets a new key; hidden is {until_ms} while cleared (null) or snoozed",
        scope: "read",
        params: "{processes?}",
    },
    ActionSpec {
        name: "panel.toggle",
        description: "Show or hide a panel of the window: the pane sidebar, the right panel, or its changes, files or activity view (on omitted flips it). `compact` switches the sidebar between its full form and the rail",
        scope: "control",
        params: "{panel:sidebar|compact|right|changes|files|activity, on?}",
    },
    ActionSpec {
        name: "diff.view",
        description: "Open a new pane that pages the observed diff of one changed file (or of every change): `q` closes it. The diff is plain text with control characters removed",
        scope: "control",
        params: "{path, file?}",
    },
];

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

/// Longest diff text handed to the pager.
const MAX_VIEW: usize = 1 << 20;

/// Colours a unified diff for a pager and removes every other control character: file contents
/// are untrusted and must not be able to drive the viewing terminal.
pub(crate) fn pager_text(diff: &str) -> String {
    let mut out = String::with_capacity(diff.len() + diff.len() / 8);
    for line in diff.lines() {
        let line: String = line
            .chars()
            .map(|c| {
                if c == '\t' {
                    c
                } else if c.is_control() {
                    '\u{fffd}'
                } else {
                    c
                }
            })
            .collect();
        let colour = match line.as_bytes().first() {
            _ if line.starts_with("+++") || line.starts_with("---") => "1",
            Some(b'+') => "32",
            Some(b'-') => "31",
            Some(b'@') => "36",
            _ if line.starts_with("diff ") => "1;33",
            _ => "",
        };
        if colour.is_empty() {
            out.push_str(&line);
        } else {
            out.push_str(&format!("\x1b[{colour}m{line}\x1b[0m"));
        }
        out.push('\n');
    }
    out
}

/// The part of a git diff that concerns `file`.
pub(crate) fn file_section(diff: &str, file: &str) -> String {
    let mut out = String::new();
    let mut keep = false;
    for line in diff.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            keep = line.trim_end().ends_with(&format!(" b/{file}"));
        }
        if keep {
            out.push_str(line);
        }
    }
    out
}

fn private_diff_file() -> Result<(PathBuf, std::fs::File), ErrorBody> {
    let uid = crate::platform::sys::euid();
    let dir = std::env::temp_dir().join(format!("{}-diff-{uid}", seyal_client::channel::DIR));
    let io = |e: std::io::Error| err("io", e.to_string());
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io(e)),
    }
    let meta = std::fs::symlink_metadata(&dir).map_err(io)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(err("io", "diff directory is not private to this user"));
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let path = dir.join(format!("{}-{nanos}.diff", std::process::id()));
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(io)?;
    Ok((path, file))
}

#[derive(Deserialize, Default)]
struct StateArgs {
    processes: Option<bool>,
}

/// The status a pane's header shows, from the session's own evidence. The timeline recorder calls
/// this too, so a recorded state can never disagree with the header. `pids` is
/// `Session::pids()`, passed in because the panel already reads it for the foreground name.
pub(crate) fn lifecycle_status(
    evidence: (crate::engine::ShellPhase, Option<u32>),
    remote: bool,
    pids: (Option<u32>, Option<i32>),
    agent: Option<&Value>,
    approval: bool,
) -> Option<(&'static str, &'static str)> {
    let (child, foreground) = pids;
    let (shell, exit) = evidence;
    let foreground_job = foreground.is_some_and(|group| u32::try_from(group).ok() != child);
    process::status(
        shell,
        exit.filter(|_| !remote),
        foreground_job,
        agent,
        approval,
    )
}

#[derive(Deserialize)]
struct Toggle {
    panel: String,
    on: Option<bool>,
}

#[derive(Deserialize)]
struct View {
    path: PathBuf,
    file: Option<String>,
}

impl Runtime {
    pub(crate) fn panel_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "panel.state" => self.panel_state(params(p).unwrap_or_default()),
            "diff.view" => self.diff_view(params(p)?),
            "panel.toggle" => self.panel_toggle(params(p)?),
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    fn panel_state(self: &Arc<Self>, a: StateArgs) -> CallResult {
        let (focus, tab, active_workspace, pane_ids) = {
            let m = self.model.locked();
            let ws = m.workspaces.get(m.active_workspace);
            let tab = ws.and_then(|w| w.tabs.get(w.active_tab));
            let mut ids = Vec::new();
            for w in &m.workspaces {
                for t in &w.tabs {
                    let mut panes = Vec::new();
                    if let Some(r) = &t.root {
                        r.panes(&mut panes);
                    }
                    for pane in panes {
                        ids.push((pane, t.id.clone(), t.name.clone(), w.id.clone()));
                    }
                }
            }
            (
                tab.and_then(|t| t.focus.clone()),
                tab.map(|t| t.id.clone()),
                ws.map(|w| w.id.clone()),
                ids,
            )
        };
        let titles = self.panel_titles()?;
        let by_pane: HashMap<_, _> = titles
            .iter()
            .filter_map(|t| Some((t["pane"].as_str()?, t)))
            .collect();
        // Where each session runs: the destination of one opened with `remote.session`, and
        // whether it is not known (#431). A session with no metadata is not known to be local.
        let endpoints: HashMap<String, (&'static str, Option<String>)> = self
            .st
            .meta
            .locked()
            .iter()
            .map(|(session, m)| (session.clone(), (m.endpoint(), m.host.clone())))
            .collect();
        let mut agents = self
            .call("agent.list", json!({}))
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let approvals = self.panes_awaiting_approval();
        if !approvals.is_empty() {
            for agent in &mut agents {
                let identity = crate::agent::view_pane(agent).zip(agent["session"].as_str());
                if identity.is_some_and(|(pane, session)| {
                    approvals.contains(&(pane.to_owned(), session.to_owned()))
                }) {
                    agent["approval_pending"] = json!(true);
                    self.add_agent_state_projection(agent);
                }
            }
        }
        let agents_by_location: HashMap<_, _> = agents
            .iter()
            .filter_map(|a| Some(((a["pane"].as_str()?, a["session"].as_str()?), a)))
            .collect();
        let inspect = a.processes.unwrap_or(true);
        let personal = crate::access::acts_for_person(&crate::access::current());
        let background = a
            .processes
            .unwrap_or_else(|| self.setting_str("ui.sidebar") != "hidden");
        let snapshot = (inspect && (!pane_ids.is_empty() || background))
            .then(process_snapshot)
            .flatten();
        let table = snapshot.as_ref().map(|rows| rows.as_slice());
        let members = std::cell::OnceCell::new();
        let mut repositories = HashMap::new();
        let markers = self.setting_str("ui.project_markers");
        let remote_programs = identity::parse_programs(&self.setting_str("ui.remote_programs"));
        let kube = self.kube_panel_view();
        let mut rows = Vec::with_capacity(pane_ids.len());
        let mut fronts = Vec::new();
        for (pane, tab_id, tab_name, workspace) in pane_ids {
            let Some(t) = by_pane.get(pane.as_str()) else {
                continue;
            };
            // What the shell reported, else (for a local program) where its process is.
            let sid = t["session"].as_str().unwrap_or("");
            let (endpoint, remote_host) = endpoints
                .get(sid)
                .map_or(("unknown", None), |(e, h)| (*e, h.as_ref()));
            let remote = endpoint != "local";
            let session = self.session(sid);
            // Only the process-verified directory is trusted to find a repository (SEC-F19-01):
            // what the shell reports is output, so a program could point this at any clone.
            let verified = match t.get("verified_cwd") {
                Some(value) if !remote => value.as_str().map(str::to_owned),
                _ => session
                    .as_ref()
                    .filter(|_| !remote)
                    .and_then(|s| crate::runtime::state::verified_cwd(s)),
            };
            let cwd = verified
                .clone()
                .or_else(|| t["cwd"].as_str().map(String::from));
            let verified_dir = verified.clone();
            let cwd_verified = verified.is_some();
            let active_pane = active_workspace.as_deref() == Some(workspace.as_str());
            let repo = if let Some(path) = verified.filter(|_| active_pane) {
                repositories
                    .entry(path.clone())
                    .or_insert_with(|| repo_of(Path::new(&path)))
                    .as_ref()
            } else {
                None
            };
            // The project the pane works in: the nearest marker folder above the verified
            // directory, local panes of the active workspace only (a remote pane's files are not
            // on this machine, and what a shell reports is not trusted to pick one).
            let project = verified_dir
                .as_deref()
                .filter(|_| active_pane)
                .and_then(|path| project::cached_project_root(Path::new(path), &markers));
            let folder = cwd
                .as_deref()
                .and_then(|c| Path::new(c).file_name())
                .map(|n| n.to_string_lossy().into_owned());
            let pane_agent = agents_by_location.get(&(pane.as_str(), sid)).copied();
            // Where an agent's process is now is part of where it works (its repository list).
            if let (Some(a), Some(dir)) =
                (pane_agent.and_then(|a| a["agent"].as_str()), &verified_dir)
            {
                self.note_agent_dir(a, sid, dir);
            }
            if pane_agent.is_some()
                && let Some(reported) = t["cwd"].as_str()
                && Some(reported) != verified_dir.as_deref()
            {
                self.record_pane_reported_path(pane.as_str(), sid, "osc", reported);
            }
            let agent = pane_agent.map(|a| {
                json!({"agent": a["agent"], "kind": a["kind"], "state": a["state"], "source": a["source"],
                    "state_id": a["state_id"], "state_word": a["state_word"], "state_priority": a["state_priority"],
                    "message": a["reported_message"], "state_secs": a["state_secs"], "wait": a["wait"],
                    "run_id": a["run_id"], "parent_run_id": a["parent_run_id"], "root_run_id": a["root_run_id"],
                    "driver": a["driver"], "current_task": a["current_task"]})
            });
            let mut row = json!({"pane": pane, "session": t["session"], "workspace": workspace,
                "tab": tab_id, "tab_name": tab_name,
                "title": t["title"], "title_source": t["source"], "cwd": cwd, "folder": folder,
                "repo": repo.as_ref().map(|(r, _)| r.display().to_string()),
                "project": project.as_ref().map(|p| p.display().to_string()),
                "branch": repo.as_ref().map(|(_, b)| b), "focused": focus.as_deref() == Some(pane.as_str()),
                "agent": agent});
            if pane_agent.is_some()
                && let Some(title) = t["agent_title"].as_str()
            {
                row["agent_title"] = json!(title);
                row["agent_title_source"] = t["agent_title_source"].clone();
                if let Some(task) = t.get("agent_title_task") {
                    row["agent_title_task"] = task.clone();
                }
            }
            if let Some(host) = remote_host {
                // Where this pane runs: the ssh destination it was opened with.
                row["host"] = json!(host);
            }
            // CONN-004: the label the pane carries, with whether it protects the pane now. In a
            // pane that left its Kubernetes context the label may no longer be true, so it goes;
            // one that protects stays, so that no switch and no forged report drops a lock.
            let left = kube.left_context(sid, session.as_deref());
            if let Some(name) = self
                .session_environment(sid)
                .filter(|name| !left || self.label_protected(name))
            {
                row["environment"] = self.label_view(&name);
            }
            // A Kubernetes pane whose place is not known counts as protected until it is.
            if left
                && row["environment"]["protected"] != true
                && self.unknown_place_protection(sid).is_some()
                && self.protection_on()
            {
                row["protected_until_known"] = json!(true);
            }
            if endpoint == "unknown" {
                // Not known to be this machine: a client must not show or inspect it as local.
                row["endpoint"] = json!("unknown");
            }
            if !t["saved_host"].is_null() {
                row["saved_host"] = t["saved_host"].clone();
            }
            if let Some(ended) = self.ended_of(sid) {
                row["ended"] = ended;
            }
            // A pane on a host (saved, or opened by address): whether its ssh has exited, with
            // any status. `ended` says why only when a saved host's ssh failed.
            if row.get("host").is_some()
                && let Some(session) = &session
            {
                row["exited"] = json!(session.exit_recorded());
            }
            let (mut inspected, mut at_prompt, mut exited) = (false, false, false);
            let mut typed = None;
            let (mut marks, mut phase, mut exit_code) = (0, None, None);
            if let Some(session) = session {
                // One reading of the shell's phase, exit and mark count serves the status, the
                // outcome's code and its key.
                let (shell, exit, finished) = session.outcome_evidence();
                (phase, exit_code, marks) = (Some(shell), exit.filter(|_| !remote), finished);
                let (child, foreground) = if remote { (None, None) } else { session.pids() };
                inspected = inspect && !remote && foreground.is_some();
                fronts.extend(self.typed_front(sid, &session, table));
                exited = !remote && exit.is_some();
                if inspect
                    && let Some(name) = foreground
                        .and_then(|group| {
                            process::foreground_name(group, || {
                                members
                                    .get_or_init(|| {
                                        process::foreground_members(
                                            table
                                                .into_iter()
                                                .flatten()
                                                .filter(|row| {
                                                    row.pgid > 0 && !row.stat.starts_with('Z')
                                                })
                                                .map(|row| (row.pgid, row.pid)),
                                        )
                                    })
                                    .get(&group)
                                    .copied()
                            })
                        })
                        .map(|name| crate::activity::plain(&name, 120))
                        .filter(|name| !name.trim().is_empty())
                {
                    row["process"] = json!(name);
                    if name.rsplit('/').next() == Some("ssh")
                        && let (Some(group), Some(rows)) = (foreground, table)
                    {
                        typed = process::leader(
                            rows,
                            group,
                            members.get().and_then(|m| m.get(&group)).copied(),
                        )
                        .and_then(|row| u32::try_from(row.pid).ok())
                        .and_then(crate::platform::process::argv)
                        .and_then(|argv| Some((typed_ssh::parse(&argv)?, argv)));
                    }
                }
                // A directly launched tool can also be a launcher or take a subcommand.
                // Initial arguments can carry private text. Only the person's own client needs
                // them for a tool tile, and an identified agent already has its own tile.
                let initial_foreground = foreground
                    .zip(child)
                    .is_some_and(|(group, pid)| i64::from(group) == i64::from(pid));
                let initial_shell = initial_foreground
                    && row["process"]
                        .as_str()
                        .is_some_and(crate::activity::is_shell);
                let front = foreground
                    .zip(child)
                    .filter(|(g, c)| inspect && i64::from(*g) != i64::from(*c))
                    .and_then(|(g, _)| u32::try_from(g).ok());
                if (front.is_some()
                    || (personal && initial_foreground && !initial_shell && pane_agent.is_none()))
                    && row["process"].is_string()
                    && let (Some(group), Some(rows)) = (foreground, table)
                {
                    let argv = process::foreground_argv(
                        rows,
                        group,
                        members.get().and_then(|m| m.get(&group)).copied(),
                    );
                    if argv.len() > 1 {
                        row["process_argv"] = json!(argv);
                    }
                }
                // A pane's initial process can hold the terminal without being a shell prompt.
                kube.mark(&mut row, sid, front, Some(&session));
                at_prompt = initial_foreground
                    && (session.is_login_shell()
                        || (initial_shell
                            && !table.into_iter().flatten().any(|r| {
                                Some(r.pid as i64) == child.map(i64::from)
                                    && crate::activity::shell_wrapper(&r.args)
                            })));
                let approval = !approvals.is_empty() && approvals.contains(&(pane, sid.to_owned()));
                if let Some((status, source)) = lifecycle_status(
                    (shell, exit),
                    remote,
                    (child, foreground),
                    pane_agent,
                    approval,
                ) {
                    row["process_status"] = json!(status);
                    row["process_status_source"] = json!(source);
                    if source == "session_exit" && status == "failed" && row["agent"].is_object() {
                        crate::agents::task::add_task_state_fields(
                            &mut row["agent"],
                            "failed",
                            false,
                            None,
                        );
                    }
                }
            }
            let status = row["process_status"]
                .as_str()
                .zip(row["process_status_source"].as_str());
            row["attention"] = attention::attention(status, pane_agent);
            let source = row["attention"]["source"].as_str().unwrap_or("");
            let code = match (source, phase) {
                ("shell_integration", Some(crate::engine::ShellPhase::Completed(c))) => {
                    c.map(i64::from)
                }
                ("session_exit", _) => exit_code.map(i64::from),
                _ => None,
            };
            let occurrence = match source {
                "shell_integration" => attention::Occurrence::Marks(marks),
                "agent_report" => attention::Occurrence::Report(
                    pane_agent.and_then(|a| a["report"]["id"].as_u64()),
                ),
                _ => attention::Occurrence::Exit,
            };
            row["attention"]["code"] = json!(code);
            row["attention"]["key"] = json!(attention::key(&row["attention"], sid, occurrence));
            row["attention"]["hidden"] = Value::Null;
            row["identity"] = identity::identity(
                &identity::Facts {
                    name: t["title"].as_str().unwrap_or(""),
                    name_source: t["source"].as_str().unwrap_or("none"),
                    cwd: row["cwd"].as_str(),
                    cwd_verified,
                    remote_host: remote_host.map(String::as_str),
                    inspected,
                    at_prompt,
                    program: row["process"].as_str(),
                    exited,
                },
                &remote_programs,
            );
            // A typed `ssh` says where it was told to go. `identity` only: the pane's own
            // `environment` is what protects it, and a command line must not set that.
            if let Some((to, argv)) = typed {
                let mut to = self.typed_destination(&to);
                // What protects the pane is shown even if `ssh` is not a listed remote program.
                if row["identity"]["connection_basis"] == "program_name"
                    || to["environment"]["protected"] == true
                {
                    let (typed_id, replay, plain) = self.typed_route_fields(&argv);
                    if let Some(id) = typed_id {
                        to["typed_id"] = json!(id);
                    }
                    to["replay"] = json!(replay);
                    to["plain"] = json!(plain);
                    self.typed_route_kept(&argv, &mut to);
                    row["identity"]["typed"] = to;
                }
            }
            rows.push(row);
        }
        // Which keyed attentions a person cleared or snoozed (`inbox.dismiss`/`inbox.snooze`).
        // A snooze that ran out simply stops hiding: nothing is recorded or announced.
        if rows.iter().any(|r| r["attention"]["key"].is_string()) {
            let now = crate::platform::now_ms();
            let work = self.work().locked();
            for row in &mut rows {
                if let Some(h) = row["attention"]["key"]
                    .as_str()
                    .and_then(|k| work.hidden.get(k))
                    .filter(|h| h.until_ms.is_none_or(|u| u > now))
                {
                    row["attention"]["hidden"] = json!({"until_ms": h.until_ms});
                }
            }
        }
        let focused = rows.iter().find(|r| r["focused"] == true).cloned();
        // The places noted above are part of this reading, not the next one.
        for agent in &mut agents {
            let places = self.agent_places(
                agent["agent"].as_str().unwrap_or(""),
                agent["session"].as_str().unwrap_or(""),
            );
            if let (Some(agent), Value::Object(places)) = (agent.as_object_mut(), places) {
                agent.extend(places);
            }
        }
        let mut activity = self.activity_view_with_table(&agents, background.then_some(table));
        self.add_panel_tasks(&mut activity, &agents);
        self.remember_typed_ssh(&fronts);
        Ok(json!({"tab": tab, "focused": focused, "rows": rows, "activity": activity}))
    }

    fn panel_toggle(self: &Arc<Self>, a: Toggle) -> CallResult {
        let (key, shown_when, on_value) = match a.panel.as_str() {
            "sidebar" => ("ui.sidebar", None, "expanded"),
            // The compact rail is on, or the full sidebar is: it never hides the sidebar.
            "compact" => ("ui.sidebar", Some("collapsed"), "collapsed"),
            "right" => ("ui.right_panel", None, "auto"),
            "changes" => ("ui.right_panel", Some("changes"), "changes"),
            "files" => ("ui.right_panel", Some("files"), "files"),
            "activity" => ("ui.right_panel", Some("activity"), "activity"),
            _ => {
                return Err(err(
                    "invalid_params",
                    "panel must be sidebar, compact, right, changes, files or activity",
                ));
            }
        };
        let current = self.setting_str(key);
        let shown = match shown_when {
            Some(view) => current == view,
            None => current != "hidden",
        };
        let on = a.on.unwrap_or(!shown);
        let off_value = if a.panel == "compact" {
            "expanded"
        } else {
            "hidden"
        };
        let value = if on { on_value } else { off_value };
        self.call("settings.set", json!({"key": key, "value": value}))?;
        Ok(json!({"panel": a.panel, "shown": on, "setting": key, "value": value}))
    }

    fn diff_view(self: &Arc<Self>, a: View) -> CallResult {
        let path = self.authorize_repo(std::path::Path::new(&a.path))?;
        let changes =
            crate::vcs::worktree::changes(&path, None, None).map_err(|e| err("git_failed", e))?;
        let diff = changes["diff"].as_str().unwrap_or("");
        let text = match &a.file {
            Some(f) => file_section(diff, f),
            None => diff.to_string(),
        };
        if text.is_empty() {
            return Err(err("not_found", "no observed change for that file"));
        }
        let mut text = pager_text(&text);
        if text.len() > MAX_VIEW {
            let mut n = MAX_VIEW;
            while !text.is_char_boundary(n) {
                n -= 1;
            }
            text.truncate(n);
            text.push_str("\n… diff cut short\n");
        }
        let (path, mut file) = private_diff_file()?;
        file.write_all(text.as_bytes())
            .map_err(|e| err("io", e.to_string()))?;
        drop(file);
        // `q` quits the pager and the pane ends with it; the copy is removed either way.
        let script = r#"f=$1; if command -v less >/dev/null 2>&1; then less -R "$f"; else cat "$f"; printf '\n(Enter closes)'; read -r _; fi; rm -f "$f""#;
        let title = a.file.as_deref().unwrap_or("changes");
        let out = self.pane_new(json!({
            "argv": ["/bin/sh", "-c", script, "seyal-diff", path],
            "title": format!("diff {title}"),
        }));
        if out.is_err() {
            let _ = std::fs::remove_file(&path);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_comes_from_head_without_running_git() {
        let dir = crate::test_support::root().join(format!("seyal-panel-{}", std::process::id()));
        let sub = dir.join("a/b");
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        let (root, branch) = repo_of(&sub).unwrap();
        assert_eq!((root, branch.as_str()), (dir.clone(), "feature/x"));
        std::fs::write(dir.join(".git/HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(repo_of(&sub).unwrap().1, "01234567");
        crate::test_support::remove_own(&dir).unwrap();
    }

    #[test]
    fn pager_text_colours_lines_and_strips_escapes() {
        let out = pager_text("+ok\n-gone\n@@ -1 +1 @@\n+bad\x1b[2J\x07\n");
        assert!(out.contains("\x1b[32m+ok\x1b[0m"));
        assert!(out.contains("\x1b[31m-gone\x1b[0m"));
        assert!(!out.contains("\x1b[2J") && !out.contains('\x07'));
    }

    #[test]
    fn file_section_picks_one_file() {
        let diff = "diff --git a/x b/x\n+1\ndiff --git a/y b/y\n+2\n";
        assert_eq!(file_section(diff, "y"), "diff --git a/y b/y\n+2\n");
        assert_eq!(file_section(diff, "z"), "");
    }
}
