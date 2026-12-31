//! Terminal behaviour fixtures through real PTY children: VT conformance, colours, Unicode,
//! mouse and keyboard reporting, cursor, shell integration, scrollback, search, TUI programs and
//! output floods. Each fixture runs a program that draws, then reads the model back.
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    engine::api::{BOLD, ITALIC, STRIKE, UNDERLINE, WIDE},
    runtime::Runtime,
};

static DONE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn rt() -> Arc<Runtime> {
    let r = Runtime::new();
    // The default follows the app theme for the machine's appearance; fixtures need fixed
    // colours.
    r.call(
        "settings.set",
        json!({"key": "term.theme", "value": "graphite"}),
    )
    .unwrap();
    r
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(30));
    }
    panic!("timed out waiting for {what}");
}
fn s(v: &Value) -> String {
    v.as_str().unwrap().to_string()
}

/// A program that prints `bytes` (as printf escapes) then stays alive; returns its session once
/// `READY` is on screen. `cols`x`rows` is the terminal size.
fn draw(r: &Arc<Runtime>, cols: u16, rows: u16, printf: &str) -> String {
    // The program says when it has written everything by creating a file; the output reached the
    // terminal before that, so once the screen stops changing it is complete.
    let done = std::env::temp_dir().join(format!(
        "syfix-{}-{}",
        std::process::id(),
        DONE.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let script = format!("printf '{printf}'; : > {}; sleep 60", done.display());
    let sid = s(&ok(
        r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script], "cols": cols, "rows": rows}),
    )["session"]);
    until("program done", || done.exists());
    let mut last = 0;
    let mut stable = 0;
    until("output to settle", || {
        let g = ok(r, "session.screen", json!({"session": sid}))["generation"]
            .as_u64()
            .unwrap();
        if g == last && g > 0 {
            stable += 1;
        } else {
            stable = 0;
            last = g;
        }
        stable >= 4 && g > 0
    });
    sid
}
fn screen(r: &Arc<Runtime>, sid: &str) -> Value {
    ok(r, "session.screen", json!({"session": sid}))
}
fn rows_text(r: &Arc<Runtime>, sid: &str) -> Vec<String> {
    screen(r, sid)["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row.as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    if c[0].as_str().unwrap().is_empty() {
                        " ".to_string()
                    } else {
                        c[0].as_str().unwrap().to_string()
                    }
                })
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}
fn cell(r: &Arc<Runtime>, sid: &str, row: usize, col: usize) -> Value {
    screen(r, sid)["rows"][row][col].clone()
}
fn wait_text(r: &Arc<Runtime>, sid: &str, text: &str) {
    let w = ok(
        r,
        "session.wait",
        json!({"session": sid, "contains": text, "timeout_ms": 120000}),
    );
    assert_eq!(w["matched"], true, "waiting for {text:?}: {}", w["text"]);
}

// ---- CORE-003: VT conformance ----------------------------------------------------------------

#[test]
fn vt_fixtures_cursor_erase_edit_scroll_wrap_tabs_and_alternate_screen() {
    let r = rt();
    struct Fx(&'static str, &'static str, &'static [&'static str]);
    // (name, printf bytes, the first rows expected after trimming)
    let fixtures = [
        Fx(
            "cursor addressing and relative moves",
            r"\033[2;3HAB\033[1;1HX\033[3;1H\033[2CY",
            &["X", "  AB", "  Y"],
        ),
        Fx(
            "erase to end of line",
            r"AAAAA\r\nBBBBB\033[1;3H\033[K",
            &["AA", "BBBBB"],
        ),
        Fx(
            "erase in display below",
            r"11111\r\n22222\r\n33333\033[2;3H\033[J",
            &["11111", "22"],
        ),
        Fx(
            "erase in display above",
            r"11111\r\n22222\r\n33333\033[2;3H\033[1J",
            &["", "   22", "33333"],
        ),
        Fx(
            "delete and insert characters",
            r"abcdef\033[1;3H\033[2P",
            &["abef"],
        ),
        Fx("insert blanks", r"abcdef\033[1;3H\033[2@", &["ab  cdef"]),
        Fx(
            "insert and delete lines",
            r"1\r\n2\r\n3\033[2;1H\033[L",
            &["1", "", "2", "3"],
        ),
        Fx("delete line", r"1\r\n2\r\n3\033[2;1H\033[M", &["1", "3"]),
        Fx(
            "scroll region keeps the top line",
            r"TOP\033[2;4r\033[2;1Ha\r\nb\r\nc\r\nd\r\ne",
            &["TOP", "c", "d", "e"],
        ),
        Fx(
            "autowrap at the last column",
            r"0123456789ABCDEFGHIJKLMNO",
            &["0123456789ABCDEFGHIJ", "KLMNO"],
        ),
        Fx(
            "autowrap off overwrites the last column",
            r"\033[?7l0123456789ABCDEFGHIJKLMNO\033[?7h",
            &["0123456789ABCDEFGHIO"],
        ),
        Fx(
            "tab stops every eight columns",
            r"a\tb\tc",
            &["a       b       c"],
        ),
        Fx(
            "reverse index scrolls down at the top",
            r"1\r\n2\033[1;1H\033MTOP",
            &["TOP", "1", "2"],
        ),
        Fx(
            "save and restore cursor",
            r"AB\0337\033[3;5HZ\0338C",
            &["ABC", "", "    Z"],
        ),
        Fx("carriage return and backspace", r"abc\rX\bY", &["Ybc"]),
        Fx(
            "repeat character and erase characters",
            r"ab\033[3b\033[1;2H\033[2X",
            &["a  bb"],
        ),
        Fx(
            "cursor next/previous line",
            r"x\033[2Ey\033[1Fz",
            &["x", "z", "y"],
        ),
    ];
    for Fx(name, bytes, want) in fixtures {
        let sid = draw(&r, 20, 6, bytes);
        let got = rows_text(&r, &sid);
        for (i, w) in want.iter().enumerate() {
            assert_eq!(got[i], *w, "{name}: row {i} in {got:?}");
        }
        // Terminals are scarce on a shared machine: release each fixture's.
        ok(&r, "session.close", json!({"session": sid}));
    }
    // The alternate screen shows its own content and gives the main one back.
    let alt = draw(&r, 20, 6, r"MAIN\033[?1049h\033[HALT");
    assert_eq!(screen(&r, &alt)["alt_screen"], true);
    assert!(rows_text(&r, &alt)[0].starts_with("ALT"));
    let back = draw(&r, 20, 6, r"MAIN\033[?1049hALT\033[?1049l");
    assert_eq!(screen(&r, &back)["alt_screen"], false);
    assert!(
        rows_text(&r, &back)[0].starts_with("MAIN"),
        "{:?}",
        rows_text(&r, &back)
    );
    assert!(!rows_text(&r, &back).join("").contains("ALT"));
}

