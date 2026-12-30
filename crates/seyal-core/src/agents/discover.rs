//! Wrapper-aware discovery, suspended identity and launch presets (AGT-033/034/035).
//!
//! Discovery reads the real process table. A process name alone never confirms an agent: the
//! screen must also match the manifest's `identify` text. When a launch wrapper (container, VM,
//! sandbox, remote shell) sits between us and the program, its inside is unknown, not guessed.

use crate::agent_path;
use std::{collections::HashMap, sync::Arc};

use serde_json::{Value, json};

use super::{now_ms, req_str};
use crate::runtime::{CallResult, Runtime, err};

pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    pub stat: String,
    pub comm: String,
}

pub fn base(comm: &str) -> String {
    let c = comm.trim_start_matches('-');
    c.rsplit('/').next().unwrap_or(c).to_string()
}

#[cfg(test)]
thread_local! {
    /// How many times this thread forked `ps` for one process's name (a test watches the supervisor).
    pub(crate) static COMM_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The name one process runs under, as `ps` reports it (a launcher link keeps its own name), or
/// `None` when the process is gone or `ps` stalls.
pub fn process_comm(pid: i32) -> Option<String> {
    #[cfg(test)]
    COMM_READS.with(|n| n.set(n.get() + 1));
    let mut c = crate::childenv::command("ps");
    c.args(["-o", "comm=", "-p", &pid.to_string()]);
    let o = crate::childenv::run_output(c, crate::childenv::PS_TIMEOUT, 64 << 10).ok()?;
    if !o.success() || !o.complete {
        return None;
    }
    let comm = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (!comm.is_empty()).then_some(comm)
}

/// The command line of one process, program first (whitespace-split, as `ps` prints it), or
/// `None` when it is gone or `ps` stalls. Asked only for interpreters and launchers.
pub fn process_args(pid: i32) -> Option<Vec<String>> {
    let mut c = crate::childenv::command("ps");
    c.args(["-o", "args=", "-p", &pid.to_string()]);
    let o = crate::childenv::run_output(c, crate::childenv::PS_TIMEOUT, 64 << 10).ok()?;
    if !o.success() || !o.complete {
        return None;
    }
    let line = String::from_utf8_lossy(&o.stdout);
    let words: Vec<String> = line.split_whitespace().map(String::from).collect();
    (!words.is_empty()).then_some(words)
}

pub fn process_table() -> Vec<Proc> {
    let mut c = crate::childenv::command("ps");
    c.args(["-A", "-o", "pid=,ppid=,stat=,comm="]);
    // A stalled `ps` returns an empty table within the bound (this runs on the supervisor).
    let Ok(o) = crate::childenv::run_output(c, crate::childenv::PS_TIMEOUT, 16 << 20) else {
        return vec![];
    };
    if !o.success() || !o.complete {
        return vec![];
    }
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let ppid = it.next()?.parse().ok()?;
            let stat = it.next()?.to_string();
            let comm = it.collect::<Vec<_>>().join(" ");
            Some(Proc {
                pid,
                ppid,
                stat,
                comm,
            })
        })
        .collect()
}

pub fn base_pid_matches_kind(kind: &str, pid: i32, manifest: &super::manifest::Manifest) -> bool {
    let table = process_table();
    if let Some(proc) = table.iter().find(|p| p.pid == pid) {
        return super::identify::kind_of(manifest, &proc.comm, || process_args(pid), None)
            .is_some_and(|i| i.kind == kind);
    }
    false
}

impl Runtime {
    pub(crate) fn discover_call(self: &Arc<Self>, m: &str, p: &Value) -> Option<CallResult> {
        Some(match m {
            "agent.discover" => self.x_discover(p),
            "agent.presets" => Ok(self.x_presets(p["verify"] == true)),
            "agent.start_preset" => self.x_start_preset(p),
            "agent.auto_detect" => self.x_auto_detect(),
            _ => return None,
        })
    }

