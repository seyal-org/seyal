use super::*;

/// A fake browser on the other end of the pipes: answers each call with an empty result and
/// hands the requests to the test.
fn fake_browser() -> (Arc<Cdp>, std::sync::mpsc::Receiver<Value>) {
    use std::{fs::File, io::Read, os::fd::OwnedFd};
    let (to_fake, we_write) = std::io::pipe().unwrap();
    let (we_read, fake_writes) = std::io::pipe().unwrap();
    let cdp = Cdp::start(
        File::from(OwnedFd::from(we_read)),
        File::from(OwnedFd::from(we_write)),
        Box::new(|_, _, _| {}),
    )
    .unwrap();
    let (seen_tx, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Write;
        let (mut from_us, mut to_us) = (to_fake, fake_writes);
        let mut buf = Vec::new();
        let mut b = [0u8; 1];
        while from_us.read(&mut b).is_ok_and(|n| n == 1) {
            if b[0] != 0 {
                buf.push(b[0]);
                continue;
            }
            let m: Value = serde_json::from_slice(&buf).unwrap();
            buf.clear();
            let reply = json!({"id": m["id"], "result": {}});
            let _ = to_us.write_all(&[serde_json::to_vec(&reply).unwrap(), vec![0]].concat());
            let _ = seen_tx.send(m);
        }
    });
    (cdp, seen)
}

/// What the scripted page does with one call.
enum Answer {
    After(u64, Value),
    Never,
    Crash,
    Hangup,
}

/// A browser whose other end answers each call as `script` says.
fn scripted(script: impl Fn(&Value) -> Answer + Send + 'static) -> Browser {
    use std::{fs::File, io::Read, os::fd::OwnedFd};
    let (to_fake, we_write) = std::io::pipe().unwrap();
    let (we_read, mut fake_writes) = std::io::pipe().unwrap();
    let shared = Arc::new(Shared::new("b1", None, Arc::new(|_, _| {})).unwrap());
    let _ = shared.page_session.set("s".into());
    let events = shared.clone();
    let cdp = Cdp::start(
        File::from(OwnedFd::from(we_read)),
        File::from(OwnedFd::from(we_write)),
        Box::new(move |m, sess, p| events.on_event(m, sess, p)),
    )
    .unwrap();
    std::thread::spawn(move || {
        use std::io::Write;
        let mut from_us = to_fake;
        let mut buf = Vec::new();
        let mut b = [0u8; 1];
        while from_us.read(&mut b).is_ok_and(|n| n == 1) {
            if b[0] != 0 {
                buf.push(b[0]);
                continue;
            }
            let m: Value = serde_json::from_slice(&buf).unwrap();
            buf.clear();
            let message = match script(&m) {
                Answer::After(ms, result) => {
                    std::thread::sleep(Duration::from_millis(ms));
                    json!({"id": m["id"], "result": result})
                }
                Answer::Never => continue,
                Answer::Crash => json!({"method": "Inspector.targetCrashed", "sessionId": "s"}),
                Answer::Hangup => return,
            };
            let _ =
                fake_writes.write_all(&[serde_json::to_vec(&message).unwrap(), vec![0]].concat());
        }
    });
    Browser {
        id: "b1".into(),
        headed: false,
        sandbox: Default::default(),
        exe: "browser".into(),
        shared,
        cdp,
        session: "s".into(),
        child: Mutex::new(None),
        profile: std::env::temp_dir().join("seyal-browser-no-such-profile"),
        shots: std::env::temp_dir().join("seyal-browser-no-such-shots"),
        stderr: Default::default(),
        refs: Mutex::default(),
        schemes: vec!["https".into()],
        busy: Mutex::default(),
        exit_reported: AtomicBool::new(false),
    }
}

fn navigate_timed(browser: &Browser, timeout: Duration) -> (Res<Value>, Duration) {
    let started = Instant::now();
    let out = browser.navigate("https://example.test/", timeout);
    (out, started.elapsed())
}

fn evaluates(m: &Value, expression: &str) -> bool {
    m["method"] == "Runtime.evaluate" && m["params"]["expression"] == expression
}

#[test]
fn a_navigation_ends_within_the_callers_timeout() {
    let browser = scripted(|m| match m["method"].as_str() {
        Some("Page.navigate") => Answer::After(400, json!({})),
        _ => Answer::Never,
    });
    let (out, took) = navigate_timed(&browser, Duration::from_secs(1));
    assert_eq!(out.unwrap_err().0, "timeout");
    assert!(took < Duration::from_millis(1800), "{took:?}");
}

