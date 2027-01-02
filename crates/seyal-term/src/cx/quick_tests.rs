//! Quick Connect against a stand-in for Core: what each call would answer is given, and every
//! call asked is recorded, so no test opens ssh.

use std::collections::HashMap;

use serde_json::{Value, json};
use seyal_protocol::ErrorBody;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::super::Show;
use super::super::panels;
use super::rows::{Item, Read, Target, address_from};
use super::*;
use crate::app::backend::CallResult;
use crate::app::cx::View;
use crate::app::gpu::UiScene;
use crate::app::ui_tests::app_with_real_tabs;

/// Stands in for Core: canned answers, and the list of what was asked.
#[derive(Default)]
pub(super) struct Stub {
    pub replies: HashMap<String, CallResult>,
    /// Actions asked that answer at once.
    pub sent: Vec<(String, Value)>,
    /// Slow reads asked of the window's worker; their replies are injected by a test.
    pub launched: Vec<(String, Value)>,
    pub context_requests: Vec<Value>,
}

impl Stub {
    pub(super) fn call(&mut self, name: &str, params: Value) -> CallResult {
        // A setting is answered by its key.
        let asked = match params["key"].as_str() {
            Some(key) => format!("{name} {key}"),
            None => name.to_owned(),
        };
        self.sent.push((name.to_owned(), params));
        self.replies.get(&asked).cloned().unwrap_or(Ok(Value::Null))
    }

    fn with(mut self, name: &str, reply: Value) -> Self {
        self.replies.insert(name.to_owned(), Ok(reply));
        self
    }
}

const MINUTE: u64 = 60_000;

fn host(id: &str, label: &str, extra: Value) -> Value {
    let mut host = json!({"host_id": id, "label": label, "host": format!("{label}.example"),
        "user": "ops", "state": "disconnected", "forwards_open": 0, "favorite": false});
    for (key, value) in extra.as_object().into_iter().flatten() {
        host[key] = value.clone();
    }
    host
}

fn prod() -> Value {
    json!({"name": "prod", "display": "prod", "color": "#C8463D", "protected": true})
}

fn hosts(list: &[Value]) -> Stub {
    Stub::default().with("host.list", Value::Array(list.to_vec()))
}

fn opened_with(stub: Stub) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    app.animations = false;
    app.window_focused = true;
    app.cx.quick.stub = Some(stub);
    show_quick(&mut app);
    app
}

/// The contexts have been read and there are none: until then an address is not run, since it
/// may be a context's name.
fn no_contexts(app: &mut App) {
    app.cx.quick.data.contexts_read = true;
}

fn show_quick(app: &mut App) {
    app.cx_show(Show {
        view: View::Quick,
        host_id: None,
        page: None,
        tab: None,
        group: None,
        new_host: false,
        text: None,
        refused: None,
    });
}

/// Panes of `host_id`, one per given pane id.
fn panes_on(app: &mut App, host_id: &str, label: &str, panes: &[&str]) {
    let rows: Vec<Value> = panes
        .iter()
        .map(|pane| {
            json!({"pane": pane, "session": pane, "title": "t", "tab": "t1",
                "host": format!("ops@{label}.example"),
                "saved_host": {"id": host_id, "label": label,
                    "endpoint": format!("ops@{label}.example")}})
        })
        .collect();
    app.panels
        .rows
        .append(&mut panels::pane_rows(&json!({"rows": rows})));
}

fn press(app: &mut App, mods: ModifiersState, key: WinitKey, text: Option<&str>) {
    app.modifiers = mods;
    app.cx_key(&key, text);
    app.modifiers = ModifiersState::empty();
}

fn named(app: &mut App, key: NamedKey) {
    press(app, ModifiersState::empty(), WinitKey::Named(key), None);
}

fn enter(app: &mut App, mods: ModifiersState) {
    press(app, mods, WinitKey::Named(NamedKey::Enter), None);
}

