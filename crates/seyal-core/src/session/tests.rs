use super::*;
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

fn text(s: &Screen) -> String {
    s.rows
        .iter()
        .map(|r| {
            r.iter()
                .map(|c| if c.text.is_empty() { " " } else { &c.text })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn cursor_line(s: &Screen) -> String {
    let Some(cursor) = s.cursor else {
        return String::new();
    };
    s.rows
        .get(usize::from(cursor.y))
        .map(|row| {
            row.iter()
                .map(|c| if c.text.is_empty() { " " } else { &c.text })
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .unwrap_or_default()
}

#[test]
fn rejected_cleanup_waits_for_blocked_writer_and_reclaims_its_own_slot() {
    let cleaner = IsolatedRejectedCleaner::new();
    let permit = cleaner
        .reserve()
        .expect("cleanup capacity available before fork");
    let mut session = Session::spawn(
        &["/bin/sh".into(), "-c".into(), "sleep 30".into()],
        80,
        24,
        || {},
    )
    .unwrap();
    let parent = i32::try_from(session.pids().0.unwrap()).unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    session.writer_thread = Some(std::thread::spawn(move || {
        started_tx.send(()).unwrap();
        release_rx.recv().unwrap();
    }));
    started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    permit.dispose(session);
    let until = Instant::now() + Duration::from_secs(3);
    while crate::platform::sys::exists(parent) {
        assert!(
            Instant::now() < until,
            "direct rejected child was not reaped while slave stayed open"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        cleaner.reserved(),
        1,
        "the rejected slot stays occupied while its writer is gated"
    );
    release_tx.send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    while cleaner.reserved() != 0 {
        std::thread::sleep(Duration::from_millis(10));
        assert!(
            Instant::now() < until,
            "the rejected slot was not reclaimed after the gated writer ended"
        );
    }
}

/// A session still held at its start is disposed of like any other: the reader is let go.
#[test]
fn a_held_session_gives_its_slot_back_when_rejected_or_dropped() {
    let held = || {
        let argv = ["/bin/sh", "-c", "sleep 30"].map(str::to_owned);
        let start = Start {
            hold: true,
            ..Default::default()
        };
        Session::spawn_themed(&argv, 80, 24, None, &[], start, || {}).unwrap()
    };
    let cleaner = IsolatedRejectedCleaner::new();
    cleaner.reserve().unwrap().dispose(held());
    let until = Instant::now() + Duration::from_secs(10);
    while cleaner.reserved() != 0 {
        assert!(Instant::now() < until, "the held session kept its slot");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Dropped unreleased: the reader is joined, not left behind.
    let session = held();
    let began = Instant::now();
    drop(session);
    assert!(began.elapsed() < TEARDOWN_JOIN, "{:?}", began.elapsed());
}

#[test]
fn rejected_cleanup_reservation_is_fixed_capacity_and_recovers() {
    let cleaner = IsolatedRejectedCleaner::new();
    let mut permits = Vec::new();
    while let Some(permit) = cleaner.reserve() {
        permits.push(permit);
    }
    assert!(!permits.is_empty());
    assert!(cleaner.reserve().is_none());
    permits.clear();
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(permit) = cleaner.reserve() {
            drop(permit);
            break;
        }
        assert!(Instant::now() < until, "cleanup capacity did not recover");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for(s: &Session, needle: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(120); // a failure deadline only
    while Instant::now() < end {
        if text(&s.snapshot().screen).contains(needle) {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn a_failed_handoff_pause_keeps_output_buffered_until_the_predecessor_resumes() {
    let argv = [
        "/bin/sh".into(),
        "-c".into(),
        "printf 'before-fence\\n'; sleep 1; printf 'after-fence\\n'; sleep 60".into(),
    ];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    assert!(wait_for(&session, "before-fence"));
    session
        .prepare_handoff(Instant::now() + Duration::from_secs(5))
        .expect("reader and writer fence acknowledged");
    thread::sleep(Duration::from_millis(1100));
    assert!(
        !text(&session.snapshot().screen).contains("after-fence"),
        "the paused predecessor reader consumed output"
    );
    session.resume_handoff();
    assert!(wait_for(&session, "after-fence"));
}

#[test]
fn ordinary_key_input_retires_its_screen_update_and_keeps_readiness_live() {
    let session =
        Session::spawn(&["/bin/sh".into(), "-c".into(), "cat".into()], 40, 5, || {}).unwrap();
    let before = session.generation();
    session.key(crate::engine::api::KeyPress {
        key: crate::engine::api::Key::Enter,
        mods: Default::default(),
        text: Some("\r".into()),
    });
    assert!(session.wait_change(before, Duration::from_secs(3)) > before);
    assert!(!session.matches_screen(before, false));
}

fn control_m() -> KeyPress {
    use crate::engine::api::{Key, Mods};
    KeyPress {
        key: Key::Char('m'),
        mods: Mods {
            ctrl: true,
            ..Default::default()
        },
        text: None,
    }
}

fn session_reading_key_bytes(
    protocol: &str,
    count: usize,
    wake: impl Fn() + Send + 'static,
) -> Session {
    let command = format!(
        "stty raw -echo; printf '{protocol}ready\\r\\n'; od -An -v -tx1 -N {count} | tr -s ' '"
    );
    let session = Session::spawn(&["/bin/sh".into(), "-c".into(), command], 90, 10, wake).unwrap();
    assert!(wait_for(&session, "ready"));
    session
}

#[test]
fn a_human_control_m_clears_the_draft_only_if_it_writes_return() {
    for (protocol, automated, key_bytes) in [
        ("", false, b"\r".as_slice()),
        (r"\033[>1u", false, b"\x1b[109;5u".as_slice()),
        (r"\033[>4;2m", false, b"\x1b[27;5;109~".as_slice()),
        ("", true, b"\r".as_slice()),
    ] {
        let draft = "draft";
        let session = session_reading_key_bytes(protocol, draft.len() + key_bytes.len(), || {});
        session.type_text(draft.into());
        assert!(session.person_unsent());
        if automated {
            session.key_automated(control_m());
        } else {
            session.key(control_m());
        }
        let read = draft
            .as_bytes()
            .iter()
            .chain(key_bytes)
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(wait_for(&session, &read), "did not read {read}");
        assert_eq!(session.person_unsent(), automated || !protocol.is_empty());
    }
}

#[test]
fn a_deferred_control_m_does_not_clear_a_newer_draft() {
    use std::sync::atomic::AtomicBool;
    let pause = Arc::new(AtomicBool::new(false));
    let engine_pause = pause.clone();
    let (paused, waiting) = mpsc::channel();
    let (resume, release) = mpsc::channel();
    let session = session_reading_key_bytes("", 7, move || {
        if engine_pause.swap(false, Ordering::AcqRel) {
            let _ = paused.send(());
            let _ = release.recv_timeout(Duration::from_secs(15));
        }
    });
    session.type_text("old".into());
    pause.store(true, Ordering::Release);
    session.inject_output(b"pause".to_vec());
    waiting.recv_timeout(Duration::from_secs(10)).unwrap();
    session.key(control_m());
    session.type_text("new".into());
    resume.send(()).unwrap();
    assert!(wait_for(&session, "6f 6c 64 0d 6e 65 77"));
    assert!(
        session.person_unsent(),
        "the deferred Return cleared newer input"
    );
}

#[test]
fn human_draft_updates_stay_ordered_with_pty_admission() {
    use crate::engine::api::Key;
    let session = Session::spawn(
        &["/bin/sh".into(), "-c".into(), "sleep 60".into()],
        40,
        5,
        || {},
    )
    .unwrap();
    for source in ["key", "text", "paste"] {
        session.clear_person_unsent();
        let gate = session.input_gate.locked();
        std::thread::scope(|scope| {
            scope.spawn(|| match source {
                "key" => session.key(KeyPress {
                    key: Key::Char('a'),
                    mods: Default::default(),
                    text: None,
                }),
                "text" => session.type_text("draft".into()),
                _ => session.paste("draft".into()),
            });
            let deadline = Instant::now() + Duration::from_secs(10);
            while !session.person_unsent() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(1));
            }
            let draft_recorded = session.person_unsent();
            let still_ordered = session.human.try_lock().is_err();
            drop(gate);
            assert!(
                draft_recorded && still_ordered,
                "{source} admitted out of order"
            );
        });
    }
}

#[test]
fn automatic_enqueue_rejects_unpublished_output_and_new_human_input() {
    let argv = [
        "/bin/sh".into(),
        "-c".into(),
        "stty -echo; echo ready; read trigger; echo 'approve this action'; sleep 60".into(),
    ];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    assert!(wait_for(&session, "ready"));
    let screen_generation = session.generation();
    let (read, received) = mpsc::channel();
    let (unblock, released) = mpsc::channel();
    session.set_tap(Some(Box::new(move |_| {
        let _ = read.send(());
        let _ = released.recv();
        false
    })));
    session.write_raw(b"trigger\n".to_vec());
    received.recv_timeout(Duration::from_secs(10)).unwrap();
    let pending = session.try_submit_raw(b"automatic\r".to_vec(), screen_generation);
    let direct = session.try_submit_prompt("direct".into(), screen_generation, true);
    unblock.send(()).unwrap();
    assert_eq!(pending.unwrap_err().code, "not_ready");
    assert_eq!(direct.unwrap_err().code, "not_ready");
    assert!(wait_for(&session, "approve this action"));

    let screen_generation = session.generation();
    session.type_text("draft".into());
    let drafted = session.try_submit_raw(b"automatic\r".to_vec(), screen_generation);
    assert_eq!(drafted.unwrap_err().code, "human_active");
}

#[test]
fn screen_reply_observer_does_not_replace_capture_tap() {
    let argv = [
        "/bin/sh".into(),
        "-c".into(),
        "stty -echo; echo ready; read trigger; echo response".into(),
    ];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    assert!(wait_for(&session, "ready"));
    let (capture_tx, capture_rx) = mpsc::channel();
    let (reply_tx, reply_rx) = mpsc::channel();
    session.set_tap(Some(Box::new(move |bytes| {
        if bytes.windows(8).any(|w| w == b"response") {
            let _ = capture_tx.send(());
        }
        true
    })));
    session.set_screen_reply_tap(Some(Box::new(move |bytes| {
        if bytes.windows(8).any(|w| w == b"response") {
            let _ = reply_tx.send(());
        }
        true
    })));
    session.write_raw(b"go\n".to_vec());
    capture_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    reply_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    session.set_screen_reply_tap(None);
    session.set_tap(None);
    session.terminate();
}

#[test]
fn pending_in_band_status_revokes_input_until_the_runtime_applies_it() {
    let argv = ["/bin/sh".into(), "-c".into(), "echo '>'; sleep 60".into()];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    assert!(wait_for(&session, ">"));
    let before = session.generation();
    session.inject_output(b"\x1b]7501;in-band-status\x07".to_vec());
    let generation = session.wait_change(before, Duration::from_secs(10));
    assert_ne!(generation, before);
    assert_eq!(
        session
            .try_submit_prompt("direct".into(), generation, true)
            .unwrap_err()
            .code,
        "not_ready"
    );
    let mut applied = false;
    session.for_each_status(|body| {
        assert_eq!(body, "in-band-status");
        assert!(
            !session.matches_screen(generation, false),
            "draining the queue does not apply the report"
        );
        applied = true;
    });
    assert!(applied);
    assert!(session.matches_screen(generation, false));
}

#[test]
fn file_backlog_remains_visible_after_the_poll_that_discovered_it() {
    let argv = ["/bin/sh".into(), "-c".into(), "echo ready; sleep 60".into()];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    assert!(wait_for(&session, "ready"));
    let old = session.snapshot();
    assert!(!old.reports_pending);
    let reader = session.begin_file_report_poll().unwrap();
    assert!(session.begin_file_report_poll().is_none());
    reader.finish(true);
    let pending = session.snapshot();
    assert_eq!(pending.generation, old.generation);
    assert!(pending.reports_pending);
    assert!(!session.matches_screen(old.generation, false));
    session.begin_file_report_poll().unwrap().finish(false);
    assert!(session.matches_screen(old.generation, false));
}

#[test]
fn output_read_before_work_intake_only_sets_the_deferred_baseline() {
    let argv = [
        "/bin/sh".into(),
        "-c".into(),
        "stty -echo; echo ready; read first; echo 'old prompt'; read second; echo 'new prompt'; sleep 60".into(),
    ];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    assert!(wait_for(&session, "ready"));
    let (read, received) = mpsc::channel();
    let (unblock, released) = mpsc::channel();
    session.set_tap(Some(Box::new(move |_| {
        let _ = read.send(());
        let _ = released.recv();
        false
    })));
    session.write_raw(b"first\n".to_vec());
    received.recv_timeout(Duration::from_secs(10)).unwrap();
    let (_, at, baseline) = session.begin_work_screen();
    let work = crate::agent::ReportedWork::after_pending_output(at);
    unblock.send(()).unwrap();
    assert!(baseline.is_none());

    assert!(wait_for(&session, "old prompt"));
    let old = session.snapshot();
    assert!(old.output_at.is_some_and(|received_at| received_at <= at));
    let (captured_at, fingerprint) = old.work_baseline(at).unwrap();
    assert!(captured_at >= at);
    let old_text = crate::runtime::screen_text(&old.screen);
    assert_eq!(fingerprint, Some(screen_fingerprint(&old_text)));
    assert!(work.awaits_live_output(&old_text, &old));

    session.write_raw(b"second\n".to_vec());
    assert!(wait_for(&session, "new prompt"));
    let latest = session.snapshot();
    assert!(!work.awaits_live_output(&crate::runtime::screen_text(&latest.screen), &latest));
}

#[test]
fn queued_scroll_revokes_input_before_the_viewport_publishes() {
    let block = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let at_wake = block.clone();
    let (paused, engine_paused) = mpsc::channel();
    let (resume, engine_resume) = mpsc::channel();
    let argv = [
        "/bin/sh".into(),
        "-c".into(),
        "i=0; while [ $i -lt 20 ]; do echo history; i=$((i+1)); done; echo ready; sleep 60".into(),
    ];
    let session = Session::spawn(&argv, 40, 5, move || {
        if at_wake.swap(false, Ordering::AcqRel) {
            let _ = paused.send(());
            let _ = engine_resume.recv();
        }
    })
    .unwrap();
    assert!(wait_for(&session, "ready"));
    block.store(true, Ordering::Release);
    session.set_theme(None);
    if engine_paused.recv_timeout(Duration::from_secs(10)).is_err() {
        drop(resume);
        panic!("engine did not pause after publishing");
    }
    let before = session.snapshot();
    let was_current = session.matches_screen(before.generation, false);
    session.scroll(Scroll::Top);
    let pending = session.try_submit_raw(b"automatic\r".to_vec(), before.generation);
    resume.send(()).unwrap();
    assert!(
        was_current,
        "no earlier output can account for rejecting the enqueue"
    );
    assert_eq!(before.screen.scroll.offset, 0);
    assert_eq!(pending.unwrap_err().code, "not_ready");
}

#[test]
fn resize_revokes_input_before_the_pty_can_accept_new_dimensions() {
    let argv = ["/bin/sh".into(), "-c".into(), "echo ready; sleep 60".into()];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    assert!(wait_for(&session, "ready"));
    let generation = session.generation();
    thread::scope(|scope| {
        let pty = session.pty.locked();
        let resizing = scope.spawn(|| session.resize(60, 5));
        let deadline = Instant::now() + Duration::from_secs(10);
        let reserved = loop {
            if session.shared.0.locked().pending_screen_updates != 0 {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            thread::yield_now();
        };
        let input = session.try_submit_raw(b"automatic\r".to_vec(), generation);
        drop(pty);
        resizing.join().unwrap().unwrap();
        assert!(
            reserved,
            "resize must reserve the screen before acquiring the PTY"
        );
        assert_eq!(input.unwrap_err().code, "not_ready");
    });
}

#[test]
fn output_after_a_resize_is_newer_than_the_published_viewport_baseline() {
    let argv = [
        "/bin/sh".into(),
        "-c".into(),
        "stty -echo; echo 'working'; read trigger; printf 'finished\n> '; sleep 60".into(),
    ];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    assert!(wait_for(&session, "working"));
    session.resize(60, 5).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let (at, baseline) = loop {
        let snap = session.snapshot();
        if snap.screen.cols == 60
            && let Some(baseline) = snap.viewport_baseline
        {
            break baseline;
        }
        assert!(Instant::now() < deadline, "resize did not publish");
        session.wait_change(
            snap.generation,
            deadline.saturating_duration_since(Instant::now()),
        );
    };
    assert!(
        !session.jump_prompt(-1).unwrap(),
        "the fixture has no prompt marks"
    );
    session.write_raw(b"trigger\n".to_vec());
    assert!(wait_for(&session, "finished"));
    let updated = session.snapshot();
    assert_eq!(updated.viewport_baseline, Some((at, baseline)));
    assert!(updated.output_at.is_some_and(|time| time > at));
    assert_ne!(
        screen_fingerprint(&crate::runtime::screen_text(&updated.screen)),
        baseline
    );
}

#[test]
fn a_no_op_before_the_first_output_does_not_make_a_viewport_baseline() {
    let argv = [
        "/bin/sh".into(),
        "-c".into(),
        "stty -echo; read trigger; echo first-prompt; sleep 60".into(),
    ];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    let initial_generation = session.generation();
    session.scroll(Scroll::Bottom);
    assert_ne!(
        session.wait_change(initial_generation, Duration::from_secs(10)),
        initial_generation
    );
    assert!(session.snapshot().viewport_baseline.is_none());
    session.write_raw(b"trigger\n".to_vec());
    assert!(wait_for(&session, "first-prompt"));
    assert!(session.snapshot().viewport_baseline.is_none());
}

#[cfg(unix)]
#[test]
fn explicit_child_working_directory_is_applied() {
    let dir = crate::test_support::root().join(format!("seyal-cwd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let argv = vec!["/bin/pwd".to_owned()];
    let session = Session::spawn_with_env_cwd(&argv, 400, 24, Some(&dir), &[], || {}).unwrap(); // wide: a long path must not wrap
    assert!(
        wait_for(&session, &dir.to_string_lossy()),
        "{}",
        text(&session.snapshot().screen)
    );
    let _ = crate::test_support::remove_own(dir);
}

#[test]
fn runs_a_command_and_publishes_output() {
    let woke = Arc::new(AtomicU64::new(0));
    let w = woke.clone();
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "printf 'héllo \\344\\270\\226\\n'; exit 3".into(),
    ];
    let mut s = Session::spawn(&argv, 40, 5, move || {
        w.fetch_add(1, Ordering::Relaxed);
    })
    .unwrap();
    assert!(wait_for(&s, "héllo 世"));
    // The wake runs just after the snapshot is published, so allow it a moment.
    let wake_by = Instant::now() + Duration::from_secs(2);
    while woke.load(Ordering::Relaxed) == 0 && Instant::now() < wake_by {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(woke.load(Ordering::Relaxed) > 0);
    let end = Instant::now() + Duration::from_secs(5);
    while !s.snapshot().exited && Instant::now() < end {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(s.snapshot().exited);
    assert_eq!(s.exit_status(), Some(3));
}

#[test]
fn resize_reaches_the_program() {
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "sleep 0.3; stty size; sleep 5".into(),
    ];
    let s = Session::spawn(&argv, 40, 5, || {}).unwrap();
    s.resize(50, 8).unwrap();
    assert!(wait_for(&s, "8 50"));
}

/// With the engine stalled (its wake callback is held) a flooding program fills the output
/// queue, so a `Stop` message cannot be queued: ending the session must still return. It once
/// hung (the stop was lost and the engine waited for a message that never came).
#[test]
fn terminating_and_dropping_a_session_whose_output_queue_is_full_returns() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    for terminate_first in [false, true] {
        let argv = [
            "/bin/sh".to_string(),
            "-c".into(),
            "yes 0123456789abcdef | head -c 500000000".into(),
        ];
        let released = Arc::new(AtomicBool::new(false));
        let gate = released.clone();
        let s = Session::spawn(&argv, 80, 24, move || {
            while !gate.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
        })
        .unwrap();
        // Declared after `s`, so it drops first: whichever way this iteration ends (a failed
        // assertion included), the engine's gate opens before `s` is dropped. Without it a
        // failing iteration hung forever: dropping `s` joins the engine thread, which was
        // still waiting for a gate only the rest of the test would have opened.
        struct Release(Arc<AtomicBool>);
        impl Drop for Release {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _release = Release(released.clone());
        let chunks = Arc::new(AtomicU64::new(0));
        let counter = chunks.clone();
        s.set_tap(Some(Box::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            true
        })));
        // The reader has stopped making progress with the queue full: it has produced at least
        // as many chunks as the queue holds and the count has not moved for 300 ms. (If a slow
        // machine fools this the test ends a session that is not stalled, which also has to
        // work. The bar is the queue's size, not a number above it: how many chunks the
        // engine took before it stalled varies with scheduling, and a bar the count could
        // never reach under load made the loop run to its deadline.)
        let end = Instant::now() + Duration::from_secs(60);
        let (mut last, mut since) = (0, Instant::now());
        loop {
            let now = chunks.load(Ordering::SeqCst);
            if now != last {
                (last, since) = (now, Instant::now());
            }
            if last >= OUTPUT_QUEUE as u64 && since.elapsed() > Duration::from_millis(300) {
                break;
            }
            assert!(
                Instant::now() < end,
                "the output queue never filled (chunks seen: {last})"
            );
            thread::sleep(Duration::from_millis(5));
        }
        // The engine is released only after the stop has been attempted (a pause, not a
        // synchronisation: a slow machine can only make the pause too short, in which case the
        // session is simply ended without a full queue).
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            if terminate_first {
                s.terminate();
            }
            drop(s);
            let _ = tx.send(());
        });
        thread::sleep(Duration::from_millis(300));
        released.store(true, Ordering::SeqCst);
        rx.recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|_| {
                panic!(
                    "ending a session with a full queue hung (terminate first: {terminate_first})"
                )
            });
    }
}

/// A stalled engine (held in its wake callback) cannot hang `click_move` or `hyperlink_at`:
/// each reports `EngineTimeout`. Before, both waited on `rx.recv()` with no bound.
#[test]
fn click_move_and_hyperlink_at_time_out_when_the_engine_is_stalled() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "echo hi; sleep 30".into(),
    ];
    let released = Arc::new(AtomicBool::new(false));
    let (gate, entered) = (released.clone(), Arc::new(AtomicBool::new(false)));
    let inside = entered.clone();
    let s = Session::spawn(&argv, 40, 5, move || {
        inside.store(true, Ordering::SeqCst);
        while !gate.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(1));
        }
    })
    .unwrap();
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let _release = Release(released.clone());
    let end = Instant::now() + Duration::from_secs(60);
    while !entered.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < end,
            "the engine never reached its wake callback"
        );
        thread::sleep(Duration::from_millis(2));
    }
    let wait = Duration::from_millis(100);
    assert_eq!(s.click_move_within(1, 1, wait), Err(EngineTimeout));
    assert_eq!(s.hyperlink_at_within(1, 1, wait), Err(EngineTimeout));
    // Released, the engine answers again.
    released.store(true, Ordering::SeqCst);
    assert!(s.click_move_within(1, 1, Duration::from_secs(30)).is_ok());
    assert!(s.hyperlink_at_within(1, 1, Duration::from_secs(30)).is_ok());
}

/// F04/#58: unread child input (raw mode, no echo) once stalled the engine thread and hung
/// `drop`. The session lives on a worker so a regression fails on the timeouts, not a hang.
#[cfg(unix)]
#[test]
fn child_that_never_reads_input_does_not_stall_the_engine_or_the_drop() {
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "stty raw -echo; echo ready; exec sleep 60".into(),
    ];
    let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
    assert!(wait_for(&s, "ready"));
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for _ in 0..(crate::pty_input::INPUT_QUEUE * 4) {
            s.write_raw(vec![b'x'; 16 * 1024]);
        }
        let answered = s.hyperlink_at_within(1, 1, Duration::from_secs(10)).is_ok()
            && s.resize(100, 30).is_ok();
        let _ = tx.send(answered);
        drop(s);
        let _ = tx.send(true);
    });
    let wait = |secs| rx.recv_timeout(Duration::from_secs(secs));
    assert_eq!(wait(120), Ok(true), "the engine stopped answering");
    assert_eq!(wait(60), Ok(true), "dropping the session hung");
}

