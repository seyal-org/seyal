//! F14 compatibility: what the grid, cursor and policies do with real byte streams written by a
//! real child through the PTY: Unicode widths and cursor positions, malformed and oversized
//! sequences, unsupported protocols and the trust policy for OSC 7, 8 and 52.
mod common;
mod probe;

use std::{sync::Arc, time::Duration};

use probe::{Probe, show};
use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// Runs `script` (a POSIX shell script) in a `cols`x`rows` session and waits for `DONE` on screen.
fn run(r: &Arc<Runtime>, script: &str, cols: u16, rows: u16) -> String {
    let script = format!("{script}\nprintf 'DONE'; sleep 60");
    let sid = ok(
        r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script], "cols": cols, "rows": rows}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string();
    let w = ok(
        r,
        "session.wait",
        json!({"session": sid, "contains": "DONE", "timeout_ms": 30000}),
    );
    assert_eq!(w["matched"], true, "no DONE: {}", w["text"]);
    sid
}

fn screen(r: &Arc<Runtime>, sid: &str) -> Value {
    ok(r, "session.screen", json!({"session": sid}))
}

fn cursor(r: &Arc<Runtime>, sid: &str) -> (u64, u64) {
    let c = screen(r, sid)["cursor"].clone();
    (c["x"].as_u64().unwrap(), c["y"].as_u64().unwrap())
}

fn row_text(s: &Value, y: usize) -> String {
    s["rows"][y]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c[0].as_str().unwrap())
        .collect::<String>()
        .trim_end()
        .to_string()
}

// ---- Unicode widths and cursor positions --------------------------------------------------------

