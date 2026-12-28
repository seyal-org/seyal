//! The pages and tabs against a stand-in for Core: what each call would answer is given, and
//! every call asked is recorded.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::*;
use crate::app::backend::CallResult;
use crate::app::ui_tests::app_with_real_tabs;

/// Stands in for Core. A reply is keyed by the action, or by `action host` when one is given.
#[derive(Default)]
pub(super) struct Stub {
    pub replies: HashMap<String, CallResult>,
    pub sent: Vec<(String, Value)>,
    pub launched: Vec<(String, Value)>,
    /// Keep the reads unanswered, for the test to answer.
    pub held: bool,
    pub out: Vec<(String, Value, Value)>,
}

/// The reads a page asks the worker for: answered at once, or kept when the stub holds them.
pub(super) fn read(app: &mut App, name: &str, params: &Value, asked: &Value) -> bool {
    let (held, reply) = {
        let mut state = app.cx.pages.0.borrow_mut();
        let Some(stub) = state.stub.as_mut() else {
            return false;
        };
        let mut reply = stub.call(name, params.clone());
        // As a service that lists rules only host by host answers.
        if name == "forward.rule_list" && params["host_id"].is_null() {
            let why = seyal_protocol::ErrorBody::new("invalid_params", "missing host_id");
            reply = Err(why);
        }
        if stub.held {
            stub.out
                .push((name.to_owned(), reply_of(reply.clone()), asked.clone()));
        }
        (stub.held, reply)
    };
    if !held {
        deliver(app, name, reply_of(reply), asked);
    }
    true
}

fn reply_of(reply: CallResult) -> Value {
    reply.unwrap_or_else(|e| json!({"error": {"code": e.code, "message": e.message}}))
}

/// The reply as the window's worker sends it back.
fn deliver(app: &mut App, name: &str, mut reply: Value, asked: &Value) {
    crate::app::cx::requests::attach(&mut reply, asked);
    answered(app, name, &reply);
}

impl Stub {
    pub(super) fn call(&mut self, name: &str, params: Value) -> CallResult {
        let by_host = params["host_id"]
            .as_str()
            .map(|host| format!("{name} {host}"))
            .filter(|key| self.replies.contains_key(key));
        self.sent.push((name.to_owned(), params));
        self.replies
            .get(by_host.as_deref().unwrap_or(name))
            .cloned()
            .unwrap_or(Ok(Value::Null))
    }

    fn with(mut self, name: &str, reply: Value) -> Self {
        self.replies.insert(name.to_owned(), Ok(reply));
        self
    }
}

const AREA: UiRect = [300.0, 90.0, 900.0, 700.0];

fn host(id: &str, label: &str, state: &str, rules: u64) -> Value {
    json!({"host_id": id, "label": label, "host": format!("{label}.example"), "user": "ops",
        "state": state, "forward_rules": rules, "forwards_open": 0})
}

fn rules_one() -> Value {
    json!([
        {"rule_id": "r1", "kind": "local", "listen_port": 5432, "target_host": "127.0.0.1",
         "target_port": 5432, "label": "Orders database", "state": "open", "forward_id": "f1"},
        {"rule_id": "r2", "kind": "local", "listen_port": 8080, "target_host": "10.0.4.50",
         "target_port": 80, "label": "Admin page", "state": "closed"},
        {"rule_id": "r3", "kind": "local", "listen_port": 3000, "target_host": "127.0.0.1",
         "target_port": 3000, "label": "Metrics", "state": "failed",
         "last_error": "local port 3000 is already in use by node (pid 4121)"}
    ])
}

fn rules_two() -> Value {
    json!([
        {"rule_id": "r1", "kind": "reverse", "listen_port": 9000, "target_host": "127.0.0.1",
         "target_port": 3000, "state": "closed"},
        {"rule_id": "r2", "kind": "dynamic", "listen_port": 1080, "state": "closed"}
    ])
}

fn grants() -> Value {
    let later = now_ms() / 1000 + 48 * 60 + 30;
    json!([{"token_id": "t1", "label": "deploy-bot", "active": true, "hosts": ["h1"],
        "families": ["exec", "forward"], "protected": true, "expires": later,
        "remote": {"hosts": "listed", "kube_contexts": "none",
            "host_can": ["exec", "forward", "connect"], "kube_can": [],
            "destination_can": [], "destinations": []}}])
}

fn stub() -> Stub {
    Stub::default()
        .with(
            "host.list",
            json!([
                host("h1", "orders-db", "connected", 3),
                host("h2", "staging-web", "disconnected", 2),
                host("h3", "bastion", "disconnected", 0),
            ]),
        )
        .with("forward.rule_list h1", rules_one())
        .with("forward.rule_list h2", rules_two())
        .with("forward.list", json!([]))
        .with("token.list", grants())
}

fn app_with(stub: Stub) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1488, 846);
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    app.animations = false;
    app.cx.pages.0.borrow_mut().stub = Some(stub);
    app.cx.pages.0.borrow_mut().area = AREA;
    app
}

fn app() -> App {
    app_with(stub())
}

/// The page as a frame shows it: what it lacks is asked, and the stand-in answers at once.
fn page(app: &mut App, page: Page) -> Vec<Line> {
    let scope = Scope::Page(page);
    show(app, &scope);
    reads::wanted(app, &scope);
    lines(app, &scope)
}

fn tab(app: &mut App, host: &str, tab: Tab) -> Vec<Line> {
    let scope = Scope::Tab(host.to_owned(), tab);
    show(app, &scope);
    reads::wanted(app, &scope);
    lines(app, &scope)
}

fn words(lines: &[Line]) -> Vec<String> {
    lines.iter().map(Line::words).collect()
}

fn sent(app: &App) -> Vec<(String, Value)> {
    app.cx.pages.0.borrow().stub.as_ref().unwrap().sent.clone()
}

fn launched(app: &App) -> Vec<(String, Value)> {
    let state = app.cx.pages.0.borrow();
    state.stub.as_ref().unwrap().launched.clone()
}

fn asked(app: &App, name: &str) -> Vec<Value> {
    sent(app)
        .into_iter()
        .filter(|(n, _)| n == name)
        .map(|(_, p)| p)
        .collect()
}

/// The control whose spoken words are `spoken`, run as a press would.
fn press(app: &mut App, lines: &[Line], spoken: &str) {
    let cmd = lines
        .iter()
        .flat_map(|l| &l.controls)
        .find(|c| c.spoken == spoken)
        .unwrap_or_else(|| panic!("no control {spoken}: {:?}", words(lines)))
        .cmd
        .clone();
    run(app, cmd, AREA);
}

fn key(app: &mut App, page: Page, key: NamedKey) -> bool {
    super::key(app, page, &WinitKey::Named(key))
}

