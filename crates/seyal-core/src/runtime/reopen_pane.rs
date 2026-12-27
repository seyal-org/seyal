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
        let old_text = old_lines(self, old, &ended);
        let screen = ended.snapshot().screen;
        let rows = u16::try_from(screen.rows.len()).unwrap_or(0);
        let environment = meta.environment.clone();
        let saved = meta.pane_origin.as_ref().map(|o| crate::layout::SavedHost {
            id: o.id.clone(),
            label: o.label.clone(),
            endpoint: meta.host.clone().unwrap_or_default(),
        });
        let line = format!("— reconnected {} —", local_time());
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
            show_old_lines(self, &session, &new, old_text, &line)
        });
        Ok((session, shown))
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
            let at = text.find(&marker).unwrap_or_else(|| panic!("{n}: {text}"));
            assert!(line < at, "{n}: {text}");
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

            /// Reconnects; returns the new session and what it shows.
            fn reopen(&mut self) -> (usize, String) {
                let argv = vec!["printf".to_owned(), "new-output\\n".to_owned()];
                let (new, shown) = self
                    .r
                    .reopen_in_pane(&self.pane, &self.session, &argv, SessMeta::default())
                    .unwrap();
                self.session = new;
                self.settle(&self.session);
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
                assert_eq!(shown, 0, "{text}");
                assert!(!text.contains("marker"), "{text}");
                let line = text.find("— reconnected ").unwrap();
                assert!(line < text.find("new-output").unwrap(), "{text}");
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
            assert!(shown >= 3, "{text}");
            let joined: String = text.split('\n').collect();
            for gone in ["hunter2", "zebra", "phrase-cross"] {
                assert!(!joined.contains(gone), "{gone}: {text}");
            }
            assert!(joined.contains("old-marker-line"), "{text}");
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
        fn are_not_shown_when_what_was_deleted_cannot_be_read() {
            let mut e = ended("unreadable", PRINT);
            let marker = e.d.join("more/history-deleted-through");
            std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
            std::fs::write(&marker, "not a number").unwrap();
            e.shows_nothing_old();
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
            let mut e = ended("twice", PRINT);
            let first = e.session.clone();
            let (shown, text) = e.reopen();
            assert!(shown >= 2 && text.contains("old-marker-line"), "{text}");
            // Cleared after it was already carried into the next session: what that one printed
            // itself is still shown.
            let p = json!({"session": first, "confirm": "clear"});
            ok(&e.r, "history.clear", p);
            let (shown, text) = e.reopen();
            assert_eq!(shown, 1, "{text}");
            assert!(!text.contains("marker"), "{text}");
        }

        /// With saved history off (the default) nothing is deleted: the lines show, and are kept
        /// nowhere.
        #[test]
        fn show_without_saved_history_and_are_kept_nowhere() {
            let mut e = ended("off", PRINT);
            let (_, text) = e.reopen();
            assert!(text.contains("old-marker-line"), "{text}");
            assert!(!e.d.join("more/history").exists());
        }

        #[test]
        fn are_left_out_when_something_changes_while_the_program_starts() {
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
                let rt = e.r.clone();
                *e.r.session_start_checkpoint.lock().unwrap() =
                    Some(Arc::new(move |_, point, _| {
                        if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                            ok(&rt, change, params.clone());
                        }
                    }));
                e.shows_nothing_old();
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
                "{get}"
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
                assert!(std::time::Instant::now() < end, "never shown: {text}");
                std::thread::sleep(std::time::Duration::from_millis(10));
            };
            assert!(!text.contains("zebra"), "{text}");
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
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                let read = ok(r, "session.read", json!({"session": session}));
                let text = read["text"].as_str().unwrap().to_owned();
                if text.contains(word) {
                    return text;
                }
                assert!(std::time::Instant::now() < end, "no {word}: {text}");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        impl Ended {
            /// The invariant: once lines were cleared or deleted, their text is in no saved
            /// file, in none written afterwards (explicitly or at a stop), in no `history.get`,
            /// no restore and no Reconnect. (A screen that already shows it is left alone.)
            fn holds_no_trace_of(&mut self, word: &str, case: &str) {
                assert!(!files(&self.d).contains(word), "{case}: saved file");
                for session in sessions(&self.r) {
                    let _ = self.r.call("history.save", json!({"session": session}));
                }
                assert!(!files(&self.d).contains(word), "{case}: explicit save");
                crate::persistence::restore::save_all(&self.r);
                assert!(!files(&self.d).contains(word), "{case}: automatic save");
                for n in 1..=self.r.last_assigned_session_id() {
                    let session = format!("s{n}");
                    if let Ok(got) = self.r.call("history.get", json!({"session": session})) {
                        assert!(!got.to_string().contains(word), "{case}: history.get");
                        let argv = json!({"argv": ["/bin/sh", "-c", "sleep 30"]});
                        let into = ok(&self.r, "pane.new", argv)["session"].clone();
                        let into = into.as_str().unwrap();
                        let p = json!({"session": into, "from": session});
                        ok(&self.r, "history.restore", p);
                        let text = screen_with(&self.r, into, "end of restored history");
                        assert!(!text.contains(word), "{case}: restore: {text}");
                    }
                }
                self.settle(&self.session);
                let (_, text) = self.reopen();
                assert!(!text.contains(word), "{case}: reconnect: {text}");
            }

            fn save(&self, session: &str) {
                ok(&self.r, "history.save", json!({"session": session}));
            }

            fn clear(&self, session: &str) {
                let p = json!({"session": session, "confirm": "clear"});
                ok(&self.r, "history.clear", p);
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
                e.holds_no_trace_of(SECRET, &case);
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
            let argv = json!({"argv": ["/bin/sh", "-c", "echo own-b; sleep 30"]});
            let other = ok(&e.r, "pane.new", argv)["session"].clone();
            let other = other.as_str().unwrap().to_owned();
            screen_with(&e.r, &other, "own-b");
            let p = json!({"session": other, "from": first});
            ok(&e.r, "history.restore", p);
            screen_with(&e.r, &other, "end of restored history");
            e.save(&other);
            e.clear(&first);
            e.holds_no_trace_of(SECRET, "restored");
            assert!(files(&e.d).contains("own-b"));
        }

        #[test]
        fn cleared_or_deleted_lines_of_a_running_session_are_not_saved_again() {
            for (case, what) in [
                ("clear", "clear"),
                ("clear-all", "all"),
                ("delete", "delete"),
            ] {
                let mut e = ended(&format!("running-{case}"), "echo first");
                e.history_on();
                let argv = json!({"argv": ["/bin/sh", "-c", "echo zebra-a; cat"]});
                let v = ok(&e.r, "pane.new", argv);
                let live = v["session"].as_str().unwrap().to_owned();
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
                // The service stopping writes nothing for it again.
                crate::persistence::restore::save_all(&e.r);
                assert!(
                    !e.d.join(format!("more/history/{live}.json")).exists(),
                    "{case}: saved on its own"
                );
                e.holds_no_trace_of(SECRET, case);
                // An explicit save still works, with what came afterwards.
                let typed = json!({"session": live, "text": "later-line\n"});
                ok(&e.r, "session.send_text", typed);
                screen_with(&e.r, &live, "later-line");
                e.save(&live);
                let got = ok(&e.r, "history.get", json!({"session": live})).to_string();
                assert!(
                    got.contains("later-line") && !got.contains(SECRET),
                    "{case}: {got}"
                );
            }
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

        /// What a live handoff passes on keeps the lines held back.
        #[test]
        fn lines_stay_held_back_in_a_successor_process() {
            let mut e = ended("handed-on", "echo zebra-a");
            e.history_on();
            let first = e.session.clone();
            e.save(&first);
            e.reopen();
            let argv = json!({"argv": ["/bin/sh", "-c", "echo zebra-a-live; sleep 30"]});
            let live = ok(&e.r, "pane.new", argv)["session"].clone();
            let live = live.as_str().unwrap().to_owned();
            screen_with(&e.r, &live, "zebra-a-live");
            e.clear(&first);
            e.clear(&live);
            let wire = crate::persistence::restore::history_to_wire(&e.r);
            e.r.history.forget();
            crate::persistence::restore::history_from_wire(&e.r, &wire);
            e.holds_no_trace_of(SECRET, "handed on");
            assert!(files(&e.d).contains("new-output"));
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
                assert!(std::time::Instant::now() < end, "nothing restored: {text}");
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
                    assert_eq!(screen.contains("marker-own"), !gone, "{case}: {screen}");
                    assert_eq!(got.contains("marker-own"), !gone, "{case}: {got}");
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
