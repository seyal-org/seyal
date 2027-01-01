//! A large SSH config is read in pages wherever it is read; the panel says when it could not
//! read; key pickers say what was not checked; the pickers and cards say what they leave out.

use serde_json::{Value, json};

use super::*;
use crate::app::cx::view::tests::launched;

const ACTION: &str = "host.import_ssh_config";

fn imported_host() -> Vec<Value> {
    let mut hosts = fleet();
    hosts[0]["ssh_alias"] = json!("orders-db");
    hosts[0]["source"] = json!("/etc/demo/config");
    hosts[0]["user"] = Value::Null;
    hosts
}

fn row(alias: &str) -> Value {
    json!({"alias": alias, "status": "new",
        "effective": {"hostname": "10.1.1.1", "user": "from-config", "port": 2200,
            "proxy_jump": null}})
}

fn page(rows: Vec<Value>, next: Option<u64>) -> Value {
    json!({"path": "/etc/demo/config", "dry_run": true, "candidates": rows, "next": next,
        "skipped_patterns": 1})
}

fn asked(app: &App) -> Vec<Value> {
    let all = launched(app).iter().filter(|(name, _)| name == ACTION);
    all.map(|(_, params)| params.clone()).collect()
}

fn too_large() -> Value {
    json!({"error": {"code": "too_large", "message": "x"}})
}

/// What the panel reads by itself starts no `ssh`: the alias's own lines.
fn names(rows: Vec<Value>) -> Value {
    json!({"path": "/etc/demo/config", "dry_run": true, "names_only": true,
        "candidates": rows, "next": null})
}

