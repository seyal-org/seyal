//! One launch/resume resolver (#388): every path that starts an agent resolves its program from
//! the active manifest, and a request that cannot be resolved or run fails before anything is
//! spawned. Kinds are data: a fictional kind is added with a manifest and no Rust change.
mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const GONE: &str = "seyal-test-no-such-program-zeta";

fn rt() -> Arc<Runtime> {
    Runtime::new()
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}
fn load_zeta(r: &Arc<Runtime>) {
    let m = json!({"version": 1, "kinds": {"zeta": {
        "command": [GONE],
        "resume": [GONE, "--continue"],
        "models": ["m1"], "model_args": ["--model", "{}"],
    }}});
    ok(r, "agent.manifest_load", json!({"json": m.to_string()}));
}
fn no_agents(r: &Arc<Runtime>) {
    let list = ok(r, "agent.list", json!({}));
    assert_eq!(
        list.as_array().map(Vec::len),
        Some(0),
        "nothing was started: {list}"
    );
}

#[test]
fn a_kind_declared_only_in_data_resolves_and_fails_before_spawning() {
    let r = rt();
    load_zeta(&r);
    // Default launch, resume and preset all resolve to the declared program, find it missing,
    // and start nothing.
    for p in [
        json!({"name": "z1", "kind": "zeta"}),
        json!({"name": "z2", "kind": "zeta", "resume": "abc-123"}),
        json!({"name": "z3", "kind": "zeta", "argv": [GONE, "--x"]}),
    ] {
        assert_eq!(code(&r, "agent.start", p.clone()), "not_installed", "{p}");
    }
    assert_eq!(
        code(
            &r,
            "agent.start_preset",
            json!({"name": "z4", "kind": "zeta", "model": "m1"})
        ),
        "not_installed"
    );
    no_agents(&r);
}

#[test]
fn resume_is_never_guessed_or_combined_with_an_explicit_argv() {
    let r = rt();
    load_zeta(&r);
    ok(
        &r,
        "agent.manifest_load",
        json!({"json":json!({"version":1,"kinds":{
        "fixture-no-resume":{"command":[GONE]}
    }}).to_string()}),
    );
    for (p, want) in [
        // Hostile or malformed ids are not accepted as one argument.
        (
            json!({"name": "a", "kind": "zeta", "resume": "--evil"}),
            "unsupported",
        ),
        (
            json!({"name": "a", "kind": "zeta", "resume": "a b"}),
            "unsupported",
        ),
        // A declared kind without a resume form never gets one invented.
        (
            json!({"name": "a", "kind": "fixture-no-resume", "resume": "abc"}),
            "unsupported",
        ),
        (
            json!({"name": "a", "kind": "no-such-kind", "resume": "abc"}),
            "unsupported",
        ),
        // Asking for both would silently drop one of them.
        (
            json!({"name": "a", "kind": "zeta", "resume": "abc", "argv": ["true"]}),
            "invalid_params",
        ),
        // An unknown kind without an argv is a usage error, as before.
        (
            json!({"name": "a", "kind": "no-such-kind"}),
            "invalid_params",
        ),
    ] {
        assert_eq!(code(&r, "agent.start", p.clone()), want, "{p}");
    }
    no_agents(&r);
}

#[test]
fn built_in_launch_commands_and_resume_forms_are_data_with_the_recorded_values() {
    let r = rt();
    let inv = ok(&r, "integration.inventory", json!({}));
    let kinds: Vec<&str> = inv["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "claude",
            "codex",
            "gemini",
            "opencode",
            "amp",
            "pi",
            "droid",
            "copilot",
            "bob",
            "antigravity"
        ]
    );
    let resume: Vec<(&str, bool)> = inv["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (h["kind"].as_str().unwrap(), h["resume"].as_bool().unwrap()))
        .collect();
    assert_eq!(
        resume
            .iter()
            .filter(|(_, r)| *r)
            .map(|(k, _)| *k)
            .collect::<Vec<_>>(),
        [
            "claude",
            "codex",
            "gemini",
            "opencode",
            "amp",
            "pi",
            "droid",
            "copilot",
            "bob",
            "antigravity"
        ]
    );
    // Every installed or unavailable launch profile appears in the shared preset catalogue.
    let presets = ok(&r, "agent.presets", json!({"verify": false}));
    let names: Vec<&str> = presets
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "amp",
            "antigravity",
            "bob",
            "claude",
            "codex",
            "copilot",
            "droid",
            "gemini",
            "opencode",
            "pi"
        ]
    );
}

