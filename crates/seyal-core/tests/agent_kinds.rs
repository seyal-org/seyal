//! Agent kinds are data (#388). A fictional kind runs through registration and launch with a
//! manifest alone, and the shipped sources keep their built-in kind names where they are today:
//! a new file, or more names in an old one, fails here until the kind is moved to profile data.
mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::json;
use seyal_core::agents::manifest::{Manifest, Store};
use seyal_core::integrations::{
    Outcome, ensure_registered_from_projection, ensure_registered_in, register_in, registrable,
};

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
    // The hook-privacy test needs a built-in kind that ships a prompt-correlating hook profile.
    ("agents/task_store/tests.rs", 2),
    // The privacy test names the shipped kinds whose submit event and turn field it pins.
    ("hooks/report/tests.rs", 2),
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
fn bundled_private_server_flags_are_profile_data() {
    let manifest = Manifest::builtin();
    for (kind, flag) in [
        ("codex", "--no-daemon"),
        ("opencode", "--standalone"),
        ("antigravity", "--no-server"),
    ] {
        assert_eq!(
            manifest.kinds[kind].private_server_flag.as_deref(),
            Some(flag)
        );
    }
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
    m.kinds.clear();
    let extra: Manifest = serde_json::from_value(json!({"version": 1, "kinds": {"zeta": {
        "command": [prog.to_string_lossy()],
        "mcp_list": ["servers"],
        "mcp_add": ["attach", "{name}", "--"],
    }}}))
    .unwrap();
    extra.validate().unwrap();
    m.kinds.extend(extra.kinds);
    assert!(registrable(&m).contains(&"zeta".to_string()));

    const NAME: &str = seyal_client::channel::DIR;
    let launch = Some(vec!["/bin/sh".to_string()]);
    let (o, cmd) = register_in(&m, "zeta", true, launch.clone());
    assert_eq!(o, Outcome::Registered, "dry run reports the plan");
    assert_eq!(cmd[1..], ["attach", NAME, "--", "/bin/sh"]);
    assert!(!state.exists(), "a dry run registers nothing");

    assert_eq!(
        register_in(&m, "zeta", false, launch.clone()).0,
        Outcome::Registered
    );
    assert!(
        std::fs::read_to_string(&state)
            .unwrap()
            .starts_with(&format!("{NAME} -- /bin/sh"))
    );
    // The program lists what it was given, so a second run finds the server and does nothing.
    assert_eq!(
        register_in(&m, "zeta", false, launch.clone()).0,
        Outcome::AlreadyRegistered
    );
    // A server whose name only starts with ours is another server: ours is still to be added.
    std::fs::write(&state, format!("{NAME}-other -- /bin/sh\n")).unwrap();
    assert_eq!(
        register_in(&m, "zeta", false, launch.clone()).0,
        Outcome::Registered
    );
    // A registration naming a program that is gone is reported, not taken for a working one.
    std::fs::write(
        &state,
        format!("{NAME} -- /nonexistent-seyal-dir/seyal-mcp\n"),
    )
    .unwrap();
    let (stale, _) = register_in(&m, "zeta", false, launch.clone());
    assert!(
        matches!(&stale, Outcome::Failed(m) if m.contains("no longer exists")),
        "{stale:?}"
    );
    // BIN-04: setup reports a registration naming another program that still exists; start-up
    // does not. This install's forms are the explicit launch, `seyal-mcp` and `seyal-term --mcp`
    // beside the running executable (the test binary's directory gets stand-ins for both).
    let exe_dir = std::fs::canonicalize(std::env::current_exe().unwrap())
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let (mcp, term) = (exe_dir.join("seyal-mcp"), exe_dir.join("seyal-term"));
    // Removed when the test ends, also when an assertion fails.
    struct Made(Vec<std::path::PathBuf>);
    impl Drop for Made {
        fn drop(&mut self) {
            for f in &self.0 {
                std::fs::remove_file(f).ok();
            }
        }
    }
    let _made = Made(
        [&mcp, &term]
            .into_iter()
            .filter(|f| !f.exists())
            .inspect(|f| std::fs::write(f, "").unwrap())
            .cloned()
            .collect(),
    );
    let set = |text: String| std::fs::write(&state, text).unwrap();
    let setup = || register_in(&m, "zeta", false, launch.clone()).0;
    set(format!("{NAME} -- {}\n", mcp.display()));
    assert_eq!(setup(), Outcome::AlreadyRegistered, "seyal-mcp is current");
    set(format!("{NAME} -- {} --mcp\n", term.display()));
    assert_eq!(
        setup(),
        Outcome::AlreadyRegistered,
        "seyal-term --mcp is current"
    );
    set(format!("{NAME}  {}  --mcp  -  enabled\n", term.display()));
    assert_eq!(
        setup(),
        Outcome::AlreadyRegistered,
        "a listing that aligns columns with runs of spaces still names this install"
    );
    set(format!("{NAME} -- /bin/sh\n"));
    assert_eq!(
        setup(),
        Outcome::AlreadyRegistered,
        "the explicit launch is current"
    );
    set(format!("{NAME} -- /bin/echo\n"));
    assert!(
        matches!(setup(), Outcome::Failed(ref t) if t.contains("/bin/echo")),
        "another existing program is reported by setup"
    );
    let startup = ensure_registered_in(&m, false, launch.clone());
    assert_eq!(
        startup.iter().find(|(k, _)| k == "zeta").map(|(_, o)| o),
        Some(&Outcome::AlreadyRegistered),
        "start-up stays silent about it"
    );
    set(format!("{NAME} -- /nonexistent-seyal-dir/seyal-mcp\n"));
    assert!(matches!(setup(), Outcome::Failed(ref t) if t.contains("no longer exists")));
    // A kind with no registration form fails plainly instead of guessing one.
    m.kinds.insert(
        "without-mcp".into(),
        seyal_core::agents::manifest::KindManifest {
            command: vec!["/bin/false".into()],
            ..Default::default()
        },
    );
    assert!(matches!(
        register_in(&m, "without-mcp", true, None).0,
        Outcome::Failed(ref reason) if reason.contains("declares no MCP registration")
    ));
}

