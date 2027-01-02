//! System notifications for agent news, raised by the service so they keep arriving with no
//! window open. They follow Core's `alert.new` events, the one path agent news takes: Core has
//! already applied mute, sub-agent, focus and repeat rules, so this only honours
//! the selected channel, the macOS fallback for urgent in-app alerts when nobody can show
//! them, `notify.delay_ms` (dropped if the alert was seen meanwhile) and the alert's sound.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

#[path = "notify/click.rs"]
mod click;
#[path = "notify/handoff.rs"]
pub(crate) mod handoff;
#[cfg(all(target_os = "macos", feature = "embedded"))]
#[path = "notify/mac.rs"]
mod mac;
#[path = "notify/plan.rs"]
mod plan;

use super::windows::Windows;

/// Where a notification goes: the system, or a test. Arguments: title, body, sound name.
pub(crate) type Sink = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

/// What runs when a notification could not be shown the clickable way.
pub(crate) type Fallback = Box<dyn FnOnce() + Send>;

/// A notification centre that can be clicked and withdrawn (macOS, in a signed bundle). Without
/// one, or when it says no, notifications go out the old way and a click only brings Seyal
/// forward.
pub(crate) trait Center: Send + Sync {
    /// Shows `note` under `id`, replacing what is shown under that id; `quiet` makes the update
    /// silent. Later, if it could not be shown (no permission, not signed, no answer), `fallback`
    /// runs once; it never runs for a notice that was shown.
    fn post(&self, id: &str, note: &plan::Note, quiet: bool, fallback: Fallback);
    /// Removes the notice shown under `id`, if any.
    fn withdraw(&self, id: &str);
    /// The id of the one notice that counts the open questions of this service session.
    fn questions_id(&self) -> String;
    /// The id of the `n`th piece of other news.
    fn news_id(&self, n: u64) -> String;
    /// Called every poll: lets the centre restart a helper that left too early.
    fn tick(&self) {}
}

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
/// to do it). `words` is `notify.show_words`; `workspace` is the agent's.
pub(crate) fn show_alert(alert: &Value, workspace: &str, words: bool) {
    let note = plan::news(alert, workspace, words);
    show(&note.title, &note.body, &note.sound);
}

/// What the notifier sends and what it remembers: one notice per open question, many as one.
struct Hub {
    rt: Arc<Runtime>,
    sink: Sink,
    center: Option<Arc<dyn Center>>,
    /// The service session's name (None: the default one).
    session: Option<String>,
    ledger: Mutex<plan::Ledger>,
    news: std::sync::atomic::AtomicU64,
}

impl Hub {
    #[cfg_attr(not(test), allow(dead_code))]
    fn new(rt: &Arc<Runtime>, sink: &Sink) -> Arc<Self> {
        Self::with_center(rt, sink, None, None)
    }

    fn with_center(
        rt: &Arc<Runtime>,
        sink: &Sink,
        center: Option<Arc<dyn Center>>,
        session: Option<String>,
    ) -> Arc<Self> {
        Arc::new(Self {
            rt: rt.clone(),
            sink: sink.clone(),
            center,
            session,
            ledger: Mutex::default(),
            news: std::sync::atomic::AtomicU64::new(0),
        })
    }

    /// Forgets the questions that were answered, wherever they were answered, and takes them off
    /// the screen: the notice goes when none is open, and counts the rest when some are.
    fn purge(&self) {
        if let Some(center) = &self.center {
            center.tick();
        }
        let open = {
            let ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
            if ledger.alerts().is_empty() {
                return;
            }
            drop(ledger);
            open_now(&self.rt)
        };
        let changed = self
            .ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .purge(&open);
        if changed {
            self.refresh();
        }
    }

    /// Makes the notice on screen match the ledger: withdrawn when no question is open, recounted
    /// (silently) when some are. Every way a question can stop being open ends here.
    fn refresh(&self) {
        let Some(center) = &self.center else {
            return;
        };
        let words = self.words();
        let note = self
            .ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .current(words);
        match note {
            None => center.withdraw(&center.questions_id()),
            Some(mut note) => {
                note.target.svc = self.session.clone();
                center.post(&center.questions_id(), &note, true, Box::new(|| {}));
            }
        }
    }

    fn words(&self) -> bool {
        words_allowed(
            self.rt
                .call("settings.get", json!({"key": "notify.show_words"}))
                .ok(),
        )
    }

