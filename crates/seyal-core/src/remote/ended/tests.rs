use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Reason, Watch, last_lines, reason};
use crate::runtime::Runtime;
use crate::runtime::state::{PaneOrigin, SessMeta};
use crate::sync::LockExt;

#[test]
fn each_ssh_message_gets_its_reason() {
    for (lines, want) in [
        (
            vec!["ssh: connect to host gpu-box.example.com port 22: Operation timed out"],
            Reason::NoAnswer,
        ),
        (
            vec!["ops@10.0.4.33: Permission denied (publickey,password)."],
            Reason::SignInRefused,
        ),
        (
            vec![
                "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!",
                "Offending ED25519 key in /Users/me/.ssh/known_hosts:12",
                "Host key verification failed.",
            ],
            Reason::HostKeyChanged,
        ),
        // OpenSSH's own words for a changed key when the warning above has scrolled away.
        (
            vec![
                "Add correct host key in /Users/me/.ssh/known_hosts to get rid of this message.",
                "Offending ED25519 key in /Users/me/.ssh/known_hosts:12",
                "Host key for web.example has changed and you have requested strict checking.",
                "Host key verification failed.",
            ],
            Reason::HostKeyChanged,
        ),
        // The words of OpenSSH one by one, as a narrow pane or a short tail leaves them.
        (
            vec!["@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @"],
            Reason::HostKeyChanged,
        ),
        (
            vec![
                "Offending RSA key in /etc/ssh/ssh_known_hosts:3",
                "Host key verification failed.",
            ],
            Reason::HostKeyChanged,
        ),
        (
            vec![
                "web has changed and you have requested strict checking.",
                "Host key verification failed.",
            ],
            Reason::HostKeyChanged,
        ),
        // A key ssh does not know, answered no.
        (
            vec![
                "The authenticity of host 'web.example (10.0.4.9)' can't be established.",
                "ED25519 key fingerprint is SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s.",
                "This key is not known by any other names.",
                "Are you sure you want to continue connecting (yes/no/[fingerprint])? no",
                "Host key verification failed.",
            ],
            Reason::Unknown,
        ),
        // A key ssh does not know, with strict checking.
        (
            vec![
                "No ED25519 host key is known for web.example and you have requested strict checking.",
                "Host key verification failed.",
            ],
            Reason::Unknown,
        ),
        (vec!["Host key verification failed."], Reason::Unknown),
        // What stands above the bare line is not read as this end's reason.
        (
            vec![
                "Connection to web.example closed by remote host.",
                "Host key verification failed.",
            ],
            Reason::Unknown,
        ),
        (
            vec![
                "10.0.8.4 GET /health 200",
                "client_loop: send disconnect: Broken pipe",
            ],
            Reason::Dropped,
        ),
        (
            vec!["kex_exchange_identification: read: Connection reset by peer"],
            Reason::Unknown,
        ),
        (
            vec![
                "kex_exchange_identification: read: Connection reset by peer",
                "Connection reset by 10.0.4.9 port 22",
            ],
            Reason::Unknown,
        ),
        (
            vec![
                "Connection timed out during banner exchange",
                "Connection to 10.0.4.9 port 22 timed out",
            ],
            Reason::NoAnswer,
        ),
        (
            vec!["ssh: connect to host db.example port 22: Connection refused"],
            Reason::Refused,
        ),
        (
            vec!["ssh: Could not resolve hostname dbb.example: Name or service not known"],
            Reason::NameNotFound,
        ),
        (
            vec!["Connection to web.example closed by remote host."],
            Reason::Dropped,
        ),
        (
            vec!["Read from remote host web.example: Connection reset by peer"],
            Reason::Dropped,
        ),
        (
            vec!["Connection reset by 10.0.4.9 port 22"],
            Reason::Dropped,
        ),
        (vec!["curl: (28) Connection timed out"], Reason::Unknown),
        (vec![], Reason::Unknown),
    ] {
        assert_eq!(reason(&lines), want, "{lines:?}");
    }
}