/// The same with a child that keeps writing: the engine queue is full, so queuing the request
/// itself must be bounded too (it once blocked in `send` forever).
#[test]
fn engine_requests_time_out_when_the_queue_is_full_and_the_engine_stalled() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "yes 0123456789abcdef | head -c 8000000; sleep 30".into(),
    ];
    let released = Arc::new(AtomicBool::new(false));
    let gate = released.clone();
    let s = Arc::new(
        Session::spawn(&argv, 80, 24, move || {
            while !gate.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
        })
        .unwrap(),
    );
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let _release = Release(released.clone());
    let chunks = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counter = chunks.clone();
    s.set_tap(Some(Box::new(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        true
    })));
    // Wait until the reader has filled the queue and stopped.
    let end = Instant::now() + Duration::from_secs(60);
    let (mut last, mut since) = (0, Instant::now());
    loop {
        let now = chunks.load(Ordering::SeqCst);
        if now != last {
            (last, since) = (now, Instant::now());
        }
        if last >= OUTPUT_QUEUE as u64 && since.elapsed() > Duration::from_millis(300) {
            break;
        }
        assert!(Instant::now() < end, "the output queue never filled");
        thread::sleep(Duration::from_millis(5));
    }
    // Run the requests off-thread: the failure deadline is the receive timeout, not a stopwatch
    // around the call.
    let (tx, rx) = std::sync::mpsc::channel();
    let me = s.clone();
    thread::spawn(move || {
        let wait = Duration::from_millis(100);
        // The same bounded path serves all seven callers; the timed variants take `wait`, the
        // public ones their 5 s default, so run those through the shared `ask` directly.
        let r = vec![
            me.click_move_within(1, 1, wait).is_err(),
            me.hyperlink_at_within(1, 1, wait).is_err(),
            me.ask(wait, |r| Msg::Search("x".into(), false, 1, r))
                .is_err(),
            me.ask(wait, |r| Msg::JumpPrompt(1, r)).is_err(),
            me.ask(wait, Msg::Copy).is_err(),
            me.ask(wait, |r| Msg::Image(1, r)).is_err(),
            me.ask(wait, |r| Msg::History(0, 10, false, false, r))
                .is_err(),
        ];
        let _ = tx.send(r);
    });
    let r = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("a request to a full, stalled engine hung");
    assert_eq!(r, vec![true; 7], "every kind of request times out: {r:?}");
    released.store(true, Ordering::SeqCst);
}

