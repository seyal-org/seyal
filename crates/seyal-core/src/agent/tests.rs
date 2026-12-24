//! Unit tests for the agent state model.

use super::*;

#[test]
fn seen_work_relaxes_only_the_turns_first_screen() {
    let t0 = Instant::now();
    let work = t0 + Duration::from_millis(10);
    let resize = work + Duration::from_millis(5);
    let later = work + Duration::from_millis(10);
    let fp = crate::session::screen_fingerprint;
    // The same prompt drawn again by output after the work frame no longer waits.
    assert!(!awaits_after_work(work, "> ", Some(later), None));
    // Only the work frame's own output, or none: still waits.
    assert!(awaits_after_work(work, "> ", Some(work), None));
    assert!(awaits_after_work(work, "> ", None, None));
    // A resize after the work frame hid its marker and nothing was printed: still waits.
    assert!(awaits_after_work(
        work,
        "> ",
        Some(work),
        Some((resize, fp("> ")))
    ));
    // Output after the resize that left the resized screen as it was: still waits.
    assert!(awaits_after_work(
        work,
        "> ",
        Some(later),
        Some((resize, fp("> ")))
    ));
    // Output after the resize that changed the screen settles.
    assert!(!awaits_after_work(
        work,
        "done\n> ",
        Some(later),
        Some((resize, fp("> ")))
    ));
    // A resize before the work frame was already answered by the work frame's output.
    assert!(!awaits_after_work(
        work,
        "> ",
        Some(later),
        Some((t0, fp("> ")))
    ));
}

#[test]
fn the_echo_of_the_submitted_text_is_not_work() {
    let t = TurnRecord::submitted("ready\n> \n\n", Some("What does (y/n) mean?"));
    assert!(t.is_echo("ready\n> What does (y/n) mean?"));
    assert!(t.is_echo("ready\n> What does (y/n) mean?\n\n"));
    assert!(!t.is_echo("ready\n> What does (y/n) mean?\nDo you want to proceed? (y/n)"));
    assert!(!t.is_echo("other\n> What does (y/n) mean?"));
    assert!(!t.is_echo("rea"));
    assert!(!TurnRecord::submitted("ready", None).is_echo("ready"));
}

#[test]
fn a_wrapped_echo_is_still_the_echo() {
    let typed = "word word word esc to interrupt";
    let t = TurnRecord::submitted("> \n\n", Some(typed));
    // Wrapped at a space (the row end is trimmed) and inside a word.
    assert!(t.is_echo("> word word word\nesc to interrupt\n"));
    assert!(t.is_echo("> word word wo\nrd esc to interrupt"));
    // Anything the agent draws besides the input is not the echo.
    assert!(!t.is_echo("> word word word\nesc to interrupt\nthinking"));
    assert!(t.is_echo("> word word word"));
    assert!(!t.is_echo("esc to interrupt"));
}

#[test]
fn scrolling_and_split_echoes_are_not_work() {
    let echo = TurnRecord::submitted(
        "first row\nsecond row\nthird row\n> ",
        Some("esc to interrupt (y/n) in my question"),
    );
    assert!(echo.is_echo("second row\nthird row\n> esc to\ninterrupt"));
    assert!(echo.is_echo("third row\n> esc to\ninterrupt (y/n)\nin my"));
    assert!(echo.is_echo("third row\n> esc to\ninterrupt (y/n)\nin my question"));
    assert!(!echo.is_echo("> esc to\ninterrupt (y/n)\nin my question\nesc to interrupt"));
}

#[test]
fn a_full_viewport_of_echo_remains_echo_without_an_old_anchor() {
    let blank = TurnRecord::submitted("\n\n\n", Some("older input\nwork\nquestion"));
    assert!(blank.is_echo("work\nquestion\n\n"));
    let echo = TurnRecord::submitted(
        "> \n\n\n",
        Some("a long preamble\nesc to interrupt\n(y/n)\nmore input\nand a suffix"),
    );
    assert!(echo.is_echo("esc to interrupt\n(y/n)\nmore input\n"));
    assert!(!echo.is_echo("esc to interrupt\n(y/n)\nmore input\nesc to interrupt\n"));
    assert!(!echo.is_echo("esc to interrupt\n\n\n"));
}

