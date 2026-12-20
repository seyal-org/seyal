//! `seyalctl config ...` and `seyalctl hook ...` as argv sugar over the `config.*` and `hooks.*`
//! actions (ADR-0002: the CLI derives from the registry). These work without a daemon: when none
//! is running the action runs in this process (they only read and write the user's files).

use serde_json::{Value, json};

use crate::consent::shown;

pub const USAGE: &str = "seyalctl config init|check|print [--changed]|path|reload\n       seyalctl hook install|uninstall claude|codex [--yes]   (without --yes: show the change only)";

/// Verbs that may run in-process when no daemon is reachable.
pub fn offline_ok(method: &str) -> bool {
    matches!(
        method,
        "config.init" | "config.check" | "config.path" | "hooks.install" | "hooks.uninstall"
    )
}

/// `args` is the argv after `config` or `hook`.
pub fn translate(group: &str, args: &[String]) -> Result<(String, Value), String> {
    let flag = |f: &str| args.iter().any(|a| a == f);
    let word = |i: usize| {
        args.iter()
            .filter(|a| !a.starts_with("--"))
            .nth(i)
            .map(String::as_str)
    };
    match (group, word(0)) {
        ("config", Some("init")) => Ok(("config.init".into(), json!({}))),
        ("config", Some("check")) => Ok(("config.check".into(), json!({}))),
        ("config", Some("print")) => {
            Ok(("config.print".into(), json!({"changed": flag("--changed")})))
        }
        ("config", Some("path")) => Ok(("config.path".into(), json!({}))),
        ("config", Some("reload")) => Ok(("config.reload".into(), json!({}))),
        ("hook", Some(verb @ ("install" | "uninstall"))) => {
            let agent = word(1).ok_or("name the agent: claude or codex")?;
            Ok((
                format!("hooks.{verb}"),
                json!({"agent": agent, "confirm": flag("--yes")}),
            ))
        }
        _ => Err(USAGE.into()),
    }
}

/// One consent setting the file asks to change: where, what it says, what stays and its state.
fn held_row(source: &str, h: &Value) -> String {
    let (key, state) = (
        h["key"].as_str().unwrap_or(""),
        h["state"].as_str().unwrap_or(""),
    );
    let (asked, kept) = (shown(&h["value"]), shown(&h["current"]));
    if h["removed"] == true {
        return format!(
            "{source}: {key}: no longer in the file, which means {asked}; Seyal keeps {kept} ({state})"
        );
    }
    format!(
        "{source}:{}: {key}: the file says {asked}, Seyal keeps {kept} ({state})",
        h["line"]
    )
}

/// Text for the result of a translated verb, and the exit code (1 when `config check` found problems).
pub fn render(method: &str, v: &Value) -> (String, i32) {
    match method {
        "config.check" => {
            let errs = v["errors"].as_array().cloned().unwrap_or_default();
            let source = v["source"].as_str().unwrap_or("config");
            let mut lines = vec![];
            if v["missing"] == true {
                lines.push("no config file".to_owned());
            } else if errs.is_empty() {
                lines.push(format!("{source}: ok"));
            }
            for e in &errs {
                let field = e["field"].as_str().filter(|f| !f.is_empty());
                lines.push(format!(
                    "{source}:{}: {}{}",
                    e["line"],
                    field.map(|f| format!("{f}: ")).unwrap_or_default(),
                    e["message"].as_str().unwrap_or("")
                ));
            }
            lines.extend(
                v["held"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|h| held_row(source, h)),
            );
            // A held change waits for a person; nothing is wrong with the file.
            (lines.join("\n"), i32::from(!errs.is_empty()))
        }
        "config.path" => (v["path"].as_str().unwrap_or("").to_string(), 0),
        "config.print" => {
            let mut s = format!("# {}\n", v["path"].as_str().unwrap_or(""));
            for r in v["settings"].as_array().into_iter().flatten() {
                s.push_str(&format!(
                    "{} = {}  ({})\n",
                    r["key"].as_str().unwrap_or(""),
                    r["value"],
                    r["source"].as_str().unwrap_or("")
                ));
            }
            for k in v["keys"].as_array().into_iter().flatten() {
                s.push_str(&format!(
                    "key {} -> {}  ({})\n",
                    k["chord"].as_str().unwrap_or(""),
                    k["action"].as_str().unwrap_or(""),
                    k["source"].as_str().unwrap_or("")
                ));
            }
            (s.trim_end().to_string(), 0)
        }
        "hooks.install" | "hooks.uninstall" => {
            let mut s = String::new();
            if let Some(d) = v["diff"].as_str() {
                s.push_str(d);
            }
            s.push_str(&format!(
                "{}{}",
                v["file"].as_str().unwrap_or(""),
                if v["applied"] == true {
                    ": written"
                } else if v["would_change"] == true {
                    ": not written; repeat with --yes to apply"
                } else {
                    ": already up to date"
                }
            ));
            if let Some(warning) = v["warning"].as_str().filter(|w| !w.is_empty()) {
                s.push_str("\nwarning: ");
                s.push_str(warning);
            }
            (s, 0)
        }
        _ => (serde_json::to_string_pretty(v).unwrap_or_default(), 0),
    }
}