// ---- CORE-012: colours -----------------------------------------------------------------------

fn rgb(c: &Value) -> (u64, u64, u64, u64, u64, u64) {
    (
        c[1].as_u64().unwrap(),
        c[2].as_u64().unwrap(),
        c[3].as_u64().unwrap(),
        c[4].as_u64().unwrap(),
        c[5].as_u64().unwrap(),
        c[6].as_u64().unwrap(),
    )
}

#[test]
fn colours_and_attributes_resolve_for_16_256_and_truecolor_and_follow_theme_changes() {
    let r = rt();
    // No palette of ours at the start, so removing a theme later returns to these colours.
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme", "value": "shell"}),
    );
    let sid = draw(
        &r,
        40,
        4,
        r"\033[31mA\033[91mB\033[38;5;196mC\033[38;5;21mD\033[38;2;10;20;30mE\033[0m\033[48;2;1;2;3mF\033[0mG\033[1;3;4;9mH\033[0m",
    );
    let fg = |col: usize| {
        let c = cell(&r, &sid, 0, col);
        (
            c[1].as_u64().unwrap(),
            c[2].as_u64().unwrap(),
            c[3].as_u64().unwrap(),
        )
    };
    assert_eq!(fg(2), (255, 0, 0), "256-colour 196");
    assert_eq!(fg(3), (0, 0, 255), "256-colour 21");
    assert_eq!(fg(4), (10, 20, 30), "truecolor");
    assert_ne!(fg(0), fg(1), "normal and bright red differ");
    let default_fg = fg(6);
    assert_ne!(fg(0), default_fg);
    let f = rgb(&cell(&r, &sid, 0, 5));
    assert_eq!((f.3, f.4, f.5), (1, 2, 3), "truecolor background");
    let h = cell(&r, &sid, 0, 7)[7].as_u64().unwrap() as u8;
    assert_eq!(
        h & (BOLD | ITALIC | UNDERLINE | STRIKE),
        BOLD | ITALIC | UNDERLINE | STRIKE
    );
    // A theme change moves palette colours and the defaults but never an application's truecolor.
    let before_default_bg = rgb(&cell(&r, &sid, 0, 6)).3;
    let session = r.session(&sid).unwrap();
    session.set_theme(Some(seyal_core::engine::api::Theme::seyal_light()));
    until("theme applied", || {
        rgb(&cell(&r, &sid, 0, 6)).3 != before_default_bg
    });
    assert_eq!(fg(4), (10, 20, 30), "truecolor foreground untouched");
    let f = rgb(&cell(&r, &sid, 0, 5));
    assert_eq!((f.3, f.4, f.5), (1, 2, 3), "truecolor background untouched");
    let light = seyal_core::engine::api::Theme::seyal_light();
    assert_eq!(
        fg(0),
        (
            light.ansi[1].0 as u64,
            light.ansi[1].1 as u64,
            light.ansi[1].2 as u64
        ),
        "palette red follows the theme"
    );
    session.set_theme(None);
    until("theme removed", || {
        rgb(&cell(&r, &sid, 0, 6)).3 == before_default_bg
    });
}

