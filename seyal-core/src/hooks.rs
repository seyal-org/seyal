//! Agent hook installer: `hooks.install` / `hooks.uninstall` add or remove the hooks that make
//! an agent CLI report its state to Seyal (`$SEYAL_CLI agent report <state>`), in the agent's own
//! settings file (`~/.claude/settings.json`, `~/.codex/hooks.json`). Nothing is written without
//! `confirm`; without it the change is shown as a diff. The first edit keeps a `.before-seyal`
//! copy, installing twice changes nothing, and uninstall removes only entries carrying our marker.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, params},
};

/// Ends every command we write; how an entry is recognised as ours.
const MARK: &str = "# seyal-hook";
const MAX_FILE: u64 = 4 * 1024 * 1024;

/// One agent kind's hook data: its settings file under the home directory and the events that
/// report (event name, what to report: a state, or `subagent start|stop`). Supporting another
/// agent kind is a row here, not new code.
struct Kind {
    agent: &'static str,
    settings: &'static [&'static str],
    events: &'static [(&'static str, &'static str)],
}

const KINDS: &[Kind] = &[
    Kind {
        agent: "claude",
        settings: &[".claude", "settings.json"],
        events: &[
            ("UserPromptSubmit", "working"),
            ("Notification", "blocked"),
            ("Stop", "idle"),
            ("SubagentStart", "subagent start"),
            ("SubagentStop", "subagent stop"),
        ],
    },
    Kind {
        agent: "codex",
        settings: &[".codex", "hooks.json"],
        events: &[
            ("UserPromptSubmit", "working"),
            ("PermissionRequest", "blocked"),
            ("Stop", "idle"),
        ],
    },
];

fn events(agent: &str) -> Option<&'static [(&'static str, &'static str)]> {
    KINDS.iter().find(|k| k.agent == agent).map(|k| k.events)
}

/// The settings file of an agent under `home`.
pub fn target(agent: &str, home: &Path) -> Option<PathBuf> {
    let k = KINDS.iter().find(|k| k.agent == agent)?;
    Some(k.settings.iter().fold(home.to_path_buf(), |p, s| p.join(s)))
}

/// `state` is a reported state, or `subagent start|stop` (the hook's JSON on stdin names it).
fn command(state: &str) -> String {
    let verb = if state.starts_with("subagent ") {
        ""
    } else {
        "report "
    };
    format!(
        "[ -z \"$SEYAL_CLI\" ] || \"$SEYAL_CLI\" agent {verb}{state} >/dev/null 2>&1 || true {MARK}"
    )
}

fn is_ours(entry: &Value) -> bool {
    entry["hooks"].as_array().is_some_and(|a| {
        a.iter()
            .any(|h| h["command"].as_str().is_some_and(|c| c.ends_with(MARK)))
    })
}

/// The document after installing or removing our entries. Entries of other tools are untouched
/// and stay where they are.
pub fn merge(doc: &Value, agent: &str, install: bool) -> Result<Value, String> {
    let evs = events(agent).ok_or("agent is claude or codex")?;
    let mut out = doc.clone();
    let Some(root) = out.as_object_mut() else {
        return Err("the file is not a JSON object".into());
    };
    if root.get("hooks").is_some_and(|h| !h.is_object()) {
        return Err("\"hooks\" is not an object".into());
    }
    let created = !root.contains_key("hooks");
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| "\"hooks\" is not an object".to_string())?;
    for (event, state) in evs {
        if hooks.get(*event).is_some_and(|l| !l.is_array()) {
            return Err(format!("hooks.{event} is not a list"));
        }
        let list = hooks
            .entry(event.to_string())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| format!("hooks.{event} is not a list"))?;
        let ours = json!({"hooks": [{"type": "command", "command": command(state)}]});
        let at = list.iter().position(is_ours);
        match (install, at) {
            (true, Some(i)) => list[i] = ours,
            (true, None) => list.push(ours),
            (false, Some(i)) => {
                list.remove(i);
            }
            (false, None) => {}
        }
        // A second copy of ours (hand-edited) goes with the first on uninstall.
        if !install {
            list.retain(|e| !is_ours(e));
        }
        if list.is_empty() && !install {
            hooks.remove(*event);
        }
    }
    if hooks.is_empty()
        && (created || !install)
        && !doc["hooks"].as_object().is_some_and(|h| h.is_empty())
    {
        root.remove("hooks");
    }
    Ok(out)
}