    /// Auto-detect agents from foreground processes in all sessions.
    /// Returns a list of (session_id, kind) pairs for processes matching manifest agent kinds.
    pub(crate) fn x_auto_detect(self: &Arc<Self>) -> CallResult {
        let manifest = self.x_inner(|i| i.manifest.active.clone());
        let sessions: Vec<String> = self.sessions.locked().keys().cloned().collect();
        let mut detected: Vec<(String, String, String)> = vec![];
        let table = process_table();

        for sid in sessions {
            if let Ok(s) = self.get(&sid) {
                let (_, fg_pid) = s.pids();
                if let Some(fg) = fg_pid
                    && let Some(proc) = table.iter().find(|p| p.pid == fg)
                    && let Some(found) = super::identify::kind_of(
                        &manifest.manifest,
                        &proc.comm,
                        || process_args(fg),
                        None,
                    )
                {
                    detected.push((sid, found.kind, base(&proc.comm)));
                }
            }
        }

        Ok(json!({"detected": detected}))
    }

    fn get_wrappers(self: &Arc<Self>) -> Vec<String> {
        let manifest = self.x_inner(|i| i.manifest.active.clone());
        let mut wrappers = manifest.manifest.wrappers.clone();

        if let Some(user_setting) = self.settings.locked().get("agents.wrappers")
            && let Some(user_str) = user_setting.as_str()
            && !user_str.is_empty()
        {
            if let Ok(user_list) = serde_json::from_str::<Vec<String>>(user_str) {
                wrappers.extend(user_list);
            } else {
                for item in user_str.split(',') {
                    let trimmed = item.trim();
                    if !trimmed.is_empty() {
                        wrappers.push(trimmed.to_string());
                    }
                }
            }
        }

        wrappers.sort();
        wrappers.dedup();
        wrappers
    }

    fn x_discover(self: &Arc<Self>, p: &Value) -> CallResult {
        let name = req_str(p, "agent")?;
        let (v, sid) = self.x_state(name)?;
        let (child, fg) = self.get(&sid)?.pids();
        let table = process_table();
        let Some(root) = child.map(|c| c as i32) else {
            return Ok(
                json!({"agent": name, "classification": "unknown", "reason": "no_process_id"}),
            );
        };
        // Descendants of the pty child (including it), bounded.
        let mut set = vec![root];
        let mut i = 0;
        while i < set.len() && set.len() < 64 {
            let cur = set[i];
            set.extend(table.iter().filter(|x| x.ppid == cur).map(|x| x.pid));
            i += 1;
        }
        let procs: Vec<&Proc> = table.iter().filter(|x| set.contains(&x.pid)).collect();
        let occupant_alive = procs.iter().any(|x| x.pid == root);
        let text = v["text"].as_str().unwrap_or("").to_lowercase();
        let declared = v["kind"].as_str().unwrap_or("").to_string();
        let manifest = self.x_inner(|i| i.manifest.active.clone());
        // Match process names against every kind, but remember which kind is declared.
        let mut candidates: HashMap<String, Vec<i32>> = HashMap::new();
        for pr in &procs {
            if let Some(found) = super::identify::kind_of(
                &manifest.manifest,
                &pr.comm,
                || process_args(pr.pid),
                None,
            ) {
                candidates.entry(found.kind).or_default().push(pr.pid);
            }
        }
        let wrapper_names = self.get_wrappers();
        let wrappers: Vec<String> = procs
            .iter()
            .map(|x| base(&x.comm))
            .filter(|b| wrapper_names.contains(b))
            .collect();
        let (class, kind, reason): (&str, Option<String>, &str) =
            if let Some((k, _)) = candidates.iter().find(|(k, _)| {
                manifest
                    .kind(k)
                    .is_some_and(|km| km.identify.iter().any(|s| text.contains(&s.to_lowercase())))
            }) {
                (
                    "confirmed",
                    Some(k.clone()),
                    "process name and screen both match the manifest",
                )
            } else if let Some((k, _)) = candidates.iter().next() {
                (
                    "process_name_only",
                    Some(k.clone()),
                    "name matched but the screen does not confirm it; not trusted",
                )
            } else if !wrappers.is_empty() {
                if let Some((k, _)) =
                    manifest.manifest.kinds.iter().find(|(_, km)| {
                        km.identify.iter().any(|s| text.contains(&s.to_lowercase()))
                    })
                {
                    (
                        "screen_only",
                        Some(k.clone()),
                        "wrapper hides process but screen identifies the agent",
                    )
                } else {
                    (
                        "unknown",
                        None,
                        "wrapper_hides_process: a launch wrapper is the visible process",
                    )
                }
            } else {
                ("unknown", None, "no known agent process in the tree")
            };
        let main_stopped = procs
            .iter()
            .any(|x| x.pid == root && x.stat.starts_with('T'))
            || procs
                .iter()
                .any(|x| Some(x.pid) == fg && x.stat.starts_with('T'));
        // Identity: retained across suspension; invalidated only when a different process
        // occupies the session (a new child pid under the same name).
        let (invalidated, since) = self.x_per(name, &sid, |per| {
            let inval = per.child_pid.is_some_and(|c| c as i32 != root);
            if inval {
                per.child_pid = Some(root as u32);
                per.stopped_since = None;
            }
            if per.child_pid.is_none() {
                per.child_pid = Some(root as u32);
            }
            if main_stopped {
                per.stopped_since.get_or_insert(now_ms());
            } else {
                per.stopped_since = None;
            }
            (inval, per.stopped_since)
        });
        // Discovery tracks the process independently of the agent's turn lifecycle.
        let exited = v["process"]["exited"] == true || !occupant_alive;
        let lifecycle = if exited {
            "exited"
        } else if main_stopped {
            "stopped"
        } else {
            "running"
        };
        Ok(
            json!({"agent": name, "declared_kind": declared, "classification": class, "kind": kind,
            "reason": reason, "confirmed": class == "confirmed",
            "process_lifecycle": lifecycle, "stopped_since_ms": since,
            "identity": {"retained": !exited && !invalidated, "invalidated": invalidated},
            "wrappers": wrappers,
            "processes": procs.iter().take(32).map(|x| json!({"pid": x.pid, "name": base(&x.comm), "stat": x.stat})).collect::<Vec<_>>(),
            "source": "observed",
            "note": "stopped is not done: a suspended agent keeps its identity; done means the process exited"}),
        )
    }

