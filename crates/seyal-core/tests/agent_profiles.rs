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

#[test]
fn an_unboxed_cursor_override_drops_inherited_boxed_activity_and_requires_review() {
    let mut store = Store::default();
    let bundled = profile::bundled();
    let droid = &bundled.kinds["droid"];
    let boxed = droid.input.clone().unwrap();
    let shared = json!({"version":1,"kinds":{"generic":{"input":boxed}}});
    store.load(&shared.to_string(), "test", None).unwrap();

    let mut entry = serde_json::to_value(droid).unwrap();
    let input = entry["input"].as_object_mut().unwrap();
    input.remove("boxed_activity");
    input.remove("failure");
    let inherited = json!({"version":1,"kinds":{"droid":entry}});
    store.load(&inherited.to_string(), "test", None).unwrap();
    assert!(
        store
            .active
            .manifest
            .input_for("droid")
            .boxed_activity
            .is_some()
    );

    let mut unboxed = inherited;
    unboxed["kinds"]["droid"]["input"]["rendered_cursor"] = json!({
        "column":4, "footer":"? for help", "footer_rows":1, "separators":["─"]
    });
    let weakened = store.weakened_blocking(&unboxed.to_string());
    store.load(&unboxed.to_string(), "test", None).unwrap();
    let effective = store.active.manifest.input_for("droid");
    assert!(effective.boxed_activity.is_none());
    assert!(!effective.failure.unwrap().plain_notices.is_empty());
    assert_eq!(weakened, ["droid"]);

    unboxed["kinds"]["droid"]["input"]["boxed_activity"] = json!(boxed.boxed_activity);
    let rejected = store.load(&unboxed.to_string(), "test", None).unwrap_err();
    assert!(rejected.contains("bad boxed activity frame"), "{rejected}");
}

/// The bundled profiles expose the recorded manifest fields. Profile-specific changes are
/// recorded for the corresponding kinds in the fixture. After an intended profile change,
/// regenerate the fixture and review its diff:
/// `SEYAL_UPDATE_BUILTIN_MANIFEST=1 scripts/test.sh -p seyal-core --test agent_profiles bundled_profiles_equal`
#[test]
fn bundled_profiles_equal_the_recorded_builtin_manifest() {
    let got = flat(&profile::bundled());
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agents/builtin-manifest.json");
    if std::env::var_os("SEYAL_UPDATE_BUILTIN_MANIFEST").is_some_and(|v| v == "1") {
        // One-space indent, sorted keys, no final newline: the fixture's existing form.
        let mut bytes = vec![];
        let format = serde_json::ser::PrettyFormatter::with_indent(b" ");
        serde::Serialize::serialize(
            &got,
            &mut serde_json::Serializer::with_formatter(&mut bytes, format),
        )
        .unwrap();
        std::fs::write(&path, bytes).unwrap();
    }
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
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
    assert_eq!(
        bob.rules
            .iter()
            .map(|rule| rule.id.as_str())
            .collect::<Vec<_>>(),
        ["bob-folder-trust", "bob-browser-sign-in"]
    );
    for rule in &bob.rules {
        assert_eq!(rule.state, "blocked");
        assert_eq!(
            rule.wait,
            Some(seyal_core::agents::manifest::HookWait::Input)
        );
        assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
    }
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

/// The names of the bundled kinds, from the profiles themselves (never a list in this file).
fn bundled_kind_names() -> Vec<String> {
    let mut names: Vec<String> = profile::bundled()
        .kinds
        .keys()
        .filter(|id| id.as_str() != GENERIC)
        .map(|id| id.to_lowercase())
        .collect();
    names.sort();
    names
}

/// Whether `text` holds `name` as a whole word (neighbours are neither alphanumeric nor `_`).
fn has_word(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + name.len()..].chars().next();
        ![before, after]
            .into_iter()
            .flatten()
            .any(|c| c.is_alphanumeric() || c == '_')
    })
}