#[test]
fn a_page_lists_every_host_and_a_tab_only_its_own() {
    let mut app = app();
    let all = words(&page(&mut app, Page::Forwards));
    assert!(all.contains(&"orders-db, heading".to_owned()), "{all:?}");
    assert!(all.contains(&"staging-web, heading".to_owned()), "{all:?}");
    assert!(!all.iter().any(|w| w.starts_with("bastion")), "{all:?}");
    let one = words(&tab(&mut app, "h2", Tab::Forwards));
    assert!(
        !one.iter().any(|w| w.contains("Orders database")),
        "{one:?}"
    );
    assert!(!one.iter().any(|w| w.ends_with("heading")), "{one:?}");
    assert_eq!(one.len(), 3, "{one:?}");
    assert_eq!(one[2], FOOTER_NOTE);
    let none = words(&tab(&mut app, "h3", Tab::Forwards));
    assert!(none[0].starts_with(NO_FORWARDS), "{none:?}");
    assert_eq!(
        words(&tab(&mut app, "h2", Tab::Agents)),
        [
            format!(
                "{NO_AGENT} on {} can reach this host.",
                crate::app::cx::forward_form::this_machine_inside()
            ),
            PANES_TOO.to_owned(),
            ELSEWHERE.to_owned()
        ]
    );
}

#[test]
fn forward_rows_read_as_sentences_for_local_reverse_and_socks() {
    let mut app = app();
    let all = words(&page(&mut app, Page::Forwards));
    let me = forward_form::this_machine();
    let inside = forward_form::this_machine_inside();
    for line in [
        format!("Orders database, {me} 5432 \u{2192} orders-db 5432, Open"),
        format!("Admin page, {me} 8080 \u{2192} 10.0.4.50 port 80, by way of orders-db, Off"),
        format!("Metrics, {me} 3000 \u{2192} orders-db 3000, Port in use"),
        format!("Remote port 9000, staging-web 9000 \u{2192} {inside} 3000, Off"),
        format!("SOCKS 1080, SOCKS proxy on {inside} 1080, through staging-web, Off"),
    ] {
        assert!(all.contains(&line), "{line}: {all:?}");
    }
}

#[test]
fn a_port_in_use_names_the_holder_when_core_does() {
    let mut app = app();
    let all = words(&page(&mut app, Page::Forwards));
    let inside = forward_form::this_machine_inside();
    let note = format!("Port 3000 on {inside} is held by node, process 4121. Stop it, or");
    assert!(all.contains(&note), "{all:?}");
    let unnamed = json!([{"rule_id": "r1", "kind": "local", "listen_port": 3000,
        "target_port": 3000, "state": "failed",
        "last_error": "local port 3000 is already in use"}]);
    let mut app = app_with(stub().with("forward.rule_list h1", unnamed));
    let all = words(&page(&mut app, Page::Forwards));
    let note = format!("Port 3000 on {inside} is in use. Stop what holds it, or");
    assert!(all.contains(&note), "{all:?}");
    // Another failure is not a port held: Core's words show as they are.
    let other = json!([{"rule_id": "r1", "kind": "local", "listen_port": 3000,
        "target_port": 3000, "state": "failed", "last_error": "forward refused"}]);
    let mut app = app_with(stub().with("forward.rule_list h1", other));
    let all = words(&page(&mut app, Page::Forwards));
    assert!(all.contains(&"forward refused".to_owned()), "{all:?}");
}

#[test]
fn use_another_port_opens_the_sentence_on_the_port() {
    let mut app = app();
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, "use another port");
    let form = app.form.as_ref().expect("the edit form");
    assert_eq!(form.action, "forward.rule_edit");
    assert_eq!(form.fields[form.focus].key, "listen_port");
}

#[test]
fn the_switch_opens_and_closes_the_rule() {
    let mut app = app();
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, "Orders database, switch, on");
    press(&mut app, &lines, "Admin page, switch, off");
    assert_eq!(
        launched(&app),
        [
            ("forward.close".to_owned(), json!({"forward_id": "f1"})),
            (
                "forward.open".to_owned(),
                json!({"host_id": "h1", "rule_id": "r2"})
            ),
        ]
    );
    // A host that is not connected signs in first; the rule opens once it is.
    press(&mut app, &lines, "SOCKS 1080, switch, off");
    assert_eq!(
        launched(&app)[2],
        ("host.connect".to_owned(), json!({"host_id": "h2"}))
    );
    {
        let mut state = app.cx.pages.0.borrow_mut();
        let stub = state.stub.as_mut().unwrap();
        stub.replies.insert(
            "host.list".to_owned(),
            Ok(json!([host("h2", "staging-web", "connected", 2)])),
        );
    }
    answered(&mut app, "host.connect", &json!({"state": "connected"}));
    assert_eq!(
        launched(&app)[3],
        (
            "forward.open".to_owned(),
            json!({"host_id": "h2", "rule_id": "r2"})
        )
    );
}

/// A switch pressed on a host whose sign-in failed is the person asking again; while the sign-in
/// runs, the host says so everywhere.
#[test]
fn a_switch_on_a_host_that_failed_signs_in_again_with_force() {
    let failed = json!([{"host_id": "h2", "label": "staging-web", "host": "staging-web.example",
        "user": "ops", "state": "auth_failed", "forward_rules": 2, "forwards_open": 0,
        "error": {"code": "auth_failed", "message": "denied"}}]);
    let mut app = app_with(stub().with("host.list", failed));
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, "SOCKS 1080, switch, off");
    assert_eq!(
        launched(&app),
        [(
            "host.connect".to_owned(),
            json!({"host_id": "h2", "force": true})
        )]
    );
    assert!(app.conn.connecting.contains("h2"));
    let error = json!({"error": {"code": "auth_failed", "message": "denied"}});
    answered(&mut app, "host.connect", &error);
    assert!(app.conn.connecting.is_empty());
}

/// The Activity page shows what Core recorded, through the real action: a refused open is
/// recorded too, and no ssh runs for it.
#[test]
fn the_activity_page_reads_the_record_through_core() {
    let dir = crate::test_support::unique_dir("activity-page");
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
    let lines = words(&page(&mut app, Page::Activity));
    assert!(
        lines
            .iter()
            .any(|w| w.starts_with("You, ") && w.contains("Opened a pane, Failed")),
        "{lines:?}"
    );
    drop(app);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn keyboard_reaches_the_switch_and_the_menu() {
    let mut app = app();
    page(&mut app, Page::Forwards);
    assert!(key(&mut app, Page::Forwards, NamedKey::Enter));
    assert_eq!(launched(&app)[0].0, "forward.close");
    key(&mut app, Page::Forwards, NamedKey::ArrowRight);
    key(&mut app, Page::Forwards, NamedKey::Enter);
    let popup = app.cx.pages.0.borrow().popup.clone().expect("the menu");
    let items: Vec<&str> = popup.items.iter().map(|i| i.0.as_str()).collect();
    assert_eq!(items, ["Edit", "Open in Browser", "Remove Rule"]);
    assert!(key(&mut app, Page::Forwards, NamedKey::Escape));
    assert!(app.cx.pages.0.borrow().popup.is_none());
    assert!(!key(&mut app, Page::Forwards, NamedKey::Tab));
    assert!(!key(&mut app, Page::Forwards, NamedKey::Escape));
}

#[test]
fn a_click_on_the_drawn_switch_is_the_switch() {
    let mut app = app();
    let lines = page(&mut app, Page::Forwards);
    let placed = paint::place(&lines, AREA, 0.0);
    let (at, _) = placed
        .iter()
        .zip(&lines)
        .find(|(_, l)| l.words().starts_with("Admin page"))
        .unwrap();
    let [x, y, w, h] = at.controls[0];
    assert!(super::click(
        &mut app,
        Page::Forwards,
        [x + w * 0.5, y + h * 0.5]
    ));
    assert_eq!(launched(&app)[0].0, "forward.open");
}

#[test]
fn new_forward_asks_for_the_host_on_the_page_and_names_it_in_a_tab() {
    let mut app = app();
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, NEW_FORWARD);
    let popup = app.cx.pages.0.borrow().popup.clone().expect("hosts");
    assert_eq!(popup.items.len(), 3);
    key(&mut app, Page::Forwards, NamedKey::Enter);
    let form = app.form.as_ref().expect("the form");
    assert_eq!(form.title, "New Forward on orders-db");
    app.form = None;
    let lines = tab(&mut app, "h2", Tab::Forwards);
    press(&mut app, &lines, NEW_FORWARD);
    assert_eq!(
        app.form.as_ref().unwrap().title,
        "New Forward on staging-web"
    );
}

