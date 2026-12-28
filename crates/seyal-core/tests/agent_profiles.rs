//! Agent profiles as data (AGT-052, ADR-0006): the bundled TOML profiles are the built-in
//! registry, a profile file adds or overrides a kind with no Rust change, and what a person loads
//! survives a restart.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    agents::{
        manifest::{GENERIC, Manifest, Store},
        profile,
    },
    runtime::Runtime,
};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(40));
    }
}

fn state_file(name: &str) -> PathBuf {
    let dir = common::unique_dir(name);
    dir.join("terminal-runtime.json")
}

fn presets(r: &Arc<Runtime>) -> Vec<Value> {
    ok(r, "agent.presets", json!({"verify": false}))
        .as_array()
        .unwrap()
        .clone()
}

fn has_kind(r: &Arc<Runtime>, kind: &str) -> bool {
    presets(r).iter().any(|k| k["kind"] == kind)
}

/// A small profile for a made-up kind that launches `program`.
fn profile_for(id: &str, program: &Path, hooks_dir: &str) -> String {
    format!(
        r#"id = "{id}"
version = "2026.12.23.1"
engine = 1
display = "Made-up {id}"

[detect]
process_names = ["{id}-agent"]
identify = ["{id} agent"]

[launch]
command = ["{p}"]
resume = ["{p}", "--resume", "{{session}}"]
model_args = ["--model", "{{value}}"]
models = ["m1"]
default_permission = "careful"

[[launch.permissions]]
name = "careful"
args = ["--careful"]
weakens = false

[[launch.permissions]]
name = "open"
args = ["--open"]
weakens = true

[capabilities]
queue = false

[integration]
mechanism = "json-hooks"

[integration.hooks]
settings = ["{hooks_dir}", "hooks.json"]

[[integration.hooks.events]]
event = "Begin"
report = "working"

[[integration.hooks.events]]
event = "Done"
report = "hook"

[[integration.hooks.rules]]
event = "Done"
out = {{ state = "idle" }}
"#,
        p = program.display()
    )
}

/// A manifest as the consumers read it: JSON, without the profile bookkeeping.
fn flat(m: &Manifest) -> Value {
    let mut v = serde_json::to_value(m).unwrap();
    for kind in v["kinds"].as_object_mut().unwrap().values_mut() {
        kind.as_object_mut().unwrap().remove("profile");
    }
    v
}

/// Bundled profiles retain the recorded manifest fields, plus the explicit Bob additions in the
/// fixture. The fixture was refreshed from `flat(&profile::bundled())`; only Bob was intentionally
/// changed for this qualification.
#[test]
fn bundled_profiles_equal_the_recorded_builtin_manifest() {
    let golden: Value =
        serde_json::from_str(include_str!("fixtures/agents/builtin-manifest.json")).unwrap();
    let got = flat(&profile::bundled());
    for (kind, want) in golden["kinds"].as_object().unwrap() {
        assert_eq!(&got["kinds"][kind], want, "kind {kind}");
    }
    assert_eq!(
        got["kinds"].as_object().unwrap().len(),
        golden["kinds"].as_object().unwrap().len(),
        "same set of kinds"
    );
    assert_eq!(got["wrappers"], golden["wrappers"]);
    assert_eq!(got["version"], golden["version"]);
    assert!(got["kinds"][GENERIC]["rules"].as_array().unwrap().len() > 40);
}

