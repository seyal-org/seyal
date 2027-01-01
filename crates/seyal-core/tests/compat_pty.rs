//! F14 compatibility: byte-exact checks through a real PTY. A child puts its terminal in raw mode
//! and copies whatever it receives to a file, so the assertions compare the exact bytes a program
//! would read (keys, paste, replies to queries, mouse and focus reports, EOF), not a rendering of
//! them. Everything runs in the private environment of `mod common;`.
mod common;
mod probe;

use std::sync::Arc;

use probe::{Probe, ok, show, tmp, until};
use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn sh(r: &Arc<Runtime>, script: &str, cols: u16, rows: u16) -> String {
    ok(
        r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script], "cols": cols, "rows": rows}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string()
}

fn exited(r: &Arc<Runtime>, sid: &str) -> Value {
    until("child exit", || {
        ok(r, "session.screen", json!({"session": sid}))["exited"] == true
    });
    ok(r, "session.read", json!({"session": sid}))
}

// ---- input bytes -------------------------------------------------------------------------------

#[test]
fn typed_text_and_keys_reach_the_program_byte_for_byte() {
    let p = Probe::new("");
    p.send("a\u{e9}\u{65e5}\u{1f642}\t\u{1}\u{7f}");
    p.key("Enter", &[]);
    p.key("Tab", &[]);
    p.key("Escape", &[]);
    p.key("Backspace", &[]);
    p.key("c", &["ctrl"]);
    p.key("Up", &[]);
    p.key("Left", &[]);
    p.key("Home", &[]);
    p.key("Delete", &[]);
    p.key("PageDown", &[]);
    p.key("F5", &[]);
    let want: &[u8] =
        "a\u{e9}\u{65e5}\u{1f642}\t\u{1}\u{7f}\r\t\x1b\x7f\x03\x1b[A\x1b[D\x1b[H\x1b[3~\x1b[6~\x1b[15~"
            .as_bytes();
    assert_eq!(show(&p.received()), show(want));
}

#[test]
fn application_cursor_keys_mode_changes_arrow_bytes_and_resets() {
    let p = Probe::new("\\033[?1h");
    p.key("Up", &[]);
    p.key("Right", &[]);
    assert_eq!(show(&p.received()), show(b"\x1bOA\x1bOC"));
}

#[test]
fn committed_ime_text_arrives_once_in_order_without_loss() {
    // `session.type_text` is what the window sends for a committed composition.
    let p = Probe::new("");
    let commits = [
        "\u{306b}",
        "\u{307b}\u{3093}",
        "\u{3054}",
        "e\u{301}",
        "\u{1f468}\u{200d}\u{1f469}",
    ];
    for c in commits {
        ok(
            &p.rt,
            "session.type_text",
            json!({"session": p.sid, "text": c}),
        );
    }
    let want: String = commits.concat();
    assert_eq!(show(&p.received()), show(want.as_bytes()));
}

// ---- paste ---------------------------------------------------------------------------------------

#[test]
fn bracketed_paste_wraps_exactly_and_an_embedded_end_marker_is_removed() {
    let p = Probe::new("\\033[?2004h");
    let r = ok(
        &p.rt,
        "session.paste",
        json!({"session": p.sid, "text": "l1\nl2\r\n\u{65e5}\t x"}),
    );
    assert_eq!(r["bracketed"], true);
    ok(
        &p.rt,
        "session.paste",
        json!({"session": p.sid, "text": "a\u{1b}[201~b"}),
    );
    let got = p.received();
    let want = "\x1b[200~l1\nl2\r\n\u{65e5}\t x\x1b[201~\x1b[200~a [201~b\x1b[201~"; // the ESC of a hidden end marker becomes a space
    assert_eq!(show(&got), show(want.as_bytes()));
}

