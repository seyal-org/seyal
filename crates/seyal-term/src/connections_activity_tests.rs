use super::*;
use crate::app::Overlay;
use crate::app::connections::{items, parse_hosts};
use winit::keyboard::{Key, NamedKey};

const NOW: u64 = 1_766_000_000_000;

fn app() -> App {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    app.reduced_motion = true;
    app
}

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

fn activity_rows(app: &App) -> Vec<Item> {
    items(app)
        .into_iter()
        .filter(|item| matches!(item.kind, Kind::Record(_)))
        .collect()
}

#[test]
fn records_say_who_ran_what_where_how_it_ended_and_when() {
    let records = parse(&answer(), NOW);
    assert_eq!(records.len(), 6);
    let records = &records[..5];
    let words: Vec<(&str, &str, &str, &str, Outcome)> = records
        .iter()
        .map(|r| {
            (
                r.host.as_str(),
                r.caller.as_str(),
                r.ended.as_str(),
                r.age.as_str(),
                r.outcome,
            )
        })
        .collect();
    assert_eq!(
        words,
        [
            ("bastion", "agent t-12", "exit 0", "just now", Outcome::Done),
            (
                "db-primary",
                "you",
                "failed: timeout",
                "3 min ago",
                Outcome::Failed
            ),
            (
                "bastion",
                "you, for grant t-9",
                "outcome uncertain",
                "2 h ago",
                Outcome::Uncertain
            ),
            (
                "bastion",
                "Seyal, when grant t-9 ended",
                "done",
                "3 d ago",
                Outcome::Done
            ),
            (
                "me@old.example",
                "a grant on another machine",
                "exit 2",
                "4 d ago",
                Outcome::Failed
            ),
        ]
    );
    assert_eq!(records[0].command, "uname -a");
    assert_eq!(
        age_words(NOW + 9_000, NOW),
        "just now",
        "a clock that moved back"
    );
    assert_eq!(age_words(NOW - 47 * 3_600_000, NOW), "47 h ago");
    assert_eq!(age_words(NOW - 48 * 3_600_000, NOW), "2 d ago");
}

#[test]
fn the_section_is_last_and_its_rows_offer_nothing_to_run() {
    let mut app = app();
    app.conn.hosts = parse_hosts(&json!([
        {"host_id": "h1", "label": "bastion", "host": "bastion.example", "state": "disconnected"}
    ]));
    assert!(activity_rows(&app).is_empty(), "no records, no section");
    app.conn.activity.records = parse(&answer(), NOW);
    app.conn
        .kube
        .listed(&json!({"contexts": [{"name": "dev", "cluster": "c-dev"}]}));
    let all = items(&app);
    let titles: Vec<&str> = all.iter().map(|i| i.section.title.as_str()).collect();
    let first = titles.iter().position(|t| *t == SECTION).unwrap();
    assert!(
        titles[first..].iter().all(|t| *t == SECTION),
        "last section"
    );
    assert_eq!(titles[first - 1], crate::app::connections_kube::SECTION);
    let rows = activity_rows(&app);
    assert_eq!(rows.len(), COUNT);
    assert_eq!(rows[0].label, "uname -a");
    assert_eq!(
        rows[0].subtitle,
        "bastion \u{b7} host.exec \u{b7} agent t-12 \u{b7} exit 0 \u{b7} just now"
    );
    assert_eq!(rows[0].kind, Kind::Record(Outcome::Done));
    assert!(rows.iter().all(|row| row.actions().is_empty()));
    // Enter, the primary chord and the favorite key do nothing on a record.
    app.overlay = Overlay::Connections;
    app.selected = all.iter().position(|i| i.label == "uname -a").unwrap();
    app.connections_key(&Key::Named(NamedKey::Enter), None);
    assert_eq!(app.overlay, Overlay::Connections);
    assert_eq!(app.selected_connection_target(), None);
    app.open_selected_connection_in_tab();
    assert_eq!(app.overlay, Overlay::Connections);
    assert_eq!(app.notices.recent().count(), 0);
}

#[test]
fn typing_a_host_lists_what_ran_there_under_it() {
    let mut app = app();
    app.conn.hosts = parse_hosts(&json!([
        {"host_id": "h1", "label": "bastion", "host": "bastion.example", "state": "disconnected"},
        {"host_id": "h2", "label": "db-primary", "host": "db-primary.example", "state": "disconnected"}
    ]));
    app.conn.activity.records = parse(&answer(), NOW);
    app.query = "bast".into();
    let all = items(&app);
    assert_eq!(all[0].kind, Kind::Host, "the host itself comes first");
    assert_eq!(all[0].label, "bastion");
    let rest: Vec<&str> = all[1..].iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        rest,
        [
            "uname -a",
            "seyalctl 'core.info' '{}'",
            "ssh -O cancel -L 4300:localhost:3000",
            "id"
        ],
        "its records, newest first, and no other host's"
    );
    app.query = "copy_to".into();
    assert_eq!(items(&app).len(), 1, "an action name finds its records");
}

