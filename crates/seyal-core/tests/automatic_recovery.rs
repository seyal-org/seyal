mod common;

use std::{
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    sync::Arc,
    time::Duration,
};

use serde_json::{Value, json};
use seyal_core::access::{Caller, with_caller};
use seyal_core::runtime::Runtime;

fn runtime(dir: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(dir.join("layout.json")))
}

fn action(rt: &Arc<Runtime>, name: &str, args: Value) -> Value {
    rt.call(name, args)
        .unwrap_or_else(|error| panic!("{name}: {error:?}"))
}

fn pane(rt: &Arc<Runtime>) -> Value {
    action(rt, "pane.new", json!({}))
}

fn script(dir: &Path) -> std::path::PathBuf {
    let executable = dir.join("fixture");
    std::fs::write(
        &executable,
        "#!/bin/sh\nprintf '%s\n' \"$*\" >> launches\nexec sleep 600\n",
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    executable
}

fn launches(dir: &Path, count: usize) -> Vec<String> {
    let until = std::time::Instant::now() + Duration::from_secs(8);
    loop {
        let mut seen: Vec<String> = std::fs::read_to_string(dir.join("launches"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect();
        if seen.len() >= count {
            seen.sort();
            return seen;
        }
        assert!(
            std::time::Instant::now() < until,
            "expected {count} starts, saw {seen:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn recovery_refuses_credentials_in_a_separate_flag_argument() {
    let dir = common::unique_dir("automatic-recovery-credential");
    let executable = script(&dir);
    let store = dir.join("more/program-recovery.json");
    let credentials = json!([executable, "--password", "fixture-credential"]);
    let session;
    {
        let rt = runtime(&dir);
        let p = pane(&rt);
        session = p["session"].as_str().unwrap().to_owned();
        let mut request = json!({"pane":p["pane"],"argv":credentials,"cwd":dir,"confirm":true});
        let error = rt.call("resume.recovery", request.clone()).unwrap_err();
        assert_eq!(error.code, "invalid_params");
        assert!(error.message.contains("protected value"));
        assert!(!store.exists());
        request["argv"] = json!([executable, "approved"]);
        action(&rt, "resume.recovery", request);
        rt.shutdown(Duration::from_secs(5));
    }

    // A recipe saved by an older build still has to pass the current check on cold start.
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&store).unwrap()).unwrap();
    saved["plans"][&session]["launch"]["argv"] = credentials;
    std::fs::write(&store, serde_json::to_vec(&saved).unwrap()).unwrap();

    let rt = runtime(&dir);
    rt.cold_restore();
    let sessions = action(&rt, "session.list", json!({}));
    let restored = &sessions.as_array().unwrap()[0];
    assert_eq!(restored["session"], session);
    assert_eq!(restored["origin"], "restored");
    assert_eq!(
        restored["recovery_error"],
        "recovery arguments or folder contain a protected value"
    );
    assert!(!dir.join("launches").exists());
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn cold_restore_starts_selected_programs_and_the_exact_native_conversation() {
    let dir = common::unique_dir("automatic-recovery");
    let executable = script(&dir);
    let program;
    let plain;
    let native;
    let reported;
    {
        let rt = runtime(&dir);
        let profile = format!(
            r#"id = "fixture"
version = "2026.12.26.1"
engine = 1
display = "Recovery fixture"
[detect]
process_names = ["fixture"]
[launch]
command = ["{executable}"]
resume = ["{executable}", "resume", "{{session}}"]
"#,
            executable = executable.display(),
        );
        action(&rt, "agent.manifest_load", json!({"json":profile}));
        program = pane(&rt);
        native = pane(&rt);
        plain = pane(&rt);
        reported = pane(&rt);
        let mut run = json!({"pane":program["pane"],"argv":[executable,"program"],"cwd":dir});
        assert_eq!(
            rt.call("resume.recovery", run.clone()).unwrap_err().code,
            "confirm_required"
        );
        run["confirm"] = json!(true);
        let mut restricted = Caller::full();
        restricted.token = Some("test-token".into());
        assert_eq!(
            with_caller(Some(restricted), || rt.call("resume.recovery", run.clone()))
                .unwrap_err()
                .code,
            "denied"
        );
        action(&rt, "resume.recovery", run);
        action(
            &rt,
            "resume.recovery",
            json!({"pane":native["pane"],"kind":"fixture","id":"saved-123","cwd":dir,"confirm":true}),
        );
        action(
            &rt,
            "resume.allow",
            json!({"set":[{"exe":executable,"flags":[]}]}),
        );
        let row = action(
            &rt,
            "resume.report",
            json!({"session":reported["session"],"exe":executable,"cwd":dir,"args":["reported"]}),
        );
        action(
            &rt,
            "resume.recovery",
            json!({"pane":reported["pane"],"record":row["record"],"confirm":true}),
        );
        action(
            &rt,
            "resume.report",
            json!({"session":reported["session"],"exe":executable,"cwd":dir,"args":["newer"]}),
        );
        assert!(
            !dir.join("launches").exists(),
            "enrolling must not start anything"
        );
        rt.shutdown(Duration::from_secs(5));
    }

    let rt = runtime(&dir);
    rt.cold_restore();
    let restored = action(&rt, "session.list", json!({}));
    assert!(
        restored
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["origin"] == "recovered_program")
            .count()
            == 3,
        "{restored}"
    );
    assert_eq!(
        launches(&dir, 3),
        ["program", "reported", "resume saved-123"]
    );
    rt.cold_restore();
    assert_eq!(
        launches(&dir, 3),
        ["program", "reported", "resume saved-123"]
    );
    let sessions = action(&rt, "session.list", json!({}));
    for (pane, expected) in [
        (&program, "recovered_program"),
        (&native, "recovered_program"),
        (&reported, "recovered_program"),
        (&plain, "restored"),
    ] {
        assert!(
            sessions
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["session"] == pane["session"] && row["origin"] == expected),
            "{sessions}"
        );
    }
    let summary = action(&rt, "restore.summary", json!({}));
    assert_eq!(summary["recovered_programs"], 3);
    assert_eq!(summary["nothing_rerun"], false);
    action(
        &rt,
        "resume.recovery",
        json!({"pane":program["pane"],"off":true,"confirm":true}),
    );
    rt.shutdown(Duration::from_secs(5));
    drop(rt);

    let rt = runtime(&dir);
    rt.cold_restore();
    assert_eq!(
        launches(&dir, 5),
        [
            "program",
            "reported",
            "reported",
            "resume saved-123",
            "resume saved-123"
        ]
    );
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn recovery_uses_the_configured_command_path_and_keeps_the_invocation_alias() {
    let dir = common::unique_dir("automatic-recovery-path");
    let bin = dir.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let executable = bin.join("fixture-target");
    std::fs::write(
        &executable,
        "#!/usr/bin/env seyal-recovery-shell\nprintf '%s %s\\n' \"${0##*/}\" \"$1\" > launches\nexec /bin/sleep 600\n",
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    symlink("fixture-target", bin.join("fixture-alias")).unwrap();
    symlink("/bin/sh", bin.join("seyal-recovery-shell")).unwrap();
    {
        let rt = runtime(&dir);
        action(
            &rt,
            "settings.set",
            json!({"key":"agents.command_path","value":bin}),
        );
        let pane = pane(&rt);
        action(
            &rt,
            "resume.recovery",
            json!({"pane":pane["pane"],"argv":["fixture-alias","with spaces"],"cwd":dir,"confirm":true}),
        );
        rt.shutdown(Duration::from_secs(5));
    }
    let rt = runtime(&dir);
    rt.cold_restore();
    assert_eq!(launches(&dir, 1), ["fixture-alias with spaces"]);
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn recovery_rejects_shared_or_symlinked_choice_files() {
    let dir = common::unique_dir("automatic-recovery-store");
    let executable = script(&dir);
    {
        let rt = runtime(&dir);
        let pane = pane(&rt);
        action(
            &rt,
            "resume.recovery",
            json!({"pane":pane["pane"],"argv":[executable,"never"],"cwd":dir,"confirm":true}),
        );
        rt.shutdown(Duration::from_secs(5));
    }
    let store = dir.join("more/program-recovery.json");
    let moved = dir.join("saved.json");
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o644)).unwrap();
    for symlinked in [false, true] {
        if symlinked {
            std::fs::rename(&store, &moved).unwrap();
            std::fs::set_permissions(&moved, std::fs::Permissions::from_mode(0o600)).unwrap();
            symlink(&moved, &store).unwrap();
        }
        let rt = runtime(&dir);
        rt.cold_restore();
        assert_eq!(
            action(&rt, "session.list", json!({}))[0]["origin"],
            "restored"
        );
        assert_eq!(
            action(&rt, "restore.summary", json!({}))["recovered_programs"],
            0
        );
        assert!(!dir.join("launches").exists());
        rt.shutdown(Duration::from_secs(5));
    }
}

#[test]
fn deleting_or_discarding_a_layout_clears_its_recovery_choices() {
    for (method, args) in [
        (
            "privacy.delete",
            json!({"what":["layout"],"confirm":"delete"}),
        ),
        ("core.stop", json!({"discard":true,"confirm":"discard"})),
    ] {
        let dir = common::unique_dir("automatic-recovery-delete");
        let rt = runtime(&dir);
        rt.set_shutdown_hook(|| {});
        let pane = pane(&rt);
        let recovery = json!({"pane":pane["pane"],"argv":["/bin/sh"],"cwd":dir,"confirm":true});
        action(&rt, "resume.recovery", recovery.clone());
        let store = dir.join("more/program-recovery.json");
        assert!(store.is_file());
        action(&rt, method, args);
        assert!(!store.exists());
        assert_eq!(
            rt.call("resume.recovery", recovery).unwrap_err().code,
            "store_frozen"
        );
        rt.shutdown(Duration::from_secs(5));
    }
}

#[test]
fn uncertainty_and_revocation_fall_back_to_shells() {
    let dir = common::unique_dir("automatic-recovery-refusals");
    let executable = script(&dir);
    let manual;
    let reported;
    {
        let rt = runtime(&dir);
        manual = pane(&rt);
        reported = pane(&rt);
        action(
            &rt,
            "resume.recovery",
            json!({"pane":manual["pane"],"argv":[executable,"manual"],"cwd":dir,"confirm":true}),
        );
        action(
            &rt,
            "resume.allow",
            json!({"set":[{"exe":executable,"flags":["--fixture"]}]}),
        );
        let row = action(
            &rt,
            "resume.report",
            json!({"session":reported["session"],"exe":executable,"cwd":dir,"args":["--fixture"]}),
        );
        action(
            &rt,
            "resume.recovery",
            json!({"pane":reported["pane"],"record":row["record"],"confirm":true}),
        );
        action(
            &rt,
            "resume.allow",
            json!({"set":[{"exe":executable,"flags":[]}]}),
        );
        rt.shutdown(Duration::from_secs(5));
    }
    let store = dir.join("more/program-recovery.json");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&store).unwrap()).unwrap();
    saved["plans"][manual["session"].as_str().unwrap()]["pending"] = json!(true);
    std::fs::write(&store, serde_json::to_vec(&saved).unwrap()).unwrap();

    let rt = runtime(&dir);
    rt.cold_restore();
    let sessions = action(&rt, "session.list", json!({}));
    assert_eq!(sessions.as_array().unwrap().len(), 2);
    assert!(
        sessions
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["origin"] == "restored" && row["recovery_error"].is_string()),
        "{sessions}"
    );
    assert_eq!(
        action(&rt, "restore.summary", json!({}))["recovered_programs"],
        0
    );
    assert!(!dir.join("launches").exists());
    rt.shutdown(Duration::from_secs(5));
}
