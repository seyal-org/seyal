//! A copy-mode selection stays on the text it was set on: across scrolling, new output, dropped
//! scrollback, resizes and the full-screen (alternate) screen.
mod common;

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

struct Term {
    rt: Arc<Runtime>,
    id: String,
    go: PathBuf,
}

impl Term {
    /// A shell that runs `script`, in which `gate` waits for the next `release`.
    fn new(name: &str, script: &str) -> Term {
        let d = std::env::temp_dir().join(format!("sycm-{}-{name}", std::process::id()));
        let _ = common::remove_own(&d);
        std::fs::create_dir_all(&d).unwrap();
        let go = d.join("go");
        let script = format!(
            "gate() {{ while [ ! -e '{0}' ]; do sleep 0.05; done; rm '{0}'; }}\nsaid() {{ : > '{1}'/\"$1\"; }}\n{script}\nsleep 60",
            go.display(),
            d.display()
        );
        let rt = Runtime::new();
        let id = rt
            .call("session.create", json!({"argv": ["/bin/sh", "-c", script]}))
            .unwrap()["session"]
            .as_str()
            .unwrap()
            .to_string();
        Term { rt, id, go }
    }

    fn call(&self, m: &str, mut p: Value) -> Value {
        p["session"] = json!(self.id);
        self.rt.call(m, p).unwrap()
    }

    fn release(&self) {
        std::fs::write(&self.go, "").unwrap();
    }

    /// Waits until the script reported `step`, then for the terminal to take the output in.
    fn wait_for(&self, step: &str) {
        let done = self.go.with_file_name(step);
        let end = Instant::now() + Duration::from_secs(60);
        while !done.exists() {
            assert!(Instant::now() < end, "no {step}");
            std::thread::sleep(Duration::from_millis(30));
        }
        std::thread::sleep(Duration::from_millis(700));
    }

    fn state(&self) -> Value {
        self.call("copymode.state", json!({}))
    }

    fn motion(&self, motion: &str, count: u64) -> Value {
        self.call("copymode.move", json!({"motion": motion, "count": count}))
    }