// Find the end of a test block without counting braces inside strings or comments.
fn test_block_end(text: &str) -> Option<usize> {
    static TOKENS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r###"(?s)\b(?:br|cr|r)#*"|//[^\n]*|/\*|"(?:\\.|[^"\\])*"|'(?:\\(?:u\{[\da-fA-F_]+\}|x[\da-fA-F]{2}|.)|[^'\\\r\n])'|[{}]"###,
        )
        .unwrap()
    });
    let mut depth = 1;
    let mut cursor = 0;
    while let Some(token) = TOKENS.find_at(text, cursor) {
        cursor = token.end();
        match token.as_str() {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    return Some(token.end());
                }
            }
            "/*" => {
                let rest = &text[token.end()..];
                let mut nesting = 1;
                let mut offset = 0;
                while nesting > 0 {
                    let next = rest[offset..].find(['/', '*'])? + offset;
                    let end = next + 2;
                    match rest.get(next..end) {
                        Some("/*") => nesting += 1,
                        Some("*/") => nesting -= 1,
                        _ => {
                            offset = next + 1;
                            continue;
                        }
                    }
                    offset = end;
                }
                cursor = token.end() + offset;
            }
            raw if raw.starts_with(['b', 'c', 'r']) => {
                let hashes = raw.bytes().filter(|&b| b == b'#').count();
                let end_marker = format!("\"{}", "#".repeat(hashes));
                let end = text[token.end()..].find(&end_marker)? + token.end() + end_marker.len();
                cursor = end;
            }
            _ => {}
        }
    }
    None
}

fn without_test_items(text: &str) -> String {
    static TEST_ITEM: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?m)^[ \t]*#\[(?:cfg\((?:test|all\(\s*test\s*,[^\n]*?\))\)|test)\]\s*",
            r"(?:#\[[^\]\n]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?",
            r"(?:mod\s+\w+\s*|(?:async\s+)?fn\s+\w+[^;{]*)([;{])",
        ))
        .unwrap()
    });
    let mut output = String::new();
    let mut offset = 0;
    for item in TEST_ITEM.captures_iter(text) {
        let found = item.get(0).unwrap();
        if found.start() < offset {
            continue;
        }
        let end = if &item[1] == "{" {
            let Some(len) = test_block_end(&text[found.end()..]) else {
                continue;
            };
            found.end() + len
        } else {
            found.end()
        };
        output.push_str(&text[offset..found.start()]);
        // Separate surviving tokens even when a production item shares the closing brace's row.
        output.push('\n');
        offset = end;
    }
    output.push_str(&text[offset..]);
    output
}

/// Non-test lines of `text` that name a bundled agent kind, comments and the bundled profile list
/// excluded: the audit of ADR-0006's "no kind name in Rust". A name of up to three letters (amp,
/// pi, bob) is also an ordinary word, so only the inside of a string literal counts for it.
fn kind_name_lines(text: &str, names: &[String]) -> usize {
    without_test_items(text)
        .lines()
        .filter(|l| {
            if l.trim_start().starts_with("//") || l.contains("include_str!") {
                return false;
            }
            let low = l.to_lowercase();
            names.iter().any(|n| {
                if n.len() > 3 {
                    return has_word(&low, n);
                }
                // Odd-numbered pieces of a line split at quotes are inside a literal.
                low.split('"')
                    .skip(1)
                    .step_by(2)
                    .any(|lit| has_word(lit, n))
            })
        })
        .count()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            // A directory of unit tests (`ui_tests/`, `tests/`) is test code like `*tests.rs`.
            if !p
                .file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with("tests"))
            {
                rust_files(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs")
            && !p
                .file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with("tests.rs"))
        {
            out.push(p);
        }
    }
}