fn primary_mod() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    }
}

fn type_in(app: &mut App, words: &str) {
    text(app, words);
}

/// A scope word typed and followed by Space: the pill.
fn pill_in(app: &mut App, word: &str) {
    text(app, word);
    crate::app::cx::view::tests::named(app, NamedKey::Space);
}

fn sent(app: &App) -> &[(String, Value)] {
    &app.cx.quick.stub.as_ref().expect("stub").sent
}

fn launched(app: &App) -> &[(String, Value)] {
    &app.cx.quick.stub.as_ref().expect("stub").launched
}

/// The calls that would open, change or close something.
const ACTS: [&str; 9] = [
    "remote.open_session",
    "remote.open_typed",
    "remote.reopen_session",
    "kube.open_pane",
    "host.disconnect",
    "host.add",
    "host.edit",
    "host.typed_remove",
    "pane.focus",
];

fn acts(app: &App) -> Vec<(String, Value)> {
    sent(app)
        .iter()
        .filter(|(name, _)| ACTS.contains(&name.as_str()) || name == "connections.show")
        .cloned()
        .collect()
}

/// What Core answers. An address is read at once, so its answer is given and the field read
/// again, as the next key would.
fn answer(app: &mut App, name: &str, value: Value) {
    if name == "host.read_address" {
        let reply = match value["error"].as_object() {
            Some(e) => Err(ErrorBody::new(
                e["code"].as_str().unwrap_or_default(),
                e["message"].as_str().unwrap_or_default(),
            )),
            None => Ok(value),
        };
        let stub = app.cx.quick.stub.as_mut().expect("stub");
        stub.replies.insert(name.to_owned(), reply);
        read_address(app);
        flow::refresh(app);
        return;
    }
    assert!(
        app.cx_answered(name, &value),
        "{name} was not Quick Connect's"
    );
}

/// The words of the card, captions, row titles and second lines, in order.
fn listed(app: &App) -> Vec<String> {
    items(app)
        .iter()
        .filter_map(|item| match item {
            Item::Caption(title) => Some(format!("# {title}")),
            Item::Row(row) => Some(row.title.clone()),
            _ => None,
        })
        .collect()
}

fn row(app: &App, title: &str) -> Row {
    let items = items(app);
    rows::rows(&items)
        .find(|(_, row)| row.title == title)
        .map(|(_, row)| row.clone())
        .unwrap_or_else(|| panic!("no row {title}: {:?}", listed(app)))
}

fn chosen(app: &App) -> Target {
    let items = items(app);
    selected(app, &items).expect("a row").1.target.clone()
}

fn drawn(app: &App) -> Vec<String> {
    let mut scene = UiScene::default();
    draw(app, &mut scene, 1280.0, 720.0);
    scene.texts().iter().map(|t| t.text.clone()).collect()
}

fn says(app: &App, words: &str) -> bool {
    drawn(app).iter().any(|t| t == words)
}

fn now_ms() -> u64 {
    super::now()
}

#[test]
fn qc_opens_centred_and_takes_the_keyboard() {
    let app = opened_with(Stub::default());
    assert!(app.cx_open() && app.overlay == Overlay::QuickConnect);
    let [x, y, w, _] = card(1280.0, 720.0);
    assert_eq!((x, w), (340.0, 600.0));
    assert!(y > 0.0);
    assert_eq!(card(440.0, 720.0)[2], 408.0, "the window less 32");
    assert!(says(&app, PLACEHOLDER) && !says(&app, TITLE));
    for words in ["New Connection\u{2026}", "Manage Connections"] {
        assert!(says(&app, words), "{words}");
    }
    // With nothing to select no key does anything, so none is listed.
    for words in ["go", "split right", "details"] {
        assert!(!says(&app, words), "{words}");
    }
}

