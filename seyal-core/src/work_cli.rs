//! `seyalctl work <verb> ...`: argv sugar over the `work.*` actions. It only translates words
//! into an action name and params; the daemon does the work, so records persist and every check
//! (scopes, validation) is the same as for any other client.

use serde_json::{Value, json};

const USAGE: &str = "usage: seyalctl work create <objective> --owner NAME\n       seyalctl work list [--status open|closed|archived] [--offset N] [--limit N]\n       seyalctl work get ID\n       seyalctl work link ID KIND REF   (kind: session agent worktree task change artifact receipt)\n       seyalctl work decide ID --actor NAME <decision> [--why TEXT]\n       seyalctl work close ID [--outcome TEXT]\n       seyalctl work archive ID\n       seyalctl work search <text>";

/// Splits `--flag value` pairs from positional words. Unknown flags are errors, not guesses.
type Split = (Vec<String>, Vec<(String, String)>);

fn split(rest: &[String], flags: &[&str]) -> Result<Split, String> {
    let (mut pos, mut fl) = (vec![], vec![]);
    let mut i = 0;
    while i < rest.len() {
        let a = &rest[i];
        if let Some(name) = a.strip_prefix("--") {
            if !flags.contains(&name) {
                return Err(format!("unknown option --{name}\n{USAGE}"));
            }
            let v = rest
                .get(i + 1)
                .ok_or_else(|| format!("--{name} needs a value"))?;
            fl.push((name.to_string(), v.clone()));
            i += 2;
        } else {
            pos.push(a.clone());
            i += 1;
        }
    }
    Ok((pos, fl))
}

fn flag<'a>(fl: &'a [(String, String)], n: &str) -> Option<&'a str> {
    fl.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str())
}

/// `args` are the words after `work`. Returns the action and its params.
pub fn translate(args: &[String]) -> Result<(String, Value), String> {
    let Some((verb, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    let need = |pos: &[String], n: usize, what: &str| -> Result<(), String> {
        if pos.len() == n {
            Ok(())
        } else {
            Err(format!("{what}\n{USAGE}"))
        }
    };
    Ok(match verb.as_str() {
        "create" => {
            let (pos, fl) = split(rest, &["owner"])?;
            need(&pos, 1, "create takes one objective")?;
            let owner = flag(&fl, "owner").ok_or("create needs --owner")?;
            (
                "work.create".into(),
                json!({"objective": pos[0], "owner": owner}),
            )
        }
        "list" => {
            let (pos, fl) = split(rest, &["status", "offset", "limit"])?;
            need(&pos, 0, "list takes no positional words")?;
            let mut p = json!({"status": flag(&fl, "status")});
            for k in ["offset", "limit"] {
                if let Some(v) = flag(&fl, k) {
                    p[k] = json!(
                        v.parse::<u64>()
                            .map_err(|_| format!("--{k} needs a number"))?
                    );
                }
            }
            ("work.list".into(), p)
        }
        "get" | "archive" => {
            let (pos, _) = split(rest, &[])?;
            need(&pos, 1, "needs an id")?;
            (format!("work.{verb}"), json!({"id": pos[0]}))
        }
        "link" => {
            let (pos, _) = split(rest, &[])?;
            need(&pos, 3, "link needs ID KIND REF")?;
            (
                "work.link".into(),
                json!({"id": pos[0], "kind": pos[1], "ref": pos[2]}),
            )
        }
        "close" => {
            let (pos, fl) = split(rest, &["outcome"])?;
            need(&pos, 1, "close needs an id")?;
            (
                "work.close".into(),
                json!({"id": pos[0], "outcome": flag(&fl, "outcome")}),
            )
        }
        "decide" => {
            let (pos, fl) = split(rest, &["actor", "why"])?;
            need(&pos, 2, "decide needs ID and the decision text")?;
            let actor = flag(&fl, "actor").ok_or("decide needs --actor")?;
            (
                "work.decide".into(),
                json!({"id": pos[0], "actor": actor, "decision": pos[1], "rationale": flag(&fl, "why")}),
            )
        }
        "search" => {
            let (pos, _) = split(rest, &[])?;
            need(&pos, 1, "search needs the text to find")?;
            ("work.search".into(), json!({"q": pos[0]}))
        }
        other => return Err(format!("unknown work verb {other}\n{USAGE}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(a: &[&str]) -> Result<(String, Value), String> {
        translate(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn words_become_actions_and_nothing_is_guessed() {
        let (m, p) = t(&["create", "Fix the build", "--owner", "me"]).unwrap();
        assert_eq!(
            (m.as_str(), p["objective"].clone()),
            ("work.create", json!("Fix the build"))
        );
        assert_eq!(
            t(&["link", "w1", "change", "abc1234"]).unwrap().1["ref"],
            "abc1234"
        );
        assert!(t(&["create", "x"]).unwrap_err().contains("--owner"));
        assert!(
            t(&["list", "--bogus", "1"])
                .unwrap_err()
                .contains("unknown option")
        );
        assert!(t(&["get"]).is_err() && t(&["nope"]).is_err() && t(&[]).is_err());
        // Text that looks like a flag or shell syntax is data, not interpreted.
        let (_, p) = t(&["create", "a; rm -rf /", "--owner", "$(id)"]).unwrap();
        assert_eq!(
            (p["objective"].clone(), p["owner"].clone()),
            (json!("a; rm -rf /"), json!("$(id)"))
        );
    }
}
