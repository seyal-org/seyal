//! Explicit local program recovery. The saved layout identifies a pane and its process slot.
//! This private file holds the person's launch choice and the durable start reservation.

use std::{collections::BTreeMap, os::unix::fs::MetadataExt, path::PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    access::{acts_for_person, current},
    runtime::{CallResult, Runtime, err, params},
    sync::LockExt,
};

const MAX_PLANS: usize = 128;
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    argv: Vec<String>,
    cwd: String,
    executable: Executable,
}

/// The executable seen at enrollment. Replacing it requires a new confirmation.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Executable {
    /// The path used to invoke the executable, including any alias in its filename.
    path: PathBuf,
    target: PathBuf,
    device: u64,
    inode: u64,
    length: u64,
    modified: (i64, i64),
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
enum Choice {
    Program,
    Native { kind: String, id: String },
    Reported { record_id: String },
}

impl Choice {
    fn label(&self) -> &'static str {
        match self {
            Self::Program => "program",
            Self::Native { .. } => "native",
            Self::Reported { .. } => "reported",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    pane: String,
    launch: Launch,
    choice: Choice,
    pending: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u8,
    plans: BTreeMap<String, Plan>,
}

pub(super) struct Recovery {
    path: PathBuf,
    saved: Saved,
}

pub(super) struct PreparedLaunch {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

fn saved_path(rt: &Runtime) -> Option<PathBuf> {
    rt.st
        .dir
        .as_ref()
        .map(|dir| dir.join("more/program-recovery.json"))
}

impl Runtime {
    /// Recovery choices belong to the layout. Call with the layout write lock held.
    pub(crate) fn delete_saved_program_recovery(&self) -> std::io::Result<()> {
        let Some(path) = saved_path(self) else {
            return Ok(());
        };
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl Recovery {
    pub(super) fn load(rt: &Runtime) -> Result<Self, &'static str> {
        let path = saved_path(rt).ok_or("automatic recovery needs persistent state")?;
        let saved = match crate::private::read_owned_regular(&path, MAX_BYTES + 1) {
            Ok(bytes) => {
                if bytes.len() as u64 > MAX_BYTES {
                    return Err("saved recovery choices exceed their size limit");
                }
                serde_json::from_slice::<Saved>(&bytes)
                    .map_err(|_| "could not read saved recovery choices")?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved {
                version: 1,
                plans: BTreeMap::new(),
            },
            Err(_) => return Err("could not open saved recovery choices"),
        };
        if saved.version != 1 || saved.plans.len() > MAX_PLANS {
            return Err("saved recovery choices have an unsupported format");
        }
        Ok(Self { path, saved })
    }

    fn write(&self) -> Result<(), &'static str> {
        let bytes =
            serde_json::to_vec(&self.saved).map_err(|_| "could not encode recovery choices")?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("saved recovery choices exceed their size limit");
        }
        crate::private::write_durable(&self.path, &bytes)
            .map_err(|_| "could not durably save recovery choices")
    }

    /// Bind intent to the saved pane and session, revalidate it, then reserve the start on disk.
    /// The service runs this before accepting clients. A crash with a pending start is uncertain.
    pub(super) fn begin(
        &mut self,
        rt: &Runtime,
        pane: &str,
        session: &str,
        local: bool,
    ) -> Result<Option<PreparedLaunch>, &'static str> {
        let Some(plan) = self.saved.plans.get_mut(session).filter(|p| p.pane == pane) else {
            return Ok(None);
        };
        if plan.pending {
            return Err(
                "previous recovery start was interrupted; confirm the recovery choice again",
            );
        }
        if !local || rt.st.layout_outcome["outcome"] != "ok" {
            return Err("saved pane is no longer eligible for a local automatic start");
        }
        let launch = &plan.launch;
        match &plan.choice {
            Choice::Program => {}
            Choice::Native { kind, id } => {
                if rt.resume_argv_for(kind, id).as_ref() != Some(&launch.argv) {
                    return Err("the native resume command changed");
                }
            }
            Choice::Reported { record_id } => {
                let g = rt.more.core.d.locked();
                let eligible = g.restore.records.iter().find(|record| {
                    record.id == *record_id
                        && record.source == "reported"
                        && record.session.as_deref() == Some(session)
                });
                if !eligible.is_some_and(|record| {
                    record.argv == launch.argv
                        && record.cwd == launch.cwd
                        && super::restore::validate_reported_record(&g.restore, record).is_ok()
                }) {
                    return Err("the trusted resume report changed, expired, or was revoked");
                }
            }
        }
        let command_path = rt.setting_str("agents.command_path");
        let dirs = if needs_path(&launch.argv) {
            command_dirs(&command_path)
        } else {
            Vec::new()
        };
        if executable(rt, &launch.argv, &launch.cwd, &dirs)? != launch.executable {
            return Err("saved executable or working directory changed or is unavailable");
        }
        let mut argv = launch.argv.clone();
        argv[0] = launch.executable.path.to_string_lossy().into_owned();
        let cwd = PathBuf::from(&launch.cwd);
        let env = crate::agent_path::child_path(&command_path)
            .map(|path| ("PATH".into(), path))
            .into_iter()
            .collect();
        plan.pending = true;
        self.write()?;
        Ok(Some(PreparedLaunch { argv, cwd, env }))
    }