#[test]
fn a_host_keeps_its_own_records_when_other_hosts_were_busier_since() {
    // Thirty newer calls on another host, then two on bastion: none of bastion's is among the
    // newest five overall.
    let mut entries: Vec<Value> = (0..30)
        .map(|i| {
            json!({"seq": 100 - i, "time_ms": NOW - i * 1000, "action": "host.exec",
                "host_label": "busy", "command": format!("job {i}"),
                "caller": {"kind": "agent", "grant": "t-1"}, "outcome": {"status": 0}})
        })
        .collect();
    for (seq, command) in [(2, "uptime"), (1, "id")] {
        entries.push(
            json!({"seq": seq, "time_ms": NOW - 3_600_000, "action": "host.exec",
            "host_label": "bastion", "command": command, "caller": {"kind": "person"},
            "outcome": {"status": 0}}),
        );
    }
    let mut app = app();
    app.conn
        .activity
        .listed(&json!({"entries": entries, "total": 32, "damaged": 0}));
    let shown = activity_rows(&app);
    assert_eq!(shown.len(), COUNT, "five with nothing typed");
    assert!(shown.iter().all(|row| row.subtitle.starts_with("busy")));
    app.query = "bastion".into();
    let found: Vec<String> = items(&app).into_iter().map(|i| i.label).collect();
    assert_eq!(found, ["uptime", "id"], "bastion's own records");
    // A search never lists more than five of one host.
    app.query = "busy".into();
    assert_eq!(items(&app).len(), COUNT);
    // The read is one bounded page.
    assert_eq!(
        parse(&json!({"entries": vec![entries[0].clone(); 500]}), NOW).len(),
        PAGE
    );
}

#[test]
fn a_damaged_record_file_is_said_in_the_caption_and_a_failed_read_shows_nothing() {
    let mut app = app();
    let mut value = answer();
    value["damaged"] = json!(2);
    app.conn.activity.listed(&value);
    assert_eq!(
        activity_rows(&app)[0].section.title,
        "Recent activity \u{b7} 2 damaged records skipped"
    );
    value["damaged"] = json!(1);
    app.conn.activity.listed(&value);
    assert_eq!(
        caption(&app),
        "Recent activity \u{b7} 1 damaged record skipped"
    );
    app.conn
        .activity
        .listed(&json!({"error": {"code": "io", "message": "no"}}));
    assert!(activity_rows(&app).is_empty());
    assert_eq!(caption(&app), SECTION);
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
    let records = parse(&value, NOW);
    assert_eq!(records.len(), 2, "a record needs its action and seq");
    let shown = format!("{records:?}");
    assert!(
        !shown.contains("\\u{1b}") && !shown.contains("\\u{202e}"),
        "{shown}"
    );
    assert!(!records[0].command.contains('\n'));
    assert_eq!(records[1].host, "unknown host");
    assert_eq!(records[1].caller, "unknown caller");
    assert_eq!(records[1].ended, "done");
    assert_eq!(records[1].command, "");
    let mut app = app();
    app.conn.activity.records = records;
    assert_eq!(
        activity_rows(&app)[1].label,
        "host.exec",
        "no command: the action"
    );
}

#[test]
fn the_screen_reader_gets_each_record_and_no_action_for_it() {
    let mut app = app();
    app.conn.activity.records = parse(&answer(), NOW);
    let panel = app.accessible_connections();
    let labels: Vec<&str> = panel
        .rows
        .iter()
        .map(|(_, label, _)| label.as_str())
        .collect();
    assert!(
        labels.contains(
            &"uname -a, bastion \u{b7} host.exec \u{b7} agent t-12 \u{b7} exit 0 \u{b7} just now, in Recent activity"
        ),
        "{labels:?}"
    );
    assert!(
        !labels.iter().any(|l| l.contains(": uname -a")),
        "{labels:?}"
    );
}

#[test]
fn opening_the_popover_reads_the_record_through_core() {
    // A runtime with a state directory keeps the record; a refused open is recorded too, and no
    // ssh runs for it.
    let dir = crate::test_support::unique_dir("activity-popover");
    std::fs::create_dir_all(&dir).unwrap();
    let rt = crate::app::Runtime::with_state(Some(dir.join("layout.json")));
    let mut app = App::with_runtime(None, rt);
    app.reduced_motion = true;
    let refused = app.call(
        "remote.open_session",
        json!({"host_id": "missing-profile", "pane": "missing-pane", "placement": "split"}),
    );
    assert!(
        refused.get("error").is_some() || refused.is_null(),
        "{refused}"
    );
    app.toggle_connections();
    let rows = activity_rows(&app);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        rows[0].subtitle.contains("remote.open_session"),
        "{}",
        rows[0].subtitle
    );
    assert!(rows[0].subtitle.contains("you"), "{}", rows[0].subtitle);
    assert!(
        rows[0].subtitle.contains("failed: "),
        "{}",
        rows[0].subtitle
    );
    assert!(rows[0].subtitle.ends_with("just now"));
    assert!(app.conn.quiet.is_empty());
    drop(app);
    let _ = crate::test_support::remove_own(&dir);
}