/// The shell side of the click tests: a prompt with its OSC 133 marks, some typed text, then
/// raw bytes copied into `file` (so the arrow keys the engine writes can be counted).
fn click_argv(file: &std::path::Path) -> [String; 3] {
    [
        "/bin/sh".to_string(),
        "-c".into(),
        format!(
            "printf '\\033]133;A\\007$ \\033]133;B\\007abcdef'; stty raw -echo; dd of={} bs=1 count=15 2>/dev/null; sleep 30",
            file.display()
        ),
    ]
}

/// A click that timed out must not move the cursor later (a retry would move it twice), and a
/// normal click does: five Left keys (15 bytes) for five cells.
#[test]
fn a_click_that_timed_out_writes_nothing_and_a_normal_click_moves_the_cursor() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = crate::test_support::unique_dir("click-cancel");
    // 1. Stalled engine: the click times out, then the engine is released.
    let stalled = dir.join("stalled");
    let released = Arc::new(AtomicBool::new(false));
    let gate = released.clone();
    let s = Session::spawn(&click_argv(&stalled), 40, 5, move || {
        while !gate.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(1));
        }
    })
    .unwrap();
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let _release = Release(released.clone());
    thread::sleep(Duration::from_millis(300)); // the shell's output reaches the stalled engine
    assert_eq!(
        s.click_move_within(3, 0, Duration::from_millis(100)),
        Err(EngineTimeout)
    );
    released.store(true, Ordering::SeqCst);
    // Ordered after the abandoned click: once this answers, the click was handled (skipped).
    assert!(s.hyperlink_at_within(1, 1, Duration::from_secs(30)).is_ok());
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        std::fs::metadata(&stalled).map(|m| m.len()).unwrap_or(0),
        0,
        "an abandoned click wrote keys"
    );
    // 2. Normal engine: the same click moves the cursor.
    let normal = dir.join("normal");
    let t = Session::spawn(&click_argv(&normal), 40, 5, || {}).unwrap();
    assert!(wait_for(&t, "abcdef"));
    assert_eq!(t.click_move_within(3, 0, Duration::from_secs(30)), Ok(-5));
    let end = Instant::now() + Duration::from_secs(30);
    while std::fs::metadata(&normal).map(|m| m.len()).unwrap_or(0) < 15 {
        assert!(Instant::now() < end, "the arrow keys never arrived");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(std::fs::read(&normal).unwrap(), b"\x1b[D".repeat(5));
}

