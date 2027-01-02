//! The orchestration guide and where each kind wants it placed.
//!
//! The guide text is one file for every kind. A kind's manifest entry says where that kind reads
//! instructions (`instructions`): a folder holding `SKILL.md`, or a block inside a file. Nothing
//! here names a kind. Placement is diff-first: without `confirm` nothing is written.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};

use crate::{
    agents::manifest::Instructions,
    private::{write_durable, write_durable_mode},
    runtime::{CallResult, Runtime, err},
    sync::LockExt,
};

const GUIDE: &str = include_str!("orch_guide.md");
const ROUTE: &str = include_str!("orch_route.md");
const BEGIN: &str = "<!-- seyal-orchestration:begin -->";
const END: &str = "<!-- seyal-orchestration:end -->";
/// A `SKILL.md` carrying this line was written by Seyal and may be replaced by it.
const MARK: &str = "<!-- seyal-skill:generated -->";

/// The version-matched guide.
pub(crate) fn guide() -> String {
    format!(
        "# Orchestrating other agents with Seyal\n\n{ROUTE}\n{GUIDE}\n(Seyal {}; `seyalctl skill --short` prints this again.)\n",
        env!("CARGO_PKG_VERSION")
    )
}

/// Where `profile` puts the guide for the home directory `home`.
fn target(home: &Path, profile: &Instructions) -> PathBuf {
    let mut p = home.to_path_buf();
    p.extend(&profile.path);
    if profile.mode == "skill_dir" {
        p.push("SKILL.md");
    }
    p
}