#[test]
fn imported_extended_colours_apply_to_a_live_pty_without_losing_cells() {
    let r = rt();
    ok(
        &r,
        "settings.set",
        json!({"key": "term.cursor_style", "value": "bar"}),
    );
    // Wait for input that Core can send only after it has queued the startup cursor.
    // Clear any initial echo if that input arrived before stty disabled it.
    let script = r#"stty -echo
        IFS= read -r start || exit
        printf '\033[H\033[2J\033[3 q\033[38;5;196mA\033[48;5;255mB\033[0mC\033[38;2;5;10;15mD'
        IFS= read -r reset || exit
        printf '\033[0 q'
        sleep 60"#;
    let sid = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script], "cols": 40, "rows": 4}),
    )["session"]);
    send(&r, &sid, "\r");
    wait_text(&r, &sid, "ABCD");
    let before = screen(&r, &sid);
    assert_eq!(before["cursor_style"], "underline");
    assert_eq!(before["cursor_blink"], true);
    // The live session keeps its own default, even if the setting for new sessions changes.
    ok(
        &r,
        "settings.set",
        json!({"key": "term.cursor_style", "value": "block"}),
    );
    let config = "foreground = navy\nbackground = #e8e8e8\ncursor-color = #abcdef\n\
                  palette = 196=#123456\npalette = 0xff=rgb:ab/cd/ef\npalette = 256=#ffffff";
    let imported = ok(&r, "theme.import", json!({"text": config}));
    let theme = &imported["theme"];
    assert_eq!(theme["palette"]["indexed"]["196"], json!([18, 52, 86]));
    assert_eq!(theme["palette"]["indexed"]["255"], json!([171, 205, 239]));
    assert!(imported["warnings"].to_string().contains("0 to 255"));

    let file = std::env::temp_dir().join("indexed-theme");
    std::fs::write(&file, config).unwrap();
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme_file", "value": file}),
    );
    let resolved = ok(&r, "theme.resolve", json!({}));
    assert_eq!(resolved["theme"], *theme);
    ok(
        &r,
        "session.theme",
        json!({"session": sid, "theme": theme, "cursor_blink": false}),
    );
    until("extended palette applied", || {
        rgb(&cell(&r, &sid, 0, 0)).0 == 18
    });
    let updated = screen(&r, &sid);
    assert_eq!(updated["cursor_style"], "underline");
    assert_eq!(updated["cursor_blink"], true);
    // The program can select the session's original default shape with the new blink setting.
    send(&r, &sid, "\r");
    until("the session's default cursor restored", || {
        let updated = screen(&r, &sid);
        updated["cursor_style"] == "bar" && updated["cursor_blink"] == false
    });
    assert_eq!(rows_text(&r, &sid)[0], "ABCD");
    let (red, green, blue, ..) = rgb(&cell(&r, &sid, 0, 0));
    assert_eq!((red, green, blue), (18, 52, 86));
    let (_, _, _, red, green, blue) = rgb(&cell(&r, &sid, 0, 1));
    assert_eq!((red, green, blue), (171, 205, 239));
    assert_eq!(rgb(&cell(&r, &sid, 0, 2)), (0, 0, 128, 232, 232, 232));
    let (red, green, blue, ..) = rgb(&cell(&r, &sid, 0, 3));
    assert_eq!((red, green, blue), (5, 10, 15));

    // A refused call changes nothing: the bad cursor shape is caught before the theme goes.
    assert_eq!(
        r.call(
            "session.theme",
            json!({"session": sid, "theme": null, "cursor_style": "star"})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    thread::sleep(Duration::from_millis(200));
    assert_eq!(rgb(&cell(&r, &sid, 0, 0)).0, 18, "theme kept");

    ok(&r, "session.theme", json!({"session": sid, "theme": null}));
    until("extended palette removed", || {
        rgb(&cell(&r, &sid, 0, 0)).0 == 255
    });
    assert_eq!(rows_text(&r, &sid)[0], "ABCD");
}

// ---- CORE-006: Unicode -----------------------------------------------------------------------

#[test]
fn unicode_clusters_wide_characters_and_rtl_keep_cursor_and_selection_correct() {
    let r = rt();
    // combining mark, CJK, emoji, ZWJ family, flag, Hebrew (logical order), then a marker.
    let sid = draw(
        &r,
        30,
        4,
        "e\\314\\201|\\346\\227\\245\\346\\234\\254|\\360\\237\\230\\200|\\360\\237\\221\\250\\342\\200\\215\\360\\237\\221\\251\\342\\200\\215\\360\\237\\221\\247|\\360\\237\\207\\257\\360\\237\\207\\265|\\327\\251\\327\\234\\327\\225\\327\\235|Z",
    );
    let row = screen(&r, &sid)["rows"][0].clone();
    let cells: Vec<(String, u8)> = row
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c[0].as_str().unwrap().to_string(),
                c[7].as_u64().unwrap() as u8,
            )
        })
        .collect();
    assert_eq!(
        cells[0].0, "e\u{301}",
        "a combining mark stays on its base: one cell"
    );
    assert_eq!(cells[1].0, "|");
    assert_eq!(cells[2].0, "日");
    assert!(
        cells[2].1 & WIDE != 0 && cells[3].0.is_empty(),
        "wide glyph then its spacer"
    );
    assert_eq!(cells[4].0, "本");
    // 日本 occupies columns 2..6; the emoji after '|' is wide too.
    assert_eq!(cells[6].0, "|");
    assert_eq!(cells[7].0, "😀");
    assert!(cells[7].1 & WIDE != 0);
    // The ZWJ family is one grapheme in one wide cell.
    assert_eq!(cells[10].0, "👨\u{200d}👩\u{200d}👧");
    assert!(cells[10].1 & WIDE != 0);
    // The flag pair is one wide cell; Hebrew keeps logical order, one cell per letter.
    let flag = cells
        .iter()
        .position(|c| c.0 == "🇯🇵")
        .expect("flag is a single cluster");
    let heb = cells.iter().position(|c| c.0 == "ש").expect("hebrew");
    assert_eq!(cells[heb + 1].0, "ל");
    assert!(flag < heb);
    let z = cells.iter().position(|c| c.0 == "Z").unwrap();
    // The cursor sits just after the last drawn cell: every earlier width was counted correctly.
    let cur = screen(&r, &sid)["cursor"].clone();
    assert_eq!(
        (cur["x"].as_u64(), cur["y"].as_u64()),
        (Some(z as u64 + 1), Some(0)),
        "every width was counted"
    );
    // Selection never splits a wide glyph or a cluster: starting on the spacer half still selects
    // the whole character.
    ok(
        &r,
        "session.select",
        json!({"session": sid, "select": {"Start": {"x": 3, "y": 0, "unit": "Cell"}}}),
    );
    ok(
        &r,
        "session.select",
        json!({"session": sid, "select": {"Extend": {"x": 3, "y": 0}}}),
    );
    until("cjk selection", || {
        ok(&r, "session.selection", json!({"session": sid}))["text"]
            .as_str()
            .is_some_and(|t| t.contains('日'))
    });
    ok(
        &r,
        "session.select",
        json!({"session": sid, "select": {"Start": {"x": 0, "y": 0, "unit": "Cell"}}}),
    );
    ok(
        &r,
        "session.select",
        json!({"session": sid, "select": {"Extend": {"x": 0, "y": 0}}}),
    );
    until("cluster selection", || {
        ok(&r, "session.selection", json!({"session": sid}))["text"].as_str() == Some("e\u{301}")
    });
    // Word selection on a CJK ideograph takes the run it is in, as it does for letters.
    ok(
        &r,
        "session.select",
        json!({"session": sid, "select": {"Start": {"x": 4, "y": 0, "unit": "Word"}}}),
    );
    thread::sleep(Duration::from_millis(300));
    let got = ok(&r, "session.selection", json!({"session": sid}))["text"].clone();
    // Whole characters, never half: the blank second cell of a wide one does not end the word.
    assert_eq!(got, "日本", "word selection on a wide glyph");
}

// ---- CORE-001: a real PTY with a login shell, job control, resize and modes --------------------

fn send(r: &Arc<Runtime>, sid: &str, text: &str) {
    ok(
        r,
        "session.send_text",
        json!({"session": sid, "text": text}),
    );
}

