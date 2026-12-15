//! F14 compatibility: real programs through the PTY and VT engine (editors, pager, system monitor,
//! git, multiplexer, shells). Each test records `COMPAT-RESULT <id> <pass|not-available>` on stderr
//! (read by `scripts/compat-matrix.sh`). A program that is not installed is recorded as
//! `not-available` and is never counted as a pass.
mod common;
mod probe;

use std::{path::Path, process::Command, sync::Arc};

use probe::{ok, until};
use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn have(p: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {p} >/dev/null")])
        .status()
        .is_ok_and(|s| s.success())
}

fn version(p: &str, flag: &str) -> String {
    Command::new(p)
        .arg(flag)
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .to_string()
        })
        .unwrap_or_default()
}

fn na(id: &str, program: &str) {
    eprintln!("COMPAT-RESULT {id} not-available {program} is not installed here");
    common::skipped(&format!("{id}: {program} is not installed here"));
}

fn pass(id: &str, detail: &str) {
    eprintln!("COMPAT-RESULT {id} pass {detail}");
}

fn start(r: &Arc<Runtime>, argv: &[&str], cols: u16, rows: u16) -> String {
    ok(
        r,
        "session.create",
        json!({"argv": argv, "cols": cols, "rows": rows}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string()
}

fn screen(r: &Arc<Runtime>, sid: &str) -> Value {
    ok(r, "session.screen", json!({"session": sid}))
}

fn text(r: &Arc<Runtime>, sid: &str) -> String {
    ok(r, "session.read", json!({"session": sid}))["text"]
        .as_str()
        .unwrap()
        .to_string()
}

fn send(r: &Arc<Runtime>, sid: &str, t: &str) {
    ok(r, "session.send_text", json!({"session": sid, "text": t}));
}

fn wait_text(r: &Arc<Runtime>, sid: &str, t: &str) {
    let w = ok(
        r,
        "session.wait",
        json!({"session": sid, "contains": t, "timeout_ms": 60000}),
    );
    assert_eq!(w["matched"], true, "waiting for {t:?}: {}", w["text"]);
}

fn wait_file(p: &Path) -> String {
    until(&format!("file {}", p.display()), || {
        std::fs::read_to_string(p).is_ok_and(|s| s.ends_with('\n'))
    });
    std::fs::read_to_string(p).unwrap()
}

fn exit_code(r: &Arc<Runtime>, sid: &str) -> Value {
    until("exit", || screen(r, sid)["exited"] == true);
    ok(r, "session.read", json!({"session": sid}))["exit_code"].clone()
}

/// Vi-family editors: alternate screen, bracketed paste, Unicode, mouse, resize, clean exit.
fn editor(prog: &str) {
    let id = format!("editor-{prog}");
    if !have(prog) {
        return na(&id, prog);
    }
    let r = Runtime::new();
    let dir = common::unique_dir("editor");
    let out = dir.join("out.txt");
    let report = dir.join("report.txt");
    let sid = start(&r, &[prog, "-u", "NONE", "-N", "-n"], 80, 24);
    until("editor on the alternate screen", || {
        screen(&r, &sid)["alt_screen"] == true
    });
    until("bracketed paste enabled by the editor", || {
        ok(&r, "session.paste", json!({"session": sid, "text": ""}))["bracketed"] == true
    });
    // Insert mode, paste (multi-line, Unicode, tab, a pasted escape-looking text), then leave insert
    // mode with Ctrl-\ Ctrl-N (no Esc timing ambiguity) and write the buffer.
    send(&r, &sid, "i");
    let pasted = "first \u{65e5}\u{672c} e\u{301}\n\tsecond line\n[201~ not an end marker";
    ok(&r, "session.paste", json!({"session": sid, "text": pasted}));
    // nvim hands a paste to its core asynchronously, so keys typed at once can overtake it; a
    // person cannot type that fast. Wait until the paste is on screen.
    wait_text(&r, &sid, "not an end marker");
    send(&r, &sid, "\u{1c}\u{e}");
    send(&r, &sid, &format!(":w! {}\r", out.display()));
    let got = wait_file(&out);
    assert_eq!(
        got,
        format!("{pasted}\n"),
        "{prog}: paste must arrive exactly"
    );
    // Resize: the editor must learn the new size.
    ok(
        &r,
        "session.resize",
        json!({"session": sid, "cols": 100, "rows": 30}),
    );
    // The editor handles SIGWINCH asynchronously to its input: ask until it has seen the new size.
    until("editor sees the new size", || {
        let _ = std::fs::remove_file(&report);
        send(
            &r,
            &sid,
            &format!(
                ":call writefile([&columns.' '.&lines],'{}')\r",
                report.display()
            ),
        );
        until("report written", || report.exists());
        std::fs::read_to_string(&report).is_ok_and(|s| s == "100 30\n")
    });
    // Mouse: with mouse=a a click moves the cursor to the clicked cell (SGR mouse reporting).
    let mouse = dir.join("mouse.txt");
    send(&r, &sid, ":set mouse=a\r");
    until("mouse reporting on", || screen(&r, &sid)["mouse"] == true);
    // Start from the last line's end, click the first line's fifth cell. The editor may not have
    // acted on the new mouse option yet, so repeat (idempotent) until it reports the clicked cell.
    let click = |action: &str| {
        ok(
            &r,
            "session.mouse",
            json!({"session": sid, "event": {"action": action, "button": "Left", "x": 4, "y": 0,
                "mods": {"shift": false, "ctrl": false, "alt": false, "logo": false}}}),
        );
    };
    until("the click moved the cursor to line 1, column 5", || {
        let _ = std::fs::remove_file(&mouse);
        send(&r, &sid, "G$");
        click("Press");
        click("Release");
        send(
            &r,
            &sid,
            &format!(
                ":call writefile([line('.').','.virtcol('.')],'{}')\r",
                mouse.display()
            ),
        );
        wait_file(&mouse) == "1,5\n"
    });
    send(&r, &sid, ":q!\r");
    assert_eq!(exit_code(&r, &sid), 0, "{prog} exits cleanly");
    assert_eq!(screen(&r, &sid)["alt_screen"], false);
    pass(&id, &version(prog, "--version"));
}

#[test]
fn nvim_paste_unicode_resize_mouse_and_exit() {
    editor("nvim");
}

#[test]
fn vim_paste_unicode_resize_mouse_and_exit() {
    editor("vim");
}

#[test]
fn less_pages_searches_redraws_after_resize_and_leaves_the_screen_clean() {
    if !have("less") {
        return na("less", "less");
    }
    let r = Runtime::new();
    let file = common::unique_dir("less").join("t.txt");
    std::fs::write(
        &file,
        (1..=300)
            .map(|i| format!("row {i} \u{65e5}\u{672c}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let sid = start(&r, &["less", "-R", file.to_str().unwrap()], 60, 10);
    wait_text(&r, &sid, "row 1 ");
    send(&r, &sid, "/row 150\r");
    wait_text(&r, &sid, "row 150 ");
    ok(
        &r,
        "session.resize",
        json!({"session": sid, "cols": 90, "rows": 20}),
    );
    until("redrawn at the new height", || {
        let t = text(&r, &sid);
        t.contains("row 150 ") && t.lines().count() >= 19 && t.contains("row 168")
    });
    send(&r, &sid, "q");
    assert_eq!(exit_code(&r, &sid), 0);
    assert_eq!(screen(&r, &sid)["alt_screen"], false);
    pass("less", &version("less", "--version"));
}

#[test]
fn git_output_colours_and_a_pager_work_in_a_private_repository() {
    if !have("git") {
        return na("git", "git");
    }
    let r = Runtime::new();
    let repo = common::unique_dir("git");
    let script = format!(
        "cd {d} && git init -q . && git config user.email t@example.invalid && git config user.name t && \
         echo one > a.txt && git add a.txt && git commit -q -m first && echo two >> a.txt && \
         git -c color.ui=always diff; git -c core.pager='less -FRX' log --oneline; echo GIT-DONE; sleep 30",
        d = repo.display()
    );
    let sid = start(&r, &["/bin/sh", "-c", &script], 80, 12);
    wait_text(&r, &sid, "GIT-DONE");
    let s = screen(&r, &sid);
    // The added line "+two" is drawn with a non-default (green) foreground.
    let rows = s["rows"].as_array().unwrap();
    let row = rows
        .iter()
        .find(|row| row[0][0] == "+" && row[1][0] == "t")
        .expect("diff line +two");
    assert_ne!(
        (row[0][1].clone(), row[0][2].clone(), row[0][3].clone()),
        (json!(0), json!(0), json!(0))
    );
    let fg = |c: &Value| (c[1].as_u64(), c[2].as_u64(), c[3].as_u64());
    assert_ne!(
        fg(&row[0]),
        fg(&rows[11][0]),
        "coloured, not the default foreground"
    );
    pass("git", &version("git", "--version"));
}

/// `bottom` says what the program itself draws on the last row once it has seen the new height:
/// a marker text, or (empty) any text at all.
fn tui(prog: &str, argv: &[&str], ready: &[&str], bottom: &str, quit: &str) {
    let id = format!("tui-{prog}");
    if !have(prog) {
        return na(&id, prog);
    }
    let r = Runtime::new();
    let sid = start(&r, argv, 100, 30);
    until(&format!("{prog} drawn"), || {
        let t = text(&r, &sid);
        ready.iter().any(|w| t.contains(w))
    });
    ok(
        &r,
        "session.resize",
        json!({"session": sid, "cols": 120, "rows": 40}),
    );
    // The grid is resized by the action itself; the program has to redraw into the new rows.
    until(&format!("{prog} draws on the new last row"), || {
        let s = screen(&r, &sid);
        let rows = s["rows"].as_array().unwrap();
        rows.len() == 40 && {
            let last: String = rows[39]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c[0].as_str().unwrap())
                .collect();
            if bottom.is_empty() {
                !last.trim().is_empty()
            } else {
                last.contains(bottom)
            }
        }
    });
    send(&r, &sid, quit);
    assert_eq!(exit_code(&r, &sid), 0, "{prog} exits cleanly");
    pass(&id, &version(prog, "--version"));
}

#[test]
fn top_launches_redraws_after_resize_and_quits() {
    // macOS prints "Processes:", procps "Tasks:".
    // Enough background processes that the list fills any height; they end by themselves.
    tui(
        "top",
        &[
            "/bin/sh",
            "-c",
            "i=0; while [ $i -lt 60 ]; do sleep 40 & i=$((i+1)); done; exec top",
        ],
        &["Processes:", "Tasks:"],
        "",
        "q",
    );
}

#[test]
fn htop_launches_redraws_after_resize_and_quits() {
    tui("htop", &["htop"], &["PID", "CPU"], "F10", "q");
}

#[test]
fn tmux_runs_inside_the_terminal_and_a_command_in_it_works() {
    if !have("tmux") {
        return na("tui-tmux", "tmux");
    }
    let r = Runtime::new();
    let sock = format!("f14{}", std::process::id());
    let sid = start(
        &r,
        &[
            "env",
            "-u",
            "TMUX",
            "tmux",
            "-L",
            &sock,
            "-f",
            "/dev/null",
            "new-session",
            "/bin/sh",
        ],
        100,
        30,
    );
    until("tmux up", || {
        text(&r, &sid).contains('$') || screen(&r, &sid)["alt_screen"] == true
    });
    send(&r, &sid, "echo TMUX-$((6*7))\r");
    wait_text(&r, &sid, "TMUX-42");
    ok(
        &r,
        "session.resize",
        json!({"session": sid, "cols": 120, "rows": 40}),
    );
    // The shell inside tmux sees the new size (tmux keeps one row for its status line).
    // tmux applies the resize after it handles SIGWINCH, so one `stty size` right after the
    // resize can still see the old size under load: ask again until the new size shows.
    until("the shell in tmux sees 39 120", || {
        send(&r, &sid, "stty size\r");
        let seen = ok(
            &r,
            "session.wait",
            json!({"session": sid, "contains": "39 120", "timeout_ms": 500}),
        );
        seen["matched"] == true
    });
    send(&r, &sid, "exit\r");
    assert_eq!(exit_code(&r, &sid), 0);
    pass("tui-tmux", &version("tmux", "-V"));
}

/// Interactive shells with no user configuration: prompt, command, resize visible to the shell,
/// Ctrl-C cancels a foreground job, Ctrl-D (EOF) ends the shell with status 0.
fn shell(name: &str, argv: &[&str]) {
    let id = format!("shell-{name}");
    if !have(name) {
        return na(&id, name);
    }
    let r = Runtime::new();
    let dir = common::unique_dir("sh");
    // Input typed before the line editor has set up the terminal can be discarded by the shell
    // itself (zsh flushes typeahead then), so wait for a prompt that the test chose.
    let mut full = vec!["env", "PS1=READY> "];
    full.extend_from_slice(argv);
    let sid = start(&r, &full, 80, 24);
    until("prompt drawn", || {
        let t = text(&r, &sid);
        if name == "fish" {
            !t.trim().is_empty()
        } else {
            t.contains("READY>")
        }
    });
    send(&r, &sid, "printf 'MARK-%d\\n' 42\r");
    wait_text(&r, &sid, "MARK-42");
    ok(
        &r,
        "session.resize",
        json!({"session": sid, "cols": 101, "rows": 31}),
    );
    let f = dir.join("size");
    // `stty size` asks the kernel; nothing depends on the shell tracking SIGWINCH itself.
    send(&r, &sid, &format!("stty size > {}\r", f.display()));
    assert_eq!(wait_file(&f), "31 101\n", "{name}");
    let started = dir.join("started");
    send(
        &r,
        &sid,
        &format!("touch {}; sleep 120\r", started.display()),
    );
    until("job running", || started.exists());
    let prompts = text(&r, &sid).matches("READY>").count();
    // Typeahead sent before the shell has handled the interrupt and drawn its next prompt can be
    // flushed (zsh does), so wait for that prompt (observed) instead of assuming how fast it comes.
    // An interrupt that lands before the job's process exists is lost, so it is sent again every
    // few seconds: at an idle prompt it only redraws the prompt, which is also what is waited for.
    let interrupt = || {
        ok(
            &r,
            "session.send_key",
            json!({"session": sid, "key": "c", "ctrl": true}),
        )
    };
    interrupt();
    if name != "fish" {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(120);
        let mut resent = std::time::Instant::now();
        while text(&r, &sid).matches("READY>").count() <= prompts {
            assert!(
                std::time::Instant::now() < end,
                "{name}: no new prompt after the interrupt; screen:\n{}",
                text(&r, &sid)
            );
            if resent.elapsed() > std::time::Duration::from_secs(3) {
                interrupt();
                resent = std::time::Instant::now();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    // The typed text holds "%d", the output "AFTER-2": only a shell that got its prompt back prints it.
    send(&r, &sid, "printf 'AFTER-%d\\n' 2\r");
    wait_text(&r, &sid, "AFTER-2");
    let before_eof = text(&r, &sid);
    ok(
        &r,
        "session.send_key",
        json!({"session": sid, "key": "d", "ctrl": true}),
    );
    let code = exit_code(&r, &sid);
    assert_eq!(
        code, 0,
        "{name} exits on EOF; screen before EOF:\n{before_eof}"
    );
    pass(&id, &version(name, "--version"));
}

#[test]
fn bash_interactive_session() {
    shell("bash", &["bash", "--noprofile", "--norc", "-i"]);
}

#[test]
fn zsh_interactive_session() {
    shell("zsh", &["zsh", "-f", "-i"]);
}

#[test]
fn fish_interactive_session() {
    shell("fish", &["fish", "--no-config", "-i"]);
}