#[test]
fn paste_without_the_mode_is_plain_text_and_multiline_waits_for_confirmation() {
    let p = Probe::new("");
    let one = ok(
        &p.rt,
        "session.paste",
        json!({"session": p.sid, "text": "single line"}),
    );
    assert_eq!(one["sent"], true);
    let multi = ok(
        &p.rt,
        "session.paste",
        json!({"session": p.sid, "text": "x\ny"}),
    );
    assert_eq!(multi["needs_confirm"], true);
    // A pasted escape sequence is flagged for confirmation too.
    let esc = ok(
        &p.rt,
        "session.paste",
        json!({"session": p.sid, "text": "\u{1b}[31mred"}),
    );
    assert_eq!(esc["needs_confirm"], true);
    assert_eq!(show(&p.received()), "single line");
    ok(
        &p.rt,
        "session.paste",
        json!({"session": p.sid, "text": "x\ny", "confirm": true}),
    );
    // Without bracketed paste the terminal sends newlines as carriage returns, like Enter.
    assert_eq!(show(&p.received()), show(b"x\ry"));
}

#[test]
fn a_large_multiline_paste_arrives_complete_and_one_over_the_limit_is_refused() {
    let p = Probe::new("\\033[?2004h");
    let body: String = (0..20_000)
        .map(|i| format!("line {i} \u{65e5}\u{672c}\n"))
        .collect();
    assert!(body.len() > 300_000 && body.len() < 1024 * 1024);
    // One message holds 16 KiB: the same paste in one call is refused at the embedded boundary
    // exactly as the socket refuses it, and goes through in bulk chunks.
    let direct =
        p.rt.call("session.paste", json!({"session": p.sid, "text": body}))
            .unwrap_err();
    assert_eq!(direct.code, "too_large");
    assert!(
        p.received().is_empty(),
        "nothing of the refused call was sent"
    );
    seyal_client::bulk::paste(&mut |m, params| p.rt.call(m, params), &p.sid, &body, false)
        .unwrap_or_else(|e| panic!("bulk paste: {} {}", e.code, e.message));
    let want = format!("\x1b[200~{body}\x1b[201~");
    p.wait_len(want.len());
    let got = p.received();
    assert_eq!(got.len(), want.len());
    assert!(got == want.as_bytes(), "large paste differs");
    let huge = "x".repeat(1024 * 1024 + 1);
    let e = seyal_client::bulk::paste(&mut |m, params| p.rt.call(m, params), &p.sid, &huge, false)
        .unwrap_err();
    assert_eq!(e.code, "too_large");
    assert!(
        p.received().is_empty(),
        "nothing of the refused paste was sent"
    );
}

// ---- EOF, exit, closed sessions -------------------------------------------------------------------