/// Line diff of two texts (`-`, `+`, ` ` prefixed, unchanged context trimmed to 2 lines).
pub fn diff(a: &str, b: &str) -> String {
    let (x, y): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    if x.len().saturating_mul(y.len()) > 4_000_000 {
        return format!(
            "(diff too large to show: {} -> {} lines)\n",
            x.len(),
            y.len()
        );
    }
    let mut t = vec![vec![0u32; y.len() + 1]; x.len() + 1];
    for i in (0..x.len()).rev() {
        for j in (0..y.len()).rev() {
            t[i][j] = if x[i] == y[j] {
                t[i + 1][j + 1] + 1
            } else {
                t[i + 1][j].max(t[i][j + 1])
            };
        }
    }
    let mut lines: Vec<(char, &str)> = vec![];
    let (mut i, mut j) = (0, 0);
    while i < x.len() || j < y.len() {
        if i < x.len() && j < y.len() && x[i] == y[j] {
            lines.push((' ', x[i]));
            i += 1;
            j += 1;
        } else if j < y.len() && (i == x.len() || t[i][j + 1] >= t[i + 1][j]) {
            lines.push(('+', y[j]));
            j += 1;
        } else {
            lines.push(('-', x[i]));
            i += 1;
        }
    }
    let near =
        |k: usize| (k.saturating_sub(2)..(k + 3).min(lines.len())).any(|n| lines[n].0 != ' ');
    let mut out = String::new();
    let mut skipped = false;
    for (k, (c, l)) in lines.iter().enumerate() {
        if *c != ' ' || near(k) {
            out.push_str(&format!("{c} {l}\n"));
            skipped = false;
        } else if !skipped {
            out.push_str("  ...\n");
            skipped = true;
        }
    }
    out
}

#[derive(Deserialize)]
struct A {
    agent: String,
    #[serde(default)]
    confirm: bool,
}

fn home() -> Result<PathBuf, ErrorBody> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| err("invalid_state", "HOME is not set"))
}

fn run(home: &Path, a: &A, install: bool) -> CallResult {
    let file =
        target(&a.agent, home).ok_or_else(|| err("invalid_params", "agent is claude or codex"))?;
    let existed = file.exists();
    let before_text = if existed {
        if std::fs::metadata(&file)
            .map_err(|e| err("io", e.to_string()))?
            .len()
            > MAX_FILE
        {
            return Err(err("refused", "the file is too large; it was not touched"));
        }
        std::fs::read_to_string(&file).map_err(|_| {
            err(
                "refused",
                "the file is not readable UTF-8; it was not touched",
            )
        })?
    } else {
        String::new()
    };
    let doc: Value = if before_text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&before_text).map_err(|e| {
            err(
                "refused",
                format!("the file is not valid JSON ({e}); it was not touched"),
            )
        })?
    };
    let merged = merge(&doc, &a.agent, install)
        .map_err(|m| err("refused", format!("{m}; the file was not touched")))?;
    let would_change = merged != doc;
    let after_text = serde_json::to_string_pretty(&merged).unwrap_or_default() + "\n";
    let shown_before = if existed {
        serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n"
    } else {
        String::new()
    };
    let diff = if would_change {
        diff(&shown_before, &after_text)
    } else {
        String::new()
    };
    let mut r = json!({"agent": a.agent, "file": file.display().to_string(), "would_change": would_change,
        "applied": false, "diff": diff});
    if !a.confirm || !would_change {
        if a.confirm {
            r["note"] = json!("already up to date");
        } else {
            r["note"] = json!("dry run: nothing written; repeat with confirm:true to apply");
        }
        return Ok(r);
    }
    if existed {
        let mut b = file.as_os_str().to_owned();
        b.push(".before-seyal");
        let b = PathBuf::from(b);
        if !b.exists() {
            std::fs::copy(&file, &b).map_err(|e| err("io", e.to_string()))?;
            r["backup"] = json!(b.display().to_string());
        }
    }
    write_keeping_mode(&file, after_text.as_bytes()).map_err(|e| err("io", e.to_string()))?;
    r["applied"] = json!(true);
    Ok(r)
}

