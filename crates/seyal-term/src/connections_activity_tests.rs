use super::*;
use serde_json::json;

const NOW: u64 = 1_766_000_000_000;

/// An `activity.remote_list` answer, newest first: one of each caller and outcome.
fn answer() -> Value {
    json!({"total": 6, "damaged": 0, "entries": [
        {"seq": 6, "time_ms": NOW - 5_000, "action": "host.exec", "host_id": "h1",
         "host_label": "bastion", "command": "uname -a",
         "caller": {"kind": "agent", "grant": "t-12"}, "outcome": {"status": 0}},
        {"seq": 5, "time_ms": NOW - 3 * 60_000, "action": "host.copy_to", "host_id": "h2",
         "host_label": "db-primary", "command": "copy ./dump.sql to /tmp/dump.sql",
         "caller": {"kind": "person"}, "outcome": {"error": "timeout"}, "bytes": 4096},
        {"seq": 4, "time_ms": NOW - 2 * 3_600_000, "action": "host.api", "host_id": "h1",
         "host_label": "bastion", "command": "seyalctl 'core.info' '{}'",
         "caller": {"kind": "person", "approved_for": "t-9"},
         "outcome": {"error": "outcome_uncertain", "uncertain": true}},
        {"seq": 3, "time_ms": NOW - 3 * 86_400_000, "action": "forward.close", "host_id": "h1",
         "host_label": "bastion", "command": "ssh -O cancel -L 4300:localhost:3000",
         "caller": {"kind": "system", "reason": "grant_ended", "grant": "t-9"},
         "outcome": {"ok": true}},
        {"seq": 2, "time_ms": NOW - 4 * 86_400_000, "action": "remote.exec",
         "host": "me@old.example", "command": "ls", "caller": {"kind": "remote_grant"},
         "outcome": {"status": 2}},
        {"seq": 1, "time_ms": NOW - 5 * 86_400_000, "action": "host.exec", "host_id": "h1",
         "host_label": "bastion", "command": "id", "caller": {"kind": "person"},
         "outcome": {"status": 0}},
    ]})
}

#[test]
fn records_say_who_ran_what_where_and_how_it_ended() {
    let labels = [("t-12".to_owned(), "deploy bot".to_owned())];
    let lines = page_lines(&answer(), &labels);
    assert_eq!(lines.len(), 6);
    let words: Vec<(&str, &str, &str, &str, Outcome)> = lines
        .iter()
        .map(|l| {
            (
                l.host.as_str(),
                l.who.as_str(),
                l.what.as_str(),
                l.outcome.as_str(),
                l.kind,
            )
        })
        .collect();
    assert_eq!(
        words[..2],
        [
            ("bastion", "deploy bot", "uname -a", "Done", Outcome::Done),
            (
                "db-primary",
                "You",
                "copy ./dump.sql to /tmp/dump.sql",
                "Failed",
                Outcome::Failed
            ),
        ]
    );
    assert_eq!(words[2].3, "Uncertain");
    assert_eq!((words[3].1, words[3].2), ("Seyal", "Turned off a forward"));
    assert_eq!(
        (words[4].0, words[4].1, words[4].3),
        ("me@old.example", "Another machine", "Failed, exit 2")
    );
}

#[test]
fn text_in_a_record_is_shown_plain_and_an_odd_record_does_not_break_the_list() {
    let value = json!({"entries": [
        {"seq": 3, "time_ms": NOW, "action": "host.exec", "host_label": "a\u{1b}[31mb",
         "command": "echo \u{202e}evil\u{7}\nrm -rf /", "caller": {"kind": "ghost\u{1b}"},
         "outcome": {"error": "x\u{1b}y"}},
        {"seq": 2, "action": "host.exec"},
        {"time_ms": NOW, "action": "host.exec", "command": "no seq"},
        "not a record",
    ]});
    let lines = page_lines(&value, &[]);
    assert_eq!(lines.len(), 2, "a record needs its action and seq");
    let shown = format!("{lines:?}");
    assert!(
        !shown.contains("\\u{1b}") && !shown.contains("\\u{202e}"),
        "{shown}"
    );
    assert!(!lines[0].what.contains('\n'));
    assert_eq!(lines[1].host, "unknown host");
    assert_eq!(lines[1].who, "Unknown");
    assert_eq!(lines[1].outcome, "Done");
    assert_eq!(lines[1].what, "host.exec", "no command: the action");
    // One answer is read as one bounded page.
    let many = json!({"entries": vec![value["entries"][1].clone(); 500]});
    assert_eq!(page_lines(&many, &[]).len(), PAGE);
}

#[test]
fn key_install_launch_is_started_not_installed() {
    let value = json!({"entries": [
        {"seq": 1, "time_ms": NOW, "action": "host.install_key",
         "host_label": "staging", "command": "ssh-copy-id key",
         "caller": {"kind": "person"},
         "outcome": {"started": true, "outcome_tracked": false}}
    ]});
    let lines = page_lines(&value, &[]);
    let [line] = lines.as_slice() else {
        panic!("expected one activity line");
    };
    assert_eq!(line.what, "Started key installation");
    assert_eq!(line.outcome, "Started");
    assert_eq!(line.kind, Outcome::Started);
}

#[test]
fn historical_key_install_launch_is_also_started() {
    let value = json!({"entries": [
        {"seq": 1, "time_ms": NOW, "action": "host.install_key",
         "host_label": "staging", "command": "ssh-copy-id key",
         "caller": {"kind": "person"}, "outcome": {"ok": true}}
    ]});
    let lines = page_lines(&value, &[]);
    let [line] = lines.as_slice() else {
        panic!("expected one activity line");
    };
    assert_eq!(line.what, "Started key installation");
    assert_eq!(line.outcome, "Started");
}

#[test]
fn failed_key_install_keeps_its_failure() {
    let value = json!({"entries": [
        {"seq": 1, "time_ms": NOW, "action": "host.install_key",
         "host_label": "staging", "command": "ssh-copy-id key",
         "caller": {"kind": "person"}, "outcome": {"status": 1}}
    ]});
    let lines = page_lines(&value, &[]);
    let [line] = lines.as_slice() else {
        panic!("expected one activity line");
    };
    assert_eq!(line.what, "Started key installation");
    assert_eq!(line.outcome, "Failed, exit 1");
    assert_eq!(line.kind, Outcome::Failed);
}

#[test]
fn completed_key_install_keeps_its_success() {
    let value = json!({"entries": [
        {"seq": 1, "time_ms": NOW, "action": "host.install_key",
         "host_label": "staging", "command": "ssh-copy-id key",
         "caller": {"kind": "person"}, "outcome": {"status": 0}}
    ]});
    let lines = page_lines(&value, &[]);
    let [line] = lines.as_slice() else {
        panic!("expected one activity line");
    };
    assert_eq!(line.what, "Installed a key");
    assert_eq!(line.outcome, "Done");
    assert_eq!(line.kind, Outcome::Done);
}