fn resolved_target(
    home: &Path,
    profile: &Instructions,
) -> Result<PathBuf, crate::proto::ErrorBody> {
    let home = std::fs::canonicalize(home)
        .map_err(|error| err("io", format!("{}: {error}", home.display())))?;
    let raw = target(&home, profile);
    let file = raw
        .file_name()
        .ok_or_else(|| err("refused", "the instructions target has no file name"))?;
    let mut ancestor = raw
        .parent()
        .ok_or_else(|| err("refused", "the instructions target has no parent"))?;
    let mut missing = Vec::new();
    loop {
        match std::fs::metadata(ancestor) {
            Ok(meta) if meta.is_dir() => break,
            Ok(_) => {
                return Err(err(
                    "refused",
                    "the instructions target parent is not a directory",
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let component = ancestor.file_name().ok_or_else(|| {
                    err("refused", "the instructions target has no existing parent")
                })?;
                missing.push(component.to_owned());
                ancestor = ancestor.parent().ok_or_else(|| {
                    err("refused", "the instructions target has no existing parent")
                })?;
            }
            Err(error) => return Err(err("io", format!("{}: {error}", ancestor.display()))),
        }
    }
    let mut resolved = std::fs::canonicalize(ancestor)
        .map_err(|error| err("io", format!("{}: {error}", ancestor.display())))?;
    for component in missing.into_iter().rev() {
        resolved.push(component);
    }
    resolved.push(file);
    Ok(resolved)
}

fn skill_body() -> String {
    format!(
        "---\nname: seyal-orchestrator\ndescription: Start and drive other agents and panes from this Seyal pane with seyalctl; version {}\n---\n{MARK}\n{}",
        env!("CARGO_PKG_VERSION"),
        guide()
    )
}

/// Why the guide was not placed.
#[derive(Debug)]
enum Refusal {
    /// The skill file is there and Seyal did not write it.
    ForeignSkill,
    /// The managed block markers are missing, duplicated or out of order.
    DamagedManagedBlock,
}

impl Refusal {
    fn message(&self) -> &'static str {
        match self {
            Refusal::ForeignSkill => {
                "a SKILL.md that Seyal did not write is there; it was not touched"
            }
            Refusal::DamagedManagedBlock => {
                "the existing Seyal managed block markers are damaged or ambiguous; the file was not touched"
            }
        }
    }
}

/// The file text after placing the guide, and what that does to the file.
fn placed(
    profile: &Instructions,
    existing: Option<&str>,
) -> Result<(String, &'static str), Refusal> {
    if profile.mode == "skill_dir" {
        return match existing {
            Some(t) if !generated_skill_marker(t) => Err(Refusal::ForeignSkill),
            Some(_) => Ok((skill_body(), "replace")),
            None => Ok((skill_body(), "create")),
        };
    }
    let block = format!("{BEGIN}\n{}{END}", guide());
    let Some(existing) = existing else {
        return Ok((format!("{block}\n"), "create"));
    };
    let begin_count = existing.match_indices(BEGIN).count();
    let end_count = existing.match_indices(END).count();
    let line_start = |marker: &str| {
        existing
            .match_indices(marker)
            .filter_map(|(at, _)| {
                (at == 0 || existing.as_bytes().get(at - 1) == Some(&b'\n'))
                    .then_some(at)
                    .filter(|_| {
                        existing
                            .as_bytes()
                            .get(at + marker.len())
                            .is_none_or(|byte| *byte == b'\n' || *byte == b'\r')
                    })
            })
            .collect::<Vec<_>>()
    };
    let begins = line_start(BEGIN);
    let ends = line_start(END);
    if begin_count == 0 && end_count == 0 {
        let separator = if existing.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        return Ok((format!("{existing}{separator}{block}\n"), "append"));
    }
    if begin_count != 1
        || end_count != 1
        || begins.len() != 1
        || ends.len() != 1
        || begins[0] >= ends[0]
    {
        return Err(Refusal::DamagedManagedBlock);
    }
    let after_end = ends[0] + END.len();
    Ok((
        format!(
            "{}{block}{}",
            &existing[..begins[0]],
            &existing[after_end..]
        ),
        "update",
    ))
}

fn generated_skill_marker(text: &str) -> bool {
    if text.match_indices(MARK).count() != 1 {
        return false;
    }
    let mut lines = text.lines();
    if lines.next() != Some("---") || lines.find(|line| *line == "---").is_none() {
        return false;
    }
    lines.next() == Some(MARK)
}

/// Where and what one kind's placement would write.
#[derive(Clone)]
struct Plan {
    file: PathBuf,
    text: String,
    change: &'static str,
    profile: Instructions,
    /// Digest of the file as it was read ("absent" when there is none): confirm must repeat it.
    before: String,
    /// The permission bits of the existing file, kept when it is rewritten.
    mode: Option<u32>,
    diff: String,
    diff_truncated: bool,
}

/// The most of an existing instructions file this reads; a larger one is refused untouched.
const MAX_READ: u64 = 1 << 20;

/// The existing file: `None` only when it is absent. Any other problem refuses, so an unreadable
/// or linked file is never overwritten.
fn read_existing(file: &std::path::Path) -> Result<Option<(String, u32)>, crate::proto::ErrorBody> {
    use std::{io::Read, os::unix::fs::PermissionsExt};
    let meta = match std::fs::symlink_metadata(file) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(err("io", format!("{}: {e}", file.display()))),
    };
    if meta.file_type().is_symlink() {
        let to = std::fs::read_link(file).map(|t| t.display().to_string());
        return Err(err(
            "refused",
            format!(
                "{} is a symbolic link{}; Seyal does not replace a link with a file. Place the guide in the real file yourself",
                file.display(),
                to.map(|t| format!(" to {t}")).unwrap_or_default()
            ),
        ));
    }
    if !meta.is_file() {
        return Err(err(
            "refused",
            format!("{} is not a regular file", file.display()),
        ));
    }
    if meta.len() > MAX_READ {
        return Err(err(
            "refused",
            format!(
                "{} is larger than {MAX_READ} bytes; it was not touched",
                file.display()
            ),
        ));
    }
    let mut text = String::new();
    std::fs::File::open(file)
        .and_then(|f| f.take(MAX_READ).read_to_string(&mut text))
        .map_err(|e| {
            err(
                "io",
                format!("{} cannot be read: {e}; it was not touched", file.display()),
            )
        })?;
    Ok(Some((text, meta.permissions().mode() & 0o7777)))
}

fn digest(text: Option<&str>) -> String {
    text.map_or_else(
        || "absent".to_string(),
        |t| crate::work::util::sha256_hex(t.as_bytes()),
    )
}

fn binding_digest(
    plan: &Plan,
    kind: &str,
    effective_kind: &Value,
    mcp: bool,
    mcp_state: &Value,
    consent: bool,
) -> String {
    let binding = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "kind": kind,
        "target": plan.file,
        "profile": plan.profile,
        "effective_kind": effective_kind,
        "change": plan.change,
        "mode": plan.mode,
        "desired_content": plan.text,
        "preimage": plan.before,
        "diff_truncated": plan.diff_truncated,
        "mcp_requested": mcp,
        "mcp_state": mcp_state,
        "mcp_consent": consent,
    });
    crate::work::util::sha256_hex(binding.to_string().as_bytes())
}

