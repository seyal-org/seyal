//! A new program in the pane an ended one was in, under the old output and a line saying when
//! (`remote.reopen_session`). Nothing is typed into it.

use crate::persistence::restore::{old_lines, show_old_lines};
use crate::runtime::Runtime;
use crate::runtime::sessions::Replacing;
use crate::runtime::state::SessMeta;

impl Runtime {
    /// Starts `argv` in `pane`, whose session `old` has ended, and ends `old`. Returns the new
    /// session and how many old lines are shown again.
    pub(crate) fn reopen_in_pane(
        &self,
        pane: &str,
        old: &str,
        argv: &[String],
        meta: SessMeta,
    ) -> Result<(String, usize), crate::proto::ErrorBody> {
        let ended = self.get(old)?;
        let old_text = old_lines(self, old, &ended)?;
        let screen = ended.snapshot().screen;
        let rows = u16::try_from(screen.rows.len()).unwrap_or(0);
        let environment = meta.environment.clone();
        let saved = meta.pane_origin.as_ref().map(|o| crate::layout::SavedHost {
            id: o.id.clone(),
            label: o.label.clone(),
            endpoint: meta.host.clone().unwrap_or_default(),
        });
        let line = crate::persistence::restore::reconnect_line(&local_time());
        let mut meta = meta;
        meta.reconnect_line = Some(line.clone());
        let session = self.new_session_replacing(
            argv,
            (screen.cols > 0).then_some(screen.cols),
            (rows > 0).then_some(rows),
            meta,
            Replacing {
                old,
                pane,
                environment,
                saved_host: saved,
            },
        )?;
        // Held until here: what it prints stays below the old lines and the line.
        let shown = self.get(&session).map_or(0, |new| {
            // However this ends, a panic included, the program's output is read.
            let _release = ReleaseOnDrop(&new);
            show_old_lines(self, &new, old_text, &line)
        });
        Ok((session, shown))
    }
}

struct ReleaseOnDrop<'a>(&'a crate::session::Session);

impl Drop for ReleaseOnDrop<'_> {
    fn drop(&mut self) {
        self.0.release(Vec::new());
    }
}