#[test]
fn desktop_registration_projection_uses_custom_kinds_and_rejects_missing_data() {
    use seyal_core::runtime::Runtime;

    let dir = common::root().join("projection-bin");
    std::fs::create_dir_all(&dir).unwrap();
    let fixture = |name: &str| {
        let fixture_dir = dir.join(name);
        std::fs::create_dir_all(&fixture_dir).unwrap();
        let state = fixture_dir.join("registered");
        let program = fixture_dir.join(name);
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\ncase \"$1\" in\n  servers) cat '{s}' 2>/dev/null; exit 0;;\n  attach) shift; echo \"$*\" >> '{s}'; exit 0;;\nesac\nexit 2\n",
                s = state.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        (program, state)
    };
    let (zeta_program, zeta_state) = fixture("zeta-agent");
    let (codex_program, codex_state) = fixture("codex-agent");

    let rt = Runtime::new();
    rt.call(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {
            "zeta": {
                "command": [zeta_program.to_string_lossy()],
                "mcp_list": ["servers"],
                "mcp_add": ["attach", "{name}", "--"],
            },
            "codex": {
                "command": [codex_program.to_string_lossy()],
                "mcp_list": ["servers"],
                "mcp_add": ["attach", "{name}", "--"],
            },
        }}).to_string()}),
    )
    .unwrap();
    let active = rt
        .call("agent.manifest", json!({"registration": true}))
        .unwrap()["registration"]
        .clone();
    let projection = json!({
        "version": active["version"],
        "kinds": {
            "zeta": active["kinds"]["zeta"],
            "codex": active["kinds"]["codex"],
        }
    });
    assert_eq!(
        projection["kinds"]["zeta"]["command"][0],
        zeta_program.to_string_lossy().as_ref()
    );
    assert_eq!(
        projection["kinds"]["codex"]["command"][0],
        codex_program.to_string_lossy().as_ref()
    );
    let outcomes = ensure_registered_from_projection(
        &projection,
        vec!["/bin/sh".into()],
        "/seyal-test-no-agent-commands",
    )
    .unwrap();
    assert_eq!(
        outcomes,
        vec![
            ("codex".into(), Outcome::Registered),
            ("zeta".into(), Outcome::Registered),
        ]
    );
    for state in [&codex_state, &zeta_state] {
        let registered = std::fs::read_to_string(state).unwrap();
        assert!(registered.contains(&format!("{} -- /bin/sh", seyal_client::channel::DIR)));
    }

    let unavailable = ensure_registered_from_projection(&json!({"kinds": {}}), vec![], "")
        .unwrap_err()
        .to_string();
    assert!(unavailable.contains("unavailable or invalid"));
    let missing_kinds = ensure_registered_from_projection(&json!({"version": 1}), vec![], "")
        .unwrap_err()
        .to_string();
    assert!(missing_kinds.contains("unavailable or invalid"));
    let before_codex = std::fs::read_to_string(&codex_state).unwrap();
    let before_zeta = std::fs::read_to_string(&zeta_state).unwrap();
    let mut unsupported = projection.clone();
    unsupported["version"] = json!(99);
    let invalid = ensure_registered_from_projection(&unsupported, vec!["/bin/sh".into()], "")
        .unwrap_err()
        .to_string();
    assert!(invalid.contains("invalid"));
    assert_eq!(std::fs::read_to_string(&codex_state).unwrap(), before_codex);
    assert_eq!(std::fs::read_to_string(&zeta_state).unwrap(), before_zeta);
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
            // The test binary sits in target/, which setup refuses by default.
            .env("SEYAL_MCP_ALLOW_BUILD_PATH", "1")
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