fn field<'a>(app: &'a mut App, key: &str) -> &'a mut crate::app::form::Field {
    let form = app.form.as_mut().unwrap();
    form.fields.iter_mut().find(|f| f.key == key).unwrap()
}

#[test]
fn the_sentence_form_builds_the_three_kinds_and_never_exposes() {
    let mut app = app();
    app.form = Some(forward_form::new_form("h1", "orders-db"));
    field(&mut app, "listen_port").text = "8080".into();
    field(&mut app, "target_port").text = "80".into();
    field(&mut app, "target_host").text = "10.0.4.50".into();
    let local = forward_form::params(app.form.as_ref().unwrap());
    assert_eq!(
        local,
        json!({"host_id": "h1", "kind": "local", "listen_port": 8080, "target_port": 80,
            "target_host": "10.0.4.50", "auto_start": false})
    );
    // Another kind has other fields; what was typed comes back with them.
    let kind = |app: &mut App, option: usize| {
        app.form.as_mut().unwrap().select(0, option);
    };
    kind(&mut app, 1);
    let reverse = forward_form::params(app.form.as_ref().unwrap());
    assert_eq!(
        reverse,
        json!({"host_id": "h1", "kind": "reverse", "listen_port": 8080, "target_port": 80,
            "auto_start": false})
    );
    kind(&mut app, 2);
    let socks = forward_form::params(app.form.as_ref().unwrap());
    assert_eq!(
        socks,
        json!({"host_id": "h1", "kind": "dynamic", "listen_port": 8080, "auto_start": false})
    );
    kind(&mut app, 0);
    assert_eq!(forward_form::params(app.form.as_ref().unwrap()), local);
    let help = forward_form::help("local", "orders-db");
    assert!(help.starts_with("Leave the machine empty for orders-db itself."));
    for value in [local, reverse, socks] {
        assert!(value.get("expose").is_none());
    }
}

#[test]
fn a_bad_port_is_refused_in_place() {
    let mut app = app();
    app.form = Some(forward_form::new_form("h1", "orders-db"));
    field(&mut app, "listen_port").text = "70000".into();
    field(&mut app, "target_port").text = "80".into();
    let form = app.form.as_mut().unwrap();
    assert!(!form.validate());
    assert_eq!(
        form.fields[form.focus].error.as_deref(),
        Some(forward_form::PORT_ERROR)
    );
    // A low port is allowed, with its note.
    form.key(crate::app::form::FormKey::SelectAll);
    form.key(crate::app::form::FormKey::Text("80".into()));
    let listen = form.fields.iter().find(|f| f.key == "listen_port").unwrap();
    assert_eq!(listen.help.as_deref(), Some(forward_form::PORT_NOTE));
    assert!(form.validate());
}

#[test]
fn save_and_turn_on_adds_then_opens() {
    let (mut live, _) = app_with_real_tabs(1);
    let added = live.call(
        "host.add",
        json!({"label": "orders-db", "host": "orders-db.example", "user": "ops"}),
    );
    let id = added["host_id"].as_str().expect("host").to_owned();
    // Save only.
    live.cx.pages.0.borrow_mut().stub =
        Some(Stub::default().with("host.list", json!([host(&id, "orders-db", "connected", 1)])));
    let fill = |listen: &str| {
        let mut form = forward_form::new_form(&id, "orders-db");
        for f in &mut form.fields {
            match f.key.as_str() {
                "listen_port" => f.text = listen.into(),
                "target_port" => f.text = "3000".into(),
                _ => {}
            }
        }
        form
    };
    let mut form = fill("48650");
    form.focus = form.also_stop().unwrap();
    assert_eq!(
        form.key(crate::app::form::FormKey::Enter),
        crate::app::form::Outcome::Submit
    );
    live.forward_form_run(form);
    let kept = live.call("forward.rule_list", json!({"host_id": id}));
    assert_eq!(kept.as_array().map(Vec::len), Some(1), "{kept}");
    assert!(launched(&live).is_empty());
    // Return on a field is the primary button.
    let mut form = fill("48651");
    assert_eq!(
        form.key(crate::app::form::FormKey::Enter),
        crate::app::form::Outcome::Submit
    );
    live.forward_form_run(form);
    let kept = live.call("forward.rule_list", json!({"host_id": id}));
    assert_eq!(kept.as_array().map(Vec::len), Some(2), "{kept}");
    let rule = kept[1]["rule_id"].clone();
    assert_eq!(
        launched(&live),
        [(
            "forward.open".to_owned(),
            json!({"host_id": id, "rule_id": rule})
        )]
    );
}

fn key_list() -> Value {
    json!({"dir": "/nowhere/.ssh", "keys": [
        {"file": "/nowhere/.ssh/id_ed25519", "type": "ed25519", "in_agent": true,
         "passphrase": "set", "hosts": [1, 2, 3, 4, 5, 6, 7, 8]},
        {"file": "/nowhere/.ssh/deploy_ed25519", "type": "ed25519", "in_agent": false,
         "passphrase": "set", "hosts": [1]},
        {"file": "/nowhere/.ssh/legacy_rsa", "type": "rsa", "in_agent": false,
         "passphrase": "none", "hosts": []}
    ], "agents": []})
}

#[test]
fn keys_show_loaded_not_loaded_and_no_passphrase() {
    let mut app = app();
    let reading = words(&page(&mut app, Page::Keys));
    assert_eq!(reading[1], READING_KEYS);
    answered(&mut app, "sshkey.list", &key_list());
    let all = words(&page(&mut app, Page::Keys));
    assert!(all[0].starts_with("SSH Keys in "), "{all:?}");
    assert!(all[1].starts_with("id_ed25519, Loaded, "), "{all:?}");
    assert!(
        all[2].starts_with("deploy_ed25519, Not loaded, "),
        "{all:?}"
    );
    assert!(all[3].starts_with("legacy_rsa, No passphrase, "), "{all:?}");
    assert_eq!(all[4], KEYS_NOTE);
    let lines = page(&mut app, Page::Keys);
    press(&mut app, &lines, "Key actions: legacy_rsa");
    let popup = app.cx.pages.0.borrow().popup.clone().unwrap();
    assert_eq!(popup.items[0].0, LOAD);
    assert_eq!(popup.items[1].0, INSTALL);
}

#[test]
fn used_by_counts_are_worded() {
    let mut app = app();
    answered(&mut app, "sshkey.list", &key_list());
    let all = words(&page(&mut app, Page::Keys));
    assert!(all[1].ends_with("Used by 8 hosts \u{b7} has a passphrase"));
    assert!(all[2].ends_with("Used by 1 host \u{b7} has a passphrase"));
    assert!(all[3].ends_with("Used by no host"));
}