#[test]
fn a_real_pty_runs_a_login_shell_with_job_control_resize_signals_and_terminal_modes() {
    let r = rt();
    // The default program is the user's login shell on a controlling terminal. What makes it a
    // login shell is that the login startup files run. zsh and fish are started as `-zsh` /
    // `-fish`; with shell integration bash starts as `bash --rcfile <integration>` (bash ignores
    // --rcfile in login mode), whose script sources /etc/profile and the first user profile
    // itself, so there `$0` has no dash but the profile has run.
    let home = common::root().join("h");
    assert_eq!(
        std::env::var_os("HOME").as_deref(),
        Some(home.as_os_str()),
        "HOME is the test root's, never the real one"
    );
    std::fs::create_dir_all(&home).unwrap();
    for name in [".bash_profile", ".zprofile", ".profile"] {
        std::fs::write(
            home.join(name),
            "SEYAL_LOGIN_PROFILE=ran; export SEYAL_LOGIN_PROFILE\n",
        )
        .unwrap();
    }
    let sid = s(&ok(&r, "session.create", json!({"cols": 80, "rows": 24}))["session"]);
    send(
        &r,
        &sid,
        "printf '%s=%s PROFILE=%s TTY=%s\\n' ARG0 \"$0\" \"$SEYAL_LOGIN_PROFILE\" \"$(tty)\"\n",
    );
    wait_text(&r, &sid, "TTY=/dev/");
    let text = ok(&r, "session.read", json!({"session": sid}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    let line = text
        .lines()
        .find(|l| l.starts_with("ARG0="))
        .expect("reply line");
    assert!(
        line.starts_with("ARG0=-") || line.contains("PROFILE=ran"),
        "a login shell has a leading dash or has run the login profile: {line}"
    );
    assert!(
        line.contains("TTY=/dev/") && !line.contains("not a tty"),
        "{line}"
    );
    // Resize reaches the kernel's window size.
    ok(
        &r,
        "session.resize",
        json!({"session": sid, "cols": 100, "rows": 30}),
    );
    send(&r, &sid, "printf 'SIZE=%s\\n' \"$(stty size)\"\n");
    wait_text(&r, &sid, "SIZE=30 100");
    // Terminal modes the shell set are readable (canonical input, echo, signals).
    send(
        &r,
        &sid,
        "printf 'MODES=%s\\n' \"$(stty -a | tr -s ' ;' '\\n\\n' | grep -x -e icanon -e isig -e echo | tr '\\n' ',')\"\n",
    );
    wait_text(&r, &sid, "\nMODES=");
    let modes = ok(&r, "session.read", json!({"session": sid}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    let m = modes
        .lines()
        .rev()
        .find(|l| l.starts_with("MODES="))
        .unwrap_or("")
        .to_string();
    for want in ["icanon", "isig", "echo"] {
        assert!(m.contains(want), "{want} in {m:?}; screen: {modes}");
    }
}

#[test]
fn job_control_interrupts_the_foreground_job_not_the_shell_and_resize_signals_programs() {
    let r = rt();
    let sid = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-i"], "cols": 80, "rows": 24}),
    )["session"]);
    send(&r, &sid, "sleep 300\n");
    thread::sleep(Duration::from_millis(400));
    // Ctrl-C goes to the foreground process group: the sleep dies, the shell prompt returns.
    ok(
        &r,
        "session.send_key",
        json!({"session": sid, "key": "c", "ctrl": true}),
    );
    send(&r, &sid, "echo STILL-HERE-$((20+22))\n");
    wait_text(&r, &sid, "STILL-HERE-42");
    // A background job does not take the terminal; jobs lists it.
    send(&r, &sid, "sleep 200 &\n");
    // (Not `jobs | grep`: dash runs `jobs` in a subshell with an empty job table.)
    send(&r, &sid, "jobs\n");
    wait_text(&r, &sid, "Running");
    let listed = ok(&r, "session.read", json!({"session": sid}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        listed
            .lines()
            .any(|l| l.contains("Running") && l.contains("sleep 200")),
        "jobs lists the background sleep: {listed}"
    );
    // A program that traps the window-change signal hears about a resize.
    let w = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "trap 'echo WINCH-SEEN' WINCH; echo ARMED; while :; do sleep 0.1; done"], "cols": 80, "rows": 24}),
    )["session"]);
    wait_text(&r, &w, "ARMED");
    ok(
        &r,
        "session.resize",
        json!({"session": w, "cols": 90, "rows": 20}),
    );
    wait_text(&r, &w, "WINCH-SEEN");
}

// ---- CORE-005: full-screen programs pass through untouched ---------------------------------------

