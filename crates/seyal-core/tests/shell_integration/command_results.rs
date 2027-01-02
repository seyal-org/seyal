use super::*;

fn append_rc(fixture: &Fixture, name: &str, contents: &str) {
    use std::io::Write as _;
    let mut rc = std::fs::OpenOptions::new()
        .append(true)
        .open(fixture.home.join(name))
        .unwrap();
    writeln!(rc, "{contents}").unwrap();
}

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

fn copy_next(rt: &Arc<Runtime>, sid: &str, after: u64) -> Value {
    let mut copied = None;
    until(&format!("completed command result after {after}"), || {
        copied = rt
            .call("session.copy_command", json!({"session": sid}))
            .ok()
            .filter(|result| result["result"]["id"].as_u64().unwrap() > after);
        copied.is_some()
    });
    copied.unwrap()
}

fn copied_id(copy: &Value) -> u64 {
    copy["result"]["id"].as_u64().unwrap()
}

#[test]
fn command_results_bash_preserve_status_and_user_prompt_hooks() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut tested = Vec::new();
    let search_path = std::env::var_os("PATH").unwrap_or_default();
    let installed = shells()
        .into_iter()
        .map(PathBuf::from)
        .chain(std::env::split_paths(&search_path).map(|dir| dir.join("bash")));
    for shell in installed.filter(|path| path.ends_with("bash")) {
        let Ok(binary) = shell.canonicalize() else {
            continue;
        };
        if tested.contains(&binary) || !binary.is_file() {
            continue;
        }
        tested.push(binary);
        let fx = Fixture::new(shell.to_str().unwrap());
        append_rc(
            &fx,
            ".bash_profile",
            r#"
set +H
HISTCONTROL=ignorespace
PROMPT_COMMAND='printf "bash-prompt-hook=%s\n" "$?"'
"#,
        );
        let (_, sid) = fx.shell_pane(&fx.base, &[]);
        wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());

        let command = "printf 'bash fixture\\n'; sleep 0.1; (exit 7)";
        send(&fx.rt, &sid, command);
        let has_ps0 = Command::new(&shell)
            .args([
                "--noprofile",
                "--norc",
                "-c",
                "(( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) ))",
            ])
            .status()
            .unwrap()
            .success();
        if !has_ps0 {
            wait_text(&fx.rt, &sid, "bash-prompt-hook=7");
            assert_eq!(fx.prompts(&sid)["last_exit"], 7);
            assert_eq!(
                ok(&fx.rt, "session.command_results", json!({"session": sid}))["items"],
                json!([]),
                "{shell:?} keeps the legacy marks without command capture"
            );
            continue;
        }
        let first = copy_next(&fx.rt, &sid, 0);
        assert_eq!(first["text"], "bash fixture", "{shell:?}: {first}");
        assert_eq!(first["result"]["exit"], 7, "{shell:?}: {first}");
        assert!(first["result"]["elapsed_ms"].as_u64().unwrap() >= 50);
        wait_text(&fx.rt, &sid, "bash-prompt-hook=7");
        // Bash recorded this command, so its own text is there to copy.
        assert!(first["result"]["command_unavailable"].is_null(), "{first}");
        let copy_command = || {
            ok(
                &fx.rt,
                "session.copy_command",
                json!({"session": sid, "part": "command"}),
            )["text"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(copy_command(), command);

        let mut previous = copied_id(&first);
        // A line that a leading space kept out of the history has no command text.
        send(&fx.rt, &sid, " printf 'history ignored\\n'");
        let unavailable = copy_next(&fx.rt, &sid, previous);
        assert_eq!(unavailable["text"], "history ignored");
        assert!(unavailable["result"]["command_lines"].is_null());
        assert_eq!(
            unavailable["result"]["command_unavailable"],
            "history_unavailable"
        );
        assert_eq!(
            fx.rt
                .call(
                    "session.copy_command",
                    json!({"session": sid, "part": "command"})
                )
                .unwrap_err()
                .code,
            "command_unavailable"
        );
        previous = copied_id(&unavailable);
        // Bash joins a continued line in its history: the text that ran.
        send(&fx.rt, &sid, "printf '%s\\n' \\\n'multiline history'");
        let multi = copy_next(&fx.rt, &sid, previous);
        assert_eq!(multi["text"], "multiline history");
        assert!(multi["result"]["command_unavailable"].is_null(), "{multi}");
        assert_eq!(copy_command(), "printf '%s\\n' 'multiline history'");
    }
    assert!(!tested.is_empty(), "no real Bash available");
}

