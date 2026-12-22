//! The orchestration guide and where each kind wants it placed.
//!
//! The guide text is one file for every kind. A kind's manifest entry says where that kind reads
//! instructions (`instructions`): a folder holding `SKILL.md`, or a block inside a file. Nothing
//! here names a kind. Placement is diff-first: without `confirm` nothing is written.

use std::{path::PathBuf, sync::Arc};

use serde_json::{Value, json};

use crate::{
    agents::manifest::Instructions,
    private::write_durable,
    runtime::{CallResult, Runtime, err},
};

const GUIDE: &str = include_str!("orch_guide.md");
const BEGIN: &str = "<!-- seyal-orchestration:begin -->";
const END: &str = "<!-- seyal-orchestration:end -->";
/// A `SKILL.md` carrying this line was written by Seyal and may be replaced by it.
const MARK: &str = "<!-- seyal-skill:generated -->";

/// The version-matched guide.
pub(crate) fn guide() -> String {
    format!(
        "{GUIDE}\n(Seyal {}; `seyalctl skill --short` prints this again.)\n",
        env!("CARGO_PKG_VERSION")
    )
}

/// Where `profile` puts the guide for the home directory `home`.
fn target(home: &std::path::Path, profile: &Instructions) -> PathBuf {
    let mut p = home.to_path_buf();
    p.extend(&profile.path);
    if profile.mode == "skill_dir" {
        p.push("SKILL.md");
    }
    p
}

fn skill_body() -> String {
    format!(
        "---\nname: seyal-orchestrator\ndescription: Start and drive other agents and panes from this Seyal pane with seyalctl; version {}\n---\n{MARK}\n{}",
        env!("CARGO_PKG_VERSION"),
        guide()
    )
}

/// The file text after placing the guide, and what that does to the file.
fn placed(
    profile: &Instructions,
    existing: Option<&str>,
) -> Result<(String, &'static str), String> {
    if profile.mode == "skill_dir" {
        return match existing {
            Some(t) if !t.contains(MARK) => {
                Err("a SKILL.md that Seyal did not write is there; it was not touched".into())
            }
            Some(_) => Ok((skill_body(), "replace")),
            None => Ok((skill_body(), "create")),
        };
    }
    let block = format!("{BEGIN}\n{}{END}\n", guide());
    Ok(match existing {
        None => (block, "create"),
        Some(t) => match (t.find(BEGIN), t.find(END)) {
            (Some(a), Some(b)) if a < b => (
                format!(
                    "{}{block}{}",
                    &t[..a],
                    t[b + END.len()..].trim_start_matches('\n')
                ),
                "update",
            ),
            _ => (
                format!(
                    "{}{}{block}",
                    t,
                    if t.ends_with('\n') { "\n" } else { "\n\n" }
                ),
                "append",
            ),
        },
    })
}

/// Where and what one kind's placement would write.
struct Plan {
    file: PathBuf,
    text: String,
    change: &'static str,
    profile: Instructions,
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
        let file = target(&home, &profile);
        let existing = std::fs::read_to_string(&file).ok();
        let (text, change) =
            placed(&profile, existing.as_deref()).map_err(|m| err("refused", m))?;
        Ok(Plan {
            file,
            text,
            change,
            profile,
        })
    }

    /// How `kind` would be registered as an MCP client of Seyal, from its manifest entry alone.
    fn mcp_preview(self: &Arc<Self>, kind: &str) -> Value {
        let manifest = self.x_inner(|i| i.manifest.active.manifest.clone());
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
        let launch = found.or_else(|| {
            (!launcher_found).then(|| vec!["seyal-mcp".to_string()])
        });
        match crate::integrations::register_in(&manifest, kind, true, launch) {
            (crate::integrations::Outcome::Registered, cmd) => {
                json!({"declared": true, "command": cmd, "launcher_found": launcher_found})
            }
            (o, _) => json!({"declared": true, "problem": format!("{o:?}")}),
        }
    }

    /// `agent.guide`: the orchestration guide, and for a `kind` exactly where and how it would be
    /// placed and registered. Reads and previews only; `skill.install` applies it.
    pub(crate) fn agent_guide(self: &Arc<Self>, p: &Value) -> CallResult {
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

    /// `skill.install` with a `kind`: places the guide where that kind's manifest entry says and,
    /// with `mcp:true`, registers Seyal's tool server with it. Nothing changes without `confirm`.
    pub(crate) fn install_orchestration_guide(self: &Arc<Self>, p: &Value) -> CallResult {
        let kind = p["kind"].as_str().unwrap_or("");
        let plan = self.guide_plan(kind)?;
        let mcp = p["mcp"] == true;
        if p["confirm"] != true {
            let mut out = json!({"written": false, "path": plan.file, "change": plan.change,
                "mode": plan.profile.mode, "verified": plan.profile.verified, "text": plan.text,
                "needs": "repeat with confirm:true to write exactly this"});
            if mcp {
                out["mcp"] = self.mcp_preview(kind);
            }
            return Ok(out);
        }
        if let Some(dir) = plan.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| err("io", e.to_string()))?;
        }
        write_durable(&plan.file, plan.text.as_bytes()).map_err(|e| err("io", e.to_string()))?;
        let mut out = json!({"written": true, "path": plan.file, "change": plan.change,
            "verified": plan.profile.verified, "version": env!("CARGO_PKG_VERSION")});
        if mcp {
            // Registration changes the agent's own configuration, so it needs the same consent
            // the setup command asks for.
            if self.call("settings.get", json!({"key": "mcp.grant"}))?["value"] != true {
                out["mcp"] = json!({"registered": false,
                    "why": "MCP registration needs consent: turn on Integrate with installed agents (mcp.grant)"});
                return Ok(out);
            }
            let manifest = self.x_inner(|i| i.manifest.active.manifest.clone());
            let (o, cmd) = crate::integrations::register_in(&manifest, kind, false, mcp_launch());
            out["mcp"] = json!({"outcome": format!("{o:?}"), "command": cmd});
        }
        Ok(out)
    }
}

/// How an agent starts this app's tool server: the app itself with `--mcp` when no `seyal-mcp`
/// sits beside it.
fn mcp_launch() -> Option<Vec<String>> {
    let exe = std::env::current_exe().ok()?;
    let beside = std::fs::canonicalize(&exe)
        .ok()?
        .with_file_name("seyal-mcp")
        .exists();
    let app = exe
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("seyal-term"));
    (!beside && app).then(|| vec![exe.to_string_lossy().into_owned(), "--mcp".into()])
}

#[cfg(test)]
mod tests {
    use super::*;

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