    /// What probing an installed program printed. Running a program named in a manifest is a
    /// `control` decision: that caller runs it and the answer is kept; a read caller only gets
    /// the kept answer (`None` when nobody with `control` ran it yet), never a run (HND-05).
    pub(crate) fn probe_output(
        &self,
        key: String,
        run: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        if crate::access::current().has("control") {
            let out = run();
            self.x_inner(|i| {
                if i.probes.len() < 256 || i.probes.contains_key(&key) {
                    i.probes.insert(key, out.clone());
                }
            });
            out
        } else {
            self.x_inner(|i| i.probes.get(&key).cloned().flatten())
        }
    }

    /// Successful top-level help for the exact installed executable. A replacement at the
    /// same pathname must advertise its own capabilities.
    fn launch_help(&self, executable: &std::path::Path) -> Option<String> {
        use std::os::unix::fs::MetadataExt;
        let key_for = || {
            let m = std::fs::metadata(executable).ok()?;
            Some(format!(
                "launch:{}:{}:{}:{}:{}:{}:{}:{}",
                executable.display(),
                m.dev(),
                m.ino(),
                m.len(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec()
            ))
        };
        let key = key_for()?;
        if let Some(help) = self.x_inner(|i| i.probes.get(&key).cloned().flatten()) {
            return Some(help);
        }
        self.probe_output(key.clone(), || {
            let setting = self.setting_str("agents.command_path");
            let path = agent_path::child_path(&setting);
            let probe = |arg| {
                let mut command = agent_path::command(executable, path.as_deref());
                command.arg(arg);
                let result = crate::childenv::run_output(
                    command,
                    std::time::Duration::from_secs(3),
                    256 * 1024,
                )
                .ok()?;
                (result.complete && result.success())
                    .then(|| result.stdout_text() + &result.stderr_text())
                    .filter(|s| !s.trim().is_empty())
            };
            probe("--version")?;
            let help = probe("--help")?;
            (key_for().as_ref() == Some(&key)).then_some(help)
        })
    }

    pub(super) fn add_private_server_flag(
        &self,
        kind: Option<&super::manifest::KindManifest>,
        launch: &mut super::launch::Resolved,
    ) {
        if launch.origin != super::launch::Origin::Explicit
            && let Some(flag) = kind.and_then(|kind| kind.private_server_flag.as_ref())
            && !launch.argv[1..].contains(flag)
            && self
                .launch_help(std::path::Path::new(&launch.argv[0]))
                .is_some_and(|help| documents_option(&help, std::slice::from_ref(flag)))
        {
            launch.argv.insert(1, flag.clone());
        }
    }

    /// With `verify`, asks each installed harness for its own `--help` and checks that every
    /// flag and value a preset passes is something that build documents. `supported:null`
    /// means it could not be checked (not installed or no help text), never "assumed fine".
    fn x_presets(self: &Arc<Self>, verify: bool) -> Value {
        let m = self.x_inner(|i| i.manifest.active.clone());
        let mut kinds: Vec<_> = m
            .manifest
            .kinds
            .iter()
            .filter(|(_, k)| !k.command.is_empty() && !k.hide_presets)
            .collect();
        kinds.sort_by_key(|(k, _)| (*k).clone());
        let setting = self.setting_str("agents.command_path");
        json!(kinds.into_iter().map(|(k, km)| {
            let executable = agent_path::find_for_inventory(&km.command[0], &setting);
            let installed = executable.is_some();
            let launch_help = executable.as_deref().filter(|_| {
                verify && (km.private_server_flag.is_some()
                    || km.permissions.iter().any(|p| !p.verified_fallbacks.is_empty()))
            }).and_then(|exe| self.launch_help(exe));
            let help = executable.filter(|_| verify).map(|exe| {
                let args = &km.command[1..];
                self.probe_output(format!("help:{}\u{1f}{}", exe.display(), args.join("\u{1f}")), || {
                    let probe_args: Vec<&str> = args.iter().map(String::as_str).chain(["--help"]).collect();
                    agent_path::probe(&exe, &probe_args, &setting, std::time::Duration::from_secs(8), 256 * 1024)
                        .filter(|h| h.len() > 40)
                })
            });
            // Every token a preset option adds must appear in the help of the installed build.
            let check = |args: &[String]| -> Value {
                match &help {
                    Some(Some(h)) => {
                        let missing: Vec<&String> = args
                            .iter()
                            .filter(|a| !a.contains("{}") && !h.contains(a.as_str()))
                            .collect();
                        json!({"supported": missing.is_empty(), "missing": missing})
                    }
                    _ => json!({"supported": null}),
                }
            };
            json!({"kind": k, "installed": installed, "command": km.command,
            "models": km.models, "efforts": km.efforts,
            "permissions": km.permissions.iter().map(|p| {
                let mut o = json!({"name": p.name, "weakens_approvals": p.weakens, "about": p.about});
                if verify {
                    o["verified"] = if p.verified_fallbacks.is_empty() {
                        check(&p.args)
                    } else {
                        json!({"supported": launch_help.as_ref().map(|h| permission_form(p, h).is_some())})
                    };
                }
                o
            }).collect::<Vec<_>>(),
            "options": verify.then(|| json!({"model": check(&km.model_args), "effort": check(&km.effort_args)})),
            "default_permission": km.default_permission, "hosts": ["local"],
            "private_server": km.private_server_flag.as_ref().and_then(|flag|
                launch_help.as_ref().map(|h| documents_option(h, std::slice::from_ref(flag)))) ,
            "verified_against": help.as_ref().map(|h| h.is_some())})}).collect::<Vec<_>>())
    }

    /// The argv and applied options for a preset selection (model, effort, permission), after
    /// checking each against the manifest. Weakening approvals needs `confirm_weaken`.
    pub(crate) fn preset_argv_from(
        self: &Arc<Self>,
        m: &super::manifest::Loaded,
        kind: &str,
        p: &Value,
    ) -> Result<(Vec<String>, Vec<Value>), crate::proto::ErrorBody> {
        let km = m
            .kind(kind)
            .filter(|k| !k.command.is_empty() && !k.hide_presets)
            .ok_or_else(|| err("invalid_params", format!("no preset for kind {kind}")))?;
        let mut argv = km.command.clone();
        let mut applied = vec![];
        let subst = |args: &[String], v: &str| -> Vec<String> {
            args.iter().map(|a| a.replace("{}", v)).collect()
        };
        for (field, val, list, args) in [
            ("model", p["model"].as_str(), &km.models, &km.model_args),
            ("effort", p["effort"].as_str(), &km.efforts, &km.effort_args),
        ] {
            let Some(v) = val else { continue };
            if args.is_empty() {
                return Err(err(
                    "unsupported_option",
                    format!("{kind} has no {field} option"),
                ));
            }
            // An empty model list means any value passes through (names change often).
            if !list.is_empty() && !list.iter().any(|x| x == v) {
                return Err(err(
                    "unsupported_option",
                    format!("{field} {v} is not supported for {kind}"),
                ));
            }
            if v.starts_with('-') || v.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err(err("invalid_params", format!("bad {field}")));
            }
            argv.extend(subst(args, v));
            applied.push(json!({field: v}));
        }
        let perm = p["permission"]
            .as_str()
            .or(km.default_permission.as_deref());
        if let Some(pn) = perm {
            let pm = km
                .permissions
                .iter()
                .find(|x| x.name == pn)
                .ok_or_else(|| {
                    err(
                        "unsupported_option",
                        format!("permission {pn} is not supported for {kind}"),
                    )
                })?;
            if pm.weakens && !p["confirm_weaken"].as_bool().unwrap_or(false) {
                return Err(err(
                    "weakens_approvals",
                    format!(
                        "permission {pn} lowers approval prompts; pass confirm_weaken to select it"
                    ),
                ));
            }
            if pm.verified_fallbacks.is_empty() {
                argv.extend(pm.args.clone());
            } else {
                let exe = self.resolve_program(&argv[0], super::launch::Origin::Kind)?;
                let help = self.launch_help(std::path::Path::new(&exe));
                let args = help
                    .as_deref()
                    .and_then(|help| permission_form(pm, help))
                    .ok_or_else(|| {
                        err(
                            "unsupported_option",
                            format!(
                                "the installed {kind} does not advertise a compatible {pn} mode"
                            ),
                        )
                    })?;
                argv.extend(args.iter().cloned());
                // Bind the option check and the execution to the same resolved program.
                argv[0] = exe;
            }
            applied.push(json!({"permission": pn, "weakens_approvals": pm.weakens}));
        }
        Ok((argv, applied))
    }