fn write_keeping_mode(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mode = std::fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o777)
        .unwrap_or(0o600);
    crate::private::write_durable_mode(path, bytes, mode)
}

impl Runtime {
    pub(crate) fn hooks_call(&self, m: &str, p: Value) -> CallResult {
        let a: A = params(p)?;
        run(&home()?, &a, m == "hooks.install")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = crate::test_support::root().join(format!("syhook-{}-{name}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn go(home: &Path, agent: &str, install: bool, confirm: bool) -> Value {
        run(
            home,
            &A {
                agent: agent.into(),
                confirm,
            },
            install,
        )
        .unwrap()
    }

    #[test]
    fn dry_run_shows_a_diff_and_writes_nothing() {
        let h = tmp("dry");
        let r = go(&h, "claude", true, false);
        assert_eq!(r["would_change"], true);
        assert_eq!(r["applied"], false);
        assert!(r["diff"].as_str().unwrap().contains("+ "));
        assert!(!h.join(".claude").exists());
    }

    #[test]
    fn install_is_idempotent_keeps_others_and_backs_up_once() {
        let h = tmp("inst");
        let f = h.join(".claude/settings.json");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let theirs = json!({"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "afplay done.aiff"}]}],
            "PreToolUse": [{"matcher": "Bash", "hooks": []}]}});
        std::fs::write(&f, serde_json::to_string(&theirs).unwrap()).unwrap();
        let a = go(&h, "claude", true, true);
        assert_eq!(a["applied"], true);
        let backup = h.join(".claude/settings.json.before-seyal");
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            serde_json::to_string(&theirs).unwrap()
        );
        let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(doc["model"], "x");
        assert_eq!(doc["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(
            doc["hooks"]["Stop"][0]["hooks"][0]["command"],
            "afplay done.aiff"
        );
        assert!(
            doc["hooks"]["Notification"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .contains("agent report blocked")
        );
        // Again: nothing changes, the backup is the original still.
        let b = go(&h, "claude", true, true);
        assert_eq!(
            (b["would_change"].clone(), b["applied"].clone()),
            (json!(false), json!(false))
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap(),
            doc
        );
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            serde_json::to_string(&theirs).unwrap()
        );
        // Uninstall removes only ours and restores the user's content.
        let c = go(&h, "claude", false, true);
        assert_eq!(c["applied"], true);
        let back: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(back, theirs);
        assert_eq!(go(&h, "claude", false, true)["would_change"], false);
    }

    #[test]
    fn a_missing_file_is_created_and_removed_cleanly_for_codex() {
        let h = tmp("codex");
        let f = h.join(".codex/hooks.json");
        go(&h, "codex", true, true);
        let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert!(doc["hooks"]["PermissionRequest"].is_array());
        assert!(
            !h.join(".codex/hooks.json.before-seyal").exists(),
            "nothing to back up"
        );
        go(&h, "codex", false, true);
        let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(doc, json!({}));
    }

    #[test]
    fn damaged_files_and_unknown_agents_are_refused_untouched() {
        let h = tmp("bad");
        let f = h.join(".claude/settings.json");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "{ not json").unwrap();
        let e = run(
            &h,
            &A {
                agent: "claude".into(),
                confirm: true,
            },
            true,
        )
        .unwrap_err();
        assert_eq!(e.code, "refused");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ not json");
        std::fs::write(&f, r#"{"hooks": {"Stop": "oops"}}"#).unwrap();
        assert_eq!(
            run(
                &h,
                &A {
                    agent: "claude".into(),
                    confirm: true
                },
                true
            )
            .unwrap_err()
            .code,
            "refused"
        );
        assert_eq!(
            run(
                &h,
                &A {
                    agent: "vim".into(),
                    confirm: true
                },
                true
            )
            .unwrap_err()
            .code,
            "invalid_params"
        );
    }
}