#[test]
fn ctrl_d_is_eof_to_a_line_reader_which_exits_cleanly_and_the_session_reports_it() {
    let rt = Runtime::new();
    let file = tmp("eof");
    let sid = sh(&rt, &format!("cat > {}; echo bye", file.display()), 80, 24);
    ok(
        &rt,
        "session.send_text",
        json!({"session": sid, "text": "abc\ndef"}),
    );
    // EOF in the middle of a line flushes it; a second EOF ends the input.
    ok(
        &rt,
        "session.send_key",
        json!({"session": sid, "key": "d", "ctrl": true}),
    );
    ok(
        &rt,
        "session.send_key",
        json!({"session": sid, "key": "d", "ctrl": true}),
    );
    let r = exited(&rt, &sid);
    assert_eq!(r["exit_code"], 0);
    assert!(r["text"].as_str().unwrap().contains("bye"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "abc\ndef");
}

#[test]
fn raw_mode_receives_ctrl_d_as_a_byte_and_exit_codes_and_signals_are_reported() {
    let p = Probe::new("");
    p.key("d", &["ctrl"]);
    assert_eq!(show(&p.received()), show(b"\x04"));
    let rt = Runtime::new();
    let s7 = sh(&rt, "exit 7", 80, 24);
    assert_eq!(exited(&rt, &s7)["exit_code"], 7);
    let sig = sh(&rt, "kill -TERM $$; sleep 5", 80, 24);
    let r = exited(&rt, &sig);
    assert!(
        r["exit_code"].is_number() && r["exit_code"] != 0,
        "a signalled child reports a non-zero code: {r}"
    );
    // Input to a finished session is accepted without error or hang (it goes nowhere).
    let late = rt.call("session.send_text", json!({"session": s7, "text": "x"}));
    assert!(late.is_ok(), "{late:?}");
    assert!(
        rt.call("session.send_text", json!({"session": "s999", "text": "x"}))
            .is_err()
    );
}

// ---- replies to queries ----------------------------------------------------------------------------

#[test]
fn queries_get_the_documented_replies_and_unsupported_ones_get_none() {
    // DA1, DA2, DSR status, DSR cursor at (5,7), DECRQM for bracketed paste, kitty keyboard flags,
    // XTVERSION, DECRQM for cursor visibility and 1049.
    let p = Probe::new(
        "\\033[c\\033[>c\\033[5n\\033[5;7H\\033[6n\\033[?2004$p\\033[?u\\033[>q\\033[?25$p\\033[?1049$p",
    );
    p.wait_len(60);
    // XTVERSION names Seyal and its version (VTX-01), not the embedded parser library.
    let want = format!(
        "\x1b[?62;22c\x1b[>1;1;0c\x1b[0n\x1b[5;7R\x1b[?2004;2$y\x1b[?0u\x1bP>|seyal {}\x1b\\\x1b[?25;1$y\x1b[?1049;2$y",
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(show(&p.received()), show(want.as_bytes()));
    // Size reports need the pixel size of a cell, which a session without a window does not have:
    // silence is the safe fallback, and 19 t (screen size) is not answered at all. The exact
    // replies once a cell size is known are in `engine::vt::tests`.
    let q = Probe::new("\\033[14t\\033[16t\\033[18t\\033[19t");
    assert_eq!(show(&q.received()), "", "no cell size, no size report");
}

#[test]
fn size_reports_through_the_pty_answer_from_the_grid_and_the_cell_size_set_by_resize() {
    // The program waits for one key before asking, so the queries go out after the resizes below.
    let ask_after_resizes = |resizes: &[Value]| {
        let rt = Runtime::new();
        let file = tmp("size-report");
        let script = format!(
            "stty raw -echo; echo ready; head -c1 >/dev/null; printf '\\033[14t\\033[16t\\033[18t'; exec cat > {}",
            file.display()
        );
        let sid = sh(&rt, &script, 80, 24);
        let w = ok(
            &rt,
            "session.wait",
            json!({"session": sid, "contains": "ready", "timeout_ms": 60000}),
        );
        assert_eq!(w["matched"], true, "{w}");
        for r in resizes {
            let mut r = r.clone();
            r["session"] = json!(sid);
            ok(&rt, "session.resize", r);
        }
        ok(
            &rt,
            "session.send_text",
            json!({"session": sid, "text": "x"}),
        );
        let read = || std::fs::read(&file).unwrap_or_default();
        // The three replies end in 't'; wait for the third one.
        until("three size reports", || {
            read().iter().filter(|b| **b == b't').count() >= 3
        });
        show(&read())
    };
    // The cell size comes with the resize: 80x24 cells of 9x18 pixels.
    assert_eq!(
        ask_after_resizes(&[json!({"cols": 80, "rows": 24, "cell_w": 9, "cell_h": 18})]),
        show(b"\x1b[4;432;720t\x1b[6;18;9t\x1b[8;24;80t")
    );
    // A later resize without a cell size keeps the last one, and the reply follows the new grid.
    assert_eq!(
        ask_after_resizes(&[
            json!({"cols": 80, "rows": 24, "cell_w": 9, "cell_h": 18}),
            json!({"cols": 100, "rows": 40}),
        ]),
        show(b"\x1b[4;720;900t\x1b[6;18;9t\x1b[8;40;100t")
    );
}

#[test]
fn mode_reports_follow_set_and_reset() {
    let p = Probe::new(
        "\\033[?2004h\\033[?2004$p\\033[?2004l\\033[?2004$p\\033[?1000h\\033[?1000$p\\033[?1049h\\033[?1049$p",
    );
    p.wait_len(40);
    let want = "\x1b[?2004;1$y\x1b[?2004;2$y\x1b[?1000;1$y\x1b[?1049;1$y";
    assert_eq!(show(&p.received()), show(want.as_bytes()));
}

// ---- focus, mouse, kitty keyboard -----------------------------------------------------------------

#[test]
fn focus_reports_are_sent_only_when_the_program_asked_for_them() {
    let on = Probe::new("\\033[?1004h");
    on.rt.session(&on.sid).unwrap().focus(false);
    on.rt.session(&on.sid).unwrap().focus(true);
    assert_eq!(show(&on.received()), show(b"\x1b[O\x1b[I"));
    let off = Probe::new("");
    off.rt.session(&off.sid).unwrap().focus(false);
    off.rt.session(&off.sid).unwrap().focus(true);
    assert_eq!(show(&off.received()), "");
}

fn click(p: &Probe, action: &str, button: Option<&str>, x: u16, y: u16) {
    ok(
        &p.rt,
        "session.mouse",
        json!({"session": p.sid, "event": {"action": action, "button": button, "x": x, "y": y,
            "mods": {"shift": false, "ctrl": false, "alt": false, "logo": false}}}),
    );
}

#[test]
fn mouse_encodings_and_modes_produce_the_exact_reports() {
    // Default (X10-style) encoding with button tracking: ESC [ M, then button, col, row + 32.
    let x10 = Probe::new("\\033[?1000h");
    click(&x10, "Press", Some("Left"), 4, 2);
    click(&x10, "Release", Some("Left"), 4, 2);
    assert_eq!(show(&x10.received()), show(b"\x1b[M %#\x1b[M#%#"));
    // 1002 reports drag motion with the button held, 1003 reports motion with none.
    let drag = Probe::new("\\033[?1002h\\033[?1006h");
    click(&drag, "Press", Some("Left"), 0, 0);
    click(&drag, "Motion", Some("Left"), 0, 0);
    click(&drag, "Motion", Some("Left"), 1, 0);
    click(&drag, "Motion", Some("Left"), 1, 0);
    click(&drag, "Motion", None, 9, 9);
    click(&drag, "Release", Some("Left"), 1, 0);
    assert_eq!(
        show(&drag.received()),
        show(b"\x1b[<0;1;1M\x1b[<32;2;1M\x1b[<0;2;1m")
    );
    let any = Probe::new("\\033[?1003h\\033[?1006h");
    click(&any, "Motion", None, 9, 9);
    click(&any, "Motion", None, 9, 9);
    assert_eq!(show(&any.received()), show(b"\x1b[<35;10;10M"));
}

#[test]
fn the_kitty_keyboard_protocol_is_negotiated_per_program_and_popped_again() {
    // Push "disambiguate", ask for the flags, press Escape and Ctrl-A, pop, press Escape again.
    let p = Probe::new("\\033[>1u\\033[?u");
    p.wait_len(5);
    p.key("Escape", &[]);
    p.key("a", &["ctrl"]);
    let got = p.received();
    assert_eq!(show(&got), show(b"\x1b[?1u\x1b[27u\x1b[97;5u"));
    // After a pop (CSI < u) the program is back to legacy encoding: flags 0, plain ESC and Ctrl-A.
    let q = Probe::new("\\033[>1u\\033[<u\\033[?u");
    q.key("Escape", &[]);
    q.key("a", &["ctrl"]);
    assert_eq!(show(&q.received()), show(b"\x1b[?0u\x1b\x01"));
}

// ---- alternate screen, resize --------------------------------------------------------------------------

#[test]
fn alternate_screen_1049_restores_the_primary_screen_and_cursor() {
    let rt = Runtime::new();
    let sid = sh(
        &rt,
        "printf 'main-text\\033[3;5H'; printf '\\033[?1049h\\033[2JALT-ONLY\\033[?1049l'; printf 'back'; sleep 30",
        40,
        8,
    );
    let w = ok(
        &rt,
        "session.wait",
        json!({"session": sid, "contains": "back", "timeout_ms": 20000}),
    );
    let text = w["text"].as_str().unwrap();
    assert!(
        text.contains("main-text") && !text.contains("ALT-ONLY"),
        "{text}"
    );
    let s = ok(&rt, "session.screen", json!({"session": sid}));
    assert_eq!(s["alt_screen"], false);
    // 'back' is drawn at the cursor saved before entering (row 3, col 5): the row is 1-based 3.
    assert!(text.lines().nth(2).unwrap().contains("back"), "{text}");
}

#[test]
fn resize_reports_cell_pixels_through_the_real_pty() {
    if !std::process::Command::new("python3")
        .args(["-c", "pass"])
        .status()
        .is_ok_and(|status| status.success())
    {
        common::skipped("no python3 to read the child PTY dimensions");
        return;
    }
    let rt = Runtime::new();
    let probe = r#"
import fcntl, struct, sys, termios
print("ready", flush=True)
for query in sys.stdin:
    rows, cols, width, height = struct.unpack("HHHH", fcntl.ioctl(0, termios.TIOCGWINSZ, bytes(8)))
    print(f"{query.strip()}: {cols} {rows} {width} {height}", flush=True)
"#;
    let session = ok(
        &rt,
        "session.create",
        json!({"argv":["python3","-c",probe],"cols":80,"rows":24}),
    );
    let sid = session["session"].as_str().unwrap();
    let wait = |marker: &str| {
        let out = ok(
            &rt,
            "session.wait",
            json!({"session":sid,"contains":marker,"timeout_ms":20000}),
        );
        assert_eq!(out["matched"], true, "{out}");
        out["text"].as_str().unwrap().to_owned()
    };
    wait("ready");
    let check_size = |query: &str, expected: &str| {
        ok(
            &rt,
            "session.send_text",
            json!({"session":sid,"text":format!("{query}\n")}),
        );
        let screen = wait(&format!("{query}: "));
        assert!(screen.contains(expected), "{screen}");
    };
    check_size("initial", "initial: 80 24 0 0");
    for (i, (cols, rows, cell, width, height)) in [
        (80, 24, Some((9, 18)), 720, 432),
        (100, 40, None, 900, 720),
        (100, 40, Some((11, 22)), 1100, 880),
        (100, 40, Some((1024, 22)), 65535, 880),
        (20, 10, None, 20480, 220),
    ]
    .into_iter()
    .enumerate()
    {
        let mut resize = json!({"session":sid,"cols":cols,"rows":rows});
        if let Some((w, h)) = cell {
            resize["cell_w"] = json!(w);
            resize["cell_h"] = json!(h);
        }
        ok(&rt, "session.resize", resize);
        check_size(
            &i.to_string(),
            &format!("{i}: {cols} {rows} {width} {height}"),
        );
    }
}

#[test]
fn resize_reaches_the_program_with_sigwinch_and_exact_dimensions_and_zero_sizes_are_survived() {
    let rt = Runtime::new();
    let file = tmp("winch");
    let script = format!(
        "trap 'stty size >> {f}' WINCH; stty size > {f}; echo ready; while :; do sleep 0.05; done",
        f = file.display()
    );
    let sid = sh(&rt, &script, 80, 24);
    let w = ok(
        &rt,
        "session.wait",
        json!({"session": sid, "contains": "ready", "timeout_ms": 20000}),
    );
    assert_eq!(w["matched"], true);
    for (c, r) in [(100u16, 30u16), (20, 5), (200, 60)] {
        ok(
            &rt,
            "session.resize",
            json!({"session": sid, "cols": c, "rows": r}),
        );
        let want = format!("{r} {c}\n");
        until("winch size", || {
            std::fs::read_to_string(&file)
                .unwrap_or_default()
                .ends_with(&want)
        });
        let s = ok(&rt, "session.screen", json!({"session": sid}));
        assert_eq!(
            (s["cols"].as_u64(), s["rows"].as_array().map(Vec::len)),
            (Some(c as u64), Some(r as usize))
        );
    }
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "24 80\n30 100\n5 20\n60 200\n"
    );
    for (c, r) in [(0u16, 0u16), (0, 10), (10, 0)] {
        let res = rt.call(
            "session.resize",
            json!({"session": sid, "cols": c, "rows": r}),
        );
        let s = ok(&rt, "session.screen", json!({"session": sid}));
        // 0x0 is ignored, a zero in one dimension is clamped to 1: never an empty grid.
        assert!(res.is_ok());
        assert!(s["cols"].as_u64().unwrap() >= 1 && !s["rows"].as_array().unwrap().is_empty());
    }
    // Whatever happened, the session still answers.
    assert_eq!(
        ok(&rt, "session.screen", json!({"session": sid}))["exited"],
        false
    );
}

/// `session.send_key` with Alt and a plain character (#39): a program reads ESC then the
/// character, as a terminal in meta-sends-escape mode delivers it. Each row is one fresh program.
#[test]
fn alt_plain_characters_through_send_key_send_escape_prefixed_bytes() {
    let rows: &[(&str, &[&str], &[u8])] = &[
        ("a", &["alt"], b"\x1ba"),
        ("f", &["alt"], b"\x1bf"),
        ("b", &["alt"], b"\x1bb"),
        (".", &["alt"], b"\x1b."),
        ("/", &["alt"], b"\x1b/"),
        ("5", &["alt"], b"\x1b5"),
        (" ", &["alt"], b"\x1b "),
        ("a", &["alt", "shift"], b"\x1bA"),
        ("f", &["alt", "shift"], b"\x1bF"),
        ("a", &["alt", "ctrl"], b"\x1b\x01"),
        ("b", &["alt", "ctrl"], b"\x1b\x02"),
        ("[", &["alt", "ctrl"], b"\x1b\x1b"),
        ("@", &["alt", "ctrl"], b"\x1b\0"),
        ("^", &["alt", "ctrl"], b"\x1b\x1e"),
        ("_", &["alt", "ctrl"], b"\x1b\x1f"),
        // Shift does not change a control code (as in xterm).
        ("a", &["alt", "ctrl", "shift"], b"\x1b\x01"),
        ("\u{e9}", &["alt"], "\u{1b}\u{e9}".as_bytes()),
        // Existing cases stay as they were.
        ("a", &[], b"a"),
        ("a", &["shift"], b"A"),
        ("c", &["ctrl"], b"\x03"),
    ];
    for (key, mods, want) in rows {
        let p = Probe::new("");
        p.key(key, mods);
        assert_eq!(show(&p.received()), show(want), "key {key:?} mods {mods:?}");
    }
}

/// What the window sends with Alt: the keycap and the text the keyboard typed. A Mac's Option
/// composes a symbol (typed as it is); a shifted symbol on other systems is Alt plus that symbol;
/// a program that reset mode 1036 gets no ESC.
#[test]
fn alt_with_typed_text_through_send_key_follows_the_platform_and_mode_1036() {
    type Row<'a> = (&'a str, &'a str, &'a [&'a str], &'a str, &'a [u8]);
    let rows: &[Row] = &[
        ("", "b", &["alt"], "\u{222b}", "\u{222b}".as_bytes()),
        ("", "b", &["alt", "shift"], "\u{131}", "\u{131}".as_bytes()),
        ("", "1", &["alt", "shift"], "!", b"\x1b!"),
        ("", "a", &["alt"], "a", b"\x1ba"),
        ("\\033[?1036l", "a", &["alt"], "a", b"a"),
        ("\\033[?1036l", "a", &["alt", "ctrl"], "", b"\x01"),
    ];
    for (setup, key, mods, text, want) in rows {
        let p = Probe::new(setup);
        let mut params = json!({"session": p.sid, "key": key, "text": text});
        for m in *mods {
            params[*m] = json!(true);
        }
        ok(&p.rt, "session.send_key", params);
        assert_eq!(
            show(&p.received()),
            show(want),
            "{setup} {key} {mods:?} {text:?}"
        );
    }
}

/// A program that asked for the kitty protocol gets CSI-u for Alt+letter; one in modifyOtherKeys
/// level 2 gets CSI 27.
#[test]
fn alt_letter_through_send_key_follows_the_keyboard_protocol_the_program_asked_for() {
    let p = Probe::new("\\033[>1u");
    p.key("a", &["alt"]);
    assert_eq!(show(&p.received()), show(b"\x1b[97;3u"));
    let p = Probe::new("\\033[>4;2m");
    p.key("a", &["alt"]);
    assert_eq!(show(&p.received()), show(b"\x1b[27;3;97~"));
}

#[test]
fn send_key_text_over_16_bytes_is_refused_not_dropped() {
    let p = Probe::new("");
    let r = p.rt.call(
        "session.send_key",
        json!({"session": p.sid, "key": "a", "alt": true, "text": "x".repeat(17)}),
    );
    assert_eq!(r.unwrap_err().code, "invalid_params");
}

#[test]
fn modified_return_keeps_protocol_and_full_screen_bytes() {
    for (setup, expected) in [
        ("", b"\x1b[27;2;13~\x1b[27;5;13~\x1b\r".as_slice()),
        ("\\033[>1u", b"\x1b[13;2u\x1b[13;5u\x1b[13;3u".as_slice()),
        (
            "\\033[>4;1m",
            b"\x1b[27;2;13~\x1b[27;5;13~\x1b\r".as_slice(),
        ),
        (
            "\\033[>4;2m",
            b"\x1b[27;2;13~\x1b[27;5;13~\x1b[27;3;13~".as_slice(),
        ),
        (
            "\\033[?1049h",
            b"\x1b[27;2;13~\x1b[27;5;13~\x1b\r".as_slice(),
        ),
    ] {
        let p = Probe::new(setup);
        for modifier in ["shift", "ctrl", "alt"] {
            p.key("Enter", &[modifier]);
        }
        assert_eq!(show(&p.received()), show(expected), "{setup}");
    }
}

#[test]
fn an_agent_that_emits_prompt_marks_still_receives_shift_return() {
    let rt = Runtime::new();
    let out = tmp("agent-shift-return");
    let script = format!(
        "stty raw -echo; printf '\\033]133;A\\007agent-ready\\033]133;B\\007'; exec cat > '{}'",
        out.display()
    );
    let started = ok(
        &rt,
        "agent.start",
        json!({
            "name": "return-test", "kind": "standin", "placement": "tab",
            "argv": ["/bin/sh", "-c", script],
        }),
    );
    let sid = started["session"].as_str().expect("agent session");
    let ready = ok(
        &rt,
        "session.wait",
        json!({"session": sid, "contains": "agent-ready", "timeout_ms": 5000}),
    );
    assert_eq!(ready["matched"], true, "{ready}");
    ok(
        &rt,
        "session.send_key",
        json!({"session": sid, "key": "Enter", "shift": true}),
    );
    ok(
        &rt,
        "session.send_text",
        json!({"session": sid, "text": "END"}),
    );
    until("agent received Shift-Return", || {
        std::fs::read(&out).is_ok_and(|b| b.ends_with(b"END"))
    });
    assert_eq!(std::fs::read(out).unwrap(), b"\x1b[27;2;13~END");
    let _ = rt.shutdown(std::time::Duration::from_secs(5));
}