#[test]
fn a_settled_end_is_withdrawn_for_good_by_later_work() {
    let mut t = TurnRecord::default();
    t.note_stamped(State::Idle);
    // A question still on screen when the end is accepted keeps it pending, not revoked.
    t.observe_acceptance(true, true, true);
    assert!(!t.settled());
    // A scrolled view decides nothing.
    t.observe_acceptance(false, false, true);
    assert!(!t.settled());
    t.observe_acceptance(false, true, true);
    assert!(t.settled());
    // Later work withdraws it; quiet or idle screens afterwards do not restore it.
    t.observe_acceptance(true, true, false);
    for _ in 0..2 {
        t.observe_acceptance(false, true, false);
        assert!(!t.settled());
    }
    // A newer stamped end accepts the turn again.
    t.note_stamped(State::Done);
    t.observe_acceptance(false, true, true);
    assert!(t.settled());
    // Pending past the report's freshness: work then withdraws it too.
    let mut t = TurnRecord::default();
    t.note_stamped(State::Idle);
    t.observe_acceptance(true, true, false);
    t.observe_acceptance(false, true, false);
    assert!(!t.settled());
    // A stamped working report reopens the turn and counts as activity.
    let mut t = TurnRecord::default();
    t.note_stamped(State::Idle);
    t.observe_acceptance(false, true, true);
    t.note_stamped(State::Working);
    assert!(!t.settled());
    assert!(t.activity());
}

/// The built-in rules, as an agent of a kind with no entry of its own reads them.
fn observe(text: &str) -> State {
    crate::agents::manifest::Store::default()
        .active
        .detect("unlisted", text)
        .observed()
}

#[test]
fn observation_is_conservative() {
    assert_eq!(observe(""), State::Unknown);
    assert_eq!(observe("> \n"), State::Idle);
    assert_eq!(observe("✻ Thinking… (esc to interrupt)"), State::Working);
    assert_eq!(observe("Do you want to proceed?\n 1. Yes"), State::Blocked);
    assert_eq!(
        observe(
            "a long scrollback line mentioning thinking\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n> "
        ),
        State::Idle,
        "old output is ignored"
    );
    // Auth screens are blocked (not ready for prompt)
    assert_eq!(observe("Enter your password:"), State::Blocked);
    assert_eq!(observe("API Key:"), State::Blocked);
    assert_eq!(observe("Please authenticate"), State::Blocked);
    // Config/setup screens are blocked
    assert_eq!(observe("Choose theme: [1] Light [2] Dark"), State::Blocked);
    assert_eq!(observe("Select language (press enter):"), State::Blocked);
    // Generic prompts needing interaction are blocked
    assert_eq!(observe("Press any key to continue"), State::Blocked);
}

#[test]
fn an_unrecognised_screen_is_unknown_until_it_has_stood_still() {
    let settle = Duration::from_millis(1500);
    let ms = |n| Some(Duration::from_millis(n));
    // Still changing, or changed a moment ago: not idle, not known.
    assert_eq!(settle_idle(State::Idle, ms(0), settle), State::Unknown);
    assert_eq!(settle_idle(State::Idle, ms(1499), settle), State::Unknown);
    // Quiet for the whole window: idle.
    assert_eq!(settle_idle(State::Idle, ms(1500), settle), State::Idle);
    // No change ever seen: nothing suggests motion.
    assert_eq!(settle_idle(State::Idle, None, settle), State::Idle);
    // Recognised states are never softened or promoted.
    for s in [State::Blocked, State::Working, State::Unknown, State::Done] {
        assert_eq!(settle_idle(s, ms(0), settle), s);
    }
}

#[test]
fn observed_blocked_beats_reported_working_and_exit_wins() {
    let r = Report {
        state: State::Working,
        message: None,
        seq: 1,
        id: crate::agent::next_report_id(),
        at: Instant::now(),
        wait: None,
        screen_gen: 0,
        set_aside: false,
        reply: None,
        via: "control",
    };
    let ttl = limits(30);
    assert_eq!(
        resolve(Some(&r), State::Idle, false, ttl),
        (State::Working, Source::Reported)
    );
    assert_eq!(
        resolve(Some(&r), State::Blocked, false, ttl),
        (State::Blocked, Source::Observed)
    );
    assert_eq!(
        resolve(Some(&r), State::Idle, true, ttl),
        (State::Done, Source::Observed)
    );
    let stale = Report {
        at: Instant::now() - Duration::from_secs(60),
        ..r
    };
    assert_eq!(
        resolve(Some(&stale), State::Idle, false, ttl),
        (State::Idle, Source::Observed)
    );
}