#[test]
fn return_on_an_open_host_goes_to_its_pane() {
    let mut app = opened_with(hosts(&[host("h1", "orders-db", json!({}))]));
    panes_on(&mut app, "h1", "orders-db", &["p7", "p8"]);
    assert_eq!(listed(&app), ["# Open now", "orders-db", "t", "t"]);
    let db = row(&app, "orders-db");
    assert_eq!(
        (db.subtitle.as_str(), db.action),
        ("2 panes", Some("Go to Pane"))
    );
    assert!(says(&app, "Go to Pane \u{23ce}"));
    enter(&mut app, ModifiersState::empty());
    assert_eq!(acts(&app), [("pane.focus".into(), json!({"pane": "p7"}))]);
    assert!(app.overlay == Overlay::None);
}

#[test]
fn return_on_a_closed_host_opens_a_new_tab() {
    let opened = json!({"last_opened_ms": 5});
    let mut app = opened_with(hosts(&[host("h1", "orders-api-1", opened)]));
    let pane = app.focused.clone();
    assert_eq!(
        row(&app, "orders-api-1").subtitle,
        "ops@orders-api-1.example"
    );
    assert!(says(&app, "Connect \u{23ce}"));
    enter(&mut app, ModifiersState::empty());
    let want = json!({"host_id": "h1", "pane": pane, "placement": "new_tab"});
    assert_eq!(acts(&app), [("remote.open_session".into(), want)]);
    assert!(app.overlay == Overlay::None);
}

#[test]
fn cmd_return_always_opens_a_tab_and_alt_return_always_splits_right() {
    for (mods, placement) in [(primary_mod(), "new_tab"), (ModifiersState::ALT, "split")] {
        let mut app = opened_with(hosts(&[host("h1", "db", json!({}))]));
        panes_on(&mut app, "h1", "db", &["p7"]);
        let pane = app.focused.clone();
        enter(&mut app, mods);
        let mut want = json!({"host_id": "h1", "pane": pane, "placement": placement});
        if placement == "split" {
            want["dir"] = json!("right");
        }
        assert_eq!(acts(&app), [("remote.open_session".into(), want)]);
    }
}

#[test]
fn a_refused_connect_keeps_the_card_and_says_why() {
    let mut stub = hosts(&[host("h1", "db", json!({"favorite": true}))]);
    stub.replies.insert(
        "remote.open_session".into(),
        Err(ErrorBody::new("busy", "too many sessions")),
    );
    let mut app = opened_with(stub);
    enter(&mut app, ModifiersState::empty());
    assert!(app.overlay == Overlay::QuickConnect);
    assert!(says(&app, "too many sessions"));
}

fn address(display: &str) -> Value {
    json!({"kind": "address", "display": display, "user": "deploy", "host": "10.0.4.41",
        "other_count": 0})
}

#[test]
fn qc_return_opens_a_new_tab_and_saves_nothing() {
    let mut app = opened_with(Stub::default());
    let pane = app.focused.clone();
    no_contexts(&mut app);
    type_in(&mut app, "deploy@10.0.4.41");
    // Asked at once, on no worker.
    assert_eq!(
        sent(&app).last(),
        Some(&(
            "host.read_address".into(),
            json!({"text": "deploy@10.0.4.41"})
        ))
    );
    answer(&mut app, "host.read_address", address("deploy@10.0.4.41"));
    let connect = row(&app, "Connect to deploy@10.0.4.41");
    assert_eq!(
        connect.subtitle,
        "Goes to its pane if open, or opens a new tab"
    );
    assert_eq!(
        row(&app, "Save as Host\u{2026}").subtitle,
        "Name it now, connect any time"
    );
    enter(&mut app, ModifiersState::empty());
    let want = json!({"text": "deploy@10.0.4.41", "pane": pane, "placement": "new_tab",
        "reuse": true});
    assert_eq!(acts(&app), [("remote.open_typed".into(), want)]);
    assert!(!sent(&app).iter().any(|(name, _)| name == "host.add"));
}