/// What Ubuntu 26.04's own startup files do before the user's (`/etc/profile.d`, systemd): put a
/// command substitution in front of PS0's end and add a prompt hook to an array. Here the
/// user's profile stands in for those files, which run at the same moment.
#[test]
fn command_results_bash_survive_ps0_text_added_by_the_system_files() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut tested = 0;
    for shell in shells().into_iter().filter(|p| p.ends_with("bash")) {
        let modern = Command::new(shell)
            .args([
                "--noprofile",
                "--norc",
                "-c",
                "(( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) ))",
            ])
            .status()
            .unwrap()
            .success();
        if !modern {
            continue;
        }
        tested += 1;
        let fx = Fixture::new(shell);
        append_rc(
            &fx,
            ".bash_profile",
            r#"
__system_ps0() { printf '\033]3008;start=1;type=command\033\\'; }
__system_precmd() { :; }
[ -n "$(declare -p PROMPT_COMMAND 2>/dev/null)" ] || PROMPT_COMMAND+=('')
PROMPT_COMMAND+=(__system_precmd)
PS0='$(__system_ps0)'"${PS0:-}"
"#,
        );
        let (_, sid) = fx.shell_pane(&fx.base, &[]);
        wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());
        send(&fx.rt, &sid, "printf 'system ps0\\n'; (exit 3)");
        let first = copy_next(&fx.rt, &sid, 0);
        assert_eq!(first["text"], "system ps0", "{shell}: {first}");
        assert_eq!(first["result"]["exit"], 3, "{shell}: {first}");
    }
    if tested == 0 {
        common::skipped("no Bash 4.4 or later (macOS ships 3.2, which has no PS0)");
    }
}

/// Two bash shells that share one history file (`history -a; history -n` at every prompt): a
/// command that one shell kept out of its history, while it read the other's entry, must never
/// show up as the other shell's command.
#[test]
fn command_results_bash_never_report_a_command_of_another_shell_sharing_the_history() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut tested = 0;
    for shell in shells().into_iter().filter(|p| p.ends_with("bash")) {
        let modern = Command::new(shell)
            .args([
                "--noprofile",
                "--norc",
                "-c",
                "(( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) ))",
            ])
            .status()
            .unwrap()
            .success();
        if !modern {
            continue;
        }
        tested += 1;
        let fx = Fixture::new(shell);
        append_rc(
            &fx,
            ".bash_profile",
            r#"
HISTFILE="$HOME/shared_history"
shopt -s histappend
HISTCONTROL=ignoreboth
PROMPT_COMMAND='history -a; history -n'
"#,
        );
        let (_, a) = fx.shell_pane(&fx.base, &[]);
        let (_, b) = fx.shell_pane(&fx.base, &[]);
        wait_text(&fx.rt, &a, PROMPT_TEXT.trim_end());
        wait_text(&fx.rt, &b, PROMPT_TEXT.trim_end());
        let command_of = |sid: &str| {
            fx.rt
                .call(
                    "session.copy_command",
                    json!({"session": sid, "part": "command"}),
                )
                .map(|r| r["text"].as_str().unwrap_or_default().to_owned())
        };

        send(&fx.rt, &a, "printf 'a1\\n'");
        let first = copy_next(&fx.rt, &a, 0);
        assert_eq!(command_of(&a).unwrap(), "printf 'a1\\n'", "{shell}");
        send(&fx.rt, &b, "printf 'from-b\\n'");
        copy_next(&fx.rt, &b, 0);
        // The other shell's entry is read while this line runs, and the line itself is kept out.
        send(&fx.rt, &a, " history -n");
        let hidden = copy_next(&fx.rt, &a, copied_id(&first));
        assert_eq!(
            command_of(&a).unwrap_err().code,
            "command_unavailable",
            "{shell}: a hidden line took the other shell's command: {hidden}"
        );
        // A line that is recorded but reads the other shell's entries too is not reported either.
        send(&fx.rt, &b, "printf 'from-b-2\\n'");
        send(&fx.rt, &a, "history -n");
        copy_next(&fx.rt, &a, copied_id(&hidden));
        assert_ne!(command_of(&a).ok().as_deref(), Some("printf 'from-b-2\\n'"));
        // The person's own hook moves in front of ours (the profile sourced again): no text at
        // all, and never the other shell's command for a repeat that history did not record.
        let mut last = copied_id(&copy_next(&fx.rt, &a, 0));
        send(
            &fx.rt,
            &a,
            "PROMPT_COMMAND=\"history -a; history -n; ${PROMPT_COMMAND}\"",
        );
        last = copied_id(&copy_next(&fx.rt, &a, last));
        send(&fx.rt, &a, "printf 'repeat\\n'");
        last = copied_id(&copy_next(&fx.rt, &a, last));
        send(&fx.rt, &b, "printf 'secret-of-b\\n'");
        copy_next(&fx.rt, &b, 0);
        send(&fx.rt, &a, "printf 'repeat\\n'");
        last = copied_id(&copy_next(&fx.rt, &a, last));
        assert_eq!(
            command_of(&a).unwrap_err().code,
            "command_unavailable",
            "{shell}: a repeat after the hook moved took another shell's command"
        );
        // A line that adds to the history itself is not reported either.
        send(&fx.rt, &a, " history -s 'other command'");
        copy_next(&fx.rt, &a, last);
        assert!(command_of(&a).is_err());
    }
    if tested == 0 {
        common::skipped("no Bash 4.4 or later (macOS ships 3.2, which has no PS0)");
    }
}