fn which(name: &str) -> bool {
    std::process::Command::new("/bin/sh")
        .args(["-c", &format!("command -v {name} >/dev/null 2>&1")])
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn full_screen_programs_use_the_alternate_screen_get_their_keys_and_exit_cleanly() {
    let r = rt();
    let file = std::env::temp_dir().join(format!("syfix-{}-pager.txt", std::process::id()));
    std::fs::write(
        &file,
        (1..=200)
            .map(|i| format!("pager line {i}\n"))
            .collect::<String>(),
    )
    .unwrap();
    // A pager is on every machine: alternate screen, scrolling keys, and q to leave.
    let p = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["less", "-R", file.to_str().unwrap()], "cols": 60, "rows": 12}),
    )["session"]);
    until("pager on the alternate screen", || {
        screen(&r, &p)["alt_screen"] == true && rows_text(&r, &p)[0].contains("pager line 1")
    });
    ok(&r, "session.send_key", json!({"session": p, "key": "f"}));
    until("scrolled a page", || {
        let top = rows_text(&r, &p)[0].clone();
        top.starts_with("pager line") && top != "pager line 1"
    });
    ok(&r, "session.send_key", json!({"session": p, "key": "q"}));
    until("pager exited", || screen(&r, &p)["exited"] == true);
    // Editors and multiplexers, where installed.
    let mut tried = vec!["less"];
    for (prog, args, quit) in [
        ("vim", vec!["-u", "NONE", "-n"], ":q!\r"),
        ("nvim", vec!["-u", "NONE", "-n"], ":q!\r"),
        ("htop", vec![], "q"),
    ] {
        if !which(prog) {
            common::skipped(&format!(
                "{prog} is not installed; its alternate-screen case was not run"
            ));
            continue;
        }
        tried.push(prog);
        let mut argv = vec![prog.to_string()];
        argv.extend(args.iter().map(|a| a.to_string()));
        let sid = s(&ok(
            &r,
            "session.create",
            json!({"argv": argv, "cols": 80, "rows": 24}),
        )["session"]);
        until(&format!("{prog} on the alternate screen"), || {
            screen(&r, &sid)["alt_screen"] == true
        });
        send(&r, &sid, quit);
        until(&format!("{prog} quit"), || {
            screen(&r, &sid)["exited"] == true
        });
        let code = ok(&r, "session.read", json!({"session": sid}))["exit_code"].clone();
        assert_eq!(code, 0, "{prog} exits cleanly");
    }
    if which("tmux") {
        tried.push("tmux");
        let sid = s(&ok(
            &r,
            "session.create",
            json!({"argv": ["tmux", "-L", &format!("syfix{}", std::process::id()), "-f", "/dev/null", "new-session"], "cols": 80, "rows": 24}),
        )["session"]);
        until("tmux up", || {
            screen(&r, &sid)["alt_screen"] == true
                || rows_text(&r, &sid).iter().any(|l| !l.is_empty())
        });
        send(&r, &sid, "echo TMUX-OK-$((6*7))\r");
        wait_text(&r, &sid, "TMUX-OK-42");
        send(&r, &sid, "exit\r");
        until("tmux exited", || screen(&r, &sid)["exited"] == true);
    }
    eprintln!("exercised: {tried:?}");
    // Nothing core adds reaches the program: only the keys sent arrive, byte for byte.
    let cat = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "stty raw -echo; echo ready; exec cat -v"], "cols": 40, "rows": 6}),
    )["session"]);
    wait_text(&r, &cat, "ready");
    send(&r, &cat, "AB");
    ok(
        &r,
        "session.resize",
        json!({"session": cat, "cols": 50, "rows": 8}),
    );
    r.session(&cat).unwrap().focus(false);
    r.session(&cat).unwrap().focus(true);
    send(&r, &cat, "CD");
    wait_text(&r, &cat, "ABCD");
    let shown = ok(&r, "session.read", json!({"session": cat}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        !shown.contains("^["),
        "no escape or report bytes were added to the program's input: {shown}"
    );
}

// ---- CORE-009/010: mouse and paste reporting -----------------------------------------------------

#[test]
fn wheel_reaches_a_real_pty_as_mouse_arrows_or_no_bytes() {
    let r = rt();
    for (modes, lines, expected) in [
        ("1049;1007;1000;1006h", -1, "^[[<80;5;3M"),
        ("1049;1007;1002;1006h", 1, "^[[<81;5;3M"),
        ("1049;1007;1003;1006h", -1, "^[[<80;5;3M"),
        ("1049;1007h", -1, "^[[A"),
        ("1049h\\033[?1007l", -1, ""),
        ("1007h", -1, ""),
    ] {
        let script = format!("stty raw -echo; printf '\\033[?{modes}ready\\r\\n'; exec cat -v");
        let sid = s(&ok(
            &r,
            "session.create",
            json!({"argv":["/bin/sh","-c",script],"cols":40,"rows":6}),
        )["session"]);
        wait_text(&r, &sid, "ready");
        let mut params = json!({"session":sid,"lines":lines});
        if modes.contains("1006") {
            params["x"] = json!(4);
            params["y"] = json!(2);
            params["mods"] = json!({"shift":false,"ctrl":true,"alt":false,"logo":false});
        }
        ok(&r, "session.wheel", params);
        send(&r, &sid, "done");
        wait_text(&r, &sid, "done");
        assert_eq!(rows_text(&r, &sid)[1], format!("{expected}done"), "{modes}");
    }
}

fn reader(r: &Arc<Runtime>, prelude: &str) -> String {
    let script = format!("printf '{prelude}'; stty raw -echo; echo ready; exec cat -v");
    let sid = s(&ok(
        r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script], "cols": 120, "rows": 8}),
    )["session"]);
    wait_text(r, &sid, "ready");
    until("modes visible", || true);
    thread::sleep(Duration::from_millis(250));
    sid
}
fn mouse(
    r: &Arc<Runtime>,
    sid: &str,
    action: &str,
    button: Option<&str>,
    x: u16,
    y: u16,
    mods: Value,
) {
    ok(
        r,
        "session.mouse",
        json!({"session": sid, "event": {"action": action, "button": button, "x": x, "y": y, "mods": mods}}),
    );
}
const NO_MODS: fn() -> Value =
    || json!({"shift": false, "ctrl": false, "alt": false, "logo": false});

#[test]
fn programs_receive_the_mouse_they_asked_for_with_modifiers_and_nothing_otherwise() {
    let r = rt();
    // SGR mouse reporting (1000 + 1006).
    let sid = reader(&r, "\\033[?1000h\\033[?1006h");
    assert_eq!(
        screen(&r, &sid)["mouse"],
        true,
        "the client is told the program wants the mouse"
    );
    mouse(&r, &sid, "Press", Some("Left"), 4, 2, NO_MODS());
    mouse(&r, &sid, "Release", Some("Left"), 4, 2, NO_MODS());
    wait_text(&r, &sid, "^[[<0;5;3M");
    wait_text(&r, &sid, "^[[<0;5;3m");
    mouse(
        &r,
        &sid,
        "Press",
        Some("Right"),
        0,
        0,
        json!({"shift": false, "ctrl": true, "alt": false, "logo": false}),
    );
    wait_text(&r, &sid, "^[[<18;1;1M");
    mouse(
        &r,
        &sid,
        "Press",
        Some("Left"),
        1,
        1,
        json!({"shift": false, "ctrl": false, "alt": true, "logo": false}),
    );
    wait_text(&r, &sid, "^[[<8;2;2M");
    mouse(&r, &sid, "Press", Some("WheelUp"), 3, 3, NO_MODS());
    wait_text(&r, &sid, "^[[<64;4;4M");
    // Motion without a button is not reported in mode 1000.
    mouse(&r, &sid, "Motion", None, 7, 7, NO_MODS());
    thread::sleep(Duration::from_millis(300));
    assert!(
        !ok(&r, "session.read", json!({"session": sid}))["text"]
            .as_str()
            .unwrap()
            .contains(";8;8")
    );
    // A program that did not ask gets nothing, and the client is told it may select text instead.
    let plain = reader(&r, "");
    assert_eq!(screen(&r, &plain)["mouse"], false);
    mouse(&r, &plain, "Press", Some("Left"), 4, 2, NO_MODS());
    send(&r, &plain, "X");
    wait_text(&r, &plain, "X");
    assert!(
        !ok(&r, "session.read", json!({"session": plain}))["text"]
            .as_str()
            .unwrap()
            .contains("^[["),
        "no mouse bytes reached the program"
    );
    // Turning the mode off at run time stops reports.
    let off = reader(&r, "\\033[?1000h\\033[?1006h\\033[?1000l");
    assert_eq!(screen(&r, &off)["mouse"], false);
}