#[test]
fn setup_without_a_daemon_previews_the_configured_profile() {
    use std::process::Command;

    let root = common::root().join("offline-profile-setup");
    let home = root.join("home");
    let config = root.join("config");
    let state = root.join("state");
    // Test builds are a particular run channel: another channel's config directory is refused.
    let channel_config = config.join(seyal_client::channel::DIR);
    let profiles = channel_config.join("agents");
    std::fs::create_dir_all(&profiles).unwrap();
    std::fs::write(
        profiles.join("zeta.toml"),
        r#"id = "zeta"
version = "1"
engine = 1

[launch]
command = ["/usr/bin/touch"]

[mcp]
list = ["/usr/bin/touch", "list"]
register = ["/usr/bin/touch", "fictional-attach", "{launch...}"]
"#,
    )
    .unwrap();
    std::fs::create_dir_all(&state).unwrap();
    // A custom state directory is read only when this channel owns it.
    let marker = state.join(".seyal-channel");
    std::fs::write(&marker, seyal_client::channel::DIR).unwrap();
    std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o600)).unwrap();
    let saved = state.join("agent-profiles.json");
    let temp = state.join(".agent-profiles.json.tmp-999999999-preview");
    let corrupt = b"{this is not valid store json";
    std::fs::write(&saved, corrupt).unwrap();
    std::fs::write(&temp, b"temporary bytes").unwrap();
    let setup = |kind: &str| {
        Command::new(env!("CARGO_BIN_EXE_seyalctl"))
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &config)
            .env("XDG_STATE_HOME", root.join("xdg-state"))
            .env("SEYAL_CONFIG", channel_config.join("config.toml"))
            .env("SEYAL_STATE_DIR", &state)
            .env("SEYAL_SOCKET", root.join("no-daemon.sock"))
            .env("SEYAL_MCP_ALLOW_BUILD_PATH", "1")
            .env_remove("SEYAL_TOKEN")
            .env_remove("SEYAL_PANE_TOKEN")
            .args(["setup", kind, "--dry-run"])
            .output()
            .unwrap()
    };
    let output = setup("zeta");
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains("Registered  (/usr/bin/touch fictional-attach"),
        "{output:?}"
    );
    assert_eq!(std::fs::read(&saved).unwrap(), corrupt);
    assert_eq!(std::fs::read(&temp).unwrap(), b"temporary bytes");
    assert!(std::fs::read_dir(&state).unwrap().flatten().all(|entry| {
        !entry
            .file_name()
            .to_string_lossy()
            .starts_with("agent-profiles.json.corrupt-")
    }));

    let legacy_profile = r#"id = "alpha"
version = "1"
engine = 1

[launch]
command = ["/usr/bin/touch"]

[mcp]
list = ["/usr/bin/touch", "list"]
register = ["/usr/bin/touch", "legacy-attach", "{launch...}"]
"#;
    let legacy = serde_json::json!({
        "profiles": [{
            "id": "alpha",
            "sha256": "test-digest",
            "source": "test",
            "text": legacy_profile,
            "loaded_ms": 1
        }]
    });
    let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
    std::fs::write(&saved, &legacy_bytes).unwrap();
    let output = setup("alpha");
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains("Registered  (/usr/bin/touch legacy-attach"),
        "{output:?}"
    );
    assert_eq!(std::fs::read(&saved).unwrap(), legacy_bytes);
    assert_eq!(std::fs::read(&temp).unwrap(), b"temporary bytes");
    assert!(!state.join("agent-profiles.json.v0.bak").exists());

    let current_bytes = serde_json::to_vec(&serde_json::json!({
        "store_schema": 1,
        "saved_by": "test",
        "data": legacy,
    }))
    .unwrap();
    std::fs::write(&saved, &current_bytes).unwrap();
    let output = setup("alpha");
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("legacy-attach"));
    assert_eq!(std::fs::read(&saved).unwrap(), current_bytes);
    assert_eq!(std::fs::read(&temp).unwrap(), b"temporary bytes");
}

#[test]
fn desktop_registration_reads_the_active_manifest_and_honors_both_switches() {
    use seyal_core::{integrations::auto_register, runtime::Runtime};

    let rt = Runtime::new();
    let root = common::unique_dir("desktop-registration");
    let make_profile = |label: &str| {
        let executable = root.join(label);
        let marker = root.join(format!("{label}-registered"));
        common::write_program(
            &executable,
            format!(
                r#"#!/bin/sh
case "$1" in
  list-servers) if test -f '{marker}'; then /bin/cat '{marker}'; fi;;
  add-server) printf '%s -- %s\n' "$2" "$4" > '{marker}';;
  *) exit 2;;
esac
"#,
                marker = marker.display()
            ),
        );
        (
            json!({"command": [executable], "mcp_list": ["list-servers"],
                   "mcp_add": ["add-server", "{name}", "--"]}),
            marker,
        )
    };
    let (custom, custom_marker) = make_profile("custom-desktop");
    let (overridden, override_marker) = make_profile("overridden-desktop");
    let builtins = registrable(&Manifest::builtin());
    let mut kinds = serde_json::Map::new();
    // Suppress every other installed tool regardless of the machine running this test.
    for kind in &builtins {
        kinds.insert(
            kind.clone(),
            json!({"command": [root.join("not-installed")]}),
        );
    }
    let override_kind = &builtins[0];
    kinds.insert(override_kind.clone(), overridden);
    kinds.insert("custom-desktop".into(), custom);
    let manifest = json!({"version": 1, "kinds": kinds});
    rt.call("agent.manifest_load", json!({"json": manifest.to_string()}))
        .unwrap();

    let setting = |key: &str, value| {
        rt.call("settings.set", json!({"key": key, "value": value}))
            .unwrap();
    };
    for (auto, grant) in [(false, true), (true, false)] {
        setting("integrations.auto_register", auto);
        setting("mcp.grant", grant);
        let results = auto_register(vec!["/bin/sh".into()], |method, params| {
            assert_eq!(method, "settings.get", "registration is disabled");
            rt.call(method, params)
        })
        .unwrap();
        assert!(results.is_none());
        assert!(!custom_marker.exists());
        assert!(!override_marker.exists());
    }

    for unreadable in [
        Err(seyal_core::proto::ErrorBody::new(
            "unavailable",
            "cannot read settings",
        )),
        Ok(json!({"value": "yes"})),
    ] {
        assert!(
            auto_register(vec!["/bin/sh".into()], |method, _| {
                assert_eq!(method, "settings.get", "registration is disabled");
                unreadable.clone()
            })
            .unwrap()
            .is_none()
        );
    }

    setting("mcp.grant", true);
    setting("integrations.auto_register", true);
    let register = || {
        auto_register(vec!["/bin/sh".into()], |method, params| {
            rt.call(method, params)
        })
        .unwrap()
        .unwrap()
    };
    for (expected, results) in [
        (Outcome::Registered, register()),
        (Outcome::AlreadyRegistered, register()),
    ] {
        for kind in [override_kind.as_str(), "custom-desktop"] {
            assert_eq!(
                results
                    .iter()
                    .find(|(name, _)| name == kind)
                    .map(|(_, out)| out),
                Some(&expected),
                "{results:?}"
            );
        }
    }
    for path in [custom_marker, override_marker] {
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            format!("{} -- /bin/sh\n", seyal_client::channel::DIR)
        );
    }
}

