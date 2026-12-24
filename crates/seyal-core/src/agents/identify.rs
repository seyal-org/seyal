//! The one place that decides which agent kind a process is (AGT-052). It reads the executable
//! name and, only for an interpreter (`node`, `python3`) or a package launcher (`npx`, `uv run`),
//! the command line: the script, its package folder or the package named after the launcher is
//! matched against each kind's `process_names`. The interpreter and launcher lists are profile data
//! (`[detect] interpreters`, `launchers`). A wrapper (container, ssh) can be seen through only by an
//! explicit environment hint naming a kind, which is reported as a hint. No match, or a match of
//! two different kinds, is no answer: unknown is preferred to a guess. Launcher and icon data
//! derive from this function rather than keeping a second matcher.

use super::{discover::base, manifest::Manifest};

/// How a kind was recognised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// The executable's own name.
    Name,
    /// The script an interpreter runs, or its package folder.
    Script,
    /// The package a launcher fetches.
    Package,
    /// An environment hint, for a process a wrapper hides.
    Hint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identified {
    pub kind: String,
    pub via: Via,
}

/// The kind that `name` (an executable base, a script stem or a package name) is, if exactly one.
fn kind_named(m: &Manifest, name: &str) -> Option<String> {
    let mut hits: Vec<&String> = m
        .kinds
        .iter()
        .filter(|(_, k)| k.process_names.iter().any(|n| n == name))
        .map(|(k, _)| k)
        .collect();
    hits.sort();
    hits.dedup();
    match hits.as_slice() {
        [one] => Some((*one).clone()),
        _ => None,
    }
}

/// `@scope/name@1.2` is the package `name`.
fn package_name(arg: &str) -> &str {
    let arg = arg.rsplit('/').next().unwrap_or(arg);
    arg.split('@').find(|p| !p.is_empty()).unwrap_or(arg)
}