#[test]
fn heavy_output_is_bounded_and_drop_cleans_up() {
    let argv = [
        "/bin/sh".to_string(),
        "-c".into(),
        "yes 0123456789abcdef | head -c 50000000; echo DONE".into(),
    ];
    let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
    assert!(wait_for(&s, "DONE"));
    drop(s); // must return: threads joined, child gone
}

#[cfg(test)]
mod throughput {
    use super::*;
    use std::time::{Duration, Instant};

    /// Not an assertion of speed; prints the rate so regressions are visible. Run with --nocapture.
    #[test]
    #[ignore = "diagnostic: run with --ignored --nocapture"]
    fn output_throughput() {
        let argv = ["/bin/sh".to_string(), "-c".into(), "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678 | head -c 200000000; echo FINISHED".into()];
        let t = Instant::now();
        let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end
            && !s.snapshot().screen.rows.iter().any(|r| {
                r.iter()
                    .map(|c| c.text.as_str())
                    .collect::<String>()
                    .contains("FINISHED")
            })
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let secs = t.elapsed().as_secs_f64();
        eprintln!(
            "throughput: {:.1} MiB/s ({:.2}s)",
            200_000_000.0 / 1048576.0 / secs,
            secs
        );
    }
}

#[cfg(test)]
mod feed_rate {
    use crate::engine::{api::Engine, vt::VtEngine};

