//! Scripting, capture and terminal-behaviour actions through `Runtime::call` against real PTY
//! children, plus the seyalctl/seyald binaries.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn rt() -> Arc<Runtime> {
    Runtime::new()
}
fn rt_dir(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = std::env::temp_dir().join(format!("syscr-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}
fn sh(r: &Arc<Runtime>, script: &str) -> String {
    ok(
        r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script]}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string()
}
fn wait_for(r: &Arc<Runtime>, s: &str, text: &str) {
    let w = ok(
        r,
        "session.wait",
        json!({"session": s, "contains": text, "timeout_ms": 8000}),
    );
    assert_eq!(w["matched"], true, "waiting for {text:?}: {}", w["text"]);
}

/// A shell loop that reports OSC 133 marks, like a shell with integration enabled.
const MARKED: &str = r#"while :; do printf '\033]133;A\007$ '; read l || exit; printf '\033]133;C\007'; eval "$l"; printf '\033]133;D;%d\007' $?; done"#;

#[test]
fn help_and_registry_are_discoverable_and_cli_exit_codes_are_stable() {
    let r = rt();
    let h = ok(&r, "help", json!({"action": "session.run"}));
    assert_eq!(h["scope"], "input");
    assert_eq!(
        code(&r, "help", json!({"action": "session.rnu"})),
        "not_found"
    );
    let ctl = env!("CARGO_BIN_EXE_seyalctl");
    let out = Command::new(ctl)
        .args(["help", "session.run", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["name"], "session.run");
    let out = Command::new(ctl)
        .args(["help", "session.rnu"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    let out = Command::new(ctl).args(["--version"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("seyalctl "));
    // No daemon: typed exit code 3, readable message.
    let out = Command::new(ctl)
        .env("SEYAL_SOCKET", "/tmp/seyal-nonexistent.sock")
        .args(["core.info"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot reach seyald"));
}

#[test]
fn headless_lifecycle_status_and_stop() {
    let d = std::env::temp_dir().join(format!("syd-{}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    let sock = d.join("c.sock");
    let daemon = env!("CARGO_BIN_EXE_seyald");
    let mut child = Command::new(daemon)
        .arg(&sock)
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    common::wait_ready(&sock);
    let st = Command::new(daemon)
        .arg("--status")
        .arg(&sock)
        .output()
        .unwrap();
    assert!(
        st.status.success(),
        "{}",
        String::from_utf8_lossy(&st.stderr)
    );
    let v: Value = serde_json::from_slice(&st.stdout).unwrap();
    assert_eq!(v["running"], true);
    assert_eq!(v["pid"], child.id());
    let stop = Command::new(daemon)
        .arg("--stop")
        .arg(&sock)
        .output()
        .unwrap();
    assert!(stop.status.success());
    let end = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        assert!(Instant::now() < end, "daemon did not stop");
        thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
    assert!(!sock.exists(), "socket removed on stop");
    let again = Command::new(daemon)
        .arg("--status")
        .arg(&sock)
        .output()
        .unwrap();
    assert_eq!(again.status.code(), Some(3));
}

#[test]
fn config_validates_with_line_errors_and_reloads_all_or_nothing() {
    let (r, d) = rt_dir("cfg");
    let good = "version = 1\n[term]\nfont_size = 18\ncursor_style = \"bar\"\n";
    let v = ok(&r, "config.validate", json!({"text": good}));
    assert_eq!(v["ok"], true);
    let bad = ok(
        &r,
        "config.validate",
        json!({"text": "version = 1\n[term]\nfont_size = 5\nnope = 1\n"}),
    );
    assert_eq!(bad["errors"][0]["line"], 3);
    assert_eq!(bad["errors"][0]["field"], "term.font_size");
    assert_eq!(bad["errors"][1]["field"], "term.nope");
    let path = d.join("config.conf");
    std::fs::write(&path, good).unwrap();
    let a = ok(&r, "config.reload", json!({"path": path}));
    assert_eq!(a["applied"], true);
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.font_size"}))["value"],
        18
    );
    let o = ok(&r, "config.origin", json!({"key": "term.font_size"}));
    assert_eq!(
        (o["origin"]["from"].clone(), o["origin"]["line"].clone()),
        (json!("config"), json!(3))
    );
    assert_eq!(
        ok(&r, "config.origin", json!({"key": "term.font_size"}))["value"],
        18
    );
    // A broken edit changes nothing (last good stays).
    std::fs::write(
        &path,
        "version = 1\n[term]\nfont_size = 20\ncursor_style = \"wavy\"\n",
    )
    .unwrap();
    let b = ok(&r, "config.reload", json!({"path": path}));
    assert_eq!(b["applied"], false);
    assert_eq!(b["errors"][0]["line"], 4);
    assert_eq!(
        ok(&r, "settings.get", json!({"key": "term.font_size"}))["value"],
        18
    );
    // Removing a key from the file resets it.
    std::fs::write(&path, "version = 1\n[term]\ncursor_style = \"bar\"\n").unwrap();
    let c = ok(&r, "config.reload", json!({"path": path}));
    assert!(
        c["changed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "term.font_size")
    );
    assert_eq!(
        ok(&r, "config.origin", json!({"key": "term.font_size"}))["origin"]["from"],
        "default"
    );
    assert!(
        ok(&r, "config.defaults", json!({}))["text"]
            .as_str()
            .unwrap()
            .contains("version = 1")
    );
}

#[test]
fn config_origin_tracks_runtime_overrides_and_reloads() {
    let (r, d) = rt_dir("origin");
    let key = "term.font_size";
    let path = d.join("config.toml");
    std::fs::write(&path, "version = 1\n[term]\nfont_size = 18\n").unwrap();
    let origin = || ok(&r, "config.origin", json!({"key": key}));
    let reload = || ok(&r, "config.reload", json!({"path": path}));
    let default = origin()["value"].clone();

    assert_eq!(reload()["applied"], true);
    assert_eq!(
        origin()["origin"],
        json!({"from":"config", "file":path, "line":3})
    );
    ok(&r, "settings.set", json!({"key":key, "value":22}));
    assert_eq!(
        origin(),
        json!({"key":key, "value":22, "origin":{"from":"settings"}})
    );
    assert!(
        ok(&r, "config.print", json!({}))["settings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["key"] == key && row["value"] == 22 && row["source"] == "runtime")
    );

    for value in [json!(18), default.clone()] {
        ok(&r, "settings.set", json!({"key":key, "value":value}));
        assert_eq!(origin()["value"], value);
        assert_eq!(origin()["origin"], json!({"from":"settings"}));
    }
    ok(&r, "settings.reset", json!({"key":key}));
    assert_eq!(
        origin(),
        json!({"key":key, "value":default, "origin":{"from":"default"}})
    );
    assert_eq!(reload()["applied"], true);
    assert_eq!(origin()["value"], 18);
    assert_eq!(origin()["origin"]["from"], "config");
}

#[test]
fn run_is_distinct_from_raw_send_and_waits_for_completion() {
    let r = rt();
    // Without shell integration: completion by quiet output, exit unknown (and says so).
    let plain = sh(&r, "while read l; do eval \"$l\"; done");
    let v = ok(
        &r,
        "session.run",
        json!({"session": plain, "command": "echo plain-run", "quiet_ms": 300, "timeout_ms": 8000}),
    );
    assert_eq!(v["mode"], "submit");
    assert_eq!(v["completion"], "quiet");
    assert_eq!(v["exit"], Value::Null);
    assert!(v["output"].as_str().unwrap().contains("plain-run"));
    // Raw send acknowledges as raw and does not submit anything.
    let raw = ok(
        &r,
        "session.send_text",
        json!({"session": plain, "text": "echo never"}),
    );
    assert_eq!(
        (raw["mode"].clone(), raw["submitted"].clone()),
        (json!("raw"), json!(false))
    );
    thread::sleep(Duration::from_millis(300));
    assert!(
        !ok(&r, "session.read", json!({"session": plain}))["text"]
            .as_str()
            .unwrap()
            .contains("\nnever")
    );
    // With marks: completion is the mark, with the observed exit status.
    let m = sh(&r, MARKED);
    wait_for(&r, &m, "$");
    let v = ok(
        &r,
        "session.run",
        json!({"session": m, "command": "sleep 1; echo marked; (exit 7)", "timeout_ms": 10000}),
    );
    assert_eq!(v["completion"], "mark", "{v}");
    assert_eq!(v["exit"], 7);
    assert!(v["output"].as_str().unwrap().contains("marked"));
    let t = ok(
        &r,
        "session.run",
        json!({"session": m, "command": "sleep 5", "timeout_ms": 400}),
    );
    assert_eq!(
        (t["completion"].clone(), t["timed_out"].clone()),
        (json!("timeout"), json!(true))
    );
    // Multi-line text is not a command line.
    assert_eq!(
        code(&r, "session.run", json!({"session": m, "command": "a\nb"})),
        "invalid_params"
    );
}

#[test]
fn targets_must_be_explicit_and_ambiguity_is_an_error() {
    let r = rt();
    let s = sh(&r, "sleep 30");
    assert_eq!(
        ok(&r, "target.resolve", json!({"target": s}))["session"],
        s.as_str()
    );
    assert_eq!(
        code(&r, "target.resolve", json!({"target": "frontend"})),
        "not_found"
    );
    assert_eq!(
        code(&r, "session.run", json!({"command": "ls"})),
        "invalid_params",
        "no implicit target"
    );
    let a = ok(&r, "workspace.create", json!({"name": "w"}));
    let _ = a;
}

#[test]
fn unsafe_paste_needs_confirmation_and_buffers_are_bounded_and_scoped() {
    let r = rt();
    let s = sh(&r, "cat");
    let safe = ok(
        &r,
        "session.paste",
        json!({"session": s, "text": "single line"}),
    );
    assert_eq!(safe["sent"], true);
    let q = ok(
        &r,
        "session.paste",
        json!({"session": s, "text": "echo one\necho two\n"}),
    );
    assert_eq!(
        (q["sent"].clone(), q["needs_confirm"].clone()),
        (json!(false), json!(true))
    );
    assert_eq!(q["reasons"], json!(["multiline"]));
    let c = ok(
        &r,
        "session.paste",
        json!({"session": s, "text": "x\u{3}y"}),
    );
    assert_eq!(c["reasons"], json!(["control_characters"]));
    thread::sleep(Duration::from_millis(200));
    assert!(
        !ok(&r, "session.read", json!({"session": s}))["text"]
            .as_str()
            .unwrap()
            .contains("echo one"),
        "nothing sent before confirm"
    );
    let sent = ok(
        &r,
        "session.paste",
        json!({"session": s, "text": "echo one\n", "confirm": true}),
    );
    assert_eq!(sent["sent"], true);
    // The policy can be turned off.
    ok(
        &r,
        "settings.set",
        json!({"key": "term.paste_warning", "value": "never"}),
    );
    assert_eq!(
        ok(&r, "session.paste", json!({"session": s, "text": "a\nb"}))["sent"],
        true
    );
    ok(&r, "settings.reset", json!({"key": "term.paste_warning"}));
    // Buffers: named + rolling, owner-protected, redacted listing, paste through the policy.
    ok(
        &r,
        "buffer.set",
        json!({"name": "note", "text": "password=hunter2\nsecond", "owner": "alice"}),
    );
    let list = ok(&r, "buffer.list", json!({}));
    assert!(!list.to_string().contains("hunter2"));
    assert_eq!(
        code(
            &r,
            "buffer.set",
            json!({"name": "note", "text": "x", "owner": "bob"})
        ),
        "denied"
    );
    assert_eq!(
        code(&r, "buffer.delete", json!({"name": "note", "owner": "bob"})),
        "denied"
    );
    assert_eq!(
        ok(&r, "buffer.get", json!({"name": "note"}))["text"],
        "password=hunter2\nsecond"
    );
    let p = ok(&r, "buffer.paste", json!({"name": "note", "session": s}));
    assert_eq!(p["needs_confirm"], true);
    assert_eq!(
        code(&r, "buffer.set", json!({"text": "x".repeat(300_000)})),
        "too_large"
    );
    let auto = ok(&r, "buffer.set", json!({"text": "ring"}))["name"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(auto.starts_with('_'));
    ok(&r, "buffer.delete", json!({"name": auto}));
    ok(
        &r,
        "buffer.delete",
        json!({"name": "note", "owner": "alice"}),
    );
    assert_eq!(code(&r, "buffer.get", json!({"name": "note"})), "not_found");
}

#[test]
fn clear_and_reset_leave_the_program_running() {
    let r = rt();
    let s = sh(&r, "printf 'before-clear'; sleep 30");
    wait_for(&r, &s, "before-clear");
    let c = ok(&r, "session.clear", json!({"session": s}));
    assert_eq!(c["program_untouched"], true);
    let v = ok(&r, "session.read", json!({"session": s}));
    assert!(!v["text"].as_str().unwrap().contains("before-clear"), "{v}");
    assert_eq!(v["exited"], false);
    assert_eq!(
        ok(&r, "session.reset", json!({"session": s}))["needs_confirm"],
        true
    );
    assert_eq!(
        ok(
            &r,
            "session.clear",
            json!({"session": s, "scrollback": true})
        )["needs_confirm"],
        true
    );
    assert_eq!(
        ok(&r, "session.reset", json!({"session": s, "confirm": true}))["done"],
        true
    );
    assert_eq!(
        ok(&r, "session.read", json!({"session": s}))["exited"],
        false
    );
}

#[test]
fn capture_formats_and_bounded_log_capture() {
    let r = rt();
    let s = sh(&r, "printf 'plain \\033[1;31mred<b>\\033[0m \\n'; sleep 30");
    wait_for(&r, &s, "red<b>");
    let plain = ok(&r, "pane.capture", json!({"session": s}));
    assert!(plain["text"].as_str().unwrap().contains("plain red<b>"));
    let ansi = ok(&r, "pane.capture", json!({"session": s, "format": "ansi"}));
    assert!(ansi["text"].as_str().unwrap().contains("\x1b["), "{ansi}");
    let html = ok(&r, "pane.capture", json!({"session": s, "format": "html"}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        html.contains("red&lt;b&gt;") && !html.contains("<b>"),
        "{html}"
    );
    let small = ok(&r, "pane.capture", json!({"session": s, "max_bytes": 5}));
    assert_eq!(
        (
            small["truncated"].clone(),
            small["text"].as_str().unwrap().len()
        ),
        (json!(true), 5)
    );
    assert_eq!(
        code(&r, "pane.capture", json!({"session": s, "format": "bmp"})),
        "invalid_params"
    );

    // Log capture: opt-in, 0600, bounded, listed, never overwrites by default.
    let d = std::env::temp_dir().join(format!("sycap-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    ok(&r, "files.roots", json!({"set": [d.to_str().unwrap()]}));
    let log = d.join("out.log");
    let _ = std::fs::remove_file(&log);
    let t = sh(
        &r,
        "read x; for i in 1 2 3 4 5 6 7 8; do echo line-$i-0123456789; done; sleep 30",
    );
    let st = ok(
        &r,
        "capture.start",
        json!({"session": t, "path": log, "max_bytes": 64}),
    );
    assert_eq!(st["max_bytes"], 64);
    assert_eq!(
        code(
            &r,
            "capture.start",
            json!({"session": t, "path": d.join("two.log")})
        ),
        "conflict"
    );
    assert_eq!(
        std::fs::metadata(&log).unwrap().permissions().mode() & 0o777,
        0o600
    );
    ok(
        &r,
        "session.send_text",
        json!({"session": t, "text": "go\n"}),
    );
    wait_for(&r, &t, "line-8");
    let l = ok(&r, "capture.list", json!({}));
    assert_eq!(l[0]["truncated"], true);
    let stop = ok(&r, "capture.stop", json!({"session": t}));
    assert_eq!(stop["bytes"], 64);
    assert_eq!(std::fs::read(&log).unwrap().len(), 64, "bounded");
    let u = sh(&r, "sleep 30");
    assert_eq!(
        code(&r, "capture.start", json!({"session": u, "path": log})),
        "invalid_params",
        "no overwrite without overwrite:true"
    );
    assert_eq!(
        code(
            &r,
            "capture.start",
            json!({"session": u, "path": "relative.log"})
        ),
        "invalid_params"
    );
    assert!(
        r.events_after(0, Duration::from_millis(1))
            .iter()
            .any(|e| e.kind == "capture.started"),
        "capture is visible in events"
    );
}

#[test]
fn tape_parses_dry_runs_needs_confirm_runs_and_records() {
    let r = rt();
    let text = "tape 1\ntype \"echo tape-ok\"\nsend \"\\r\"\nwait \"tape-ok\" 5000\nassert \"tape-ok\"\nassert_not \"nonexistent-zzz\"\nsleep 10\n";
    let p = ok(&r, "tape.parse", json!({"text": text}));
    assert_eq!(p["steps"].as_array().unwrap().len(), 6);
    let bad = ok(&r, "tape.parse", json!({"text": "tape 1\nfrob 1\n"}));
    assert_eq!(bad["errors"][0]["line"], 2);
    let s = sh(&r, "while read l; do eval \"$l\"; done");
    let dry = ok(
        &r,
        "tape.run",
        json!({"session": s, "text": text, "dry_run": true}),
    );
    assert_eq!(
        (dry["ran"].clone(), dry["dry_run"].clone()),
        (json!(false), json!(true))
    );
    let ask = ok(&r, "tape.run", json!({"session": s, "text": text}));
    assert_eq!(ask["needs_confirm"], true);
    thread::sleep(Duration::from_millis(200));
    assert!(
        !ok(&r, "session.read", json!({"session": s}))["text"]
            .as_str()
            .unwrap()
            .contains("tape-ok"),
        "nothing typed without confirm"
    );
    let run = ok(
        &r,
        "tape.run",
        json!({"session": s, "text": text, "confirm": true}),
    );
    assert_eq!(run["ok"], true, "{run}");
    assert_eq!(run["completed"], 6);
    // Failure stops (default) and is reported with the line.
    let fail = ok(
        &r,
        "tape.run",
        json!({"session": s, "confirm": true, "text": "tape 1\nassert \"absent-text\"\nsend \"x\"\n"}),
    );
    assert_eq!(
        (fail["ok"].clone(), fail["completed"].clone()),
        (json!(false), json!(1))
    );
    assert_eq!(fail["results"][0]["line"], 2);

    // Recording: explicit, visible, omits password prompts.
    let rec = sh(&r, "printf 'Password: '; sleep 30");
    wait_for(&r, &rec, "Password:");
    let other = sh(&r, "cat");
    ok(&r, "tape.record_start", json!({"session": other}));
    ok(
        &r,
        "session.type_text",
        json!({"session": other, "text": "ls -la"}),
    );
    ok(
        &r,
        "session.send_key",
        json!({"session": other, "key": "Enter"}),
    );
    ok(
        &r,
        "tape.record_pause",
        json!({"session": other, "paused": true}),
    );
    ok(
        &r,
        "session.type_text",
        json!({"session": other, "text": "paused-text"}),
    );
    ok(
        &r,
        "tape.record_pause",
        json!({"session": other, "paused": false}),
    );
    let done = ok(&r, "tape.record_stop", json!({"session": other}));
    let tape = done["tape"].as_str().unwrap();
    assert!(
        tape.contains("type \"ls -la\"") && tape.contains("send \"\\r\""),
        "{tape}"
    );
    assert!(!tape.contains("paused-text"));
    assert!(
        ok(&r, "tape.parse", json!({"text": tape}))["ok"]
            .as_bool()
            .unwrap()
    );
    ok(&r, "tape.record_start", json!({"session": rec}));
    ok(
        &r,
        "session.type_text",
        json!({"session": rec, "text": "hunter2"}),
    );
    let sec = ok(&r, "tape.record_stop", json!({"session": rec}));
    assert!(!sec["tape"].as_str().unwrap().contains("hunter2"), "{sec}");
    assert!(
        sec["tape"]
            .as_str()
            .unwrap()
            .contains("secret input omitted")
    );
    assert!(
        r.events_after(0, Duration::from_millis(1))
            .iter()
            .any(|e| e.kind == "tape.recording_started")
    );
}

#[test]
fn copy_mode_moves_selects_and_yanks_without_touching_the_program() {
    let r = rt();
    let s = sh(&r, "printf 'alpha beta\\ngamma delta\\n'; sleep 30");
    wait_for(&r, &s, "gamma delta");
    assert_eq!(
        code(&r, "copymode.move", json!({"session": s, "motion": "left"})),
        "not_found"
    );
    ok(&r, "copymode.enter", json!({"session": s}));
    ok(&r, "copymode.move", json!({"session": s, "motion": "top"}));
    ok(
        &r,
        "copymode.move",
        json!({"session": s, "motion": "line_start"}),
    );
    let w = ok(
        &r,
        "copymode.move",
        json!({"session": s, "motion": "word_next"}),
    );
    assert_eq!((w["row"].clone(), w["col"].clone()), (json!(0), json!(6)));
    ok(&r, "copymode.select", json!({"session": s, "mode": "char"}));
    ok(&r, "copymode.move", json!({"session": s, "motion": "down"}));
    let sel = ok(
        &r,
        "copymode.move",
        json!({"session": s, "motion": "line_end"}),
    );
    assert_eq!(sel["text"], "beta\ngamma delta");
    let found = ok(
        &r,
        "copymode.search",
        json!({"session": s, "query": "delta"}),
    );
    assert_eq!(found["found"], true);
    let y = ok(&r, "copymode.yank", json!({"session": s, "name": "picked"}));
    assert_eq!(y["buffer"], "picked");
    assert!(y["text"].as_str().unwrap().starts_with("beta\ngamma"));
    assert_eq!(
        ok(&r, "buffer.get", json!({"name": "picked"}))["text"],
        y["text"]
    );
    assert_eq!(
        code(&r, "copymode.state", json!({"session": s})),
        "not_found",
        "yank leaves copy mode"
    );
    // Nothing was typed into the program.
    assert_eq!(
        ok(&r, "session.read", json!({"session": s}))["exited"],
        false
    );
    ok(&r, "copymode.enter", json!({"session": s}));
    ok(&r, "copymode.move", json!({"session": s, "motion": "top"}));
    let eol = ok(
        &r,
        "copymode.yank",
        json!({"session": s, "to_end_of_line": true}),
    );
    assert_eq!(eol["text"], "alpha beta");
    assert_eq!(
        code(&r, "copymode.move", json!({"session": s, "motion": "x"})),
        "not_found"
    );
}

#[test]
fn bells_are_events_and_rate_limited() {
    let r = rt();
    ok(
        &r,
        "settings.set",
        json!({"key": "term.bell_min_interval_ms", "value": 60000}),
    );
    let s = sh(
        &r,
        "sleep 0.4; i=0; while [ $i -lt 40 ]; do printf '\\a'; i=$((i+1)); sleep 0.05; done; sleep 30",
    );
    let end = Instant::now() + Duration::from_secs(8);
    let mut n = 0;
    while Instant::now() < end && n == 0 {
        thread::sleep(Duration::from_millis(100));
        n = r
            .events_after(0, Duration::from_millis(1))
            .iter()
            .filter(|e| e.kind == "session.bell" && e.data["session"] == s.as_str())
            .count();
    }
    assert!(n >= 1, "bell announced");
    thread::sleep(Duration::from_millis(2500));
    let bells = r
        .events_after(0, Duration::from_millis(1))
        .iter()
        .filter(|e| e.kind == "session.bell")
        .count();
    assert_eq!(bells, 1, "a 60 s limit folds the rest");
    ok(
        &r,
        "settings.set",
        json!({"key": "term.bell", "value": "none"}),
    );
}

fn plugin_dir(name: &str, body: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("syplug-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    let sh = d.join("act.sh");
    std::fs::write(&sh, body).unwrap();
    std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        d.join("plugin.json"),
        json!({"name": name, "version": "1", "actions": [
            {"name": "echo", "description": "echoes params", "argv": ["/bin/sh", "${PLUGIN_DIR}/act.sh"], "scope": "read", "timeout_ms": 2000},
            {"name": "slow", "description": "sleeps", "argv": ["/bin/sleep", "30"], "timeout_ms": 300}]})
        .to_string(),
    )
    .unwrap();
    d
}

#[test]
fn directory_plugins_are_reviewed_pinned_namespaced_bounded_and_logged() {
    let (r, _d) = rt_dir("plug");
    let dir = plugin_dir(
        "demo",
        "cat >/dev/null; echo 'token=abc123' >&2; echo ran > state-file; echo '{\"saw\":true}'",
    );
    let link = ok(&r, "plugin.link", json!({"dir": dir}));
    assert_eq!(link["active"], false);
    assert!(link["note"].as_str().unwrap().contains("nothing was run"));
    assert!(
        !PathBuf::from(link["state_dir"].as_str().unwrap())
            .join("state-file")
            .exists(),
        "no execution on link"
    );
    // Not active until approved: the action exists in the namespace but refuses.
    assert_eq!(code(&r, "plugin.demo.echo", json!({})), "disabled");
    assert!(
        !ok(&r, "actions.list", json!({}))
            .to_string()
            .contains("plugin.demo.echo")
    );
    ok(
        &r,
        "request.answer",
        json!({"id": link["request"], "approve": true}),
    );
    ok(&r, "plugin.activate", json!({"name": "demo"}));
    let listed = ok(&r, "actions.list", json!({}));
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            // UIX-05: a plugin action is listed with at least the task scope.
            .any(|a| a["name"] == "plugin.demo.echo" && a["scope"] == "task")
    );
    let out = ok(&r, "plugin.demo.echo", json!({"hello": "world"}));
    assert_eq!(out["result"]["saw"], true);
    assert!(
        PathBuf::from(link["state_dir"].as_str().unwrap())
            .join("state-file")
            .exists(),
        "ran in its state dir"
    );
    assert!(
        !out["stderr"].as_str().unwrap().contains("abc123"),
        "redacted: {out}"
    );
    let logs = ok(&r, "plugin.logs", json!({"name": "demo"}));
    assert_eq!(logs["entries"][0]["kind"], "action");
    assert!(!logs.to_string().contains("abc123"));
    // Bounded: a slow action is killed at its timeout.
    assert_eq!(code(&r, "plugin.demo.slow", json!({})), "timeout");
    // Pinned: editing the manifest after review refuses to run.
    assert_eq!(
        ok(&r, "plugin.info", json!({"name": "demo"}))["revision_matches"],
        true
    );
    let mf = dir.join("plugin.json");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&mf).unwrap()).unwrap();
    m["version"] = json!("2");
    std::fs::write(&mf, m.to_string()).unwrap();
    assert_eq!(code(&r, "plugin.demo.echo", json!({})), "revision_changed");
    assert_eq!(
        ok(&r, "plugin.info", json!({"name": "demo"}))["revision_matches"],
        false
    );
    ok(&r, "plugin.disable", json!({"name": "demo"}));
    assert_eq!(code(&r, "plugin.demo.nothing", json!({})), "unknown_method");
    ok(&r, "plugin.unlink", json!({"name": "demo"}));
    assert_eq!(
        code(&r, "plugin.info", json!({"name": "demo"})),
        "not_found"
    );
    // Unlink keeps state unless asked.
    assert!(PathBuf::from(link["state_dir"].as_str().unwrap()).exists());
    ok(&r, "plugin.link", json!({"dir": dir}));
    ok(
        &r,
        "plugin.unlink",
        json!({"name": "demo", "purge_state": true}),
    );
    assert!(!PathBuf::from(link["state_dir"].as_str().unwrap()).exists());
}

#[test]
fn plugin_install_copies_and_refuses_symlinks_and_bad_manifests() {
    let (r, _d) = rt_dir("inst");
    let dir = plugin_dir("copied", "echo '{}'");
    let i = ok(&r, "plugin.install", json!({"dir": dir}));
    assert_eq!(i["installed"], true);
    assert_ne!(
        PathBuf::from(i["dir"].as_str().unwrap()),
        dir.canonicalize().unwrap()
    );
    assert!(
        PathBuf::from(i["dir"].as_str().unwrap())
            .join("act.sh")
            .exists()
    );
    // Editing the original does not affect the pinned copy.
    std::fs::write(dir.join("act.sh"), "echo changed").unwrap();
    assert_eq!(
        ok(&r, "plugin.info", json!({"name": "copied"}))["revision_matches"],
        true
    );
    ok(&r, "plugin.unlink", json!({"name": "copied"}));
    assert!(
        !PathBuf::from(i["dir"].as_str().unwrap()).exists(),
        "installed copy removed on unlink"
    );
    let sl = plugin_dir("linky", "echo");
    std::os::unix::fs::symlink("/etc/passwd", sl.join("evil")).unwrap();
    assert_eq!(
        code(&r, "plugin.install", json!({"dir": sl})),
        "invalid_params"
    );
    let bad = std::env::temp_dir().join(format!("sybad-{}", std::process::id()));
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("plugin.json"), json!({"name": "../x", "version": "1", "actions": [{"name":"a","description":"d","argv":["relative"]}]}).to_string()).unwrap();
    assert_eq!(
        code(&r, "plugin.link", json!({"dir": bad})),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "plugin.link", json!({"dir": "relative/dir"})),
        "invalid_params"
    );
}
