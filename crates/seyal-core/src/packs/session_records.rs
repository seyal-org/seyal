//! What the Automation pack records from live sessions: tape recordings of input (`tape.record_*`)
//! and captures of output (`capture.*`). In memory only; a closed session's records go with it.
//!
//! Core tells every pack about input and about a session being closed, with the pack on or off: a
//! recording that is running when the pack is switched off goes on, as it did when core held it,
//! and `tape.record_stop` returns it once the pack is on again.
//!
//! ## Lock order
//! `recorders` > `sessions`: [`SessionRecords::note_input`] looks at the session's screen (is a
//! password being asked for?) with `recorders` held. So `recorders` is never taken under a runtime
//! lock. `captures` is a leaf apart from a capture's own writer and progress locks.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use crate::{
    proto::ErrorBody,
    runtime::{err, screen_text},
    session::Session,
    sync::LockExt,
    terminal::{capture, tape},
};

/// Recordings at once.
const MAX_RECORDINGS: usize = 16;
/// Input steps one recording keeps; later ones are counted as dropped.
const MAX_STEPS: usize = 2000;

pub(crate) struct Rec {
    pub(crate) items: Vec<tape::Recorded>,
    started: Instant,
    paused: bool,
    pub(crate) dropped: u64,
}

#[derive(Default)]
pub(crate) struct SessionRecords {
    /// Whether `recorders` holds any: input asks this first and, with no recording, takes no lock.
    /// Written only with `recorders` held.
    recording: AtomicBool,
    recorders: Mutex<HashMap<String, Rec>>,
    /// Session -> its running capture.
    pub(crate) captures: Mutex<HashMap<String, capture::Active>>,
}

impl SessionRecords {
    fn note_recording(&self, r: &HashMap<String, Rec>) {
        self.recording.store(!r.is_empty(), Ordering::Release);
    }

    pub(crate) fn start(&self, session: &str) -> Result<(), ErrorBody> {
        let mut r = self.recorders.locked();
        if r.contains_key(session) {
            return Err(err("conflict", format!("already recording {session}")));
        }
        if r.len() >= MAX_RECORDINGS {
            return Err(err("busy", "too many recordings"));
        }
        r.insert(
            session.into(),
            Rec {
                items: vec![],
                started: Instant::now(),
                paused: false,
                dropped: 0,
            },
        );
        self.note_recording(&r);
        Ok(())
    }

    /// Pauses or resumes; `false` when the session is not being recorded.
    pub(crate) fn pause(&self, session: &str, paused: bool) -> bool {
        let mut r = self.recorders.locked();
        r.get_mut(session).map(|rec| rec.paused = paused).is_some()
    }

    /// Ends the recording of `session` and returns it.
    pub(crate) fn stop(&self, session: &str) -> Option<Rec> {
        let mut r = self.recorders.locked();
        let rec = r.remove(session);
        self.note_recording(&r);
        rec
    }

    /// Input sent to `session`, which `find` looks up only when it is being recorded.
    pub(crate) fn note_input(
        &self,
        session: &str,
        bytes: &[u8],
        typed: bool,
        find: impl FnOnce() -> Option<Arc<Session>>,
    ) {
        if !self.recording.load(Ordering::Acquire) {
            return;
        }
        let mut r = self.recorders.locked();
        let Some(rec) = r.get_mut(session) else {
            return;
        };
        if rec.paused {
            return;
        }
        if rec.items.len() >= MAX_STEPS {
            rec.dropped += 1;
            return;
        }
        // A password-style prompt on screen means this input is a secret: keep none of it.
        let secret = find().is_some_and(|s| {
            let t = screen_text(&s.snapshot().screen).to_lowercase();
            t.lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .is_some_and(|l| {
                    l.contains("password") || l.contains("passphrase") || l.contains("secret")
                })
        });
        rec.items.push(tape::Recorded {
            at_ms: rec.started.elapsed().as_millis() as u64,
            bytes: if secret { vec![] } else { bytes.to_vec() },
            typed,
            secret,
        });
    }

    /// `session` is being closed: its recording is dropped and its capture file finished.
    pub(crate) fn forget(&self, session: &str) {
        drop(self.stop(session));
        // The map's lock is released before the capture's writer is waited for.
        let capture = self.captures.locked().remove(session);
        if let Some(c) = capture {
            c.writer.locked().finish();
        }
    }