    #[test]
    #[ignore = "diagnostic: run with --ignored --nocapture"]
    fn engine_feed_rate() {
        let mut e = VtEngine::new(80, 24).unwrap();
        let line =
            b"0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678\n";
        let chunk: Vec<u8> = line
            .iter()
            .copied()
            .cycle()
            .take(16 * 1024 / line.len() * line.len())
            .collect();
        let t = std::time::Instant::now();
        let mut n = 0usize;
        while n < 200_000_000 {
            e.feed(&chunk);
            n += chunk.len();
        }
        eprintln!(
            "engine feed: {:.1} MiB/s",
            n as f64 / 1048576.0 / t.elapsed().as_secs_f64()
        );
    }
}

#[cfg(test)]
mod pty_rate {
    use std::io::Read;

    #[test]
    #[ignore = "diagnostic: run with --ignored --nocapture"]
    fn raw_pty_read_rate() {
        let argv = ["/bin/sh".to_string(), "-c".into(), "yes 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz012345678 | head -c 200000000".into()];
        let mut sp = crate::pty::spawn(&argv, 80, 24, None, &[]).unwrap();
        let mut buf = vec![0u8; 1 << 20];
        let (mut total, mut reads) = (0usize, 0usize);
        let t = std::time::Instant::now();
        while let Ok(n) = sp.reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            total += n;
            reads += 1;
        }
        eprintln!(
            "raw pty: {:.1} MiB/s, avg read {} bytes",
            total as f64 / 1048576.0 / t.elapsed().as_secs_f64(),
            total / reads.max(1)
        );
    }
}