#[test]
fn command_results_zsh_close_before_array_hooks_and_keep_blank_lines() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/zsh");
    append_rc(
        &fx,
        ".zshrc",
        &format!(
            r#"
RPROMPT='RIGHT PROMPT'
PROMPT=$'top line\n{PROMPT_TEXT}'
setopt PROMPT_SP PROMPT_CR KSH_ARRAYS SH_WORD_SPLIT GLOB_SUBST NO_UNSET WARN_CREATE_GLOBAL
PROMPT_EOL_MARK='PARTIAL LINE [MARKER]'
framework_precmd() {{ printf 'framework precmd\n'; }}
user_precmd() {{ printf 'user precmd\n'; }}
precmd_functions=(framework_precmd user_precmd)
"#
        ),
    );
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, "RIGHT PROMPT");
    for expected in ["user precmd", "framework precmd", "top line"] {
        wait_text(&fx.rt, &sid, expected);
    }

    let mut previous = 0;
    for (command, expected, lines, exit) in [
        ("printf 'partial'; (exit 9)", "partial", 1, 9),
        ("printf 'text\\n\\n\\n'", "text\n\n\n", 3, 0),
        ("printf '\\n'", "\n", 1, 0),
        ("true", "", 0, 0),
    ] {
        send(&fx.rt, &sid, command);
        let copied = copy_next(&fx.rt, &sid, previous);
        assert_eq!(copied["text"], expected, "{command}: {copied}");
        assert_eq!(copied["lines"], lines);
        assert_eq!(copied["result"]["output_lines"], lines);
        assert_eq!(copied["result"]["exit"], exit);
        previous = copied_id(&copied);
    }
}

#[test]
fn command_results_zsh_withhold_without_a_prompt_end_mark() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/zsh");
    append_rc(
        &fx,
        ".zshrc",
        "unsetopt PROMPT_PERCENT; PROMPT_EOL_MARK='PARTIAL-LINE-MARKER'; \
         line_init() { :; }; zle -N zle-line-init line_init",
    );
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());

    send(&fx.rt, &sid, "printf 'still %s\\n' visible; (exit 7)");
    wait_text(&fx.rt, &sid, "still visible");
    until("command completion without a prompt end mark", || {
        fx.prompts(&sid)["last_exit"] == 7
    });
    assert_eq!(
        ok(&fx.rt, "session.command_results", json!({"session": sid}))["items"],
        json!([])
    );
}

#[test]
fn command_results_zsh_withhold_when_a_named_precmd_is_present_at_start() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/zsh");
    append_rc(
        &fx,
        ".zshrc",
        "PROMPT_EOL_MARK='PARTIAL-LINE-MARKER'; precmd() { printf 'named hook\n'; }",
    );
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());

    send(&fx.rt, &sid, "printf 'still %s\\n' visible; (exit 7)");
    wait_text(&fx.rt, &sid, "still visible");
    until("command completion after the named hook", || {
        fx.prompts(&sid)["last_exit"] == 7
    });
    assert_eq!(
        ok(&fx.rt, "session.command_results", json!({"session": sid}))["items"],
        json!([])
    );
}