#[test]
fn a_user_kind_with_a_command_is_listed_and_offered_as_a_preset() {
    let r = rt();
    load_zeta(&r);
    let inv = ok(&r, "integration.inventory", json!({}));
    let zeta = inv["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["kind"] == "zeta")
        .expect("zeta is in the inventory");
    assert_eq!(zeta["resume"], true);
    assert_eq!(zeta["installed"], false);
    let presets = ok(&r, "agent.presets", json!({"verify": false}));
    assert!(
        presets
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["kind"] == "zeta")
    );
}

#[test]
fn installed_launch_only_profiles_start_with_their_own_defaults() {
    use std::os::unix::fs::PermissionsExt;

    let r = rt();
    let dir = common::unique_dir("launch-only-programs");
    let kinds = ["amp", "bob", "copilot", "droid", "opencode", "pi"];
    for kind in kinds {
        let program = dir.join(kind);
        std::fs::write(&program, "#!/bin/sh\nexec /bin/cat\n").unwrap();
        std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    ok(
        &r,
        "settings.set",
        json!({"key": "agents.command_path", "value": dir}),
    );
    let presets = ok(&r, "agent.presets", json!({}));
    for kind in kinds {
        let preset = presets
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == kind)
            .unwrap_or_else(|| panic!("{kind} was absent from the launch catalogue"));
        assert_eq!(preset["installed"], true, "{kind}");
        assert_eq!(preset["permissions"], json!([]), "{kind}");
        assert!(preset["default_permission"].is_null(), "{kind}");
        let started = ok(
            &r,
            "agent.start",
            json!({"kind": kind, "name": kind, "prompt": "first task"}),
        );
        assert_eq!(started["prompt"], "queued", "{kind}");
        assert_eq!(started["initial_prompt"]["status"], "waiting", "{kind}");
        ok(&r, "agent.close", json!({"agent": kind}));
    }
}

#[test]
fn a_missing_program_is_unavailable_and_a_hidden_profile_is_omitted() {
    let r = rt();
    load_zeta(&r);
    let launch = json!({
        "version": 1,
        "kinds": {"hidden": {"command": ["/bin/cat"], "hide_presets": true}}
    });
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": launch.to_string()}),
    );
    let presets = ok(&r, "agent.presets", json!({}));
    let rows = presets.as_array().unwrap();
    let missing = rows.iter().find(|row| row["kind"] == "zeta").unwrap();
    assert_eq!(missing["installed"], false);
    assert!(!rows.iter().any(|row| row["kind"] == "hidden"));
    assert_eq!(
        code(&r, "agent.start_preset", json!({"kind": "hidden"})),
        "invalid_params"
    );
    ok(
        &r,
        "agent.start",
        json!({"kind": "hidden", "name": "hidden"}),
    );
    ok(&r, "agent.close", json!({"agent": "hidden"}));
}

#[test]
fn an_invalid_resume_declaration_is_rejected_and_the_active_manifest_is_kept() {
    let r = rt();
    let before = ok(&r, "agent.manifest", json!({}))["sha256"].clone();
    for bad in [
        json!({"zeta": {"resume": ["x", "{}"]}}),
        json!({"zeta": {"resume": (0..40).map(|i| i.to_string()).collect::<Vec<_>>()}}),
        json!({"zeta": {"resume": ["bad\u{7}"]}}),
    ] {
        let m = json!({"version": 1, "kinds": bad});
        assert_eq!(
            code(&r, "agent.manifest_load", json!({"json": m.to_string()})),
            "invalid_manifest",
            "{m}"
        );
    }
    assert_eq!(ok(&r, "agent.manifest", json!({}))["sha256"], before);
}

