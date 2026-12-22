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

impl Runtime {
    /// `skill.install` with a `kind`: places the guide where that kind's manifest entry says.
    pub(crate) fn install_orchestration_guide(self: &Arc<Self>, p: &Value) -> CallResult {
        let kind = p["kind"].as_str().unwrap_or("");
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
        if p["confirm"] != true {
            return Ok(
                json!({"written": false, "path": file, "change": change, "mode": profile.mode,
                "text": text, "needs": "repeat with confirm:true to write exactly this"}),
            );
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| err("io", e.to_string()))?;
        }
        write_durable(&file, text.as_bytes()).map_err(|e| err("io", e.to_string()))?;
        Ok(
            json!({"written": true, "path": file, "change": change, "version": env!("CARGO_PKG_VERSION")}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> Instructions {
        Instructions {
            mode: "managed_block".into(),
            path: vec![".x".into(), "AGENTS.md".into()],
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
        };
        assert!(placed(&p, Some("someone else's")).is_err());
        assert_eq!(placed(&p, Some(&skill_body())).unwrap().1, "replace");
    }
}
