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

fn edited_open() -> (Value, Value) {
    // Saved: edited since it was turned on. Live: what ssh is still doing.
    let rules = json!([{"rule_id":"r1","kind":"local","listen_port":9999,
        "target_host":"10.0.0.9","target_port":81,"label":"web","expose":false,
        "listen":"127.0.0.1:9999","state":"open","forward_id":"f1"}]);
    let open = json!([{"forward_id":"f1","kind":"local","listen":"0.0.0.0:8080",
        "target":"127.0.0.1:3000","exposed":true,"rule_id":"r1","state":"open"}]);
    (rules, open)
}

#[test]
fn an_open_rule_reads_as_its_live_forward_and_is_edited_from_the_saved_one() {
    let (rules, open) = edited_open();
    let row = parse_rows(&rules, &open).remove(0);
    let words = route_words(&row, "db", "db.example");
    let machine = forward_form::this_machine();
    assert_eq!(
        words,
        format!("{machine} 8080 \u{2192} db 3000 \u{b7} all interfaces")
    );
    assert!(
        row.detail.contains("0.0.0.0:8080 \u{2192} 127.0.0.1:3000"),
        "{}",
        row.detail
    );
    assert!(row.detail.contains("all interfaces"), "{}", row.detail);
    let edit = forward_form::edit("h1", "db", &row).expect("edit");
    let values = edit.values();
    assert_eq!(values["listen_port"], 9999);
    assert_eq!(values["target_port"], 81);
}

fn edit_of(rule: Value) -> crate::app::form::Form {
    let row = parse_rows(&json!([rule]), &json!([])).remove(0);
    forward_form::edit("h1", "db", &row).expect("edit")
}

fn type_into(form: &mut crate::app::form::Form, key: &str, text: &str) {
    let field = form.fields.iter_mut().find(|f| f.key == key).expect(key);
    field.text = text.to_owned();
}

#[test]
fn an_edit_sends_only_what_changed() {
    let rule = json!({"rule_id":"r1","kind":"local","listen_port":8080,"target_host":"localhost",
        "target_port":3000,"label":"web","auto_start":true,"state":"closed"});
    let ids = json!({"host_id": "h1", "rule_id": "r1"});
    let with = |extra: Value| {
        let mut all = ids.clone();
        for (key, value) in extra.as_object().expect("object") {
            all[key] = value.clone();
        }
        all
    };
    // Untouched: `localhost` is not turned into an address.
    let form = edit_of(rule.clone());
    assert_eq!(forward_form::params(&form), ids);
    let mut form = edit_of(rule.clone());
    type_into(&mut form, "listen_port", "8081");
    assert_eq!(
        forward_form::params(&form),
        with(json!({"listen_port": 8081}))
    );
    for text in ["true", "12", "null"] {
        let mut form = edit_of(rule.clone());
        type_into(&mut form, "label", text);
        assert_eq!(forward_form::params(&form), with(json!({"label": text})));
    }
    let mut form = edit_of(rule);
    type_into(&mut form, "label", "");
    assert_eq!(forward_form::params(&form), with(json!({"label": null})));
    // An emptied machine means the host itself again.
    let mut form = edit_of(json!({"rule_id":"r1","kind":"local","listen_port":8080,
        "target_host":"10.0.0.9","target_port":80,"state":"closed"}));
    type_into(&mut form, "target_host", "");
    assert_eq!(
        forward_form::params(&form),
        with(json!({"target_host": "127.0.0.1"}))
    );
}

#[test]
fn a_new_rules_name_and_machine_are_text() {
    let mut form = add_form("h1");
    type_into(&mut form, "listen_port", "8080");
    type_into(&mut form, "target_port", "80");
    type_into(&mut form, "label", "12");
    type_into(&mut form, "target_host", "true");
    let params = forward_form::params(&form);
    assert_eq!(params["label"], "12");
    assert_eq!(params["target_host"], "true");
}