fn limits(ttl_secs: u64) -> Limits {
    Limits {
        ttl: Duration::from_secs(ttl_secs),
        wait_max: Duration::from_secs(900),
    }
}

#[test]
fn reported_work_needs_new_output_and_changed_text_to_settle() {
    let now = Instant::now();
    let work = ReportedWork::new(
        now - Duration::from_secs(60),
        Some(crate::session::screen_fingerprint("> ")),
    );
    let working = report(State::Working, None, work.at);
    let idle = report(State::Idle, None, now);
    let project = |correlated, hint, observed, text, output_at, exited| {
        lifecycle(
            correlated,
            hint,
            (observed, true),
            exited,
            true,
            work.awaits_output(text, output_at, None),
            limits(30),
        )
    };
    // The current hint may be expired working or a later unstamped idle.
    for hint in [Some(&working), Some(&idle)] {
        assert_eq!(
            project(None, hint, State::Idle, "shifted\n> ", Some(work.at), false).0,
            State::Working,
            "a client-only change cannot establish readiness"
        );
        assert_eq!(
            project(None, hint, State::Idle, "> ", Some(now), false).0,
            State::Working,
            "repainting the same prompt cannot establish readiness"
        );
        assert_eq!(
            project(None, hint, State::Idle, "finished\n> ", Some(now), false).0,
            State::Idle
        );
        assert_eq!(
            project(None, hint, State::Blocked, "> ", Some(work.at), false).0,
            State::Blocked
        );
        assert_eq!(
            project(None, hint, State::Idle, "> ", Some(work.at), true).0,
            State::Done
        );
    }
    // Output and viewport updates cannot be combined into a different live prompt.
    let moved_view = "history\n> ";
    let baseline = Some((now, crate::session::screen_fingerprint(moved_view)));
    assert!(work.awaits_output(moved_view, Some(now), baseline));
    let later = now + Duration::from_secs(1);
    assert!(work.awaits_output(moved_view, Some(later), baseline));
    assert!(!work.awaits_output("new output\n> ", Some(later), baseline));
    assert_eq!(
        project(
            Some(&idle),
            Some(&working),
            State::Idle,
            "> ",
            Some(work.at),
            false
        ),
        (State::Idle, Source::Reported)
    );
}

/// A pending approval or question sticks, but only up to the ceiling, then the screen
/// decides again: an interrupt, a quit or an answered dialog that nothing reported cannot
/// leave "needs you" showing for ever.
#[test]
fn a_pending_wait_is_bounded_by_the_ceiling() {
    let (lim, now) = (limits(120), Instant::now());
    let ago = |secs| now - Duration::from_secs(secs);
    for kind in [WaitKind::Approval, WaitKind::Input] {
        let r = |secs| report(State::Blocked, Some(kind), ago(secs));
        assert_eq!(
            resolve_at(Some(&r(899)), State::Idle, false, lim, now).0,
            State::Blocked
        );
        assert_eq!(
            resolve_at(Some(&r(900)), State::Idle, false, lim, now).0,
            State::Blocked
        );
        assert_eq!(
            resolve_at(Some(&r(901)), State::Idle, false, lim, now),
            (State::Idle, Source::Observed)
        );
        assert!(wait_for(Some(&r(901)), State::Idle, Source::Observed, now, lim, None).is_none());
    }
    // A shorter ceiling is honoured; it never shortens below the plain TTL.
    let short = Limits {
        wait_max: Duration::from_secs(60),
        ..lim
    };
    let r = report(State::Blocked, Some(WaitKind::Approval), ago(100));
    assert_eq!(
        resolve_at(Some(&r), State::Idle, false, short, now).0,
        State::Blocked
    );
}