#[test]
fn the_row_that_saves_the_typed_address_asks_for_the_view() {
    let mut app = opened_with(Stub::default());
    no_contexts(&mut app);
    type_in(&mut app, "deploy@10.0.4.41");
    answer(&mut app, "host.read_address", address("deploy@10.0.4.41"));
    named(&mut app, NamedKey::ArrowDown);
    enter(&mut app, ModifiersState::empty());
    let want = json!({"view": "manage", "new_host": true, "text": "deploy@10.0.4.41"});
    assert_eq!(acts(&app), [("connections.show".into(), want)]);
}

#[test]
fn a_pasted_command_shows_read_as_chips_and_runs_as_pasted() {
    let line = "ssh -i ~/.ssh/ci -p 2222 -v -4 ops@10.0.4.41";
    let mut app = opened_with(Stub::default());
    type_in(&mut app, line);
    answer(
        &mut app,
        "host.read_address",
        json!({"kind": "command", "display": "ops@10.0.4.41:2222", "user": "ops",
            "host": "10.0.4.41", "port": 2222, "key_name": "ci", "other_count": 2,
            "identity_path": "/home/me/.ssh/ci"}),
    );
    let chips = [
        "user ops",
        "host 10.0.4.41",
        "port 2222",
        "key ci",
        "and 2 other options",
    ];
    assert!(items(&app).contains(&Item::ReadAs(chips.map(str::to_owned).to_vec())));
    assert!(says(&app, "Read as"));
    for chip in chips {
        assert!(says(&app, chip), "{chip}");
    }
    assert_eq!(
        row(&app, "Connect").subtitle,
        "Runs what you pasted, in a new tab"
    );
    let save = row(&app, "Save as Host\u{2026}");
    assert_eq!(save.subtitle, "With the port and key filled in");
    assert_eq!(save.target, Target::SaveAs(line.into()));
    enter(&mut app, ModifiersState::empty());
    assert_eq!(acts(&app)[0].1["text"], line);
    assert_eq!(acts(&app)[0].0, "remote.open_typed");
}

#[test]
fn an_unreadable_text_offers_no_connect_row() {
    let mut app = opened_with(Stub::default());
    type_in(&mut app, "two words");
    answer(
        &mut app,
        "host.read_address",
        json!({"error": {"code": "invalid_params", "message": "That is not an address."}}),
    );
    assert!(listed(&app).is_empty());
    assert!(says(&app, "That is not an address."));
    enter(&mut app, ModifiersState::empty());
    assert!(acts(&app).is_empty() && app.overlay == Overlay::QuickConnect);
}

#[test]
fn a_shell_command_typed_here_offers_no_connect_row() {
    let mut app = opened_with(Stub::default());
    type_in(&mut app, "ls -la");
    answer(
        &mut app,
        "host.read_address",
        json!({"kind": "command", "display": "a@ls", "user": "a", "host": "ls"}),
    );
    assert!(listed(&app).is_empty());
    enter(&mut app, ModifiersState::empty());
    assert!(acts(&app).is_empty() && app.overlay == Overlay::QuickConnect);
}

#[test]
fn an_address_that_is_a_saved_host_selects_it_instead() {
    let mut app = opened_with(hosts(&[
        host("h1", "first", json!({})),
        host("h2", "orders", json!({})),
    ]));
    type_in(&mut app, "ssh ops@orders.example");
    let mut reply = address("ops@orders.example");
    reply["user"] = json!("ops");
    reply["host"] = json!("orders.example");
    reply["saved_host_id"] = json!("h2");
    reply["saved_exact"] = json!(true);
    answer(&mut app, "host.read_address", reply);
    // The recent contexts could still hold a closer match.
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": []}),
    );
    assert_eq!(listed(&app), ["orders"]);
    assert_eq!(chosen(&app), Target::Host("h2".into()));
}

