use super::*;
use crate::app::App;
use crate::app::cx::forward_form;
use serde_json::json;

fn rules() -> Value {
    json!([
        {"rule_id":"r1","kind":"local","listen_port":8080,"target_host":"127.0.0.1","target_port":3000,
         "label":"web","auto_start":true,"listen":"127.0.0.1:8080","state":"open","forward_id":"f1"},
        {"rule_id":"r2","kind":"dynamic","listen_port":1080,"listen":"127.0.0.1:1080","state":"failed",
         "last_error":"local port 1080 is already in use by node (pid 12)"},
        {"rule_id":"r3","kind":"reverse","listen_port":9000,"target_host":"127.0.0.1","target_port":22,
         "listen":"127.0.0.1:9000","state":"closed"}
    ])
}

fn open() -> Value {
    json!([
        {"forward_id":"f1","kind":"local","listen":"127.0.0.1:8080","target":"127.0.0.1:3000","rule_id":"r1","state":"open","opened_by":"person"},
        {"forward_id":"f2","kind":"dynamic","listen":"127.0.0.1:1090","target":"socks","state":"open","opened_by":"t-agent"}
    ])
}

#[test]
fn rows_show_each_rule_with_its_state_and_forwards_opened_without_a_rule() {
    let rows = parse_rows(&rules(), &open());
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[0].title, "web");
    assert_eq!(rows[0].state, State::Open);
    assert!(
        rows[0]
            .detail
            .contains("127.0.0.1:8080 \u{2192} 127.0.0.1:3000")
    );
    assert!(rows[0].detail.contains("opens on connect"));
    assert_eq!(rows[1].title, "SOCKS 1080");
    assert_eq!(rows[1].state, State::Failed);
    assert!(
        rows[1].detail.contains("in use by node"),
        "{}",
        rows[1].detail
    );
    assert_eq!(rows[2].title, "Remote port 9000");
    assert!(rows[2].detail.contains("on the host"));
    // The rule's own forward is not listed twice; the ad hoc one is, and says a grant opened it.
    assert_eq!(rows[3].forward_id.as_deref(), Some("f2"));
    assert!(rows[3].rule_id.is_none());
    assert!(rows[3].detail.contains("opened by a grant"));
    assert_eq!(rows[3].listen_port, Some(1090));
}

#[test]
fn the_forms_send_the_typed_rule_actions_with_the_host() {
    let add = add_form("h7");
    assert_eq!(add.action, "forward.rule_add");
    let values = add.values();
    assert_eq!(values["host_id"], "h7");
    assert_eq!(values["kind"], "local");
    assert_eq!(values["auto_start"], false);
    let rows = parse_rows(&rules(), &json!([]));
    let edit = forward_form::edit("h7", "", &rows[0]).unwrap();
    assert_eq!(edit.action, "forward.rule_edit");
    let values = edit.values();
    assert_eq!(values["rule_id"], "r1");
    assert_eq!(values["listen_port"], 8080);
    assert_eq!(values["target_port"], 3000);
    assert_eq!(values["auto_start"], true);
    let socks = forward_form::edit("h7", "", &rows[1]).unwrap();
    assert!(
        !socks.fields.iter().any(|f| f.key.starts_with("target")),
        "a SOCKS rule has no target"
    );
}

#[test]
fn the_host_chip_counts_open_forwards() {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    app.conn.hosts = super::super::connections::parse_hosts(&json!([
        {"host_id":"h1","label":"a","host":"a.example","state":"connected","forwards_open":2},
        {"host_id":"h2","label":"b","host":"b.example","state":"connected","forwards_open":1}
    ]));
    assert_eq!(app.host_chip().forwards, 3);
    assert!(
        app.accessible_host_chip().rows[0]
            .1
            .contains("3 forwards open on saved hosts")
    );
}

/// A rule with a value cleaning changes is still listed, turned on and off by its id; only
/// editing, which would write the cleaned value back, is refused.
#[test]
fn a_rule_that_cannot_be_written_back_is_listed_but_not_edited() {
    let rules = json!([{"rule_id":"r1","kind":"local","listen_port":8080,
        "target_host":"127.0.0.1","target_port":80,"label":"d\u{200b}b","state":"open",
        "forward_id":"f1"}]);
    let open = json!([{"forward_id":"f1","kind":"local","listen":"127.0.0.1:8080",
        "target":"127.0.0.1:80","rule_id":"r1","state":"open"}]);
    let rows = parse_rows(&rules, &open);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].title, "db");
    assert_eq!(rows[0].rule_id.as_deref(), Some("r1"));
    assert_eq!(rows[0].forward_id.as_deref(), Some("f1"));
    assert!(forward_form::edit("h1", "h", &rows[0]).is_none());
    let pill = crate::app::cx::scopes::rules_from(&rules);
    assert_eq!(pill.len(), 1);
    assert_eq!((pill[0].id.as_str(), pill[0].title.as_str()), ("r1", "db"));
}
