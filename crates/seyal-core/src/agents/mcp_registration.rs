//! An agent CLI's registration of Seyal's MCP server: reading its listing, and removing the entry
//! (`integration.unregister`). Registration itself lives in `integrations`, a layer above.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{
    agent_path,
    agents::manifest::Manifest,
    runtime::{CallResult, Runtime, err, str_arg},
};

mod config;
pub(crate) mod ownership;

/// The registration name: a development build registers beside the released app, never over it.
pub(crate) const NAME: &str = seyal_client::channel::DIR;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Newly registered.
    Registered,
    AlreadyRegistered,
    /// The agent CLI is not installed.
    NotInstalled,
    Failed(String),
}

pub(crate) fn mcp_binary() -> Option<PathBuf> {
    let p = std::fs::canonicalize(std::env::current_exe().ok()?)
        .ok()?
        .with_file_name("seyal-mcp");
    p.exists().then_some(p)
}

/// The text after an exact registration name, with an optional status glyph before the name.
fn entry_suffix(line: &str) -> Option<&str> {
    static STATUS: std::sync::LazyLock<Result<regex::Regex, regex::Error>> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\p{S}+\s+"));
    let line = line.trim_start();
    let line = STATUS
        .as_ref()
        .ok()
        .and_then(|pattern| pattern.find(line))
        .map_or(line, |prefix| &line[prefix.end()..]);
    let rest = line.strip_prefix(NAME)?;
    (rest.is_empty() || rest.starts_with(|c: char| c == ':' || c.is_whitespace())).then_some(rest)
}

pub(crate) fn names_entry(line: &str) -> bool {
    entry_suffix(line).is_some()
}

pub fn manual_removal(manifest: &Manifest, kind: &str) -> String {
    let guidance = manifest.kinds.get(kind).and_then(|recipe| {
        recipe
            .mcp_manual_remove
            .as_ref()
            .map(|hint| hint.replace("{name}", NAME))
            .or_else(|| {
                recipe.command.first().map(|program| {
                    format!("See `{program} mcp --help` for managing the `{NAME}` entry.")
                })
            })
    });
    let guidance = guidance.unwrap_or_else(|| {
        format!("Remove the `{NAME}` entry from the agent's MCP configuration.")
    });
    format!("The profile declares no mcp_remove form. {guidance}")
}

/// The program path a registration listing line names when that path no longer exists. A line
/// reads `name: <program and arguments> - <status>`; the program may contain spaces, so the
/// longest prefix of the text that is a path is taken, never a split on whitespace. A line that
/// names `current` (the path this setup would register) is never stale.
pub(crate) fn missing_registered_program(line: &str, current: Option<&str>) -> Option<String> {
    let rest = &line[line.find('/')?..];
    let rest = rest.split(" - ").next().unwrap_or(rest).trim();
    if current.is_some_and(|c| rest.starts_with(c)) {
        return None;
    }
    let words: Vec<&str> = rest.split(' ').collect();
    let exists = (1..=words.len())
        .rev()
        .any(|n| std::path::Path::new(&words[..n].join(" ")).exists());
    (!exists).then(|| words[0].to_string())
}

/// The registration texts (program and arguments, joined by spaces) that start this install's
/// MCP server: the explicit launch, the canonical `seyal-mcp`, and the canonical `seyal-term --mcp`
/// (what the app registers, see [`app_launch`]).
pub(crate) fn current_launch_forms(launch: &[String]) -> Vec<String> {
    current_launch_argv(launch)
        .into_iter()
        .map(|argv| argv.join(" "))
        .collect()
}