fn typed() -> Value {
    json!({"enabled": true, "hosts": [{"id": "t1", "display": "deploy@10.0.4.40",
        "key_name": "deploy_ed25519", "config_file": "/home/me/work.conf",
        "other_options": true, "replay": true, "last_ms": super::now() - 20 * MINUTE}]})
}

#[test]
fn a_typed_host_shows_not_saved_and_can_be_removed() {
    let mut app = opened_with(Stub::default().with("host.typed_list", typed()));
    let entry = row(&app, "deploy@10.0.4.40");
    assert_eq!(entry.subtitle, "You typed this, 20 minutes ago");
    assert_eq!(entry.badge, Some("Not saved"));
    assert_eq!(
        entry.selected_subtitle.as_deref(),
        Some("Typed \u{b7} key deploy_ed25519 \u{b7} config work.conf \u{b7} used other options")
    );
    for words in ["Save as Host\u{2026}", "Remove", "Connect \u{23ce}"] {
        assert!(says(&app, words), "{words}");
    }
    // Tab to Save as Host, then to Remove.
    named(&mut app, NamedKey::Tab);
    named(&mut app, NamedKey::Tab);
    app.cx.quick.stub.as_mut().expect("stub").replies.insert(
        "host.typed_list".into(),
        Ok(json!({"enabled": true, "hosts": []})),
    );
    enter(&mut app, ModifiersState::empty());
    assert_eq!(
        acts(&app),
        [("host.typed_remove".into(), json!({"id": "t1"}))]
    );
    assert!(!listed(&app).iter().any(|w| w.starts_with("deploy")));
}

#[test]
fn saving_a_typed_host_forgets_it_once_the_host_is_added() {
    let entry = json!({"enabled": true, "hosts": [{"id": "t1", "display": "deploy@10.0.4.40",
        "user": "deploy", "host": "10.0.4.40", "replay": true, "last_ms": 5}]});
    let mut app = opened_with(Stub::default().with("host.typed_list", entry));
    named(&mut app, NamedKey::Tab);
    enter(&mut app, ModifiersState::empty());
    let want = json!({"view": "manage", "new_host": true, "text": "deploy@10.0.4.40"});
    assert_eq!(acts(&app), [("connections.show".into(), want)]);
    let saved = json!([{"host_id": "h9", "label": "app", "host": "10.0.4.40", "user": "deploy"}]);
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies.insert("host.list".into(), Ok(saved));
    app.apply_events(json!([{"seq": 9_000, "kind": "host.added", "data": {"host_id": "h9"}}]));
    assert_eq!(
        acts(&app).last(),
        Some(&("host.typed_remove".into(), json!({"id": "t1"})))
    );
}

/// New Host gets every field of the remembered route, and the entry stays unless the saved host
/// goes exactly that way.
#[test]
fn save_as_host_carries_the_remembered_route_field_by_field() {
    let entry = |config: Value| {
        json!({"enabled": true, "hosts": [{"id": "t1", "display": "db", "host": "db",
            "user": "deploy", "port": 22, "jump": "bastion", "identity_file": "/k y/id",
            "config_file": config, "replay": true, "last_ms": 5}]})
    };
    let saved = |port: Value| {
        json!([{"host_id": "h9", "label": "db", "host": "db", "user": "deploy", "port": port,
            "identity_file": "/k y/id", "proxy_jump": "bastion"}])
    };
    for (config, port, removed, text) in [
        (
            json!("/c/work.conf"),
            json!(22),
            false,
            "ssh -p 22 -l deploy -i '/k y/id' -J bastion -F /c/work.conf db",
        ),
        (
            Value::Null,
            Value::Null,
            false,
            "ssh -p 22 -l deploy -i '/k y/id' -J bastion db",
        ),
        (
            Value::Null,
            json!(22),
            true,
            "ssh -p 22 -l deploy -i '/k y/id' -J bastion db",
        ),
    ] {
        let mut app = opened_with(Stub::default().with("host.typed_list", entry(config)));
        named(&mut app, NamedKey::Tab);
        enter(&mut app, ModifiersState::empty());
        assert_eq!(acts(&app)[0].1["text"], text);
        let stub = app.cx.quick.stub.as_mut().expect("stub");
        stub.replies.insert("host.list".into(), Ok(saved(port)));
        app.apply_events(json!([{"seq": 9_000, "kind": "host.added", "data": {"host_id": "h9"}}]));
        let gone = acts(&app).iter().any(|(n, _)| n == "host.typed_remove");
        assert_eq!(gone, removed, "{text}");
        // Core reads the line back as these very fields.
        let read = app.call("host.read_address", json!({"text": text}));
        assert_eq!(
            (
                &read["port"],
                &read["user"],
                &read["jump"],
                &read["identity_file"]
            ),
            (
                &json!(22),
                &json!("deploy"),
                &json!("bastion"),
                &json!("/k y/id")
            ),
            "{read}"
        );
    }
}