#[test]
fn bracketed_paste_follows_the_live_mode_and_keeps_multiline_text_intact() {
    let r = rt();
    let on = reader(&r, "\\033[?2004h");
    until("mode visible to core", || {
        ok(&r, "session.paste", json!({"session": on, "text": "probe"}))["bracketed"] == true
    });
    ok(
        &r,
        "session.paste",
        json!({"session": on, "text": "line1\nline2\n"}),
    );
    wait_text(&r, &on, "^[[200~line1");
    wait_text(&r, &on, "line2");
    let text = ok(&r, "session.read", json!({"session": on}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.contains("^[[201~"), "{text}");
    // An end marker hidden in pasted text cannot end the paste early.
    ok(
        &r,
        "session.paste",
        json!({"session": on, "text": "a\u{1b}[201~rm -rf /\n"}),
    );
    wait_text(&r, &on, "rm -rf /");
    let text = ok(&r, "session.read", json!({"session": on}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        text.matches("^[[201~").count(),
        3,
        "one end marker per paste: {text}"
    );
    // Without the mode, multiline text is held back for confirmation, not sent.
    let off = reader(&r, "");
    let w = ok(
        &r,
        "session.paste",
        json!({"session": off, "text": "x\ny\n"}),
    );
    assert_eq!(
        (w["needs_confirm"].as_bool(), w["sent"].as_bool()),
        (Some(true), Some(false))
    );
    thread::sleep(Duration::from_millis(200));
    assert!(
        !ok(&r, "session.read", json!({"session": off}))["text"]
            .as_str()
            .unwrap()
            .contains('x'),
        "nothing was typed"
    );
}

#[test]
fn the_cursor_settings_are_the_default_of_every_terminal_and_change_live() {
    let r = rt();
    let c = |sid: &str| {
        let v = screen(&r, sid);
        (
            v["cursor_style"].as_str().unwrap().to_string(),
            v["cursor_blink"].as_bool().unwrap(),
        )
    };
    ok(
        &r,
        "settings.set",
        json!({"key": "term.cursor_style", "value": "bar"}),
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "term.cursor_blink", "value": false}),
    );
    let s = draw(&r, 20, 4, "x");
    assert_eq!(
        c(&s),
        ("bar".into(), false),
        "a new terminal starts with the settings"
    );
    // A program's own choice wins while it lasts; resetting goes back to the setting.
    let own = draw(&r, 20, 4, r"\033[3 q");
    assert_eq!(c(&own), ("underline".into(), true));
    let back = draw(&r, 20, 4, r"\033[3 q\033[0 q");
    assert_eq!(c(&back), ("bar".into(), false));
    // A change reaches the terminals that already run.
    ok(
        &r,
        "session.theme",
        json!({"session": s, "cursor_style": "underline", "cursor_blink": true}),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while c(&s) != ("underline".to_string(), true) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(c(&s), ("underline".into(), true));
    // The app sends the setting when it first draws a pane: the program's choice stays.
    ok(
        &r,
        "session.theme",
        json!({"session": own, "cursor_style": "block", "cursor_blink": false}),
    );
    // A second request is answered after the first was applied.
    ok(
        &r,
        "session.send_text",
        json!({"session": own, "text": "x"}),
    );
    wait_text(&r, &own, "x");
    assert_eq!(c(&own), ("underline".into(), true));
    assert_eq!(
        r.call(
            "session.theme",
            json!({"session": s, "cursor_style": "star"})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
}

// ---- CORE-017: cursor ------------------------------------------------------------------------------

#[test]
fn cursor_shape_blink_and_visibility_follow_the_program_and_default_back() {
    let r = rt();
    let c = |sid: &str| {
        let v = screen(&r, sid);
        (
            v["cursor_style"].as_str().unwrap().to_string(),
            v["cursor_blink"].as_bool().unwrap(),
            v["cursor"].is_null(),
        )
    };
    let default = draw(&r, 20, 4, "x");
    let d = c(&default);
    assert_eq!(d.0, "block", "the default shape");
    let bar = draw(&r, 20, 4, r"\033[5 q");
    assert_eq!(c(&bar), ("bar".into(), true, false), "blinking bar");
    let under = draw(&r, 20, 4, r"\033[4 q");
    assert_eq!(
        c(&under),
        ("underline".into(), false, false),
        "steady underline"
    );
    let block = draw(&r, 20, 4, r"\033[2 q");
    assert_eq!(c(&block), ("block".into(), false, false), "steady block");
    // DECSCUSR 0 goes back to the default the person configured, not to a fixed shape.
    let back = draw(&r, 20, 4, r"\033[5 q\033[0 q");
    assert_eq!((c(&back).0, c(&back).1), (d.0.clone(), d.1));
    let hidden = draw(&r, 20, 4, r"\033[?25l");
    assert!(c(&hidden).2, "a hidden cursor is not reported");
    let shown = draw(&r, 20, 4, r"\033[?25l\033[?25h");
    assert!(!c(&shown).2);
}

// ---- CORE-019/020/026: titles, shell integration, prompts -----------------------------------------

/// A shell loop that reports OSC 133 marks and the directory, like a shell with integration on.
const MARKED: &str = r#"printf '\033]7;file://localhost/tmp\007'; while :; do printf '\033]133;A\007$ '; read l || exit; printf '\033]133;C\007'; eval "$l"; printf '\033]133;D;%d\007' $?; done"#;

#[test]
fn titles_are_normalised_and_shell_integration_reports_only_what_it_saw() {
    let r = rt();
    // A program's title cannot carry controls or grow without bound.
    let long = "t".repeat(500);
    let t = draw(
        &r,
        40,
        4,
        &format!(r"\033]0;ti\033[2Jtle\007x\033]2;{long}\007"),
    );
    let title = screen(&r, &t)["title"].as_str().unwrap().to_string();
    assert!(
        title.chars().count() <= 200 && !title.chars().any(char::is_control),
        "{title:?}"
    );
    // Without integration nothing is invented: no cwd, no exit status, no prompts.
    let plain = draw(&r, 40, 4, "hello");
    let v = screen(&r, &plain);
    assert!(v["cwd"].is_null() && v["last_exit"].is_null());
    assert_eq!(v["commands_finished"], 0);
    let p = ok(&r, "session.prompts", json!({"session": plain}));
    assert_eq!(
        (
            p["available"].as_bool(),
            p["prompts"].as_array().unwrap().len()
        ),
        (Some(false), 0)
    );
    assert_eq!(
        ok(
            &r,
            "session.prompt_jump",
            json!({"session": plain, "direction": "previous"})
        )["moved"],
        false
    );
    // With integration the directory, exit status and prompts are reported.
    let sid = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", MARKED], "cols": 40, "rows": 6}),
    )["session"]);
    wait_text(&r, &sid, "$");
    for cmd in ["true", "false", "echo hi", "(exit 3)"] {
        send(&r, &sid, &format!("{cmd}\n"));
    }
    until("four commands finished", || {
        screen(&r, &sid)["commands_finished"].as_u64() == Some(4)
    });
    let v = screen(&r, &sid);
    assert_eq!(v["last_exit"], 3);
    assert_eq!(v["cwd"], "/tmp");
    let p = ok(&r, "session.prompts", json!({"session": sid}));
    assert_eq!(p["available"], true);
    assert!(p["prompts"].as_array().unwrap().len() >= 2);
    // The manual label and the program's title stay separate from the shell's directory.
    let ws = s(&ok(&r, "workspace.create", json!({"name": "w"}))["workspace"]);
    let tab = ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh", "-c", MARKED]}),
    );
    wait_text(&r, &s(&tab["session"]), "$");
    until("cwd reported", || {
        ok(&r, "pane.titles", json!({"tab": tab["tab"]}))[0]["cwd"] == "/tmp"
    });
    ok(
        &r,
        "pane.title",
        json!({"pane": tab["pane"], "title": "my label"}),
    );
    let row = ok(&r, "pane.titles", json!({"tab": tab["tab"]}))[0].clone();
    assert_eq!(
        (
            row["source"].as_str(),
            row["title"].as_str(),
            row["cwd"].as_str()
        ),
        (Some("manual"), Some("my label"), Some("/tmp"))
    );
}