/// A short line diff: the lines that differ with two lines of context, bounded.
fn line_diff(old: &str, new: &str) -> (String, bool) {
    if old == new {
        return (String::new(), false);
    }
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let post = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let mut out = String::new();
    for l in &a[pre.saturating_sub(2)..pre] {
        out.push_str(&format!("  {l}\n"));
    }
    for l in &a[pre..a.len() - post] {
        out.push_str(&format!("- {l}\n"));
    }
    for l in &b[pre..b.len() - post] {
        out.push_str(&format!("+ {l}\n"));
    }
    for l in &b[b.len() - post..(b.len() - post + 2.min(post))] {
        out.push_str(&format!("  {l}\n"));
    }
    let truncated = out.len() > 16 * 1024;
    if truncated {
        let mut end = 16 * 1024;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push_str("... (diff cut)\n");
    }
    (out, truncated)
}

impl Runtime {
    fn guide_plan(self: &Arc<Self>, kind: &str) -> Result<Plan, crate::proto::ErrorBody> {
        let profile = self
            .x_inner(|i| i.manifest.active.kind(kind).and_then(|k| k.instructions.clone()))
            .ok_or_else(|| {
                err(
                    "unsupported",
                    format!("{kind} declares no instructions placement; add `instructions` to its manifest entry"),
                )
            })?;
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| h.is_absolute())
            .ok_or_else(|| err("invalid_params", "HOME is not set"))?;
        let file = resolved_target(&home, &profile)?;
        let existing = read_existing(&file)?;
        let (text, change) = placed(&profile, existing.as_ref().map(|e| e.0.as_str()))
            .map_err(|m| err("refused", m.message()))?;
        let (diff, diff_truncated) =
            line_diff(existing.as_ref().map_or("", |e| e.0.as_str()), &text);
        Ok(Plan {
            before: digest(existing.as_ref().map(|e| e.0.as_str())),
            mode: existing.as_ref().map(|e| e.1),
            diff,
            diff_truncated,
            file,
            text,
            change,
            profile,
        })
    }

    /// How `kind` would be registered as an MCP client of Seyal, from its manifest entry alone.
    fn mcp_preview(self: &Arc<Self>, kind: &str) -> Value {
        let manifest = self.x_inner(|i| i.manifest.active.manifest.clone());
        Self::mcp_preview_for(&manifest, kind)
    }

    fn mcp_preview_for(manifest: &crate::agents::manifest::Manifest, kind: &str) -> Value {
        let declared = manifest
            .kinds
            .get(kind)
            .is_some_and(|k| !k.mcp_add.is_empty());
        if !declared {
            return json!({"declared": false,
                "why": format!("{kind} declares no MCP registration; the pane's seyalctl works without it")});
        }
        // A preview names the tool server by its bare name when this program cannot find it;
        // registering needs the real path and says so if it is missing.
        let found = mcp_launch();
        let launcher_found = found.is_some() || crate::integrations::mcp_program().is_some();
        let launch = found.or_else(|| (!launcher_found).then(|| vec!["seyal-mcp".to_string()]));
        match crate::integrations::register_in(manifest, kind, true, launch) {
            (crate::integrations::Outcome::Registered, cmd) => {
                json!({"declared": true, "command": cmd, "launcher_found": launcher_found})
            }
            (o, _) => json!({"declared": true, "problem": format!("{o:?}")}),
        }
    }

    fn mcp_binding_state(&self, kind: &str, manifest: &crate::agents::manifest::Manifest) -> Value {
        let command_path = self.setting_str("agents.command_path");
        let launch = mcp_launch();
        let (outcome, command) = crate::integrations::register_in_on_path(
            manifest,
            kind,
            true,
            launch.clone(),
            &command_path,
        );
        let declared = manifest
            .kinds
            .get(kind)
            .and_then(|entry| entry.command.first());
        let resolved_program = declared
            .and_then(|program| crate::agent_path::find(program, &command_path))
            .map(|path| path.to_string_lossy().into_owned());
        json!({
            "preview": Self::mcp_preview_for(manifest, kind),
            "outcome": format!("{outcome:?}"),
            "command": command,
            "launch": launch,
            "command_path": command_path,
            "resolved_program": resolved_program,
        })
    }

    /// `agent.guide`: the orchestration guide, and for a `kind` exactly where and how it would be
    /// placed and registered. Reads and previews only; `skill.install` applies it.
    pub(crate) fn agent_guide(self: &Arc<Self>, p: &Value) -> CallResult {
        if p.get("workers").is_some() && !p["workers"].is_boolean() {
            return Err(err("invalid_params", "workers must be a boolean"));
        }
        if p["workers"] == true {
            if p.get("kind").is_some() {
                return Err(err(
                    "invalid_params",
                    "workers cannot be combined with kind",
                ));
            }
            return self.guide_workers();
        }
        let owner = crate::access::acts_for_person(&crate::access::current());
        if p.get("kind").is_some() && !owner {
            return Err(err(
                "denied",
                "kind placement and MCP previews are owner-only",
            ));
        }
        if !owner && self.caller_agent().is_none() {
            return Err(err(
                "denied",
                "the generic orchestration guide is available to the person or a live lead",
            ));
        }
        let mut out = json!({"version": env!("CARGO_PKG_VERSION"), "text": guide(),
            "cli": "seyalctl in the pane's PATH; $SEYAL_CLI names it too"});
        let Some(kind) = p["kind"].as_str() else {
            return Ok(out);
        };
        out["kind"] = json!(kind);
        out["placement"] = match self.guide_plan(kind) {
            Ok(plan) => json!({"path": plan.file, "change": plan.change, "mode": plan.profile.mode,
                "verified": plan.profile.verified,
                "source": "this kind's manifest `instructions` entry",
                "note": if plan.profile.verified { "" } else { "declared by the profile, not checked against the real agent; confirm where it reads instructions before relying on it" }}),
            Err(e) => json!({"unavailable": e.message}),
        };
        out["mcp"] = self.mcp_preview(kind);
        out["apply"] = json!(format!(
            "skill.install {{\"kind\":\"{kind}\",\"mcp\":true}} shows the exact text and command; add \"confirm\":true to write and register"
        ));
        Ok(out)
    }

    fn guide_workers(&self) -> CallResult {
        let caller = crate::access::current();
        let owner = crate::access::acts_for_person(&caller)
            && crate::access::ambient()
                .is_none_or(|ambient| crate::access::acts_for_person(&ambient));
        if !owner {
            let Some(agent) = self.caller_agent() else {
                return Err(err(
                    "denied",
                    "worker discovery needs a person or live agent pane",
                ));
            };
            let live = self
                .agents
                .locked()
                .get(&agent.name)
                .is_some_and(|occupant| {
                    occupant.session == agent.session
                        && occupant.pane.as_deref() == Some(&agent.pane)
                });
            if !live {
                return Err(err(
                    "denied",
                    "worker discovery needs the current live agent pane",
                ));
            }
            self.check_agent_session(&agent.name, &agent.session, None)?;
            if self.pack_state("teamwork") != crate::packs::PackState::On {
                return Err(err("denied", "worker discovery needs Teamwork enabled"));
            }
            // A pane caller has no target-bearing task to authorize here. Use the same pure
            // spawn policy as `agent.task`; this checks the real pane credential without
            // creating a task or spending an approval.
            if !caller.allows_action("agent.task")
                || !caller.has(crate::access::SPAWN_SCOPE)
                || !matches!(
                    self.spawn_gate(&caller, "agent.task", &json!({"new":{"kind":"generic"}})),
                    Some(Ok(()))
                )
            {
                return Err(err(
                    "denied",
                    "worker discovery needs managed task and spawn capability",
                ));
            }
        }
        let setting = self.setting_str("agents.command_path");
        let mut kinds = self.x_inner(|inner| {
            inner
                .manifest
                .active
                .manifest
                .kinds
                .iter()
                .filter(|(_, kind)| !kind.command.is_empty())
                .map(|(id, kind)| (id.clone(), kind.clone()))
                .collect::<Vec<_>>()
        });
        kinds.sort_by(|a, b| a.0.cmp(&b.0));
        kinds.truncate(64);
        let workers = kinds
            .into_iter()
            .map(|(id, kind)| {
                let installed =
                    crate::agent_path::find_cached_for_inventory(&kind.command[0], &setting)
                        .is_some();
                let acp_declared = kind
                    .profile
                    .as_ref()
                    .is_some_and(|profile| profile.acp.is_some());
                let acp_command = kind
                    .profile
                    .as_ref()
                    .and_then(|profile| profile.acp.as_ref())
                    .and_then(|profile| profile.command.first());
                let acp_installed = launch_available(acp_command.map(String::as_str), &setting);
                json!({"kind":id,"enabled":true,"installed":installed,
                    "available":{"pty":installed,"acp":acp_declared && acp_installed},
                    "configured":{"pty":true,"acp":acp_declared},
                    "negotiated":{"pty":null,"acp":null},"qualified":false})
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"version":env!("CARGO_PKG_VERSION"),"workers":workers,
            "qualification":"installed reflects PTY launch availability; available is a static per-driver check; runtime negotiation and live qualification are separate"}),
        )
    }

    /// `skill.install` with a `kind`: places the guide where that kind's manifest entry says and,
    /// with `mcp:true`, registers Seyal's tool server with it. Nothing changes without `confirm`.
    pub(crate) fn install_orchestration_guide(self: &Arc<Self>, p: &Value) -> CallResult {
        let kind = p["kind"].as_str().unwrap_or("");
        let plan = self.guide_plan(kind)?;
        let mcp = p["mcp"] == true;
        let consent = mcp && self.mcp_grant_enabled();
        let manifest = self.x_inner(|inner| inner.manifest.active.manifest.clone());
        let effective_kind = json!({
            "manifest_version": manifest.version,
            "kind": manifest.kinds.get(kind),
        });
        let mcp_state = if mcp {
            self.mcp_binding_state(kind, &manifest)
        } else {
            Value::Null
        };
        let digest = binding_digest(&plan, kind, &effective_kind, mcp, &mcp_state, consent);
        if p["confirm"] != true {
            let mut out = json!({"written": false, "path": plan.file, "change": plan.change,
                "mode": plan.profile.mode, "verified": plan.profile.verified, "diff": plan.diff,
                "diff_truncated": plan.diff_truncated,
                "digest": digest, "preimage_digest": plan.before,
                "needs": "repeat with confirm:true and this digest to write exactly this placement and requested registration"});
            if mcp {
                out["mcp"] = mcp_state["preview"].clone();
            }
            return Ok(out);
        }
        // The exact destination, profile, desired bytes, MCP command/consent and file preimage
        // must all still match what was reviewed before either side effect starts.
        if p["digest"].as_str() != Some(digest.as_str()) {
            return Err(err(
                "stale",
                "the placement or MCP registration changed since preview; ask again without confirm",
            ));
        }
        if mcp && !consent {
            return Err(err(
                "denied",
                "MCP registration needs consent: turn on Integrate with installed agents before confirming this combined install",
            ));
        }
        if let Some(dir) = plan.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| err("io", e.to_string()))?;
        }
        match plan.mode {
            Some(mode) => write_durable_mode(&plan.file, plan.text.as_bytes(), mode),
            None => write_durable(&plan.file, plan.text.as_bytes()),
        }
        .map_err(|e| err("io", e.to_string()))?;
        let mut out = json!({"written": true, "path": plan.file, "change": plan.change,
            "verified": plan.profile.verified, "version": env!("CARGO_PKG_VERSION")});
        if mcp {
            let manifest = self.x_inner(|i| i.manifest.active.manifest.clone());
            let (o, cmd) = crate::integrations::register_in_on_path(
                &manifest,
                kind,
                false,
                mcp_launch(),
                &self.setting_str("agents.command_path"),
            );
            out["mcp"] = json!({"outcome": format!("{o:?}"), "command": cmd});
        }
        Ok(out)
    }
}