#[test]
fn cancel_on_a_signing_in_row_disconnects() {
    let mut app = opened_with(hosts(&[host(
        "h1",
        "staging-db",
        json!({"last_opened_ms": 5}),
    )]));
    app.conn.connecting.insert("h1".into());
    let db = row(&app, "staging-db");
    assert_eq!(db.subtitle, "Signing in for its forwards\u{2026}");
    assert!(db.spinner && says(&app, "Cancel"));
    named(&mut app, NamedKey::Tab);
    enter(&mut app, ModifiersState::empty());
    assert_eq!(
        acts(&app),
        [("host.disconnect".into(), json!({"host_id": "h1"}))]
    );
    assert!(app.conn.connecting.is_empty());
    assert!(!row(&app, "staging-db").spinner);
}

fn ended_box() -> Stub {
    let end = json!({"at_ms": super::now() - 2 * MINUTE, "reason": "no_answer", "pane": "p3"});
    hosts(&[host(
        "h1",
        "gpu-box",
        json!({"last_opened_ms": 5, "last_end": end}),
    )])
}

/// Retry into the pane the ssh ended in saves what is typed for the host first, or does not run.
#[test]
fn retry_into_an_ended_pane_stops_over_an_unsaved_field() {
    use crate::app::cx::panel::fields::Field;
    let mut app = opened_with(ended_box());
    app.panels
        .rows
        .append(&mut panels::pane_rows(&json!({"rows": [
        {"pane": "p3", "session": "s3", "title": "t", "host": "ops@gpu-box.example",
         "saved_host": {"id": "h1", "label": "gpu-box", "endpoint": "ops@gpu-box.example"},
         "ended": {"reason": "no_answer", "at_ms": 1, "host_id": "h1"}}]})));
    app.cx.panel.drafts.set("h1", Field::Port, "70000".into());
    named(&mut app, NamedKey::Tab);
    enter(&mut app, ModifiersState::empty());
    assert!(
        acts(&app).iter().all(|(n, _)| n == "connections.show"),
        "{:?}",
        acts(&app)
    );
    assert!(
        app.overlay != Overlay::None || app.connections_front(),
        "the field is come back to"
    );
}