#[test]
fn prompt_navigation_scrolls_between_prompts_and_never_reaches_the_program() {
    let r = rt();
    let sid = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", MARKED], "cols": 40, "rows": 5}),
    )["session"]);
    wait_text(&r, &sid, "$");
    for n in 1..=12 {
        send(&r, &sid, &format!("echo marker-{n}\n"));
    }
    until("all ran", || {
        screen(&r, &sid)["commands_finished"].as_u64() == Some(12)
    });
    let top_line = |v: &Value| {
        v["scroll"]["history"].as_u64().unwrap() - v["scroll"]["offset"].as_u64().unwrap()
    };
    let live = top_line(&screen(&r, &sid));
    assert!(live > 0, "history exists");
    assert_eq!(
        ok(
            &r,
            "session.prompt_jump",
            json!({"session": sid, "direction": "previous"})
        )["moved"],
        true
    );
    until("scrolled up", || top_line(&screen(&r, &sid)) < live);
    let first = top_line(&screen(&r, &sid));
    assert_eq!(
        ok(
            &r,
            "session.prompt_jump",
            json!({"session": sid, "direction": "previous"})
        )["moved"],
        true
    );
    until("scrolled further", || top_line(&screen(&r, &sid)) < first);
    // Forward again returns toward the live screen; past the last prompt it is the live screen.
    for _ in 0..40 {
        if ok(
            &r,
            "session.prompt_jump",
            json!({"session": sid, "direction": "next"}),
        )["moved"]
            == false
        {
            break;
        }
    }
    until("back at the live screen", || {
        top_line(&screen(&r, &sid)) == live
    });
    assert!(ok(&r, "session.send_key", json!({"session": sid, "key": "x"})).is_null());
    assert_eq!(
        r.call(
            "session.prompt_jump",
            json!({"session": sid, "direction": "sideways"})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
}

// ---- CORE-023/025: scrollback, reflow and search --------------------------------------------------

#[test]
fn history_is_bounded_reflows_on_resize_and_the_alternate_screen_has_none() {
    let r = rt();
    let script = "i=1; while [ $i -le 3000 ]; do echo \"row-$i wide-text-to-force-a-wrap-when-the-terminal-is-narrow\"; i=$((i+1)); done; echo END; sleep 60";
    let sid = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script], "cols": 100, "rows": 10}),
    )["session"]);
    wait_text(&r, &sid, "END");
    let history = |v: &Value| v["scroll"]["history"].as_u64().unwrap();
    let wide = history(&screen(&r, &sid));
    assert!(wide > 1000, "history kept: {wide}");
    let all = ok(
        &r,
        "pane.capture",
        json!({"session": sid, "scope": "all", "unwrap": true}),
    );
    assert!(
        all["text"].as_str().unwrap().contains("row-1 wide-text"),
        "oldest line kept"
    );
    // Narrowing reflows: the same lines now need more rows, and unwrapped text is unchanged.
    ok(
        &r,
        "session.resize",
        json!({"session": sid, "cols": 30, "rows": 10}),
    );
    until("reflowed", || history(&screen(&r, &sid)) > wide);
    let narrow = ok(
        &r,
        "pane.capture",
        json!({"session": sid, "scope": "all", "unwrap": true}),
    );
    assert!(
        narrow["text"]
            .as_str()
            .unwrap()
            .contains("row-1 wide-text-to-force-a-wrap-when-the-terminal-is-narrow\n"),
        "lines rejoined across the reflow"
    );
    // The alternate screen has no history of its own; the main screen's comes back after.
    let alt = draw(
        &r,
        40,
        5,
        r"a\nb\nc\nd\ne\nf\ng\033[?1049h1\n2\n3\n4\n5\n6\n7\n8",
    );
    assert_eq!(screen(&r, &alt)["alt_screen"], true);
    assert_eq!(
        history(&screen(&r, &alt)),
        0,
        "alternate screen: nothing to scroll back to"
    );
    // History is bounded: a flood of unique long lines cannot grow it past the byte limit.
    let flood = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "yes 0123456789012345678901234567890123456789012345678901234567890123456789 | head -c 40000000; echo FLOODED; sleep 60"], "cols": 80, "rows": 10}),
    )["session"]);
    wait_text(&r, &flood, "FLOODED");
    let kept = history(&screen(&r, &flood));
    assert!(
        kept < 400_000,
        "bounded history, not 40 MB of rows: {kept} rows"
    );
    let cap = ok(
        &r,
        "pane.capture",
        json!({"session": flood, "scope": "all", "max_bytes": 1_000_000}),
    );
    assert!(cap["text"].as_str().unwrap().len() <= 1_000_000);
}