    pub(crate) fn repair(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        crate::unpoison!(out, "recorders" => self.recorders, "captures" => self.captures);
        if !out.is_empty() {
            // The panic may have come between a change and the flag.
            self.note_recording(&self.recorders.locked());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        packs::repair_tests::{off, repaired},
        runtime::{Runtime, state::contain},
    };

    fn session(rt: &Arc<Runtime>) -> String {
        let v = rt
            .call("session.create", json!({"argv": ["/bin/cat"]}))
            .unwrap();
        v["session"].as_str().unwrap().to_string()
    }

    fn send(rt: &Arc<Runtime>, s: &str, t: &str) {
        rt.call("session.send_text", json!({"session": s, "text": t}))
            .unwrap();
    }

    fn stop(rt: &Arc<Runtime>, s: &str) -> Value {
        rt.call("tape.record_stop", json!({"session": s})).unwrap()
    }

    /// Input with nothing recorded takes no lock of this module: it returns while another thread
    /// holds `recorders`.
    #[test]
    fn input_takes_no_lock_while_nothing_is_recorded() {
        let rt = Runtime::new();
        let s = session(&rt);
        let held = rt.session_records().recorders.locked();
        let (tx, rx) = std::sync::mpsc::channel();
        let (rt2, s2) = (rt.clone(), s.clone());
        let t = std::thread::spawn(move || {
            send(&rt2, &s2, "x");
            tx.send(()).unwrap();
        });
        let r = rx.recv_timeout(std::time::Duration::from_secs(10));
        drop(held);
        t.join().unwrap();
        assert!(r.is_ok(), "input waited for the recorders lock");
        // The flag follows the recordings.
        let flag = || rt.session_records().recording.load(Ordering::Acquire);
        assert!(!flag());
        rt.call("tape.record_start", json!({"session": s})).unwrap();
        assert!(flag());
        send(&rt, &s, "one");
        assert_eq!(stop(&rt, &s)["steps"], 1);
        assert!(!flag());
        rt.call("tape.record_start", json!({"session": s})).unwrap();
        rt.call("session.close", json!({"session": s})).unwrap();
        assert!(!flag(), "closing the session ends its recording");
    }

    /// Input reaches a recording while a settings writer holds the settings lock: the input path
    /// asks no pack for its state.
    #[test]
    fn recorded_input_does_not_wait_for_the_settings_lock() {
        let rt = Runtime::new();
        let s = session(&rt);
        rt.call("tape.record_start", json!({"session": s})).unwrap();
        let held = rt.settings.locked();
        let (tx, rx) = std::sync::mpsc::channel();
        let (rt2, s2) = (rt.clone(), s.clone());
        let t = std::thread::spawn(move || {
            rt2.packs.on_session_input(&rt2, &s2, b"x", false);
            tx.send(()).unwrap();
        });
        let r = rx.recv_timeout(std::time::Duration::from_secs(10));
        drop(held);
        t.join().unwrap();
        assert!(r.is_ok(), "the input hook waited for the settings lock");
        assert_eq!(stop(&rt, &s)["steps"], 1);
    }

    /// As when core held them: a recording that runs when the pack is switched off goes on, and a
    /// session closed while the pack is off takes its recording and capture with it.
    #[test]
    fn a_recording_outlives_the_switch_and_a_close_ends_it_with_the_pack_off() {
        let rt = Runtime::new();
        let (a, b) = (session(&rt), session(&rt));
        for s in [&a, &b] {
            rt.call("tape.record_start", json!({"session": s})).unwrap();
        }
        let dir = crate::test_support::root().join(format!("sy-records-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        rt.call("files.roots", json!({"set": [dir]})).unwrap();
        rt.call(
            "capture.start",
            json!({"session": b, "path": dir.join("b.log"), "redact": true}),
        )
        .unwrap();
        off(&rt, &["automation"]);
        send(&rt, &a, "kept");
        send(&rt, &b, "gone");
        // An unfinished line waits in memory for its end (it may turn out to hold a secret).
        let end = Instant::now() + std::time::Duration::from_secs(10);
        while !screen_text(&rt.get(&b).unwrap().snapshot().screen).contains("gone") {
            assert!(Instant::now() < end, "the echo never came");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let log = || std::fs::read_to_string(dir.join("b.log")).unwrap();
        assert_eq!(log(), "");
        rt.call("session.close", json!({"session": b})).unwrap();
        assert!(rt.session_records().captures.locked().is_empty());
        assert_eq!(log(), "gone", "the close finishes the file");
        let _ = crate::test_support::remove_own(&dir);
        rt.call(
            "settings.set",
            json!({"key": "packs.automation", "value": "on"}),
        )
        .unwrap();
        assert_eq!(stop(&rt, &a)["steps"], 1);
        let e = rt
            .call("tape.record_stop", json!({"session": b}))
            .unwrap_err();
        assert_eq!(e.code, "not_found");
    }

    #[test]
    fn poisoned_records_are_repaired_with_the_pack_off_and_the_recording_goes_on() {
        let rt = Runtime::new();
        let s = session(&rt);
        rt.call("tape.record_start", json!({"session": s})).unwrap();
        off(&rt, &["automation"]);
        contain(&rt, "test", || {
            let _r = rt.session_records().recorders.locked();
            let _c = rt.session_records().captures.locked();
            panic!("died holding the records");
        });
        assert!(!rt.session_records().recorders.is_poisoned());
        assert!(!rt.session_records().captures.is_poisoned());
        let names = repaired(&rt);
        for n in ["recorders", "captures"] {
            assert!(names.iter().any(|x| x == n), "{n}: {names:?}");
        }
        send(&rt, &s, "after");
        assert_eq!(rt.session_records().stop(&s).unwrap().items.len(), 1);
    }
}