#[test]
fn retry_and_show_output_on_an_ended_host() {
    let line = "ssh ended 2 minutes ago. Likely no answer.";
    // With its pane gone, Retry opens a new tab and there is no output to show.
    let mut app = opened_with(ended_box());
    let gpu = row(&app, "gpu-box");
    assert_eq!(gpu.subtitle, line);
    assert!(says(&app, "Retry") && !says(&app, "Show Output"));
    let pane = app.focused.clone();
    named(&mut app, NamedKey::Tab);
    enter(&mut app, ModifiersState::empty());
    let want = json!({"host_id": "h1", "pane": pane, "placement": "new_tab"});
    assert_eq!(acts(&app), [("remote.open_session".into(), want)]);
    // With the pane still there, Retry reconnects in it and Show Output goes to it.
    for (tabs, want) in [
        (1, vec!["remote.reopen_session", "pane.focus"]),
        (2, vec!["pane.focus"]),
    ] {
        let mut app = opened_with(ended_box());
        app.panels
            .rows
            .append(&mut panels::pane_rows(&json!({"rows": [
            {"pane": "p3", "session": "s3", "title": "t", "host": "ops@gpu-box.example",
             "saved_host": {"id": "h1", "label": "gpu-box", "endpoint": "ops@gpu-box.example"},
             "ended": {"reason": "no_answer", "at_ms": 1, "host_id": "h1"}}]})));
        assert!(says(&app, "Show Output"));
        for _ in 0..tabs {
            named(&mut app, NamedKey::Tab);
        }
        enter(&mut app, ModifiersState::empty());
        let names: Vec<_> = acts(&app).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, want);
        assert_eq!(acts(&app)[0].1, json!({"pane": "p3"}));
        assert!(app.overlay == Overlay::None);
    }
}

#[path = "quick_list_tests.rs"]
mod list;

#[path = "quick_beside_tests.rs"]
mod beside;

#[path = "scopes_tests.rs"]
mod scopes;

#[test]
fn no_part_of_a_long_reading_is_left_out_on_a_narrow_card() {
    let mut app = opened_with(Stub::default());
    app.viewport_size = (440, 700);
    type_in(&mut app, "ssh -J j -i k -v deploy@production.example");
    answer(
        &mut app,
        "host.read_address",
        json!({"kind": "command", "display": "deploy@production.example", "user": "deploy",
            "host": "production.example", "port": 2222, "key_name": "production-deploy-key",
            "jump": "ops@bastion.internal.example", "other_count": 2}),
    );
    let list = items(&app);
    let chips = list
        .iter()
        .find_map(|item| match item {
            Item::ReadAs(chips) => Some(chips.clone()),
            _ => None,
        })
        .expect("read as");
    assert!(chips.contains(&"through ops@bastion.internal.example".to_owned()));
    assert!(chips.contains(&"and 2 other options".to_owned()));
    let width = 424.0;
    let places = super::paint::chip_places(&chips, width);
    assert_eq!(places.len(), chips.len());
    assert!(
        places
            .iter()
            .all(|[left, _, w]| left + w <= width - 6.0 + 0.5),
        "{places:?}"
    );
    assert!(places.iter().any(|p| p[1] > 0.0), "it takes a further line");
    // Every chip is drawn, on a line tall enough for them all.
    let shown = drawn(&app);
    for chip in &chips {
        let word = chip.split(' ').next().expect("word");
        assert!(
            shown.iter().any(|t| t.starts_with(word)),
            "{chip}: {shown:?}"
        );
    }
    let spoken = app.cx_accessible().rows;
    assert!(
        spoken
            .iter()
            .any(|r| r.1.contains("through ops@bastion.internal.example"))
    );
}