fn launch_available(command: Option<&str>, path: &str) -> bool {
    command.is_some_and(|command| {
        crate::agent_path::find_cached_for_inventory(command, path).is_some()
    })
}

#[cfg(test)]
mod placement_tests {
    use super::*;

    fn managed() -> Instructions {
        Instructions {
            mode: "managed_block".into(),
            path: vec!["AGENTS.md".into()],
            verified: true,
        }
    }

    #[test]
    fn managed_block_updates_keep_unmanaged_bytes_and_are_idempotent() {
        let profile = managed();
        let first = placed(&profile, None).unwrap().0;
        let original = format!("# User heading\n\n{first}\n\n# User footer \n");
        let (updated, action) = placed(&profile, Some(&original)).unwrap();
        assert_eq!(action, "update");
        assert!(updated.starts_with("# User heading\n\n"));
        assert!(
            updated.ends_with("\n\n# User footer \n"),
            "unmanaged trailing bytes are preserved"
        );
        assert_eq!(placed(&profile, Some(&updated)).unwrap().0, updated);
    }

    #[test]
    fn malformed_managed_markers_are_refused_instead_of_appending() {
        let profile = managed();
        for text in [
            "# user\n<!-- seyal-orchestration:begin -->\nno end\n",
            "<!-- seyal-orchestration:end -->\n<!-- seyal-orchestration:begin -->\n",
            "<!-- seyal-orchestration:begin -->\n<!-- seyal-orchestration:begin -->\n<!-- seyal-orchestration:end -->\n",
            "user <!-- seyal-orchestration:begin --> text\n",
        ] {
            assert!(
                matches!(
                    placed(&profile, Some(text)),
                    Err(Refusal::DamagedManagedBlock)
                ),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_generated_skill_marker_only_owns_the_expected_frontmatter_position() {
        assert!(generated_skill_marker(&skill_body()));
        assert!(!generated_skill_marker(
            "# user text\n<!-- seyal-skill:generated -->\n"
        ));
        assert!(!generated_skill_marker(&format!(
            "{}\n<!-- seyal-skill:generated -->\n",
            skill_body()
        )));
    }

    #[test]
    fn confirmation_digest_binds_the_effective_target_profile_and_mcp_request() {
        let plan = Plan {
            file: PathBuf::from("/home/person/.config/AGENTS.md"),
            text: "managed bytes".into(),
            change: "append",
            profile: managed(),
            before: "absent".into(),
            mode: None,
            diff: String::new(),
            diff_truncated: false,
        };
        let state = json!({"command":["agent","--mcp"],"resolved_program":"/bin/agent"});
        let effective_kind = json!({"manifest_version":1,"kind":{"command":["example-tool"]}});
        let base = binding_digest(&plan, "example-kind", &effective_kind, true, &state, true);
        assert_ne!(
            base,
            binding_digest(
                &plan,
                "example-kind",
                &effective_kind,
                false,
                &Value::Null,
                false
            )
        );
        assert_ne!(
            base,
            binding_digest(&plan, "other-kind", &effective_kind, true, &state, true)
        );
        assert_ne!(
            base,
            binding_digest(&plan, "example-kind", &effective_kind, true, &state, false)
        );
        assert_ne!(
            base,
            binding_digest(
                &plan,
                "example-kind",
                &effective_kind,
                true,
                &json!({"command":["changed"]}),
                true
            )
        );
        let changed_effective_kind = json!({"manifest_version":1,"kind":{"command":["changed"]}});
        assert_ne!(
            base,
            binding_digest(
                &plan,
                "example-kind",
                &changed_effective_kind,
                true,
                &state,
                true
            )
        );
        let mut changed_profile = plan.clone();
        changed_profile.profile.path.push("different".into());
        assert_ne!(
            base,
            binding_digest(
                &changed_profile,
                "example-kind",
                &effective_kind,
                true,
                &state,
                true
            )
        );
        let mut changed_content = plan.clone();
        changed_content.text.push_str(" with new bytes");
        assert_ne!(
            base,
            binding_digest(
                &changed_content,
                "example-kind",
                &effective_kind,
                true,
                &state,
                true
            )
        );
        let mut changed_preimage = plan.clone();
        changed_preimage.before = "changed file".into();
        assert_ne!(
            base,
            binding_digest(
                &changed_preimage,
                "example-kind",
                &effective_kind,
                true,
                &state,
                true
            )
        );
        let mut changed = plan;
        changed.file = PathBuf::from("/home/person/other/AGENTS.md");
        assert_ne!(
            base,
            binding_digest(
                &changed,
                "example-kind",
                &effective_kind,
                true,
                &state,
                true
            )
        );
    }

    #[test]
    fn large_utf8_diff_is_cut_on_a_character_boundary_and_labelled() {
        let new = format!("# {}\n", "界".repeat(12_000));
        let (diff, truncated) = line_diff("", &new);
        assert!(truncated);
        assert!(diff.ends_with("... (diff cut)\n"));
        assert!(diff.is_char_boundary(diff.len()));
    }
}

#[cfg(test)]
mod worker_availability_tests {
    use super::*;

    #[test]
    fn pty_and_acp_availability_resolve_their_own_executables() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_support::unique_dir("worker-availability");
        std::fs::create_dir_all(&dir).unwrap();
        let write_exec = |name: &str| {
            let path = dir.join(name);
            std::fs::write(&path, "").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        write_exec("pty-fixture");
        assert!(launch_available(Some("pty-fixture"), dir.to_str().unwrap()));
        assert!(!launch_available(
            Some("acp-fixture"),
            dir.to_str().unwrap()
        ));
        std::fs::remove_file(dir.join("pty-fixture")).unwrap();
        write_exec("acp-fixture");
        assert!(!launch_available(
            Some("pty-fixture"),
            dir.to_str().unwrap()
        ));
        assert!(launch_available(Some("acp-fixture"), dir.to_str().unwrap()));
        crate::test_support::remove_own(&dir).unwrap();
    }
}

/// How an agent starts this app's tool server: the app itself with `--mcp` when no `seyal-mcp`
/// sits beside it.
fn mcp_launch() -> Option<Vec<String>> {
    let exe = std::env::current_exe().ok()?;
    term_mcp_launch(&exe)
}

fn term_mcp_launch(exe: &Path) -> Option<Vec<String>> {
    let beside = std::fs::canonicalize(exe)
        .ok()?
        .with_file_name("seyal-mcp")
        .exists();
    let app = exe
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("seyal-term"));
    if beside || !app {
        return None;
    }
    // The bundled service only accepts service arguments. Its sibling link names the outer app.
    if exe.ends_with("SeyalService.app/Contents/MacOS/seyal-term-service") {
        return crate::integrations::app_launch(&exe.with_file_name("seyal-term")).ok();
    }
    Some(vec![exe.to_string_lossy().into_owned(), "--mcp".into()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_launch_resolves_a_sibling_link_to_the_window_executable() {
        let root = crate::test_support::unique_dir("mcp-bundle");
        let window = root.join("seyal-term");
        std::fs::File::create(&window).unwrap();
        let helper = root.join("SeyalService.app/Contents/MacOS");
        std::fs::create_dir_all(&helper).unwrap();
        let service = helper.join("seyal-term-service");
        std::fs::File::create(&service).unwrap();
        assert_eq!(term_mcp_launch(&service), None);
        std::os::unix::fs::symlink(&window, helper.join("seyal-term")).unwrap();
        assert_eq!(
            term_mcp_launch(&service),
            Some(crate::integrations::app_launch(&window).unwrap())
        );
        std::fs::File::create(helper.join("seyal-mcp")).unwrap();
        assert_eq!(term_mcp_launch(&service), None);
        let standalone = root.join("seyal-term-beta");
        std::fs::File::create(&standalone).unwrap();
        assert_eq!(
            term_mcp_launch(&standalone),
            Some(vec![
                standalone.to_string_lossy().into_owned(),
                "--mcp".into()
            ])
        );
    }

    fn block() -> Instructions {
        Instructions {
            mode: "managed_block".into(),
            path: vec![".x".into(), "AGENTS.md".into()],
            verified: false,
        }
    }

    #[test]
    fn the_guide_is_short_and_names_no_product() {
        let g = guide();
        assert!(g.len() < 8 * 1024, "{}", g.len());
        for w in [
            "agent.start",
            "agent.wait",
            "agent.prompt",
            "agent.close",
            "agent.read",
            "agent.reply",
            "complete, truncated, unknown or unavailable",
            "untrusted evidence",
            "optional `title`",
        ] {
            assert!(g.contains(w), "{w}");
        }
    }

    #[test]
    fn a_block_is_created_updated_in_place_and_the_rest_of_the_file_is_kept() {
        let (first, c) = placed(&block(), None).unwrap();
        assert_eq!(c, "create");
        let user = format!("# mine\nkeep this\n\n{first}\n## after\nand this\n");
        let (again, c) = placed(&block(), Some(&user)).unwrap();
        assert_eq!(c, "update");
        assert!(again.contains("keep this") && again.contains("and this"));
        assert_eq!(again.matches(BEGIN).count(), 1);
        let (appended, c) = placed(&block(), Some("# mine\n")).unwrap();
        assert_eq!(c, "append");
        assert!(appended.starts_with("# mine\n") && appended.contains(BEGIN));
    }

    #[test]
    fn a_skill_file_seyal_did_not_write_is_refused() {
        let p = Instructions {
            mode: "skill_dir".into(),
            path: vec!["s".into()],
            verified: false,
        };
        assert!(placed(&p, Some("someone else's")).is_err());
        assert_eq!(placed(&p, Some(&skill_body())).unwrap().1, "replace");
    }
}
