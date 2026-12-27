//! A new program in the pane an ended one was in, under the old output and a line saying when
//! (`remote.reopen_session`). Nothing is typed into it.

use crate::persistence::restore::replay_lines;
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
        let lines = replay_lines(self, &ended);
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
                replay: shown_again(&lines, &line),
                pane,
                environment,
                saved_host: saved,
            },
        )?;
        Ok((session, lines.len()))
    }
}

/// The old output, dimmed and without its colours, and the line under it.
fn shown_again(lines: &[String], line: &str) -> Vec<u8> {
    let mut out = String::new();
    for l in lines {
        out.push_str("\x1b[2m");
        out.push_str(l);
        out.push_str("\x1b[0m\r\n");
    }
    out.push_str(&format!("\x1b[7m{line}\x1b[0m\r\n"));
    out.into_bytes()
}

/// This machine's clock as `HH:MM`, asked of `date` (which follows the person's time zone); UTC
/// if it cannot be asked.
pub(crate) fn local_time() -> String {
    let mut date = crate::childenv::command("date");
    date.arg("+%H:%M");
    crate::remote::run(date, None, std::time::Duration::from_secs(2))
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|t| t.len() == 5 && t.chars().all(|c| c.is_ascii_digit() || c == ':'))
        .unwrap_or_else(|| {
            let minutes = crate::platform::now_ms() / 60_000;
            format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
        })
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
}
