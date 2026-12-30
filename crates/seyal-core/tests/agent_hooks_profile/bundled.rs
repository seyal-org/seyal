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