/// The kind of the process whose executable is `comm`. `args` is asked for (the full command
/// line, program first) only when the executable is an interpreter or launcher; `hint` is the
/// kind named by the process's environment, used only when nothing else identifies it.
pub fn kind_of(
    m: &Manifest,
    comm: &str,
    args: impl FnOnce() -> Option<Vec<String>>,
    hint: Option<&str>,
) -> Option<Identified> {
    let exe = base(comm);
    if let Some(kind) = kind_named(m, &exe) {
        return Some(Identified {
            kind,
            via: Via::Name,
        });
    }
    let is_interpreter = m.interpreters.contains(&exe);
    let launcher = m
        .launchers
        .iter()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|words| words.first() == Some(&exe.as_str()));
    if is_interpreter || launcher.is_some() {
        let all = args()?;
        let rest: Vec<&str> = all.iter().skip(1).map(String::as_str).collect();
        if let Some(words) = launcher {
            // `uv run x`: the words after the launcher's own name must follow it.
            let tail = rest.strip_prefix(&words[1..])?;
            let package = tail.iter().find(|a| !a.starts_with('-'))?;
            return kind_named(m, package_name(package)).map(|kind| Identified {
                kind,
                via: Via::Package,
            });
        }
        let script = rest.iter().find(|a| !a.starts_with('-'))?;
        let path = std::path::Path::new(script);
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let mut names = vec![stem.to_string()];
        // The package folder: `.../some-agent/bin/cli.js` is `some-agent`.
        names.extend(
            path.ancestors()
                .skip(1)
                .take(3)
                .filter_map(|p| p.file_name()?.to_str())
                .filter(|n| !matches!(*n, "bin" | "lib" | "dist" | "src" | "node_modules"))
                .map(String::from),
        );
        let mut kinds: Vec<String> = names.iter().filter_map(|n| kind_named(m, n)).collect();
        kinds.sort();
        kinds.dedup();
        return match kinds.as_slice() {
            [one] => Some(Identified {
                kind: one.clone(),
                via: Via::Script,
            }),
            _ => None,
        };
    }
    // A hint names a kind the profiles define; it never invents one, and it is never trusted over
    // what the process itself shows.
    let hint = hint?;
    (hint != super::manifest::GENERIC && m.kinds.contains_key(hint)).then(|| Identified {
        kind: hint.to_string(),
        via: Via::Hint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> impl FnOnce() -> Option<Vec<String>> + use<> {
        let v: Vec<String> = a.iter().map(|s| s.to_string()).collect();
        move || Some(v)
    }

    fn manifest() -> Manifest {
        let mut m = Manifest::builtin();
        let extra: Manifest = serde_json::from_value(serde_json::json!({"version": 1, "kinds": {
            "zeta": {"process_names": ["some-agent"]},
            "eta": {"process_names": ["some-agent"]},
            "iota": {"process_names": ["iota-cli"]},
        }}))
        .unwrap();
        m.kinds.extend(extra.kinds);
        m.kinds.remove("eta");
        m
    }

    fn kind(m: &Manifest, comm: &str, a: &[&str], hint: Option<&str>) -> Option<(String, Via)> {
        kind_of(m, comm, args(a), hint).map(|i| (i.kind, i.via))
    }

    #[test]
    fn launchers_and_interpreters_are_seen_through_and_other_programs_are_not() {
        let m = manifest();
        let z = |via| Some(("zeta".to_string(), via));
        assert_eq!(kind(&m, "/usr/bin/some-agent", &[], None), z(Via::Name));
        assert_eq!(
            kind(&m, "npx", &["npx", "some-agent", "--x"], None),
            z(Via::Package)
        );
        assert_eq!(
            kind(&m, "npx", &["npx", "-y", "@acme/some-agent@1.2.3"], None),
            z(Via::Package)
        );
        assert_eq!(
            kind(&m, "uv", &["uv", "run", "--quiet", "some-agent"], None),
            z(Via::Package)
        );
        assert_eq!(
            kind(&m, "node", &["node", "/opt/x/some-agent/bin/cli.js"], None),
            z(Via::Script)
        );
        assert_eq!(
            kind(
                &m,
                "node",
                &["node", "--no-warnings", "/opt/x/some-agent.js"],
                None
            ),
            z(Via::Script)
        );
        // Not an agent: an unrelated script, a launcher without the subcommand, a plain tool.
        assert_eq!(
            kind(&m, "node", &["node", "/srv/app/server.js"], None),
            None
        );
        assert_eq!(kind(&m, "npx", &["npx", "prettier", "."], None), None);
        assert_eq!(
            kind(&m, "uv", &["uv", "pip", "install", "some-agent"], None),
            None
        );
        assert_eq!(kind(&m, "vim", &["vim", "some-agent"], None), None);
        // The command line is not even read for a program that is neither.
        assert_eq!(kind_of(&m, "vim", || panic!("read args"), None), None);
    }

    #[test]
    fn a_hint_names_a_known_kind_only_and_only_when_nothing_else_does() {
        let m = manifest();
        let hint = |comm: &str, h: &str| kind(&m, comm, &[comm], Some(h));
        assert_eq!(hint("ssh", "iota"), Some(("iota".into(), Via::Hint)));
        assert_eq!(hint("ssh", "no-such-kind"), None);
        assert_eq!(hint("ssh", "generic"), None);
        // What the process shows wins over the hint.
        assert_eq!(hint("iota-cli", "zeta"), Some(("iota".into(), Via::Name)));
        assert_eq!(
            kind(&m, "node", &["node", "/srv/app.js"], Some("iota")),
            None
        );
    }

    #[test]
    fn two_kinds_with_the_same_name_are_unknown_not_a_guess() {
        let mut m = manifest();
        m.kinds.insert("eta".into(), m.kinds["zeta"].clone());
        assert_eq!(kind(&m, "some-agent", &[], None), None);
        assert_eq!(kind(&m, "npx", &["npx", "some-agent"], None), None);
    }
}