#[test]
fn command_results_zsh_withhold_copy_when_a_later_precmd_prints() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (prompt_sp, label, cleanup) in [
        ("unsetopt PROMPT_SP", "persistent", ""),
        ("unsetopt PROMPT_SP", "once", "; unfunction precmd"),
        ("setopt PROMPT_SP", "native-marker", "; unfunction precmd"),
    ] {
        let fx = Fixture::new("/bin/zsh");
        let (_, sid) = fx.shell_pane(&fx.base, &[]);
        wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());

        send(&fx.rt, &sid, "printf 'before\\n'");
        let before = copy_next(&fx.rt, &sid, 0);
        assert_eq!(before["text"], "before");

        send(
            &fx.rt,
            &sid,
            &format!("{prompt_sp}; precmd() {{ printf 'late-%s\\n' {label}{cleanup}; }}; (exit 9)"),
        );
        wait_text(&fx.rt, &sid, &format!("late-{label}"));
        until("completion after the late hook", || {
            fx.prompts(&sid)["last_exit"] == 9
        });
        assert_eq!(
            fx.rt
                .call("session.copy_command", json!({"session": sid}))
                .unwrap()["result"]["id"],
            before["result"]["id"],
            "{label}"
        );
    }
}

#[test]
fn command_results_zsh_keep_wide_output_through_live_resize_and_redraw() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/zsh");
    append_rc(&fx, ".zshrc", "unsetopt MONITOR BG_NICE");
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());
    let resize = |cols, rows| {
        ok(
            &fx.rt,
            "session.resize",
            json!({"session": sid, "cols": cols, "rows": rows}),
        );
        until("new PTY and VT width", || {
            ok(&fx.rt, "session.screen", json!({"session": sid}))["cols"] == cols
        });
    };

    resize(40, 20);
    let margin = "x".repeat(39);
    send(
        &fx.rt,
        &sid,
        &format!(
            "printf '%s界TAIL\\n' '{margin}'; (printf 'during-%s\\n' background) & wait; read -rs; printf 'last line\\n'"
        ),
    );
    wait_text(&fx.rt, &sid, "during-background");
    resize(60, 30);
    resize(32, 18);
    send(&fx.rt, &sid, "");
    let output = copy_next(&fx.rt, &sid, 0);
    let id = copied_id(&output);
    let expected = format!("{margin}界TAIL\nduring-background\nlast line");
    assert_eq!(output["text"], expected);
    assert_eq!(output["lines"], 3);

    let copy = || {
        ok(
            &fx.rt,
            "session.copy_command",
            json!({"session": sid, "id": id}),
        )
    };
    resize(64, 28);
    assert_eq!(copy()["text"], expected);
    resize(33, 18);
    assert_eq!(copy()["text"], expected);

    press(&fx.rt, &sid, "l", json!({"ctrl": true}));
    send(&fx.rt, &sid, "printf 'after-redraw\\n'");
    let redraw = copy_next(&fx.rt, &sid, id);
    assert_eq!(redraw["text"], "after-redraw");
    assert_eq!(copy()["text"], expected);

    send(&fx.rt, &sid, "clear");
    let cleared = copy_next(&fx.rt, &sid, copied_id(&redraw));
    assert_eq!(cleared["text"], "");
    assert_eq!(cleared["lines"], 0);
}

#[test]
fn command_results_bash_32_leaves_an_existing_debug_trap_alone() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let bash = "/bin/bash";
    if !Command::new(bash)
        .args(["--noprofile", "--norc", "-c", "(( BASH_VERSINFO[0] == 3 ))"])
        .status()
        .is_ok_and(|status| status.success())
    {
        common::skipped("system Bash 3.2 unavailable");
        return;
    }
    let fx = Fixture::new(bash);
    append_rc(
        &fx,
        ".bash_profile",
        r#"trap 'if [[ $BASH_COMMAND == false ]]; then printf "preserved-%s\n" DEBUG; fi' DEBUG"#,
    );
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());
    send(&fx.rt, &sid, "false");
    until("legacy completion mark for false", || {
        fx.prompts(&sid)["last_exit"] == 1
    });
    wait_text(&fx.rt, &sid, "preserved-DEBUG");
    assert_eq!(
        ok(&fx.rt, "session.command_results", json!({"session": sid}))["items"],
        json!([])
    );
}

