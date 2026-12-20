//! Programs that ask the terminal for its colours (OSC 10/11/12/4) get the active theme's answer,
//! so tools that adapt to light or dark (editors, agent CLIs) pick the right one (CORE-035).
mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::{engine::api::Theme, runtime::Runtime};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// Starts `script` in a session whose theme is `theme`, waits for `want` on its screen.
fn run(theme: &Theme, script: &str, want: &str) -> String {
    let r = Runtime::new();
    // The session starts with the theme in place: core applies `term.theme` before the first read.
    let name = if *theme == Theme::seyal_light() {
        "porcelain"
    } else {
        "graphite"
    };
    ok(
        &r,
        "settings.set",
        json!({"key": "term.theme", "value": name}),
    );
    let argv: Vec<&str> = vec!["/bin/sh", "-c", script];
    let s = ok(
        &r,
        "session.create",
        json!({"argv": argv, "cols": 100, "rows": 30}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string();
    let w = ok(
        &r,
        "session.wait",
        json!({"session": s, "contains": want, "timeout_ms": 15000}),
    );
    assert_eq!(w["matched"], true, "waiting for {want:?}: {}", w["text"]);
    w["text"].as_str().unwrap_or("").to_string()
}

/// Asks for `query` and prints what the terminal answered, without the escape bytes.
fn ask(query: &str, reply_len: usize) -> String {
    format!(
        "stty raw -echo; printf '{query}'; r=$(dd bs=1 count={reply_len} 2>/dev/null); stty sane; \
         printf 'ANSWER=%s\\n' \"$(printf %s \"$r\" | tr -d '\\033' | tr -d '\\\\')\"; sleep 1"
    )
}

#[test]
fn background_foreground_cursor_and_palette_queries_follow_the_theme() {
    for (name, theme) in [
        ("light", Theme::seyal_light()),
        ("dark", Theme::seyal_dark()),
    ] {
        let hex = |c: seyal_core::engine::api::Rgb| {
            format!(
                "{0:02x}{0:02x}/{1:02x}{1:02x}/{2:02x}{2:02x}",
                c.0, c.1, c.2
            )
        };
        // 25 bytes: ESC ] 11 ; rgb:xxxx/xxxx/xxxx ESC \
        let t = run(&theme, &ask(r"\033]11;?\033\\", 25), "ANSWER=]11;rgb:");
        assert!(
            t.contains(&format!("ANSWER=]11;rgb:{}", hex(theme.background))),
            "{name} bg: {t}"
        );
        let t = run(&theme, &ask(r"\033]10;?\033\\", 25), "ANSWER=]10;rgb:");
        assert!(
            t.contains(&format!("ANSWER=]10;rgb:{}", hex(theme.foreground))),
            "{name} fg: {t}"
        );
        let t = run(&theme, &ask(r"\033]12;?\033\\", 25), "ANSWER=]12;rgb:");
        assert!(
            t.contains(&format!("ANSWER=]12;rgb:{}", hex(theme.cursor))),
            "{name} cursor: {t}"
        );
        // 4;4 is blue: ESC ] 4 ; 4 ; rgb:... ESC \  = 26 bytes
        let t = run(&theme, &ask(r"\033]4;4;?\033\\", 26), "ANSWER=]4;4;rgb:");
        assert!(
            t.contains(&format!("ANSWER=]4;4;rgb:{}", hex(theme.ansi[4]))),
            "{name} blue: {t}"
        );
    }
}

#[test]
fn malformed_queries_are_ignored_and_input_stays_intact() {
    let theme = Theme::seyal_light();
    // A truncated query, a query with junk and an oversized one are swallowed; the shell still
    // reads its own input afterwards.
    let junk = "x".repeat(4000);
    let script = format!(
        "printf '\\033]11;\\033\\\\\\033]4;99999;?\\007\\033]10;{junk}\\007\\033]4;;;;?\\007'; echo STILL-WORKS"
    );
    let t = run(&theme, &script, "STILL-WORKS");
    assert!(t.contains("STILL-WORKS"));
}

#[test]
fn vim_detects_the_background_from_the_session_environment() {
    if std::process::Command::new("vim")
        .arg("--version")
        .output()
        .is_err()
    {
        common::skipped("vim is not installed");
        return;
    }
    let dir = std::env::temp_dir().join(format!("syvim-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, theme, want) in [
        ("light", "porcelain", "background=light"),
        ("dark", "graphite", "background=dark"),
    ] {
        let r = Runtime::new();
        ok(
            &r,
            "settings.set",
            json!({"key": "term.theme", "value": theme}),
        );
        let out = dir.join(name);
        let script = "TERM=xterm-256color vim -u DEFAULTS -i NONE -n; echo VIM-DONE";
        let argv: Vec<&str> = vec!["/bin/sh", "-c", script];
        let s = ok(
            &r,
            "session.create",
            json!({"argv": argv, "cols": 100, "rows": 30}),
        )["session"]
            .as_str()
            .unwrap()
            .to_string();
        // Vim reads COLORFGBG (set from the theme); it needs a moment to start.
        std::thread::sleep(std::time::Duration::from_millis(2500));
        ok(
            &r,
            "session.send_text",
            json!({"session": s, "text": format!(":redir! > {} | silent set background? | redir END | qa!\r", out.display())}),
        );
        let w = ok(
            &r,
            "session.wait",
            json!({"session": s, "contains": "VIM-DONE", "timeout_ms": 15000}),
        );
        assert_eq!(w["matched"], true, "{}", w["text"]);
        let got = std::fs::read_to_string(&out).unwrap_or_default();
        assert!(got.contains(want), "{name}: vim said {got:?}");
    }
}