#[test]
fn find_steps_through_matches_wraps_reveals_on_request_and_handles_none() {
    let r = rt();
    let script = "i=1; while [ $i -le 60 ]; do if [ $((i % 10)) -eq 0 ]; then echo \"needle at $i\"; else echo \"hay $i\"; fi; i=$((i+1)); done; echo END; sleep 60";
    let sid = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script], "cols": 40, "rows": 6}),
    )["session"]);
    wait_text(&r, &sid, "END");
    let find = |p: Value| {
        let mut a = json!({"session": sid, "query": "needle"})
            .as_object()
            .unwrap()
            .clone();
        a.extend(p.as_object().unwrap().clone());
        ok(&r, "session.find", Value::Object(a))
    };
    let first = find(json!({}));
    assert_eq!(first["matches"], 6);
    let (i0, line0) = (
        first["index"].as_i64().unwrap(),
        first["match"]["line"].as_u64().unwrap(),
    );
    // Without reveal nothing moves: scroll position and selection stay.
    let before = screen(&r, &sid)["scroll"].clone();
    let next = find(json!({"current": i0}));
    assert_eq!(next["index"], (i0 + 1) % 6);
    assert!(next["match"]["line"].as_u64().unwrap() != line0);
    assert_eq!(screen(&r, &sid)["scroll"], before);
    // Walking forward past the last wraps to the first; previous from the first wraps to the last.
    let wrapped = find(json!({"current": 5}));
    assert_eq!(wrapped["index"], 0);
    assert_eq!(
        find(json!({"current": 0, "direction": "previous"}))["index"],
        5
    );
    // Reveal scrolls the view so the match is on screen.
    let shown = find(json!({"current": 0, "reveal": true}));
    assert_eq!(shown["revealed"], true);
    until("match in view", || {
        let v = screen(&r, &sid);
        let top =
            v["scroll"]["history"].as_u64().unwrap() - v["scroll"]["offset"].as_u64().unwrap();
        let line = shown["match"]["line"].as_u64().unwrap();
        (top..top + 6).contains(&line)
    });
    assert!(shown["viewport_row"].is_number());
    // Case, no match and empty query are all explicit.
    assert_eq!(
        find(json!({"query": "NEEDLE"}))["matches"],
        6,
        "case-insensitive by default"
    );
    assert_eq!(
        find(json!({"query": "NEEDLE", "case_sensitive": true}))["matches"],
        0
    );
    let none = find(json!({"query": "zzz-not-there"}));
    assert_eq!(
        (
            none["matches"].as_i64(),
            none["match"].is_null(),
            none["index"].is_null()
        ),
        (Some(0), true, true)
    );
    assert_eq!(
        r.call("session.find", json!({"session": sid, "query": ""}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert_eq!(
        r.call(
            "session.find",
            json!({"session": sid, "query": "needle", "current": 99})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
}

// ---- CORE-030: output floods and slow clients --------------------------------------------------------

#[test]
fn a_flood_of_output_stays_bounded_keeps_input_responsive_and_snapshots_recover() {
    let r = rt();
    let other = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "stty raw -echo; echo up; exec cat"], "cols": 40, "rows": 6}),
    )["session"]);
    wait_text(&r, &other, "up");
    let flood = s(&ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "yes 'flood-line-0123456789' | head -c 300000000; echo FLOOD-DONE; cat"], "cols": 100, "rows": 30}),
    )["session"]);
    wait_text(&r, &flood, "flood-line");
    // While the flood runs, another session answers promptly and reads stay fast.
    let mut worst = Duration::ZERO;
    for i in 0..5 {
        let started = Instant::now();
        send(&r, &other, &format!("ping{i}"));
        wait_text(&r, &other, &format!("ping{i}"));
        let _ = ok(&r, "session.screen", json!({"session": flood}));
        worst = worst.max(started.elapsed());
        assert!(
            screen(&r, &flood)["rows"].as_array().unwrap().len() == 30,
            "a snapshot is always whole"
        );
    }
    assert!(
        worst < Duration::from_secs(5),
        "round trip under flood: {worst:?}"
    );
    // Input to the flooding session itself is accepted and the flood can be interrupted.
    send(&r, &flood, "\u{3}");
    ok(
        &r,
        "session.send_key",
        json!({"session": flood, "key": "c", "ctrl": true}),
    );
    // Memory stays bounded: the process does not hold the flood.
    let rss = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    let kb: u64 = String::from_utf8_lossy(&rss.stdout)
        .trim()
        .parse()
        .unwrap_or(0);
    assert!(kb < 1_500_000, "resident {kb} KiB after a 300 MB flood");
    // After the flood ends the final screen is published (nothing stuck in a queue).
    until("flood over", || {
        send(&r, &flood, "\n");
        rows_text(&r, &flood)
            .iter()
            .any(|l| l.contains("FLOOD-DONE"))
            || screen(&r, &flood)["exited"] == true
    });
}