/// No shipped Rust in any crate names a bundled agent kind: kind data belongs in a profile (or
/// a data file such as Term's `process_icons.txt`). The names come from the bundled profiles, so a
/// new kind is covered the day its file is added.
#[test]
fn agent_kind_names_do_not_appear_in_shipped_rust() {
    let names = bundled_kind_names();
    for want in ["claude", "codex", "amp", "pi", "bob"] {
        assert!(
            names.iter().any(|n| n == want),
            "{want} is not bundled: {names:?}"
        );
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut sources: Vec<_> = std::fs::read_dir(&crates)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("src"))
        .filter(|path| path.is_dir())
        .collect();
    sources.sort();
    assert!(
        !sources.is_empty(),
        "no crate sources under {}",
        crates.display()
    );
    for src in sources {
        let mut files = vec![];
        rust_files(&src, &mut files);
        assert!(!files.is_empty(), "no sources under {}", src.display());
        for f in files {
            let n = kind_name_lines(&std::fs::read_to_string(&f).unwrap(), &names);
            assert_eq!(
                n,
                0,
                "{} names a bundled agent kind on {n} lines; kind data belongs in a profile",
                f.display()
            );
        }
    }
    let probe = |text: &str| kind_name_lines(text, &names);
    assert_eq!(probe("let a = \"Claude\";\n"), 1);
    assert_eq!(
        probe("let a = \"run amp now\";\n"),
        1,
        "short names count in literals"
    );
    assert_eq!(
        probe("let amp = 1; let pi = 3; let bob = 2;\n"),
        0,
        "and only there"
    );
    assert_eq!(
        probe("let a = \"a&amp;b\";\n"),
        1,
        "an entity is the word amp"
    );
    assert_eq!(probe("// claude\nlet claudette = 1;\n"), 0);
    assert_eq!(
        probe("#[cfg(test)]\nmod fixture;\nconst KIND: &str = \"claude\";\n"),
        1,
    );
    assert_eq!(
        probe(concat!(
            "#[cfg(test)]\n#[path = \"tests.rs\"]\n",
            "mod fixture { const SAMPLE: &str = r#\"claude }\"#; /* { */ }\n",
            "const KIND: &str = \"codex\";\n",
            "#[test]\nfn helper() { assert_eq!(\"pi\", \"pi\"); }\n",
        )),
        1,
    );
    assert_eq!(
        probe(concat!(
            "#[cfg(all(test, unix))]\nmod fixture { const ID: &str = \"claude\"; }\n",
            "#[cfg(any(test, unix))]\nmod production { const ID: &str = \"codex\"; }\n",
        )),
        1,
    );
}

/// Every `.toml` in the profile directory is a bundled kind, and nothing else is: the list is
/// generated from the directory by `build.rs`.
#[test]
fn every_profile_file_is_a_bundled_kind() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/agents/profiles");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (p.extension()? == "toml")
                .then(|| p.file_stem().unwrap().to_string_lossy().into_owned())
        })
        .collect();
    files.sort();
    let bundled = profile::bundled();
    bundled.validate().unwrap();
    let mut kinds: Vec<String> = bundled.kinds.keys().cloned().collect();
    kinds.sort();
    assert_eq!(kinds, files);
    assert!(kinds.iter().any(|k| k == GENERIC));
}

// ------------------------------------------------------------------ states

/// Every blocked screen rule of every bundled profile says what it waits for: `approval` for an
/// allow, confirm or (y/n) prompt, `input` for text, sign-in, a theme, a language or a press-enter
/// prompt. An unset kind is held to the strict one, so a rule that never said is a guess.
#[test]
fn every_blocked_rule_in_every_bundled_profile_declares_what_it_waits_for() {
    let manifest = profile::bundled();
    let mut undeclared = vec![];
    let mut blocked = 0;
    for (kind, entry) in &manifest.kinds {
        for rule in entry.rules.iter().filter(|r| r.state == "blocked") {
            blocked += 1;
            if rule.wait.is_none() {
                undeclared.push(format!("{kind}/{}", rule.id));
            }
        }
    }
    assert!(blocked > 40, "the shared rules are missing: {blocked}");
    undeclared.sort();
    assert!(
        undeclared.is_empty(),
        "blocked rules without `wait`: {undeclared:?}"
    );
}