#[test]
fn bob_profile_contains_only_documented_launch_acp_and_hook_facts() {
    let manifest = profile::bundled();
    let bob = manifest.kinds.get("bob").expect("bundled Bob profile");
    assert_eq!(bob.process_names, ["bob"]);
    assert!(bob.identify.is_empty(), "no recorded screen fixture");
    assert!(bob.rules.is_empty(), "no recorded TUI state fixture");
    assert!(manifest.interpreters.contains(&"node".to_string()));
    assert_eq!(bob.command, ["bob", "chat"]);
    // The profile parser keeps `{session}` as the final runtime argument, so the manifest stores
    // the argv prefix and appends the provider task ID when it launches.
    assert_eq!(bob.resume, ["bob", "chat", "--resume"]);
    assert!(
        !bob.hide_presets,
        "the shipped launch-only profile is discoverable"
    );
    assert!(bob.permissions.is_empty(), "never select Bob permissions");

    let profile = bob.profile.as_ref().expect("profile provenance");
    let acp = profile.acp.as_ref().expect("documented ACP command");
    assert_eq!(acp.command, ["bob", "acp"]);
    assert!(
        acp.takeover.is_none(),
        "ACP task identity is not correlated"
    );
    assert!(acp.permissions.is_empty(), "do not set ACP permissions");

    let integration = profile
        .integration
        .as_ref()
        .expect("documented hook mappings");
    let documented_events: Vec<_> = integration["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["event"].as_str().unwrap(), e["report"].as_str().unwrap()))
        .collect();
    assert_eq!(
        documented_events,
        [
            ("SessionStart", "session"),
            ("UserPromptSubmit", "working"),
            ("PreToolUse", "tool_start"),
            ("PostToolUse", "tool_end"),
            ("PreCompact", "compaction"),
            ("PostCompact", "compaction"),
            ("Stop", "turn_end"),
            ("SessionEnd", "session_end"),
        ]
    );
    assert_eq!(integration["fields"]["file"], json!(["tool_input.path"]));
    assert_eq!(
        integration["fields"]["reply"],
        json!(["last_assistant_message"])
    );

    let hooks = bob.hooks.as_ref().expect("global lifecycle hooks");
    assert_eq!(hooks.settings, [".bob", "settings", "settings.json"]);
    let events: Vec<_> = hooks
        .events
        .iter()
        .map(|e| (e.event.as_str(), e.report.as_str()))
        .collect();
    assert_eq!(
        events,
        [
            ("SessionStart", "hook"),
            ("UserPromptSubmit", "working"),
            ("PreToolUse", "hook"),
            ("PostToolUse", "hook"),
            ("PreCompact", "hook"),
            ("PostCompact", "hook"),
            ("Stop", "hook"),
            ("SessionEnd", "hook"),
        ]
    );
    assert_eq!(hooks.rules.len(), 2);
    assert_eq!(hooks.rules[0].event, "PostToolUse");
    assert_eq!(hooks.rules[1].event, "Stop");
}

// ------------------------------------------------------------------ schema errors

fn minimal(extra: &str) -> String {
    format!("id = \"eta\"\nversion = \"1\"\nengine = 1\n{extra}")
}

#[test]
fn unknown_keys_and_bad_values_are_typed_errors_naming_the_key_and_line() {
    use profile::ProfileError as E;
    let unknown = |text: String| match profile::parse(&text) {
        Err(E::UnknownKey { path, line, .. }) => (path, line),
        Err(other) => panic!("expected an unknown-key error, got {other}"),
        Ok(_) => panic!("accepted:\n{text}"),
    };
    assert_eq!(unknown(minimal("colour = 1\n")), ("colour".into(), 4));
    assert_eq!(
        unknown(minimal("[detect]\nprocess_name = [\"x\"]\n")),
        ("detect.process_name".into(), 5)
    );
    assert_eq!(
        unknown(minimal(
            "[[launch.permissions]]\nname = \"a\"\nweaken = true\n"
        )),
        ("launch.permissions[0].weaken".into(), 6)
    );
    // Keys the engine cannot honour yet are refused, not ignored.
    assert_eq!(
        unknown(minimal(
            "[[detect.rules]]\nid = \"a\"\nstate = \"idle\"\nregion = \"bottom_lines(8)\"\n"
        ))
        .0,
        "detect.rules[0].region"
    );
    let msg = profile::parse(&minimal("[detect]\nproces = 1\n"))
        .err()
        .unwrap()
        .to_string();
    assert!(
        msg.contains("line 5") && msg.contains("detect.proces"),
        "{msg}"
    );
    assert!(
        msg.contains("process_names"),
        "names what is allowed: {msg}"
    );

    let invalid = |text: String| match profile::parse(&text) {
        Err(E::Invalid { field, .. }) => field,
        Err(other) => panic!("expected an invalid-value error, got {other}"),
        Ok(_) => panic!("accepted:\n{text}"),
    };
    assert_eq!(
        invalid("id = \"Bad Id\"\nversion = \"1\"\nengine = 1\n".into()),
        "id"
    );
    assert_eq!(
        invalid(minimal(
            "[launch]\ncommand = [\"eta\"]\nresume = [\"eta\", \"--resume\"]\n"
        )),
        "launch.resume"
    );
    assert_eq!(
        invalid(minimal("[mcp]\nregister = [\"x\", \"mcp\"]\n")),
        "mcp.register"
    );
    assert_eq!(
        invalid(minimal("[integration]\nmechanism = \"shell\"\n")),
        "integration.mechanism"
    );
    assert_eq!(
        invalid(minimal("[capabilities]\nreply = \"telepathy\"\n")),
        "capabilities.reply"
    );
    assert_eq!(
        invalid(minimal("[drivers.acp]\ncommand = []\n")),
        "drivers.acp"
    );
    assert_eq!(
        invalid(minimal(
            "[drivers.acp]\ncommand = [\"eta\", \"acp\"]\ntakeover = [\"eta\", \"--resume\"]\n"
        )),
        "drivers.acp"
    );
    assert!(matches!(
        profile::parse("id = \"eta\"\nversion = \"1\"\nengine = 2\n"),
        Err(E::Engine { need: 2 })
    ));
    assert!(matches!(
        profile::parse(&"#".repeat(profile::MAX_FILE + 1)),
        Err(E::TooLarge { .. })
    ));
    assert!(matches!(profile::parse("id = ["), Err(E::Syntax(_))));
    // Stored for later slices, accepted today.
    profile::parse(&minimal(
        "aliases = [\"eta-cli\"]\n[drivers.acp]\ncommand = [\"eta\", \"acp\"]\nmeta = { mode = \"{mode}\" }\n\
         [instructions]\nmechanism = \"skill_dir\"\npath = [\".eta\", \"skills\", \"seyal\"]\n",
    ))
    .unwrap();
}

// ------------------------------------------------------------------ persistence

#[test]
fn a_profile_loaded_through_the_action_survives_a_restart() {
    let file = state_file("profiles-restart");
    let program = Path::new("/nonexistent/theta-agent");
    let r = Runtime::with_state(Some(file.clone()));
    assert!(!has_kind(&r, "theta"));
    let loaded = ok(
        &r,
        "agent.manifest_load",
        json!({"json": profile_for("theta", program, ".theta-test")}),
    );
    assert!(
        loaded["kinds"]
            .as_array()
            .unwrap()
            .contains(&json!("theta"))
    );
    assert!(has_kind(&r, "theta"));
    let saved = file.with_file_name("agent-profiles.json");
    let mode = std::fs::metadata(&saved).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "owner-only store");
    let envelope: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(envelope["store_schema"], 1);
    drop(r);

    // A new daemon on the same state directory has the kind with no further action.
    let again = Runtime::with_state(Some(file.clone()));
    assert!(has_kind(&again, "theta"), "the loaded profile came back");
    let info = ok(&again, "agent.manifest", json!({}));
    assert_eq!(info["saved_profiles"], 1);

    // Rolling a load back forgets it for the next start too.
    ok(
        &again,
        "agent.manifest_load",
        json!({"json": profile_for("lambda", program, ".lambda-test")}),
    );
    assert!(has_kind(&again, "lambda"));
    ok(&again, "agent.manifest_rollback", json!({}));
    assert!(!has_kind(&again, "lambda"));
    drop(again);
    let third = Runtime::with_state(Some(file));
    assert!(has_kind(&third, "theta") && !has_kind(&third, "lambda"));
}

