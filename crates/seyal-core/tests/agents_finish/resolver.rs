//! One active profile and one executable search order on every launch path.
use super::*;

#[test]
fn initial_prompt_receipt_tracks_the_exact_run_through_delivery() {
    let rt = rt();
    let started = ok(
        &rt,
        "agent.start",
        json!({
            "name":"initial-prompt",
            "kind":"standin",
            "argv":["sh","-c","printf '> '; exec cat"],
            "prompt":"first task"
        }),
    );
    assert_eq!(started["prompt"], "queued");
    assert_eq!(started["initial_prompt"]["status"], "waiting");
    assert_eq!(started["initial_prompt"]["reason"], "awaiting_readiness");
    let run_id = started["run_id"].as_str().unwrap().to_string();
    until("initial prompt delivery receipt", 30, || {
        let view = ok(&rt, "agent.get", json!({"agent":"initial-prompt"}));
        (view["run_id"] == run_id
            && view["initial_prompt"]["status"] == "delivered"
            && view["initial_prompt"]["reason"] == "prompt_written")
            .then_some(())
    });
    wait_text(&rt, "initial-prompt", "first task");
    ok(&rt, "agent.close", json!({"agent":"initial-prompt"}));
}

#[test]
fn a_reused_agent_name_keeps_the_new_runs_prompt_receipt() {
    let rt = rt();
    let first = ok(
        &rt,
        "agent.start",
        json!({
            "name":"prompt-reuse",
            "kind":"standin",
            "argv":["sh","-c","sleep 60"],
            "prompt":"old prompt"
        }),
    );
    let first_run = first["run_id"].as_str().unwrap().to_string();
    ok(&rt, "agent.close", json!({"agent":"prompt-reuse"}));
    let second = ok(
        &rt,
        "agent.start",
        json!({
            "name":"prompt-reuse",
            "kind":"standin",
            "argv":["sh","-c","printf '> '; exec cat"],
            "prompt":"new prompt"
        }),
    );
    let second_run = second["run_id"].as_str().unwrap().to_string();
    assert_ne!(first_run, second_run);
    until("reused name's initial prompt delivery", 30, || {
        let view = ok(&rt, "agent.get", json!({"agent":"prompt-reuse"}));
        (view["run_id"] == second_run
            && view["initial_prompt"]["status"] == "delivered"
            && view["initial_prompt"]["reason"] == "prompt_written")
            .then_some(())
    });
    wait_text(&rt, "prompt-reuse", "new prompt");
    ok(&rt, "agent.close", json!({"agent":"prompt-reuse"}));
}

#[test]
fn configured_tool_directory_is_shared_by_launch_preset_fan_and_native_resume() {
    use std::os::unix::fs::PermissionsExt;
    let rt = rt();
    let tools = common::unique_dir("configured-tools");
    let exe = tools.join("fixture-profile-program");
    std::fs::write(&exe, "#!/bin/sh\nprintf 'fixture-argv=%s\\n' \"$*\"\nprintf 'fixture-cwd=%s\\n' \"$PWD\"\nprintf '> '\nexec cat\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.command_path","value":tools}),
    );
    let manifest = json!({"version":1,"kinds":{"fixture-profile":{
        "command":["fixture-profile-program","--local"],
        "resume":["fixture-profile-program","--continue"],
        "models":["plain"],"model_args":["--model","{}"]
    }}});
    ok(
        &rt,
        "agent.manifest_load",
        json!({"json":manifest.to_string()}),
    );
    ok(
        &rt,
        "agent.start",
        json!({"name":"direct","kind":"fixture-profile"}),
    );
    wait_text(&rt, "direct", "fixture-argv=--local");
    ok(
        &rt,
        "agent.start_preset",
        json!({"name":"preset","kind":"fixture-profile","model":"plain"}),
    );
    wait_text(&rt, "preset", "fixture-argv=--local --model plain");
    let restored = ok(
        &rt,
        "resume.agent",
        json!({"name":"restored","kind":"fixture-profile","id":"turn-17","trust":true}),
    );
    assert_eq!(restored["resumed"], true, "{restored}");
    wait_text(&rt, "restored", "fixture-argv=--continue turn-17");
    let folder = repo("resolver", &[("base", "before")]);
    for malformed in [
        json!(["fixture-profile-program", false]),
        json!({"argv":"fixture-profile-program"}),
    ] {
        assert_eq!(
            code(
                &rt,
                "fan.start",
                json!({"id":"badargv","repo":folder,"prompt":"work","attempts":[{"kind":"fixture-profile","argv":malformed}]})
            ),
            "invalid_params"
        );
        assert!(!common::channel_worktree(&folder, "badargv-0").exists());
    }
    ok(
        &rt,
        "fan.start",
        json!({"id":"parity","repo":folder,"prompt":"work","attempts":[{"kind":"fixture-profile"}]}),
    );
    wait_text(&rt, "parity-0", "fixture-argv=--local");
    let started = ok(&rt, "agent.get", json!({"agent":"parity-0"}));
    assert_eq!(
        started["home"]["path"],
        json!(
            common::channel_worktree(&folder, "parity-0")
                .canonicalize()
                .unwrap()
        )
    );
    for agent in ["parity-0", "restored", "preset", "direct"] {
        ok(&rt, "agent.close", json!({"agent":agent,"confirm":true}));
    }
}