    fn x_start_preset(self: &Arc<Self>, p: &Value) -> CallResult {
        let kind = req_str(p, "kind")?;
        if p["host"].as_str().is_some_and(|h| h != "local") {
            return Err(err("unsupported", "only host local is supported"));
        }
        let active_profile = self.x_inner(|inner| inner.manifest.active.clone());
        let (argv, applied) = self.preset_argv_from(&active_profile, kind, p)?;
        let mut sp = json!({"kind": kind});
        // Where and how it starts is `agent.start`'s own business; the preset only adds options.
        for k in [
            "name",
            "workspace",
            "parent",
            "role",
            "lifetime",
            "placement",
            "anchor",
            "tab",
            "dir",
            "cwd",
            "worktree",
            "prompt",
            "focus",
            "from",
        ] {
            if !p[k].is_null() {
                sp[k] = p[k].clone();
            }
        }
        let mut launch_argv = argv.clone();
        launch_argv[0] = self.resolve_program(&launch_argv[0], super::launch::Origin::Kind)?;
        let mut resolved = super::launch::Resolved {
            argv: launch_argv,
            origin: super::launch::Origin::Kind,
        };
        self.add_private_server_flag(active_profile.kind(kind), &mut resolved);
        let argv = std::iter::once(argv[0].clone())
            .chain(resolved.argv[1..].iter().cloned())
            .collect::<Vec<_>>();
        let profile_sha256 = active_profile.sha256.clone();
        let name = sp["name"].as_str().map(str::to_owned);
        let mut r = super::launch::with_resolved(
            self,
            name.as_deref(),
            kind,
            None,
            Some(profile_sha256),
            resolved,
            || self.call_implied("agent.start", sp),
        )?;
        r["preset"] = json!({"applied": applied, "argv": argv});
        Ok(r)
    }
}

/// Match a flag on its help option line, and values within that option's block.
fn documents_option(help: &str, args: &[String]) -> bool {
    let Some((flag, values)) = args.split_first() else {
        return false;
    };
    let tokens = |line: &str| {
        line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let mut section = false;
    let mut seen = Vec::new();
    for raw in help.lines() {
        let line = raw.trim();
        if line.starts_with('-') {
            let names = line.split("  ").next().unwrap_or(line);
            section = tokens(names).contains(flag);
            seen.clear();
        } else if !line.is_empty() && !raw.starts_with(char::is_whitespace) {
            section = false;
        }
        if section {
            seen.extend(tokens(line));
            if values.is_empty()
                || seen
                    .iter()
                    .position(|word| word == "choices")
                    .is_some_and(|start| {
                        values.iter().all(|value| seen[start + 1..].contains(value))
                    })
            {
                return true;
            }
        }
    }
    false
}

fn permission_form<'a>(perm: &'a super::manifest::Perm, help: &str) -> Option<&'a [String]> {
    std::iter::once(&perm.args)
        .chain(&perm.verified_fallbacks)
        .find(|args| documents_option(help, args))
        .map(Vec::as_slice)
}