#[test]
fn a_corrupt_or_newer_store_never_blocks_startup() {
    // Corrupt: set aside, the daemon starts with the bundled profiles and writes a fresh file.
    let file = state_file("profiles-corrupt");
    let saved = file.with_file_name("agent-profiles.json");
    std::fs::write(&saved, "{ not json").unwrap();
    let r = Runtime::with_state(Some(file.clone()));
    assert!(has_kind(&r, "claude"));
    let aside = std::fs::read_dir(saved.parent().unwrap())
        .unwrap()
        .flatten()
        .any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("agent-profiles.json.corrupt")
        });
    assert!(aside, "the unreadable file was set aside, not deleted");

    // Newer schema: never read, never overwritten; this run keeps the load in memory only.
    let file = state_file("profiles-newer");
    let saved = file.with_file_name("agent-profiles.json");
    let newer = r#"{"store_schema":99,"saved_by":"future","data":{"profiles":[]}}"#;
    std::fs::write(&saved, newer).unwrap();
    let r = Runtime::with_state(Some(file));
    assert!(has_kind(&r, "claude"));
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": profile_for("iota", Path::new("/nonexistent/iota"), ".iota-test")}),
    );
    assert!(has_kind(&r, "iota"), "usable for this run");
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), newer);
}

#[test]
fn config_directory_profiles_override_per_kind_and_bad_files_are_reported() {
    let dir = common::unique_dir("profiles-config");
    let good = profile_for("kappa", Path::new("/nonexistent/kappa"), ".kappa-test");
    std::fs::write(dir.join("kappa.toml"), &good).unwrap();
    // The file name must match the id; unknown keys and symlinks are refused with the reason.
    std::fs::write(dir.join("other.toml"), &good).unwrap();
    std::fs::write(
        dir.join("bad.toml"),
        "id = \"bad\"\nversion = \"1\"\nengine = 1\nwat = 1\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(dir.join("kappa.toml"), dir.join("link.toml")).unwrap();
    // A partial override of a built-in kind keeps what it does not name (hooks, resume, MCP).
    let stock = Manifest::builtin();
    let first = stock
        .kinds
        .iter()
        .find(|(_, k)| k.hooks.is_some())
        .unwrap()
        .0;
    std::fs::write(
        dir.join(format!("{first}.toml")),
        format!(
            "id = \"{first}\"\nversion = \"9\"\nengine = 1\ndisplay = \"Mine\"\n[launch]\ncommand = [\"/opt/mine\"]\n"
        ),
    )
    .unwrap();
    let store = Store::with_overrides(None, Some(&dir));
    let m = &store.active.manifest;
    assert_eq!(m.kinds["kappa"].command, ["/nonexistent/kappa"]);
    assert_eq!(m.kinds[first].command, ["/opt/mine"]);
    assert_eq!(
        m.kinds[first].hooks, stock.kinds[first].hooks,
        "unnamed sections are kept"
    );
    assert_eq!(m.kinds[first].resume, stock.kinds[first].resume);
    assert_eq!(
        m.kinds[first].profile.as_ref().unwrap().display.as_deref(),
        Some("Mine")
    );
    assert!(!m.kinds.contains_key("other") && !m.kinds.contains_key("bad"));
    let all = store.problems.join("\n");
    assert!(
        all.contains("other.toml") && all.contains("must match the id"),
        "{all}"
    );
    assert!(
        all.contains("bad.toml") && all.contains("unknown key `wat`"),
        "{all}"
    );
    assert!(
        all.contains("link.toml") && all.contains("not a regular file"),
        "{all}"
    );
    assert!(
        store.history.is_empty(),
        "startup loads are not rollback steps"
    );
}

// ------------------------------------------------------------------ a made-up kind, no Rust

fn script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// `zeta` exists only as `<config>/agents/zeta.toml` and a stand-in executable: it is listed,
/// launched with its presets and its resume form, detected by process name, reports state through
/// a declared hook, previews MCP registration and accepts delegation and handover.
#[test]
fn a_made_up_kind_works_end_to_end_from_a_profile_file_alone() {
    let work = common::unique_dir("zeta-profile");
    let argv_log = work.join("argv");
    let stand_in = work.join("zeta-stand-in");
    let registration = work.join("registration");
    script(
        &stand_in,
        &format!(
            r#"#!/bin/sh
case "$1" in
    servers) exit 0 ;;
    attach) touch '{}'; exit 0 ;;
esac
printf 'argv:%s\n' "$*" >> '{}'
printf 'zeta agent ready\n> '
while IFS= read -r line; do
    printf 'got: %s\n> ' "$line"
done
"#,
            registration.display(),
            argv_log.display()
        ),
    );
    // The process-name match needs a process that really has that name.
    let named = work.join("zeta-agent");
    std::os::unix::fs::symlink("/bin/sh", &named).unwrap();

    let hooks_dir = format!(".zeta-e2e-{}", std::process::id());
    let config = seyal_core::userconfig::path().expect("test config path");
    let agents = config.parent().unwrap().join("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(
        agents.join("zeta.toml"),
        format!(
            r#"{}
[mcp]
register = ["{program}", "attach", "{{name}}", "--", "{{launch...}}"]
list = ["{program}", "servers"]
"#,
            profile_for("zeta", &stand_in, &hooks_dir),
            program = stand_in.display()
        ),
    )
    .unwrap();
    let r = Runtime::try_with_state(Some(state_file("zeta-profile"))).unwrap();

    // Listed: presets carry its models and permissions, inventory knows it resumes.
    let zeta = presets(&r)
        .into_iter()
        .find(|k| k["kind"] == "zeta")
        .expect("zeta is offered as a preset");
    assert_eq!(zeta["models"], json!(["m1"]), "{zeta}");
    assert_eq!(zeta["permissions"].as_array().unwrap().len(), 2, "{zeta}");
    let inv = ok(&r, "integration.inventory", json!({}));
    let row = inv["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["kind"] == "zeta")
        .unwrap();
    assert_eq!(row["resume"], true);

    // The configured default, an explicit preset, and a resume are three distinct launches.
    let preset = ok(
        &r,
        "agent.start_preset",
        json!({"name": "z1", "kind": "zeta", "model": "m1", "permission": "open", "confirm_weaken": true, "placement": "tab"}),
    );
    ok(
        &r,
        "agent.start",
        json!({"name": "z2", "kind": "zeta", "resume": "abc-123"}),
    );
    ok(
        &r,
        "agent.start",
        json!({"name":"z4","kind":"zeta","placement":"tab"}),
    );
    let seen = until("stand-in recorded all launch arguments", || {
        let t = std::fs::read_to_string(&argv_log).unwrap_or_default();
        (t.lines().count() >= 3).then_some(t)
    });
    assert!(
        seen.lines().any(|l| l == "argv:--model m1 --open"),
        "{seen}"
    );
    assert!(seen.lines().any(|l| l == "argv:--resume abc-123"), "{seen}");
    assert!(seen.lines().any(|l| l == "argv:"), "{seen}");
    let screen = until("first screen", || {
        let t = ok(&r, "agent.read", json!({"agent": "z1", "redact": false}));
        let t = t["text"].as_str().unwrap_or("").to_string();
        t.contains("zeta agent ready").then_some(t)
    });
    assert!(screen.contains("zeta agent ready"));

    // Detected by process name through the profile's detect.process_names.
    ok(
        &r,
        "agent.start",
        json!({"name": "z3", "kind": "zeta", "argv": [named, "-c", "read -r line"]}),
    );
    let found = until("process visible", || {
        let v = ok(&r, "agent.discover", json!({"agent": "z3"}));
        (v["classification"] != "unknown").then_some(v)
    });
    assert_eq!(found["classification"], "process_name_only");

    // The declared mechanism produces a hook install plan; a dry run writes nothing.
    let plan = ok(&r, "hooks.install", json!({"agent": "zeta"}));
    assert_eq!(
        (&plan["would_change"], &plan["applied"]),
        (&json!(true), &json!(false)),
        "{plan}"
    );
    let target = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join(&hooks_dir)
        .join("hooks.json");
    assert!(!target.exists(), "a dry run writes nothing");
    assert!(
        plan["changes"].as_array().is_some_and(|c| !c.is_empty()),
        "{plan}"
    );

    let guide = ok(&r, "agent.guide", json!({"kind":"zeta"}));
    let command = guide["mcp"]["command"]
        .as_array()
        .expect("MCP registration preview");
    assert_eq!(command[0], json!(stand_in));
    assert_eq!(command[1], "attach");
    assert_eq!(command[2], seyal_client::channel::DIR);
    assert_eq!(command[3], "--");
    assert!(
        !registration.exists(),
        "the preview never runs the registration"
    );

    let delegated = ok(
        &r,
        "agent.delegate",
        json!({"parent":"z4","name":"z5",
        "kind":"zeta","prompt":"delegated fixture"}),
    );
    assert_eq!(delegated["prompt_submitted"], true, "{delegated}");
    let handover = ok(
        &r,
        "agent.handover",
        json!({"from":"z4","to":"z1","access":"read","task":"selected fixture finding"}),
    );
    for (name, text) in [
        ("z5", "got: delegated fixture"),
        ("z1", "got: selected fixture finding"),
    ] {
        until(text, || {
            let v = ok(&r, "agent.read", json!({"agent":name}));
            v["text"]
                .as_str()
                .is_some_and(|t| t.contains(text))
                .then_some(())
        });
    }
    let delivered = ok(&r, "agent.handovers", json!({"task":handover["task"]}));
    assert_eq!(delivered["delivery"], "delivered", "{delivered}");

    // The normalized hook event updates the same named, visible worker that took the handover.
    let report = ok(
        &r,
        "pane.report",
        json!({"pane":preset["pane"],
        "hook":{"kind":"zeta","event":"Done","fields":{}}}),
    );
    assert_eq!(report["applied"], true, "{report}");
    assert_eq!(report["agent"], "z1", "{report}");
    let got = ok(&r, "agent.get", json!({"agent":"z1"}));
    assert_eq!(got["kind"], "zeta", "{got}");
    assert_eq!(got["state"], "idle", "{got}");
    assert_eq!(got["source"], "reported", "{got}");

    for n in ["z5", "z4", "z1", "z2", "z3"] {
        ok(&r, "agent.close", json!({"agent": n}));
    }
    let _ = std::fs::remove_file(agents.join("zeta.toml"));
}