#[test]
fn the_screen_ends_a_reported_wait_only_after_the_grace_and_only_if_newer_and_working() {
    let now = Instant::now();
    let ago = |secs| now - Duration::from_secs(secs);
    let r = |secs| report(State::Blocked, Some(WaitKind::Approval), ago(secs));
    // Working on a newer screen, past the grace: answered.
    assert!(r(7).answered_on_screen(State::Working, 6, now));
    // A question is not ended by the screen: its dialog may sit beside a spinner.
    assert!(
        !report(State::Blocked, Some(WaitKind::Input), ago(7)).answered_on_screen(
            State::Working,
            6,
            now
        )
    );
    // Within the grace, on an unchanged screen, or still showing a prompt or nothing: not.
    assert!(!r(3).answered_on_screen(State::Working, 6, now));
    assert!(!r(7).answered_on_screen(State::Working, 5, now));
    for seen in [State::Blocked, State::Idle, State::Unknown] {
        assert!(!r(7).answered_on_screen(seen, 6, now), "{seen:?}");
    }
    // Only a pending approval or question: background and bare reports are not touched.
    assert!(
        !report(State::Idle, Some(WaitKind::Background), ago(7)).answered_on_screen(
            State::Working,
            6,
            now
        )
    );
    assert!(!report(State::Blocked, None, ago(7)).answered_on_screen(State::Working, 6, now));
}

#[test]
fn a_report_set_aside_is_never_fresh_again() {
    let (lim, now) = (limits(120), Instant::now());
    let mut r = report(State::Blocked, Some(WaitKind::Approval), now);
    assert!(r.is_fresh(now, lim));
    r.set_aside = true;
    assert!(!r.is_fresh(now, lim));
    assert_eq!(
        resolve_at(Some(&r), State::Idle, false, lim, now),
        (State::Idle, Source::Observed)
    );
}

fn reported(kind: WaitKind) -> Wait {
    Wait {
        kind,
        source: Source::Reported,
        confidence: Confidence::High,
        detail: Some("Bash".into()),
        background: None,
    }
}

fn report(state: State, wait: Option<WaitKind>, at: Instant) -> Report {
    Report {
        state,
        message: None,
        seq: 1,
        id: crate::agent::next_report_id(),
        at,
        wait: wait.map(reported),
        screen_gen: 5,
        set_aside: false,
        reply: None,
        via: "control",
    }
}

/// The clock is injected: `now` is a fixed instant and reports are dated before it.
#[test]
fn a_pending_approval_outlives_the_ttl_but_working_and_background_do_not() {
    let ttl = limits(120);
    let now = Instant::now();
    let ago = |secs| now - Duration::from_secs(secs);
    for kind in [WaitKind::Approval, WaitKind::Input] {
        let old = report(State::Blocked, Some(kind), ago(600));
        assert_eq!(
            resolve_at(Some(&old), State::Idle, false, ttl, now),
            (State::Blocked, Source::Reported)
        );
        assert_eq!(
            wait_for(Some(&old), State::Blocked, Source::Reported, now, ttl, None).map(|w| w.kind),
            Some(kind)
        );
    }
    // Not a wait this build knows why: it expires like any other report.
    let bare = report(State::Blocked, None, ago(600));
    assert_eq!(
        resolve_at(Some(&bare), State::Idle, false, ttl, now),
        (State::Idle, Source::Observed)
    );
    for (state, wait) in [
        (State::Working, None),
        (State::Idle, Some(WaitKind::Background)),
    ] {
        let old = report(state, wait, ago(600));
        assert_eq!(
            resolve_at(Some(&old), State::Idle, false, ttl, now),
            (State::Idle, Source::Observed),
            "{state:?}"
        );
        let fresh = report(state, wait, ago(10));
        assert_eq!(
            resolve_at(Some(&fresh), State::Idle, false, ttl, now),
            (state, Source::Reported)
        );
    }
    // The next report replaces it, and exit ends it.
    let next = report(State::Working, None, ago(1));
    assert_eq!(
        resolve_at(Some(&next), State::Idle, false, ttl, now),
        (State::Working, Source::Reported)
    );
    let old = report(State::Blocked, Some(WaitKind::Approval), ago(600));
    assert_eq!(
        resolve_at(Some(&old), State::Idle, true, ttl, now),
        (State::Done, Source::Observed)
    );
}