#[test]
fn only_an_approver_may_change_what_an_existing_kind_launches() {
    use seyal_core::access::{Caller, with_caller};
    let r = rt();
    let mut tuner = Caller::full();
    tuner.scopes.retain(|s| s != "approve");
    let load = |m: Value| {
        with_caller(Some(tuner.clone()), || {
            r.call("agent.manifest_load", json!({"json": m.to_string()}))
        })
    };
    let before = ok(&r, "agent.manifest", json!({}))["sha256"].clone();
    // A different program for a built-in kind needs approval, and nothing changes.
    let swap = json!({"version": 1, "kinds": {"claude": {"command": [GONE]}}});
    assert_eq!(load(swap.clone()).unwrap_err().code, "denied");
    let args = json!({"version": 1, "kinds": {"codex": {"model_args": ["--x", "{}"]}}});
    assert_eq!(load(args).unwrap_err().code, "denied");
    assert_eq!(ok(&r, "agent.manifest", json!({}))["sha256"], before);
    // Reading rules differently, or adding a kind Seyal only detects, stays a control action.
    let rules = json!({"version": 1, "kinds": {"generic": {"rules": []}}});
    assert!(load(rules).is_ok());
    let detected = json!({"version": 1, "kinds": {"eta": {"process_names": ["eta"]}}});
    assert!(load(detected).is_ok());
    // A new kind that runs, installs or reads anything needs approval like a changed one.
    for fresh in [
        json!({"zeta": {"command": [GONE]}}),
        json!({"zeta": {"resume": [GONE, "--continue"]}}),
        json!({"zeta": {"permissions": [{"name": "w", "args": ["--unsafe"], "weakens": true}]}}),
    ] {
        let m = json!({"version": 1, "kinds": fresh});
        assert_eq!(load(m.clone()).unwrap_err().code, "denied", "{m}");
    }
    // The approver can do the first.
    ok(&r, "agent.manifest_load", json!({"json": swap.to_string()}));
}

#[test]
fn only_an_approver_may_roll_back_what_a_kind_runs() {
    use seyal_core::access::{Caller, with_caller};
    let r = rt();
    let mut tuner = Caller::full();
    tuner.scopes.retain(|s| s != "approve");
    let as_tuner = |m: &str, p: Value| with_caller(Some(tuner.clone()), || r.call(m, p));
    let zeta = |perms: Value| {
        json!({"version": 1, "kinds": {"zeta": {
        "command": [GONE], "permissions": perms, "default_permission": "default"}}})
        .to_string()
    };
    let weak = json!([{"name": "default", "args": []}, {"name": "weak", "args": ["--unsafe"], "weakens": true}]);
    ok(&r, "agent.manifest_load", json!({"json": zeta(weak)}));
    // A person removes the weakening permission.
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": zeta(json!([{"name": "default", "args": []}]))}),
    );
    let tightened = ok(&r, "agent.manifest", json!({}))["sha256"].clone();
    // Going back would restore it: refused for a grant, and nothing changes.
    assert_eq!(
        as_tuner("agent.manifest_rollback", json!({}))
            .unwrap_err()
            .code,
        "denied"
    );
    assert_eq!(ok(&r, "agent.manifest", json!({}))["sha256"], tightened);
    // A rules-only load rolls back for the grant.
    as_tuner(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {"generic": {"rules": []}}}).to_string()}),
    )
    .unwrap();
    as_tuner("agent.manifest_rollback", json!({})).unwrap();
    assert_eq!(ok(&r, "agent.manifest", json!({}))["sha256"], tightened);
    // A person may go back.
    ok(&r, "agent.manifest_rollback", json!({}));
    let presets = ok(&r, "agent.presets", json!({}));
    let zeta = presets
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kind"] == "zeta")
        .unwrap();
    assert_eq!(zeta["permissions"].as_array().unwrap().len(), 2, "{zeta}");
}

#[test]
fn preset_verification_never_runs_a_kind_added_without_approval() {
    use seyal_core::access::{Caller, with_caller};
    use std::os::unix::fs::PermissionsExt;
    let r = rt();
    let dir = common::unique_dir("zeta-help");
    let marker = dir.join("ran");
    let prog = dir.join("zeta-help");
    std::fs::write(&prog, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut tuner = Caller::full();
    tuner.scopes.retain(|s| s != "approve");
    let m = json!({"version": 1, "kinds": {"zeta": {"command": [prog.to_str().unwrap()]}}});
    let e = with_caller(Some(tuner), || {
        r.call("agent.manifest_load", json!({"json": m.to_string()}))
    })
    .unwrap_err();
    assert_eq!(e.code, "denied");
    let presets = ok(&r, "agent.presets", json!({"verify": true}));
    assert!(
        !presets
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["kind"] == "zeta"),
        "{presets}"
    );
    assert!(!marker.exists(), "the daemon ran a command nobody approved");
}