fn current_launch_argv(launch: &[String]) -> Vec<Vec<String>> {
    let mut forms: Vec<_> = (!launch.is_empty())
        .then(|| launch.to_vec())
        .into_iter()
        .collect();
    if let Some(p) = mcp_binary() {
        forms.push(vec![p.to_string_lossy().into_owned()]);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Ok(real) = std::fs::canonicalize(exe)
        && let Ok(l) = app_launch(&real.with_file_name("seyal-term"))
    {
        forms.push(l);
    }
    forms
}

/// The program a registration listing line names, in full with its arguments, when it still
/// exists but is none of `forms`: an older or other install. Same text rules as
/// [`missing_registered_program`].
pub(crate) fn other_install_program(line: &str, forms: &[String]) -> Option<String> {
    let rest = &line[line.find('/')?..];
    let rest = rest.split(" - ").next().unwrap_or(rest);
    // A listing may align its columns with runs of spaces; compare on single spaces.
    let rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    let rest = rest.as_str();
    let is_form = |f: &String| {
        let f = f.split_whitespace().collect::<Vec<_>>().join(" ");
        rest == f
            || rest
                .strip_prefix(f.as_str())
                .is_some_and(|t| t.starts_with(' '))
    };
    if forms.iter().any(is_form) {
        return None;
    }
    let words: Vec<&str> = rest.split(' ').collect();
    let exists = (1..=words.len())
        .rev()
        .any(|n| std::path::Path::new(&words[..n].join(" ")).exists());
    exists.then(|| rest.to_string())
}

/// The command an agent runs to start the app's MCP server: the absolute, symlink-free path of
/// `exe` plus `--mcp`. `current_exe` can be relative or reach the binary through a worktree
/// (`worktrees/x/../../target/debug/..`); a path stored in an agent's config must not, so it is
/// resolved now and a binary that is gone is reported instead of registered.
pub fn app_launch(exe: &std::path::Path) -> std::io::Result<Vec<String>> {
    let path = std::fs::canonicalize(exe).map_err(|e| {
        std::io::Error::new(
            e.kind(),
            format!("the Seyal binary {} cannot be resolved: {e}", exe.display()),
        )
    })?;
    Ok(vec![path.to_string_lossy().into_owned(), "--mcp".into()])
}

/// The agent CLI's listing of its MCP servers. Anything but a complete successful run is an
/// outcome, so nothing is added or removed on a partial list.
pub(crate) fn list_registrations(
    executable: &Path,
    args: &[String],
    path: Option<&str>,
) -> Result<String, Outcome> {
    let mut list = agent_path::command(executable, path);
    list.args(args);
    let program = executable.display();
    match crate::childenv::run_output(list, crate::childenv::LOCAL_TIMEOUT, 1 << 20) {
        Ok(o) if o.success() && o.complete => {
            let mut listing = String::from_utf8_lossy(&o.stdout).into_owned();
            if !o.stderr.is_empty() {
                if !listing.is_empty() && !listing.ends_with('\n') {
                    listing.push('\n');
                }
                listing.push_str(&String::from_utf8_lossy(&o.stderr));
            }
            Ok(listing)
        }
        Ok(o) if o.timed_out => Err(Outcome::Failed(format!(
            "{program} mcp list did not finish within {} s",
            crate::childenv::LOCAL_TIMEOUT.as_secs()
        ))),
        Ok(_) => Err(Outcome::Failed(format!(
            "{program} mcp list did not return a complete result"
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Outcome::NotInstalled),
        Err(e) => Err(Outcome::Failed(e.to_string())),
    }
}

/// What [`unregister_in`] did, or would do.
#[derive(Debug, PartialEq, Eq)]
pub enum Removal {
    /// The command that would run; nothing was run.
    Preview,
    /// The user configuration change that confirmation would apply.
    ConfigPreview(String),
    Removed,
    /// There is no `seyal` registration to remove.
    NotRegistered,
    /// The agent CLI is not installed.
    NotInstalled,
    /// The kind declares no remove form.
    NotRemovable,
    /// The registration starts another program that still exists, or one that cannot be told
    /// from the listing; `any_install` removes it anyway.
    OtherInstall,
    Failed(String),
}

impl Removal {
    pub fn name(&self) -> &'static str {
        match self {
            Removal::Preview | Removal::ConfigPreview(_) => "preview",
            Removal::Removed => "removed",
            Removal::NotRegistered => "not_registered",
            Removal::NotInstalled => "not_installed",
            Removal::NotRemovable => "not_removable",
            Removal::OtherInstall => "other_install",
            Removal::Failed(_) => "failed",
        }
    }

    pub fn detail(&self) -> Option<&str> {
        match self {
            Removal::ConfigPreview(note) | Removal::Failed(note) => Some(note),
            _ => None,
        }
    }
}

/// Whether a listing line's program is this install's, or is gone. The program must read as an
/// absolute path; anything else cannot be told apart and is left alone.
fn ours_or_gone(line: &str, forms: &[String]) -> bool {
    let after = entry_suffix(line).unwrap_or_default();
    let after = after.trim_start_matches(|c: char| c == ':' || c.is_whitespace());
    after.starts_with('/')
        && (missing_registered_program(line, None).is_some()
            || other_install_program(line, forms).is_none())
}

/// Unregisters the `seyal` MCP server from the agent kind `agent` with the `mcp_remove` form of its
/// manifest entry. An entry that starts another existing install is kept unless `any_install`.
/// `preview` returns the command and runs nothing. Consent (`mcp.grant`) is the caller's check.
pub fn unregister_in(
    manifest: &Manifest,
    agent: &str,
    any_install: bool,
    preview: bool,
) -> (Removal, Vec<String>) {
    unregister_on_path(manifest, agent, any_install, preview, "")
}

fn unregister_on_path(
    manifest: &Manifest,
    agent: &str,
    any_install: bool,
    preview: bool,
    command_path: &str,
) -> (Removal, Vec<String>) {
    if let Some(recipe) = manifest
        .kinds
        .get(agent)
        .and_then(|k| k.mcp_remove_config.as_ref())
    {
        let result =
            config::run(recipe, preview).unwrap_or_else(|error| Removal::Failed(error.message));
        return (result, vec![]);
    }
    let Some(km) = manifest
        .kinds
        .get(agent)
        .filter(|k| !k.mcp_remove.is_empty() && !k.mcp_list.is_empty() && !k.command.is_empty())
    else {
        return (Removal::NotRemovable, vec![]);
    };
    let program = km.command[0].clone();
    let cmd: Vec<String> = std::iter::once(program.clone())
        .chain(km.mcp_remove.iter().map(|a| a.replace("{name}", NAME)))
        .collect();
    if preview {
        return (Removal::Preview, cmd);
    }
    let Some(executable) = agent_path::find(&program, command_path) else {
        return (Removal::NotInstalled, vec![]);
    };
    let path = agent_path::child_path(command_path);
    let receipt = match ownership::Receipt::open(km, &executable) {
        Ok(receipt) => receipt,
        Err(why) if !any_install => return (Removal::Failed(why.to_string()), cmd),
        Err(_) => None,
    };
    let list = || match list_registrations(&executable, &km.mcp_list, path.as_deref()) {
        Ok(listed) => Ok(listed),
        Err(Outcome::NotInstalled) => Err(Removal::NotInstalled),
        Err(Outcome::Failed(why)) => Err(Removal::Failed(why)),
        Err(other) => Err(Removal::Failed(format!("{other:?}"))),
    };
    let listed = match list() {
        Ok(listed) => listed,
        Err(removal) => return (removal, vec![]),
    };
    let Some(line) = listed.lines().find(|line| names_entry(line)) else {
        return (
            forget_receipt(receipt.as_ref(), Removal::NotRegistered),
            vec![],
        );
    };
    let launch: Vec<String> = mcp_binary()
        .map(|p| p.to_string_lossy().into_owned())
        .into_iter()
        .collect();
    let mut forms = current_launch_forms(&launch);
    forms.retain(|f| !f.is_empty());
    let owned = if let Some(source) = &km.mcp_ownership {
        receipt
            .as_ref()
            .is_some_and(|receipt| receipt.matches(source, &listed))
    } else {
        ours_or_gone(line, &forms)
    };
    if !any_install && !owned {
        return (Removal::OtherInstall, cmd);
    }
    let mut remove = agent_path::command(&executable, path.as_deref());
    remove.args(&cmd[1..]);
    let ran = crate::childenv::run_output(remove, crate::childenv::LOCAL_TIMEOUT, 1 << 20);
    let outcome = match ran {
        Ok(o) if o.timed_out => Removal::Failed(format!(
            "{program} did not finish within {} s",
            crate::childenv::LOCAL_TIMEOUT.as_secs()
        )),
        Ok(o) if !o.success() => {
            Removal::Failed(String::from_utf8_lossy(&o.stderr).trim().to_string())
        }
        // The listing, not the exit status, says whether the entry is gone.
        Ok(_) => match list() {
            Ok(listed) if !listed.lines().any(names_entry) => {
                forget_receipt(receipt.as_ref(), Removal::Removed)
            }
            Ok(_) => Removal::Failed(format!(
                "{NAME} is still listed by {program}, perhaps registered in another scope"
            )),
            Err(removal) => removal,
        },
        Err(e) => Removal::Failed(e.to_string()),
    };
    (outcome, cmd)
}

fn forget_receipt(receipt: Option<&ownership::Receipt>, result: Removal) -> Removal {
    match receipt.map(ownership::Receipt::clear).transpose() {
        Ok(_) => result,
        Err(error) => Removal::Failed(format!(
            "could not clear the MCP ownership receipt: {error}"
        )),
    }
}

pub(crate) fn unregister(rt: &Runtime, p: &Value) -> CallResult {
    let kind = str_arg(p, "kind")?;
    let confirm = p["confirm"] == true;
    let manifest = rt.x_inner(|i| i.manifest.active.manifest.clone());
    // The same consent registration needs (`mcp.grant`); a preview runs nothing and needs none.
    if confirm && !rt.mcp_grant_enabled() {
        return Err(err(
            "denied",
            "removing an MCP registration needs consent (mcp.grant). While it is off the shared mcp profile grants nothing; `seyalctl setup <kind> --remove --dry-run` shows the command to run yourself",
        ));
    }
    let (removal, command) = unregister_on_path(
        &manifest,
        kind,
        p["any_install"] == true,
        !confirm,
        &rt.setting_str("agents.command_path"),
    );
    let mut out = json!({"kind": kind, "outcome": removal.name(), "command": command,
        "removable": removal != Removal::NotRemovable});
    if let Some(why) = removal.detail() {
        out["why"] = json!(crate::redact::scrub(why, &[]));
    }
    if removal == Removal::NotRemovable {
        out["why"] = json!(crate::redact::scrub(&manual_removal(&manifest, kind), &[]));
    }
    // The app registers again at its next start while this stays on; nothing is changed here.
    let auto = rt
        .settings
        .locked()
        .get("integrations.auto_register")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    out["returns_at_start"] = json!(auto && rt.mcp_grant_enabled());
    Ok(out)
}
