use super::*;

pub(super) fn tmp(name: &str) -> PathBuf {
    let d = crate::test_support::root().join(format!("syhook-{}-{name}", std::process::id()));
    let _ = crate::test_support::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A built-in kind's hook profile (what the manifest ships); `None` for any other name.
fn prof(agent: &str) -> Option<HookProfile> {
    crate::agents::manifest::Manifest::builtin()
        .kinds
        .get(agent)
        .and_then(|k| k.hooks.clone())
}

fn call(home: &Path, agent: &str, confirm: bool, install: bool, post: bool) -> CallResult {
    run(
        home,
        &home.join("state"),
        prof(agent).as_ref(),
        &A {
            agent: agent.into(),
            confirm,
        },
        install,
        post,
        false,
    )
}

fn go(home: &Path, agent: &str, install: bool, confirm: bool) -> Value {
    go_with(home, agent, install, confirm, false)
}

fn go_with(home: &Path, agent: &str, install: bool, confirm: bool, post_tool: bool) -> Value {
    call(home, agent, confirm, install, post_tool).unwrap()
}

fn map(agent: &str, event: &str, payload: Value) -> Option<(State, Option<Value>)> {
    prof(agent)
        .and_then(|p| map_event(&p, event, &payload))
        .map(|m| (m.state, m.wait))
}

#[test]
fn an_install_with_no_cli_to_run_warns_and_one_with_a_cli_does_not() {
    assert_eq!(install_warning(true, None), Some(NO_CLI_WARNING));
    assert_eq!(install_warning(true, Some("/app/seyalctl")), None);
    assert_eq!(install_warning(false, None), None, "removing needs none");
    assert!(NO_CLI_WARNING.contains("seyalctl") && NO_CLI_WARNING.contains("SEYAL_CLI"));
}

#[test]
fn the_notification_hook_does_not_report_every_notification_as_blocked() {
    let doc = merge(&json!({}), "claude", &prof("claude").unwrap(), true, false).unwrap();
    let cmd = doc["hooks"]["Notification"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    assert!(!cmd.contains("report blocked"), "{cmd}");
    assert!(cmd.contains("agent hook claude Notification"), "{cmd}");
    assert!(doc["hooks"]["PermissionRequest"].is_array());
}

#[test]
fn each_notification_type_maps_to_its_own_state() {
    let note = |ty: &str| {
        map(
            "claude",
            "Notification",
            json!({"notification_type": ty, "message": "m"}),
        )
    };
    let (st, wait) = note("permission_prompt").unwrap();
    assert_eq!(st, State::Blocked);
    assert_eq!(wait.unwrap()["kind"], "approval");
    for ty in ["elicitation_dialog", "elicitation_url_dialog"] {
        let (st, wait) = note(ty).unwrap();
        assert_eq!(st, State::Blocked, "{ty}");
        assert_eq!(wait.unwrap()["kind"], "input", "{ty}");
    }
    // The turn is over: idle, with no wait.
    assert_eq!(note("idle_prompt"), Some((State::Idle, None)));
    // A dialog that was answered or dismissed: the agent is working again.
    for ty in ["elicitation_response", "elicitation_complete"] {
        assert_eq!(note(ty), Some((State::Working, None)), "{ty}");
    }
    // Everything else says nothing about state.
    for ty in ["auth_success", "something_new", ""] {
        assert_eq!(note(ty), None, "{ty}");
    }
    assert_eq!(map("claude", "Notification", json!({})), None);
    assert_eq!(
        map("claude", "Notification", json!({"notification_type": 5})),
        None
    );
    assert_eq!(map("claude", "Notification", Value::Null), None);
}

#[test]
fn a_permission_request_is_an_approval_naming_the_tool() {
    for agent in ["claude", "codex"] {
        let (st, wait) = map(
            agent,
            "PermissionRequest",
            json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
        )
        .unwrap();
        let wait = wait.unwrap();
        assert_eq!(
            (st, &wait["kind"], &wait["detail"], &wait["confidence"]),
            (
                State::Blocked,
                &json!("approval"),
                &json!("Bash"),
                &json!("high")
            ),
            "{agent}"
        );
        assert!(wait.get("background").is_none());
        // The tool input is never carried.
        assert!(!wait.to_string().contains("ls"));
    }
    let (_, wait) = map("claude", "PermissionRequest", json!({})).unwrap();
    assert!(wait.unwrap().get("detail").is_none());
}

#[test]
fn stop_with_live_background_tasks_is_idle_with_background_work() {
    let tasks = json!({"background_tasks": [
        {"type": "bash", "status": "running", "description": "npm run dev"},
        {"type": "subagent", "status": "running"},
        {"type": "bash", "status": "pending"},
        {"type": "bash", "status": "completed", "description": "done long ago"},
        {"type": "monitor", "status": "failed"},
    ]});
    let (st, wait) = map("claude", "Stop", tasks).unwrap();
    let w = wait.unwrap();
    assert_eq!(st, State::Idle);
    assert_eq!(w["kind"], "background");
    assert_eq!(
        w["background"],
        json!({"count": 3, "types": ["bash", "subagent"]})
    );
    assert_eq!(w["detail"], "npm run dev");
    // Absent, empty, all finished or malformed: plain idle.
    for p in [
        json!({}),
        json!({"background_tasks": []}),
        json!({"background_tasks": [{"type": "bash", "status": "completed"}, {"status": "killed"}]}),
        json!({"background_tasks": "none"}),
    ] {
        assert_eq!(
            map("claude", "Stop", p.clone()),
            Some((State::Idle, None)),
            "{p}"
        );
    }
    // An entry with no status is not known to be finished, so it counts.
    let (_, wait) = map(
        "claude",
        "Stop",
        json!({"background_tasks": [{"type": "bash"}]}),
    )
    .unwrap();
    assert_eq!(wait.unwrap()["background"]["count"], 1);
}

#[test]
fn codex_never_claims_input_or_background() {
    let tasks = json!({"background_tasks": [{"type": "bash", "status": "running"}],
        "notification_type": "elicitation_dialog"});
    assert_eq!(
        map("codex", "Stop", tasks.clone()),
        Some((State::Idle, None))
    );
    assert_eq!(map("codex", "Notification", tasks), None);
    assert!(prof("codex").unwrap().rules.iter().all(|r| matches!(
        r.out,
        HookOut::Blocked {
            wait: HookWait::Approval,
            ..
        } | HookOut::Idle {
            background: None,
            reply: None,
        } | HookOut::Working
    )));
    // Claude-only events: rows for claude, none for codex.
    assert_eq!(
        map("claude", "StopFailure", json!({})),
        Some((
            State::Failed,
            Some(json!({"kind": "error", "confidence": "high"}))
        ))
    );
    assert_eq!(
        map("claude", "PermissionDenied", json!({})),
        Some((State::Working, None))
    );
    assert_eq!(map("codex", "StopFailure", json!({})), None);
    assert_eq!(map("codex", "PermissionDenied", json!({})), None);
    assert_eq!(map("vim", "Stop", json!({})), None);
    assert_eq!(map("claude", "SessionStart", json!({})), None);
}

#[test]
fn a_stop_failure_carries_its_error_text_bounded() {
    let detail = |p: Value| {
        map("claude", "StopFailure", p)
            .and_then(|m| m.1)
            .and_then(|w| w["detail"].as_str().map(String::from))
    };
    assert_eq!(
        detail(json!({"error": "rate_limit", "error_details": "429 too many"})).as_deref(),
        Some("429 too many")
    );
    assert_eq!(
        detail(json!({"error": "rate_limit"})).as_deref(),
        Some("rate_limit")
    );
    assert_eq!(detail(json!({"error_details": "  "})), None);
    assert_eq!(detail(json!({"error_details": 7})), None);
    let long = detail(json!({"error_details": "x".repeat(60_000)})).unwrap();
    assert_eq!(long.len(), 1024);
}

#[test]
fn a_stop_event_carries_what_the_agent_said_bounded() {
    let (claude, codex) = ("claude", "codex");
    let said = |agent: &str, payload: Value| {
        map_event(&prof(agent).unwrap(), "Stop", &payload)
            .unwrap()
            .reply
    };
    assert_eq!(
        said(claude, json!({"last_assistant_message": "done: 3 files"})).as_deref(),
        Some("done: 3 files")
    );
    let long = "é".repeat(20_000);
    let cut = said(claude, json!({"last_assistant_message": long})).unwrap();
    assert!(cut.len() <= 8192 && cut.chars().all(|c| c == 'é'));
    assert_eq!(said(claude, json!({"last_assistant_message": 7})), None);
    assert_eq!(said(claude, json!({"last_assistant_message": "  "})), None);
    assert_eq!(said(claude, json!({})), None);
    // Codex is not claimed to send it.
    assert_eq!(said(codex, json!({"last_assistant_message": "x"})), None);
}

#[test]
fn a_second_installer_is_refused_where_the_other_one_already_reports() {
    let claude = "claude";
    let h = tmp("twice");
    let f = target(&prof(claude).unwrap(), &h);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let theirs = json!({"hooks":{"Stop":[{"hooks":[{"type":"command",
        "command":crate::agents::integ::report_cmd("idle")}]}]}})
    .to_string();
    std::fs::write(&f, &theirs).unwrap();
    let e = call(&h, claude, true, true, false).unwrap_err();
    assert_eq!(e.code, "refused");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), theirs);
}