const CAPABILITIES: [&str; 7] = [
    "resume",
    "mcp_list",
    "mcp_add",
    "mcp_remove",
    "hooks",
    "legacy_hooks",
    "transcript",
];

/// A stock kind's entry as an override written before the capability fields existed: everything
/// the entry had then, nothing of what came later.
fn old_override(kind: &str) -> serde_json::Value {
    let mut entry = serde_json::to_value(&Manifest::builtin().kinds[kind]).unwrap();
    for field in CAPABILITIES {
        entry.as_object_mut().unwrap().remove(field);
    }
    entry
}

#[test]
fn an_older_override_of_a_stock_kind_keeps_the_capabilities_it_never_named() {
    let stock = Manifest::builtin();
    let kind = "claude";
    let text = json!({"version": 1, "kinds": {kind: old_override(kind)}}).to_string();
    let mut store = Store::default();
    // Nothing it executes differs from what is active, so no approval is asked for it.
    assert!(store.exec_changes(&text).is_empty());
    store.load(&text, "inline", None).unwrap();
    let (got, want) = (&store.active.manifest.kinds[kind], &stock.kinds[kind]);
    assert!(!want.resume.is_empty() && want.hooks.is_some() && want.transcript.is_some());
    assert_eq!(got.resume, want.resume);
    assert_eq!(got.mcp_list, want.mcp_list);
    assert_eq!(got.mcp_add, want.mcp_add);
    assert_eq!(got.hooks, want.hooks);
    assert_eq!(got.legacy_hooks, want.legacy_hooks);
    assert_eq!(got.transcript, want.transcript);
    // Loading it again changes nothing either.
    store.load(&text, "inline", None).unwrap();
    assert_eq!(store.active.manifest.kinds[kind].hooks, want.hooks);
}

#[test]
fn a_capability_an_override_names_is_taken_as_written_even_when_emptied() {
    let stock = Manifest::builtin();
    let kind = "claude";
    let mut entry = old_override(kind);
    entry["resume"] = json!([]);
    entry["hooks"] = json!(null);
    let text = json!({"version": 1, "kinds": {kind: entry}}).to_string();
    let mut store = Store::default();
    // Removing a capability changes what the kind does: that still needs approval.
    assert_eq!(store.exec_changes(&text), [kind]);
    store.load(&text, "inline", None).unwrap();
    let got = &store.active.manifest.kinds[kind];
    assert!(got.resume.is_empty() && got.hooks.is_none());
    assert_eq!(got.transcript, stock.kinds[kind].transcript);
    assert_eq!(got.mcp_add, stock.kinds[kind].mcp_add);
    // A later entry that leaves them out keeps the removal.
    let text = json!({"version": 1, "kinds": {kind: old_override(kind)}}).to_string();
    store.load(&text, "inline", None).unwrap();
    assert!(store.active.manifest.kinds[kind].hooks.is_none());
}

#[test]
fn a_changed_command_in_an_older_override_still_needs_approval_and_custom_kinds_inherit_nothing() {
    let mut store = Store::default();
    let mut entry = old_override("claude");
    entry["command"] = json!(["other-claude"]);
    let text = json!({"version": 1, "kinds": {"claude": entry}}).to_string();
    assert_eq!(store.exec_changes(&text), ["claude"]);
    // A rule-only entry has no launch command: it cannot take the stock MCP registration.
    let rules = json!({"version": 1, "kinds": {"claude": {"rules": []}}}).to_string();
    store.load(&rules, "inline", None).unwrap();
    assert!(store.active.manifest.kinds["claude"].mcp_add.is_empty());
    assert!(store.active.manifest.kinds["claude"].hooks.is_some());
    // A kind that is not a stock one is taken whole, as before.
    let custom = json!({"version": 1, "kinds": {"zeta": {"command": ["zeta"]}}}).to_string();
    store.load(&custom, "inline", None).unwrap();
    assert!(store.active.manifest.kinds["zeta"].hooks.is_none());
}