#[test]
fn command_results_zsh_attribute_nested_and_alternate_screen_work_to_outer_command() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/zsh");
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());
    let list = || ok(&fx.rt, "session.command_results", json!({"session": sid}));

    send(
        &fx.rt,
        &sid,
        "BASH_SILENCE_DEPRECATION_WARNING=1 PS1=\"$(printf 'nested%s ' '>')\" /bin/bash --norc --noprofile -i",
    );
    wait_text(&fx.rt, &sid, "nested>");
    send(&fx.rt, &sid, "printf 'nested-%s\\n' transcript");
    wait_text(&fx.rt, &sid, "nested-transcript");
    assert_eq!(list()["items"], json!([]));
    send(&fx.rt, &sid, "exit 4");
    let outer = copy_next(&fx.rt, &sid, 0);
    assert_eq!(outer["result"]["exit"], 4);
    assert!(s(&outer["text"]).contains("nested-transcript"));
    assert_eq!(outer["untrusted_transcript"], true);
    assert_eq!(list()["items"].as_array().unwrap().len(), 1);

    send(
        &fx.rt,
        &sid,
        "printf '\\033[?1049halt-%s\\n' screen; read -rs; printf '\\033[?1049lvisible\\n'",
    );
    wait_text(&fx.rt, &sid, "alt-screen");
    assert_eq!(list()["items"], json!([]));
    send(&fx.rt, &sid, "");
    let restored = copy_next(&fx.rt, &sid, copied_id(&outer));
    assert_eq!(restored["text"], "visible");
    assert_eq!(list()["items"].as_array().unwrap().len(), 2);
}

#[test]
fn command_results_paged_copy_survives_active_command_and_checks_redaction() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/zsh");
    ok(
        &fx.rt,
        "settings.set",
        json!({"key": "term.scrollback_bytes", "value": 64_000_000}),
    );
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());

    let payload = "abcdefgh".repeat(9);
    send(
        &fx.rt,
        &sid,
        &format!(r#"awk 'BEGIN {{for (i=1; i<=7500; i++) printf "%06d %s\n", i, "{payload}"}}'"#),
    );
    let first = copy_next(&fx.rt, &sid, 0);
    assert_eq!(first["lines"], 7500);
    assert_eq!(first["untrusted_transcript"], true);
    let continuation = json!({
        "session": sid,
        "id": copied_id(&first),
        "part": "output",
        "offset": first["next_offset"].as_u64().expect("next page offset"),
        "revision": first["revision"].as_str().expect("copy revision"),
    });

    send(&fx.rt, &sid, "printf 'blocking-%s\\n' now; read -rs");
    wait_text(&fx.rt, &sid, "blocking-now");
    let second = ok(&fx.rt, "session.copy_command", continuation.clone());
    assert_eq!(second["untrusted_transcript"], true);
    assert!(second["next_offset"].is_null());
    let assembled = format!("{}{}", s(&first["text"]), s(&second["text"]));
    let expected = (1..=7500)
        .map(|n| format!("{n:06} {payload}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        assembled == expected,
        "the continuation must preserve every byte"
    );

    ok(&fx.rt, "privacy.config", json!({"redact": [payload]}));
    assert_eq!(
        fx.rt
            .call("session.copy_command", continuation)
            .unwrap_err()
            .code,
        "command_changed"
    );
    send(&fx.rt, &sid, "");
}

#[test]
fn command_results_pane_environment_cannot_enroll_an_explicit_program() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/bash");
    let pane = ok(
        &fx.rt,
        "pane.split",
        json!({
            "pane": fx.base,
            "dir": "down",
            "argv":["/bin/sh", "-c", "printf 'report-file=%s\n' \"${SEYAL_COMMAND_KEY_FILE-unset}\""],
            "env": {"SEYAL_COMMAND_REPORTS": "1"},
        }),
    );
    wait_text(&fx.rt, &s(&pane["session"]), "report-file=unset");
}