#[test]
fn the_keys_page_never_reads_a_key_file() {
    let mut app = app();
    answered(&mut app, "sshkey.list", &key_list());
    let lines = page(&mut app, Page::Keys);
    press(&mut app, &lines, "Load Key\u{2026}: deploy_ed25519");
    press(&mut app, &lines, CREATE_KEY);
    for (name, _) in sent(&app) {
        assert!(name.starts_with("sshkey."), "{name}");
    }
    let calls: Vec<String> = sent(&app).into_iter().map(|c| c.0).collect();
    assert_eq!(calls, ["sshkey.add_to_agent", "sshkey.generate"]);
}

#[test]
fn install_on_host_picks_the_host_and_asks_for_the_card() {
    let mut app = app();
    // The page is only ever shown by the view, which the card sits over.
    app.overlay = crate::app::Overlay::ConnectionsView;
    answered(&mut app, "sshkey.list", &key_list());
    let lines = page(&mut app, Page::Keys);
    press(&mut app, &lines, "Install on Host\u{2026}: id_ed25519");
    key(&mut app, Page::Keys, NamedKey::ArrowDown);
    key(&mut app, Page::Keys, NamedKey::Enter);
    assert_eq!(
        app.cx.card,
        Some(crate::app::cx::cards::Card::InstallKey {
            host_id: "h2".into(),
            key: Some("/nowhere/.ssh/id_ed25519".into()),
        })
    );
}

fn records() -> Value {
    let at = now_ms() - 4 * 60_000;
    json!({"damaged": 2, "entries": [
        {"seq": 9, "time_ms": at, "action": "host.exec", "host_label": "orders-db",
         "caller": {"kind": "agent", "grant": "t1"}, "command": "df -h /var/lib/postgresql",
         "output": "SECRET-OUTPUT", "input": "SECRET-INPUT", "outcome": {"status": 0}},
        {"seq": 8, "time_ms": at, "action": "host.copy_to", "host_label": "orders-db",
         "caller": {"kind": "person"},
         "command": "upload /home/me/ledger-2026-12.sql -> /srv/inbox",
         "outcome": {"status": 0}},
        {"seq": 7, "time_ms": at, "action": "host.exec", "host_label": "orders-db",
         "caller": {"kind": "agent", "grant": "t1"}, "command": "systemctl restart orders",
         "outcome": {"status": 1}},
        {"seq": 6, "time_ms": at, "action": "forward.open", "host_label": "orders-db",
         "caller": {"kind": "person"}, "command": "-L 5432:127.0.0.1:5432",
         "outcome": {"ok": true}},
        {"seq": 5, "time_ms": at, "action": "remote.open_session", "host_label": "staging-web",
         "caller": {"kind": "person"}, "command": "ssh ops@staging-web",
         "outcome": {"uncertain": true}},
        {"seq": 4, "time_ms": at, "action": "host.copy_from", "host_label": "staging-web",
         "caller": {"kind": "person"}, "command": "download /srv/out/report.csv -> /tmp/x",
         "outcome": {"error": "io"}},
        {"seq": 3, "time_ms": at, "action": "host.check", "host_label": "staging-web",
         "caller": {"kind": "person"}, "command": "true", "outcome": {"status": 0}},
        {"seq": 2, "time_ms": at, "action": "host.install_key", "host_label": "staging-web",
         "caller": {"kind": "person"}, "command": "ssh-copy-id x", "outcome": {"status": 0}}
    ]})
}

fn activity_app() -> App {
    app_with(stub().with("activity.remote_list", records()))
}

#[test]
fn activity_filters_by_caller_and_words_each_kind() {
    let mut app = activity_app();
    let all = words(&page(&mut app, Page::Activity));
    for line in [
        "deploy-bot, orders-db, df -h /var/lib/postgresql, Done, 4 minutes ago",
        "You, orders-db, Uploaded ledger-2026-12.sql to /srv/inbox, Done, 4 minutes ago",
        "deploy-bot, orders-db, systemctl restart orders, Failed, exit 1, 4 minutes ago",
        "You, orders-db, Turned on forward 5432, Done, 4 minutes ago",
        "You, staging-web, Opened a pane, Uncertain, 4 minutes ago",
        "You, staging-web, Downloaded report.csv, Failed, 4 minutes ago",
        "You, staging-web, Tested the connection, Done, 4 minutes ago",
        "You, staging-web, Installed a key, Done, 4 minutes ago",
        "2 records could not be read",
    ] {
        assert!(all.contains(&line.to_owned()), "{line}: {all:?}");
    }
    assert_eq!(asked(&app, "activity.remote_list"), [json!({"limit": 100})]);
    let lines = page(&mut app, Page::Activity);
    press(&mut app, &lines, "Agents");
    page(&mut app, Page::Activity);
    let lines = page(&mut app, Page::Activity);
    press(&mut app, &lines, "Me");
    page(&mut app, Page::Activity);
    assert_eq!(
        asked(&app, "activity.remote_list")[1..],
        [
            json!({"caller": "agent", "limit": 100}),
            json!({"caller": "person", "limit": 100})
        ]
    );
    let one = words(&tab(&mut app, "h1", Tab::Activity));
    assert!(one.len() > 1, "{one:?}");
    assert_eq!(
        asked(&app, "activity.remote_list").last().unwrap()["host_id"],
        "h1"
    );
}

#[test]
fn the_activity_search_narrows_loaded_rows_and_calls_nothing() {
    let mut app = activity_app();
    page(&mut app, Page::Activity);
    let before = sent(&app).len();
    for c in ["S", "Y", "s"] {
        assert!(super::key(
            &mut app,
            Page::Activity,
            &WinitKey::Character(c.into())
        ));
    }
    let shown = words(&page(&mut app, Page::Activity));
    assert_eq!(shown.len(), 3, "{shown:?}");
    assert!(shown[1].contains("systemctl"));
    assert_eq!(sent(&app).len(), before, "typing asks nothing");
    assert!(key(&mut app, Page::Activity, NamedKey::Backspace));
    assert!(key(&mut app, Page::Activity, NamedKey::Escape));
    assert_eq!(words(&page(&mut app, Page::Activity)).len(), 10);
    // More than the field holds is not cut to fit.
    assert!(text(&mut app, Page::Activity, &"x".repeat(5000)));
    assert_eq!(words(&page(&mut app, Page::Activity)).len(), 10);
    assert!(text(&mut app, Page::Activity, "nothing-like-this"));
    let shown = words(&page(&mut app, Page::Activity));
    assert_eq!(shown[1], "Nothing matches.");
}

#[test]
fn activity_never_shows_output_or_pane_input() {
    let mut app = activity_app();
    let lines = page(&mut app, Page::Activity);
    let all = format!("{lines:?}");
    assert!(!all.contains("SECRET"), "{all}");
    let mut empty = app_with(stub().with("activity.remote_list", json!({"entries": []})));
    assert_eq!(words(&page(&mut empty, Page::Activity))[1], NOTHING_RAN);
}