/// Naming `approval` (what an unset rule already means) leaves the digest a grant is bound to;
/// naming `input` changes what automatic input may type, so it ends every grant bound to the old
/// digest rather than widening it.
#[test]
fn declaring_wait_keeps_an_approval_digest_and_changes_an_input_one() {
    use seyal_core::agents::manifest::HookWait;
    let manifest = profile::bundled();
    let mut rule = manifest.kinds[GENERIC]
        .rules
        .iter()
        .find(|r| r.id == "yn-prompt")
        .unwrap()
        .clone();
    assert_eq!(rule.wait, Some(HookWait::Approval));
    let declared = rule.digest();
    rule.wait = None;
    assert_eq!(
        rule.digest(),
        declared,
        "the unset default and `approval` are one rule"
    );
    rule.wait = Some(HookWait::Input);
    assert_ne!(rule.digest(), declared, "`input` is a different rule");
}

const OWN_KIND: &str = r#"id = "zeta"
version = "1"
engine = 1

[launch]
command = ["/usr/bin/true"]

[[detect.rules]]
id = "own-ask"
state = "blocked"
wait = "approval"
contains = ["do you want to", "zeta-only"]

[[detect.rules]]
id = "own-busy"
state = "working"
contains = ["zeta busy marker"]

[[detect.rules]]
id = "own-idle"
state = "idle"
contains = ["zeta idle marker"]
"#;

fn store_with(text: &str) -> seyal_core::agents::manifest::Store {
    let mut store = seyal_core::agents::manifest::Store::default();
    store.load(text, "test", None).unwrap();
    store
}

/// A kind's own rule is read before a shared one in the same state, and a rule of the same id
/// replaces the shared one. Across states the order is deliberately unchanged: a shared blocked
/// rule still outranks a kind's working or idle rule, so a prompt the kind did not foresee is
/// never hidden by its status line or composer; a kind that knows better says so with
/// `drop_rules` (an explicit, reviewed change) or by redefining the rule's id.
#[test]
fn a_kinds_own_rule_wins_within_a_state_and_a_shared_prompt_is_never_hidden_across_states() {
    let store = store_with(OWN_KIND);
    let m = &store.active;
    // Same state: the kind's own blocked rule first, though a shared one matches too.
    let both = m.detect("zeta", "zeta-only: do you want to go on?");
    assert_eq!((both.state, both.scope), ("blocked", "kind"));
    assert_eq!(both.rule.unwrap().id, "own-ask");
    let shared_only = m.detect("zeta", "do you want to go on?");
    assert_eq!(
        (shared_only.state, shared_only.scope),
        ("blocked", "generic")
    );
    // Same state, working: the kind's own before the shared `esc to interrupt`.
    let busy = m.detect("zeta", "zeta busy marker\nesc to interrupt");
    assert_eq!((busy.state, busy.scope), ("working", "kind"));
    // Same state, idle: the kind's own marker and nothing shared.
    assert_eq!(m.detect("zeta", "zeta idle marker").scope, "kind");
    // Across states: a shared blocked prompt outranks a kind's working or idle rule.
    for marker in ["zeta busy marker", "zeta idle marker"] {
        let hidden = m.detect("zeta", &format!("{marker}\ndo you want to go on?"));
        assert_eq!(
            (hidden.state, hidden.scope),
            ("blocked", "generic"),
            "{marker} must not hide a prompt"
        );
    }
    // The explicit ways for a kind to win: drop the shared rule, or redefine its id.
    let dropped = store_with(&format!(
        "{OWN_KIND}\n[detect]\ndrop_rules = [\"do-you-want\"]\n"
    ));
    let won = dropped
        .active
        .detect("zeta", "zeta busy marker\ndo you want to go on?");
    assert_eq!((won.state, won.scope), ("working", "kind"));
    let replaced = store_with(&format!(
        "{OWN_KIND}\n[[detect.rules]]\nid = \"do-you-want\"\nstate = \"blocked\"\nwait = \"approval\"\ncontains = [\"zeta asks first\"]\n"
    ));
    let won = replaced
        .active
        .detect("zeta", "zeta busy marker\ndo you want to go on?");
    assert_eq!((won.state, won.scope), ("working", "kind"));
}

// ------------------------------------------------------------------ pane environment

fn pane_env_profile(entries: &str) -> String {
    format!(
        "id = \"zeta\"\nversion = \"1\"\nengine = 1\n[launch]\ncommand = [\"/usr/bin/true\"]\npane_env = {entries}\n"
    )
}