/// Lines that offer the built-in kinds as a closed choice (`claude|codex`, "claude or codex"): a
/// contract, usage text or message telling a user that only those kinds exist.
fn closed_kind_choices(text: &str) -> usize {
    const FORMS: [&str; 4] = [
        "claude|codex",
        "codex|claude",
        "claude or codex",
        "codex or claude",
    ];
    text.lines()
        .filter(|l| {
            let l = l.to_ascii_lowercase();
            FORMS.iter().any(|f| l.contains(f))
        })
        .count()
}

#[test]
fn the_scanner_sees_a_closed_choice_of_kinds() {
    assert_eq!(
        closed_kind_choices(
            "\"{agent:claude|codex, confirm?}\"\n\"name the agent: Claude or Codex\"\nlet x = 1;"
        ),
        2
    );
    assert_eq!(closed_kind_choices("seyalctl hook install <kind>"), 0);
}

#[test]
fn no_contract_or_message_offers_only_the_built_in_kinds() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    walk(&src, &mut files);
    for f in files {
        let rel = f.strip_prefix(&src).unwrap().to_string_lossy().into_owned();
        let n = closed_kind_choices(&std::fs::read_to_string(&f).unwrap());
        assert_eq!(
            n, 0,
            "{rel} offers the built-in agent kinds as a closed choice on {n} lines; \
             take any manifest kind (`<kind>`) instead"
        );
    }
}

use seyal_core::agent::State;

fn read(store: &Store, kind: &str, screen: &str) -> (State, Option<String>) {
    let d = store.active.detect(kind, screen);
    (d.observed(), d.rule.map(|r| r.id))
}

#[test]
fn the_stock_generic_rules_read_screens_as_the_code_list_did() {
    let s = Store::default();
    let state = |screen: &str| read(&s, "zeta", screen).0;
    for screen in [
        "Do you want to proceed?\n 1. Yes",
        "Continue? (y/n)",
        "Overwrite [y/N]",
        "Enter your password:",
        "API Key:",
        "Please authenticate",
        "login: ",
        "Sign in to continue",
        "Choose theme: [1] Light [2] Dark",
        "Select language (press enter):",
        "Press any key to continue",
        "Verification code: ",
        "This command requires permission",
        "esc to interrupt\nDo you want to run this?",
    ] {
        assert_eq!(state(screen), State::Blocked, "{screen}");
    }
    for screen in [
        "✻ Thinking… (esc to interrupt)",
        "Working (3s)",
        "ctrl+c to interrupt",
        "thinking\n>",
    ] {
        assert_eq!(state(screen), State::Working, "{screen}");
    }
    for screen in ["> ", "  ❯  \n\n", "›", "output\n>\n\n"] {
        assert_eq!(state(screen), State::Idle, "{screen:?}");
    }
    let blank_tail = format!(">{}", "\n".repeat(30));
    for screen in ["", "$ ", "> some typed text", "ready", blank_tail.as_str()] {
        assert_eq!(state(screen), State::Unknown, "{screen:?}");
    }
    // Each recognised screen names its rule now, including the ones that used to be code.
    assert_eq!(
        read(&s, "zeta", "Password:").1.as_deref(),
        Some("password-colon")
    );
    assert_eq!(read(&s, "zeta", "> ").1.as_deref(), Some("prompt-mark"));
    // A screen that matched a stock rule before still matches the same one (same answer keys).
    assert_eq!(
        read(&s, "zeta", "Press Enter to confirm").1.as_deref(),
        Some("confirm")
    );
}

#[test]
fn an_older_generic_override_keeps_every_stock_rule_it_does_not_name() {
    let mut s = Store::default();
    let stock = s.active.manifest.kinds["generic"].rules.len();
    let text = json!({"version": 1, "kinds": {"generic": {"rules": [
        {"id": "hold", "state": "blocked", "contains": ["hold on"]}]}}})
    .to_string();
    assert!(
        s.weakened_blocking(&text).is_empty(),
        "adding a rule removes none"
    );
    s.load(&text, "inline", None).unwrap();
    assert_eq!(s.active.manifest.kinds["generic"].rules.len(), stock + 1);
    for (screen, want) in [
        ("hold on", State::Blocked),
        ("Password:", State::Blocked),
        ("> ", State::Idle),
        ("esc to interrupt", State::Working),
    ] {
        assert_eq!(read(&s, "zeta", screen).0, want, "{screen}");
    }
    s.load(&text, "inline", None).unwrap();
    assert_eq!(
        s.active.manifest.kinds["generic"].rules.len(),
        stock + 1,
        "idempotent"
    );
}