#[test]
fn the_last_matching_line_wins_and_old_output_does_not_decide() {
    let mut screen = "Permission denied (publickey).\n".repeat(30);
    screen.push_str("client_loop: send disconnect: Broken pipe\n\n\n");
    let lines = last_lines(&screen);
    assert_eq!(lines.len(), 8);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    assert_eq!(reason(&lines), Reason::Dropped);
    // Older than the last eight lines: not looked at.
    let old = format!("Permission denied (publickey).\n{}", "ok\n".repeat(8));
    let lines = last_lines(&old);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    assert_eq!(reason(&lines), Reason::Unknown);
    let long = last_lines(&format!("a\u{7}{}", "x".repeat(900)));
    assert_eq!(long[0].chars().count(), 400);
    assert!(!long[0].contains('\u{7}'));
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// A pane running `script` that counts as one opened on the saved host `host`.
fn saved_pane(r: &Arc<Runtime>, host: &str, script: &str) -> String {
    let v = ok(r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
    let session = v["session"].as_str().unwrap().to_string();
    r.st.meta.locked().insert(
        session.clone(),
        SessMeta {
            host: Some("a.example".into()),
            pane_origin: Some(PaneOrigin {
                pack: "remote",
                id: host.into(),
                label: "a".into(),
                route: String::new(),
            }),
            ..Default::default()
        },
    );
    session
}

fn until_ended(r: &Arc<Runtime>, host: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    while r.last_end(host).is_none() {
        assert!(Instant::now() < end, "no last end");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn it_is_cleared_by_a_pane_that_stays_up_and_by_removing_the_host() {
    let r = Runtime::with_state(None);
    let host = ok(&r, "host.add", json!({"label": "a", "host": "a.example"}))["host_id"]
        .as_str()
        .unwrap()
        .to_string();
    saved_pane(&r, &host, "sleep 0.5; exit 255");
    until_ended(&r, &host);

    let running = saved_pane(&r, &host, "sleep 120");
    let sessions = [(running.clone(), r.session(&running).unwrap())];
    let mut watch = Watch::default();
    let start = Instant::now();
    r.note_ended_at(&sessions, &mut watch, start);
    r.note_ended_at(&sessions, &mut watch, start + Duration::from_secs(29));
    assert!(r.last_end(&host).is_some(), "not up for 30 s yet");
    r.note_ended_at(&sessions, &mut watch, start + Duration::from_secs(30));
    assert!(r.last_end(&host).is_none());

    // A pane that has been up all along does not hide a later end.
    saved_pane(&r, &host, "sleep 0.5; exit 255");
    until_ended(&r, &host);
    r.note_ended_at(&sessions, &mut watch, start + Duration::from_secs(60));
    assert!(r.last_end(&host).is_some());

    // A normal logout of a session that was up clears it; a short one does not.
    let logout = saved_pane(&r, &host, "read x; exit 1");
    let sessions = [(logout.clone(), r.session(&logout).unwrap())];
    let mut watch = Watch::default();
    r.note_ended_at(&sessions, &mut watch, start);
    r.session(&logout).unwrap().paste("\n".into());
    let end = Instant::now() + Duration::from_secs(20);
    while !sessions[0].1.exit_recorded() {
        assert!(Instant::now() < end, "still running");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(r.last_end(&host).is_some());
    r.note_ended_at(&sessions, &mut watch, start + Duration::from_secs(31));
    assert!(r.last_end(&host).is_none());

    saved_pane(&r, &host, "sleep 0.5; exit 255");
    until_ended(&r, &host);
    ok(&r, "host.remove", json!({"host_id": host}));
    assert!(r.last_end(&host).is_none());
}

#[test]
fn plain_panes_make_no_remote_state() {
    let d = crate::test_support::unique_dir("ended-plain");
    let r = crate::runtime::Runtime::with_state(Some(d.join("layout.json")));
    let v = r
        .call("pane.new", json!({"argv": ["/bin/sh", "-c", "exit 255"]}))
        .unwrap();
    let session = v["session"].as_str().unwrap();
    r.call(
        "session.wait",
        json!({"session": session, "until_exit": true, "timeout_ms": 20000}),
    )
    .unwrap();
    r.call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 60"]}))
        .unwrap();
    let mut watch = Watch::default();
    for _ in 0..3 {
        let sessions: Vec<_> = r
            .sessions
            .locked()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        r.note_ended_host_panes(&sessions, &mut watch);
    }
    r.call("panel.state", json!({})).unwrap();
    assert!(r.rx_if_started().is_none());
    let remote = r.rx_dir().unwrap();
    for file in ["hosts.json", "typed-hosts.json", "remote-activity.jsonl"] {
        assert!(!remote.join(file).exists(), "{file}");
    }
}