/// New Agent Task in the window starts agents through `agent.start_preset` when a mode other than
/// the default is chosen; the worktree it asks for must reach `agent.start`, not be dropped (#548).
#[test]
fn a_preset_start_makes_the_worktree_it_asks_for() {
    let r = rt();
    let m = json!({"version": 1, "kinds": {"waiter": {
        "command": ["/bin/sh", "-c", "sleep 30", "waiter"],
        "models": ["m1"], "model_args": ["{}"],
    }}});
    ok(&r, "agent.manifest_load", json!({"json": m.to_string()}));
    let repo = common::unique_dir("preset-wt");
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
            .args(args)
            .current_dir(&repo)
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "start"]);
    let path = repo.to_str().unwrap();
    let started = ok(
        &r,
        "agent.start_preset",
        json!({"name": "add-retries", "kind": "waiter", "model": "m1", "cwd": path,
            "worktree": {"repo": path, "name": "add-retries", "branch": "add-retries"}}),
    );
    let made = &started["worktree"];
    assert_eq!(made["name"], "add-retries", "{started}");
    assert_eq!(
        made["branch"], "add-retries",
        "the branch asked for, as typed"
    );
    let listed = ok(&r, "worktree.list", json!({"repo": path}));
    assert!(listed.to_string().contains("add-retries"), "{listed}");
    let _ = r.call("agent.stop", json!({"agent": "add-retries"}));
    let _ = common::remove_own(&repo);
}

/// A start that fails after its worktree was made leaves no worktree behind, keeps the branch,
/// and the same request works once the cause is fixed; with no name, the agent is named after
/// the worktree (#548).
#[test]
fn a_failed_worktree_start_leaves_nothing_and_can_be_retried() {
    let r = rt();
    let repo = common::unique_dir("retry-wt");
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
            .args(args)
            .current_dir(&repo)
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "start"]);
    let path = repo.to_str().unwrap();
    let missing = repo.join("no-such-agent");
    let m = json!({"version": 1, "kinds": {"retrier": {
        "command": [missing.to_str().unwrap()]}}});
    ok(&r, "agent.manifest_load", json!({"json": m.to_string()}));
    let ask = json!({"kind": "retrier", "cwd": path,
        "worktree": {"repo": path, "name": "Fix-2fa-login", "branch": "fix-2fa-login"}});
    let failed = r.call("agent.start", ask.clone());
    assert!(failed.is_err(), "{failed:?}");
    let listed = ok(&r, "worktree.list", json!({"repo": path}));
    assert!(!listed.to_string().contains("Fix-2fa-login"), "{listed}");
    assert!(git(&["branch", "--list", "fix-2fa-login"]).contains("fix-2fa-login"));
    // Fixed: the command now exists. The same request starts, in a worktree on that branch.
    std::fs::write(&missing, "#!/bin/sh\nsleep 30\n").unwrap();
    std::fs::set_permissions(
        &missing,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let started = ok(&r, "agent.start", ask);
    assert_eq!(started["worktree"]["branch"], "fix-2fa-login", "{started}");
    assert_eq!(
        started["agent"], "fix-2fa-login",
        "named after the worktree: {started}"
    );
    let _ = r.call("agent.stop", json!({"agent": "fix-2fa-login"}));
    let _ = common::remove_own(&repo);
}