#[test]
fn a_generic_entry_replaces_and_drops_shared_rules_and_rollback_restores_them() {
    let mut s = Store::default();
    let text = json!({"version": 1, "kinds": {"generic": {
        "drop_rules": ["thinking"],
        "rules": [{"id": "prompt-mark", "state": "idle", "last_line": ["$", "λ"]}]}}})
    .to_string();
    s.load(&text, "inline", None).unwrap();
    assert_eq!(read(&s, "zeta", "> ").0, State::Unknown, "replaced by id");
    assert_eq!(read(&s, "zeta", "λ").0, State::Idle);
    assert_eq!(
        read(&s, "zeta", "thinking hard").0,
        State::Unknown,
        "dropped"
    );
    let all = json!({"version": 1, "kinds": {"generic": {"drop_rules": ["*"], "rules": [
        {"id": "only", "state": "working", "contains": ["busy"]}]}}})
    .to_string();
    assert!(
        s.weakened_blocking(&all)
            .iter()
            .any(|kind| kind == "generic")
    );
    s.load(&all, "inline", None).unwrap();
    assert_eq!(s.active.manifest.kinds["generic"].rules.len(), 1);
    assert_eq!(read(&s, "zeta", "Password:").0, State::Unknown);
    s.rollback().unwrap();
    s.rollback().unwrap();
    assert_eq!(read(&s, "zeta", "Password:").0, State::Blocked);
    assert_eq!(read(&s, "zeta", "> ").0, State::Idle);
}

#[test]
fn a_kind_replaces_or_drops_generic_rules_for_itself_only() {
    let mut s = Store::default();
    let text = json!({"version": 1, "kinds": {
        "zeta": {"rules": [{"id": "approve", "state": "idle", "contains": ["approve? all"]}]},
        "eta": {"drop_rules": ["*"],
                "rules": [{"id": "ready", "state": "idle", "last_line": ["eta>"]}]}
    }})
    .to_string();
    assert_eq!(s.weakened_blocking(&text), ["eta", "zeta"]);
    assert!(
        s.exec_changes(&text).is_empty(),
        "screen rules are not a launch change"
    );
    s.load(&text, "inline", None).unwrap();
    let screen = "approve? all\n>";
    assert_eq!(
        read(&s, "zeta", screen),
        (State::Idle, Some("approve".into()))
    );
    assert_eq!(
        read(&s, "other", screen).0,
        State::Blocked,
        "other kinds keep the shared rule"
    );
    assert_eq!(
        read(&s, "eta", "Password:\neta>").0,
        State::Idle,
        "eta reads only its own rules"
    );
    assert_eq!(read(&s, "eta", "> ").0, State::Unknown);
}

#[test]
fn last_line_and_drop_rules_are_bounded() {
    let bad = |rule: serde_json::Value| {
        let m: Manifest =
            serde_json::from_value(json!({"version": 1, "kinds": {"zeta": {"rules": [rule]}}}))
                .unwrap();
        m.validate().is_err()
    };
    assert!(bad(json!({"id": "x", "state": "idle"})));
    assert!(bad(
        json!({"id": "x", "state": "idle", "last_line": [" > "]})
    ));
    assert!(bad(json!({"id": "x", "state": "idle", "last_line": [""]})));
    assert!(bad(
        json!({"id": "x", "state": "idle", "last_line": vec![">"; 9]})
    ));
    assert!(!bad(
        json!({"id": "x", "state": "idle", "last_line": [">"]})
    ));
    let drops: Manifest = serde_json::from_value(
        json!({"version": 1, "kinds": {"zeta": {"drop_rules": vec!["x"; 65]}}}),
    )
    .unwrap();
    assert!(drops.validate().is_err());
    Manifest::builtin().validate().unwrap();
    assert_eq!(
        Manifest::builtin().kinds["generic"].rules.len(),
        49,
        "room is left for shared rules"
    );
}

#[test]
fn only_an_approver_can_stop_a_prompt_reading_as_blocked() {
    use seyal_core::access::{Caller, with_caller};
    let rt = seyal_core::runtime::Runtime::new();
    let mut token = Caller::full();
    token.scopes.retain(|s| s != "approve" && s != "admin");
    let load = |who: Caller, m: serde_json::Value| {
        with_caller(Some(who), || {
            rt.call("agent.manifest_load", json!({"json": m.to_string()}))
        })
    };
    load(
        token.clone(),
        json!({"version": 1, "kinds": {"generic": {"rules": [
        {"id": "hold", "state": "blocked", "contains": ["hold on"]}]}}}),
    )
    .unwrap();
    let drop = json!({"version": 1, "kinds": {"generic": {"drop_rules": ["password-colon"]}}});
    assert_eq!(
        load(token.clone(), drop.clone()).unwrap_err().code,
        "denied"
    );
    let narrow = json!({"version": 1, "kinds": {"zeta": {"drop_rules": ["approve"]}}});
    assert_eq!(load(token, narrow).unwrap_err().code, "denied");
    load(Caller::full(), drop).unwrap();
}

