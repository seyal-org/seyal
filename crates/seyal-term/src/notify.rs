//! System notifications for agents that need you or have finished, raised by the service so
//! they keep arriving with no window open.

use std::{collections::HashMap, sync::Arc, time::Duration};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

use super::windows::Windows;

/// A new blocked, done or failed state, unless the user is already looking at that agent.
pub(crate) fn should_notify(previous: Option<&str>, next: &str, watched: bool) -> bool {
    !watched && previous != Some(next) && matches!(next, "blocked" | "done" | "failed")
}

/// Where a notification goes: the system, or a test.
pub(crate) type Sink = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// The system notification centre.
pub(crate) fn system() -> Sink {
    Arc::new(show)
}

/// Starts the notifier thread: follows `agent.state` events of `rt` for as long as it runs.
pub(crate) fn start(rt: Arc<Runtime>, windows: Arc<Windows>, sink: Sink) {
    if let Err(error) = std::thread::Builder::new()
        .name("notifier".into())
        .spawn(move || {
            let mut states: HashMap<String, String> = HashMap::new();
            for agent in rt
                .call("agent.list", json!({}))
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
            {
                if let (Some(name), Some(state)) =
                    (agent["agent"].as_str(), agent["state"].as_str())
                {
                    states.insert(name.to_owned(), state.to_owned());
                }
            }
            // Start after what already happened: old events are not news.
            let mut after = rt.last_seq();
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
                    if e["kind"] != "agent.state" {
                        continue;
                    }
                    let Some(name) = e["data"]["agent"].as_str().map(str::to_owned) else {
                        continue;
                    };
                    let agent = rt
                        .call("agent.get", json!({"agent": name}))
                        .unwrap_or(Value::Null);
                    let state = agent["state"]
                        .as_str()
                        .or(e["data"]["state"].as_str())
                        .unwrap_or("unknown")
                        .to_owned();
                    let source = agent["source"].as_str().unwrap_or("unknown");
                    let previous = states.insert(name.clone(), state.clone());
                    let watched = windows.watching(agent["session"].as_str());
                    if !quiet && should_notify(previous.as_deref(), &state, watched) {
                        sink(
                            &format!("Agent {name}"),
                            &crate::app::agent_ui::notification_body(
                                &state,
                                source,
                                &agent["wait"],
                            ),
                        );
                    }
                }
            }
        })
    {
        eprintln!("notifications unavailable: {error}");
    }
}

/// Whether `ui.toasts` is `off`: the one rule both the service and the window obey.
fn toasts_off(rt: &Arc<Runtime>) -> bool {
    rt.call("settings.get", json!({"key": "ui.toasts"}))
        .is_ok_and(|v| v["value"] == "off")
}

/// Shows a notification and waits (briefly) for it to be handed over, for a window that is about
/// to exit and would otherwise take the notifying thread with it.
pub(crate) fn show_now(title: &str, body: &str) {
    let (done, wait) = std::sync::mpsc::channel();
    let (title, body) = (title.to_owned(), body.to_owned());
    std::thread::spawn(move || {
        deliver(&title, &body);
        let _ = done.send(());
    });
    let _ = wait.recv_timeout(Duration::from_millis(1500));
}

fn show(title: &str, body: &str) {
    let (title, body) = (title.to_owned(), body.to_owned());
    std::thread::spawn(move || deliver(&title, &body));
}

fn deliver(title: &str, body: &str) {
    {
        let shown = notify_rust::Notification::new()
            .summary(title)
            .body(body)
            .show();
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
    fn notifications_only_fire_for_new_blocked_or_done_states_nobody_is_watching() {
        assert!(should_notify(Some("working"), "blocked", false));
        assert!(should_notify(None, "done", false));
        assert!(!should_notify(Some("blocked"), "blocked", false));
        assert!(!should_notify(Some("working"), "done", true));
        assert!(!should_notify(Some("idle"), "working", false));
    }

    #[test]
    fn the_service_notifies_without_a_window_and_stays_quiet_for_a_watched_agent() {
        use std::sync::Mutex;
        let rt = Runtime::new();
        let windows = Arc::new(Windows::default());
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = seen.clone();
        start(
            rt.clone(),
            windows.clone(),
            Arc::new(move |t, b| {
                log.lock().unwrap().push(format!("{t}|{b}"));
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
        // No window is open: a blocked agent raises a notification.
        report("working");
        report("blocked");
        assert!(wait_for(1), "no notification without a window");
        assert!(seen.lock().unwrap()[0].starts_with("Agent bot|State: blocked"));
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

    #[test]
    fn applescript_text_cannot_break_out_of_its_literal() {
        let t = applescript_text("a\"b\\c\nd; do shell script \"x\"");
        assert!(!t.contains('"') && !t.contains('\\') && !t.contains('\n'));
    }
}