/// A name `agent.start` would refuse is refused before any worktree is made.
#[test]
fn a_bad_agent_name_makes_no_worktree() {
    let r = rt();
    let repo = common::unique_dir("badname-wt");
    let out = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(out.status.success());
    let path = repo.to_str().unwrap();
    let e = r
        .call(
            "agent.start",
            json!({"name": "Has Spaces", "argv": ["/bin/sh", "-c", "sleep 30"], "cwd": path,
                "worktree": {"repo": path, "name": "has-spaces"}}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params", "{e:?}");
    assert!(!common::channel_worktree(&repo, "has-spaces").exists());
    let _ = common::remove_own(&repo);
}

/// `worktree` is documented as a name or `{repo, name}`; the parameter check accepts both on
/// both starting actions instead of refusing the object (#548).
#[test]
fn both_starting_actions_accept_the_worktree_object() {
    for action in ["agent.start", "agent.start_preset"] {
        let p = json!({"name": "x", "kind": "x", "worktree": {"repo": "/nope", "name": "x"}});
        assert!(
            seyal_core::schema::validate_call(action, &p).is_ok(),
            "{action}"
        );
        let p = json!({"name": "x", "kind": "x", "worktree": "x"});
        assert!(
            seyal_core::schema::validate_call(action, &p).is_ok(),
            "{action}"
        );
    }
}

#[test]
fn private_launch_and_permission_compatibility_follow_the_resolved_executable() {
    use std::fs;
    let r = rt();
    let program = common::root().join("capability-cli");
    let manifest = json!({"version": 1, "kinds": {"capability-cli": {
        "command": [program], "resume": [program, "resume"],
        "private_server_flag": "--private",
        "default_permission": "ask",
        "permissions": [{
            "name": "ask", "args": ["--permission-mode", "manual"],
            "verified_fallbacks": [["--permission-mode", "default"]]
        }]
    }}});
    ok(
        &r,
        "agent.manifest_load",
        json!({"json":manifest.to_string()}),
    );
    let install = |options: &str| {
        let replacement = program.with_extension("new");
        common::write_program(
            &replacement,
            format!(
                r#"#!/bin/sh
case "$1" in
  --version) printf 'stand-in 1.0\n' ;;
  --help) cat <<'HELP'
Options for the disposable launch compatibility stand-in:
{options}
HELP
    ;;
  *) printf 'ARGS:%s\n' "$*"; sleep 10 ;;
esac
"#
            ),
        );
        fs::rename(replacement, &program).unwrap();
    };
    let read_args = |name: &str, want: &str| {
        let expected = format!("ARGS:{want}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        loop {
            let screen = ok(&r, "agent.read", json!({"agent":name}));
            if screen["text"]
                .as_str()
                .is_some_and(|text| text.contains(&expected))
            {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "{screen}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    install(
        "  --private  Use private worker\n  --permission-mode <mode>  Approval mode (choices: manual)",
    );
    let presets = ok(&r, "agent.presets", json!({"verify":true}));
    let preset = presets
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["kind"] == "capability-cli")
        .unwrap();
    assert_eq!(preset["private_server"], true);
    assert_eq!(preset["permissions"][0]["verified"]["supported"], true);
    ok(
        &r,
        "agent.start",
        json!({"name":"modern","kind":"capability-cli","resume":"session-1"}),
    );
    read_args("modern", "--private resume session-1");
    let result = ok(
        &r,
        "agent.start_preset",
        json!({"name":"modern-perm","kind":"capability-cli"}),
    );
    assert_eq!(result["preset"]["argv"][1], "--private");
    read_args("modern-perm", "--private --permission-mode manual");

    install(
        "  --private-other  An unrelated option\n  --permission-mode <mode>  Approval mode (choices: default)",
    );
    ok(
        &r,
        "agent.start",
        json!({"name":"old","kind":"capability-cli","resume":"session-2"}),
    );
    read_args("old", "resume session-2");
    ok(
        &r,
        "agent.start_preset",
        json!({"name":"old-perm","kind":"capability-cli"}),
    );
    read_args("old-perm", "--permission-mode default");

    install("  --other  Unknown permission interface");
    assert_eq!(
        code(
            &r,
            "agent.start_preset",
            json!({"name":"unknown","kind":"capability-cli"})
        ),
        "unsupported_option"
    );
}