// ------------------------------------------------------------------ audit: names in Rust

/// Non-test lines of `text` that name a built-in agent kind (a case-insensitive word, comments
/// and the bundled profile list excluded): the audit of ADR-0006's "no kind name in Rust".
fn kind_name_lines(text: &str) -> usize {
    const NAMES: [&str; 6] = ["claude", "codex", "gemini", "opencode", "droid", "copilot"];
    let lines: Vec<&str> = text.lines().collect();
    let cut = (0..lines.len())
        .find(|&i| {
            lines[i].starts_with("#[cfg(")
                && lines[i].contains("test")
                && lines.get(i + 1).is_some_and(|n| n.starts_with("mod "))
        })
        .unwrap_or(lines.len());
    lines[..cut]
        .iter()
        .filter(|l| {
            let t = l.trim_start();
            if t.starts_with("//") || l.contains("include_str!") {
                return false;
            }
            let low = l.to_lowercase();
            let word = |n: &str| {
                low.match_indices(n).any(|(i, _)| {
                    let before = low[..i].chars().next_back();
                    let after = low[i + n.len()..].chars().next();
                    ![before, after]
                        .into_iter()
                        .flatten()
                        .any(|c| c.is_alphanumeric() || c == '_')
                })
            };
            NAMES.iter().any(|n| word(n)) || l.contains("\"amp\"") || l.contains("\"pi\"")
        })
        .count()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The number of lines naming an agent kind in shipped Rust may not grow. Today's lines are
/// user-facing descriptions and one installer message (see the audit in agent-profiles.md); each
/// is removed by a later slice, and the baseline then drops.
#[test]
fn agent_kind_names_in_shipped_rust_do_not_grow() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let baseline: std::collections::HashMap<String, usize> =
        include_str!("fixtures/agents/kind-name-baseline.txt")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .map(|l| {
                let (path, n) = l.rsplit_once(' ').unwrap();
                (path.to_string(), n.parse().unwrap())
            })
            .collect();
    let mut files = vec![];
    rust_files(&src, &mut files);
    for f in files {
        let rel = f.strip_prefix(&src).unwrap().to_string_lossy().into_owned();
        if rel.ends_with("tests.rs") {
            continue;
        }
        let n = kind_name_lines(&std::fs::read_to_string(&f).unwrap());
        let allowed = baseline.get(&rel).copied().unwrap_or(0);
        assert!(
            n <= allowed,
            "{rel} names a built-in agent kind on {n} lines (baseline {allowed}); kind data \
             belongs in a profile, not in Rust"
        );
    }
    assert!(kind_name_lines("let a = \"Claude\";\n") == 1);
    assert!(kind_name_lines("// claude\nlet claudette = 1;\n") == 0);
}