    /// Enters copy mode and selects whole lines from the view's row `from` down `more` rows.
    fn select(&self, from: u64, more: u64) -> String {
        self.call("copymode.enter", json!({}));
        self.motion("top", 1);
        self.motion("down", from);
        self.call("copymode.select", json!({"mode": "line"}));
        self.motion("down", more)["text"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        let _ = self.rt.shutdown(Duration::from_secs(1));
    }
}

const LINES: &str = "i=0; while [ $i -lt 300 ]; do echo line$i; i=$((i+1)); done; said READY";

#[test]
fn scrolling_away_and_back_keeps_the_selection() {
    let t = Term::new("round", LINES);
    t.wait_for("READY");
    let before = t.select(5, 2);
    assert_eq!(before.lines().count(), 3, "{before:?}");
    t.motion("page_up", 2);
    let after = t.motion("page_down", 2);
    assert_eq!(after["text"], before.as_str());
    // All the way to the oldest line and back (these also move the cursor: put it back).
    t.motion("history_top", 1);
    t.motion("history_bottom", 1);
    t.motion("top", 1);
    assert_eq!(t.motion("down", 7)["text"], before.as_str());
    // Yanked after the round trip, it is the same text.
    assert_eq!(t.call("copymode.yank", json!({}))["text"], before.as_str());
}

#[test]
fn output_arriving_while_scrolled_or_not_leaves_the_selection_on_its_text() {
    let t = Term::new(
        "output",
        &format!("{LINES}; gate; echo more1; echo more2; said MORE; gate; echo x1; said LAST"),
    );
    t.wait_for("READY");
    let before = t.select(10, 1);
    let first = before.lines().next().unwrap().to_string();
    // At the live screen: the anchored line moves up as lines are added.
    t.release();
    t.wait_for("MORE");
    let now = t.state();
    assert_eq!(now["anchor"]["row"], 8, "{now}");
    assert!(now["text"].as_str().unwrap().starts_with(&first), "{now}");
    // While scrolled up, output does not move the view.
    t.motion("page_up", 1);
    let seen = t.state();
    t.release();
    t.wait_for("LAST");
    assert_eq!(t.state()["anchor"], seen["anchor"]);
    assert_eq!(t.state()["text"], seen["text"]);
}

#[test]
fn swapping_ends_brings_a_scrolled_away_anchor_into_view() {
    let t = Term::new("swap", LINES);
    t.wait_for("READY");
    let first = t.select(5, 1).lines().next().unwrap().to_string();
    // The cursor, three pages up, is on this line.
    t.motion("page_up", 3);
    let row = t.state()["row"].as_u64().unwrap();
    let v = t.call("copymode.swap_ends", json!({}));
    // The cursor went to the old anchor; the selection runs up to where the cursor was.
    let text = v["text"].as_str().unwrap();
    assert_eq!(text.lines().last(), Some(first.as_str()), "{v}");
    let back = t.call("copymode.swap_ends", json!({}));
    let text = back["text"].as_str().unwrap();
    assert_eq!(
        (&back["row"], &back["anchor"]["row"]),
        (&json!(0), &json!(23)),
        "{back}"
    );
    // 282 is three pages of 24 rows above the newest; the cursor's line came back exactly.
    let top = 277 - 3 * 24;
    assert_eq!(
        text.lines().next(),
        Some(format!("line{}", top + row).as_str()),
        "{back}"
    );
}

#[test]
fn a_height_change_and_the_alternate_screen_keep_the_selection() {
    let t = Term::new(
        "alt",
        &format!(
            "{LINES}; gate; printf '\\033[?1049h'; said FULL; gate; printf '\\033[?1049l'; said BACK"
        ),
    );
    t.wait_for("READY");
    let before = t.select(5, 2);
    t.rt.call(
        "session.resize",
        json!({"session": t.id, "cols": 80, "rows": 14}),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    t.motion("history_bottom", 1);
    t.motion("page_up", 2);
    let small = t.state();
    assert!(small["anchor"]["row"].is_u64(), "{small}");
    t.rt.call(
        "session.resize",
        json!({"session": t.id, "cols": 80, "rows": 24}),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    t.release();
    t.wait_for("FULL");
    assert!(
        t.state()["anchor"].is_null(),
        "not shown on the other screen"
    );
    t.release();
    t.wait_for("BACK");
    t.motion("history_bottom", 1);
    let first = before.lines().next().unwrap();
    let after = t.state();
    let row = after["anchor"]["row"].as_u64().unwrap();
    t.motion("top", 1);
    t.motion("down", row);
    assert!(t.state()["text"].as_str().unwrap().contains(first));
}

#[test]
fn dropped_scrollback_moves_the_anchor_with_its_line_or_drops_it() {
    // More output than the scrollback keeps, in two steps.
    let t = Term::new(
        "trim",
        "i=0; pad=$(printf '%070d' 0); while [ $i -lt 4000 ]; do echo \"a$i $pad\"; i=$((i+1)); done; \
         said READY; gate; i=0; while [ $i -lt 600 ]; do echo \"b$i $pad\"; i=$((i+1)); done; said MORE; \
         gate; i=0; while [ $i -lt 30000 ]; do echo \"c$i $pad\"; i=$((i+1)); done; said DONE",
    );
    t.wait_for("READY");
    let before = t.select(3, 1).lines().next().unwrap().to_string();
    t.release();
    t.wait_for("MORE");
    t.motion("page_up", 25);
    let v = t.state();
    // 25 pages up is back at it: the line under the anchor is the selected one.
    let row = v["anchor"]["row"].as_u64().unwrap();
    assert!(row > 0 && row < 23, "{v}");
    t.motion("top", 1);
    assert_eq!(t.motion("down", row)["text"], before.as_str());
    t.release();
    t.wait_for("DONE");
    let kept = t.call("session.screen", json!({}))["scroll"]["history"]
        .as_u64()
        .unwrap();
    assert!(kept < 34_000, "nothing was dropped: {kept}");
    let v = t.state();
    // Its line is gone: so is the selection, rather than standing on other text.
    assert_eq!(v["selection"], "none", "{v}");
}

#[test]
fn blank_and_wrapped_lines_around_the_anchor_do_not_move_it() {
    // Blank lines first, then a line long enough to wrap, then ordinary ones.
    let t = Term::new(
        "blank",
        "echo; echo; echo; printf '%0100d\\n' 7; echo; echo mark; i=0; \
         while [ $i -lt 100 ]; do echo line$i; i=$((i+1)); done; said READY",
    );
    t.wait_for("READY");
    for row in [1, 3, 4, 5] {
        t.call("copymode.enter", json!({}));
        t.motion("history_top", 1);
        t.motion("down", row);
        t.call("copymode.select", json!({"mode": "line"}));
        let before = t.motion("down", 3)["text"].as_str().unwrap().to_string();
        let anchor = t.state()["anchor"].clone();
        t.motion("page_down", 2);
        assert_eq!(t.state()["selection"], "line", "row {row}");
        t.motion("page_up", 2);
        assert_eq!(t.state()["anchor"], anchor, "row {row}");
        assert_eq!(t.state()["text"], before.as_str(), "row {row}");
        t.call("copymode.cancel", json!({}));
    }
}
