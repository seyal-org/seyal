//! System notifications for agent news, raised by the service so they keep arriving with no
//! window open. They follow Core's `alert.new` events, the one path agent news takes: Core has
//! already applied mute, sub-agent, focus and repeat rules, so this only honours
//! the selected channel, the macOS fallback for urgent in-app alerts when nobody can show
//! them, `notify.delay_ms` (dropped if the alert was seen meanwhile) and the alert's sound.

use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

use super::windows::Windows;

/// Where a notification goes: the system, or a test. Arguments: title, body, sound name.
pub(crate) type Sink = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

/// The system notification centre.
pub(crate) fn system() -> Sink {
    Arc::new(show)
}

/// What a system notification says for an alert (title, body, sound): Core's own words, made safe
/// to show.
pub(crate) fn alert_note(alert: &Value) -> (String, String, String) {
    let clean = |key: &str, max: usize| {
        crate::app::text_safe::clean(alert[key].as_str().unwrap_or(""))
            .chars()
            .take(max)
            .collect::<String>()
    };
    let mut title = clean("title", 80);
    let body = if alert["reason"].is_string() {
        let agent = clean("agent", 80);
        if !agent.is_empty() {
            title = format!("{title} · {agent}").chars().take(80).collect();
        }
        clean("reason", 200)
    } else {
        clean("line", 200)
    };
    (title, body, clean("sound", 40))
}

/// Shows the system notification for `alert` now (a window with its own runtime has no service
/// to do it).
pub(crate) fn show_alert(alert: &Value) {
    let (title, body, sound) = alert_note(alert);
    show(&title, &body, &sound);
}

/// Starts the notifier thread: follows `alert.new` events of `rt` for as long as it runs.
pub(crate) fn start(rt: Arc<Runtime>, windows: Arc<Windows>, sink: Sink) {
    // Take the cursor at installation, so an alert that arrives before the new thread starts
    // is still new to this service.
    let mut after = rt.last_seq();
    if let Err(error) = std::thread::Builder::new()
        .name("notifier".into())
        .spawn(move || {
            loop {
                // An agent's state is worked out when asked for (reported versus seen on its
                // screen), and the change is announced then: asking is what keeps it moving.
                let _ = rt.call("agent.list", json!({}));
                let batch = rt
                    .call(
                        "events.poll",
                        json!({"after": after, "timeout_ms": 1000, "limit": 128}),
                    )
                    .unwrap_or(Value::Null);
                let Some(events) = batch.as_array() else {
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                };
                // Read once per poll, not per event: `ui.toasts = off` means nothing interrupts.
                let quiet = !events.is_empty() && toasts_off(&rt);
                for e in events {
                    after = after.max(e["seq"].as_u64().unwrap_or(0));
                    if e["kind"] != "alert.new" || quiet {
                        continue;
                    }
                    let alert = &e["data"];
                    if alert["channel"] == "system" {
                        if !windows.watching(alert["target"]["session"].as_str()) {
                            deliver_after_delay(&rt, &sink, alert, || true);
                        }
                    } else if super::service::has_notification_fallback(alert)
                        && !windows.has_attached()
                        && let Some(seq) = e["seq"].as_u64()
                    {
                        let (runtime, windows) = (rt.clone(), windows.clone());
                        deliver_after_delay(&rt, &sink, alert, move || {
                            !toasts_off(&runtime) && windows.claim_desktop_alert(seq)
                        });
                    }
                }
            }
        })
    {
        eprintln!("notifications unavailable: {error}");
    }
}

/// Sends the notification for `alert` once its delay has passed, unless the alert was seen in the
/// meantime (Core marks an alert read when a window looks at its tab).
fn deliver_after_delay(
    rt: &Arc<Runtime>,
    sink: &Sink,
    alert: &Value,
    claim: impl FnOnce() -> bool + Send + 'static,
) {
    let (title, body, sound) = alert_note(alert);
    let delay = alert["delay_ms"].as_u64().unwrap_or(0).min(30_000);
    if delay == 0 {
        if claim() {
            sink(&title, &body, &sound);
        }
        return;
    }
    let (rt, sink) = (rt.clone(), sink.clone());
    let id = alert["id"].as_str().unwrap_or("").to_owned();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(delay));
        let unread = rt
            .call("alert.list", json!({"unread": true, "limit": 100}))
            .ok()
            .is_some_and(|v| {
                v["alerts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|a| a["id"] == id.as_str())
            });
        if unread && claim() {
            sink(&title, &body, &sound);
        }
    });
}

/// Whether `ui.toasts` is `off`: the one rule both the service and the window obey.
fn toasts_off(rt: &Arc<Runtime>) -> bool {
    rt.call("settings.get", json!({"key": "ui.toasts"}))
        .is_ok_and(|v| v["value"] == "off")
}