/// This machine's clock as `HH:MM` in the person's time zone, read in this process
/// (`platform::zone`); UTC if the zone cannot be read.
pub(crate) fn local_time() -> String {
    let now = crate::platform::now_ms() / 1000;
    crate::platform::zone::local_hhmm(i64::try_from(now).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::runtime::state::SessMeta;

    #[test]
    fn a_start_that_fails_leaves_the_ended_session_in_place() {
        let d = crate::test_support::unique_dir("reopen-fails");
        let r = crate::runtime::Runtime::with_state(Some(d.join("layout.json")));
        let v = r
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "exit 3"]}))
            .unwrap();
        let (pane, old) = (v["pane"].as_str().unwrap(), v["session"].as_str().unwrap());
        r.call(
            "session.wait",
            json!({"session": old, "until_exit": true, "timeout_ms": 20000}),
        )
        .unwrap();
        let gone = vec![d.join("no-such-program").display().to_string()];
        assert!(
            r.reopen_in_pane(pane, old, &gone, SessMeta::default())
                .is_err()
        );
        assert_eq!(r.pane_session(pane).as_deref(), Some(old));
        assert!(r.session(old).is_some());
    }

    #[test]
    fn a_history_read_timeout_preserves_the_ended_session_for_retry() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex, mpsc};
        use std::time::Duration;

        let d = crate::test_support::unique_dir("reopen-history-timeout");
        let r = crate::runtime::Runtime::with_state(Some(d.join("layout.json")));
        let gate = Arc::new(Mutex::new(()));
        let armed = Arc::new(AtomicBool::new(false));
        let (entered, wake) = mpsc::sync_channel(1);
        r.set_session_wake({
            let (gate, armed) = (gate.clone(), armed.clone());
            move || {
                if armed.load(Ordering::SeqCst) {
                    let _ = entered.try_send(());
                    drop(gate.lock().unwrap());
                }
            }
        });
        let pane_and_session = r
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "exit 0"]}))
            .unwrap();
        let pane = pane_and_session["pane"].as_str().unwrap();
        let old = pane_and_session["session"].as_str().unwrap();
        r.call(
            "session.wait",
            json!({"session": old, "until_exit": true, "timeout_ms": 20000}),
        )
        .unwrap();

        let starts = counting_starts(&r);
        let marker = "output retained for retry";
        let argv = ["/bin/cat".to_owned()];
        let held = gate.lock().unwrap();
        armed.store(true, Ordering::SeqCst);
        r.get(old)
            .unwrap()
            .inject_output(format!("{marker}\r\n").into_bytes());
        wake.recv_timeout(Duration::from_secs(20)).unwrap();
        let error = r
            .reopen_in_pane(pane, old, &argv, SessMeta::default())
            .err();
        armed.store(false, Ordering::SeqCst);
        drop(held);

        assert_eq!(error.as_ref().map(|e| e.code.as_str()), Some("timeout"));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
        assert_eq!(r.pane_session(pane).as_deref(), Some(old));
        let (new, carried) = r
            .reopen_in_pane(pane, old, &argv, SessMeta::default())
            .unwrap();
        assert!(carried > 0);
        r.call(
            "session.wait",
            json!({"session": new, "contains": marker, "timeout_ms": 20000}),
        )
        .unwrap();
    }

    /// An ended pane to reconnect, and a flag file its next program would leave.
    fn ended_pane(name: &str) -> (std::sync::Arc<crate::runtime::Runtime>, String, String) {
        let d = crate::test_support::unique_dir(name);
        let r = crate::runtime::Runtime::with_state(Some(d.join("layout.json")));
        let v = r
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "exit 0"]}))
            .unwrap();
        let (pane, old) = (v["pane"].as_str().unwrap(), v["session"].as_str().unwrap());
        r.call(
            "session.wait",
            json!({"session": old, "until_exit": true, "timeout_ms": 20000}),
        )
        .unwrap();
        (r, pane.to_owned(), old.to_owned())
    }

    fn limit(r: &std::sync::Arc<crate::runtime::Runtime>, n: u64) {
        r.call(
            "settings.set",
            json!({"key": "core.max_sessions", "value": n}),
        )
        .unwrap();
    }

    fn counting_starts(
        r: &crate::runtime::Runtime,
    ) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        let starts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = starts.clone();
        *r.session_start_checkpoint.lock().unwrap() =
            Some(std::sync::Arc::new(move |_, point, _| {
                if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            }));
        starts
    }

    #[test]
    fn a_reconnect_refused_at_the_limit_starts_nothing_and_holds_nothing() {
        let (r, pane, old) = ended_pane("reopen-at-limit");
        r.call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
            .unwrap();
        limit(&r, 1);
        let starts = counting_starts(&r);
        let argv = vec!["true".to_owned()];
        for n in 0..300 {
            let e = r
                .reopen_in_pane(&pane, &old, &argv, SessMeta::default())
                .unwrap_err();
            assert_eq!(
                (e.code.as_str(), e.message.as_str()),
                ("busy", "too many sessions"),
                "{n}"
            );
        }
        limit(&r, 16);
        let gone = r.reopen_in_pane("p999", &old, &argv, SessMeta::default());
        assert_eq!(gone.unwrap_err().code, "not_found");
        assert_eq!(starts.load(std::sync::atomic::Ordering::SeqCst), 0);
        r.call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
            .unwrap();
    }

    /// The pane goes while the program starts: the late check refuses, and nothing stays held.
    #[test]
    fn a_reconnect_refused_after_its_start_gives_everything_back() {
        let (r, pane, old) = ended_pane("reopen-refused-late");
        let held = pane.clone();
        *r.session_start_checkpoint.lock().unwrap() =
            Some(std::sync::Arc::new(move |rt, point, _| {
                if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    let mut model = rt.model.locked();
                    if let Some(p) = model.panes.iter_mut().find(|p| p.id == held) {
                        p.session = "s0".into();
                    }
                }
            }));
        let argv = vec!["true".to_owned()];
        for n in 0..300 {
            let e = r
                .reopen_in_pane(&pane, &old, &argv, SessMeta::default())
                .unwrap_err();
            assert_eq!(e.code, "not_found", "{n}: {}", e.message);
            let mut model = r.model.locked();
            model
                .panes
                .iter_mut()
                .find(|p| p.id == pane)
                .unwrap()
                .session = old.clone();
        }
        *r.session_start_checkpoint.lock().unwrap() = None;
        r.call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 30"]}))
            .unwrap();
    }

    #[test]
    fn the_old_output_is_above_a_program_that_prints_at_once_every_time() {
        let d = crate::test_support::unique_dir("reopen-order");
        let r = crate::runtime::Runtime::with_state(Some(d.join("layout.json")));
        let v = r
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "echo first"]}))
            .unwrap();
        let pane = v["pane"].as_str().unwrap();
        let mut session = v["session"].as_str().unwrap().to_owned();
        let ended = |session: &str| {
            r.call(
                "session.wait",
                json!({"session": session, "until_exit": true, "timeout_ms": 20000}),
            )
            .unwrap();
        };
        // `cat` prints the file as soon as it starts, then stays until it is told to end: macOS can
        // drop what a program printed last when it ends before that was read.
        let file = d.join("marker");
        let argv = ["cat", file.to_str().unwrap(), "-"].map(str::to_owned);
        for n in 0..200 {
            ended(&session);
            let marker = format!("fresh-{n}-end");
            std::fs::write(&file, format!("{marker}\n")).unwrap();
            let (new, _) = r
                .reopen_in_pane(pane, &session, &argv, SessMeta::default())
                .unwrap();
            r.call(
                "session.wait",
                json!({"session": new, "contains": marker, "timeout_ms": 20000}),
            )
            .unwrap();
            let read = r.call("session.read", json!({"session": new})).unwrap();
            let text = read["text"].as_str().unwrap();
            let line = text.rfind("— reconnected ").unwrap();
            let at = text
                .find(&marker)
                .unwrap_or_else(|| panic!("reconnect {n}: missing fresh output"));
            assert!(line < at, "reconnect {n}: output preceded the boundary");
            r.call(
                "session.send_key",
                json!({"session": new, "key": "d", "ctrl": true}),
            )
            .unwrap();
            session = new;
        }
    }

    #[test]
    fn a_reader_sees_the_old_session_or_the_new_one_never_a_detached_one() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let d = crate::test_support::unique_dir("reopen-atomic");
        let r = crate::runtime::Runtime::with_state(Some(d.join("layout.json")));
        let v = r
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "exit 0"]}))
            .unwrap();
        let pane = v["pane"].as_str().unwrap().to_owned();
        let mut session = v["session"].as_str().unwrap().to_owned();
        let done = std::sync::Arc::new(AtomicBool::new(false));
        let reader = {
            let (r, done) = (r.clone(), done.clone());
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    // One reading of both tables, as a listing takes them.
                    let sessions = r.sessions.locked();
                    let model = r.model.locked();
                    let bound: Vec<&String> = model.panes.iter().map(|p| &p.session).collect();
                    let detached: Vec<&String> =
                        sessions.keys().filter(|s| !bound.contains(s)).collect();
                    let missing = bound.iter().any(|s| !sessions.contains_key(*s));
                    assert!(detached.is_empty() && !missing, "{detached:?} {bound:?}");
                    drop(model);
                    drop(sessions);
                    std::thread::yield_now();
                }
            })
        };
        for _ in 0..100 {
            r.call(
                "session.wait",
                json!({"session": session, "until_exit": true, "timeout_ms": 20000}),
            )
            .unwrap();
            let argv = vec!["true".to_owned()];
            session = r
                .reopen_in_pane(&pane, &session, &argv, SessMeta::default())
                .unwrap()
                .0;
            assert!(!reader.is_finished(), "the reader saw a half state");
        }
        done.store(true, Ordering::Relaxed);
        reader.join().unwrap();
    }

    mod old_lines {
        use std::sync::Arc;

        use serde_json::{Value, json};

        use crate::runtime::Runtime;
        use crate::runtime::state::SessMeta;

        /// A pane whose program printed `script` and ended, in a runtime with saved state.
        struct Ended {
            r: Arc<Runtime>,
            d: std::path::PathBuf,
            pane: String,
            session: String,
        }

        fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
            r.call(m, p)
                .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
        }

        fn ended(name: &str, script: &str) -> Ended {
            let d = crate::test_support::unique_dir(&format!("old-lines-{name}"));
            let r = Runtime::with_state(Some(d.join("layout.json")));
            let v = ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
            let e = Ended {
                pane: v["pane"].as_str().unwrap().into(),
                session: v["session"].as_str().unwrap().into(),
                r,
                d,
            };
            e.settle(&e.session);
            e
        }

        impl Ended {
            fn settle(&self, session: &str) {
                let p = json!({"session": session, "until_exit": true, "timeout_ms": 20000});
                ok(&self.r, "session.wait", p);
            }

            fn read_output_then_exit(&self, session: &str, marker: &str) {
                screen_with(&self.r, session, marker);
                let end_of_input = json!({"session": session, "key": "d", "ctrl": true});
                ok(&self.r, "session.send_key", end_of_input);
                self.settle(session);
            }

            /// Reconnects; returns the new session and what it shows.
            fn reopen(&mut self) -> (usize, String) {
                let marker = format!("new-output-{}", self.session);
                let argv = [
                    "/bin/sh",
                    "-c",
                    "stty -echo; printf '%s\\n' \"$1\"; read -r _ || :",
                    "reopen",
                    &marker,
                ]
                .map(str::to_owned);
                let (new, shown) = self
                    .r
                    .reopen_in_pane(&self.pane, &self.session, &argv, SessMeta::default())
                    .unwrap();
                self.session = new;
                self.read_output_then_exit(&self.session, &marker);
                (shown, self.screen())
            }

            fn screen(&self) -> String {
                let p = json!({"session": self.session});
                ok(&self.r, "session.read", p)["text"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            }

            fn history_on(&self) {
                ok(&self.r, "history.policy", json!({"enabled": true}));
            }

            /// What is saved for the session the pane shows now, as `history.get` gives it.
            fn saved(&self) -> String {
                ok(&self.r, "history.save", json!({"session": self.session}));
                ok(&self.r, "history.get", json!({"session": self.session})).to_string()
            }

            /// Only the line and what the new program printed.
            fn shows_nothing_old(&mut self) {
                let (shown, text) = self.reopen();
                assert_eq!(shown, 0, "reconnect carried old lines");
                assert!(!text.contains("marker"), "old fixture text is visible");
                let line = text.find("— reconnected ").unwrap();
                assert!(
                    line < text.find("new-output").unwrap(),
                    "output preceded the boundary"
                );
            }
        }

        const PRINT: &str = "echo old-marker-line; echo two";

        #[test]
        fn are_masked_like_saved_history() {
            let mut e = ended(
                "masked",
                "echo old-marker-line; echo 'password=hunter2'; printf 'aaaaaaaaaaaa zebra-%s-crossing bbbbbbbbbb\\n' phrase",
            );
            let id = e.session.clone();
            let narrow = json!({"session": id, "cols": 16, "rows": 30});
            ok(&e.r, "session.resize", narrow);
            ok(
                &e.r,
                "privacy.config",
                json!({"redact": ["zebra-phrase-crossing"]}),
            );
            let (shown, text) = e.reopen();
            assert!(shown >= 3, "reconnect carried only {shown} lines");
            let joined: String = text.split('\n').collect();
            for gone in ["hunter2", "zebra", "phrase-cross"] {
                assert!(!joined.contains(gone), "redaction was incomplete");
            }
            assert!(joined.contains("old-marker-line"), "missing prior output");
        }

        #[test]
        fn are_not_shown_after_saved_history_was_deleted() {
            let mut e = ended("deleted", PRINT);
            e.history_on();
            ok(
                &e.r,
                "privacy.delete",
                json!({"what": ["history"], "confirm": "delete"}),
            );
            e.shows_nothing_old();
            assert!(!e.saved().contains("marker"));
        }

        #[test]
        fn reconnect_refuses_to_replace_the_pane_when_the_deletion_marker_cannot_be_read() {
            let e = ended("unreadable", PRINT);
            let marker = e.d.join("more/history-deleted-through");
            std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
            std::fs::write(&marker, "not a number").unwrap();
            let starts = super::counting_starts(&e.r);
            let result = e.r.reopen_in_pane(
                &e.pane,
                &e.session,
                &["/bin/cat".to_owned()],
                SessMeta::default(),
            );
            assert_eq!(result.err().as_ref().map(|e| e.code.as_str()), Some("io"));
            assert_eq!(starts.load(std::sync::atomic::Ordering::SeqCst), 0);
            assert_eq!(e.r.pane_session(&e.pane).as_ref(), Some(&e.session));
        }

        #[test]
        fn are_not_shown_after_history_was_cleared() {
            for (name, clear) in [
                ("one", json!({"confirm": "clear"})),
                ("all", json!({"all": true, "confirm": "clear"})),
            ] {
                let mut e = ended(&format!("clear-{name}"), PRINT);
                let mut p = clear;
                if p.get("all").is_none() {
                    p["session"] = json!(e.session);
                }
                ok(&e.r, "history.clear", p);
                e.shows_nothing_old();
            }
        }

        #[test]
        fn stay_gone_through_a_second_reconnect() {
            let mut e = ended_or_running(
                "twice",
                "stty -echo; echo old-marker-line; echo two; read -r _ || :",
            );
            let first = e.session.clone();
            e.read_output_then_exit(&first, "two");
            let (shown, text) = e.reopen();
            assert!(
                shown >= 2 && text.contains("old-marker-line"),
                "missing prior output"
            );
            // Cleared after it was already carried into the next session: what that one printed
            // itself is still shown.
            let p = json!({"session": first, "confirm": "clear"});
            ok(&e.r, "history.clear", p);
            let (shown, text) = e.reopen();
            assert_eq!(shown, 1, "reconnect should carry only its own output");
            assert!(!text.contains("marker"), "cleared fixture text is visible");
        }

        /// With saved history off (the default) nothing is deleted: the lines show, and are kept
        /// nowhere.
        #[test]
        fn show_without_saved_history_and_are_kept_nowhere() {
            let mut e = ended("off", PRINT);
            let (_, text) = e.reopen();
            assert!(text.contains("old-marker-line"), "missing prior output");
            assert!(!e.d.join("more/history").exists());
        }

        #[test]
        fn reconnect_applies_current_privacy_rules_when_they_change_during_start() {
            for (name, change) in [
                ("pattern", "privacy.config"),
                ("delete", "privacy.delete"),
                ("clear", "history.clear"),
            ] {
                let mut e = ended(&format!("during-{name}"), PRINT);
                let params = match change {
                    "privacy.config" => json!({"redact": ["old-marker"]}),
                    "privacy.delete" => json!({"what": ["history"], "confirm": "delete"}),
                    _ => json!({"session": e.session, "confirm": "clear"}),
                };
                let rt = Arc::downgrade(&e.r);
                *e.r.session_start_checkpoint.lock().unwrap() =
                    Some(Arc::new(move |_, point, _| {
                        if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                            ok(&rt.upgrade().unwrap(), change, params.clone());
                        }
                    }));
                if change == "privacy.config" {
                    let (shown, text) = e.reopen();
                    assert!(
                        shown >= 2,
                        "reconnect lost output after the patterns changed"
                    );
                    assert!(
                        !text.contains("old-marker"),
                        "reconnect missed a new pattern"
                    );
                    assert!(text.contains("two"), "reconnect lost an unaffected row");
                } else {
                    e.shows_nothing_old();
                }
            }
        }

        #[test]
        fn saved_lines_are_masked_again_when_they_are_shown() {
            let e = ended("restore", "echo old-marker-line zebra-phrase");
            e.history_on();
            ok(&e.r, "history.save", json!({"session": e.session}));
            ok(&e.r, "privacy.config", json!({"redact": ["zebra-phrase"]}));
            let get = ok(&e.r, "history.get", json!({"session": e.session})).to_string();
            assert!(
                get.contains("old-marker-line") && !get.contains("zebra"),
                "saved fixture output was missing or unredacted"
            );
            let other = ok(
                &e.r,
                "pane.new",
                json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
            );
            ok(
                &e.r,
                "history.restore",
                json!({"session": other["session"], "from": e.session}),
            );
            // The restored lines enter the terminal on its own thread.
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            let text = loop {
                let read = ok(&e.r, "session.read", json!({"session": other["session"]}));
                let text = read["text"].as_str().unwrap().to_owned();
                if text.contains("old-marker-line") {
                    break text;
                }
                assert!(
                    std::time::Instant::now() < end,
                    "restored output never appeared"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            };
            assert!(
                !text.contains("zebra"),
                "restored fixture text escaped redaction"
            );
        }

        const SECRET: &str = "zebra-a";

        /// Every saved file of history, joined.
        fn files(d: &std::path::Path) -> String {
            let dir = d.join("more/history");
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|f| std::fs::read_to_string(f.path()).unwrap_or_default())
                .collect()
        }

        fn sessions(r: &Arc<Runtime>) -> Vec<String> {
            ok(r, "session.list", json!({}))
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s["session"].as_str().unwrap().to_owned())
                .collect()
        }

        /// What a screen holds once `word` is on it.
        fn screen_with(r: &Arc<Runtime>, session: &str, word: &str) -> String {
            screen_until(r, session, word, |text| text.contains(word))
        }

        fn screen_until(
            r: &Arc<Runtime>,
            session: &str,
            expected: &str,
            ready: impl Fn(&str) -> bool,
        ) -> String {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                let read = ok(r, "session.read", json!({"session": session}));
                let text = read["text"].as_str().unwrap().to_owned();
                if ready(&text) {
                    return text;
                }
                assert!(
                    std::time::Instant::now() < end,
                    "expected fixture text never appeared: {expected}"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        impl Ended {
            /// The invariant: no trace of a cleared or deleted session in any saved file, in
            /// none written at a stop or by saving the other sessions, in no `history.get`,
            /// restore or Reconnect. The one exception is an explicit save of that very
            /// session, so those named in `cleared` are not saved here.
            fn holds_no_trace_of(&mut self, word: &str, case: &str, cleared: &[&str]) {
                assert!(!files(&self.d).contains(word), "{case}: saved file");
                for session in sessions(&self.r) {
                    if !cleared.contains(&session.as_str()) {
                        let _ = self.r.call("history.save", json!({"session": session}));
                    }
                }
                assert!(!files(&self.d).contains(word), "{case}: explicit save");
                crate::persistence::restore::save_all(&self.r);
                assert!(!files(&self.d).contains(word), "{case}: automatic save");
                for n in 1..=self.r.last_assigned_session_id() {
                    let session = format!("s{n}");
                    if let Ok(got) = self.r.call("history.get", json!({"session": session})) {
                        assert!(!got.to_string().contains(word), "{case}: history.get");
                        let into = self.running("sleep 30");
                        let p = json!({"session": into, "from": session});
                        ok(&self.r, "history.restore", p);
                        let text = screen_with(&self.r, &into, "end of restored history");
                        assert!(
                            !text.contains(word),
                            "{case}: restore showed cleared fixture text"
                        );
                    }
                }
                self.settle(&self.session);
                let (_, text) = self.reopen();
                assert!(
                    !text.contains(word),
                    "{case}: reconnect showed cleared fixture text"
                );
            }

            /// Another pane, its program still running.
            fn running(&self, script: &str) -> String {
                let argv = json!({"argv": ["/bin/sh", "-c", script]});
                ok(&self.r, "pane.new", argv)["session"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            }

            fn pane_of(&self, session: &str) -> String {
                let model = self.r.model.locked();
                let pane = model.panes.iter().find(|p| p.session == session);
                pane.unwrap().id.clone()
            }

            /// Sends end of input, and reconnects the pane of `session`.
            fn end_and_reopen(&mut self, session: &str) -> (usize, String) {
                let p = json!({"session": session, "key": "d", "ctrl": true});
                ok(&self.r, "session.send_key", p);
                self.settle(session);
                self.pane = self.pane_of(session);
                self.session = session.to_owned();
                self.reopen()
            }

            fn type_line(&self, session: &str, line: &str) {
                let p = json!({"session": session, "text": format!("{line}\n")});
                ok(&self.r, "session.send_text", p);
            }

            /// Types a line to `cat` and waits for its echo and for what `cat` wrote. The
            /// terminal can echo the next line in the middle of a write, so a line typed
            /// earlier would split this one's rows.
            fn type_line_to_cat(&self, session: &str, line: &str) {
                let copies = |text: &str| text.lines().filter(|l| l.trim_end() == line).count();
                let before = copies(&screen_with(&self.r, session, ""));
                self.type_line(session, line);
                let expected = format!("both copies of {line}");
                screen_until(&self.r, session, &expected, |text| {
                    // The newline is a write of its own: the row is done once the cursor left it.
                    copies(text) >= before + 2
                        && ok(&self.r, "session.screen", json!({"session": session}))["cursor"]["x"]
                            == 0
                });
            }

            fn save(&self, session: &str) {
                ok(&self.r, "history.save", json!({"session": session}));
            }

            fn saved_of(&self, session: &str) -> String {
                ok(&self.r, "history.get", json!({"session": session})).to_string()
            }

            fn clear(&self, session: &str) {
                let p = json!({"session": session, "confirm": "clear"});
                ok(&self.r, "history.clear", p);
            }

            fn redact(&self, pattern: &str) {
                ok(&self.r, "privacy.config", json!({"redact": [pattern]}));
            }

            /// As after a live handoff: only what is passed on is known.
            fn hand_off(&self, wire: impl FnOnce(Value) -> Value) {
                let history = wire(crate::persistence::restore::history_to_wire(&self.r));
                self.receive(json!({"history": history}));
            }

            /// A successor process receives `message`.
            fn receive(&self, message: Value) {
                self.r.history.forget();
                let adopted = sessions(&self.r);
                crate::persistence::restore::history_from_wire(&self.r, &message, &adopted);
            }
        }

        #[test]
        fn cleared_lines_leave_no_trace_in_a_session_that_carries_them() {
            for reconnects in [1, 2] {
                let case = format!("after {reconnects} reconnects");
                let mut e = ended(&format!("carried{reconnects}"), "echo zebra-a");
                e.history_on();
                let first = e.session.clone();
                e.save(&first);
                for _ in 0..reconnects {
                    e.reopen();
                    e.save(&e.session);
                }
                e.clear(&first);
                e.holds_no_trace_of(SECRET, &case, &[&first]);
                // What the sessions printed themselves stays.
                assert!(files(&e.d).contains("new-output"), "{case}");
                assert!(e.screen().contains("new-output"), "{case}");
            }
        }

        #[test]
        fn cleared_lines_leave_no_trace_in_a_session_they_were_restored_into() {
            let mut e = ended("restored-into", "echo zebra-a");
            e.history_on();
            let first = e.session.clone();
            e.save(&first);
            let other = e.running("echo own-b; cat");
            screen_with(&e.r, &other, "own-b");
            let p = json!({"session": other, "from": first});
            ok(&e.r, "history.restore", p);
            screen_with(&e.r, &other, "end of restored history");
            e.save(&other);
            e.clear(&first);
            e.holds_no_trace_of(SECRET, "restored", &[&first]);
            assert!(files(&e.d).contains("own-b"));
            // A session showing restored lines of a cleared one carries its own only.
            let (shown, text) = e.end_and_reopen(&other);
            assert!(shown > 0, "reconnect carried no lines");
            assert!(
                text.contains("own-b") && !text.contains(SECRET),
                "reconnect carried the wrong fixture output"
            );
        }

        /// Restored lines leave a save by where they are: what the program prints afterwards
        /// stays, reading the same or not, and so does a copy of the marks.
        #[test]
        fn own_lines_that_read_like_restored_ones_are_saved() {
            let e = ended("own-after-restore", "echo zebra-a");
            e.history_on();
            let first = e.session.clone();
            e.save(&first);
            let other = e.running("cat");
            let p = json!({"session": other, "from": first});
            ok(&e.r, "history.restore", p);
            let screen = screen_with(&e.r, &other, "end of restored history");
            let marks: Vec<&str> = screen
                .lines()
                .filter(|l| l.contains("restored history"))
                .collect();
            e.type_line_to_cat(&other, "zebra-a");
            for mark in &marks {
                e.type_line_to_cat(&other, mark.trim_end());
            }
            e.type_line_to_cat(&other, "own-last");
            e.save(&other);
            let got = ok(&e.r, "history.get", json!({"session": other}));
            let lines = got["lines"].as_array().unwrap();
            let count = |want: &str| lines.iter().filter(|l| l.as_str() == Some(want)).count();
            // Typed once: the terminal's echo and what `cat` wrote.
            assert_eq!(
                count("zebra-a"),
                2,
                "program output matching the restored line"
            );
            assert_eq!(count("own-last"), 2, "program output after restore");
            for mark in &marks {
                // Saved, and made not to be a mark.
                let copy = mark.trim_end().replacen("──", "--", 1);
                assert_eq!(count(&copy), 2, "program output matching the boundary");
            }
        }

        /// A mark a program guessed or copied is no mark: nothing changes for it.
        #[test]
        fn a_guessed_mark_printed_earlier_changes_nothing() {
            let mut e = ended("guessed", "echo zebra-a; echo zebra-b");
            e.history_on();
            let first = e.session.clone();
            e.save(&first);
            let other = e.running(
                "printf '── restored history: #1, x\\nown-1\\n── end of restored history #1; y\\nown-2\\n'; cat",
            );
            screen_with(&e.r, &other, "own-2");
            let p = json!({"session": other, "from": first});
            ok(&e.r, "history.restore", p);
            screen_with(&e.r, &other, "new shell output below");
            for clear in [false, true] {
                if clear {
                    e.clear(&first);
                }
                e.save(&other);
                let got = e.saved_of(&other);
                assert!(
                    got.contains("own-1") && got.contains("own-2"),
                    "missing the program's output"
                );
                assert!(
                    !got.contains("zebra"),
                    "the save included restored fixture text"
                );
                // The copies are saved as text that is no mark.
                assert!(
                    got.contains("-- restored history: #1, x"),
                    "missing the program's copy of the boundary"
                );
            }
            let (_, text) = e.end_and_reopen(&other);
            assert!(
                text.contains("own-2") && !text.contains("zebra"),
                "reconnect carried the wrong fixture output"
            );
        }

        /// H4: a session that showed a since-cleared one's lines keeps its own on Reconnect.
        #[test]
        fn own_lines_around_a_cleared_block_are_carried() {
            let mut e = ended("around", "echo zebra-a");
            e.history_on();
            let first = e.session.clone();
            e.save(&first);
            let other = e.running("echo own-before; cat");
            screen_with(&e.r, &other, "own-before");
            let p = json!({"session": other, "from": first});
            ok(&e.r, "history.restore", p);
            screen_with(&e.r, &other, "end of restored history");
            e.type_line(&other, "own-after");
            screen_with(&e.r, &other, "own-after");
            e.clear(&first);
            let (_, text) = e.end_and_reopen(&other);
            assert!(
                text.contains("own-before") && text.contains("own-after"),
                "missing program output around the cleared block"
            );
            assert!(
                !text.contains(SECRET),
                "reconnect showed cleared fixture text"
            );
        }

        #[test]
        fn clearing_one_source_during_reconnect_preserves_the_other_sources() {
            let mut e = ended("clear-during-reconnect", ":");
            e.history_on();
            let cleared = e.running("printf 'removed-source\\n'; cat");
            let kept = e.running("printf 'kept-source\\n'; cat");
            let target = e.running("stty -echo; printf 'own-before\\n'; cat");
            screen_with(&e.r, &target, "own-before");
            for (source, marker) in [(&cleared, "removed-source"), (&kept, "kept-source")] {
                screen_with(&e.r, source, marker);
                e.save(source);
                let request = json!({"session": target, "from": source});
                ok(&e.r, "history.restore", request);
                screen_with(&e.r, &target, marker);
            }
            e.type_line(&target, "own-after");
            screen_with(&e.r, &target, "own-after");
            let rt = Arc::downgrade(&e.r);
            *e.r.session_start_checkpoint.lock().unwrap() = Some(Arc::new(move |_, point, _| {
                if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    ok(
                        &rt.upgrade().unwrap(),
                        "history.clear",
                        json!({"session": cleared, "confirm": "clear"}),
                    );
                }
            }));
            let (_, text) = e.end_and_reopen(&target);
            for marker in ["own-before", "own-after", "kept-source"] {
                assert!(
                    text.contains(marker),
                    "reconnect lost unaffected fixture output"
                );
            }
            assert!(
                !text.contains("removed-source"),
                "reconnect carried cleared output"
            );
        }

        fn imported_lines(r: &Arc<Runtime>, session: &str, from: &str) -> usize {
            let source = from.strip_prefix('s').unwrap().parse().unwrap();
            r.get(session)
                .unwrap()
                .shown()
                .unwrap()
                .unwrap()
                .owned
                .unwrap()
                .iter()
                .filter(|row| row.iter().any(|span| span.source == Some(source)))
                .count()
        }

        /// After a handoff, a block whose lines are wiped is still forgotten.
        #[test]
        fn a_handed_block_is_forgotten_once_it_is_gone() {
            let e = ended("handed-forgotten", "echo zebra-a");
            e.history_on();
            let first = e.session.clone();
            e.save(&first);
            let other = e.running("cat; printf '\\033[H\\033[2J\\033[3Jwiped\\n'; sleep 30");
            let p = json!({"session": other, "from": first});
            ok(&e.r, "history.restore", p);
            screen_with(&e.r, &other, "end of restored history");
            e.hand_off(|w| w);
            let p = json!({"session": other, "key": "d", "ctrl": true});
            ok(&e.r, "session.send_key", p);
            screen_with(&e.r, &other, "wiped");
            e.save(&other);
            assert_eq!(imported_lines(&e.r, &other, &first), 0);
        }

        /// Once nothing of restored lines is left on the screen, they are forgotten.
        #[test]
        fn restored_lines_that_are_gone_are_no_longer_noted() {
            let e = ended("forgotten", "echo zebra-a");
            e.history_on();
            let first = e.session.clone();
            e.save(&first);
            let other =
                e.running("sleep 1; cat; printf '\\033[H\\033[2J\\033[3Jwiped\\n'; sleep 30");
            for _ in 0..3 {
                let p = json!({"session": other, "from": first});
                ok(&e.r, "history.restore", p);
            }
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while screen_with(&e.r, &other, "zebra-a")
                .matches("end of restored")
                .count()
                < 3
            {
                assert!(std::time::Instant::now() < end);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            e.save(&other);
            assert_eq!(imported_lines(&e.r, &other, &first), 3);
            let p = json!({"session": other, "key": "d", "ctrl": true});
            ok(&e.r, "session.send_key", p);
            screen_with(&e.r, &other, "wiped");
            e.save(&other);
            assert_eq!(imported_lines(&e.r, &other, &first), 0);
        }

        #[test]
        fn a_cleared_or_deleted_session_stays_so_for_its_whole_life() {
            for what in ["clear", "all", "delete"] {
                let mut e = ended(&format!("running-{what}"), "echo first");
                e.history_on();
                let live = e.running("echo zebra-a; cat");
                screen_with(&e.r, &live, SECRET);
                e.save(&live);
                match what {
                    "clear" => e.clear(&live),
                    "all" => {
                        let p = json!({"all": true, "confirm": "clear"});
                        ok(&e.r, "history.clear", p);
                    }
                    _ => {
                        let p = json!({"what": ["history"], "confirm": "delete"});
                        ok(&e.r, "privacy.delete", p);
                    }
                }
                e.type_line(&live, "later-line");
                screen_with(&e.r, &live, "later-line");
                crate::persistence::restore::save_all(&e.r);
                assert!(
                    !e.d.join(format!("more/history/{live}.json")).exists(),
                    "{what}: saved on its own"
                );
                e.holds_no_trace_of(SECRET, what, &[&live]);
                // An explicit save is a new snapshot of its screen.
                e.save(&live);
                let got = e.saved_of(&live);
                assert!(
                    got.contains(SECRET) && got.contains("later-line"),
                    "explicit save did not snapshot the fixture screen"
                );
                // Reconnect shows nothing of it, also not what it printed afterwards.
                let (shown, text) = e.end_and_reopen(&live);
                assert_eq!(shown, 0, "{what}: reconnect carried fixture output");
                assert!(
                    !text.contains("later-line"),
                    "{what}: reconnect included later fixture output"
                );
            }
        }

        /// M1: a pattern added afterwards changes how lines read, and brings nothing back.
        #[test]
        fn a_new_pattern_brings_nothing_back() {
            for pattern in ["zebra", "reconnected"] {
                let mut e = ended_or_running(
                    &format!("pattern-{pattern}"),
                    "stty -echo; echo keep-zebra-a; read -r _ || :",
                );
                e.history_on();
                let first = e.session.clone();
                e.read_output_then_exit(&first, "keep-zebra-a");
                e.save(&first);
                assert!(e.saved_of(&first).contains("keep-zebra-a"), "{pattern}");
                e.reopen();
                e.clear(&first);
                e.redact(pattern);
                e.holds_no_trace_of("keep-", pattern, &[&first]);
                assert!(files(&e.d).contains("new-output"), "{pattern}");
            }
        }

        /// M2: a line that grows after the clear is still a cleared session's line.
        #[test]
        fn a_line_that_grows_after_a_clear_stays_out() {
            let mut e = ended("grows", "echo first");
            e.history_on();
            let live = e.running("printf zebra-a; cat");
            screen_with(&e.r, &live, SECRET);
            e.clear(&live);
            e.type_line(&live, "-more");
            screen_with(&e.r, &live, "-more");
            crate::persistence::restore::save_all(&e.r);
            assert!(!files(&e.d).contains(SECRET));
            let (shown, _) = e.end_and_reopen(&live);
            assert_eq!(shown, 0, "reconnect carried the cleared line");
        }

        /// M5: a program that prints the line a Reconnect shows loses nothing of its own.
        #[test]
        fn a_program_printing_the_separator_loses_nothing() {
            let mut e = ended("separator", "echo zebra-a");
            e.history_on();
            let argv = ["/bin/sh", "-c", "cat"].map(str::to_owned);
            e.session =
                e.r.reopen_in_pane(&e.pane, &e.session, &argv, SessMeta::default())
                    .unwrap()
                    .0;
            let shown = screen_with(&e.r, &e.session, "reconnected");
            let line = shown.lines().find(|l| l.contains("reconnected")).unwrap();
            for typed in ["own-before", line.trim_end(), "own-after"] {
                e.type_line_to_cat(&e.session, typed);
            }
            e.save(&e.session);
            let got = e.saved_of(&e.session);
            assert!(
                got.contains("own-before") && got.contains("own-after"),
                "missing program output around the copied boundary"
            );
            assert!(
                !got.contains(SECRET),
                "the save included old fixture output"
            );
        }

        /// M6: a session cleared before a Reconnect carries nothing, its ancestors' lines
        /// included.
        #[test]
        fn a_session_cleared_before_a_reconnect_carries_nothing() {
            let mut e = ended("cleared-first", "echo zebra-a");
            e.history_on();
            e.reopen();
            e.clear(&e.session);
            let (shown, _) = e.reopen();
            assert_eq!(shown, 0, "reconnect carried output after a clear");
        }

        #[test]
        fn only_sessions_that_exist_are_remembered_as_cleared() {
            let e = ended("bounded", "echo one");
            for n in 0..50 {
                let p = json!({"session": format!("s{}", 1000 + n), "confirm": "clear"});
                ok(&e.r, "history.clear", p);
            }
            assert_eq!(e.r.history.cleared_len(), 0);
            e.clear(&e.session);
            assert_eq!(e.r.history.cleared_len(), 1);
        }

        #[test]
        fn clearing_many_newer_sessions_preserves_an_older_panes_history() {
            let mut e = ended("many-named-clears", "echo original-pane-output");
            e.history_on();
            assert!(
                e.r.call("history.get", json!({"session": e.session}))
                    .is_err()
            );
            for _ in 0..4_097 {
                let id = e.r.reserve_session_id().expect("fixture session id");
                e.clear(&id);
            }

            e.hand_off(|history| history);
            crate::persistence::restore::save_all(&e.r);
            assert!(e.saved_of(&e.session).contains("original-pane-output"));
            let (shown, text) = e.reopen();
            assert!(shown > 0 && text.contains("original-pane-output"));
        }

        /// M3: what a live handoff passes on is enough, and no more than the screens.
        #[test]
        fn a_successor_process_holds_the_same_lines_back() {
            let mut e = ended("handed-on", "echo zebra-a");
            e.history_on();
            let first = e.session.clone();
            e.save(&first);
            e.reopen();
            let carrier = e.session.clone();
            let live = e.running("echo zebra-a-live; sleep 30");
            screen_with(&e.r, &live, "zebra-a-live");
            e.clear(&live);
            e.hand_off(|wire| wire);
            e.save(&carrier);
            assert!(!e.saved_of(&carrier).contains(SECRET));
            e.clear(&first);
            e.holds_no_trace_of(SECRET, "handed on", &[&first, &live]);
            assert!(files(&e.d).contains("new-output"));
        }

        /// An older predecessor says nothing about history: nothing is held back, and only the
        /// deletion marker on disk applies.
        #[test]
        fn a_handoff_from_an_older_service_holds_nothing_back() {
            for deleted in [false, true] {
                let mut e = ended(&format!("older-{deleted}"), "echo zebra-a");
                e.history_on();
                if deleted {
                    let p = json!({"what": ["history"], "confirm": "delete"});
                    ok(&e.r, "privacy.delete", p);
                }
                e.receive(json!({"sessions": []}));
                crate::persistence::restore::save_all(&e.r);
                let file = e.d.join(format!("more/history/{}.json", e.session));
                assert_eq!(file.exists(), !deleted);
                let (shown, _) = e.reopen();
                assert_eq!(
                    shown == 0,
                    deleted,
                    "unexpected carryover from an older service"
                );
            }
        }

        /// A field that is there and cannot be read turns automatic saving and Reconnect
        /// lines off; an explicit save still works.
        #[test]
        fn a_handoff_that_says_too_little_saves_nothing_on_its_own() {
            type Damage = fn(Value, &str) -> Value;
            let damages: [(&str, Damage); 3] = [
                ("null", |_, _| Value::Null),
                ("no-cleared", |mut w, _| {
                    w.as_object_mut().unwrap().remove("cleared");
                    w
                }),
                ("bad-entry", |mut w, session| {
                    // A malformed record from a predecessor that used legacy block metadata.
                    w["others"][session] = json!(7);
                    w
                }),
            ];
            for (case, damage) in damages {
                let mut e = ended(&format!("damaged-{case}"), "echo zebra-a");
                e.history_on();
                e.reopen();
                let session = e.session.clone();
                e.hand_off(|w| damage(w, &session));
                crate::persistence::restore::save_all(&e.r);
                let file = e.d.join(format!("more/history/{}.json", e.session));
                assert!(!file.exists(), "{case}");
                e.save(&e.session);
                let (shown, _) = e.reopen();
                assert_eq!(shown, 0, "{case}: reconnect carried fixture output");
            }
        }

        #[test]
        fn what_a_handoff_passes_on_is_bounded_by_the_screens() {
            let e = ended("handoff-size", "echo first");
            e.history_on();
            let long = "i=0; while [ $i -lt 2000 ]; do echo line-$i-0123456789012345678901234567890123456789; i=$((i+1)); done";
            let mut replays = Vec::new();
            for _ in 0..20 {
                let old = e.running(long);
                e.settle(&old);
                let argv = ["/bin/sh", "-c", "sleep 30"].map(str::to_owned);
                let pane = e.pane_of(&old);
                let (id, shown) =
                    e.r.reopen_in_pane(&pane, &old, &argv, SessMeta::default())
                        .unwrap();
                assert_eq!(shown, 1000);
                let frame = e.r.get(&id).unwrap().history_replay().unwrap().unwrap();
                assert!(frame.marked);
                assert!(frame.text.contains("line-1999-"));
                assert!(!frame.text.contains("line-1900-"));
                replays.push(frame.text);
            }
            let wire = crate::persistence::restore::history_to_wire(&e.r);
            assert!(wire["others"].as_object().unwrap().is_empty());
            assert_eq!(replays.len(), 20);
            let bytes = wire.to_string().len() + serde_json::to_string(&replays).unwrap().len();
            assert!(bytes < 1 << 20, "{bytes}");
        }

        #[test]
        fn a_long_line_is_folded_not_cut() {
            let long = format!("{}tail-marker", "0123456789".repeat(130));
            let mut e = ended("long", &format!("echo {long}"));
            e.history_on();
            let (shown, _) = e.reopen();
            assert_eq!(shown, 4);
            ok(&e.r, "history.save", json!({"session": e.session}));
            let p = json!({"session": e.session, "scope": "all", "unwrap": true});
            let read = ok(&e.r, "pane.capture", p).to_string();
            assert!(read.contains("tail-marker"), "{read}");
        }

        /// Stops with state and starts again, as the service does.
        fn restart(r: Arc<Runtime>, d: &std::path::Path) -> Arc<Runtime> {
            crate::persistence::restore::save_all(&r);
            r.shutdown(std::time::Duration::from_secs(5));
            drop(r);
            let r = Runtime::with_state(Some(d.join("layout.json")));
            r.cold_restore();
            r
        }

        /// What the pane shows (all of it), once a restore it has to show is there.
        fn shown_in(r: &Arc<Runtime>, session: &str, restored: bool) -> String {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                let p = json!({"session": session, "scope": "all", "unwrap": true});
                let text = ok(r, "pane.capture", p).to_string();
                if !restored || text.contains("end of restored history") {
                    return text;
                }
                assert!(
                    std::time::Instant::now() < end,
                    "restored history boundary never appeared"
                );
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }

        /// A pane keeps its own saved lines through restarts, after a Reconnect too; only what
        /// was cleared or deleted, or came from another session, leaves them.
        #[test]
        fn saved_history_through_two_restarts() {
            for case in ["kept", "reconnected", "cleared", "deleted"] {
                let first = if case == "reconnected" {
                    "echo marker-old"
                } else {
                    "echo marker-own; sleep 600"
                };
                let mut e = ended_or_running(&format!("restarts-{case}"), first);
                e.history_on();
                if case == "reconnected" {
                    e.settle(&e.session);
                    let script = "echo marker-own; sleep 600";
                    let argv = ["/bin/sh", "-c", script].map(str::to_owned);
                    e.session =
                        e.r.reopen_in_pane(&e.pane, &e.session, &argv, SessMeta::default())
                            .unwrap()
                            .0;
                }
                let session = e.session.clone();
                let p = json!({"session": session, "contains": "marker-own", "timeout_ms": 20000});
                ok(&e.r, "session.wait", p);
                ok(&e.r, "history.save", json!({"session": session}));
                match case {
                    "cleared" => {
                        let p = json!({"session": session, "confirm": "clear"});
                        ok(&e.r, "history.clear", p);
                    }
                    "deleted" => {
                        let p = json!({"what": ["history"], "confirm": "delete"});
                        ok(&e.r, "privacy.delete", p);
                    }
                    _ => {}
                }
                let gone = matches!(case, "cleared" | "deleted");
                let mut r = e.r;
                for n in 1..=2 {
                    r = restart(r, &e.d);
                    let screen = shown_in(&r, &session, !gone);
                    let got = r
                        .call("history.get", json!({"session": session}))
                        .map_or_else(|e| e.code.to_string(), |v| v.to_string());
                    let case = format!("{case}, restart {n}");
                    assert_eq!(
                        screen.contains("marker-own"),
                        !gone,
                        "{case}: placed fixture output"
                    );
                    assert_eq!(
                        got.contains("marker-own"),
                        !gone,
                        "{case}: saved fixture output"
                    );
                    if !gone {
                        ok(&r, "history.save", json!({"session": session}));
                        let resaved =
                            ok(&r, "history.get", json!({"session": session})).to_string();
                        assert!(
                            resaved.contains("marker-own"),
                            "{case}: missing program output"
                        );
                        assert!(
                            !resaved.contains("restored history"),
                            "{case}: saved a restore boundary"
                        );
                    }
                    // Another session's lines: the pane's saved history does not hold them.
                    assert!(!screen.contains("marker-old") && !got.contains("marker-old"));
                }
                r.shutdown(std::time::Duration::from_secs(5));
            }
        }

        fn ended_or_running(name: &str, script: &str) -> Ended {
            let d = crate::test_support::unique_dir(&format!("old-lines-{name}"));
            let r = Runtime::with_state(Some(d.join("layout.json")));
            let v = ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
            Ended {
                pane: v["pane"].as_str().unwrap().into(),
                session: v["session"].as_str().unwrap().into(),
                r,
                d,
            }
        }
    }
}