#[test]
fn symlinked_settings_directory_is_refused() {
    let home = tmp("linked-home");
    let outside = tmp("linked-outside");
    let manifest = crate::agents::manifest::Manifest::builtin();
    let (agent, profile) = manifest
        .kinds
        .iter()
        .find_map(|(name, kind)| {
            kind.hooks
                .as_ref()
                .filter(|p| p.settings.len() == 2)
                .map(|p| (name, p))
        })
        .unwrap();
    let settings = target(profile, &home);
    let outside_settings = outside.join(settings.file_name().unwrap());
    std::fs::write(&outside_settings, "{}").unwrap();
    std::os::unix::fs::symlink(&outside, settings.parent().unwrap()).unwrap();

    let e = call(&home, agent, true, true, false).unwrap_err();
    assert_eq!(e.code, "refused");
    assert_eq!(std::fs::read_to_string(outside_settings).unwrap(), "{}");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1);
}

const JSON_HOOK_KIND: &str = "claude";

#[test]
fn backup_failure_does_not_install_or_record_hooks() {
    let home = tmp("failed-backup");
    let file = target(&prof(JSON_HOOK_KIND).unwrap(), &home);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let original = r#"{"theme":"blue"}"#;
    std::fs::write(&file, original).unwrap();
    std::fs::create_dir(file.with_extension("json.before-seyal")).unwrap();
    assert!(call(&home, JSON_HOOK_KIND, true, true, false).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert!(!home.join("state/hook-ownership").exists());
}

#[test]
fn ledger_write_failure_does_not_install_hooks() {
    let home = tmp("failed-ledger");
    let file = target(&prof(JSON_HOOK_KIND).unwrap(), &home);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let original = r#"{"theme":"blue"}"#;
    std::fs::write(&file, original).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let ledger_dir = home.join("state/hook-ownership");
    std::fs::create_dir_all(&ledger_dir).unwrap();
    std::fs::set_permissions(&ledger_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let error = call(&home, JSON_HOOK_KIND, true, true, false).unwrap_err();
    std::fs::set_permissions(&ledger_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        error.message.contains("could not save hook ownership"),
        "{error:?}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert!(!file.with_extension("json.before-seyal").exists());
}

#[test]
fn a_held_settings_lock_returns_busy_without_writing() {
    let home = tmp("busy");
    let file = target(&prof(JSON_HOOK_KIND).unwrap(), &home);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{}").unwrap();
    let dir = open_settings_parent(&file, false).unwrap().unwrap();
    let _held = lock_settings(&dir).unwrap();
    let start = std::time::Instant::now();
    assert_eq!(
        call(&home, JSON_HOOK_KIND, true, true, false)
            .unwrap_err()
            .code,
        "busy"
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
    assert!(!file.with_extension("json.before-seyal").exists());
    assert!(!home.join("state").exists());
}

#[test]
fn uninstall_preserves_preexisting_empty_hook_containers() {
    let home = tmp("empty-container");
    let file = target(&prof(JSON_HOOK_KIND).unwrap(), &home);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let original = r#"{"hooks":{"Stop":[]}}"#;
    std::fs::write(&file, original).unwrap();
    go(&home, JSON_HOOK_KIND, true, true);
    go(&home, JSON_HOOK_KIND, false, true);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);

    std::fs::write(&file, "{}").unwrap();
    go(&home, JSON_HOOK_KIND, true, true);
    go(&home, JSON_HOOK_KIND, false, true);
    let actual: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(actual, json!({}));
}

#[test]
fn an_empty_settings_file_is_invalid_but_a_missing_file_can_be_created() {
    let home = tmp("zero-byte");
    let file = target(&prof(JSON_HOOK_KIND).unwrap(), &home);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "").unwrap();
    assert_eq!(
        call(&home, JSON_HOOK_KIND, true, true, false)
            .unwrap_err()
            .code,
        "refused"
    );
    assert!(std::fs::read(&file).unwrap().is_empty());
    assert!(!home.join("state").exists());
    std::fs::remove_file(&file).unwrap();
    assert_eq!(go(&home, JSON_HOOK_KIND, true, true)["applied"], true);
}

#[test]
fn dry_run_shows_only_hook_changes_and_writes_nothing() {
    let h = tmp("dry");
    let file = target(&prof(JSON_HOOK_KIND).unwrap(), &h);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let original = r#"{"token":"synthetic-secret-value"}"#;
    std::fs::write(&file, original).unwrap();
    let r = go(&h, JSON_HOOK_KIND, true, false);
    assert_eq!(r["would_change"], true);
    assert_eq!(r["applied"], false);
    assert_eq!(r["changes"][0]["action"], "added");
    assert!(!r.to_string().contains("synthetic-secret-value"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert!(!file.with_extension("json.before-seyal").exists());
}

#[test]
fn install_is_idempotent_keeps_others_and_backs_up_once() {
    let h = tmp("inst");
    let f = h.join(".claude/settings.json");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let theirs = json!({"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "afplay done.aiff"}]}],
        "PreToolUse": [{"matcher": "Bash", "hooks": []}]}});
    std::fs::write(&f, serde_json::to_string(&theirs).unwrap()).unwrap();
    let a = go(&h, "claude", true, true);
    assert_eq!(a["applied"], true);
    let backup = h.join(".claude/settings.json.before-seyal");
    assert_eq!(
        std::fs::read_to_string(&backup).unwrap(),
        serde_json::to_string(&theirs).unwrap()
    );
    let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    assert_eq!(doc["model"], "x");
    assert_eq!(doc["hooks"]["Stop"].as_array().unwrap().len(), 2);
    assert_eq!(
        doc["hooks"]["Stop"][0]["hooks"][0]["command"],
        "afplay done.aiff"
    );
    assert!(
        doc["hooks"]["Notification"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("agent hook claude Notification")
    );
    // Again: nothing changes, the backup is the original still.
    let b = go(&h, "claude", true, true);
    assert_eq!(
        (b["would_change"].clone(), b["applied"].clone()),
        (json!(false), json!(false))
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap(),
        doc
    );
    assert_eq!(
        std::fs::read_to_string(&backup).unwrap(),
        serde_json::to_string(&theirs).unwrap()
    );
    // Uninstall removes only ours and restores the user's content.
    let c = go(&h, "claude", false, true);
    assert_eq!(c["applied"], true);
    let back: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    assert_eq!(back, theirs);
    assert_eq!(go(&h, "claude", false, true)["would_change"], false);
}

#[test]
fn a_missing_file_is_created_and_removed_cleanly_for_codex() {
    let h = tmp("codex");
    let f = h.join(".codex/hooks.json");
    go(&h, "codex", true, true);
    let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    assert!(doc["hooks"]["PermissionRequest"].is_array());
    assert!(
        !h.join(".codex/hooks.json.before-seyal").exists(),
        "nothing to back up"
    );
    go(&h, "codex", false, true);
    let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    assert_eq!(doc, json!({}));
}

#[test]
fn damaged_files_and_unknown_agents_are_refused_untouched() {
    let h = tmp("bad");
    let f = h.join(".claude/settings.json");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, "{ not json").unwrap();
    let e = call(&h, "claude", true, true, false).unwrap_err();
    assert_eq!(e.code, "refused");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ not json");
    std::fs::write(&f, r#"{"hooks": {"Stop": "oops"}}"#).unwrap();
    assert_eq!(
        call(&h, "claude", true, true, false).unwrap_err().code,
        "refused"
    );
    assert_eq!(
        call(&h, "vim", true, true, false).unwrap_err().code,
        "invalid_params"
    );
}

#[test]
fn the_post_tool_hook_is_installed_only_on_request_and_follows_the_setting() {
    for agent in ["claude", "codex"] {
        let h = tmp(&format!("pt-{agent}"));
        let f = target(&prof(agent).unwrap(), &h);
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap();
        let mine = |d: &Value| {
            d["hooks"]["PostToolUse"][0]["hooks"][0]["command"]
                .as_str()
                .map(String::from)
        };
        go_with(&h, agent, true, true, false);
        assert!(
            read()["hooks"].get("PostToolUse").is_none(),
            "{agent}: off by default"
        );
        // Turning it on adds it; the entry maps to working and runs the hook command.
        go_with(&h, agent, true, true, true);
        let cmd = mine(&read()).unwrap();
        assert!(
            cmd.contains(&format!("agent hook {agent} PostToolUse")),
            "{cmd}"
        );
        assert_eq!(go_with(&h, agent, true, true, true)["would_change"], false);
        // Turning it off again removes only that entry, and uninstall removes it too.
        go_with(&h, agent, true, true, false);
        assert!(read()["hooks"].get("PostToolUse").is_none());
        assert!(read()["hooks"]["Stop"].is_array());
        go_with(&h, agent, true, true, true);
        go_with(&h, agent, false, true, false);
        assert_eq!(read(), json!({}), "{agent}");
    }
    assert_eq!(
        map("claude", "PostToolUse", json!({"tool_name": "Bash"})),
        Some((State::Working, None))
    );
    assert_eq!(
        map("codex", "PostToolUse", json!({})),
        Some((State::Working, None))
    );
}

/// What a pre-wait install of ours looked like.
fn old_install(agent: &str) -> Value {
    let cmd = |what: &str| {
        json!([{"hooks": [{"type": "command",
        "command": format!("[ -z \"$SEYAL_CLI\" ] || \"$SEYAL_CLI\" agent report {what} >/dev/null 2>&1 || true {MARK}")}]}])
    };
    let mut hooks = json!({"UserPromptSubmit": cmd("working"), "Stop": cmd("idle")});
    hooks[if agent == "claude" {
        "Notification"
    } else {
        "PermissionRequest"
    }] = cmd("blocked");
    json!({"hooks": hooks})
}

#[test]
fn older_unrecorded_profile_hooks_survive_reinstall_and_uninstall() {
    for agent in ["claude", "codex"] {
        let h = tmp(&format!("up-{agent}"));
        let f = target(&prof(agent).unwrap(), &h);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let old = old_install(agent);
        std::fs::write(&f, old.to_string()).unwrap();
        let r = go(&h, agent, true, true);
        assert_eq!(r["applied"], true, "{agent}");
        assert!(!r["kept_user_entries"].as_array().unwrap().is_empty());
        let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(doc["hooks"]["Stop"][0], old["hooks"]["Stop"][0]);
        assert!(
            doc["hooks"]["Stop"][1]
                .to_string()
                .contains(&format!("agent hook {agent} Stop"))
        );
        assert_eq!(go(&h, agent, true, true)["would_change"], false, "{agent}");
        let removed = go(&h, agent, false, true);
        assert_eq!(removed["applied"], true);
        assert!(
            removed["ownership_note"]
                .as_str()
                .unwrap()
                .contains("by hand")
        );
        let back: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(back, old);
    }
}

#[test]
fn the_shipped_profiles_are_valid_and_forwarded_fields_are_bounded() {
    crate::agents::manifest::Manifest::builtin()
        .validate()
        .unwrap();
    let mut p = serde_json::Map::new();
    for i in 0..100 {
        p.insert(format!("a{i:03}"), json!("x"));
    }
    p.insert("zlong".into(), json!("é".repeat(20_000)));
    p.insert("num".into(), json!(7));
    let kept = bound_fields(&Value::Object(p));
    assert_eq!(kept.as_object().unwrap().len(), MAX_FIELDS);
    assert_eq!(kept["a000"], "x");
    assert!(kept.get("num").is_none() && kept.get("zlong").is_none());
    let tasks: Vec<Value> = (0..100)
        .map(|_| json!({"type": "t", "status": "running", "tool_input": "secret", "description": "d".repeat(999)}))
        .collect();
    let kept = bound_fields(
        &json!({"background_tasks": tasks, "last_assistant_message": "é".repeat(20_000)}),
    );
    let list = kept["background_tasks"].as_array().unwrap();
    assert_eq!(list.len(), MAX_TASKS);
    assert!(list[0].get("tool_input").is_none());
    assert!(list[0]["description"].as_str().unwrap().len() <= MAX_TASK_TEXT);
    assert!(kept["last_assistant_message"].as_str().unwrap().len() <= MAX_TEXT);
    assert_eq!(bound_fields(&Value::Null), json!({}));
    // What was forwarded maps like the original payload did.
    let m = map_event(
        &prof(CLAUDE).unwrap(),
        "Stop",
        &bound_fields(
            &json!({"background_tasks": [{"type": "bash", "status": "running", "x": 1}]}),
        ),
    )
    .unwrap();
    assert_eq!(m.wait.unwrap()["background"]["count"], 1);
}

#[test]
fn installed_files_are_owner_only_and_an_existing_mode_is_kept() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let h = tmp("mode");
    go(&h, "claude", true, true);
    assert_eq!(mode(&h.join(".claude/settings.json")) & 0o077, 0);
    // An existing file keeps the owner's own choice, whatever it is.
    for (file, agent, preset) in [
        (".codex/hooks.json", "codex", 0o644),
        (".codex/hooks.json", "codex", 0o600),
    ] {
        let f = h.join(file);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "{}").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(preset)).unwrap();
        go(&h, agent, true, true);
        assert_eq!(mode(&f), preset);
        go(&h, agent, false, true);
        assert_eq!(mode(&f), preset);
    }
}

const KINDS: [&str; 2] = ["claude", "codex"];
const CLAUDE: &str = KINDS[0];
const CODEX: &str = KINDS[1];

/// Handlers of kinds other than `command`, and one with no type, as an agent's own settings may
/// hold them: written in the file's own style so a rewrite that normalized them would show.
const OTHER_HANDLERS: &str = r#"[
        {"type": "http",   "url": "https://example.invalid/hook", "timeout": 5,"headers":{"X-A":"1"}},
        {"type": "prompt", "prompt": "Is this safe? $ARGUMENTS"},
        {"type": "agent",  "prompt": "verify"},
        {"note": "no type, no command"}
      ]"#;