#[test]
fn settling_after_a_navigation_stays_within_the_callers_timeout() {
    let browser = scripted(|m| {
        if evaluates(m, "document.readyState") {
            Answer::After(0, json!({"result": {"value": "complete"}}))
        } else if m["method"] == "Page.navigate" {
            Answer::After(0, json!({}))
        } else {
            Answer::Never
        }
    });
    let (out, took) = navigate_timed(&browser, Duration::from_secs(1));
    assert!(out.is_ok(), "{out:?}");
    assert!(took < Duration::from_millis(2000), "{took:?}");
}

#[test]
fn a_crashed_page_ends_the_wait_at_once() {
    let browser = scripted(|m| match m["method"].as_str() {
        Some("Page.navigate") => Answer::After(0, json!({})),
        _ => Answer::Crash,
    });
    let (out, took) = navigate_timed(&browser, Duration::from_secs(30));
    let (code, message) = out.unwrap_err();
    assert_eq!(code, "browser_failed");
    assert!(message.contains("crashed"), "{message}");
    assert!(took < Duration::from_secs(2), "{took:?}");
}

#[test]
fn a_closed_browser_ends_the_wait_at_once() {
    let browser = scripted(|m| match m["method"].as_str() {
        Some("Page.navigate") => Answer::After(0, json!({})),
        _ => Answer::Hangup,
    });
    let (out, took) = navigate_timed(&browser, Duration::from_secs(5));
    let (code, message) = out.unwrap_err();
    assert_eq!(code, "browser_failed", "{message}");
    assert!(took < Duration::from_secs(2), "{took:?}");
}

fn complete() -> Answer {
    Answer::After(0, json!({"result": {"value": "complete"}}))
}

fn place(url: &str) -> Answer {
    Answer::After(0, json!({"result": {"value": [url, "Title"]}}))
}

#[test]
fn a_short_timeout_still_waits_for_the_server_to_answer() {
    let browser = scripted(|m| match m["method"].as_str() {
        Some("Page.navigate") => Answer::After(1500, json!({})),
        _ if evaluates(m, "document.readyState") => complete(),
        _ => place("https://example.test/"),
    });
    let (out, _) = navigate_timed(&browser, Duration::from_secs(1));
    assert!(out.is_ok(), "{out:?}");
}

#[test]
fn a_reported_timeout_stops_the_load() {
    let (tx, rx) = std::sync::mpsc::channel();
    let browser = scripted(move |m| {
        let _ = tx.send(m["method"].as_str().unwrap_or("").to_owned());
        match m["method"].as_str() {
            Some("Page.navigate") => Answer::After(0, json!({})),
            _ => Answer::Never,
        }
    });
    let (out, _) = navigate_timed(&browser, Duration::from_millis(300));
    assert_eq!(out.unwrap_err().0, "timeout");
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut seen = Vec::new();
    while !seen.iter().any(|m| m == "Page.stopLoading") && Instant::now() < deadline {
        seen.extend(rx.recv_timeout(Duration::from_millis(100)).ok());
    }
    assert!(seen.iter().any(|m| m == "Page.stopLoading"), "{seen:?}");
}

#[test]
fn a_busy_page_is_listed_where_it_was_last_seen_and_marked() {
    let asked = std::sync::atomic::AtomicU64::new(0);
    let browser = scripted(move |_| match asked.fetch_add(1, Ordering::SeqCst) {
        0 => place("https://example.test/"),
        _ => Answer::Never,
    });
    let first = browser.info();
    assert_eq!(first["url"], "https://example.test/");
    assert_eq!(first["responding"], true);
    let second = browser.info();
    assert_eq!(second["url"], "https://example.test/");
    assert_eq!(second["title"], "Title");
    assert_eq!(second["responding"], false);
}

#[test]
fn the_exit_is_reported_at_once_and_later_asks_are_paced() {
    let browser = scripted(|_| Answer::Never);
    browser.cdp.close("closed");
    let wait = Duration::from_millis(600);
    let started = Instant::now();
    browser.events(0, wait, &[]);
    assert!(started.elapsed() < Duration::from_millis(300));
    let started = Instant::now();
    browser.events(0, wait, &[]);
    assert!(started.elapsed() >= wait, "{:?}", started.elapsed());
}

#[test]
fn a_pick_in_a_browser_that_closed_says_so() {
    let browser = scripted(|_| Answer::After(0, json!({})));
    let err = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            browser.cdp.close("closed");
        });
        browser.pick(None, Duration::from_secs(5)).unwrap_err()
    });
    assert_eq!(err.0, "browser_closed", "{}", err.1);
}

#[test]
fn a_page_is_told_to_refuse_every_download() {
    // BRW-04
    let (cdp, seen) = fake_browser();
    deny_downloads(&cdp);
    let m = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(m["method"], "Browser.setDownloadBehavior");
    assert_eq!(m["params"]["behavior"], "deny");
}