#[test]
fn a_profiles_pane_environment_is_bounded_checked_and_refused_on_the_safety_floor() {
    use profile::ProfileError as E;
    let parse = |entries: &str| profile::parse(&pane_env_profile(entries));
    let kind = parse(r#"["ZETA_FLAG=1", "ZETA_NAME=two words"]"#)
        .unwrap()
        .kind;
    assert_eq!(kind.pane_env, ["ZETA_FLAG=1", "ZETA_NAME=two words"]);
    let too_many = format!(
        "[{}]",
        (0..9)
            .map(|i| format!("\"ZETA_{i}=1\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    for bad in [
        r#"["noequals"]"#,
        r#"["bad name=1"]"#,
        r#"["9X=1"]"#,
        r#"["=1"]"#,
        r#"["SEYAL_FORGED=1"]"#,
        r#"["PATH=/x"]"#,
        r#"["ld_preload=/x"]"#,
        r#"["DYLD_INSERT_LIBRARIES=/x"]"#,
        r#"["NODE_OPTIONS=--require /x"]"#,
        r#"["ZDOTDIR=/x"]"#,
        r#"["A=line\nbreak"]"#,
        too_many.as_str(),
    ] {
        match parse(bad) {
            Err(E::Invalid { field, .. }) => assert!(field.contains("zeta"), "{bad}: {field}"),
            other => panic!("{bad} accepted or wrongly refused: {:?}", other.map(|_| ())),
        }
    }
}

#[test]
fn a_pane_gets_the_setting_and_the_active_profiles_variables_and_the_setting_wins_a_clash() {
    use seyal_core::access::{Caller, with_caller};
    let r = Runtime::new();
    let probe = |tag: &str| {
        let ws = ok(&r, "workspace.create", json!({"name": tag}))["workspace"]
            .as_str()
            .unwrap()
            .to_owned();
        let script = format!(
            "echo \"{tag} flag=${{ZETA_FLAG-unset}} other=${{ZETA_OTHER-unset}} tp=${{TERM_PROGRAM-unset}}\"; sleep 30"
        );
        let tab = ok(
            &r,
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", script]}),
        );
        until("probe output", || {
            let session = tab["session"].as_str()?;
            let text = ok(&r, "session.read", json!({"session": session}))["text"]
                .as_str()?
                .to_owned();
            text.lines().find(|l| l.starts_with(tag)).map(str::to_owned)
        })
    };
    let load = |entries: &str| {
        ok(
            &r,
            "agent.manifest_load",
            json!({"json": pane_env_profile(entries)}),
        );
    };
    load(r#"["ZETA_FLAG=1"]"#);
    assert_eq!(
        probe("a"),
        "a flag=1 other=unset tp=ghostty",
        "a profile's variable reaches a plain pane"
    );
    // The setting wins a clash and adds its own; an unrelated profile entry stays.
    ok(
        &r,
        "settings.set",
        json!({"key": "terminal.pane_env", "value": "ZETA_FLAG=mine,ZETA_OTHER=x"}),
    );
    assert!(probe("b").starts_with("b flag=mine other=x tp="));
    // Loading a profile that changes the variables is an environment change for every pane: approval.
    let mut tuner = Caller::full();
    tuner.scopes.retain(|s| s != "approve");
    let denied = with_caller(Some(tuner), || {
        r.call(
            "agent.manifest_load",
            json!({"json": pane_env_profile(r#"["ZETA_FLAG=2"]"#)}),
        )
    });
    assert_eq!(denied.unwrap_err().code, "denied");
    // Naming `[launch]` again without the key keeps the kind's variables, as for other capabilities.
    ok(
        &r,
        "settings.set",
        json!({"key": "terminal.pane_env", "value": ""}),
    );
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": "id = \"zeta\"\nversion = \"2\"\nengine = 1\n[launch]\ncommand = [\"/usr/bin/true\"]\n"}),
    );
    assert!(
        probe("c").starts_with("c flag=unset other=unset tp="),
        "a made-up kind is replaced as written"
    );
}