/// Screen markers are manifest data: no shipped source outside the built-in rules spells one.
#[test]
fn screen_markers_live_only_in_the_built_in_rules() {
    const MARKERS: [&str; 5] = [
        "\"esc to interrupt\"",
        "\"(y/n)\"",
        "\"password:\"",
        "\"choose theme\"",
        "\"❯\"",
    ];
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    walk(&src, &mut files);
    for f in files {
        let rel = f.strip_prefix(&src).unwrap().to_string_lossy().into_owned();
        if rel.ends_with("tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        let shipped = text.split("#[cfg(test)]").next().unwrap_or("");
        for m in MARKERS {
            assert!(
                !shipped.contains(m),
                "{rel} spells the screen marker {m}; put it in the generic manifest rules"
            );
        }
    }
}

#[test]
fn existing_generic_rule_budgets_and_manual_approval_take_precedence() {
    for count in [18, 64] {
        let mut store = Store::default();
        let mut rules =
            vec![json!({"id":"manual", "state":"blocked", "contains":["approve by hand"]})];
        rules.extend((1..count).map(|n| {
            json!({"id":format!("custom-{n}"),
            "state":"working", "contains":[format!("custom work {n}")]})
        }));
        let text = json!({"version":1, "kinds":{"generic":{"rules":rules}}}).to_string();
        store.load(&text, "inline", None).unwrap();
        let outcome = store.active.detect("generic", "Approve by hand");
        let rule = outcome.rule.unwrap();
        assert_eq!(rule.id, "manual");
        assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
        assert_eq!(store.active.detect("generic", "> ").observed(), State::Idle);
    }
}

#[test]
fn a_desktop_path_finds_and_registers_a_login_shell_agent() {
    const CHILD: &str = "SEYAL_TEST_DESKTOP_DISCOVERY";
    const TOOL: &str = "seyal-fixture-discovery-agent";
    if std::env::var_os(CHILD).is_none() {
        let home_bin = common::root().join("login-bin");
        std::fs::create_dir_all(&home_bin).unwrap();
        let file = |p: &Path, contents: &str| {
            std::fs::write(p, contents).unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let login = home_bin.join("login");
        file(
            &login,
            &format!(
                "#!/bin/sh\nprintf 'probe\\n' >> '{bin}/probes'\n\
                 for arg do\n  if test \"$arg\" = -i; then export PATH='{bin}':\"$PATH\"; fi\n  script=$arg\ndone\n\
                 exec /bin/sh -c \"$script\"\n",
                bin = home_bin.display()
            ),
        );
        file(
            &home_bin.join("seyal-fixture-agent-interpreter"),
            "#!/bin/sh\nexec /bin/sh \"$@\"\n",
        );
        file(
            &home_bin.join(TOOL),
            "#!/usr/bin/env seyal-fixture-agent-interpreter\ncase \"$1\" in\n             --version) echo fixture-agent-1 >&2;;\n             --help) echo 'Fixture agent help with a documented --model option' >&2;;\n             servers) if test -f \"$HOME/registered-agent\"; then /bin/cat \"$HOME/registered-agent\"; fi;;\n             attach) printf '%s\\n' \"$2: $4\" > \"$HOME/registered-agent\";;\n             detach) /bin/rm \"$HOME/registered-agent\";;\n             *) printf 'fixture agent started\\n'; exec /bin/sleep 30;;\n             esac\n",
        );
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "a_desktop_path_finds_and_registers_a_login_shell_agent",
            ])
            .env(CHILD, &home_bin)
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("SHELL", &login)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }

    let rt = seyal_core::runtime::Runtime::new();
    let call = |name, params| {
        rt.call(name, params)
            .unwrap_or_else(|err| panic!("{name}: {}", err.message))
    };
    let fixture = json!({"version": 1, "kinds": {"zeta": {
        "command": [TOOL],
        "mcp_list": ["servers"],
        "mcp_add": ["attach", "{name}", "--"],
        "mcp_remove": ["detach", "{name}"],
        "models": ["small"], "model_args": ["--model", "{}"],
    }}});
    call("agent.manifest_load", json!({"json": fixture.to_string()}));

    let home_bin = std::path::PathBuf::from(std::env::var_os(CHILD).unwrap());
    let mut reader = seyal_core::access::Caller::full();
    reader.scopes = vec!["read".into()];
    let read_inventory = || {
        seyal_core::access::with_caller(Some(reader.clone()), || {
            call("integration.inventory", json!({}))
        })
    };
    let read_presets = seyal_core::access::with_caller(Some(reader.clone()), || {
        call("agent.presets", json!({"verify": true}))
    });
    assert!(
        read_presets
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "zeta" && row["installed"] == false)
    );
    let cold = read_inventory();
    assert!(
        cold["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "zeta" && row["installed"] == false)
    );
    assert!(
        !home_bin.join("probes").exists(),
        "read scope ran the shell"
    );

    let inventory = call("integration.inventory", json!({"versions": true}));
    let row = inventory["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "zeta")
        .unwrap();
    assert_eq!(row["path"], json!(home_bin.join(TOOL)));
    assert_eq!(row["version"], "fixture-agent-1");
    let warm = read_inventory();
    assert!(
        warm["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "zeta" && row["installed"] == true)
    );

    let presets = call("agent.presets", json!({"verify": true}));
    let preset = presets
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "zeta")
        .unwrap();
    assert_eq!(preset["installed"], true);
    assert_eq!(preset["options"]["model"]["supported"], true);

    let manifest: Manifest = serde_json::from_value(fixture).unwrap();
    let register = || ensure_registered_in(&manifest, false, Some(vec!["/bin/sh".into()]));
    assert_eq!(register(), vec![("zeta".into(), Outcome::Registered)]);
    assert_eq!(
        register(),
        vec![("zeta".into(), Outcome::AlreadyRegistered)]
    );
    let (removed, _) = seyal_core::integrations::unregister_in(&manifest, "zeta", true, false);
    assert_eq!(removed, seyal_core::integrations::Removal::Removed);

    let anchor = call("pane.new", json!({"argv": ["/bin/sleep", "30"]}));
    let reply = seyal_core::mcp::handle(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "seyal_agent_start", "arguments": {
                "kind": "zeta", "name": "fixture-agent", "placement": "split", "anchor": anchor["pane"]
            }}
        }),
        &mut |name, params| rt.call(name, params).map_err(|err| err.message),
    ).unwrap();
    assert_ne!(reply["result"]["isError"], true, "{reply}");
    let agent = call("agent.get", json!({"agent": "fixture-agent"}));
    assert!(agent["pane"].is_string(), "{agent}");
    assert_ne!(agent["pane"], anchor["pane"]);
    call(
        "agent.close",
        json!({"agent": "fixture-agent", "confirm": true}),
    );
    call(
        "pane.terminate",
        json!({"pane": anchor["pane"], "confirm": true}),
    );
}

