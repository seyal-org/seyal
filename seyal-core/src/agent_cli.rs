//! `seyalctl agent <verb> ...`: argv sugar over the `agent.*` actions, the same flows from a
//! person's shell or from a tool inside an agent's pane (`$SEYAL_CLI agent start --kind codex
//! --tab --prompt "..."`). It only turns words into an action and params; the daemon checks
//! everything, so the pane token's limits apply exactly as for any other client.

use serde_json::{Value, json};

pub const USAGE: &str = "usage: seyalctl agent start [NAME] [--kind K] [--tab|--split|--auto] [--dir right|down] [--cwd DIR] [--worktree NAME] [--prompt TEXT] [--parent A] [--from A] [--focus|--no-focus] [--wait-ready] [-- ARGV...]\n       seyalctl agent handover (--to A | --new KIND [--name N] [--tab|--split|--auto] [--cwd DIR]) --task TEXT [--from A] [--notes TEXT] [--file PATH]... [--git [DIR]] [--recap]\n       seyalctl agent result [--task ID] TEXT          (the receiver of a handover reports back)\n       seyalctl agent list|get A|read A [--lines N]|focus A|rename A NEW|handovers [ID]|impact A\n       seyalctl agent prompt A TEXT [--wait] [--timeout MS]   |   wait A... [--until STATE]... [--timeout MS]\n       seyalctl agent close A [--yes] [--detach]       (report: see `seyalctl agent report`)";

/// Verbs this module translates; anything else (`report`) is handled elsewhere.
pub fn handles(verb: &str) -> bool {
    matches!(
        verb,
        "start"
            | "handover"
            | "result"
            | "list"
            | "get"
            | "read"
            | "focus"
            | "rename"
            | "handovers"
            | "impact"
            | "prompt"
            | "wait"
            | "close"
    )
}

struct Args {
    pos: Vec<String>,
    flags: Vec<(String, Option<String>)>,
    rest: Vec<String>,
}

/// `value` lists the flags that take a value, `boolean` those that do not. `--git` takes an
/// optional value (a following word that is not a flag).
fn parse(
    args: &[String],
    value: &[&str],
    boolean: &[&str],
    optional: &[&str],
) -> Result<Args, String> {
    let (mut pos, mut flags, mut rest) = (vec![], vec![], vec![]);
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            rest = args[i + 1..].to_vec();
            break;
        }
        if let Some(n) = a.strip_prefix("--") {
            if boolean.contains(&n) {
                flags.push((n.to_string(), None));
                i += 1;
            } else if optional.contains(&n) {
                let v = args.get(i + 1).filter(|v| !v.starts_with("--")).cloned();
                i += 1 + usize::from(v.is_some());
                flags.push((n.to_string(), v));
            } else if value.contains(&n) {
                let v = args
                    .get(i + 1)
                    .ok_or_else(|| format!("--{n} needs a value"))?;
                flags.push((n.to_string(), Some(v.clone())));
                i += 2;
            } else {
                return Err(format!("unknown option --{n}\n{USAGE}"));
            }
        } else {
            pos.push(a.clone());
            i += 1;
        }
    }
    Ok(Args { pos, flags, rest })
}

impl Args {
    fn get(&self, n: &str) -> Option<&str> {
        self.flags
            .iter()
            .find(|(k, _)| k == n)
            .and_then(|(_, v)| v.as_deref())
    }
    fn has(&self, n: &str) -> bool {
        self.flags.iter().any(|(k, _)| k == n)
    }
    fn all(&self, n: &str) -> Vec<String> {
        self.flags
            .iter()
            .filter(|(k, _)| k == n)
            .filter_map(|(_, v)| v.clone())
            .collect()
    }
}

fn placement(a: &Args) -> Result<Option<&'static str>, String> {
    let chosen: Vec<&'static str> = [("tab", "tab"), ("split", "split"), ("auto", "auto")]
        .into_iter()
        .filter(|(f, _)| a.has(f))
        .map(|(_, p)| p)
        .collect();
    match chosen.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one)),
        _ => Err("choose one of --tab, --split, --auto".into()),
    }
}

