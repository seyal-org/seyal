use super::*;

#[test]
fn every_bundled_hook_installer_round_trips_in_a_private_home() {
    use seyal_core::agents::manifest::{HookShape, Manifest};

    let runtime = Runtime::new();
    let manifest = Manifest::builtin();
    let mut installers = 0;
    for (kind, entry) in &manifest.kinds {
        let Some(profile) = &entry.hooks else {
            continue;
        };
        installers += 1;
        let path = if let Some(plugin) = &profile.plugin {
            &plugin.path
        } else {
            &profile.settings
        };
        let file = path.iter().fold(home(), |dir, part| dir.join(part));
        assert!(!file.exists(), "{kind}: {}", file.display());
        let edit = |method, confirm| ok(&runtime, method, json!({"agent":kind, "confirm":confirm}));
        let dry = edit("hooks.install", false);
        assert_eq!(dry["would_change"], true, "{kind}: {dry}");
        assert_eq!(dry["applied"], false, "{kind}: {dry}");
        assert!(!file.exists(), "{kind}: preview wrote a file");

        assert_eq!(edit("hooks.install", true)["applied"], true, "{kind}");
        let bytes = std::fs::read(&file).unwrap();
        if let Some(plugin) = &profile.plugin {
            assert_eq!(bytes, plugin.text.as_bytes(), "{kind}");
        } else {
            let doc: Value = serde_json::from_slice(&bytes).unwrap();
            let namespace = format!("{}-{kind}", seyal_client::channel::DIR);
            let installed = if profile.shape == HookShape::Named {
                doc[&namespace].as_object().unwrap()
            } else {
                doc["hooks"].as_object().unwrap()
            };
            assert!(!installed.is_empty(), "{kind}");
            for (event, entries) in installed {
                assert!(
                    profile.events.iter().any(|e| &e.event == event),
                    "{kind}/{event}"
                );
                let entries = entries.as_array().unwrap();
                assert_eq!(entries.len(), 1, "{kind}/{event}");
                let handler = match profile.shape {
                    HookShape::Flat => {
                        assert_eq!(doc["version"], 1, "{kind}");
                        &entries[0]["bash"]
                    }
                    HookShape::Nested => &entries[0]["hooks"][0]["command"],
                    HookShape::Named if profile.matcher_events.contains(event) => {
                        &entries[0]["hooks"][0]["command"]
                    }
                    HookShape::Named => &entries[0]["command"],
                };
                assert!(
                    handler.as_str().unwrap().contains("# seyal-hook"),
                    "{kind}/{event}"
                );
            }
        }
        let repeat = edit("hooks.install", true);
        assert_eq!(repeat["would_change"], false, "{kind}: {repeat}");
        assert_eq!(repeat["applied"], false, "{kind}: {repeat}");
        assert_eq!(std::fs::read(&file).unwrap(), bytes, "{kind}");

        assert_eq!(edit("hooks.uninstall", true)["applied"], true, "{kind}");
        if profile.plugin.is_some() {
            assert!(!file.exists(), "{kind}");
        } else {
            let doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert!(
                doc["hooks"].is_null() || doc["hooks"] == json!({}),
                "{kind}: {doc}"
            );
            std::fs::remove_file(&file).unwrap();
        }
        assert_eq!(
            edit("hooks.uninstall", true)["would_change"],
            false,
            "{kind}"
        );
    }
    assert!(installers > 0);
}

#[test]
fn the_hook_command_accepts_a_dotted_event_and_maps_nested_fields() {
    let (r, sock) = start();
    let event = "session.execution.failed";
    load_zeta(
        &r,
        json!({
            "settings": [settings_dir("dotted-event"), "hooks.json"],
            "events": [{"event": event, "report": "hook"}],
            "rules": [{"event": event, "out": {"state": "failed", "fields": ["error.message"]}}]
        }),
    )
    .unwrap();
    let pane = new_pane(&r);
    let (status, output) = hook(
        &sock,
        &pane,
        "zeta",
        event,
        br#"{"error":{"message":"fixture failure"}}"#,
    );
    assert_eq!(status, 0, "{output}");
    let row = agent_of(&r, &pane);
    assert_eq!(row["state"], "failed", "{row}");
    assert_eq!(row["wait"]["detail"], "fixture failure", "{row}");
}