#[test]
fn a_wait_comes_from_the_report_or_is_a_low_confidence_observed_guess() {
    let (ttl, now) = (limits(120), Instant::now());
    let r = report(State::Blocked, Some(WaitKind::Approval), now);
    let w = wait_for(Some(&r), State::Blocked, Source::Observed, now, ttl, None).unwrap();
    assert_eq!((w.kind, w.source), (WaitKind::Approval, Source::Reported));
    // Only the screen says blocked and its rule names no kind: an approval (FXR-07),
    // observed, low, never background. A rule that declares `input` keeps a question.
    let w = wait_for(None, State::Blocked, Source::Observed, now, ttl, None).unwrap();
    assert_eq!(
        (w.kind, w.source, w.confidence, w.background.is_none()),
        (WaitKind::Approval, Source::Observed, Confidence::Low, true)
    );
    let w = wait_for(
        None,
        State::Blocked,
        Source::Observed,
        now,
        ttl,
        Some(WaitKind::Input),
    )
    .unwrap();
    assert_eq!(w.kind, WaitKind::Input);
    // A report for another state does not lend its wait.
    let idle_bg = report(State::Idle, Some(WaitKind::Background), now);
    let w = wait_for(
        Some(&idle_bg),
        State::Blocked,
        Source::Observed,
        now,
        ttl,
        None,
    )
    .unwrap();
    assert_eq!(w.kind, WaitKind::Approval);
    assert!(wait_for(None, State::Idle, Source::Observed, now, ttl, None).is_none());
    assert!(wait_for(None, State::Working, Source::Observed, now, ttl, None).is_none());
    assert!(wait_for(None, State::Blocked, Source::Reported, now, ttl, None).is_none());
}

#[test]
fn a_reported_wait_must_fit_its_state_and_is_masked_and_bounded() {
    let ok = |v: serde_json::Value, st| {
        serde_json::from_value::<WaitIn>(v)
            .unwrap()
            .into_wait(st, |s| s.replace("hunter2", "***"))
    };
    assert!(ok(serde_json::json!({"kind": "approval"}), State::Blocked).is_ok());
    assert!(ok(serde_json::json!({"kind": "input"}), State::Blocked).is_ok());
    assert!(ok(serde_json::json!({"kind": "background"}), State::Idle).is_ok());
    // Background is attached to idle, not blocked; approvals only to blocked.
    assert!(ok(serde_json::json!({"kind": "background"}), State::Blocked).is_err());
    assert!(ok(serde_json::json!({"kind": "approval"}), State::Idle).is_err());
    assert!(ok(serde_json::json!({"kind": "approval"}), State::Working).is_err());
    assert!(
        ok(
            serde_json::json!({"kind": "approval", "background": {"count": 1, "types": []}}),
            State::Blocked
        )
        .is_err()
    );
    assert!(serde_json::from_value::<WaitIn>(serde_json::json!({"kind": "nap"})).is_err());
    assert!(
        serde_json::from_value::<WaitIn>(serde_json::json!({"kind": "input", "extra": 1})).is_err()
    );
    let w = ok(
        serde_json::json!({"kind": "approval", "detail": format!("hunter2 {}\u{7}", "x".repeat(500))}),
        State::Blocked,
    )
    .unwrap();
    let d = w.detail.unwrap();
    assert!(d.len() <= MAX_DETAIL && !d.contains("hunter2") && !d.contains('\u{7}'));
    assert_eq!(
        (w.source, w.confidence),
        (Source::Reported, Confidence::Medium)
    );
    let types: Vec<String> = (0..20)
        .map(|i| format!("t{i}{}", "y".repeat(100)))
        .collect();
    let w = ok(
        serde_json::json!({"kind": "background", "background": {"count": 4_000_000_000u32, "types": types}}),
        State::Idle,
    )
    .unwrap();
    let b = w.background.unwrap();
    assert_eq!((b.count, b.types.len()), (MAX_COUNT, MAX_TYPES));
    assert!(b.types.iter().all(|t| t.len() <= MAX_TYPE_LEN));
}

#[test]
fn names() {
    assert!(valid_name("rev-1_a"));
    assert!(!valid_name("1a") && !valid_name("A") && !valid_name(""));
}