#[test]
fn hook_guard_exits_before_needing_a_pane_under_wrapped_shared_ancestry() {
    let cli = env!("CARGO_BIN_EXE_seyalctl");
    let run = |marker: &str| {
        std::process::Command::new("/bin/bash")
            .args([
                "-c",
                r#"/bin/sh -c '"$1" agent hook fake Stop "$2"; exit $?' _ "$1" "$2"; exit $?"#,
                "_",
                cli,
                r#"{"executable":"bash","argv":["app-server","--managed-daemon"]}"#,
                "app-server",
                marker,
            ])
            .env_remove("SEYAL_PANE")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let shared = run("--managed-daemon");
    assert!(shared.status.success(), "{shared:?}");
    assert!(shared.stdout.is_empty() && shared.stderr.is_empty());
    assert_eq!(run("--managed-daemon-extra").status.code(), Some(2));
}

#[test]
fn a_bundled_kind_with_no_default_leaves_its_mode_unset() {
    use seyal_core::agents::profile;

    let r = rt();
    let kind = "antigravity";
    let manifest = profile::bundled();
    let command = &manifest.kinds[kind].command[0];
    let work = common::unique_dir("launch-without-mode");
    common::write_program(
        &work.join(command),
        r#"#!/bin/sh
case "$1" in
    --help) printf '%s\n' '  --mode  Execution mode (auto, plan)'; exit ;;
    --version) echo '1.6.6'; exit ;;
esac
printf '%s\n' "${*:-no mode}" > argv
exec sleep 30
"#,
    );
    ok(
        &r,
        "settings.set",
        json!({"key":"agents.command_path","value":work}),
    );
    let options = ok(&r, "agent.presets", json!({"verify":true}));
    let entry = options
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["kind"] == kind)
        .unwrap();
    assert!(entry["default_permission"].is_null());
    assert_eq!(entry["permissions"][0]["name"], "auto");
    assert_eq!(entry["permissions"][0]["weakens_approvals"], true);
    assert_eq!(entry["permissions"][1]["name"], "plan");
    assert_eq!(
        code(
            &r,
            "agent.start_preset",
            json!({"kind":kind,"permission":"auto","cwd":work})
        ),
        "weakens_approvals"
    );
    let assert_argv = |path: &std::path::Path, expected: &str| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let actual = std::fs::read_to_string(path).unwrap_or_default();
            if !actual.is_empty() {
                assert_eq!(actual.trim_end(), expected);
                break;
            }
            assert!(
                std::time::Instant::now() < end,
                "missing argv at {}",
                path.display()
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let path = work.join("argv");
    for (action, mode, confirmation, expected) in [
        ("agent.start", None, false, "no mode"),
        ("agent.start_preset", None, false, "no mode"),
        ("agent.start_preset", Some("plan"), false, "--mode plan"),
        ("agent.start_preset", Some("auto"), true, "--mode auto"),
    ] {
        let mut params = json!({"name":"mode-probe","kind":kind,"cwd":work});
        if let Some(mode) = mode {
            params["permission"] = json!(mode);
        }
        if confirmation {
            params["confirm_weaken"] = json!(true);
        }
        let started = ok(&r, action, params);
        if action == "agent.start_preset" && mode.is_none() {
            assert_eq!(started["preset"]["applied"], json!([]));
        }
        assert_argv(&path, expected);
        ok(
            &r,
            "agent.close",
            json!({"agent":"mode-probe","confirm":true}),
        );
        std::fs::remove_file(&path).unwrap();
    }
    let repo = work.join("repo");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        &["init", "-q"][..],
        &["commit", "-q", "--allow-empty", "-m", "baseline"][..],
    ] {
        let status = std::process::Command::new("git")
            .args([
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "user.name=Test",
            ])
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    }
    let fan = ok(
        &r,
        "fan.start",
        json!({
            "id":"mode-test", "repo":repo, "prompt":"test launch", "max_parallel":2,
            "attempts":[{"kind":kind},{"kind":kind,"permission":"plan"}]
        }),
    );
    for (attempt, (mode, expected)) in fan["attempts"].as_array().unwrap().iter().zip([
        (json!([]), "no mode"),
        (
            json!([{"permission":"plan","weakens_approvals":false}]),
            "--mode plan",
        ),
    ]) {
        assert_eq!(attempt["status"], "started", "{attempt}");
        assert_eq!(attempt["options"], mode, "{attempt}");
        let path = std::path::Path::new(attempt["worktree"].as_str().unwrap()).join("argv");
        assert_argv(&path, expected);
        ok(
            &r,
            "agent.close",
            json!({"agent":attempt["agent"],"confirm":true}),
        );
    }
    common::remove_own(&work).unwrap();
}