#[test]
fn the_exit_check_under_a_table_lock_never_waits_for_the_child_lock() {
    let argv = ["/bin/sh".to_string(), "-c".into(), "exec sleep 300".into()];
    let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
    // `terminate` holds this lock while it signals the child.
    let held = s.child.locked();
    let started = Instant::now();
    assert!(!s.exited_now(), "a child being signalled counts as live");
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(held);
    s.terminate();
    let end = Instant::now() + Duration::from_secs(30);
    while !s.exited_now() {
        assert!(
            Instant::now() < end,
            "the terminated child never showed as exited"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// #438: the session's two locks have ranks, so taking them against the order is caught the first
/// time it runs, not when two threads happen to meet.
#[test]
fn taking_the_pty_lock_under_the_child_lock_is_caught_as_an_inversion() {
    let argv = ["/bin/sh".to_string(), "-c".into(), "exec sleep 300".into()];
    let s = Session::spawn(&argv, 80, 24, || {}).unwrap();
    {
        let _pty = s.pty.locked();
        let _child = s.child.locked();
    }
    // The paths that need both: neither inverts the order.
    assert!(s.process_identity().0.is_some());
    assert!(s.handoff_parts().is_some());
    let caught = crate::lockrank::expecting(|| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _child = s.child.locked();
            let _pty = s.pty.locked();
        }))
    });
    let message = *caught
        .expect_err("a reversed nesting was not caught")
        .downcast::<String>()
        .unwrap();
    assert!(
        message.contains("taking session.pty") && message.contains("while holding session.child"),
        "{message}"
    );
}