#[test]
fn named_hooks_preserve_other_entries_and_emit_an_empty_json_response() {
    let runtime = Runtime::new();
    let settings = settings_dir("named-layout");
    let profile = |with_tool: bool| {
        let mut events: Vec<_> = ["SessionStart", "PreInvocation", "PostInvocation", "Stop"]
            .iter()
            .map(|event| json!({"event":event,"report":"hook"}))
            .collect();
        if with_tool {
            events.push(json!({"event":"PreToolUse","report":"hook"}));
        }
        json!({"settings":[settings,"config","hooks.json"],"shape":"named","events":events,
               "matcher_events":if with_tool { vec!["PreToolUse"] } else { vec![] }})
    };
    load_zeta(&runtime, profile(true)).unwrap();
    let file = home().join(&settings).join("config/hooks.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let foreign = r#""another": { "Stop": [{"command":"foreign", "type":"command"}] }"#;
    let prior = format!("{{ {foreign} }}\n");
    std::fs::write(&file, &prior).unwrap();
    let edit = |action, confirm| ok(&runtime, action, json!({"agent":"zeta","confirm":confirm}));
    let plan = edit("hooks.install", false);
    assert_eq!(plan["would_change"], true, "{plan}");
    assert_eq!(plan["applied"], false, "{plan}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), prior);

    let key = format!("{}-zeta", seyal_client::channel::DIR);
    assert_eq!(edit("hooks.install", true)["applied"], true);
    let installed = std::fs::read_to_string(&file).unwrap();
    assert!(installed.contains(foreign));
    let doc: Value = serde_json::from_str(&installed).unwrap();
    assert_eq!(doc[&key]["Stop"][0]["type"], "command");
    assert_eq!(doc[&key]["PreToolUse"][0]["matcher"], ".*");
    for (event, command) in [
        ("Stop", &doc[&key]["Stop"][0]["command"]),
        (
            "PreToolUse",
            &doc[&key]["PreToolUse"][0]["hooks"][0]["command"],
        ),
    ] {
        let command = command.as_str().unwrap();
        assert!(command.contains(&format!("agent hook zeta {event}")));
        for cli in [None, Some("/usr/bin/false")] {
            let mut shell = Command::new("/bin/sh");
            shell.arg("-c").arg(command).env_remove("SEYAL_CLI");
            if let Some(cli) = cli {
                shell.env("SEYAL_CLI", cli);
            }
            let out = shell.output().unwrap();
            assert!(out.status.success());
            assert_eq!(out.stdout, b"{}\n");
            assert!(out.stderr.is_empty());
        }
    }
    assert_eq!(edit("hooks.install", true)["would_change"], false);
    load_zeta(&runtime, profile(false)).unwrap();
    assert_eq!(
        edit("hooks.install", true)["changes"][0]["action"],
        "updated"
    );
    let owned = std::fs::read_to_string(&file).unwrap();
    assert!(owned.contains(foreign) && !owned.contains("PreToolUse"));

    let changed = owned.replace("agent hook", "agent edited");
    std::fs::write(&file, &changed).unwrap();
    assert_eq!(
        code(
            &runtime,
            "hooks.uninstall",
            json!({"agent":"zeta","confirm":true})
        ),
        "refused"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), changed);
    std::fs::write(&file, owned).unwrap();
    assert_eq!(edit("hooks.uninstall", true)["applied"], true);
    let after = std::fs::read_to_string(&file).unwrap();
    assert!(after.contains(foreign));
    assert_eq!(
        serde_json::from_str::<Value>(&after).unwrap(),
        serde_json::from_str::<Value>(&prior).unwrap()
    );
    assert_eq!(edit("hooks.uninstall", true)["would_change"], false);
}

#[test]
fn antigravity_named_stop_routes_recorded_outcomes_and_transcript_from_its_own_pane() {
    let (r, sock) = start();
    let settings = settings_dir("named-recorded");
    let mut manifest = seyal_core::agents::manifest::Manifest::builtin();
    manifest
        .kinds
        .get_mut("antigravity")
        .unwrap()
        .hooks
        .as_mut()
        .unwrap()
        .settings = vec![settings.clone(), "hooks.json".to_owned()];
    ok(
        &r,
        "agent.manifest_load",
        json!({"json":serde_json::to_string(&manifest).unwrap()}),
    );
    ok(
        &r,
        "hooks.install",
        json!({"agent":"antigravity","confirm":true}),
    );
    let document: Value =
        serde_json::from_slice(&std::fs::read(home().join(settings).join("hooks.json")).unwrap())
            .unwrap();
    let namespace = format!("{}-antigravity", seyal_client::channel::DIR);
    let handler = document[namespace]["Stop"][0]["command"].as_str().unwrap();
    let files = common::unique_dir("named-payloads");
    let session_id = "00000000-0000-4000-8000-000000000001";
    let transcript = home().join(format!(
        ".gemini/antigravity-cli/brain/{session_id}/.system_generated/logs/transcript_full.jsonl"
    ));
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    let message: Value = serde_json::from_str(include_str!(
        "../fixtures/agents/antigravity/1.6.6-transcript-message.json"
    ))
    .unwrap();
    std::fs::write(&transcript, format!("{message}\n")).unwrap();
    for (name, bytes) in [
        (
            "success",
            include_bytes!("../fixtures/agents/antigravity/1.6.6-stop-success.json").as_slice(),
        ),
        (
            "failed",
            include_bytes!("../fixtures/agents/antigravity/1.6.6-stop-failed.json").as_slice(),
        ),
        (
            "background",
            include_bytes!("../fixtures/agents/antigravity/1.6.6-stop-background.json").as_slice(),
        ),
    ] {
        let mut payload: Value = serde_json::from_slice(bytes).unwrap();
        payload["conversationId"] = json!(session_id);
        payload["transcriptPath"] = json!(transcript);
        std::fs::write(files.join(name), payload.to_string()).unwrap();
    }
    let agent = "named-stop";
    let script = r#"export SEYAL_CLI="$1" SEYAL_SOCKET="$4"; while IFS= read -r event; do /bin/sh -c "$2" < "$3/$event"; done"#;
    let begun = ok(
        &r,
        "agent.start",
        json!({
            "name":agent, "kind":"antigravity", "placement":"tab",
            "argv":["/bin/sh","-c",script,"_",env!("CARGO_BIN_EXE_seyalctl"),handler,files,sock]
        }),
    );
    let session = &begun["session"];
    for (payload, state, wait) in [
        ("failed", "failed", "error"),
        ("background", "idle", "background"),
        ("success", "idle", ""),
    ] {
        ok(
            &r,
            "session.send_text",
            json!({"session":session,"text":payload}),
        );
        ok(
            &r,
            "session.send_key",
            json!({"session":session,"key":"Enter"}),
        );
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let view = ok(&r, "agent.get", json!({"agent":agent}));
            if view["state"] == state
                && view["wait"]["kind"].as_str().unwrap_or("") == wait
                && view["observed_provider_session"] == session_id
            {
                break;
            }
            assert!(std::time::Instant::now() < end, "{payload}: {view}");
            thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    assert_eq!(
        ok(&r, "thread.transcript", json!({"agent":agent}))["entries"],
        json!([{"text":"Recorded local reply."}])
    );
    ok(
        &r,
        "hooks.uninstall",
        json!({"agent":"antigravity","confirm":true}),
    );
}

#[test]
fn a_manual_denial_can_settle_on_an_immediate_stop_without_a_working_frame() {
    let (r, sock) = start();
    let manifest = json!({"version":1,"kinds":{"settle-fixture":{
        "rules":[{"id":"ready","state":"idle","contains":["FIXTURE COMPOSER"]}],
        "hooks":{
            "settings":[".fixture","hooks.json"],
            "events":[{"event":"Ask","report":"hook"},{"event":"Work","report":"hook"},{"event":"Stop","report":"hook"}],
            "rules":[{"event":"Ask","out":{"state":"blocked","wait":"approval"}},
                {"event":"Work","out":{"state":"working"}},{"event":"Stop","out":{"state":"idle"}}]
        }
    }}});
    ok(
        &r,
        "agent.manifest_load",
        json!({"json":manifest.to_string()}),
    );
    let script = r#"
export SEYAL_SOCKET="$2"
printf 'Allow this command? (y/n)\n'
printf '{}' | "$1" agent hook settle-fixture Ask
IFS= read -r choice
printf '\033[2J\033[H%s\nFIXTURE COMPOSER' "$choice"
printf '{}' | "$1" agent hook settle-fixture Work
printf '{}' | "$1" agent hook settle-fixture Stop
sleep 10
"#;
    let name = "deny-fast";
    ok(
        &r,
        "agent.start",
        json!({
            "name":name,"kind":"settle-fixture","placement":"tab",
            "argv":["/bin/sh","-c",script,"_",env!("CARGO_BIN_EXE_seyalctl"),sock]
        }),
    );
    let state = || ok(&r, "agent.get", json!({"agent":name}));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if state()["approval_pending"] == true {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no approval: {}",
            state()
        );
        thread::sleep(std::time::Duration::from_millis(15));
    }
    let blocked = ok(&r, "agent.blocked", json!({"agent":name}));
    assert_eq!(blocked["can_deny"], true);
    let answered = ok(
        &r,
        "agent.answer",
        json!({
            "agent":name,"fingerprint":blocked["fingerprint"],"choice":"deny"
        }),
    );
    assert_eq!(answered["keys"], json!(["n", "Enter"]));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let view = state();
        if view["approval_pending"] == false && view["lifecycle_state"] == "idle" {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{view}");
        thread::sleep(std::time::Duration::from_millis(15));
    }
}

#[test]
fn copilot_denial_clears_a_stale_approval_when_the_native_cancellation_is_visible() {
    for manual in [false, true] {
        copilot_denial_replay(manual);
    }
}

fn copilot_denial_replay(manual: bool) {
    let (r, sock) = start();
    let files = common::unique_dir("copilot-denial-frames");
    for (name, contents) in [
        (
            "approval",
            include_str!("../fixtures/agents/copilot/1.0.129-deny-live-approval.txt"),
        ),
        (
            "idle",
            include_str!("../fixtures/agents/copilot/1.0.129-idle-80.txt"),
        ),
        (
            "cancelled",
            include_str!("../fixtures/agents/copilot/1.0.129-deny-live-cancelled.txt"),
        ),
        (
            "permission",
            include_str!("../fixtures/agents/copilot/1.0.129-deny-live-permission.json"),
        ),
    ] {
        std::fs::write(files.join(name), contents).unwrap();
    }
    // The real denial repainted a cancelled tool and an empty composer, with no new hook.
    let fixture = r#"
export SEYAL_SOCKET="$2"
stty -icanon -echo
while [ ! -f "$3/ready" ]; do sleep 0.05; done
printf '\033[2J\033[H%s' "$(cat "$3/approval")"
"$1" agent hook copilot PermissionRequest < "$3/permission"
key=$(dd bs=1 count=1 2>/dev/null)
[ "$key" = "$(printf '\033')" ] || exit 1
printf '\033[2J\033[H%s\033[22;2H' "$(cat "$3/idle")"
touch "$3/repainted"
while [ ! -f "$3/show-cancellation" ]; do sleep 0.05; done
printf '\033[2J\033[H%s\033[22;2H' "$(cat "$3/cancelled")"
sleep 15
"#;
    let agent = "copilot-denial-fixture";
    let start = ok(
        &r,
        "agent.start",
        json!({
            "name":agent,"kind":"copilot","placement":"tab",
            "argv":["/bin/sh","-c",fixture,"_",env!("CARGO_BIN_EXE_seyalctl"),sock,files]
        }),
    );
    ok(
        &r,
        "session.resize",
        json!({"session":start["session"],"cols":80,"rows":24}),
    );
    std::fs::write(files.join("ready"), b"").unwrap();
    let read = || ok(&r, "agent.get", json!({"agent":agent}));
    let wait = |label: &str, condition: &dyn Fn(&Value) -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
        loop {
            let current = read();
            if condition(&current) {
                return current;
            }
            assert!(std::time::Instant::now() < deadline, "{label}: {current}");
            thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    wait("pane-owned approval hook", &|v| {
        v["approval_pending"] == true && v["report"]["via"] == "pane"
    });
    let menu = ok(&r, "agent.blocked", json!({"agent":agent}));
    assert_eq!(menu["can_deny"], true, "{menu}");
    if manual {
        ok(
            &r,
            "session.send_key",
            json!({"session":start["session"],"key":"Escape"}),
        );
    } else {
        let denied = ok(
            &r,
            "agent.answer",
            json!({"agent":agent,"choice":"deny","fingerprint":menu["fingerprint"]}),
        );
        assert_eq!(denied["keys"], json!(["Escape"]));
    }
    wait("unrelated idle repaint", &|view| {
        files.join("repainted").is_file()
            && view["text"]
                .as_str()
                .is_some_and(|text| !text.contains("Do you want to run this command?"))
    });
    thread::sleep(std::time::Duration::from_millis(700));
    assert_eq!(read()["approval_pending"], true, "an idle repaint alone");
    std::fs::write(files.join("show-cancellation"), b"").unwrap();
    let cancelled = wait("native cancelled screen", &|v| {
        v["text"].as_str().is_some_and(|text| {
            text.contains("Operation cancelled by user")
                && text.contains("Manual Approval")
                && !text.contains("Do you want to run this command?")
        })
    });
    assert!(cancelled["process"]["exited"] != true);
    wait("denial releases the stale approval guard", &|v| {
        v["approval_pending"] == false && v["lifecycle_state"] == "idle"
    });
    let prompt = ok(
        &r,
        "agent.prompt",
        json!({"agent":agent,"text":"an independent prompt after denial","force":manual}),
    );
    assert_eq!(prompt["sent"], true, "{prompt}");
    let close = ok(&r, "agent.close", json!({"agent":agent,"confirm":true}));
    assert_eq!(close["mode"], "close", "{close}");
}

#[test]
fn claude_background_stop_releases_the_approval_guard() {
    claude_stop_after_pane_answer(true, "Stop");
}

#[test]
fn claude_plain_stop_releases_the_approval_guard() {
    claude_stop_after_pane_answer(false, "Stop");
}

#[test]
fn claude_failed_stop_releases_the_approval_guard() {
    claude_stop_after_pane_answer(false, "StopFailure");
}

fn claude_stop_after_pane_answer(background: bool, event: &str) {
    let (r, sock) = start();
    let files = common::unique_dir("claude-background-release");
    for (file, bytes) in [
        (
            "approval",
            include_bytes!("../fixtures/agents/claude/2.1.352-live-background-command-once-80.txt")
                .as_slice(),
        ),
        (
            "idle",
            if background {
                include_bytes!("../fixtures/agents/claude/2.1.352-background-screen.txt").as_slice()
            } else if event == "StopFailure" {
                include_bytes!("../fixtures/agents/claude/2.1.352-failed.txt").as_slice()
            } else {
                include_bytes!("../fixtures/agents/claude/2.1.352-idle-after-reply.txt").as_slice()
            },
        ),
        (
            "permission",
            include_bytes!("../fixtures/agents/claude/2.1.352-hook-PermissionRequest.json")
                .as_slice(),
        ),
        (
            "stop",
            if background {
                include_bytes!("../fixtures/agents/claude/2.1.352-hook-Stop-background.json")
                    .as_slice()
            } else {
                include_bytes!("../fixtures/agents/claude/2.1.352-hook-Stop.json").as_slice()
            },
        ),
    ] {
        std::fs::write(files.join(file), bytes).unwrap();
    }
    if event == "StopFailure" {
        std::fs::write(
            files.join("failure"),
            include_bytes!("../fixtures/agents/claude/2.1.352-hook-StopFailure.json"),
        )
        .unwrap();
    }
    if background {
        std::fs::write(files.join("background"), []).unwrap();
    }
    let script = r#"
export SEYAL_SOCKET="$2"
stty -echo -icanon -icrnl min 1 time 0
while [ ! -f draw ]; do sleep 0.04; done
printf '\033[?25l'
cat approval
"$1" agent hook claude PermissionRequest < permission
while [ ! -f try-stop ]; do sleep 0.04; done
# Synthetic dialog with no matching approval rule.
if [ -f background ]; then
    printf '\033[2J\033[HTool consent requested\n1. Permit one call\n2. Refuse'
fi
"$1" agent hook claude Stop < stop > early-stop 2>&1
while [ ! -f redraw ]; do sleep 0.04; done
printf '\033[2J\033[H'
cat approval
"$1" agent hook claude PermissionRequest < permission
key="$(dd bs=1 count=1 2>/dev/null)"
[ "$key" = "$(printf '\r')" ] || exit 1
printf '\033[2J\033[H'
printf '%s\033[22;3H\033[?25h' "$(cat idle)"
while [ ! -f stop-now ]; do sleep 0.04; done
if [ "$3" = StopFailure ]; then
    "$1" agent hook claude "$3" < failure
else
    "$1" agent hook claude "$3" < stop
fi
exec sleep 30
"#;
    let agent = "claude-background-approval";
    let begun = ok(
        &r,
        "agent.start",
        json!({
            "kind":"claude","name":agent,"cwd":files,"placement":"tab",
            "argv":["/bin/sh","-c",script,"_",env!("CARGO_BIN_EXE_seyalctl"),sock,event]
        }),
    );
    ok(
        &r,
        "session.resize",
        json!({"session":begun["session"],"cols":80,"rows":24}),
    );
    std::fs::write(files.join("draw"), []).unwrap();
    let wait = |label: &str, step: &dyn Fn() -> Option<Value>| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(7);
        loop {
            if let Some(value) = step() {
                return value;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{label}: {}",
                ok(&r, "agent.get", json!({"agent":agent}))
            );
            thread::sleep(std::time::Duration::from_millis(25));
        }
    };
    let wait_for_dialog = || {
        wait("recognised approval", &|| {
            let view = ok(&r, "agent.get", json!({"agent":agent}));
            let menu = ok(&r, "agent.blocked", json!({"agent":agent}));
            (menu["can_approve"] == true
                && view["approval_pending"] == true
                && view["report"]["via"] == "pane"
                && view["report"]["state"] == "blocked")
                .then_some(menu)
        })
    };
    wait_for_dialog();
    std::fs::write(files.join("try-stop"), []).unwrap();
    let early = wait("early authenticated Stop", &|| {
        let view = ok(&r, "agent.get", json!({"agent":agent}));
        (view["report"]["via"] == "pane" && view["report"]["state"] == "idle").then_some(view)
    });
    assert_eq!(early["approval_pending"], true, "{early}");
    if background {
        assert!(
            early["text"]
                .as_str()
                .unwrap()
                .contains("Tool consent requested"),
            "{early}"
        );
        assert!(early["detection"].is_null(), "{early}");
    }
    std::fs::write(files.join("redraw"), []).unwrap();
    wait_for_dialog();
    ok(
        &r,
        "session.send_key",
        json!({"session":begun["session"],"key":"Enter"}),
    );
    let before_stop = wait("screen before final Stop", &|| {
        let view = ok(&r, "agent.get", json!({"agent":agent}));
        if event == "StopFailure" {
            return (view["detection"]["rule"] == "api-error").then_some(view);
        }
        view["text"]
            .as_str()
            .is_some_and(|text| {
                text.contains(if background {
                    "1 shell still running"
                } else {
                    "← for agents"
                })
            })
            .then_some(view)
    });
    assert_eq!(before_stop["approval_pending"], true, "{before_stop}");
    std::fs::write(files.join("stop-now"), []).unwrap();
    let expected = if event == "StopFailure" {
        "failed"
    } else {
        "idle"
    };
    let settled = wait("authenticated Stop", &|| {
        let view = ok(&r, "agent.get", json!({"agent":agent}));
        (view["approval_pending"] == false
            && view["report"]["via"] == "pane"
            && view["report"]["state"] == expected)
            .then_some(view)
    });
    assert_eq!(settled["lifecycle_state"], expected, "{settled}");
    if background {
        assert_eq!(settled["wait"]["kind"], "background", "{settled}");
        assert_eq!(settled["wait"]["background"]["count"], 1, "{settled}");
    } else if expected == "idle" {
        assert!(settled["wait"].is_null(), "{settled}");
    } else {
        let after = ok(&r, "agent.get", json!({"agent":agent}));
        assert_eq!(after["lifecycle_state"], "failed", "{after}");
        assert_eq!(after["approval_pending"], false, "{after}");
    }
    ok(&r, "agent.close", json!({"agent":agent,"confirm":true}));
    common::remove_own(files).unwrap();
}

#[test]
fn another_kinds_hook_cannot_report_for_an_identified_pane() {
    let rt = Runtime::new();
    let started = rt
        .call(
            "agent.start",
            json!({
                "name":"outer","kind":"claude","placement":"tab","argv":["/bin/sleep","20"]
            }),
        )
        .unwrap();
    let result = rt
        .call(
            "pane.report",
            json!({
                "pane":started["pane"],"hook":{"kind":"gemini","event":"AfterAgent"}
            }),
        )
        .unwrap();
    assert_eq!(result["ignored_reason"], "hook_kind_mismatch", "{result}");
    let view = rt.call("agent.get", json!({"agent":"outer"})).unwrap();
    assert!(view["report"].is_null(), "{view}");
    assert_eq!(
        view["diagnostics"]["ignored_reports"]["hook_kind_mismatch"],
        1
    );
    rt.call("session.close", json!({"session":started["session"]}))
        .unwrap();

    let workspace = rt
        .call("workspace.create", json!({"name":"unidentified"}))
        .unwrap();
    let tab = rt
        .call(
            "tab.create",
            json!({
                "workspace":workspace["workspace"],"argv":["/bin/sleep","20"]
            }),
        )
        .unwrap();
    let result = rt
        .call(
            "pane.report",
            json!({
                "pane":tab["pane"],"hook":{"kind":"gemini","event":"AfterAgent"}
            }),
        )
        .unwrap();
    assert_eq!(result["applied"], true, "{result}");
    rt.call("session.close", json!({"session":tab["session"]}))
        .unwrap();
}