#[test]
fn export_copies_every_page_as_json_lines() {
    let mut app = activity_app();
    {
        let mut state = app.cx.pages.0.borrow_mut();
        let stub = state.stub.as_mut().unwrap();
        stub.replies.insert(
            "activity.remote_export".to_owned(),
            Ok(json!({"jsonl": "{\"seq\":1}\n", "count": 1, "next": null})),
        );
    }
    let lines = page(&mut app, Page::Activity);
    press(&mut app, &lines, EXPORT);
    assert_eq!(
        app.cx.pages.0.borrow().copied.as_deref(),
        Some("{\"seq\":1}\n")
    );
}

#[test]
fn agent_rows_say_what_the_grant_may_do_and_stop_access_asks() {
    let mut app = app();
    let all = words(&page(&mut app, Page::Agents));
    let row = "deploy-bot, Can run commands as ops, and use forwards \u{b7} allowed on \
               Protected \u{b7} 48 min left";
    assert!(all.contains(&row.to_owned()), "{all:?}");
    assert!(!all.iter().any(|w| w.contains("Give Access")));
    let lines = page(&mut app, Page::Agents);
    press(&mut app, &lines, "Stop Access: deploy-bot");
    assert_eq!(app.overlay, Overlay::Confirm);
    let card = app.confirm.as_ref().expect("a question first");
    assert_eq!(card.action, "token.revoke");
    assert_eq!(card.params, json!({"token_id": "t1"}));
    assert_eq!(card.focus, 0, "Cancel is the default");
    assert!(launched(&app).is_empty());
}

#[test]
fn nothing_is_contacted_by_opening_a_page() {
    let mut app = activity_app();
    for shown in [Page::Forwards, Page::Keys, Page::Activity, Page::Agents] {
        page(&mut app, shown.clone());
        accessible(&app, shown);
    }
    for name in ["Forwards", "Activity", "Agents"] {
        let mut scene = UiScene::default();
        host_tab(&app, &mut scene, "h1", name, AREA);
    }
    assert!(launched(&app).is_empty());
    let reads = [
        "host.list",
        "forward.rule_list",
        "forward.list",
        "token.list",
        "connections.environments",
        "activity.remote_list",
    ];
    for (name, _) in sent(&app) {
        assert!(reads.contains(&name.as_str()), "{name}");
    }
    app.modifiers = ModifiersState::empty();
}

#[test]
fn pages_are_announced() {
    let mut app = app();
    page(&mut app, Page::Forwards);
    let all: Vec<String> = accessible(&app, Page::Forwards)
        .into_iter()
        .map(|r| r.1)
        .collect();
    assert_eq!(all[0], "Forwards, heading");
    assert!(
        all.contains(&"Admin page, switch, off".to_owned()),
        "{all:?}"
    );
    assert!(all.contains(&"Forward actions: Admin page".to_owned()));
    let at = all.iter().position(|w| w == "Admin page, switch, off");
    let node = PAGE_ID + at.unwrap() as u64;
    assert!(accessible_click(&mut app, Page::Forwards, node));
    assert_eq!(launched(&app)[0].0, "forward.open");
    for (shown, head) in [
        (Page::Keys, "SSH Keys, heading"),
        (Page::Activity, "Activity, heading"),
        (Page::Agents, "Agent Access, heading"),
    ] {
        assert_eq!(accessible(&app, shown)[0].1, head);
    }
}