/// A Kubernetes pane asked for by a card that was closed meanwhile: its failure is said in the
/// window, its success closes nothing else, and another context chosen meanwhile still opens.
#[test]
fn a_kubernetes_answer_after_the_card_closed_is_said_and_closes_nothing() {
    let asked_for = || {
        let mut app = opened_with(Stub::default());
        answer(
            &mut app,
            "kube.contexts",
            json!({"contexts": [], "recent": [
                {"context": "staging-eu", "namespace": "payments", "last_ms": 5}]}),
        );
        enter(&mut app, ModifiersState::empty());
        assert!(launched(&app).iter().any(|(n, _)| n == "kube.open_pane"));
        let n = app.cx.quick.opening_kube.expect("under way");
        app.cx_reset_for_test();
        (app, crate::app::cx::requests::tag("quick-kube", n))
    };
    let (mut app, tag) = asked_for();
    let mut refused = json!({"error": {"code": "denied", "message": "no kubectl"}});
    crate::app::cx::requests::attach(&mut refused, &tag);
    assert!(app.cx_answered("kube.open_pane", &refused));
    assert!(
        app.notices
            .latest()
            .is_some_and(|n| n.text.to_lowercase().contains("no kubectl")),
        "{:?}",
        app.notices.latest().map(|n| n.text.clone())
    );
    // The palette's own choice of another context is asked, though the first is still out.
    let (mut app, _) = asked_for();
    app.set_overlay(Overlay::Palette);
    let other = Target::Kube {
        context: "dev".into(),
        namespace: None,
    };
    act::connect(&mut app, &other, How::Return);
    let asked = launched(&app);
    assert_eq!(
        asked.iter().filter(|(n, _)| n == "kube.open_pane").count(),
        2,
        "{asked:?}"
    );
    // What is up by now stays up.
    let (mut app, tag) = asked_for();
    app.cx_show(Show {
        view: View::Manage,
        host_id: None,
        page: None,
        tab: None,
        group: None,
        new_host: false,
        text: None,
        refused: None,
    });
    let mut opened = json!({"pane": "p7"});
    crate::app::cx::requests::attach(&mut opened, &tag);
    assert!(app.cx_answered("kube.open_pane", &opened));
    // The page was asked for after the launch: the answer does not take it away.
    assert!(app.connections_front());
}

#[test]
fn a_config_file_and_a_trailing_command_are_among_the_chips() {
    let reply = json!({"kind": "command", "display": "ops@h.example", "user": "ops",
        "host": "h.example", "config_file": "/srv/team/ssh_config", "remote_command": true});
    let Read::Is(address) = address_from(&reply) else {
        panic!("read");
    };
    assert_eq!(
        address.chips,
        [
            "user ops",
            "host h.example",
            "config ssh_config",
            "runs a command"
        ]
    );
}

/// An answer that arrives while the card fades out belongs to no card: it is said.
#[test]
fn a_kubernetes_answer_during_the_closing_fade_is_said_in_the_window() {
    let mut app = opened_with(Stub::default());
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": [
            {"context": "staging-eu", "namespace": "payments", "last_ms": 5}]}),
    );
    enter(&mut app, ModifiersState::empty());
    let n = app.cx.quick.opening_kube.expect("under way");
    (app.animations, app.reduced_motion) = (true, false);
    app.cx_reset_for_test();
    assert_eq!(app.overlay, Overlay::QuickConnect, "still fading");
    let mut refused = json!({"error": {"code": "denied", "message": "no kubectl"}});
    let tag = crate::app::cx::requests::tag("quick-kube", n);
    crate::app::cx::requests::attach(&mut refused, &tag);
    assert!(app.cx_answered("kube.open_pane", &refused));
    let said = app.notices.latest().map(|n| n.text.clone());
    assert!(said.is_some(), "nothing was said");
}

/// Every scrolling list of the window, scrolled to its end: Return acts on a row that shows.
#[path = "wheel_tests.rs"]
mod wheel;

#[path = "reuse_tests.rs"]
mod reuse;

#[path = "gaps_tests.rs"]
mod gaps;

#[path = "rules_quick_tests.rs"]
mod rules_quick;

#[path = "rules_lists_tests.rs"]
mod rules_lists;

#[test]
fn quick_connect_over_a_page_shows_the_pane_it_opened() {
    let mut app = opened_with(
        hosts(&[host("h1", "web", json!({}))]).with("remote.open_session", json!({"pane":"p7"})),
    );
    app.cx_reset_for_test();
    app.show_connections_for_test();
    show_quick(&mut app);
    no_contexts(&mut app);
    type_in(&mut app, "web");
    enter(&mut app, ModifiersState::empty());
    assert!(
        acts(&app).iter().any(|(n, _)| n == "remote.open_session"),
        "{:?}",
        acts(&app)
    );
    assert!(!app.page_front(), "the page stays over the new pane");
}
