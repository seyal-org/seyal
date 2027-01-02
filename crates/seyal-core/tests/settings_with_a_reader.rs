//! Documented settings that must reach the code they describe: `shell.program` decides which
//! program a new pane starts, and `term.font_fallback` adds one family to the fallback chain.
mod common;

use std::time::{Duration, Instant};

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn a_new_pane_starts_the_program_named_in_shell_program() {
    let dir = common::unique_dir("shell-program");
    let marker = dir.join("started");
    let program = dir.join("my-shell");
    common::write_program(
        &program,
        format!("#!/bin/sh\n: > '{}'\nexec /bin/sh\n", marker.display()),
    );
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "shell.program", "value": program.to_str().unwrap()}),
    )
    .unwrap();
    let ws = rt.call("workspace.create", json!({"name": "p"})).unwrap()["workspace"].clone();
    rt.call("tab.create", json!({"workspace": ws})).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(
            Instant::now() < end,
            "the program named in shell.program never started"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_single_font_fallback_joins_the_chain() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "term.font_fallback", "value": "Example Extra Font"}),
    )
    .unwrap();
    let font = rt.call("font.resolve", json!({})).unwrap();
    let chain = font["fallbacks"].to_string();
    assert!(chain.contains("Example Extra Font"), "{chain}");
}

/// Every documented setting is named in the code that reads it. A key that appears nowhere but
/// in its own definition, its help text and the tests has no reader: it is listed here with the
/// reason, or the test fails. Keys read through a built name (`format!`) cannot be found by
/// spelling, so they are listed with where the name is built.
const WITHOUT_A_LITERAL_READER: &[(&str, &str)] = &[
    (
        "confirm.tab",
        "read as format!(\"confirm.{kind}\") in seyal-term app/overlays.rs",
    ),
    (
        "confirm.workspace",
        "read as format!(\"confirm.{kind}\") in seyal-term app/overlays.rs",
    ),
    (
        "budget.run_tokens",
        "read as format!(\"budget.{level}_tokens\") in usage/mod.rs",
    ),
    (
        "budget.run_enforce",
        "read as format!(\"budget.{level}_enforce\") in usage/mod.rs",
    ),
    (
        "budget.team_tokens",
        "read as format!(\"budget.{level}_tokens\") in usage/mod.rs",
    ),
    (
        "budget.team_enforce",
        "read as format!(\"budget.{level}_enforce\") in usage/mod.rs",
    ),
    (
        "budget.day_tokens",
        "read as format!(\"budget.{level}_tokens\") in usage/mod.rs",
    ),
    (
        "budget.day_enforce",
        "read as format!(\"budget.{level}_enforce\") in usage/mod.rs",
    ),
    (
        "mux.drop_preview_delay_ms",
        "NO READER: the drop preview is also the drop target, so it shows at once; see the report",
    ),
];

fn sources(dir: &std::path::Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if !name.contains("test") {
                sources(&path, out);
            }
        } else if name.ends_with(".rs")
            && !name.contains("test")
            && name != "defs.rs"
            && name != "settings_meta.rs"
        {
            out.push(std::fs::read_to_string(&path).unwrap());
        }
    }
}

#[test]
fn every_documented_setting_has_a_reader() {
    let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let term = core.join("../../seyal-term/src");
    let mut code = Vec::new();
    sources(&core, &mut code);
    sources(&term, &mut code);
    let named = |key: &str| code.iter().any(|text| text.contains(&format!("\"{key}\"")));
    let unread: Vec<&str> = seyal_core::settings::DEFS
        .iter()
        .map(|d| d.key)
        .filter(|key| !named(key))
        .collect();
    for key in &unread {
        assert!(
            WITHOUT_A_LITERAL_READER.iter().any(|(k, _)| k == key),
            "{key} is a documented setting that no code reads: wire it, or list it with the reason"
        );
    }
    for (key, _) in WITHOUT_A_LITERAL_READER {
        assert!(
            unread.contains(key),
            "{key} is read by name now: take it out of the list"
        );
    }
}

/// Every value of `shell.program` that cannot start is ignored: the login shell opens, SHELL is
/// left alone, and `config.issues` names the value and why.
#[test]
fn a_shell_program_that_cannot_start_is_ignored_and_reported() {
    let dir = common::unique_dir("shell-program-bad");
    let no_interpreter = dir.join("nointerp");
    common::write_program(&no_interpreter, "#!/no/such/interpreter\n");
    let not_executable = dir.join("noexec");
    std::fs::write(&not_executable, "#!/bin/sh\n").unwrap();
    for value in [
        "/no/such/shell",
        "zsh-that-is-not-installed",
        "/bin/sh --login",
        "~/bin/zsh",
        "/usr/bin",
        "/etc/hosts",
        no_interpreter.to_str().unwrap(),
        not_executable.to_str().unwrap(),
    ] {
        let rt = Runtime::new();
        rt.call(
            "settings.set",
            json!({"key": "shell.program", "value": value}),
        )
        .unwrap();
        let issues = rt.call("config.issues", json!({})).unwrap();
        let said = issues["issues"].to_string();
        assert!(
            said.contains("shell.program is ignored") && said.contains("login shell"),
            "{value}: {said}"
        );
        let ws = rt.call("workspace.create", json!({"name": "p"})).unwrap()["workspace"].clone();
        let tab = rt
            .call("tab.create", json!({"workspace": ws}))
            .unwrap_or_else(|e| panic!("{value}: tab.create failed: {} {}", e.code, e.message));
        let sid = tab["session"].clone();
        let marker = dir.join(format!("shell-{}", common::unique_id()));
        rt.call(
            "session.send_text",
            json!({"session": sid, "text": format!("echo \"$SHELL\" > '{}'\n", marker.display())}),
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        let seen = loop {
            if let Ok(text) = std::fs::read_to_string(&marker)
                && !text.is_empty()
            {
                break text;
            }
            assert!(
                Instant::now() < end,
                "{value}: the login shell never answered"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(
            !seen.contains(value),
            "{value}: SHELL was changed to {seen}"
        );
    }
}

/// A valid program that ends at once leaves a pane that has ended; the value can still be
/// changed and the next pane starts the login shell again.
#[test]
fn a_program_that_exits_at_once_can_be_replaced() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "shell.program", "value": "/usr/bin/true"}),
    )
    .unwrap();
    assert!(
        rt.call("config.issues", json!({})).unwrap()["issues"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let ws = rt.call("workspace.create", json!({"name": "p"})).unwrap()["workspace"].clone();
    let _ = rt.call("tab.create", json!({"workspace": ws}));
    rt.call("settings.set", json!({"key": "shell.program", "value": ""}))
        .unwrap();
    let tab = rt.call("tab.create", json!({"workspace": ws})).unwrap();
    let sid = tab["session"].clone();
    std::thread::sleep(Duration::from_millis(800));
    let read = rt.call("session.read", json!({"session": sid})).unwrap();
    assert!(
        read["exited"] != json!(true),
        "the login shell must stay: {read}"
    );
}