/// Frames published by a flooding session in `span`, counted without counting as a reader.
fn frames_in(session: &Session, span: Duration, mut read: impl FnMut()) -> u64 {
    let first = internal(|| session.generation());
    let until = Instant::now() + span;
    while Instant::now() < until {
        read();
        std::thread::sleep(Duration::from_millis(4));
    }
    internal(|| session.generation()) - first
}

#[test]
fn an_unread_flooding_session_rebuilds_its_screen_slowly_and_a_read_one_at_full_cadence() {
    let session = Session::spawn(
        &[
            "/bin/sh".into(),
            "-c".into(),
            "while :; do echo xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx; sleep 0.002; done"
                .into(),
        ],
        80,
        24,
        || {},
    )
    .unwrap();
    // Nobody reads it: after the watch window it falls to the slow cadence.
    std::thread::sleep(Duration::from_millis(2500));
    let unwatched = frames_in(&session, Duration::from_secs(1), || {});
    let watched = frames_in(&session, Duration::from_secs(1), || {
        let _ = session.snapshot();
    });
    println!("frames in 1 s: unwatched {unwatched}, watched {watched}");
    assert!(
        unwatched <= 12,
        "unwatched rebuilt {unwatched} times in 1 s"
    );
    assert!(
        watched >= unwatched * 3 && watched >= 30,
        "watched {watched} vs unwatched {unwatched}"
    );
}