fn put(v: &mut Value, k: &str, x: Option<&str>) {
    if let Some(x) = x {
        v[k] = json!(x);
    }
}

/// `args` are the words after `agent`. Returns the action and its params.
pub fn translate(args: &[String]) -> Result<(String, Value), String> {
    let Some((verb, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    match verb.as_str() {
        "start" => {
            let a = parse(
                rest,
                &[
                    "kind", "name", "dir", "cwd", "worktree", "prompt", "parent", "from", "role",
                ],
                &["tab", "split", "auto", "focus", "no-focus", "wait-ready"],
                &[],
            )?;
            let mut p = json!({});
            put(&mut p, "kind", a.get("kind"));
            put(
                &mut p,
                "name",
                a.get("name").or(a.pos.first().map(String::as_str)),
            );
            put(&mut p, "placement", placement(&a)?);
            put(&mut p, "dir", a.get("dir"));
            put(&mut p, "cwd", a.get("cwd"));
            put(&mut p, "worktree", a.get("worktree"));
            put(&mut p, "prompt", a.get("prompt"));
            put(&mut p, "parent", a.get("parent"));
            put(&mut p, "from", a.get("from"));
            put(&mut p, "role", a.get("role"));
            if a.has("focus") {
                p["focus"] = json!(true);
            }
            if a.has("no-focus") {
                p["focus"] = json!(false);
            }
            if a.has("wait-ready") {
                p["wait_ready"] = json!(true);
            }
            if !a.rest.is_empty() {
                p["argv"] = json!(a.rest);
            }
            if p["kind"].is_null() && p["argv"].is_null() {
                return Err(format!("start needs --kind or `-- ARGV...`\n{USAGE}"));
            }
            Ok(("agent.start".into(), p))
        }
        "handover" => {
            let a = parse(
                rest,
                &[
                    "to", "new", "name", "task", "from", "notes", "file", "cwd", "dir", "worktree",
                ],
                &["tab", "split", "auto", "recap"],
                &["git"],
            )?;
            let task = a.get("task").ok_or("handover needs --task")?;
            let mut p = json!({"task": task});
            put(&mut p, "from", a.get("from"));
            match (a.get("to"), a.get("new")) {
                (Some(to), None) => p["to"] = json!(to),
                (None, Some(kind)) => {
                    let mut n = json!({"kind": kind});
                    put(&mut n, "name", a.get("name"));
                    put(&mut n, "placement", placement(&a)?);
                    put(&mut n, "dir", a.get("dir"));
                    put(&mut n, "cwd", a.get("cwd"));
                    put(&mut n, "worktree", a.get("worktree"));
                    p["new"] = n;
                }
                _ => return Err(format!("handover needs --to A or --new KIND\n{USAGE}")),
            }
            let mut ctx = json!({});
            put(&mut ctx, "notes", a.get("notes"));
            let files = a.all("file");
            if !files.is_empty() {
                ctx["files"] = json!(files);
            }
            if a.has("git") {
                ctx["git"] = a.get("git").map_or(json!(true), |d| json!(d));
            }
            if a.has("recap") {
                ctx["recap"] = json!(true);
            }
            if ctx.as_object().is_some_and(|o| !o.is_empty()) {
                p["context"] = ctx;
            }
            Ok(("agent.handover".into(), p))
        }
        "result" => {
            let a = parse(rest, &["task"], &[], &[])?;
            let text = a.pos.join(" ");
            if text.is_empty() {
                return Err(format!("result needs text\n{USAGE}"));
            }
            let task = a
                .get("task")
                .map(String::from)
                .or_else(|| std::env::var("SEYAL_HANDOVER_TASK").ok())
                .ok_or("result needs --task ID")?;
            Ok(("agent.result".into(), json!({"task": task, "result": text})))
        }
        "list" => Ok(("agent.list".into(), json!({}))),
        "handovers" => {
            let a = parse(rest, &[], &[], &[])?;
            Ok((
                "agent.handovers".into(),
                a.pos.first().map_or(json!({}), |t| json!({"task": t})),
            ))
        }
        "get" | "focus" | "impact" | "read" => {
            let a = parse(rest, &["lines"], &[], &[])?;
            let name = a
                .pos
                .first()
                .ok_or(format!("{verb} needs an agent\n{USAGE}"))?;
            let mut p = json!({"agent": name});
            if let Some(n) = a.get("lines").and_then(|n| n.parse::<u64>().ok()) {
                p["lines"] = json!(n);
            }
            let action = match verb.as_str() {
                "impact" => "agent.close_impact",
                v => &format!("agent.{v}"),
            };
            Ok((action.into(), p))
        }
        "rename" => match rest {
            [from, to] => Ok(("agent.rename".into(), json!({"agent": from, "to": to}))),
            _ => Err(format!("rename needs an agent and a new name\n{USAGE}")),
        },
        "prompt" => {
            let a = parse(rest, &["timeout"], &["wait", "force"], &[])?;
            let (name, text) = match a.pos.as_slice() {
                [n, t @ ..] if !t.is_empty() => (n, t.join(" ")),
                _ => return Err(format!("prompt needs an agent and text\n{USAGE}")),
            };
            let mut p = json!({"agent": name, "text": text, "wait": a.has("wait"), "force": a.has("force")});
            if let Some(t) = a.get("timeout").and_then(|t| t.parse::<u64>().ok()) {
                p["timeout_ms"] = json!(t);
            }
            Ok(("agent.prompt".into(), p))
        }
        "wait" => {
            let a = parse(rest, &["until", "timeout", "mode"], &[], &[])?;
            if a.pos.is_empty() {
                return Err(format!("wait needs at least one agent\n{USAGE}"));
            }
            let mut p = json!({"agents": a.pos});
            let until = a.all("until");
            if !until.is_empty() {
                p["until"] = json!(until);
            }
            put(&mut p, "mode", a.get("mode"));
            if let Some(t) = a.get("timeout").and_then(|t| t.parse::<u64>().ok()) {
                p["timeout_ms"] = json!(t);
            }
            Ok(("agent.wait".into(), p))
        }
        "close" => {
            let a = parse(rest, &[], &["yes", "confirm", "detach"], &[])?;
            let name = a
                .pos
                .first()
                .ok_or(format!("close needs an agent\n{USAGE}"))?;
            Ok((
                "agent.close".into(),
                json!({"agent": name, "confirm": a.has("yes") || a.has("confirm"), "detach": a.has("detach")}),
            ))
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> (String, Value) {
        translate(&s.split_whitespace().map(String::from).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn start_in_a_new_tab_with_a_prompt() {
        let (m, p) = t("start --kind codex --tab --prompt hello");
        assert_eq!(m, "agent.start");
        assert_eq!(p["kind"], "codex");
        assert_eq!(p["placement"], "tab");
        assert_eq!(p["prompt"], "hello");
    }

    #[test]
    fn handover_to_a_new_agent_carries_context() {
        let (m, p) = t("handover --new claude --auto --task review --file /a/b --git --recap");
        assert_eq!(m, "agent.handover");
        assert_eq!(p["new"]["kind"], "claude");
        assert_eq!(p["new"]["placement"], "auto");
        assert_eq!(p["context"]["files"], json!(["/a/b"]));
        assert_eq!(p["context"]["git"], true);
        assert_eq!(p["context"]["recap"], true);
    }

    #[test]
    fn mistakes_are_errors_not_guesses() {
        assert!(translate(&["start".into()]).is_err());
        assert!(
            translate(&[
                "start".into(),
                "--kind".into(),
                "x".into(),
                "--tab".into(),
                "--auto".into()
            ])
            .is_err()
        );
        assert!(translate(&["handover".into(), "--task".into(), "x".into()]).is_err());
        assert!(translate(&["start".into(), "--bogus".into()]).is_err());
    }
}
