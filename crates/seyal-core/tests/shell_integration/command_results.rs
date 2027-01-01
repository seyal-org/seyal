use super::*;

#[test]
fn command_results_zsh_use_shell_text_and_retained_output() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/zsh");
    let mut rc = std::fs::OpenOptions::new()
        .append(true)
        .open(fx.home.join(".zshrc"))
        .unwrap();
    use std::io::Write as _;
    writeln!(
        rc,
        "RPROMPT='RIGHT PROMPT'; PROMPT=$'top line\\n%F{{green}}{PROMPT_TEXT}%f'"
    )
    .unwrap();
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, PROMPT_TEXT);
    let empty = ok(&fx.rt, "session.command_results", json!({"session": sid}));
    assert_eq!(empty["items"], json!([]));

    let line = "x".repeat(400);
    let command = format!(
        "{{\n\tprintf '\\033[31m%s\\033[0m\\n' 'été';\n\tprintf '%s\\n' '{line}';\n\tfalse;\n}}"
    );
    send(&fx.rt, &sid, &command);
    until("finished command", || {
        ok(&fx.rt, "session.command_results", json!({"session": sid}))["items"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    });
    let result = ok(
        &fx.rt,
        "session.copy_command",
        json!({"session": sid, "part":"both"}),
    );
    assert_eq!(result["text"], format!("{command}\nété\n{line}"));
    assert_eq!(result["lines"], 7);
    assert_eq!(result["result"]["exit"], 1);
    assert_eq!(result["result"]["output_lines"], 2);

    send(
        &fx.rt,
        &sid,
        "awk 'BEGIN {for (i=1; i<=10000; i++) print i}'",
    );
    until("10,000 lines", || {
        fx.rt
            .call("session.copy_command", json!({"session": sid}))
            .is_ok_and(|result| result["lines"] == 10000)
    });
    let result = ok(&fx.rt, "session.copy_command", json!({"session": sid}));
    let text = result["text"].as_str().unwrap();
    assert_eq!(text.lines().next(), Some("1"));
    assert_eq!(text.lines().last(), Some("10000"));
    assert_eq!(text.lines().count(), 10000);
    assert_eq!(result["beginning_gone"], false);
}

#[test]
fn command_results_unintegrated_pane_has_no_results() {
    let rt = Runtime::new();
    let s = ok(
        &rt,
        "session.create",
        json!({"argv":["/bin/sh", "-c", "printf 'plain program\\n'; sleep 10"]}),
    );
    let sid = s["session"].as_str().unwrap();
    wait_text(&rt, sid, "plain program");
    let list = ok(&rt, "session.command_results", json!({"session": sid}));
    assert_eq!(list, json!({"items":[]}));
    assert_eq!(
        rt.call("session.copy_command", json!({"session": sid}))
            .unwrap_err()
            .code,
        "command_unavailable"
    );
}

#[test]
fn command_results_report_pruned_beginning_and_enforce_the_session_grant() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/zsh");
    ok(
        &fx.rt,
        "settings.set",
        json!({"key":"term.scrollback_bytes", "value":100_000}),
    );
    ok(
        &fx.rt,
        "privacy.config",
        json!({"redact":["copy-private-fixture"]}),
    );
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());
    send(
        &fx.rt,
        &sid,
        "awk 'BEGIN {for (i=1; i<=20000; i++) print i, \"copy-private-fixture\"}'",
    );
    until("trimmed command result", || {
        !ok(&fx.rt, "session.command_results", json!({"session": sid}))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    });
    let result = ok(
        &fx.rt,
        "session.copy_command",
        json!({"session":sid,"part":"both"}),
    );
    assert_eq!(result["beginning_gone"], true);
    assert!(result["result"]["output_start"].is_null());
    let copied = result["text"].as_str().unwrap();
    assert!(!copied.contains("copy-private-fixture"));
    assert!(copied.ends_with("20000 ***"));
    assert_eq!(
        copied.lines().count(),
        result["lines"].as_u64().unwrap() as usize
    );
    assert!(result["lines"].as_u64().unwrap() < 20_001);
    let chosen = result["result"]["id"].as_u64().unwrap();

    use seyal_core::access::{Caller, with_caller};
    let other = ok(&fx.rt, "session.create", json!({"argv": ["/bin/sh"]}))["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let grant: Caller =
        serde_json::from_value(json!({"scopes":["read"],"sessions":[sid]})).unwrap();
    with_caller(Some(grant), || {
        let result = ok(
            &fx.rt,
            "session.copy_command",
            json!({"session":sid,"id":chosen}),
        );
        assert_eq!(result["beginning_gone"], true);
        for method in ["session.command_results", "session.copy_command"] {
            let error = fx.rt.call(method, json!({"session": other})).unwrap_err();
            assert_eq!(error.code, "denied");
        }
    });
}