fn show(title: &str, body: &str, sound: &str) {
    let (title, body, sound) = (title.to_owned(), body.to_owned(), sound.to_owned());
    std::thread::spawn(move || deliver(&title, &body, &sound));
}

fn deliver(title: &str, body: &str, sound: &str) {
    {
        let mut note = notify_rust::Notification::new();
        note.summary(title).body(body);
        if !sound.is_empty() {
            note.sound_name(sound);
        }
        let shown = note.show();
        if shown.is_err() && cfg!(target_os = "macos") {
            let script = format!(
                "display notification \"{}\" with title \"{}\"",
                applescript_text(body),
                applescript_text(title)
            );
            let _ = std::process::Command::new("osascript")
                .args(["-e", &script])
                .stdin(std::process::Stdio::null())
                .status();
        }
    }
}

/// Text safe inside an AppleScript string literal: no quotes, backslashes or control characters.
fn applescript_text(text: &str) -> String {
    crate::app::text_safe::clean(text)
        .chars()
        .map(|c| if matches!(c, '"' | '\\') { ' ' } else { c })
        .take(200)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alert_becomes_core_s_words_made_safe_with_its_sound() {
        let (t, b, s) = alert_note(&json!({
            "title": "An agent finished", "line": "bot\u{1b}[2J finished", "sound": "chime"}));
        assert_eq!((t.as_str(), s.as_str()), ("An agent finished", "chime"));
        assert!(!b.contains('\u{1b}'));
    }

    #[test]
    fn system_alerts_keep_the_reason_when_the_summary_is_shorter() {
        let reason = format!(
            "You’ve hit your usage limit. {} try again at 9:30 PM.",
            "x".repeat(120)
        );
        let (title, body, _) = alert_note(&json!({
            "title": "An agent failed",
            "agent": format!("receiver\u{1b}{}", "x".repeat(100)),
            "line": "agent failed",
            "reason": reason
        }));
        assert!(title.starts_with("An agent failed · receiver"));
        assert_eq!(title.chars().count(), 80);
        assert!(!title.chars().any(char::is_control));
        assert_eq!(body, reason);
    }

    #[test]
    fn the_service_sends_system_alerts_except_for_a_watched_agent_or_when_quiet() {
        use std::sync::Mutex;
        let rt = Runtime::new();
        let windows = Arc::new(Windows::default());
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = seen.clone();
        start(
            rt.clone(),
            windows.clone(),
            Arc::new(move |t, b, s| {
                log.lock().unwrap().push(format!("{t}|{b}|{s}"));
            }),
        );
        let agent = rt
            .call(
                "agent.start",
                json!({"name":"bot","kind":"shell","argv":["/bin/sh","-i"]}),
            )
            .unwrap();
        let session = agent["session"].as_str().unwrap().to_owned();
        let wait_for = |n: usize| {
            let end = std::time::Instant::now() + Duration::from_secs(5);
            while std::time::Instant::now() < end {
                if seen.lock().unwrap().len() >= n {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        let report = |state: &str| {
            rt.call("agent.report", json!({"agent":"bot","state":state}))
                .unwrap();
            // The notifier looks at agent states about once a second.
            std::thread::sleep(Duration::from_millis(1300));
        };
        // With the system channel and no window open, a blocked agent raises a notification.
        rt.call(
            "settings.set",
            json!({"key":"notify.channel","value":"system"}),
        )
        .unwrap();
        report("working");
        report("blocked");
        assert!(wait_for(1), "no notification without a window");
        assert!(seen.lock().unwrap()[0].starts_with("Needs your decision|bot needs you|"));
        // A focused window showing that agent's terminal: nothing is raised.
        windows.report("w", "/tmp/w".into(), true, Some(session.clone()), None);
        report("working");
        report("done");
        assert_eq!(seen.lock().unwrap().len(), 1, "watched agent");
        // The same window focused on something else: the next change notifies again.
        windows.report("w", "/tmp/w".into(), true, Some("other".into()), None);
        report("working");
        report("blocked");
        assert!(wait_for(2), "unwatched agent");
        // With ui.toasts off nothing interrupts, the system notification included.
        rt.call("settings.set", json!({"key":"ui.toasts","value":"off"}))
            .unwrap();
        report("working");
        report("blocked");
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(seen.lock().unwrap().len(), 2, "quiet with toasts off");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_default_service_routes_urgent_alerts_to_the_desktop_only_without_a_window() {
        use std::sync::mpsc::{self, RecvTimeoutError};

        let rt = Runtime::new();
        let windows = super::super::windows::install(&rt).unwrap();
        let test_windows = windows.clone();
        let (tx, rx) = mpsc::channel();
        start(
            rt.clone(),
            windows,
            Arc::new(move |title, body, _| {
                let _ = tx.send((title.to_owned(), body.to_owned()));
            }),
        );
        let call = |action, params| rt.call(action, params).unwrap();
        assert_eq!(call("alert.config", json!({}))["channel"], "in_app");
        let request = |title| {
            call("request.create", json!({"kind":"approve","title":title}));
        };
        let note = || rx.recv_timeout(Duration::from_secs(8)).unwrap();

        let after = rt.last_seq();
        request("Approval while closed");
        assert_eq!(note().1, "Approval while closed");
        let events = rt.events_after(after, Duration::ZERO);
        let approval = events
            .iter()
            .find(|event| event.kind == "alert.new")
            .unwrap();
        let request_event = events
            .iter()
            .find(|event| event.kind == "request.created")
            .unwrap();
        let claim = |seqs| {
            call(
                super::super::service::ALERT_CLAIM_ACTION,
                json!({"seqs": seqs}),
            )
        };
        let reply = claim([approval.seq, request_event.seq]);
        assert_eq!(reply["desktop_attempted"], json!([approval.seq]));

        let agent = call(
            "agent.start",
            json!({"name":"closed-window","kind":"shell","argv":["/bin/sh","-c","sleep 30"]}),
        );
        let session = agent["session"].as_str().unwrap();
        let report = |state, wait| {
            call(
                "agent.report",
                json!({"agent":"closed-window","state":state,"wait":wait}),
            );
            call("agent.get", json!({"agent":"closed-window"}));
        };
        report("blocked", json!({"kind":"input"}));
        assert_eq!(note().1, "closed-window needs you");
        report("failed", json!({"kind":"error"}));
        assert_eq!(note().1, "closed-window failed");

        // This test covers alert routing. The production window.report action separately checks
        // the socket's channel handshake, so set the state directly instead of using a listener
        // that cannot answer that handshake.
        test_windows.report(
            "test-window",
            std::path::PathBuf::from("/unused"),
            true,
            Some(session.to_owned()),
            None,
        );
        request("Approval while focused");
        test_windows.report(
            "test-window",
            std::path::PathBuf::from("/unused"),
            false,
            Some(session.to_owned()),
            None,
        );
        request("Approval with background window");
        // A subsequent explicit system alert proves that the notifier drained the earlier alerts.
        call(
            "settings.set",
            json!({"key":"notify.channel","value":"system"}),
        );
        request("Explicit system alert");
        assert_eq!(note().1, "Explicit system alert");
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));

        let alerts = call("alert.list", json!({"unread":true}));
        for expected in [
            "Approval while closed",
            "closed-window needs you",
            "closed-window failed",
        ] {
            assert!(
                alerts["alerts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|alert| alert["line"] == expected),
                "reopening keeps {expected} in the inbox: {alerts}"
            );
        }
        call("window.detach", json!({"id":"test-window"}));
        call(
            "settings.set",
            json!({"key":"notify.channel","value":"in_app"}),
        );
        call("settings.set", json!({"key":"ui.toasts","value":"off"}));
        request("Toasts disabled");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(300)),
            Err(RecvTimeoutError::Timeout)
        );
        call(
            "settings.set",
            json!({"key":"notify.channel","value":"off"}),
        );
        request("Channel disabled");
        assert!(
            !call("alert.list", json!({"unread":true}))["alerts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|alert| alert["line"] == "Channel disabled")
        );
        call(
            "agent.close",
            json!({"agent":"closed-window","confirm":true}),
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_window_that_reopens_during_the_delay_claims_the_alert_before_desktop_dispatch() {
        let rt = Runtime::new();
        let windows = super::super::windows::install(&rt).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let sink: Sink = Arc::new(move |_, _, _| tx.send(()).unwrap());
        let call = |action, params| rt.call(action, params).unwrap();
        call("settings.set", json!({"key":"notify.delay_ms","value":500}));
        let after = rt.last_seq();
        call(
            "request.create",
            json!({"kind":"approve","title":"Delayed approval"}),
        );
        let events = rt.events_after(after, Duration::ZERO);
        let alert = events
            .iter()
            .find(|event| event.kind == "alert.new")
            .unwrap();
        let seq = alert.seq;
        let (decided, decision) = std::sync::mpsc::channel();
        deliver_after_delay(&rt, &sink, &alert.data, move || {
            let send = windows.claim_desktop_alert(seq);
            decided.send(send).unwrap();
            send
        });
        let result = call(
            super::super::service::ALERT_CLAIM_ACTION,
            json!({"seqs": [seq]}),
        );
        assert_eq!(result["desktop_attempted"], json!([]));
        assert!(!decision.recv_timeout(Duration::from_secs(5)).unwrap());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn applescript_text_cannot_break_out_of_its_literal() {
        let t = applescript_text("a\"b\\c\nd; do shell script \"x\"");
        assert!(!t.contains('"') && !t.contains('\\') && !t.contains('\n'));
    }
}