/// The panel reads names until a press asks for the settings; then its one alias, which Core
/// answers whole, key files included.
#[test]
fn the_panel_runs_ssh_only_when_its_settings_are_asked_for() {
    // No key saved here: the field is what the config says.
    let mut hosts = imported_host();
    hosts[0]["identity_file"] = Value::Null;
    let mut app = on(stub_with(hosts), "h1");
    let first = json!({"names_only": true, "limit": 256, "path": "/etc/demo/config"});
    assert_eq!(asked(&app), [first]);
    app.cx_answered(
        ACTION,
        &names(vec![json!({"alias": "orders-db", "status": "saved",
            "written": {"user": "written-user"}})]),
    );
    let text = drawn(&app).join(" ");
    for want in [
        "written-user",
        "From your SSH config",
        "Set by the SSH config",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert_eq!(asked(&app).len(), 1, "nothing was asked of ssh");
    press(&mut app, Stop::CardRead);
    let want = json!({"path": "/etc/demo/config", "select": ["orders-db"]});
    assert_eq!(asked(&app).last(), Some(&want));
    let mut whole = row("orders-db");
    whole["effective"]["identity_files"] = json!(["/home/x/.ssh/from_config"]);
    app.cx_answered(ACTION, &page(vec![whole], None));
    let text = drawn(&app).join(" ");
    assert!(text.contains("from_config"), "{text}");
    assert!(!says(&app, "Read Settings"), "{text}");
}

/// A service that answers the whole file finds it too large: then it is read in pages, on to
/// the one that holds the alias.
#[test]
fn the_panel_reads_on_until_its_alias_is_found() {
    let mut app = on(stub_with(imported_host()), "h1");
    app.cx_answered(ACTION, &names(Vec::new()));
    press(&mut app, Stop::CardRead);
    app.cx_answered(ACTION, &too_large());
    let params = asked(&app).last().unwrap().clone();
    assert_eq!(
        (&params["compact"], &params["select"]),
        (&json!(true), &json!(["orders-db"]))
    );
    app.cx_answered(ACTION, &page(vec![row("other")], Some(256)));
    assert_eq!(asked(&app).last().unwrap()["after"], json!(256));
    app.cx_answered(ACTION, &page(vec![row("orders-db")], None));
    let text = drawn(&app).join(" ");
    assert!(
        text.contains("from-config") && text.contains("2200"),
        "{text}"
    );
    assert!(!text.contains("Default (ssh decides)"), "{text}");
}

#[test]
fn a_panel_that_could_not_read_the_settings_says_so() {
    let mut app = on(stub_with(imported_host()), "h1");
    app.cx_answered(ACTION, &names(Vec::new()));
    press(&mut app, Stop::CardRead);
    // Whole and then in pages: neither is answered.
    app.cx_answered(ACTION, &too_large());
    app.cx_answered(ACTION, &too_large());
    let text = drawn(&app).join(" ");
    assert!(text.contains("could not be read"), "{text}");
    assert!(text.contains("Not read"), "{text}");
}

/// The import page lists a file that only pages carry, and saves from it.
#[test]
fn the_import_page_reads_every_page_and_saves() {
    let mut app = opened_with(stub());
    crate::app::cx::view::import_alias(&mut app, "a300", "/etc/demo/config");
    let rows = |from: u64, to: u64| (from..to).map(|i| row(&format!("a{i}"))).collect();
    app.cx_answered(ACTION, &page(rows(0, 256), Some(256)));
    app.cx_answered(ACTION, &page(rows(256, 301), None));
    let listed = app.ssh_import_page_rows();
    assert_eq!(listed.len(), 301);
    assert_eq!(app.ssh_import_page_picked(), 1);
    let params = app.ssh_import_page_request("").expect("a save");
    assert_eq!(params["select"], json!(["a300"]));
    // A refused save is titled as one, and nothing is left to cancel.
    app.ssh_import_answered(&json!({"error": {"code": "limit", "message": "too many"}}));
    let said: Vec<String> = app
        .ssh_import_page_lines()
        .into_iter()
        .map(|l| l.1)
        .collect();
    assert!(said.iter().any(|line| line == "too many"), "{said:?}");
    assert_eq!(app.ssh_import_close_label(), "Close");
}

#[test]
fn a_key_that_was_not_checked_is_not_called_unloaded_and_left_out_keys_are_counted() {
    let mut app = on(stub(), "h1");
    app.cx_answered(
        "sshkey.list",
        &json!({"incomplete": true, "omitted": 3,
            "agents": [{"state": "not_checked"}],
            "keys": [{"file": "/home/x/.ssh/id_ed25519", "in_agent": false,
                "fingerprint": "SHA256:x", "passphrase": "set"}]}),
    );
    let text = drawn(&app).join(" ");
    assert!(text.contains("Not checked"), "{text}");
    assert!(!text.contains("Not loaded"), "{text}");
    let (keys, left) = crate::app::cx::panel::fields::keys(&json!({"omitted": 3, "keys": []}));
    assert!(keys.is_empty());
    let words = crate::app::cx::panel::fields::left_out_words(left);
    assert_eq!(words.as_deref(), Some("3 more keys are not listed."));
}

#[test]
fn a_tag_follows_cores_rule() {
    use crate::app::cx::panel::fields::{Check, Record, TAG_LENGTH, TAG_RULE, check};
    let record = Record::default();
    for tag in ["eu.west", "a:b", "team/db", &"a".repeat(24)] {
        assert!(
            matches!(check(&record, Field::Tags, tag), Check::Send(_)),
            "{tag}"
        );
    }
    for (tag, why) in [("eu west", TAG_RULE), (&"a".repeat(25), TAG_LENGTH)] {
        assert_eq!(
            check(&record, Field::Tags, tag),
            Check::Invalid(why),
            "{tag}"
        );
    }
}

#[test]
fn an_export_counts_the_refusals_it_does_not_show() {
    let mut app = opened_with(stub());
    crate::app::cx::cards::import::open_export(&mut app, Vec::new());
    let refused: Vec<Value> = (0..6)
        .map(|i| json!({"host_id": format!("x{i}"), "reason": "no"}))
        .collect();
    app.cx_answered(
        "host.export_ssh_config",
        &json!({"text": "Host a\n", "refused": refused}),
    );
    assert!(says(&app, "and 2 more were left out"), "{:?}", drawn(&app));
}

/// An alias that moved to a later page while the file was read is listed once.
#[test]
fn an_alias_that_came_twice_is_listed_once() {
    let mut app = opened_with(stub());
    crate::app::cx::view::import_alias(&mut app, "a1", "/etc/demo/config");
    app.cx_answered(ACTION, &page(vec![row("a0"), row("a1")], Some(2)));
    app.cx_answered(ACTION, &page(vec![row("a1"), row("a2")], None));
    let listed: Vec<String> = app
        .ssh_import_page_rows()
        .into_iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(listed, ["a0", "a1", "a2"]);
}

/// A second imported host chosen while the first is read is asked for when that answer comes.
#[test]
fn a_second_imported_host_is_asked_for_when_the_first_answers() {
    let mut hosts = imported_host();
    hosts[1]["ssh_alias"] = json!("orders-api");
    hosts[1]["source"] = json!("/etc/demo/config");
    let mut app = on(stub_with(hosts), "h1");
    select_host(&mut app, "h2");
    assert_eq!(asked(&app).len(), 1);
    app.cx_answered(ACTION, &page(vec![row("orders-db")], None));
    assert_eq!(asked(&app).len(), 2, "{:?}", asked(&app));
    assert_eq!(asked(&app)[1]["names_only"], json!(true));
}
