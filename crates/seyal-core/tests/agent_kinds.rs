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
    // The hook fixtures moved out of hooks.rs into its test-only module.
    ("hooks/tests.rs", 40),
    ("agents/launch.rs", 12),
    ("agents/manifest.rs", 10),
    ("agents/integ.rs", 1),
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

#[test]
fn a_fictional_kind_with_legacy_json_data_gets_the_older_installer() {
    let r = seyal_core::runtime::Runtime::new();
    let load = |legacy: serde_json::Value| {
        let m = json!({"version": 1, "kinds": {"zeta": {"command": ["zeta-not-installed"], "legacy_hooks": legacy}}});
        r.call("agent.manifest_load", json!({"json": m.to_string()}))
    };
    // Bounds: a TOML notify entry is one row; an unknown state is refused.
    let toml_two = json!({"mechanism": "toml_notify", "events": [["a", "idle"], ["b", "idle"]]});
    assert!(load(toml_two).is_err());
    assert!(load(json!({"mechanism": "json", "events": [["Go", "sleeping"]]})).is_err());
    load(json!({"mechanism": "json", "events": [["Go", "working"], ["Halt", "idle"]], "remove": ["Old"]}))
        .unwrap();

    let snip = r
        .call("integration.hook_snippet", json!({"kind": "zeta"}))
        .unwrap();
    assert_eq!(snip["format"], "json");
    assert!(snip["content"]["hooks"]["Halt"].is_array());
    assert_eq!(snip["events"], json!([["Go", "working"], ["Halt", "idle"]]));
    let code = |kind: &str| {
        r.call(
            "integration.hook_install",
            json!({"kind": kind, "path": "/nonexistent/x.json"}),
        )
        .unwrap_err()
        .code
    };
    assert_eq!(code("nope"), "unsupported");

    let dir = common::root().join("zeta-legacy");
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("settings.json");
    let theirs = json!({"theme": "dark", "hooks": {"Halt": [{"hooks": [{"type": "command", "command": "echo mine"}]}],
        "Old": [{"hooks": [{"type": "command", "command": "echo old"}]}]}});
    std::fs::write(&f, theirs.to_string()).unwrap();
    let args = json!({"kind": "zeta", "path": f.to_str().unwrap()});
    let dry = r.call("integration.hook_install", args.clone()).unwrap();
    assert_eq!(
        (dry["applied"].as_bool(), dry["would_change"].as_bool()),
        (Some(false), Some(true))
    );
    assert!(
        !std::fs::read_to_string(&f)
            .unwrap()
            .contains("seyal-report")
    );
    let mut go = args.clone();
    go["confirm"] = json!(true);
    r.call("integration.hook_install", go.clone()).unwrap();
    let once = std::fs::read_to_string(&f).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&once).unwrap();
    assert_eq!(doc["theme"], "dark");
    assert_eq!(doc["hooks"]["Halt"].as_array().unwrap().len(), 2);
    assert_eq!(doc["hooks"]["Go"].as_array().unwrap().len(), 1);
    assert!(once.contains("echo mine") && once.contains("echo old"));
    assert!(dir.join("settings.json.seyal.bak").exists());
    let again = r.call("integration.hook_install", go.clone()).unwrap();
    assert_eq!(again["applied"], false);
    assert_eq!(once, std::fs::read_to_string(&f).unwrap());
    go["op"] = json!("uninstall");
    r.call("integration.hook_install", go).unwrap();
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
    assert_eq!(after, theirs);
}

#[test]
fn setup_previews_the_active_profile_without_running_it_and_requires_consent() {
    use seyal_core::{runtime::Runtime, server};
    use std::{process::Command, thread, time::Duration};

    let rt = Runtime::new();
    rt.call("settings.set", json!({"key": "mcp.grant", "value": false}))
        .unwrap();
    let marker = common::root().join("zeta-setup-ran");
    let profile = json!({"version": 1, "kinds": {"zeta": {
        "command": ["/usr/bin/touch"],
        "mcp_list": [marker],
        "mcp_add": ["fictional-attach", "{name}"],
    }}});
    rt.call("agent.manifest_load", json!({"json": profile.to_string()}))
        .unwrap();
    let socket = common::unique_socket("zeta-setup");
    thread::spawn({
        let (rt, socket) = (rt.clone(), socket.clone());
        move || server::serve(rt, &socket).unwrap()
    });
    common::wait_ready(&socket);
    let setup = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_seyalctl"))
            .env("SEYAL_SOCKET", &socket)
            .env_remove("SEYAL_TOKEN")
            .env_remove("SEYAL_PANE_TOKEN")
            .args(["setup", "zeta"])
            .args(args)
            .output()
            .unwrap()
    };
    let preview = setup(&["--dry-run"]);
    assert!(preview.status.success(), "{preview:?}");
    assert!(String::from_utf8_lossy(&preview.stdout).contains("fictional-attach seyal"));
    assert!(!marker.exists());
    let denied = setup(&[]);
    assert!(!denied.status.success(), "{denied:?}");
    assert!(String::from_utf8_lossy(&denied.stderr).contains("requires consent"));
    assert!(!marker.exists());
    rt.shutdown(Duration::from_secs(5));
}