#[test]
fn recorded_mcp_listings_make_registration_idempotent() {
    const NAME: &str = seyal_client::channel::DIR;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agents");
    let mut manifest = Manifest::builtin();
    for (kind, file, probe) in [
        ("amp", "mcp-local.txt", "fixture-probe"),
        ("bob", "mcp-local.txt", "fixture-probe"),
        ("antigravity", "1.6.6-mcp.txt", "antigravity-evidence"),
        ("claude", "mcp-list.txt", "fixture-probe"),
        ("codex", "mcp-list.txt", "fixture-probe"),
        ("copilot", "1.0.129-mcp-list.txt", "seyal-dev"),
        ("droid", "mcp-local.txt", "fixture-probe"),
        ("gemini", "mcp.txt", "fixture"),
        ("opencode", "2.5.1-mcp-list.txt", "seyal-dev"),
        ("pi", "mcp.txt", "fixture"),
    ] {
        let recorded = std::fs::read_to_string(fixtures.join(kind).join(file)).unwrap();
        let listing = if let Some((_, rest)) = recorded.split_once(&format!("% {kind} mcp list\n"))
        {
            rest.split_once("exit=0").unwrap().0
        } else if let Some((_, rest)) = recorded.split_once("add exit 0\n") {
            rest.split_once("list exit 0").unwrap().0
        } else {
            &recorded
        };
        let render = |name: &str| {
            listing
                .replace("/fixture/bin/mcp-stub", "/bin/sh")
                .replace("python3 mcp-probe.py", "/bin/sh")
                .replace("/usr/bin/true", "/bin/sh")
                .replace(probe, name)
        };
        let dir = common::unique_dir(&format!("mcp-listing-{kind}"));
        let program = dir.join("cli");
        let recipe = manifest.kinds.get_mut(kind).unwrap();
        let list = recipe.mcp_list.join(" ");
        let add = recipe.mcp_add.join(" ").replace("{name}", NAME);
        let write_config = if let Some(seyal_core::agents::manifest::McpOwnership::UserConfig {
            home_override,
            home_directory,
            file,
            servers,
        }) = &mut recipe.mcp_ownership
        {
            // Keep the recorded config shape and location under the isolated test HOME.
            // An inherited CLI-specific HOME must never redirect the verification.
            *home_override = "SEYAL_TEST_UNUSED_MCP_HOME".into();
            assert!(std::env::var_os(home_override.as_str()).is_none());
            let config_dir = common::root().join("h").join(home_directory);
            std::fs::create_dir_all(&config_dir).unwrap();
            std::fs::write(
                dir.join("config"),
                json!({(servers.as_str()): {NAME: {"command": "/bin/sh", "args": []}}}).to_string(),
            )
            .unwrap();
            format!(
                "cp config '{}' || exit 8; ",
                config_dir.join(file).display()
            )
        } else {
            String::new()
        };
        std::fs::write(dir.join("recorded"), render(NAME)).unwrap();
        // A different registration exists before setup, and the same name preceded by a word
        // is unrelated descriptive output. Neither should suppress the actual add.
        std::fs::write(
            dir.join("before"),
            format!(
                "{}\nStatus {NAME} connected\n",
                render(&format!("{NAME}-other"))
            ),
        )
        .unwrap();
        std::fs::write(&program, format!(
            "#!/bin/sh\ncd -- '{dir}' || exit 9\ncase \"$*\" in\n  '{list}') if [ -f added ]; then cat recorded; else cat before; fi;;\n  '{add} /bin/sh') {write_config}echo once >> added;;\n  *) exit 2;;\nesac\n",
            dir = dir.display(),
        )).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        recipe.command = vec![program.to_str().unwrap().into()];
        let register = || register_in(&manifest, kind, false, Some(vec!["/bin/sh".into()])).0;
        assert_eq!(register(), Outcome::Registered, "{kind}");
        assert_eq!(register(), Outcome::AlreadyRegistered, "{kind}");
        assert_eq!(
            std::fs::read_to_string(dir.join("added")).unwrap(),
            "once\n",
            "{kind}"
        );
    }
}