    /// Shows `note`: through the clickable centre when there is one, else the old way. A
    /// question has one id, so the next one replaces it; other news has its own. If the centre
    /// cannot show it, the old way runs once, later, and never for a notice it did show.
    fn show(&self, note: &plan::Note) {
        let old = {
            let sink = self.sink.clone();
            let note = note.clone();
            move || sink(&note.title, &note.body, &note.sound)
        };
        let Some(center) = &self.center else {
            old();
            return;
        };
        let id = if note.question {
            center.questions_id()
        } else {
            center.news_id(self.news.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        };
        let mut note = note.clone();
        note.target.svc = self.session.clone();
        center.post(&id, &note, false, Box::new(old));
    }

    /// An agent that leaves `blocked` (for working, say) is done with that wait: its next one is
    /// a new question, even if no poll saw it unblocked. Its notice is taken off the screen now.
    fn saw_state(&self, event: &Value) {
        if event["kind"] == "agent.state"
            && event["data"]["state"] != "blocked"
            && let Some(agent) = event["data"]["agent"].as_str()
        {
            let forgot = self
                .ledger
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .forget_wait(agent);
            if forgot {
                self.refresh();
            }
        }
    }

    /// Sends the notification for `alert` unless it was answered meanwhile or is already on
    /// screen; with other questions open it is one notice that counts them.
    fn announce(&self, alert: &Value) {
        let open = open_now(&self.rt);
        if !open.holds(alert) {
            return;
        }
        let words = self.words();
        let workspace = workspace_of(&self.rt, alert);
        let note = if alert["kind"] == "request" {
            let mut ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
            let purged = ledger.purge(&open);
            let note = ledger.admit(alert, &workspace, words);
            drop(ledger);
            if purged && note.is_none() {
                self.refresh();
            }
            note
        } else {
            Some(plan::news(alert, &workspace, words))
        };
        if let Some(note) = note {
            self.show(&note);
        }
    }
}

/// Whether a notification may carry the words of a request: only when the setting was read and
/// is not off. A setting that cannot be read hides them.
fn words_allowed(reply: Option<Value>) -> bool {
    reply.is_some_and(|v| v["value"] != false)
}

/// The pending requests and blocked agents, as Core counts them.
fn open_now(rt: &Arc<Runtime>) -> plan::Open {
    let mut open = plan::Open::default();
    for item in rt
        .call("attention.list", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
    {
        let (list, id) = match item["type"].as_str() {
            Some("request") => (&mut open.requests, &item["id"]),
            _ => (&mut open.blocked, &item["agent"]),
        };
        if let Some(id) = id.as_str() {
            list.push(id.to_owned());
        }
    }
    open
}

/// The name of the workspace the alert's agent is in, or nothing.
fn workspace_of(rt: &Arc<Runtime>, alert: &Value) -> String {
    let Some(agent) = alert["agent"].as_str() else {
        return String::new();
    };
    let Some(id) = rt
        .call("agent.get", json!({"agent": agent}))
        .ok()
        .and_then(|a| a["workspace"].as_str().map(str::to_owned))
    else {
        return String::new();
    };
    rt.call("workspace.list", json!({}))
        .ok()
        .and_then(|list| {
            list.as_array()?
                .iter()
                .find(|w| w["id"] == id.as_str())
                .and_then(|w| w["name"].as_str().map(str::to_owned))
        })
        .unwrap_or_default()
}

/// Starts the notifier thread: follows `alert.new` events of `rt` for as long as it runs.
pub(crate) fn start(
    rt: Arc<Runtime>,
    windows: Arc<Windows>,
    sink: Sink,
    session: Option<String>,
    dir: Option<PathBuf>,
) {
    // Take the cursor at installation, so an alert that arrives before the new thread starts
    // is still new to this service.
    let mut after = rt.last_seq();
    let center = platform_center(session.as_deref(), dir);
    let hub = Hub::with_center(&rt, &sink, center, session);
    if let Err(error) = std::thread::Builder::new()
        .name("notifier".into())
        .spawn(move || {
            loop {
                // An agent's state is worked out when asked for (reported versus seen on its
                // screen), and the change is announced then: asking is what keeps it moving.
                let _ = rt.call("agent.list", json!({}));
                hub.purge();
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
                    hub.saw_state(e);
                    if e["kind"] != "alert.new" || quiet {
                        continue;
                    }
                    let alert = &e["data"];
                    if alert["channel"] == "system" {
                        if !windows.watching(alert["target"]["session"].as_str()) {
                            deliver_after_delay(&hub, alert, || true);
                        }
                    } else if super::service::has_notification_fallback(alert)
                        && !windows.has_attached()
                        && let Some(seq) = e["seq"].as_u64()
                    {
                        let (runtime, windows) = (rt.clone(), windows.clone());
                        deliver_after_delay(&hub, alert, move || {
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

/// The notification helper run (see `mac.rs`): `jobs` is the hand-over folder of a `--notify`
/// start; a click start (`click_start`) has none. Never returns.
#[cfg(all(target_os = "macos", feature = "embedded"))]
pub(crate) fn run_helper(jobs: Option<PathBuf>, click_start: bool) -> ! {
    let dirs = jobs.and_then(|dir| handoff::Dirs::new(dir).ok());
    if !click_start && dirs.is_none() {
        std::process::exit(0);
    }
    mac::run_helper(dirs)
}

/// The clickable centre of this platform, when this service can have one: a spool to the helper
/// app, which is the only process that talks to macOS about notifications.
#[cfg(all(target_os = "macos", feature = "embedded"))]
fn platform_center(session: Option<&str>, dir: Option<PathBuf>) -> Option<Arc<dyn Center>> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let helper = mac::helper_app(&exe)?;
    let dirs = handoff::Dirs::new(dir?).ok()?;
    let boot = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Some(Arc::new(handoff::Spool::new(
        dirs,
        Arc::new(mac::Launcher { helper }),
        session,
        boot,
    )))
}

#[cfg(not(all(target_os = "macos", feature = "embedded")))]
fn platform_center(_: Option<&str>, _: Option<PathBuf>) -> Option<Arc<dyn Center>> {
    None
}

/// Sends the notification for `alert` once its delay has passed, unless the alert was seen in the
/// meantime (Core marks an alert read when a window looks at its tab).
fn deliver_after_delay(
    hub: &Arc<Hub>,
    alert: &Value,
    claim: impl FnOnce() -> bool + Send + 'static,
) {
    let delay = alert["delay_ms"].as_u64().unwrap_or(0).min(30_000);
    if delay == 0 {
        if claim() {
            hub.announce(alert);
        }
        return;
    }
    let (hub, alert) = (hub.clone(), alert.clone());
    let id = alert["id"].as_str().unwrap_or("").to_owned();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(delay));
        let unread = hub
            .rt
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
            hub.announce(&alert);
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
            None,
            None,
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
        windows.report(
            "w",
            "/tmp/w".into(),
            true,
            Some(session.clone()),
            None,
            None,
        );
        report("working");
        report("done");
        assert_eq!(seen.lock().unwrap().len(), 1, "watched agent");
        // The same window focused on something else: the next change notifies again.
        windows.report("w", "/tmp/w".into(), true, Some("other".into()), None, None);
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
        let (tx, rx) = mpsc::channel();
        start(
            rt.clone(),
            windows,
            Arc::new(move |title, body, _| {
                let _ = tx.send((title.to_owned(), body.to_owned()));
            }),
            None,
            None,
        );
        let call = |action, params| {
            rt.call(action, params)
                .unwrap_or_else(|error| panic!("{action}: {error:?}"))
        };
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
        // The approval is still open: a second question makes one notification that counts both.
        report("blocked", json!({"kind":"input"}));
        assert_eq!(note().0, "2 questions need you");
        call("request.cancel", json!({"id": request_event.data["id"]}));
        report("failed", json!({"kind":"error"}));
        assert_eq!(note().1, "closed-window failed");

        let bridge = super::super::SnapshotSocket::start_private(Runtime::new()).unwrap();
        let report_window = |focused| {
            call(
                "window.report",
                json!({"id":"test-window","socket":bridge.path,"focused":focused,"session":session}),
            );
        };
        report_window(true);
        request("Approval while focused");
        report_window(false);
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
        deliver_after_delay(&Hub::new(&rt, &sink), &alert.data, move || {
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

    /// The `alert.new` payloads the runtime raised since `after`.
    fn alerts_since(rt: &Arc<Runtime>, after: u64) -> Vec<Value> {
        rt.events_after(after, Duration::ZERO)
            .iter()
            .filter(|event| event.kind == "alert.new")
            .map(|event| event.data.clone())
            .collect()
    }

    type Log = Arc<Mutex<Vec<(String, String)>>>;

    fn sent() -> (Sink, Log) {
        let seen: Log = Arc::default();
        let log = seen.clone();
        let sink: Sink = Arc::new(move |title, body, _| {
            log.lock()
                .unwrap()
                .push((title.to_owned(), body.to_owned()));
        });
        (sink, seen)
    }

    #[test]
    fn three_agents_asking_are_one_notification_and_an_answer_anywhere_removes_them() {
        let rt = Runtime::new();
        let (sink, seen) = sent();
        let hub = Hub::new(&rt, &sink);
        let ask = |agent: &str| {
            let after = rt.last_seq();
            let created = rt
                .call(
                    "request.create",
                    json!({"kind":"approve","title":format!("{agent} wants to run it"),"agent":agent}),
                )
                .unwrap();
            (
                alerts_since(&rt, after),
                created["id"].as_str().unwrap().to_owned(),
            )
        };
        let (first, id1) = ask("a1");
        hub.announce(&first[0]);
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(seen.lock().unwrap()[0].0, "Needs your decision");
        // The same question never comes twice.
        hub.announce(&first[0]);
        assert_eq!(seen.lock().unwrap().len(), 1);
        // Many become one, counting what is open.
        let (second, _) = ask("a2");
        hub.announce(&second[0]);
        let (third, id3) = ask("a3");
        hub.announce(&third[0]);
        assert_eq!(seen.lock().unwrap().last().unwrap().0, "3 agents need you");
        // An answer given anywhere (here the CLI's action) takes it out of the count.
        rt.call("request.answer", json!({"id": id1, "approve": false}))
            .unwrap();
        hub.purge();
        let (fourth, _) = ask("a4");
        hub.announce(&fourth[0]);
        assert_eq!(seen.lock().unwrap().last().unwrap().0, "3 agents need you");
        // A question answered before its notification goes out is not announced at all.
        let (fifth, id5) = ask("a5");
        rt.call("request.answer", json!({"id": id5, "approve": false}))
            .unwrap();
        let before = seen.lock().unwrap().len();
        hub.announce(&fifth[0]);
        assert_eq!(seen.lock().unwrap().len(), before);
        // After a restart the answered question may come again; the one still open does not.
        let restarted = Hub::new(&rt, &sink);
        restarted.announce(&third[0]);
        assert_eq!(
            seen.lock().unwrap().len(),
            before + 1,
            "a new service starts from what is open"
        );
        drop(id3);
    }

    /// A centre that records what it was asked and can refuse.
    #[derive(Default)]
    struct Fake {
        log: Mutex<Vec<String>>,
        refuse: bool,
    }

    impl Center for Fake {
        fn post(&self, id: &str, note: &plan::Note, quiet: bool, fallback: Fallback) {
            self.log.lock().unwrap().push(format!(
                "post {id} [{}] {}{}",
                note.title,
                note.target.agent.clone().unwrap_or_default(),
                if quiet { " quiet" } else { "" }
            ));
            if let Some(svc) = &note.target.svc {
                self.log
                    .lock()
                    .unwrap()
                    .push(format!("  for session {svc}"));
            }
            if self.refuse {
                fallback();
            }
        }
        fn withdraw(&self, id: &str) {
            self.log.lock().unwrap().push(format!("withdraw {id}"));
        }
        fn questions_id(&self) -> String {
            "seyal.default.questions".into()
        }
        fn news_id(&self, n: u64) -> String {
            format!("seyal.default.news.{n}")
        }
    }

    fn ask_request(rt: &Arc<Runtime>, agent: &str) -> (Value, String) {
        let after = rt.last_seq();
        let created = rt
            .call(
                "request.create",
                json!({"kind":"approve","title":"run it","agent":agent}),
            )
            .unwrap();
        (
            alerts_since(rt, after).remove(0),
            created["id"].as_str().unwrap().to_owned(),
        )
    }

    #[test]
    fn an_answer_anywhere_withdraws_the_notice_that_is_shown_and_the_same_question_never_comes_twice()
     {
        let rt = Runtime::new();
        let (sink, seen) = sent();
        let fake = Arc::new(Fake::default());
        let hub = Hub::with_center(&rt, &sink, Some(fake.clone()), None);
        let (one, id1) = ask_request(&rt, "a1");
        hub.announce(&one);
        hub.announce(&one);
        let (two, id2) = ask_request(&rt, "a2");
        hub.announce(&two);
        assert!(seen.lock().unwrap().is_empty(), "the centre took them");
        let log = |f: &Fake| f.log.lock().unwrap().clone();
        assert_eq!(
            log(&fake),
            [
                "post seyal.default.questions [Needs your decision] a1",
                "post seyal.default.questions [2 agents need you] a2"
            ],
            "the same question once; the next one replaces it under the same id"
        );
        // One is answered in the terminal: the notice is recounted, silently.
        rt.call("request.answer", json!({"id": id1, "approve": false}))
            .unwrap();
        hub.purge();
        assert_eq!(
            log(&fake).last().unwrap(),
            "post seyal.default.questions [Needs your decision] a2 quiet"
        );
        // The last one is answered elsewhere (the CLI): the notice is withdrawn.
        rt.call("request.answer", json!({"id": id2, "approve": false}))
            .unwrap();
        hub.purge();
        assert_eq!(
            log(&fake).last().unwrap(),
            "withdraw seyal.default.questions"
        );
        // Nothing open: nothing more to withdraw.
        let n = log(&fake).len();
        hub.purge();
        assert_eq!(log(&fake).len(), n);
    }

    #[test]
    fn an_agent_that_reports_it_works_again_withdraws_its_notice() {
        let rt = Runtime::new();
        let (sink, _) = sent();
        let fake = Arc::new(Fake::default());
        let hub = Hub::with_center(&rt, &sink, Some(fake.clone()), Some("work".into()));
        // A reported wait (no request id) that the notice was made for.
        let wait = json!({"id": "n1", "kind": "request", "agent": "bot", "request": null,
            "title": "Needs your decision", "line": "waiting"});
        hub.ledger.lock().unwrap().admit(&wait, "shop", true);
        hub.show(&plan::news(&wait, "shop", true));
        let working = json!({"kind": "agent.state", "data": {"agent": "bot", "state": "working"}});
        hub.saw_state(&working);
        let log = fake.log.lock().unwrap().clone();
        assert_eq!(
            log.last().unwrap(),
            "withdraw seyal.default.questions",
            "{log:?}"
        );
        assert!(log.iter().any(|l| l == "  for session work"), "{log:?}");
        // Nothing open, nothing to withdraw again.
        hub.saw_state(&working);
        assert_eq!(fake.log.lock().unwrap().len(), log.len());
    }

    #[test]
    fn a_centre_that_says_no_leaves_the_old_notification_path_as_it_was() {
        let rt = Runtime::new();
        let (sink, seen) = sent();
        let fake = Arc::new(Fake {
            refuse: true,
            ..Fake::default()
        });
        let hub = Hub::with_center(&rt, &sink, Some(fake), None);
        let (one, _) = ask_request(&rt, "a1");
        hub.announce(&one);
        assert_eq!(seen.lock().unwrap().len(), 1, "sent the way it always was");
    }

    #[test]
    fn a_notification_carries_ids_only() {
        let rt = Runtime::new();
        let (sink, _) = sent();
        let fake = Arc::new(Fake::default());
        let hub = Hub::with_center(&rt, &sink, Some(fake), None);
        let (mut alert, _) = ask_request(&rt, "a1");
        alert["reason"] = json!("run it now sk-secret-token");
        alert["request"] = json!("run it now");
        let note = plan::news(&alert, "shop", true);
        assert_eq!(note.target.agent.as_deref(), Some("a1"));
        assert_eq!(note.target.request, None, "not an id: dropped");
        let _ = hub;
        let carried = format!("{:?}", note.target);
        assert!(
            !carried.contains("rm") && !carried.contains("secret"),
            "{carried}"
        );
    }

    #[test]
    fn with_the_words_off_the_notification_is_the_bare_title_and_the_workspace() {
        let rt = Runtime::new();
        rt.call(
            "settings.set",
            json!({"key":"notify.show_words","value":false}),
        )
        .unwrap();
        let (sink, seen) = sent();
        let hub = Hub::new(&rt, &sink);
        let after = rt.last_seq();
        rt.call(
            "request.create",
            json!({"kind":"approve","title":"drop table users -p hunter2","agent":"db"}),
        )
        .unwrap();
        hub.announce(&alerts_since(&rt, after)[0]);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, plan::BARE_TITLE);
        assert!(!format!("{seen:?}").contains("hunter2"));
        assert!(!format!("{seen:?}").contains("drop table"));
    }

    #[test]
    fn the_words_setting_is_on_by_default_and_typed() {
        let rt = Runtime::new();
        assert_eq!(
            rt.call("settings.get", json!({"key":"notify.show_words"}))
                .unwrap()["value"],
            true
        );
        assert!(
            rt.call(
                "settings.set",
                json!({"key":"notify.show_words","value":"maybe"})
            )
            .is_err()
        );
    }

    #[test]
    fn applescript_text_cannot_break_out_of_its_literal() {
        let t = applescript_text("a\"b\\c\nd; do shell script \"x\"");
        assert!(!t.contains('"') && !t.contains('\\') && !t.contains('\n'));
    }
}

#[cfg(test)]
mod words_tests {
    use super::*;

    #[test]
    fn an_unreadable_setting_hides_the_words() {
        assert!(!words_allowed(None));
        assert!(!words_allowed(Some(json!({"value": false}))));
        assert!(words_allowed(Some(json!({"value": true}))));
    }
}