/// `browser.snapshot` may be taken again at will because it never takes a ref back.
#[test]
fn a_full_set_of_refs_keeps_every_ref_it_gave() {
    let mut refs = Refs::default();
    let given: Vec<_> = (0..3).map(|n| refs.name(n, 3).unwrap()).collect();
    assert_eq!(refs.name(9, 3), None, "a new element gets none");
    for (n, r) in given.iter().enumerate() {
        assert_eq!(refs.name(n as i64, 3).as_ref(), Some(r));
        assert_eq!(refs.by_ref.get(r), Some(&(n as i64)));
    }
    // Only a new document forgets them, and it never reuses a name.
    refs.enter(1);
    assert!(refs.by_ref.is_empty());
    assert!(!given.contains(&refs.name(9, 3).unwrap()));
}

#[test]
fn the_bucket_lets_a_burst_through_then_holds_back_and_reports() {
    // BRW-01
    let t0 = Instant::now();
    let mut b = Bucket::new(t0);
    let out = (0..1000).filter(|_| b.take(t0).is_some()).count();
    assert_eq!(out, BURST as usize);
    // Two seconds later, tokens are back and the held-back count is handed over once.
    let later = t0 + Duration::from_secs(2);
    assert_eq!(b.take(later), Some(1000 - BURST as u64));
    assert_eq!(b.take(later), Some(0));
}

#[test]
fn a_flooding_page_cannot_flood_the_event_log() {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = seen.clone();
    let shared = Shared::new(
        "b1",
        None,
        Arc::new(move |kind: &str, _| sink.locked().push(kind.to_string())),
    )
    .unwrap();
    for _ in 0..5000 {
        shared.record("console_error", json!({"text": "x", "untrusted": true}));
    }
    std::thread::sleep(Duration::from_millis(200));
    let n = seen.locked().len();
    assert!(n <= BURST as usize + 5, "{n} events published");
    // The browser's own feed still holds the newest ones.
    assert_eq!(shared.feed.seq(), 5000);
}

#[test]
fn page_controlled_urls_carry_the_untrusted_label() {
    // BRW-05
    let shared = Shared::new("b1", None, Arc::new(|_, _| {})).unwrap();
    let _ = shared.page_session.set("s".into());
    shared.on_event(
        "Page.frameNavigated",
        Some("s"),
        &json!({"frame": {"url": "https://evil.example/"}}),
    );
    shared.on_event(
        "Network.responseReceived",
        Some("s"),
        &json!({"response": {"status": 500, "url": "https://evil.example/x"}}),
    );
    let (items, _, _) = shared.feed.since(0, Duration::ZERO, &[], || true);
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|i| i["untrusted"] == true), "{items:?}");
}

#[test]
fn a_renderer_crash_is_recorded_from_the_event_chromium_sends() {
    // BRW: Chromium emits `Inspector.targetCrashed`, not `Target.targetCrashed`.
    let shared = Shared::new("b1", None, Arc::new(|_, _| {})).unwrap();
    let _ = shared.page_session.set("s".into());
    shared.on_event("Inspector.targetCrashed", Some("s"), &json!({}));
    let (items, _, _) = shared
        .feed
        .since(0, Duration::ZERO, &["crashed".into()], || true);
    assert_eq!(items.len(), 1, "a crash must be recorded");
    assert_eq!(items[0]["reason"], "renderer crashed");
    // The old (non-existent) event name records nothing.
    shared.on_event("Target.targetCrashed", Some("s"), &json!({}));
    let (again, _, _) = shared
        .feed
        .since(0, Duration::ZERO, &["crashed".into()], || true);
    assert_eq!(again.len(), 1, "the wrong event name must not fire");
}

#[test]
fn a_pick_is_labelled_untrusted_even_when_it_is_not_an_object() {
    // BRW-03/05
    let shared = Shared::new("b1", None, Arc::new(|_, _| {})).unwrap();
    let _ = shared.page_session.set("s".into());
    shared.on_event(
        "Runtime.bindingCalled",
        Some("s"),
        &json!({"name": PICK_BINDING, "payload": "\"plain\""}),
    );
    let (items, _, _) = shared
        .feed
        .since(0, Duration::ZERO, &["pick".into()], || true);
    assert_eq!(items[0]["untrusted"], true);
}

#[test]
fn navigate_honors_a_timeout_above_the_general_call_timeout() {
    // BRW finding 2: a caller asking for 30 s must not be cut to the 15 s general timeout,
    // and a very large request is bounded to NAV_MAX.
    assert_eq!(nav_budget(Duration::from_secs(30)), Duration::from_secs(30));
    assert!(nav_budget(Duration::from_secs(30)) > CALL);
    assert_eq!(nav_budget(Duration::from_secs(600)), NAV_MAX);
}

#[test]
fn the_picker_ignores_events_the_page_made_up() {
    // BRW-03: the script checks isTrusted on the events that choose or cancel.
    let js = include_str!("../pick.js");
    assert!(js.matches("isTrusted").count() >= 3);
}