#[test]
fn everything_drawn_stays_in_its_area() {
    let mut app = activity_app();
    for shown in [Page::Forwards, Page::Activity, Page::Agents] {
        for width in [900.0, 420.0] {
            let area = [300.0, 90.0, width, 700.0];
            for placed in paint::place(&page(&mut app, shown.clone()), area, 0.0) {
                for [x, _, w, _] in placed.controls {
                    assert!(
                        x >= 300.0 && x + w <= 300.0 + width + 0.5,
                        "{shown:?} {x} {w}"
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------- in the host's panel

/// The Connections view on a saved host's Forwards tab; what the tab asks goes to the stand-in.
fn tab_app() -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1488, 846);
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    app.animations = false;
    app.window_focused = true;
    let added = app.call(
        "host.add",
        json!({"label": "orders-db", "host": "orders-db.example", "user": "ops"}),
    );
    let id = added["host_id"].as_str().expect("host").to_owned();
    let rules = json!([{"rule_id": "r2", "kind": "local", "listen_port": 8080,
        "target_port": 80, "label": "Admin page", "state": "closed"}]);
    app.cx.pages.0.borrow_mut().stub = Some(
        Stub::default()
            .with("host.list", json!([host(&id, "orders-db", "connected", 1)]))
            .with("forward.rule_list", rules)
            .with("forward.list", json!([])),
    );
    app.cx_ask(json!({"view": "manage", "host_id": id, "tab": "forwards"}));
    app.cx_reads();
    let mut scene = UiScene::default();
    app.cx_draw(&mut scene, 1488.0, 846.0);
    app
}

fn view_key(app: &mut App, key: NamedKey) {
    app.cx_key(&WinitKey::Named(key), None);
}

fn opened_rules(app: &App) -> usize {
    launched(app)
        .iter()
        .filter(|(name, params)| name == "forward.open" && params["rule_id"] == "r2")
        .count()
}

#[test]
fn a_switch_in_a_host_tab_is_reached_by_tab_and_toggled_by_key() {
    let mut app = tab_app();
    // From the list into the panel and on until the switch has the keyboard.
    let mut spoken = Vec::new();
    for _ in 0..12 {
        view_key(&mut app, NamedKey::Tab);
        if crate::app::cx::panel::in_tab(&app) {
            break;
        }
        spoken.push(
            app.cx_accessible()
                .rows
                .iter()
                .find(|r| r.2)
                .map(|r| r.1.clone()),
        );
    }
    assert!(crate::app::cx::panel::in_tab(&app), "{spoken:?}");
    let lit: Vec<String> = app
        .cx_accessible()
        .rows
        .into_iter()
        .filter(|r| r.2)
        .map(|r| r.1)
        .collect();
    assert!(
        lit.iter().any(|w| w == "Admin page, switch, off"),
        "{lit:?}"
    );
    view_key(&mut app, NamedKey::Enter);
    assert_eq!(opened_rules(&app), 1, "{:?}", launched(&app));
    // Answered, the switch may be pressed again.
    let mut reply = json!({});
    crate::app::cx::requests::attach(&mut reply, &json!({"once": "forward.open h1 r2"}));
    app.cx_answered("forward.open", &reply);
    view_key(&mut app, NamedKey::Space);
    assert_eq!(opened_rules(&app), 2);
    // Tab goes on to the row's menu, the footer button, and out of the tab.
    for _ in 0..3 {
        view_key(&mut app, NamedKey::Tab);
    }
    assert!(!crate::app::cx::panel::in_tab(&app));
}

#[test]
fn a_click_on_a_switch_in_a_host_tab_toggles_it() {
    let mut app = tab_app();
    let (area, scope) = {
        let state = app.cx.pages.0.borrow();
        (state.area, state.shown.clone().expect("the tab was drawn"))
    };
    assert!(matches!(scope, Scope::Tab(_, Tab::Forwards)), "{scope:?}");
    let lines = lines(&app, &scope);
    let placed = paint::place(&lines, area, 0.0);
    let (at, _) = placed
        .iter()
        .zip(&lines)
        .find(|(_, l)| l.words().starts_with("Admin page"))
        .expect("the rule");
    let [x, y, w, h] = at.controls[0];
    app.pointer = (
        f64::from((x + w * 0.5) * app.scale),
        f64::from((y + h * 0.5) * app.scale),
    );
    assert!(app.cx_click());
    assert_eq!(opened_rules(&app), 1, "{:?}", launched(&app));
}

fn failing(app: &App, name: &str) {
    let mut state = app.cx.pages.0.borrow_mut();
    let stub = state.stub.as_mut().expect("stub");
    let busy = seyal_protocol::ErrorBody::new("busy", "the service is busy");
    stub.replies.insert(name.to_owned(), Err(busy));
}

fn says(lines: &[Line], words_: &str) -> bool {
    words(lines).iter().any(|line| line.contains(words_))
}

#[test]
fn agent_access_never_says_nobody_can_reach_the_hosts_when_it_could_not_read() {
    let mut app = app();
    failing(&app, "token.list");
    let shown = page(&mut app, Page::Agents);
    assert!(says(
        &shown,
        "Could not read what agents can reach: the service is busy"
    ));
    assert!(!says(&shown, "No agent grant"));
    assert!(!says(&tab(&mut app, "h2", Tab::Agents), "No agent grant"));
    // It is read again once due, and then what Core says is shown.
    let stub = app.cx.pages.0.borrow_mut().stub.as_mut().map(|stub| {
        stub.replies.insert("token.list".into(), Ok(grants()));
    });
    assert!(stub.is_some());
    assert!(app.cx_tick(Instant::now()).is_some(), "not yet due");
    app.cx_tick(Instant::now() + Duration::from_secs(3));
    let shown = page(&mut app, Page::Agents);
    assert!(says(&shown, "deploy-bot") && !says(&shown, "Could not read"));
    // A later failure keeps what was read.
    failing(&app, "token.list");
    changed(&mut app);
    let shown = page(&mut app, Page::Agents);
    assert!(says(&shown, "deploy-bot") && says(&shown, "Could not read"));
}

#[test]
fn a_record_that_cannot_be_read_is_not_an_empty_record() {
    let mut app = app();
    failing(&app, "activity.remote_list");
    let shown = page(&mut app, Page::Activity);
    assert!(says(&shown, "Could not read the record of remote activity"));
    assert!(!says(&shown, NOTHING_RAN));
    failing(&app, "host.list");
    changed(&mut app);
    let shown = page(&mut app, Page::Forwards);
    assert!(says(&shown, "Could not read your saved hosts") && !says(&shown, NO_FORWARDS));
}

/// Cancel on a connect that a forward switch started: its rule is forgotten, the `cancelled`
/// answer shows nothing and opens nothing, and another host's connect is left as it is.
#[test]
fn cancel_leaves_no_pending_forward_and_nothing_launches_on_the_answer() {
    let cancelled = json!({"error": {"code": "cancelled", "message": "the connect was cancelled"}});
    let connected = json!([host("h2", "staging-web", "connected", 2)]);
    let mut app = app();
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, "SOCKS 1080, switch, off");
    app.conn.connecting.insert("h3".to_owned());
    super::super::quick::cancel_connect(&mut app, "h2");
    assert!(!app.conn.connecting.contains("h2"));
    assert!(app.cx.pages.0.borrow().pending.is_empty());
    assert!(
        app.cx_answered("host.connect", &cancelled),
        "no failure is shown"
    );
    assert!(
        app.conn.connecting.contains("h3"),
        "the other connect goes on"
    );
    let stub_up = |app: &mut App| {
        let mut state = app.cx.pages.0.borrow_mut();
        let stub = state.stub.as_mut().unwrap();
        stub.replies
            .insert("host.list".to_owned(), Ok(connected.clone()));
    };
    stub_up(&mut app);
    answered(&mut app, "host.connect", &json!({"state": "connected"}));
    assert_eq!(launched(&app).len(), 1, "{:?}", launched(&app));
    // Cancelled from elsewhere: the answer says which connect it was.
    let mut app = self::app();
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, "SOCKS 1080, switch, off");
    let reply = connect_reply(&app, "h2", cancelled);
    assert!(app.cx_answered("host.connect", &reply));
    assert!(app.cx.pages.0.borrow().pending.is_empty());
    assert!(app.conn.connecting.is_empty());
}

fn connect_reply(app: &App, host: &str, mut reply: Value) -> Value {
    let n = app.cx.pages.0.borrow().attempts[host];
    let mut asked = crate::app::cx::requests::tag("connect", n);
    asked["host"] = json!(host);
    reply["cx_asked"] = asked;
    reply
}

fn two_down() -> App {
    let mut list = json!([
        host("h1", "orders-db", "disconnected", 3),
        host("h2", "staging-web", "disconnected", 2),
    ]);
    list[0]["forwards_open"] = json!(0);
    app_with(stub().with("host.list", list))
}

fn now_up(app: &App, host_id: &str) {
    let up = json!([host(host_id, "up", "connected", 3)]);
    let mut state = app.cx.pages.0.borrow_mut();
    let stub = state.stub.as_mut().unwrap();
    stub.replies.insert("host.list".to_owned(), Ok(up));
}

/// One host's connect answering says nothing about another's.
#[test]
fn a_failed_connect_leaves_the_other_hosts_connecting_and_their_rules_pending() {
    let mut app = two_down();
    turn_on(&mut app, "h1", "r2");
    turn_on(&mut app, "h2", "r2");
    let failed = json!({"error": {"code": "auth_failed", "message": "denied"}});
    let reply = connect_reply(&app, "h2", failed);
    app.cx_answered("host.connect", &reply);
    app.hosts_answered();
    assert!(app.conn.connecting.contains("h1") && !app.conn.connecting.contains("h2"));
    now_up(&app, "h1");
    let reply = connect_reply(&app, "h1", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    assert_eq!(
        launched(&app).last().unwrap(),
        &(
            "forward.open".to_owned(),
            json!({"host_id": "h1", "rule_id": "r2"})
        )
    );
}

/// Cancel, then the same switch on again at once: what the first attempt still says is not about
/// the second.
#[test]
fn the_first_attempts_cancel_does_not_clear_the_second() {
    let mut app = two_down();
    turn_on(&mut app, "h2", "r2");
    let cancelled = json!({"error": {"code": "cancelled", "message": "the connect was cancelled"}});
    let first = connect_reply(&app, "h2", cancelled);
    super::super::quick::cancel_connect(&mut app, "h2");
    turn_on(&mut app, "h2", "r2");
    app.cx_event(&json!({"kind": "host.state",
        "data": {"host_id": "h2", "state": "disconnected", "cancelled": true}}));
    app.cx_answered("host.connect", &first);
    assert!(app.conn.connecting.contains("h2"));
    assert_eq!(app.cx.pages.0.borrow().pending.len(), 1);
    now_up(&app, "h2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    assert_eq!(launched(&app).last().unwrap().0, "forward.open");
}

#[test]
fn keys_left_out_for_their_path_are_said_to_be_missing() {
    let mut app = app();
    let mut reply = key_list();
    reply["omitted"] = json!(1);
    reply["hosts"] = json!([{"host_id": "h1", "label": "db", "checked": true,
        "identity_files_omitted": 1, "identity_agent_omitted": false}]);
    answered(&mut app, "sshkey.list", &reply);
    let shown = page(&mut app, Page::Keys);
    assert!(says(
        &shown,
        "1 more key is not listed: too many keys, or its path is too long"
    ));
    assert!(says(
        &shown,
        "Some keys are not listed: a path in your SSH config is too long"
    ));
    let mut app = self::app();
    let mut reply = key_list();
    reply["hosts"] = json!([{"host_id": "h1", "identity_agent_omitted": true}]);
    answered(&mut app, "sshkey.list", &reply);
    assert!(says(
        &page(&mut app, Page::Keys),
        "Some keys are not listed"
    ));
}

fn status_reply(app: &App, state: &str) -> Value {
    let waits = app.cx.pages.0.borrow();
    let (n, _) = waits.waiting["h2"].asked.expect("asked");
    let mut asked = crate::app::cx::requests::tag("forward-wait", n);
    asked["host"] = json!("h2");
    json!({"host_id": "h2", "state": state, "cx_asked": asked})
}

/// The connect answered but the host does not show as up: it is read again a few times, and then
/// the rule is dropped and said so. It never opens on some later connect.
#[test]
fn a_rule_whose_host_never_shows_up_is_dropped_and_said() {
    let mut app = two_down();
    turn_on(&mut app, "h2", "r2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    assert!(
        app.cx.pages.0.borrow().pending.is_empty(),
        "not left for later"
    );
    let mut now = Instant::now();
    for read in 1..=3 {
        now += Duration::from_millis(700);
        app.cx_tick(now);
        let asked = launched(&app)
            .iter()
            .filter(|(n, _)| n == "host.status")
            .count();
        assert_eq!(asked, read);
        let reply = status_reply(&app, "disconnected");
        app.cx_answered("host.status", &reply);
    }
    assert!(app.cx.pages.0.borrow().waiting.is_empty());
    let notice = app.notices.latest().expect("said");
    assert_eq!(
        notice.title.as_deref(),
        Some("The forward was not turned on")
    );
    // A later connect of the same host opens nothing of it.
    turn_on(&mut app, "h2", "r1");
    now_up(&app, "h2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    assert!(
        !launched(&app)
            .iter()
            .any(|(n, p)| n == "forward.open" && p["rule_id"] == "r2")
    );
}

#[test]
fn a_rule_whose_host_shows_up_on_a_later_read_is_opened() {
    let mut app = two_down();
    turn_on(&mut app, "h2", "r2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    app.cx_tick(Instant::now() + Duration::from_millis(700));
    now_up(&app, "h2");
    let reply = status_reply(&app, "connected");
    app.cx_answered("host.status", &reply);
    assert_eq!(
        launched(&app).last().unwrap(),
        &(
            "forward.open".to_owned(),
            json!({"host_id": "h2", "rule_id": "r2"})
        )
    );
}

#[test]
fn a_key_whose_path_cannot_be_shown_is_left_out_and_said() {
    let mut app = app();
    let mut reply = key_list();
    reply["keys"][0]["file"] = json!("/nowhere/.ssh/id\u{200b}x");
    answered(&mut app, "sshkey.list", &reply);
    let shown = page(&mut app, Page::Keys);
    assert!(says(
        &shown,
        "1 key is not listed: a path holds characters that cannot be shown"
    ));
    assert!(!words(&shown).iter().any(|w| w.starts_with("idx")));
}

fn status_reads(app: &App) -> usize {
    launched(app)
        .iter()
        .filter(|(n, _)| n == "host.status")
        .count()
}

/// One read is out at a time; one that never answers ends the wait after ten seconds.
#[test]
fn a_read_that_is_out_is_not_asked_again_and_one_that_never_answers_ends() {
    let mut app = two_down();
    turn_on(&mut app, "h2", "r2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    let start = Instant::now();
    for after in [700, 1400, 2100, 2800, 9000] {
        app.cx_tick(start + Duration::from_millis(after));
    }
    assert_eq!(status_reads(&app), 1);
    assert!(!app.cx.pages.0.borrow().waiting.is_empty());
    app.cx_tick(start + Duration::from_secs(12));
    assert!(app.cx.pages.0.borrow().waiting.is_empty());
    assert_eq!(
        app.notices.latest().expect("said").title.as_deref(),
        Some("The forward was not turned on")
    );
}

#[test]
fn turning_on_a_second_rule_keeps_the_one_already_waiting() {
    let mut app = two_down();
    turn_on(&mut app, "h2", "r2");
    let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
    app.cx_answered("host.connect", &reply);
    turn_on(&mut app, "h2", "r1");
    app.cx_tick(Instant::now() + Duration::from_millis(700));
    now_up(&app, "h2");
    let reply = status_reply(&app, "connected");
    app.cx_answered("host.status", &reply);
    assert!(
        launched(&app)
            .iter()
            .any(|(n, p)| n == "forward.open" && p["rule_id"] == "r2"),
        "{:?}",
        launched(&app)
    );
}

/// An open rule that was edited says what still runs, and how to apply the edit; one that was
/// not says nothing more.
#[test]
fn an_edited_open_rule_says_to_turn_it_off_and_on() {
    const NOTE: &str = "Edited; turn it off and on to apply";
    let live = |listen: &str, target: &str, exposed: bool| {
        json!([{"forward_id": "f1", "kind": "local", "listen": listen, "target": target,
            "exposed": exposed, "rule_id": "r1", "state": "open"}])
    };
    for (listen, target, exposed, edited) in [
        ("127.0.0.1:5432", "127.0.0.1:5432", false, false),
        ("127.0.0.1:5433", "127.0.0.1:5432", false, true),
        ("127.0.0.1:5432", "10.0.0.1:5432", false, true),
        ("127.0.0.1:5432", "127.0.0.1:5432", true, true),
        ("127.0.0.1:5432", "Localhost:5432", false, true),
    ] {
        let mut app = app_with(stub().with("forward.list", live(listen, target, exposed)));
        let shown = words(&page(&mut app, Page::Forwards));
        assert_eq!(
            shown.contains(&NOTE.to_owned()),
            edited,
            "{listen} {target} {exposed}: {shown:?}"
        );
        let spoken: Vec<String> = accessible(&app, Page::Forwards)
            .into_iter()
            .map(|r| r.1)
            .collect();
        assert_eq!(spoken.contains(&NOTE.to_owned()), edited, "{spoken:?}");
        let port = listen.rsplit_once(':').unwrap().1;
        assert!(
            spoken
                .iter()
                .any(|w| w.starts_with("Orders database, ") && w.contains(port)),
            "{spoken:?}"
        );
        assert_eq!(
            spoken.iter().any(|w| w.contains("all interfaces")),
            exposed,
            "{spoken:?}"
        );
        app.form = None;
    }
}

fn incomplete_keys() -> Value {
    json!({"dir": "/nowhere/.ssh", "incomplete": true, "keys": [
        {"file": "/nowhere/.ssh/late", "type": null, "fingerprint": null, "in_agent": false,
         "passphrase": "unknown", "hosts": []}
    ], "agents": [{"socket": "/s", "source": "environment", "state": "not_checked",
        "keys": [], "hosts": []}],
    "hosts": [{"host_id": "h1", "checked": false}]})
}

#[test]
fn a_key_that_was_not_checked_is_never_said_to_be_unloaded_or_unused() {
    let mut app = app();
    answered(&mut app, "sshkey.list", &incomplete_keys());
    let shown = words(&page(&mut app, Page::Keys));
    assert_eq!(shown[1], "late, Not checked, Hosts not checked");
}

fn host_state(app: &mut App, host: &str, state: &str) {
    app.cx_event(&json!({"kind": "host.state", "data": {"host_id": host, "state": state}}));
}

fn opened(app: &App, rule: &str) -> bool {
    launched(app)
        .iter()
        .any(|(n, p)| n == "forward.open" && p["rule_id"] == rule)
}

fn not_turned_on_notice(app: &App) -> bool {
    app.notices
        .latest()
        .is_some_and(|n| n.title.as_deref() == Some("The forward was not turned on"))
}

/// A rule waiting for its host belongs to the connection it was asked for.
#[test]
fn a_disconnect_drops_a_waiting_rule_and_says_so() {
    // While the host is read again after the connect answered, and while the connect is out.
    for (answered_first, state) in [
        (true, "disconnected"),
        (true, "failed"),
        (false, "disconnected"),
    ] {
        let mut app = two_down();
        turn_on(&mut app, "h2", "r2");
        let reply = connect_reply(&app, "h2", json!({"state": "connected"}));
        if answered_first {
            app.cx_answered("host.connect", &reply);
        }
        host_state(&mut app, "h2", state);
        assert!(not_turned_on_notice(&app), "{answered_first} {state}");
        // A later connection opens nothing of it.
        now_up(&app, "h2");
        app.cx_answered("host.connect", &reply);
        app.cx_tick(Instant::now() + Duration::from_millis(700));
        assert_eq!(status_reads(&app), 0, "{answered_first} {state}");
        assert!(!opened(&app, "r2"), "{:?}", launched(&app));
    }
}

#[path = "pages_read_tests.rs"]
mod read;

/// The keyboard stays on the rule it is on when one above it goes, and acts on nothing once its
/// own rule is gone.
#[test]
fn return_stays_with_the_focused_rule() {
    let without = |gone: &str| {
        let mut rules = rules_one();
        rules
            .as_array_mut()
            .unwrap()
            .retain(|r| r["rule_id"] != gone);
        rules
    };
    for (gone, want) in [("r1", Some("r2")), ("r2", None)] {
        let mut app = app();
        page(&mut app, Page::Forwards);
        key(&mut app, Page::Forwards, NamedKey::ArrowDown);
        {
            let mut state = app.cx.pages.0.borrow_mut();
            let stub = state.stub.as_mut().unwrap();
            stub.replies
                .insert("forward.rule_list h1".to_owned(), Ok(without(gone)));
        }
        changed(&mut app);
        page(&mut app, Page::Forwards);
        key(&mut app, Page::Forwards, NamedKey::Enter);
        let asked: Vec<_> = launched(&app)
            .iter()
            .map(|(_, p)| p["rule_id"].as_str().unwrap_or("").to_owned())
            .collect();
        assert_eq!(asked, want.into_iter().collect::<Vec<_>>(), "{gone} gone");
    }
}

/// Who can reach hosts and Kubernetes contexts.
#[path = "pages_agents_tests.rs"]
mod agents;

#[test]
fn the_wheel_reaches_the_last_host_of_a_long_list() {
    let hosts: Vec<Value> = (0..14)
        .map(|i| host(&format!("h{i}"), &format!("box-{i:02}"), "disconnected", 0))
        .collect();
    let mut app = app_with(stub().with("host.list", json!(hosts)));
    app.overlay = crate::app::Overlay::ConnectionsView;
    app.cx.view.page = Page::Forwards;
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, NEW_FORWARD);
    crate::app::cx::view::wheel(&mut app, MouseScrollDelta::LineDelta(0.0, -30.0));
    assert_eq!(app.cx.pages.0.borrow().scroll, 0.0, "the page stays");
    let popup = app.cx.pages.0.borrow().popup.clone().expect("hosts");
    let mut scene = crate::app::gpu::UiScene::default();
    paint::draw(&app, &mut scene, &lines, AREA, true);
    assert!(
        scene.texts().iter().any(|t| t.text == "box-13"),
        "{popup:?}"
    );
}

#[test]
fn activity_says_when_older_records_are_not_shown() {
    let mut reply = records();
    reply["total"] = json!(250);
    let mut app = app_with(stub().with("activity.remote_list", reply));
    let shown = words(&page(&mut app, Page::Activity)).join("\n");
    assert!(shown.contains("Showing the newest 8 of 250"), "{shown}");
    assert!(text(&mut app, Page::Activity, "nothing-like-this"));
    let shown = words(&page(&mut app, Page::Activity)).join("\n");
    assert!(
        shown.contains("Nothing matches in the newest 8 of 250."),
        "{shown}"
    );
}

#[test]
fn an_exposed_rule_and_a_far_target_are_said() {
    let rule = json!([
        {"rule_id": "r1", "kind": "local", "listen_port": 8080, "target_host": "127.0.0.1",
         "target_port": 80, "expose": true, "state": "closed"},
        {"rule_id": "r2", "kind": "reverse", "listen_port": 9000, "target_host": "db.internal",
         "target_port": 5432, "expose": true, "state": "closed"}
    ]);
    let rows = crate::app::connections_forwards::parse_rows(&rule, &json!([]));
    let words = crate::app::connections_forwards::route_words(&rows[0], "orders-db", "");
    assert!(words.contains("all interfaces"), "{words}");
    let drawn = |row| {
        let mut app = app();
        app.form = forward_form::edit("h1", "orders-db", row);
        let mut scene = crate::app::gpu::UiScene::default();
        forward_form::draw(&app, &mut scene, app.form.as_ref().unwrap(), 1200.0, 800.0);
        let all: Vec<&str> = scene.texts().iter().map(|t| t.text.as_str()).collect();
        all.join(" ")
    };
    let local = drawn(&rows[0]);
    assert!(local.contains("all interfaces"), "{local}");
    assert!(!local.contains("Only this"), "{local}");
    let reverse = drawn(&rows[1]);
    assert!(reverse.contains("on db.internal"), "{reverse}");
    assert!(reverse.contains("all interfaces"), "{reverse}");
    assert!(!reverse.contains("Only orders-db"), "{reverse}");
}

/// What the question says is what stopping does, and the result names the panes left.
#[test]
fn stop_access_says_what_stays_and_what_the_setting_closes() {
    for (close, panes) in [(false, "stay open"), (true, "close too")] {
        let mut app = app();
        {
            let mut state = app.cx.pages.0.borrow_mut();
            let stub = state.stub.as_mut().unwrap();
            stub.replies
                .insert("settings.get".to_owned(), Ok(json!({"value": close})));
        }
        let lines = page(&mut app, Page::Agents);
        press(&mut app, &lines, "Stop Access: deploy-bot");
        let card = app.confirm.as_ref().expect("a question first");
        let said = &card.detail;
        assert!(said.contains("forwards close"), "{said}");
        assert!(said.contains(panes), "{said}");
        assert!(
            said.contains("already running on a host is not stopped"),
            "{said}"
        );
        answered(
            &mut app,
            "token.revoke",
            &json!({"panes_kept": ["p1", "p2"]}),
        );
        assert!(app.announcement_now().contains("2 panes"));
    }
}

/// The list of hosts a page's button opens.
#[path = "pages_popup_tests.rs"]
mod popup;

#[path = "pages_wheel_probe.rs"]
mod probe;
pub(super) use probe::wheel_probe;

/// Pages of the Forwards switch: one press, one request.
#[path = "pages_once_tests.rs"]
mod once;