fn settings_with_other_handlers() -> String {
    format!(
        "{{\n  \"model\": \"x\",\n  \"hooks\": {{\n    \"Stop\": [\n      {{\"matcher\": \"*\", \"hooks\": {OTHER_HANDLERS}}}\n    ]\n  }}\n}}\n"
    )
}

#[test]
fn handlers_of_other_types_pass_through_install_and_uninstall_byte_for_byte() {
    let h = tmp("other-handlers");
    let f = target(&prof(CLAUDE).unwrap(), &h);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let original = settings_with_other_handlers();
    std::fs::write(&f, &original).unwrap();
    assert_eq!(go(&h, CLAUDE, true, true)["applied"], true);
    let installed = std::fs::read_to_string(&f).unwrap();
    assert!(installed.contains(OTHER_HANDLERS), "{installed}");
    let doc: Value = serde_json::from_str(&installed).unwrap();
    assert_eq!(doc["hooks"]["Stop"].as_array().unwrap().len(), 2);
    assert_eq!(go(&h, CLAUDE, true, true)["would_change"], false);
    assert_eq!(go(&h, CLAUDE, false, true)["applied"], true);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), original);
}

#[test]
fn a_command_handler_still_needs_a_string_command_and_a_string_type() {
    let h = tmp("bad-handlers");
    let f = target(&prof(CLAUDE).unwrap(), &h);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    for handler in [
        json!({"type": "command"}),
        json!({"type": "command", "command": 7}),
        json!({"command": ["a"]}),
        json!({"type": 3, "url": "x"}),
        json!("a string"),
    ] {
        let text = json!({"hooks": {"Stop": [{"hooks": [handler]}]}}).to_string();
        std::fs::write(&f, &text).unwrap();
        let e = call(&h, CLAUDE, true, true, false).unwrap_err();
        assert_eq!(e.code, "refused", "{text}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), text);
    }
}

#[test]
fn uninstall_removes_a_recorded_hook_whose_event_the_profile_no_longer_lists() {
    let h = tmp("dropped-event");
    let full = prof(CLAUDE).unwrap();
    let f = target(&full, &h);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let theirs = json!({"hooks": {
        "Stop": [{"hooks": [{"type": "command", "command": "afplay done.aiff"}]}],
        "Notification": [{"hooks": [{"type": "http", "url": "https://example.invalid"}]}]}});
    std::fs::write(&f, theirs.to_string()).unwrap();
    let run_with = |profile: &HookProfile, install: bool| {
        run(
            &h,
            &h.join("state"),
            Some(profile),
            &A {
                agent: CLAUDE.into(),
                confirm: true,
            },
            install,
            false,
            false,
        )
        .unwrap()
    };
    run_with(&full, true);
    let installed: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    assert!(installed["hooks"]["Notification"].as_array().unwrap().len() == 2);
    // A later profile no longer lists Notification: its handler is still in the file.
    let mut slimmer = full.clone();
    slimmer.events.retain(|e| e.event != "Notification");
    let removed = run_with(&slimmer, false);
    assert_eq!(removed["applied"], true);
    assert!(
        removed["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["event"] == "Notification" && c["action"] == "removed"),
        "{removed}"
    );
    let back: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    assert_eq!(back, theirs);
    assert_eq!(run_with(&slimmer, false)["would_change"], false);
}

#[test]
fn a_reinstall_under_a_smaller_profile_drops_the_event_it_no_longer_lists() {
    let h = tmp("dropped-event-reinstall");
    let full = prof(CODEX).unwrap();
    let f = target(&full, &h);
    let run_with = |profile: &HookProfile, install: bool| {
        run(
            &h,
            &h.join("state"),
            Some(profile),
            &A {
                agent: CODEX.into(),
                confirm: true,
            },
            install,
            false,
            false,
        )
        .unwrap()
    };
    run_with(&full, true);
    let dropped = full.events[0].event.clone();
    let mut smaller = full.clone();
    smaller.events.remove(0);
    run_with(&smaller, true);
    let doc: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    assert!(doc["hooks"].get(&dropped).is_none(), "{doc}");
    assert_eq!(run_with(&smaller, true)["would_change"], false);
}

fn report_fits(r: &Value) -> bool {
    seyal_protocol::frame::check_request("pane.report", r).is_ok()
}

#[test]
fn a_hook_report_is_always_one_control_frame_and_keeps_what_the_rule_reads() {
    let profile = prof(CLAUDE).unwrap();
    let mut payload = serde_json::Map::new();
    for i in 0..40 {
        payload.insert(format!("z{i:02}"), json!("é".repeat(5000)));
    }
    payload.insert("notification_type".into(), json!("permission_prompt"));
    payload.insert("message".into(), json!("Allow Edit?"));
    payload.insert("last_assistant_message".into(), json!("r".repeat(8000)));
    let payload = Value::Object(payload);
    assert!(bound_fields(&payload).to_string().len() > 64 * 1024);
    let needed = || fields_read(&profile, "Stop");
    let report = hook_report("p1", CLAUDE, "Stop", &payload, needed).unwrap();
    assert!(report_fits(&report));
    let sent = &report["hook"]["fields"];
    assert_eq!(sent["last_assistant_message"], "r".repeat(8000));
    // The rest is whatever room is left: smallest first, never over the frame.
    assert!(sent.as_object().unwrap().len() >= 2, "{sent}");
    let m = map_event(&profile, "Stop", sent).unwrap();
    assert_eq!(m.reply.as_deref().map(str::len), Some(8000));

    // A needed field that is too big alone is cut rather than dropping the report.
    let huge = json!({"a": "x".repeat(30_000), "b": "y".repeat(30_000), "c": "z".repeat(30_000)});
    let report = hook_report("p1", CLAUDE, "Stop", &huge, || {
        vec!["a".into(), "b".into(), "c".into()]
    })
    .unwrap();
    assert!(report_fits(&report));
    assert!(report["hook"]["fields"]["a"].as_str().unwrap().len() > 1000);

    // Small payloads are sent whole and never ask what is needed.
    let small = json!({"message": "hi"});
    let report = hook_report("p1", CLAUDE, "Stop", &small, || panic!("asked")).unwrap();
    assert_eq!(report["hook"]["fields"], small);

    // Nothing fits an event name that is itself over the frame.
    assert!(hook_report("p1", CLAUDE, &"e".repeat(70_000), &small, Vec::new).is_none());
}

/// What the daemon maps a sent report by: only the fields the event's rules read.
fn daemon_view(profile: &HookProfile, event: &str, sent: &Value) -> Value {
    Value::Object(bound_named(sent, &fields_read(profile, event)))
}

#[test]
fn a_field_the_rule_reads_is_kept_past_the_forwarded_field_cap() {
    let profile = prof(CLAUDE).unwrap();
    let mut payload = serde_json::Map::new();
    // Forty short fields that sort before the one the rule reads: past the cap of 32.
    for i in 0..40 {
        payload.insert(format!("a{i:02}"), json!("x"));
    }
    payload.insert("notification_type".into(), json!("permission_prompt"));
    let payload = Value::Object(payload);
    assert!(!bounded(&payload).1, "the generic bound leaves fields out");
    assert!(bound_fields(&payload).get("notification_type").is_none());
    let mut asked = false;
    let report = hook_report("p1", CLAUDE, "Notification", &payload, || {
        asked = true;
        fields_read(&profile, "Notification")
    })
    .unwrap();
    assert!(
        asked,
        "a payload past the field cap asks what the rule reads"
    );
    assert!(report_fits(&report));
    let sent = &report["hook"]["fields"];
    assert_eq!(sent["notification_type"], "permission_prompt");
    let m = map_event(
        &profile,
        "Notification",
        &daemon_view(&profile, "Notification", sent),
    )
    .unwrap();
    assert_eq!(m.state, State::Blocked);
    assert_eq!(m.wait.unwrap()["kind"], "approval");
}

#[test]
fn running_tasks_listed_after_many_finished_ones_still_count_as_background_work() {
    let profile = prof(CLAUDE).unwrap();
    let mut tasks: Vec<Value> = (0..100)
        .map(|i| json!({"type": "bash", "status": "completed", "description": format!("old {i}")}))
        .collect();
    tasks.push(json!({"type": "monitor", "status": "running", "description": "tail -f log"}));
    let payload = json!({"background_tasks": tasks});
    let forwarded = bound_fields(&payload);
    assert_eq!(
        forwarded["background_tasks"].as_array().unwrap().len(),
        1,
        "finished entries are left out before the cap"
    );
    let report = hook_report("p1", CLAUDE, "Stop", &payload, || panic!("asked")).unwrap();
    let sent = &report["hook"]["fields"];
    let w = map_event(&profile, "Stop", &daemon_view(&profile, "Stop", sent))
        .unwrap()
        .wait
        .unwrap();
    assert_eq!(
        (w["kind"].as_str(), w["background"]["count"].as_u64()),
        (Some("background"), Some(1))
    );
    assert_eq!(w["detail"], "tail -f log");
    // More running tasks than the cap: the 32 kept are all running ones.
    let many: Vec<Value> = (0..40)
        .map(|_| json!({"type": "bash", "status": "completed"}))
        .chain((0..40).map(|_| json!({"type": "bash", "status": "running"})))
        .collect();
    let kept = bound_fields(&json!({"background_tasks": many}));
    let kept = kept["background_tasks"].as_array().unwrap();
    assert_eq!(kept.len(), MAX_TASKS);
    assert!(kept.iter().all(|t| t["status"] == "running"));
}

#[test]
fn a_needed_task_list_keeps_a_running_task_when_the_report_is_cut() {
    let profile = prof(CLAUDE).unwrap();
    // Control characters are escaped six bytes each: far over one frame once serialized.
    let wide = "\u{1}".repeat(MAX_TASK_TEXT);
    let tasks: Vec<Value> = (0..MAX_TASKS)
        .map(|_| json!({"type": "bash", "status": "running", "description": wide, "summary": wide}))
        .collect();
    let payload = json!({"background_tasks": tasks,
        "last_assistant_message": "\u{1}".repeat(MAX_TEXT),
        "transcript_path": "\u{1}".repeat(MAX_TEXT)});
    let report = hook_report("p1", CLAUDE, "Stop", &payload, || {
        fields_read(&profile, "Stop")
    })
    .unwrap();
    assert!(report_fits(&report));
    let sent = &report["hook"]["fields"];
    assert!(!sent["background_tasks"].as_array().unwrap().is_empty());
    let m = map_event(&profile, "Stop", &daemon_view(&profile, "Stop", sent)).unwrap();
    assert_eq!(m.wait.unwrap()["kind"], "background");
}

#[test]
fn the_daemon_maps_from_the_named_fields_alone_as_from_the_whole_payload() {
    let payloads = [
        json!({"notification_type": "permission_prompt", "message": "m", "transcript_path": "/t"}),
        json!({"notification_type": "elicitation_dialog"}),
        json!({"notification_type": "idle_prompt"}),
        json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
        json!({"background_tasks": [{"type": "bash", "status": "running", "description": "d"}],
            "last_assistant_message": "done"}),
        json!({"error_details": "429", "error": "rate_limit"}),
        json!({}),
    ];
    for agent in KINDS {
        let profile = prof(agent).unwrap();
        for event in profile.events.iter().map(|e| e.event.as_str()) {
            for p in &payloads {
                assert_eq!(
                    map_event(&profile, event, &daemon_view(&profile, event, p)),
                    map_event(&profile, event, p),
                    "{agent} {event} {p}"
                );
            }
        }
    }
}

#[test]
fn the_fields_a_profile_reads_for_an_event_are_listed_once() {
    let profile = prof(CLAUDE).unwrap();
    let got = fields_read(&profile, "Stop");
    assert!(got.contains(&"transcript_path".to_string()));
    let mut unique = got.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), got.len());
    assert_eq!(
        fields_read(&profile, "NoSuchEvent"),
        vec!["transcript_path".to_string()]
    );
}