#[test]
fn a_failure_is_reported_with_its_error_and_is_validated() {
    let ok = |v: serde_json::Value, st| {
        serde_json::from_value::<WaitIn>(v)
            .unwrap()
            .into_wait(st, |s| s.replace("hunter2", "***"))
    };
    let w = ok(
        serde_json::json!({"kind": "error", "detail": format!("hunter2 {}", "e".repeat(400))}),
        State::Failed,
    )
    .unwrap();
    let d = w.detail.unwrap();
    assert!(d.len() <= MAX_DETAIL && !d.contains("hunter2"));
    // An error goes only with failed, and failed takes no other kind.
    assert!(ok(serde_json::json!({"kind": "error"}), State::Idle).is_err());
    assert!(ok(serde_json::json!({"kind": "error"}), State::Blocked).is_err());
    assert!(ok(serde_json::json!({"kind": "approval"}), State::Failed).is_err());
    // The state names itself on the wire and is read back.
    assert_eq!(State::Failed.to_string_lower(), "failed");
    assert_eq!(
        serde_json::from_value::<State>(serde_json::json!("failed")).unwrap(),
        State::Failed
    );
}

#[test]
fn a_non_zero_exit_fails_only_what_was_working_or_blocked() {
    for last in [State::Working, State::Blocked, State::Failed] {
        let w = exit_failure(Some(3), None, last).unwrap();
        assert_eq!(
            (w.kind, w.source, w.detail.as_deref()),
            (WaitKind::Error, Source::Observed, Some("exit 3"))
        );
    }
    for last in [State::Idle, State::Done, State::Unknown] {
        assert!(exit_failure(Some(3), None, last).is_none(), "{last:?}");
    }
    assert!(exit_failure(Some(0), None, State::Working).is_none());
    // A person's Ctrl+C (130) or a terminate (143) is not a failure; 137 (killed) is.
    for code in [129, 130, 143] {
        assert!(
            exit_failure(Some(code), None, State::Working).is_none(),
            "{code}"
        );
    }
    assert!(exit_failure(Some(137), None, State::Working).is_some());
    // A signalled child is reported with code 1 and the C library's text for the signal.
    // SIGHUP, SIGINT and SIGTERM, in this system's own words, are interrupts.
    for sig in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
        let text = crate::pty::signal_text(sig).unwrap();
        assert!(
            exit_failure(Some(1), Some(&text), State::Working).is_none(),
            "{text}"
        );
    }
    // Anything else fails, with a number only where the text states one. The strings are
    // what glibc, musl and macOS print; an unknown text is never read as an interrupt.
    for (sig, want) in [
        ("Killed", "signal Killed"),
        ("Killed: 9", "signal 9"),
        ("Bus error: 10", "signal 10"),
        ("User defined signal 1", "signal User defined signal 1"),
        ("User defined signal 2", "signal User defined signal 2"),
        ("User defined signal 1: 30", "signal 30"),
        ("Real-time signal 1", "signal Real-time signal 1"),
        ("Real-time signal 2", "signal Real-time signal 2"),
        ("Signal 7", "signal 7"),
        ("Segmentation fault", "signal Segmentation fault"),
        ("", "signal"),
    ] {
        let w = exit_failure(Some(1), Some(sig), State::Working).unwrap();
        assert_eq!(w.detail.as_deref(), Some(want), "{sig}");
    }
    assert!(exit_failure(Some(1), Some("Killed"), State::Idle).is_none());
    assert!(exit_failure(None, None, State::Working).is_none());
}

#[test]
fn a_failure_outlives_the_ttl_up_to_the_ceiling_and_never_after_set_aside() {
    let now = Instant::now();
    let ago = |secs| now - Duration::from_secs(secs);
    let lim = limits(120);
    let mut r = report(State::Failed, Some(WaitKind::Error), ago(600));
    assert!(r.is_fresh(now, lim), "failed holds past the ttl");
    assert_eq!(
        resolve_at(Some(&r), State::Idle, false, lim, now),
        (State::Failed, Source::Reported)
    );
    assert!(!report(State::Failed, None, ago(901)).is_fresh(now, lim));
    // Cleared (a new prompt): the screen decides, and it does not come back.
    r.set_aside = true;
    assert_eq!(
        resolve_at(Some(&r), State::Idle, false, lim, now),
        (State::Idle, Source::Observed)
    );
    // Unlike a failure, a plain idle report still ends at the ttl.
    assert!(!report(State::Idle, None, ago(600)).is_fresh(now, lim));
}
