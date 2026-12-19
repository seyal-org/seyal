//! Agent kinds are data (#388). A fictional kind runs through registration and launch with a
//! manifest alone, and the shipped sources keep their built-in kind names where they are today:
//! a new file, or more names in an old one, fails here until the kind is moved to profile data.
mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::json;
use seyal_core::agents::manifest::Manifest;
use seyal_core::integrations::{Outcome, register_in, registrable};

/// Lines naming a built-in kind as a string literal.
fn kind_lines(text: &str) -> usize {
    text.lines()
        .filter(|l| l.contains("\"claude\"") || l.contains("\"codex\""))
        .count()
}

/// File → most lines allowed to name a built-in kind. Each entry is a place that still carries
/// kind data (the built-in manifest, the installer, tests that name a built-in). Lower a number when you
/// remove a name; do not raise one: put the new kind's data in a manifest instead.
const CEILING: &[(&str, usize)] = &[
    ("hooks.rs", 40),
    ("agents/launch.rs", 12),
    ("agents/manifest.rs", 10),
    ("agents/integ.rs", 9),
    ("runtime/idle_tests.rs", 3),
    ("agent_cli.rs", 2),
];

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn the_scanner_sees_a_kind_name() {
    assert_eq!(
        kind_lines("let a = \"claude\";\nlet b = 1;\nx(\"codex\")"),
        2
    );
    assert_eq!(kind_lines("let zeta = \"zeta\";"), 0);
}

#[test]
fn shipped_sources_name_no_new_agent_kind() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    walk(&src, &mut files);
    for f in files {
        let rel = f.strip_prefix(&src).unwrap().to_string_lossy().into_owned();
        let n = kind_lines(&std::fs::read_to_string(&f).unwrap());
        let allowed = CEILING
            .iter()
            .find(|(p, _)| *p == rel)
            .map_or(0, |(_, c)| *c);
        assert!(
            n <= allowed,
            "{rel} names a built-in agent kind on {n} lines (allowed {allowed}); \
             agent kinds are manifest data, not code"
        );
    }
}

#[test]
fn a_fictional_kind_registers_its_mcp_server_from_its_manifest_entry() {
    let dir = common::root().join("zeta-bin");
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("registered");
    let prog = dir.join("zeta");
    // `list` prints what `add` recorded; `add` records the whole line, nothing else is touched.
    std::fs::write(
        &prog,
        format!(
            "#!/bin/sh\ncase \"$1\" in\n  servers) cat '{s}' 2>/dev/null; exit 0;;\n  attach) shift; echo \"$*\" >> '{s}'; exit 0;;\nesac\nexit 2\n",
            s = state.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut m = Manifest::builtin();
    let extra: Manifest = serde_json::from_value(json!({"version": 1, "kinds": {"zeta": {
        "command": [prog.to_string_lossy()],
        "mcp_list": ["servers"],
        "mcp_add": ["attach", "{name}", "--"],
    }}}))
    .unwrap();
    extra.validate().unwrap();
    m.kinds.extend(extra.kinds);
    assert!(registrable(&m).contains(&"zeta".to_string()));

    let launch = Some(vec!["/opt/seyal-mcp".to_string()]);
    let (o, cmd) = register_in(&m, "zeta", true, launch.clone());
    assert_eq!(o, Outcome::Registered, "dry run reports the plan");
    assert_eq!(cmd[1..], ["attach", "seyal", "--", "/opt/seyal-mcp"]);
    assert!(!state.exists(), "a dry run registers nothing");

    assert_eq!(
        register_in(&m, "zeta", false, launch.clone()).0,
        Outcome::Registered
    );
    assert!(
        std::fs::read_to_string(&state)
            .unwrap()
            .starts_with("seyal -- /opt/seyal-mcp")
    );
    // The program lists what it was given, so a second run finds the server and does nothing.
    assert_eq!(
        register_in(&m, "zeta", false, launch).0,
        Outcome::AlreadyRegistered
    );
    // A kind with no registration form fails plainly instead of guessing one.
    assert!(matches!(
        register_in(&m, "gemini", true, None).0,
        Outcome::Failed(_)
    ));
}