#[test]
fn the_kernel_size_follows_the_grid_set_on_the_engine_thread() {
    // SYS-03: the engine thread sets TIOCSWINSZ after engine.resize, so both end up the same.
    let argv = ["/bin/sh".into(), "-c".into(), "echo ready; sleep 60".into()];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    assert!(wait_for(&session, "ready"));
    session.resize(55, 9).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let grid = session.snapshot().screen;
        let kernel = session.pty.locked().size();
        if kernel == Some((55, 9)) && grid.cols == 55 && grid.rows.len() == 9 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "kernel {kernel:?}, grid {}",
            grid.cols
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn input_a_child_does_not_read_is_counted_when_dropped() {
    // SYS-02: a full input queue refuses chunks, and the session says how many.
    let argv = [
        "/bin/sh".into(),
        "-c".into(),
        "stty raw -echo; sleep 60".into(),
    ];
    let session = Session::spawn(&argv, 40, 5, || {}).unwrap();
    thread::sleep(Duration::from_millis(300));
    let deadline = Instant::now() + Duration::from_secs(20);
    while session.input_dropped() == 0 && Instant::now() < deadline {
        session.write_raw(vec![b'x'; 8192]);
        thread::sleep(Duration::from_millis(1));
    }
    assert!(
        session.input_dropped() > 0,
        "nothing was counted as dropped"
    );
}

#[test]
fn a_panic_in_the_engine_loop_ends_the_session_and_records_why() {
    // SYS-05: the loop runs under containment. The wake callback runs inside it, so a callback
    // that panics once stands in for any fault in the loop.
    let argv = ["/bin/sh".into(), "-c".into(), "echo hello; sleep 60".into()];
    let armed = std::sync::atomic::AtomicBool::new(true);
    let session = Session::spawn(&argv, 40, 5, move || {
        if armed.swap(false, Ordering::SeqCst) {
            panic!("engine fault for the test");
        }
    })
    .unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !session.has_exited() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(session.has_exited(), "a dead engine must not look live");
    let why = session.engine_fault().expect("the fault is recorded");
    assert!(why.contains("engine fault for the test"), "{why}");
}

/// The program has printed before anything of it is read, and the reader is held until the text
/// is given, so it shows up above what the program printed.
#[test]
fn text_already_on_the_screen_comes_before_output_that_was_waiting() {
    let d = crate::test_support::unique_dir("replay-first");
    let file = d.join("printed");
    std::fs::write(&file, "printed\n").unwrap();
    // It stays after printing: macOS can drop the last output of a program that has ended.
    let argv = ["cat", file.to_str().unwrap(), "-"].map(str::to_owned);
    for _ in 0..3 {
        let spawned = pty::spawn(&argv, 80, 24, None, &[]).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let start = Start {
            hold: true,
            ..Start::default()
        };
        let session =
            Session::from_spawned(spawned, false, (80, 24), &[], start, || {}, None).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(!text(&session.snapshot().screen).contains("printed"));
        session.release(b"already here\r\n".to_vec());
        let until = Instant::now() + Duration::from_secs(20);
        let shown = loop {
            let snap = session.snapshot();
            let shown = text(&snap.screen);
            if shown.contains("printed") {
                break shown;
            }
            assert!(Instant::now() < until, "nothing printed: {shown}");
            session.wait_change(snap.generation, Duration::from_millis(200));
        };
        let at = |word: &str| shown.find(word).unwrap_or(usize::MAX);
        assert!(at("already here") < at("printed"), "{shown}");
    }
}

#[path = "tests/ssh_recovery.rs"]
mod ssh_recovery;

#[test]
fn live_handoff_refuses_a_running_terminal_without_a_master_before_launch() {
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};

    use serde_json::json;

    let dir = crate::test_support::unique_dir("missing-master");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let public = dir.join("core.sock");
    let _listener = UnixListener::bind(&public).unwrap();
    crate::persistence::live::set_socket(&public);
    let rt = crate::runtime::Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
    rt.set_shutdown_hook(|| {});

    let create = || {
        let reply = rt
            .call(
                "session.create",
                json!({"argv": ["/bin/sh", "-c", "echo ready; while read line; do echo got:$line; done"]}),
            )
            .unwrap();
        let id = reply["session"].as_str().unwrap().to_owned();
        let session = rt.session(&id).unwrap();
        assert!(wait_for(&session, "ready"));
        (id, session)
    };
    let (unavailable, session) = create();
    let (healthy, other) = create();
    // Keep the real terminal's reader and writer connected while its controller loses the
    // master handle needed to inspect the PTY. A live-looking session must not be dropped.
    session.pty.locked().close_master();
    assert!(!session.snapshot().exited);
    assert!(session.live_handoff_parts().is_none());

    let launcher = dir.join("successor.sh");
    std::fs::write(&launcher, "#!/bin/sh\n: > \"$3.launched\"\nexit 1\n").unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o700)).unwrap();
    let result = rt.call("handoff.live", json!({"exe": launcher}));
    let launched = dir.join("core.sock.launched").exists();
    let state = rt.state_lock_status();

    rt.call(
        "session.send_text",
        json!({"session": healthy, "text": "after-failure\n"}),
    )
    .unwrap();
    assert!(wait_for(&other, "got:after-failure"));
    let _ = rt.shutdown(Duration::from_secs(5));
    let _ = crate::test_support::remove_own(&dir);

    let error = result.unwrap_err();
    assert_eq!(error.code, "handoff_failed");
    assert!(
        error.message.contains(&unavailable) && error.message.contains("transfer"),
        "{error:?}; successor launched = {launched}"
    );
    assert!(!launched);
    assert_eq!(state, "held");
}

/// A person's typed letters wait their turn while an agent's text holds the input gate; none is
/// refused as busy, and their order is kept.
#[test]
fn typed_letters_all_arrive_in_order_while_an_agent_sends_text_in_a_loop() {
    let dir = crate::test_support::unique_dir("typed-while-agent");
    let out = dir.join("received");
    let session = Arc::new(
        Session::spawn(
            &[
                "/bin/sh".into(),
                "-c".into(),
                format!(
                    "stty raw -echo; cat > {}",
                    crate::remote::quote(out.to_str().unwrap())
                ),
            ],
            80,
            24,
            || {},
        )
        .unwrap(),
    );
    std::thread::sleep(Duration::from_millis(500));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let agent = {
        let (session, stop) = (session.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut sent = 0;
            while !stop.load(Ordering::Relaxed) {
                if session.try_write_text("X".into(), false).is_ok() {
                    sent += 1;
                }
            }
            sent
        })
    };
    let letters: String = (0..200u8).map(|i| char::from(b'a' + i % 26)).collect();
    for letter in letters.chars() {
        let mut tries = 0;
        while let Err(error) = session.try_write_text(letter.to_string(), true) {
            // A full queue is backpressure, never a lost letter; a busy gate is not allowed.
            assert_ne!(error.message, "terminal input is busy", "{letter}");
            tries += 1;
            assert!(tries < 5000, "{error:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    stop.store(true, Ordering::Relaxed);
    let agent_sent = agent.join().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut got = String::new();
    while Instant::now() < deadline {
        got = std::fs::read_to_string(&out).unwrap_or_default();
        if got.len() >= letters.len() + agent_sent {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let typed: String = got.chars().filter(|c| *c != 'X').collect();
    assert_eq!(typed, letters, "{agent_sent} agent bytes interleaved");
    assert_eq!(got.len(), letters.len() + agent_sent);
}