    pub(super) fn finish(&mut self, session: &str) -> Result<(), &'static str> {
        let Some(plan) = self.saved.plans.get_mut(session) else {
            return Ok(());
        };
        plan.pending = false;
        let result = self.write();
        // Leave a failed reservation conservative, including in later writes for other panes.
        if result.is_err()
            && let Some(plan) = self.saved.plans.get_mut(session)
        {
            plan.pending = true;
        }
        result
    }
}

fn needs_path(argv: &[String]) -> bool {
    argv.first().is_some_and(|arg| !arg.contains('/'))
}

/// May start a login shell to learn its PATH. Call outside layout and state locks.
fn command_dirs(setting: &str) -> Vec<PathBuf> {
    let mut dirs = crate::agent_path::search_dirs(setting, true);
    dirs.retain(|dir| dir.is_absolute());
    dirs
}

fn executable(
    rt: &Runtime,
    argv: &[String],
    cwd: &str,
    dirs: &[PathBuf],
) -> Result<Executable, &'static str> {
    crate::agents::launch::check_argv(argv).map_err(|_| "invalid recovery arguments")?;
    if argv[0].is_empty()
        || argv[1..]
            .windows(2)
            .any(|pair| crate::redact::is_secret_flag(&pair[0]))
        || argv.iter().any(|arg| rt.scrub_text(arg) != *arg)
        || rt.scrub_text(cwd) != cwd
    {
        return Err("recovery arguments or folder contain a protected value");
    }
    let folder = PathBuf::from(cwd);
    if !folder.is_absolute()
        || !folder.is_dir()
        || std::fs::canonicalize(&folder).ok().as_ref() != Some(&folder)
    {
        return Err("the recovery folder must be an existing absolute directory");
    }
    let file = PathBuf::from(&argv[0]);
    let path = if file.is_absolute() {
        Some(file)
    } else if argv[0].contains('/') {
        Some(folder.join(file))
    } else {
        crate::agent_path::find_in(&argv[0], dirs)
    };
    let path = path
        .filter(|path| path.to_str().is_some())
        .ok_or("the recovery executable is unavailable")?;
    let target =
        std::fs::canonicalize(&path).map_err(|_| "the recovery executable is unavailable")?;
    let meta = std::fs::metadata(&target)
        .ok()
        .filter(|m| m.is_file() && m.mode() & 0o111 != 0)
        .ok_or("the recovery executable is unavailable")?;
    Ok(Executable {
        path,
        target,
        device: meta.dev(),
        inode: meta.ino(),
        length: meta.len(),
        modified: (meta.mtime(), meta.mtime_nsec()),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    pane: String,
    argv: Option<Vec<String>>,
    cwd: Option<String>,
    kind: Option<String>,
    id: Option<String>,
    record: Option<String>,
    off: Option<bool>,
    confirm: Option<bool>,
}

pub(super) fn configure(rt: &Runtime, p: Value) -> CallResult {
    if !acts_for_person(&current()) {
        return Err(err(
            "denied",
            "only the person may configure automatic recovery",
        ));
    }
    let args: Args = params(p)?;
    let native = args.kind.is_some() || args.id.is_some();
    let modes = [
        args.argv.is_some(),
        native,
        args.record.is_some(),
        args.off == Some(true),
    ];
    let selected = modes.into_iter().filter(|selected| *selected).count();
    match (selected, args.confirm) {
        (0, None | Some(false)) | (1, Some(true)) => {}
        (1, _) => {
            return Err(err(
                "confirm_required",
                "confirm the recovery choice with confirm:true",
            ));
        }
        _ => {
            return Err(err(
                "invalid_params",
                "choose argv, kind and id, record, or off",
            ));
        }
    }
    // Resolve the search path before acquiring locks. Check the setting again when binding the
    // exact executable to the still-current pane. A reported executable is already absolute.
    let command_path = (native || args.argv.as_deref().is_some_and(needs_path))
        .then(|| rt.setting_str("agents.command_path"));
    let dirs = command_path.as_deref().map_or_else(Vec::new, command_dirs);
    let _gate = rt.st.gate.lock().unwrap_or_else(|e| e.into_inner());
    let _writes = rt.save_written.locked();
    rt.refuse_layout_if_handed_off()?;
    if rt.st.persist.locked().frozen.is_some() {
        return Err(err("store_frozen", "the layout cannot be saved"));
    }
    let mut recovery = Recovery::load(rt).map_err(|message| err("io", message))?;
    let (pane, live_panes) = {
        let model = rt.model.locked();
        let pane = model
            .panes
            .iter()
            .find(|p| p.id == args.pane)
            .cloned()
            .ok_or_else(|| err("not_found", "no such pane"))?;
        let live = model
            .panes
            .iter()
            .map(|p| (p.session.clone(), p.id.clone()))
            .collect::<BTreeMap<_, _>>();
        (pane, live)
    };
    if selected == 0 {
        let plan = recovery
            .saved
            .plans
            .get(&pane.session)
            .filter(|p| p.pane == pane.id);
        return Ok(
            json!({"pane": pane.id, "mode": plan.map(|p| p.choice.label()),
            "executable": plan.and_then(|p| p.launch.executable.path.file_name()),
            "cwd": plan.map(|p| &p.launch.cwd), "pending": plan.is_some_and(|p| p.pending)}),
        );
    }
    recovery
        .saved
        .plans
        .retain(|session, plan| live_panes.get(session) == Some(&plan.pane));
    if args.off == Some(true) {
        recovery.saved.plans.remove(&pane.session);
        recovery.write().map_err(|message| err("io", message))?;
        return Ok(json!({"pane": pane.id, "mode": null}));
    }
    if pane.saved_host.is_some()
        || pane.environment.is_some()
        || rt.st.meta.locked().get(&pane.session).is_none_or(|m| {
            m.off_this_machine()
                || m.pane_origin.is_some()
                || m.kube.is_some()
                || m.kube_job.is_some()
        })
    {
        return Err(err(
            "denied",
            "automatic recovery requires a plain local pane",
        ));
    }
    let current_folder = || {
        rt.session(&pane.session)
            .and_then(|session| crate::runtime::state::verified_cwd(&session))
            .or(pane.cwd)
    };
    let (choice, argv, cwd) = if let Some(argv) = args.argv {
        (Choice::Program, argv, args.cwd.or_else(current_folder))
    } else if let Some(id) = args.record {
        let g = rt.more.core.d.locked();
        let record = g
            .restore
            .records
            .iter()
            .find(|r| {
                r.id == id && r.source == "reported" && r.session.as_deref() == Some(&pane.session)
            })
            .ok_or_else(|| err("not_found", "no reported resume record for this pane"))?;
        super::restore::validate_reported_record(&g.restore, record)?;
        (
            Choice::Reported {
                record_id: record.id.clone(),
            },
            record.argv.clone(),
            Some(record.cwd.clone()),
        )
    } else {
        let (Some(kind), Some(id)) = (args.kind, args.id) else {
            return Err(err(
                "invalid_params",
                "native recovery needs both kind and conversation id",
            ));
        };
        let argv = rt.resume_argv_for(&kind, &id).ok_or_else(|| {
            err(
                "unsupported",
                "no supported native resume command for this kind or id",
            )
        })?;
        (
            Choice::Native { kind, id },
            argv,
            args.cwd.or_else(current_folder),
        )
    };
    let cwd =
        cwd.ok_or_else(|| err("invalid_params", "provide the program's working directory"))?;
    let cwd = super::restore::canon_dir(&cwd)?;
    if command_path.is_some_and(|path| path != rt.setting_str("agents.command_path")) {
        return Err(err(
            "unavailable",
            "the command path changed; review the choice again",
        ));
    }
    let path =
        executable(rt, &argv, &cwd, &dirs).map_err(|message| err("invalid_params", message))?;
    let mode = choice.label();
    let plan = Plan {
        pane: pane.id.clone(),
        launch: Launch {
            argv,
            cwd,
            executable: path,
        },
        choice,
        pending: false,
    };
    recovery.saved.plans.insert(pane.session, plan);
    if recovery.saved.plans.len() > MAX_PLANS {
        return Err(err(
            "limit",
            "at most 128 panes can have automatic recovery choices",
        ));
    }
    recovery.write().map_err(|message| err("io", message))?;
    Ok(json!({"pane": pane.id, "mode": mode, "starts_on_cold_restore": true}))
}