fn shared_profile(events: &[(&str, &str)]) -> HookProfile {
    HookProfile {
        settings: vec![".shared-agents".into(), "hooks.json".into()],
        events: events
            .iter()
            .map(|(event, report)| crate::agents::manifest::HookEvent {
                event: (*event).into(),
                report: (*report).into(),
            })
            .collect(),
        rules: Vec::new(),
        transcript_field: None,
    }
}

/// Two kinds whose profiles name one settings file with disjoint events. Both report `working`
/// on an event, whose command is the same text for every kind.
fn two_kinds() -> [(&'static str, HookProfile); 2] {
    [
        (
            "alpha",
            shared_profile(&[("Begin", "working"), ("AskA", "hook")]),
        ),
        (
            "beta",
            shared_profile(&[("Start", "working"), ("AskB", "hook")]),
        ),
    ]
}

fn edit(home: &Path, kind: &str, profile: &HookProfile, install: bool, shared: bool) -> Value {
    run(
        home,
        &home.join("state"),
        Some(profile),
        &A {
            agent: kind.into(),
            confirm: true,
        },
        install,
        false,
        shared,
    )
    .unwrap()
}

/// Drops the kind from every ownership record, as a ledger written before kinds were recorded.
fn forget_ledger_kinds(home: &Path) {
    for entry in std::fs::read_dir(home.join("state/hook-ownership")).unwrap() {
        let path = entry.unwrap().path();
        let mut records: Vec<Value> =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for record in &mut records {
            assert!(
                record.as_object_mut().unwrap().remove("kind").is_some(),
                "{record}"
            );
        }
        std::fs::write(&path, serde_json::to_vec(&records).unwrap()).unwrap();
    }
}

fn ledger_kinds(home: &Path) -> Vec<Value> {
    std::fs::read_dir(home.join("state/hook-ownership"))
        .unwrap()
        .flat_map(|entry| {
            serde_json::from_slice::<Vec<Value>>(&std::fs::read(entry.unwrap().path()).unwrap())
                .unwrap()
        })
        .map(|record| record["kind"].clone())
        .collect()
}

/// The kinds the ledger records a claim for on `event`, sorted.
fn ledger_owners(home: &Path, event: &str) -> Vec<String> {
    let mut owners: Vec<String> = std::fs::read_dir(home.join("state/hook-ownership"))
        .unwrap()
        .flat_map(|entry| {
            serde_json::from_slice::<Vec<Value>>(&std::fs::read(entry.unwrap().path()).unwrap())
                .unwrap()
        })
        .filter(|record| record["event"] == event)
        .filter_map(|record| record["kind"].as_str().map(str::to_owned))
        .collect();
    owners.sort();
    owners
}

/// The `(event, action)` of each change an edit reports.
fn actions(result: &Value) -> Vec<(String, String)> {
    result["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["event"].as_str().unwrap().to_owned(),
                c["action"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// Two kinds whose profiles name one settings file and install the same `report done` handler
/// for the same event, each with one event of its own.
fn overlapping_kinds() -> [(&'static str, HookProfile); 2] {
    [
        (
            "alpha",
            shared_profile(&[("Begin", "working"), ("Stop", "done")]),
        ),
        (
            "beta",
            shared_profile(&[("Stop", "done"), ("AskB", "hook")]),
        ),
    ]
}

#[test]
fn an_identical_handler_two_kinds_install_stays_until_the_last_of_them_uninstalls() {
    for first_out in ["alpha", "beta"] {
        let h = tmp(&format!("overlap-{first_out}"));
        let [(alpha, a), (beta, b)] = overlapping_kinds();
        let f = target(&a, &h);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let theirs = json!({"model": "x"});
        std::fs::write(&f, theirs.to_string()).unwrap();
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap();
        edit(&h, alpha, &a, true, true);
        let second = edit(&h, beta, &b, true, true);
        assert!(second.get("kept_user_entries").is_none(), "{second}");
        assert!(
            actions(&second).contains(&("Stop".into(), "shared".into())),
            "{second}"
        );
        let both = read();
        assert_eq!(
            both["hooks"]["Stop"].as_array().unwrap().len(),
            1,
            "one handler serves both: {both}"
        );
        assert_eq!(ledger_owners(&h, "Stop"), [alpha, beta]);
        for (kind, profile) in [(alpha, &a), (beta, &b)] {
            let again = edit(&h, kind, profile, true, true);
            assert_eq!(again["would_change"], false, "{again}");
            assert!(actions(&again).is_empty(), "{again}");
        }
        assert_eq!(read(), both);
        let (last, last_profile, out_profile) = if first_out == alpha {
            (beta, &b, &a)
        } else {
            (alpha, &a, &b)
        };
        let out = edit(&h, first_out, out_profile, false, true);
        assert!(out.get("kept_user_entries").is_none(), "{out}");
        assert!(
            actions(&out).contains(&("Stop".into(), "released".into())),
            "{out}"
        );
        let after = read();
        assert_eq!(
            after["hooks"]["Stop"], both["hooks"]["Stop"],
            "{last} still uses it: {after}"
        );
        assert_eq!(ledger_owners(&h, "Stop"), [last]);
        assert_eq!(
            edit(&h, last, last_profile, true, true)["would_change"],
            false
        );
        let gone = edit(&h, last, last_profile, false, true);
        assert!(
            actions(&gone).contains(&("Stop".into(), "removed".into())),
            "{gone}"
        );
        assert_eq!(read(), theirs);
        assert!(ledger_owners(&h, "Stop").is_empty());
    }
}

#[test]
fn a_claim_that_changes_only_the_ledger_is_previewed_and_recorded() {
    let h = tmp("shared-claim-only");
    let alpha = shared_profile(&[("Stop", "done")]);
    let beta = shared_profile(&[("Stop", "done")]);
    let f = target(&alpha, &h);
    let read = || serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap();
    edit(&h, "alpha", &alpha, true, true);
    let installed = read();
    let preview = run(
        &h,
        &h.join("state"),
        Some(&beta),
        &A {
            agent: "beta".into(),
            confirm: false,
        },
        true,
        false,
        true,
    )
    .unwrap();
    assert_eq!(
        (
            preview["would_change"].as_bool(),
            preview["would_record"].as_bool()
        ),
        (Some(false), Some(true)),
        "{preview}"
    );
    assert_eq!(
        ledger_owners(&h, "Stop"),
        ["alpha"],
        "a dry run records nothing"
    );
    let claimed = edit(&h, "beta", &beta, true, true);
    assert_eq!(claimed["recorded"], true, "{claimed}");
    assert_eq!(read(), installed);
    assert_eq!(ledger_owners(&h, "Stop"), ["alpha", "beta"]);
    assert!(
        edit(&h, "beta", &beta, true, true)
            .get("recorded")
            .is_none()
    );
    let released = edit(&h, "alpha", &alpha, false, true);
    assert_eq!(
        (
            released["would_change"].as_bool(),
            released["recorded"].as_bool()
        ),
        (Some(false), Some(true)),
        "{released}"
    );
    assert_eq!(read(), installed, "beta still uses it");
    edit(&h, "beta", &beta, false, true);
    assert!(read().get("hooks").is_none(), "{}", read());
}

#[test]
fn kinds_sharing_a_settings_file_keep_each_others_hooks_through_reinstall_and_uninstall() {
    let h = tmp("shared-kinds");
    let [(alpha, a), (beta, b)] = two_kinds();
    let f = target(&a, &h);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let theirs =
        json!({"hooks": {"Start": [{"hooks": [{"type": "command", "command": "echo mine"}]}]}});
    std::fs::write(&f, theirs.to_string()).unwrap();
    let read = || serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap();
    edit(&h, alpha, &a, true, true);
    edit(&h, beta, &b, true, true);
    let both = read();
    assert!(both["hooks"]["Begin"].is_array(), "{both}");
    assert_eq!(
        both["hooks"]["Start"].as_array().unwrap().len(),
        2,
        "{both}"
    );
    let beta_part = |d: &Value| (d["hooks"]["Start"].clone(), d["hooks"]["AskB"].clone());
    // Reinstalling alpha leaves beta's `report working` alone, though the command is the same.
    assert_eq!(edit(&h, alpha, &a, true, true)["would_change"], false);
    assert_eq!(read(), both);
    let removed = edit(&h, alpha, &a, false, true);
    assert_eq!(removed["applied"], true, "{removed}");
    assert!(removed.get("kept_user_entries").is_none(), "{removed}");
    let after = read();
    assert_eq!(beta_part(&after), beta_part(&both));
    assert!(
        after["hooks"].get("Begin").is_none() && after["hooks"].get("AskA").is_none(),
        "{after}"
    );
    assert_eq!(edit(&h, beta, &b, true, true)["would_change"], false);
    edit(&h, beta, &b, false, true);
    assert_eq!(read(), theirs);
}

#[test]
fn an_older_ledger_without_kinds_is_kept_where_another_kind_shares_the_file() {
    let h = tmp("shared-old-ledger");
    let [(alpha, a), (beta, b)] = two_kinds();
    let f = target(&a, &h);
    let read = || serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap();
    edit(&h, alpha, &a, true, true);
    edit(&h, beta, &b, true, true);
    forget_ledger_kinds(&h);
    let both = read();
    // Alpha's mapped-event record names alpha and is taken back; its `report working` record
    // could be either kind's, so it stays as found. Nothing of beta's is touched.
    let again = edit(&h, alpha, &a, true, true);
    assert_eq!(again["would_change"], false, "{again}");
    assert_eq!(read(), both);
    let kept = again["kept_user_entries"].as_array().unwrap();
    assert!(
        !kept.is_empty() && kept.iter().all(|e| e["event"] == "Begin"),
        "{again}"
    );
    let removed = edit(&h, alpha, &a, false, true);
    assert!(
        removed["ownership_note"]
            .as_str()
            .unwrap()
            .contains("by hand")
    );
    let after = read();
    assert!(after["hooks"].get("AskA").is_none(), "{after}");
    assert_eq!(
        after["hooks"]["Begin"], both["hooks"]["Begin"],
        "ambiguous: left in place"
    );
    assert_eq!(
        (&after["hooks"]["Start"], &after["hooks"]["AskB"]),
        (&both["hooks"]["Start"], &both["hooks"]["AskB"])
    );
}

#[test]
fn an_older_ledger_without_kinds_is_adopted_where_one_kind_uses_the_file() {
    let h = tmp("old-ledger");
    let profile = prof(CLAUDE).unwrap();
    let f = target(&profile, &h);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let theirs = json!({"model": "x"});
    std::fs::write(&f, theirs.to_string()).unwrap();
    edit(&h, CLAUDE, &profile, true, false);
    forget_ledger_kinds(&h);
    let again = edit(&h, CLAUDE, &profile, true, false);
    assert_eq!(again["would_change"], false, "{again}");
    assert!(again.get("kept_user_entries").is_none(), "{again}");
    assert!(
        ledger_kinds(&h).iter().all(|k| *k == CLAUDE),
        "the kind is recorded on first use"
    );
    edit(&h, CLAUDE, &profile, false, false);
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap(),
        theirs
    );
}
