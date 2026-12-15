#![allow(dead_code, reason = "each test binary uses a subset")]
//! Shared probe for the F14 compatibility tests: byte-exact checks through a real PTY. A child puts its terminal in raw mode
//! and copies whatever it receives to a file, so the assertions compare the exact bytes a program
//! would read (keys, paste, replies to queries, mouse and focus reports, EOF), not a rendering of
//! them. Everything runs in the private environment of `mod common;`.
use crate::common;

use std::{
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

pub fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

pub fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

pub fn tmp(tag: &str) -> PathBuf {
    common::unique_dir(tag).join("bytes")
}

/// A session whose program has run `prelude` (printf escapes, written to the terminal while it is
/// already raw) and then copies its input to a file.
pub struct Probe {
    pub rt: Arc<Runtime>,
    pub sid: String,
    file: PathBuf,
    seen: std::cell::Cell<usize>,
}

impl Probe {
    pub fn new(prelude: &str) -> Self {
        Self::sized(prelude, 80, 24)
    }

    pub fn sized(prelude: &str, cols: u16, rows: u16) -> Self {
        Self::configured(prelude, cols, rows, |_| {})
    }

    /// Like `sized`, after `setup` has changed the runtime (settings) and before the program runs.
    pub fn configured(
        prelude: &str,
        cols: u16,
        rows: u16,
        setup: impl FnOnce(&Arc<Runtime>),
    ) -> Self {
        let rt = Runtime::new();
        setup(&rt);
        let file = tmp("probe");
        let script = format!(
            "stty raw -echo; printf '{prelude}'; echo ready; exec cat > {}",
            file.display()
        );
        let sid = ok(
            &rt,
            "session.create",
            json!({"argv": ["/bin/sh", "-c", script], "cols": cols, "rows": rows}),
        )["session"]
            .as_str()
            .unwrap()
            .to_string();
        let p = Self {
            rt,
            sid,
            file,
            seen: std::cell::Cell::new(0),
        };
        p.wait_screen("ready");
        p
    }

    pub fn wait_screen(&self, text: &str) {
        let w = ok(
            &self.rt,
            "session.wait",
            json!({"session": self.sid, "contains": text, "timeout_ms": 60000}),
        );
        assert_eq!(w["matched"], true, "waiting for {text:?}: {}", w["text"]);
    }

    pub fn send(&self, text: &str) {
        ok(
            &self.rt,
            "session.send_text",
            json!({"session": self.sid, "text": text}),
        );
    }

    pub fn key(&self, key: &str, mods: &[&str]) {
        let mut p = json!({"session": self.sid, "key": key});
        for m in mods {
            p[*m] = json!(true);
        }
        ok(&self.rt, "session.send_key", p);
    }

    pub fn screen(&self) -> Value {
        ok(&self.rt, "session.screen", json!({"session": self.sid}))
    }

    pub fn bytes(&self) -> Vec<u8> {
        std::fs::read(&self.file).unwrap_or_default()
    }

    /// Waits until the program has read `n` bytes (without the sentinel).
    pub fn wait_len(&self, n: usize) {
        until(&format!("{n} bytes at the program"), || {
            self.bytes().len() >= n
        });
    }

    /// Everything the program read up to now, once a sentinel proves that nothing earlier is still
    /// in flight (so a duplicated or stray byte cannot hide behind a short wait).
    pub fn received(&self) -> Vec<u8> {
        ok(
            &self.rt,
            "session.send_text",
            json!({"session": self.sid, "text": "\u{ff}~END~"}),
        );
        // The text above is UTF-8 (c3 bf ...); the raw sentinel is what the program sees.
        let tail = "\u{ff}~END~".as_bytes();
        // The previous call's sentinel is still at the end of the file until the new one lands.
        let after = self.seen.get();
        until("sentinel", || {
            let b = self.bytes();
            b.len() >= after + tail.len() && b.ends_with(tail)
        });
        let mut b = self.bytes();
        b.truncate(b.len() - tail.len());
        // Each call returns only what arrived since the previous one (the sentinel stays in the file).
        let from = self.seen.replace(b.len() + tail.len());
        b.split_off(from.min(b.len()))
    }
}

/// Dumps what a probe saw as printable text, for failure messages.
pub fn show(b: &[u8]) -> String {
    b.iter()
        .map(|c| match c {
            0x1b => "\\e".to_string(),
            0x20..=0x7e => (*c as char).to_string(),
            _ => format!("\\x{c:02x}"),
        })
        .collect()
}