#[test]
fn cell_widths_and_cursor_positions_follow_unicode_for_every_sequence_kind() {
    // (name, text printed at the start of a fresh line, columns the text must occupy)
    let cases: &[(&str, &str, u64)] = &[
        ("ascii", "abc", 3),
        ("combining acute", "e\\314\\201", 1),
        (
            "stacked combining marks",
            "a\\314\\201\\314\\202\\314\\203",
            1,
        ),
        ("cjk wide", "\\346\\227\\245\\346\\234\\254", 4),
        ("fullwidth latin", "\\357\\274\\241", 2),
        ("ambiguous width greek", "\\316\\261", 1),
        ("ambiguous width box drawing", "\\342\\224\\200", 1),
        ("emoji presentation", "\\360\\237\\230\\200", 2),
        (
            "emoji with skin tone",
            "\\360\\237\\221\\215\\360\\237\\217\\275",
            2,
        ),
        (
            "zwj family",
            "\\360\\237\\221\\250\\342\\200\\215\\360\\237\\221\\251\\342\\200\\215\\360\\237\\221\\247",
            2,
        ),
        (
            "regional indicator flag",
            "\\360\\237\\207\\257\\360\\237\\207\\265",
            2,
        ),
        ("text symbol plus vs16", "\\342\\235\\244\\357\\270\\217", 2),
        ("hangul syllable", "\\355\\225\\234", 2),
        (
            "hangul conjoining jamo",
            "\\341\\204\\222\\341\\205\\241\\341\\206\\253",
            2,
        ),
        ("keycap sequence", "1\\357\\270\\217\\342\\203\\243", 2),
        (
            "variation selector 15 text",
            "\\342\\235\\244\\357\\270\\216",
            1,
        ),
        ("zero width space", "a\\342\\200\\213b", 2),
        (
            "devanagari conjunct",
            "\\340\\244\\225\\340\\245\\215\\340\\244\\267",
            2,
        ),
        ("arabic", "\\330\\247\\331\\204", 2),
    ];
    let r = Runtime::new();
    let mut failures = vec![];
    for (name, bytes, want) in cases {
        let sid = run(&r, &format!("printf '{bytes}'"), 30, 4);
        // `DONE` follows the text, so the cursor is after text plus four cells.
        let (x, y) = cursor(&r, &sid);
        let got = x.saturating_sub(4);
        eprintln!("WIDTH {name}: {got} (want {want}) row {y}");
        if got != *want || y != 0 {
            failures.push(format!("{name}: width {got}, want {want}, row {y}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_wide_character_that_does_not_fit_wraps_whole_and_backspace_steps_over_it() {
    let r = Runtime::new();
    // Nine columns used, then a two-cell character: it moves to the next line as a unit.
    let sid = run(&r, "printf '123456789\\346\\227\\245'", 10, 4);
    let s = screen(&r, &sid);
    assert_eq!(row_text(&s, 0), "123456789");
    assert!(row_text(&s, 1).starts_with("日DONE"), "{}", row_text(&s, 1));
    let sid = run(&r, "printf '\\346\\227\\245\\b\\bX'", 10, 4);
    // Backspace moves one column at a time; X overwrites half the wide character, which clears it.
    let s = screen(&r, &sid);
    eprintln!("BS over wide: {:?}", row_text(&s, 0));
    assert!(row_text(&s, 0).starts_with('X'), "{}", row_text(&s, 0));
}

#[test]
fn the_cell_text_of_a_cluster_is_one_cell_and_spacers_follow_wide_cells() {
    let r = Runtime::new();
    let sid = run(&r, "printf 'e\\314\\201\\346\\227\\245x'", 10, 2);
    let s = screen(&r, &sid);
    let row = s["rows"][0].as_array().unwrap();
    assert_eq!(row[0][0], "e\u{301}");
    assert_eq!(row[1][0], "日");
    assert_eq!(row[2][0], "", "spacer cell of a wide character");
    assert_eq!(row[3][0], "x");
}

#[test]
fn mixed_left_to_right_and_right_to_left_text_keeps_logical_order_in_cells() {
    // Hebrew and Arabic runs between Latin ones. The grid stores characters in the order the
    // program wrote them (one cell each); reordering for display is not the grid's job.
    let text = "abc \u{5e9}\u{5dc}\u{5d5}\u{5dd} def \u{645}\u{631}\u{62d}\u{628}\u{627} ghi";
    let escaped: String = text.bytes().map(|b| format!("\\{b:03o}")).collect();
    let r = Runtime::new();
    let sid = run(&r, &format!("printf '{escaped}'"), 40, 4);
    let s = screen(&r, &sid);
    let cells: Vec<String> = s["rows"][0].as_array().unwrap()[..text.chars().count()]
        .iter()
        .map(|c| c[0].as_str().unwrap().to_owned())
        .collect();
    let want: Vec<String> = text.chars().map(String::from).collect();
    assert_eq!(cells, want, "cells in logical order");
    assert_eq!(row_text(&s, 0), format!("{text}DONE"));
    // `DONE` follows the text: the cursor stands after every character plus four cells.
    assert_eq!(cursor(&r, &sid), (text.chars().count() as u64 + 4, 0));
}

// ---- malformed and oversized input ------------------------------------------------------------------

/// Valid "hello", then the closing marker; invalid base64, an empty payload, the primary
/// selection, a read query and the over-limit payload write nothing.
const EXPECTED_OSC52: [u64; 2] = [5, 7];

/// Streams that a hostile or broken program might print. Each is followed by a marker; after all of
/// them the session must be alive, correct text must render and the runtime must be healthy.
const HOSTILE: &[(&str, &str)] = &[
    ("invalid utf-8", "printf 'a\\377\\376\\300\\200b'"),
    (
        "truncated csi then text",
        "printf '\\033[12;'; printf '\\033[1mbold\\033[0m'",
    ),
    (
        "csi with thousands of parameters",
        "printf '\\033['; i=0; while [ $i -lt 3000 ]; do printf '1;'; i=$((i+1)); done; printf 'm'",
    ),
    (
        "osc title of one mebibyte",
        "printf '\\033]0;'; head -c 1048576 /dev/zero | tr '\\0' A; printf '\\007'",
    ),
    (
        "unterminated osc cancelled by can",
        "printf '\\033]2;never ends'; printf '\\030'",
    ),
    (
        "unterminated dcs cancelled by st",
        "printf '\\033P1;2|junk'; printf '\\033\\\\'",
    ),
    (
        "apc of two mebibytes",
        "printf '\\033_G'; head -c 2097152 /dev/zero | tr '\\0' B; printf '\\033\\\\'",
    ),
    (
        "osc 8 with a huge uri",
        "printf '\\033]8;;http://x/'; head -c 200000 /dev/zero | tr '\\0' c; printf '\\007link\\033]8;;\\007'",
    ),
    (
        "c1 controls and nul bytes",
        "printf '\\200\\233\\0\\0\\235x'",
    ),
    (
        "deeply repeated save cursor",
        "i=0; while [ $i -lt 2000 ]; do printf '\\0337'; i=$((i+1)); done",
    ),
    (
        "scroll region and insert storms",
        "printf '\\033[1;2r\\033[999999L\\033[999999M\\033[999999@\\033[999999P\\033[r'",
    ),
    (
        "cursor to absurd positions",
        "printf '\\033[999999;999999H\\033[99999999999999999999A'",
    ),
];

#[test]
fn malformed_and_oversized_sequences_never_break_the_terminal() {
    let r = Runtime::new();
    for (name, producer) in HOSTILE {
        let sid = run(
            &r,
            &format!("{producer}\nprintf '\\033[H\\033[2J'; printf 'AFTER-OK'"),
            60,
            6,
        );
        let s = screen(&r, &sid);
        assert_eq!(s["exited"], false, "{name}: session died");
        assert!(
            row_text(&s, 0).starts_with("AFTER-OKDONE"),
            "{name}: first row is {:?}",
            row_text(&s, 0)
        );
        assert!(
            s["title"].as_str().map_or(0, str::len) <= 4096,
            "{name}: title unbounded"
        );
        let c = &s["cursor"];
        assert!(
            c["x"].as_u64().unwrap() < 60 && c["y"].as_u64().unwrap() < 6,
            "{name}: cursor off screen"
        );
    }
    let health = ok(&r, "core.health", json!({}));
    assert!(
        health["faults"].as_array().is_none_or(Vec::is_empty),
        "contained panic recorded: {health}"
    );
}

#[test]
fn invalid_utf8_becomes_replacement_characters_not_dropped_or_reordered_text() {
    let r = Runtime::new();
    let sid = run(&r, "printf 'a\\377b\\300\\200c'", 20, 2);
    let t = row_text(&screen(&r, &sid), 0);
    assert!(
        t.starts_with('a') && t.contains('b') && t.contains('c'),
        "{t:?}"
    );
    assert!(t.contains('\u{fffd}'), "{t:?}");
    let (a, b, c) = (t.find('a'), t.find('b'), t.find('c'));
    assert!(a < b && b < c, "order kept: {t:?}");
}

// ---- unsupported protocols: no reply, no side effect, text continues --------------------------------

#[test]
fn unsupported_protocols_are_ignored_without_reply_effect_or_lost_text() {
    // sixel, OSC 1337 inline image, XTGETTCAP, a notification OSC (it only rings the bell) and a clipboard
    // read: none of them may reach the program as input (a reply) or write the clipboard. A tmux passthrough is
    // the exception: its doubled ESC aborts the DCS, so its OSC 52 is an ordinary one (written
    // below because writes are switched ON). The marker OSC 52 proves the stream was processed.
    let sixel = "\\033Pq\"1;1;4;4#0;2;100;0;0#0!4~\\033\\\\";
    let image = "\\033]1337;File=inline=1:AAAA\\007";
    let tmux = "\\033Ptmux;\\033\\033]52;c;aGk=\\007\\033\\\\";
    let tcap = "\\033P+q544e\\033\\\\";
    let notify = "\\033]9;hello\\007\\033]777;notify;t;b\\007";
    let read = "\\033]52;c;?\\007";
    let marker = "\\033]52;c;ZG9uZTEyMw==\\007";
    let p = Probe::configured(
        &format!("{sixel}{image}{tmux}{tcap}{notify}{read}{marker}\\033[H\\033[2JFALLBACK"),
        80,
        24,
        |rt| {
            ok(
                rt,
                "settings.set",
                json!({"key": "clipboard.remote_write", "value": true}),
            );
        },
    );
    p.wait_screen("FALLBACK");
    probe::until("the marker write", || {
        !events(&p.rt, "clipboard.written").is_empty()
    });
    assert_eq!(
        show(&p.received()),
        "",
        "nothing was answered to unsupported requests"
    );
    let bytes: Vec<u64> = events(&p.rt, "clipboard.written")
        .iter()
        .map(|e| e["data"]["bytes"].as_u64().unwrap())
        .collect();
    // The doubled ESC of a tmux passthrough aborts the DCS, so its OSC 52 is an ordinary OSC 52
    // under the same policy ("hi" = 2 bytes). Nothing else (sixel, image, query) wrote anything.
    assert_eq!(bytes, [2, 7]);
    let s = p.screen();
    assert!(
        row_text(&s, 0).starts_with("FALLBACK"),
        "{}",
        row_text(&s, 0)
    );
    assert_eq!(s["exited"], false);
}

#[test]
fn an_image_that_claims_absurd_dimensions_is_refused_and_the_session_keeps_working() {
    let r = Runtime::new();
    let go = common::unique_dir("img").join("go");
    let script = format!("until [ -e {} ]; do sleep 0.02; done; ", go.display())
        + "printf '\\033_Ga=T,f=24,s=65535,v=65535,q=2;AAAA\\033\\\\'; printf '\\033_Ga=T,f=32,s=1,v=1,q=2;AAAAAA==\\033\\\\'; printf 'tail'; printf 'DONE'; sleep 60";
    let sid = ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", &script], "cols": 40, "rows": 6}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string();
    // Images need to know the cell size in pixels (the window reports it on resize).
    r.session(&sid).unwrap().set_cell_size(8, 16);
    std::fs::write(&go, "").unwrap();
    ok(
        &r,
        "session.wait",
        json!({"session": sid, "contains": "DONE", "timeout_ms": 30000}),
    );
    let s = screen(&r, &sid);
    assert!(
        row_text(&s, 0).contains("tailDONE") || row_text(&s, 1).contains("tailDONE"),
        "{}",
        row_text(&s, 0)
    );
    assert_eq!(s["exited"], false);
    // The 65535x65535 claim was refused; the valid 1x1 image after it was placed.
    let images = r.session(&sid).unwrap().snapshot().screen.images.clone();
    assert_eq!(images.len(), 1, "{images:?}");
    assert_eq!((images[0].width, images[0].height), (1, 1));
}

// ---- trust policy for OSC 7, 8 and 52 -----------------------------------------------------------------

fn events(r: &Arc<Runtime>, prefix: &str) -> Vec<Value> {
    r.events_after(0, Duration::from_millis(1))
        .into_iter()
        .filter(|e| e.kind.starts_with(prefix))
        .map(|e| json!({"kind": e.kind, "data": e.data}))
        .collect()
}

#[test]
fn osc52_writes_obey_policy_and_hostile_payloads_are_not_written() {
    let r = Runtime::new();
    ok(
        &r,
        "settings.set",
        json!({"key": "clipboard.remote_write", "value": true}),
    );
    // valid, invalid base64, empty, primary selection, query, an over-limit payload, a marker
    let big = "head -c 1600000 /dev/zero | tr '\\0' A | base64 | tr -d '\\n'";
    let _ = run(
        &r,
        &format!(
            "printf '\\033]52;c;aGVsbG8=\\007'; printf '\\033]52;c;%%%%notbase64\\007'; printf '\\033]52;c;\\007'; printf '\\033]52;p;cHJpbQ==\\007'; printf '\\033]52;c;?\\007'; printf '\\033]52;c;'; {big}; printf '\\007'; printf '\\033]52;c;ZG9uZTEyMw==\\007'"
        ),
        40,
        4,
    );
    probe::until("the marker write", || {
        events(&r, "clipboard.written")
            .iter()
            .any(|e| e["data"]["bytes"] == 7)
    });
    let bytes: Vec<u64> = events(&r, "clipboard.written")
        .iter()
        .map(|e| e["data"]["bytes"].as_u64().unwrap())
        .collect();
    eprintln!("OSC52 written bytes: {bytes:?}");
    assert_eq!(bytes, EXPECTED_OSC52, "exactly these writes, in order");
    // Off by default: a fresh runtime denies and records the denial.
    let r2 = Runtime::new();
    let _ = run(&r2, "printf '\\033]52;c;aGVsbG8=\\007'", 40, 4);
    until_denied(&r2);
    assert!(events(&r2, "clipboard.written").is_empty());
}

#[test]
fn a_programs_osc52_write_reaches_clipboard_latest_only_when_allowed_and_never_in_part() {
    // Off by default: refused, recorded, and nothing for the window to place.
    let off = Runtime::new();
    let _ = run(&off, "printf '\\033]52;c;aGVsbG8=\\007'", 40, 4);
    until_denied(&off);
    assert_eq!(ok(&off, "clipboard.latest", json!({}))["text"], Value::Null);
    // On: the text arrives whole, and an over-limit request after it replaces nothing.
    let on = Runtime::new();
    ok(
        &on,
        "settings.set",
        json!({"key": "clipboard.remote_write", "value": true}),
    );
    let big = "head -c 1600000 /dev/zero | tr '\\0' A | base64 | tr -d '\\n'";
    let _ = run(
        &on,
        &format!(
            "printf '\\033]52;c;aGVsbG8gd29ybGQ=\\007'; sleep 1; printf '\\033]52;c;'; {big}; printf '\\007'; sleep 1; printf '\\033]52;c;bWFya2Vy\\007'; printf '\\033]52;c;c2V0dGxlZA==\\007'"
        ),
        40,
        4,
    );
    // The runtime publishes each write before processing the next one from this PTY.
    // Wait for the final write's text and event before checking the entire event list.
    probe::until("the final write", || {
        ok(&on, "clipboard.latest", json!({}))["text"] == "settled"
            && events(&on, "clipboard.written")
                .last()
                .is_some_and(|e| e["data"]["bytes"] == 7)
    });
    let written: Vec<u64> = events(&on, "clipboard.written")
        .iter()
        .map(|e| e["data"]["bytes"].as_u64().unwrap())
        .collect();
    assert_eq!(
        written,
        [11, 6, 7],
        "the over-limit write was dropped whole"
    );
}

fn until_denied(r: &Arc<Runtime>) {
    probe::until("clipboard.denied", || {
        !events(r, "clipboard.denied").is_empty()
    });
}

#[test]
fn hyperlinks_report_their_target_and_only_http_https_and_file_are_valid() {
    let r = Runtime::new();
    let link = |url: &str, text: &str| {
        format!("printf '\\033]8;;{url}\\033\\\\{text}\\033]8;;\\033\\\\ '")
    };
    let script = [
        link("https://example.com/a?b=1", "good"),
        link("javascript:alert(1)", "js"),
        link("data:text/html,hi", "data"),
        link("file:///etc/hosts", "file"),
        link("vbscript:x", "vbs"),
        "printf '\\033]8;;http://a\\001b\\007ctrl\\033]8;;\\007 '".to_string(),
    ]
    .join("\n");
    let sid = run(&r, &script, 80, 4);
    let s = screen(&r, &sid);
    let line = row_text(&s, 0);
    let at = |word: &str| {
        line.find(word)
            .unwrap_or_else(|| panic!("{word} in {line:?}"))
    };
    let query = |x: usize| {
        ok(
            &r,
            "session.link_at",
            json!({"session": sid, "x": x, "y": 0}),
        )
    };
    let good = query(at("good"));
    assert_eq!(
        (good["valid"].as_bool(), good["kind"].as_str()),
        (Some(true), Some("osc8")),
        "{good}"
    );
    assert_eq!(good["url"], "https://example.com/a?b=1");
    assert_eq!(good["spans"][0]["len"], 4);
    for word in ["js", "data", "vbs"] {
        let r = query(at(word));
        assert_eq!(r["valid"], false, "{word}: {r}");
    }
    assert_eq!(query(at("file"))["valid"], true);
    // A control character in a link address is removed before any client sees it
    // (the control byte is removed, never passed on).
    let c = query(at("ctrl"));
    assert!(
        !c["url"]
            .as_str()
            .unwrap_or("")
            .chars()
            .any(char::is_control),
        "{c}"
    );
    // Plain cells carry no link.
    assert!(query(line.len() + 3)["url"].is_null());
}

#[test]
fn osc7_directories_are_decoded_and_foreign_or_hostile_ones_are_ignored() {
    let r = Runtime::new();
    for (uri, want) in [
        ("file:///tmp/a%%20b", Some("/tmp/a b")),
        ("file://localhost/tmp/c", Some("/tmp/c")),
        // A directory reported for another machine (for example over ssh) is not ours to follow.
        ("file://other.example/tmp/d", None),
    ] {
        let sid = run(&r, &format!("printf '\\033]7;{uri}\\007'"), 40, 3);
        assert_eq!(screen(&r, &sid)["cwd"].as_str(), want, "{uri}");
    }
    for hostile in [
        "file:///tmp/x%%0Ay",
        "file:///tmp/x%%1b%%5d0;t",
        "http://example.com/tmp",
        "javascript:1",
        "file://host",
    ] {
        let sid = run(&r, &format!("printf '\\033]7;{hostile}\\007'"), 40, 3);
        assert!(
            screen(&r, &sid)["cwd"].is_null(),
            "{hostile} must be ignored"
        );
    }
}
