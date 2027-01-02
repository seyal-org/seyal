//! The host panel against a stand-in for Core: every call is recorded, so no test opens ssh.

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::fields::{ADDRESS_RULE, Field, PORT_RULE};
use super::{App, Card, Overlay, Stop, draw, menu};
use crate::app::cx::view::tests::{
    Stub, app_at, fleet_hosts, manage, named, opened_with, press_key, primary_mod, select_host,
    sent, sent_named, spoken_rows, stub_with,
};

/// The hosts of the view's tests, with what the panel edits filled in.
fn fleet() -> Vec<Value> {
    let mut all = fleet_hosts();
    all[0]["tags"] = json!(["postgres"]);
    all[0]["proxy_jump"] = json!("me@bastion.example");
    all[0]["identity_file"] = json!("/home/x/.ssh/id_ed25519");
    all
}

fn stub() -> Stub {
    let rows = Runtime::new()
        .call("actions.search", json!({"row": "host", "limit": 20}))
        .expect("Core's host rows");
    stub_with(fleet()).with("actions.search", rows)
}

/// The view with host `id` selected.
fn on(stub: Stub, id: &str) -> App {
    let mut app = opened_with(stub);
    select_host(&mut app, id);
    // These tests are about the saved settings, which are the last tab now.
    super::switch_tab(&mut app, super::SETTINGS);
    app
}

fn give_pane(app: &mut App, id: &str, label: &str) {
    app.panels
        .rows
        .append(&mut crate::app::panels::pane_rows(&json!({"rows": [
        {"pane": "p9", "session": "p9", "title": "t", "tab": "t1",
         "host": format!("ops@{label}.example"),
         "saved_host": {"id": id, "label": label,
             "endpoint": format!("ops@{label}.example")}}]})));
}

/// A press at the middle of a control.
fn press(app: &mut App, stop: Stop) {
    // As a person would scroll to it first.
    app.cx.panel.stop = stop;
    draw::reveal(app);
    app.cx.panel.stop = Stop::None;
    let [x, y, w, h] = draw::rect_of(app, stop).unwrap_or_else(|| panic!("no {stop:?}"));
    app.pointer = (
        f64::from((x + w * 0.5) * app.scale),
        f64::from((y + h * 0.5) * app.scale),
    );
    app.modifiers = ModifiersState::empty();
    crate::app::cx::view::click(app);
}

fn retype(app: &mut App, field: Field, text: &str) {
    press(app, Stop::Field(field));
    // A field that adds is empty already: a Backspace there takes the last one away.
    if !field.adds() {
        press_key(app, primary_mod(), WinitKey::Character("a".into()), None);
        if text.is_empty() {
            named(app, NamedKey::Backspace);
        }
    }
    app.cx_text(text);
}

fn edits(app: &App) -> Vec<Value> {
    sent_named(app, "host.edit").into_iter().cloned().collect()
}

fn drawn(app: &App) -> Vec<String> {
    let mut scene = crate::app::gpu::UiScene::default();
    let size = app.geometry().viewport;
    crate::app::cx::view::draw(app, &mut scene, size[2], size[3]);
    scene.texts().iter().map(|t| t.text.clone()).collect()
}

fn says(app: &App, text: &str) -> bool {
    drawn(app).iter().any(|t| t == text)
}

#[test]
fn an_invalid_port_is_never_sent_and_the_draft_stays() {
    for bad in ["70000", "0", "22a"] {
        let mut app = on(stub(), "h1");
        retype(&mut app, Field::Port, bad);
        named(&mut app, NamedKey::Enter);
        assert!(edits(&app).is_empty(), "{bad}");
        assert!(says(&app, "Port must be 1 to 65535."), "{bad}");
        assert!(says(&app, "Not saved.") || says(&app, PORT_RULE), "{bad}");
        assert!(says(&app, bad), "the typing stays");
        assert!(
            spoken_rows(&app).contains(&format!("Port, invalid. {PORT_RULE}")),
            "{:#?}",
            spoken_rows(&app)
        );
        assert_eq!(
            app.announcement_now(),
            format!("Port, invalid. {PORT_RULE}")
        );
        // Leaving the field sends nothing either.
        named(&mut app, NamedKey::Tab);
        assert!(edits(&app).is_empty(), "{bad}");
        press(&mut app, Stop::Field(Field::Port));
        named(&mut app, NamedKey::Escape);
        assert!(!app.cx.panel.drafts.of_host("h1"), "esc discards");
        assert!(spoken_rows(&app).contains(&"Port, 22".to_owned()));
        assert!(app.overlay == Overlay::ConnectionsView);
        assert!(edits(&app).is_empty());
    }
}

#[test]
fn the_host_address_click_and_preedit_share_the_painted_caret() {
    let mut app = on(stub(), "h1");
    let stop = Stop::Field(Field::Address);
    press(&mut app, stop);
    let record = super::shown(&app).unwrap().1;
    let address = super::text_of(&app, &record, Field::Address);
    let caret = app.cx.panel.edit.caret(&address);
    assert!(caret > 0 && caret < address.len(), "{caret} in {address}");
    app.preedit = "x".into();
    let panel = super::view::panel_rect(&app).unwrap();
    let mut scene = crate::app::gpu::UiScene::default();
    draw::draw(&app, &mut scene, panel);
    let shown = format!("{}x{}", &address[..caret], &address[caret..]);
    assert!(scene.texts().iter().any(|text| text.text == shown));
    let (area, _) = draw::text_area(&app, stop).unwrap();
    let painted = scene.field_caret.unwrap();
    assert!(painted[0] > area[0] && painted[0] < area[0] + area[2]);
    app.cx.panel.scroll = 1000.0;
    let mut clipped = crate::app::gpu::UiScene::default();
    draw::draw(&app, &mut clipped, panel);
    assert!(clipped.field_caret.is_none());
    app.ime_commit("x".into());
    assert_eq!(
        app.cx.panel.drafts.get("h1", Field::Address).unwrap().text,
        shown
    );
}

#[test]
fn a_valid_edit_is_sent_when_focus_leaves_and_only_that_field() {
    let mut app = on(stub(), "h1");
    retype(&mut app, Field::Port, "2222");
    assert!(edits(&app).is_empty(), "nothing is sent while typing");
    named(&mut app, NamedKey::Tab);
    assert_eq!(edits(&app), [json!({"host_id": "h1", "port": 2222})]);
    retype(&mut app, Field::User, "deploy");
    // A press elsewhere leaves the field too.
    select_host(&mut app, "h2");
    assert_eq!(
        edits(&app).last().unwrap(),
        &json!({"host_id": "h1", "user": "deploy"})
    );
    select_host(&mut app, "h1");
    retype(&mut app, Field::Address, "10.0.9.9");
    app.cx_close();
    assert_eq!(
        edits(&app).last().unwrap(),
        &json!({"host_id": "h1", "host": "10.0.9.9"})
    );
    assert_eq!(edits(&app).len(), 3);
}

#[test]
fn cores_refusal_is_shown_in_place_and_the_draft_stays() {
    let mut stub = stub();
    stub.replies.insert(
        "host.edit".to_owned(),
        Err(seyal_protocol::ErrorBody {
            code: "invalid_params".to_owned(),
            message: "invalid proxy_jump".to_owned(),
        }),
    );
    let mut app = on(stub, "h1");
    press(&mut app, Stop::Field(Field::Through));
    named(&mut app, NamedKey::Escape);
    app.cx_text("a b");
    named(&mut app, NamedKey::Enter);
    assert_eq!(edits(&app).len(), 1);
    assert!(
        spoken_rows(&app)
            .contains(&"Connect through, invalid. invalid proxy_jump. Not saved.".to_owned())
    );
    assert!(says(&app, "a b"));
    named(&mut app, NamedKey::Tab);
    assert_eq!(edits(&app).len(), 1, "a refused value is not sent again");
    let empty = on(self::stub(), "h1");
    let mut app = empty;
    retype(&mut app, Field::Address, "");
    named(&mut app, NamedKey::Enter);
    assert!(edits(&app).is_empty());
    assert!(spoken_rows(&app).contains(&format!("Address, invalid. {ADDRESS_RULE}")));
}

#[test]
fn a_draft_survives_selecting_another_host_and_marks_the_row() {
    let mut app = on(stub(), "h1");
    retype(&mut app, Field::Port, "70000");
    select_host(&mut app, "h2");
    assert!(says(&app, "Unsaved"));
    assert!(
        spoken_rows(&app)
            .iter()
            .any(|r| r.starts_with("orders-db") && r.ends_with(", unsaved"))
    );
    select_host(&mut app, "h1");
    assert!(says(&app, "70000"));
    app.cx_close();
    app.cx_show(manage());
    select_host(&mut app, "h1");
    super::switch_tab(&mut app, super::SETTINGS);
    assert!(says(&app, "70000"), "it stays while the view is closed");
    assert!(edits(&app).is_empty());
}

#[test]
fn esc_discards_the_draft_then_leaves() {
    let mut app = on(stub(), "h1");
    retype(&mut app, Field::User, "zed");
    named(&mut app, NamedKey::Escape);
    assert!(app.overlay == Overlay::ConnectionsView);
    assert!(says(&app, "ops"));
    named(&mut app, NamedKey::Escape);
    assert!(app.overlay == Overlay::None);
    assert!(edits(&app).is_empty());
}

#[test]
fn connect_through_takes_several_hosts_in_order() {
    let mut app = on(stub(), "h1");
    press(&mut app, Stop::Field(Field::Through));
    named(&mut app, NamedKey::Escape);
    app.cx_text("stag");
    // `stag` is itself an address ssh could take: what is typed is not replaced by another host
    // without being chosen, so Return on the suggestion takes one press down.
    assert_eq!(menu::rows(&app)[0].title, "stag");
    assert_eq!(menu::rows(&app)[1].title, "staging-web");
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        edits(&app),
        [json!({"host_id": "h1",
            "proxy_jump": "me@bastion.example,ops@staging-web.example"})]
    );
    app.cx_text("root@gw.example");
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        edits(&app)[1]["proxy_jump"],
        json!("me@bastion.example,root@gw.example"),
        "free text is one hop more"
    );
    named(&mut app, NamedKey::Backspace);
    assert_eq!(edits(&app)[2], json!({"host_id": "h1", "proxy_jump": null}));
}

#[test]
fn environment_from_the_group_says_so_and_can_be_overridden() {
    let mut app = on(stub(), "h1");
    assert!(says(&app, "from group"));
    assert!(spoken_rows(&app).contains(&"Environment, prod, from group".to_owned()));
    press(&mut app, Stop::Field(Field::Environment));
    let rows = menu::rows(&app);
    let at = rows.iter().position(|r| r.title == "staging").unwrap();
    menu::run(&mut app, at);
    // Losing the protected label asks first.
    assert!(app.overlay == Overlay::Confirm);
    let card = app.confirm.clone().expect("card");
    assert_eq!(card.focus, 0);
    assert!(edits(&app).is_empty());
    app.launch_action(card.action, card.params);
    assert_eq!(
        edits(&app),
        [json!({"host_id": "h1", "environment": "staging"})]
    );
}

#[test]
fn turning_agent_forwarding_on_asks_first_and_cancel_is_default() {
    let mut app = on(stub(), "h1");
    press(&mut app, Stop::MoreOptions);
    press(&mut app, Stop::Field(Field::ForwardAgent));
    assert!(app.overlay == Overlay::Confirm);
    let card = app.confirm.clone().expect("card");
    assert_eq!(card.title, "Forward your ssh agent to orders-db?");
    assert_eq!(
        card.detail,
        "Programs on the host can use your keys while you are connected."
    );
    assert_eq!((card.label.as_str(), card.focus), ("Forward Agent", 0));
    assert!(edits(&app).is_empty());
    app.launch_action(card.action, card.params);
    assert_eq!(
        edits(&app),
        [json!({"host_id": "h1", "forward_agent": true})]
    );
}

#[test]
fn remove_is_disabled_while_panes_are_open_and_a_protected_server_asks() {
    let mut app = on(stub(), "h1");
    give_pane(&mut app, "h1", "orders-db");
    press(&mut app, Stop::Remove);
    assert!(app.overlay == Overlay::ConnectionsView);
    assert!(app.confirm.is_none());
    assert!(spoken_rows(&app).contains(&"Remove\u{2026}, dimmed, Close panes first".to_owned()));
    // A protected server keeps its question, and it says so.
    let mut app = on(stub(), "h1");
    press(&mut app, Stop::Remove);
    let card = app.confirm.clone().expect("a protected server asks");
    assert_eq!(card.title, "Remove orders-db?");
    assert!(card.detail.contains("protected server"), "{}", card.detail);
    assert!(sent_named(&app, "host.remove").is_empty());
    // One that nothing ends is removed at once; the notice offers Undo.
    let mut app = on(stub(), "h4");
    press(&mut app, Stop::Remove);
    assert!(app.confirm.is_none(), "nothing ends, so it does not ask");
    assert_eq!(sent_named(&app, "host.remove").len(), 1);
}

#[test]
fn removing_asks_again_when_it_ends_a_forward_or_an_agents_access() {
    let mut open = fleet_hosts();
    open[3]["forwards_open"] = json!(1);
    let mut app = on(stub_with(open), "h4");
    press(&mut app, Stop::Remove);
    let card = app.confirm.clone().expect("an open forward asks");
    assert!(
        card.detail.contains("open forwards stop"),
        "{}",
        card.detail
    );
    let stub = stub().with(
        "token.list",
        json!([{"token_id": "t1", "label": "bot", "hosts": ["h4"]}]),
    );
    let mut app = on(stub, "h4");
    press(&mut app, Stop::Remove);
    let card = app.confirm.clone().expect("a named grant asks");
    assert!(
        card.detail.contains("access that names it ends"),
        "{}",
        card.detail
    );
}

#[test]
fn a_changed_connection_field_on_an_open_host_says_applies_on_next_connect() {
    let mut app = on(stub(), "h1");
    give_pane(&mut app, "h1", "orders-db");
    retype(&mut app, Field::Port, "2200");
    assert!(!says(&app, "Applies on next connect"));
    named(&mut app, NamedKey::Enter);
    assert!(says(&app, "Applies on next connect"));
    let mut idle = on(stub(), "h1");
    retype(&mut idle, Field::Port, "2200");
    named(&mut idle, NamedKey::Enter);
    assert!(!says(&idle, "Applies on next connect"));
}

/// What the panel draws beside its fields is read out too.
#[test]
fn the_panels_drawn_notes_are_spoken() {
    let chain = "A jump host; for a chain, choose several in order.";
    let (applies, saves) = ("Applies on next connect", "Edits save as you go");
    // A long note is drawn over more than one line.
    let shown = |app: &App, note: &str| drawn(app).join(" ").contains(note);
    let mut app = on(stub(), "h1");
    give_pane(&mut app, "h1", "orders-db");
    let said = spoken_rows(&app);
    for note in [chain, saves] {
        assert!(shown(&app, note), "drawn: {note}");
        assert!(said.iter().any(|r| r == note), "{note}: {said:?}");
    }
    assert!(!said.iter().any(|r| r == applies), "{said:?}");
    app.cx.view.stub.as_mut().unwrap().replies.insert(
        "host.edit".to_owned(),
        Ok(json!({"host_id": "h1", "undo_revision": 5})),
    );
    retype(&mut app, Field::Port, "2200");
    named(&mut app, NamedKey::Enter);
    let said = spoken_rows(&app);
    assert!(said.iter().any(|r| r == applies), "{said:?}");
    // Each note is read once, and only where it is drawn. Once something was saved, the footer
    // says so and how to undo it, in place of "Edits save as you go".
    for note in [chain, applies] {
        assert_eq!(said.iter().filter(|r| *r == note).count(), 1, "{note}");
    }
    assert!(
        said.iter()
            .any(|r| r.starts_with("Saved. ") && r.ends_with(" undoes it"))
    );
    assert!(!said.iter().any(|r| r == saves));
    super::switch_tab(&mut app, 1);
    let said = spoken_rows(&app);
    for note in [chain, applies, saves] {
        assert_eq!(said.iter().any(|r| r == note), shown(&app, note), "{note}");
    }
}

/// F2.1: each field that needs it (jump host, key, label) has one sentence of help, drawn under
/// the field and read out once.
#[test]
fn f2_each_field_that_needs_help_has_one_sentence_of_it() {
    let helps = [
        "A jump host; for a chain, choose several in order.",
        "The key ssh signs in with; Seyal never opens the key file.",
        "A word such as prod or staging that marks this server.",
    ];
    let mut app = on(stub(), "h1");
    app.cx.panel.more = true;
    let drawn_text = drawn(&app).join(" ");
    let said = spoken_rows(&app);
    for help in helps {
        assert!(drawn_text.contains(help), "drawn: {help} in {drawn_text}");
        assert_eq!(
            said.iter().filter(|r| *r == help).count(),
            1,
            "read: {help}"
        );
        assert!(
            help.ends_with('.') && help.matches(". ").count() == 0,
            "one sentence: {help}"
        );
    }
}

#[test]
fn the_primary_button_is_go_to_pane_when_open_else_connect() {
    let enter = crate::app::kit::format_chord("enter", crate::app::kit::MAC);
    let mut app = on(stub(), "h1");
    assert!(says(&app, &format!("Connect {enter}")));
    press(&mut app, Stop::Primary);
    assert_eq!(
        sent_named(&app, "remote.open_session")[0]["host_id"],
        json!("h1")
    );
    let mut app = on(stub(), "h1");
    give_pane(&mut app, "h1", "orders-db");
    assert!(says(&app, &format!("Go to Pane {enter}")));
    assert!(
        drawn(&app)
            .iter()
            .any(|t| t.ends_with(" \u{b7} 1 pane open")),
        "{:?}",
        drawn(&app)
    );
    press(&mut app, Stop::Primary);
    assert_eq!(sent_named(&app, "pane.focus"), [&json!({"pane": "p9"})]);
    // The split's other half, and the chords from a field.
    let mut app = on(stub(), "h1");
    press(&mut app, Stop::Chevron);
    let titles: Vec<String> = menu::rows(&app).into_iter().map(|r| r.title).collect();
    assert_eq!(titles, ["New Tab", "Split Right"]);
    let mut app = on(stub(), "h1");
    press(&mut app, Stop::Field(Field::User));
    press_key(
        &mut app,
        ModifiersState::ALT,
        winit::keyboard::Key::Named(NamedKey::Enter),
        None,
    );
    assert_eq!(
        sent_named(&app, "remote.open_session")[0]["placement"],
        json!("split")
    );
}

#[test]
fn upload_and_download_need_an_open_pane() {
    let mut app = on(stub(), "h1");
    press(&mut app, Stop::Upload);
    press(&mut app, Stop::Download);
    assert!(app.overlay == Overlay::ConnectionsView);
    assert!(app.form.is_none());
    let spoken = spoken_rows(&app);
    for want in [
        "Upload\u{2026}, dimmed, Open a pane on this host first",
        "Download\u{2026}, dimmed, Open a pane on this host first",
    ] {
        assert!(spoken.contains(&want.to_owned()), "{spoken:#?}");
    }
    let mut app = on(stub(), "h1");
    give_pane(&mut app, "h1", "orders-db");
    press(&mut app, Stop::Upload);
    assert!(app.overlay == Overlay::Palette);
    assert_eq!(app.form.as_ref().expect("form").action, "host.copy_to");
    assert!(app.cx_is_under());
}

#[test]
fn the_menu_lists_the_boards_items_in_order_with_chords() {
    let mut app = on(stub(), "h1");
    give_pane(&mut app, "h1", "orders-db");
    press_key(
        &mut app,
        primary_mod(),
        winit::keyboard::Key::Character("k".into()),
        Some("k"),
    );
    let rows = menu::rows(&app);
    let titles: Vec<&str> = rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Go to Pane",
            "Split Right",
            "New Tab",
            "Forwards\u{2026}",
            "Upload File\u{2026}",
            "Download File\u{2026}",
            "Add to Favorites",
            "Host Details",
            "Install Key\u{2026}",
            "Test Connection",
            "Activity",
            "Agent Access",
            "Remove Host",
        ]
    );
    let ruled: Vec<&str> = rows
        .iter()
        .filter(|r| r.rule)
        .map(|r| r.title.as_str())
        .collect();
    assert_eq!(ruled, ["Host Details", "Remove Host"]);
    let format = |c: &str| crate::app::kit::format_chord(c, crate::app::kit::MAC);
    let command = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let chords: Vec<Option<String>> = [0, 1, 2, 6, 7].map(|i| rows[i].hint.clone()).into();
    assert_eq!(
        chords,
        [
            Some(format("enter")),
            Some(format("alt+enter")),
            Some(format(&format!("{command}+enter"))),
            Some(format("ctrl+d")),
            Some(format(&format!("{command}+i"))),
        ]
    );
    assert_eq!(rows[12].hint.as_deref(), Some("Close panes first"));
    assert!(!rows[12].enabled);
    // A favorite offers to stop being one.
    named(&mut app, NamedKey::Escape);
    let mut app = on(self::stub(), "h5");
    menu::open_host_menu(&mut app, "h5", None);
    let at = menu::rows(&app)
        .iter()
        .position(|r| r.title == "Remove from Favorites")
        .expect("favorite");
    menu::run(&mut app, at);
    assert_eq!(edits(&app), [json!({"host_id": "h5", "favorite": false})]);
    // Install Key and Test Connection ask for their cards.
    for (title, card) in [
        (
            "Install Key\u{2026}",
            Card::InstallKey {
                host_id: "h1".into(),
                key: None,
            },
        ),
        (
            "Test Connection",
            Card::Test {
                host_id: "h1".into(),
            },
        ),
    ] {
        let mut app = on(self::stub(), "h1");
        menu::open_host_menu(&mut app, "h1", None);
        let at = menu::rows(&app)
            .iter()
            .position(|r| r.title == title)
            .unwrap();
        menu::run(&mut app, at);
        if matches!(card, Card::InstallKey { .. }) {
            assert_eq!(app.cx.card, Some(card));
        }
    }
}

#[test]
fn a_test_says_its_outcome_on_the_card() {
    let mut app = on(stub(), "h1");
    let card = Card::Test {
        host_id: "h1".into(),
    };
    app.cx_card(card.clone());
    app.cx_answered(
        "host.check",
        &json!({"ok": true, "reached": {"host": "orders-db.example"},
            "checks": [{"check": "link", "state": "ok"}]}),
    );
    assert!(says(&app, "Reached orders-db.example"));
    app.cx_card(card);
    app.cx_answered(
        "host.check",
        &json!({"ok": false,
            "checks": [{"check": "link", "state": "failed", "detail": "no route"}]}),
    );
    assert!(says(&app, "no route"));
}

#[test]
fn a_host_from_the_ssh_config_shows_the_follow_card_and_edit_here_reveals_fields() {
    let mut hosts = fleet();
    hosts[0]["ssh_alias"] = json!("orders-db");
    hosts[0]["source"] = json!("/etc/demo/config");
    hosts[0]["user"] = Value::Null;
    let mut app = on(stub_with(hosts), "h1");
    let asked = crate::app::cx::view::tests::launched(&app);
    assert!(asked.contains(&(
        "host.import_ssh_config".to_owned(),
        json!({"names_only": true, "limit": 256, "path": "/etc/demo/config"})
    )));
    app.cx_answered(
        "host.import_ssh_config",
        &json!({"path": "/etc/demo/config", "candidates": [{"alias": "orders-db", "written":
            {"hostname": "10.1.1.1", "user": "from-config"}}]}),
    );
    let text = drawn(&app).join(" ");
    assert!(text.contains("Follows /etc/demo/config."), "{text}");
    for want in ["Open the File", "Edit Here Instead", "From your SSH config"] {
        assert!(says(&app, want), "{want}: {text}");
    }
    assert!(says(&app, "from-config"));
    assert!(draw::rect_of(&app, Stop::Field(Field::User)).is_some());
    press(&mut app, Stop::Field(Field::User));
    app.cx_text("x");
    assert!(!app.cx.panel.drafts.of_host("h1"), "read-only until asked");
    press(&mut app, Stop::CardOpen);
    assert!(
        sent(&app)
            .iter()
            .any(|(n, p)| n == "open_file" && p["url"] == "file:///etc/demo/config")
    );
    press(&mut app, Stop::CardEdit);
    app.cx_text("zed");
    named(&mut app, NamedKey::Enter);
    assert_eq!(edits(&app), [json!({"host_id": "h1", "user": "zed"})]);
    assert!(!says(&app, "Edit Here Instead"));
}

#[test]
fn keys_list_shows_loaded_and_not_loaded_without_reading_key_files() {
    let mut app = on(stub(), "h1");
    let calls = sent(&app).len();
    app.cx_answered(
        "sshkey.list",
        &json!({"keys": [
            {"file": "/home/x/.ssh/id_ed25519", "in_agent": true, "fingerprint": "SHA256:a"},
            {"file": "/home/x/.ssh/deploy_ed25519", "in_agent": false, "fingerprint": "SHA256:b"}]}),
    );
    assert!(says(&app, "Loaded"));
    press(&mut app, Stop::Field(Field::Key));
    let rows: Vec<(String, Option<String>)> = menu::rows(&app)
        .into_iter()
        .map(|r| (r.title, r.hint))
        .collect();
    assert_eq!(
        rows,
        [
            ("id_ed25519".to_owned(), Some("Loaded".to_owned())),
            ("deploy_ed25519".to_owned(), Some("Not loaded".to_owned())),
            ("Default (ssh decides)".to_owned(), None),
        ]
    );
    assert_eq!(sent(&app).len(), calls, "nothing more was asked");
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        edits(&app),
        [json!({"host_id": "h1", "identity_file": "/home/x/.ssh/deploy_ed25519"})]
    );
}

#[test]
fn fields_are_announced_with_their_values_and_errors() {
    let app = on(stub(), "h1");
    let spoken = spoken_rows(&app);
    for want in [
        "prod, protected",
        "Host sections, tab list",
        "Settings, tab, 5 of 5, selected",
        "Address, orders-db.example",
        "User, ops",
        "Port, 22",
        "Connect through, me@bastion.example",
        "Key, id_ed25519",
        "Group, Production",
        "Environment, prod, from group",
        "Tags, postgres",
        "Test Connection, button",
    ] {
        assert!(spoken.contains(&want.to_owned()), "{want}: {spoken:#?}");
    }
}

#[test]
fn hostile_values_from_core_are_cleaned() {
    let mut hosts = fleet();
    let bad = "a\u{1b}[31m\u{202e}b";
    hosts[0]["host"] = json!(bad);
    hosts[0]["user"] = json!(bad);
    hosts[0]["tags"] = json!([bad]);
    hosts[0]["proxy_jump"] = json!(bad);
    hosts[0]["label"] = json!(format!("{bad}{}", "x".repeat(4000)));
    let mut app = on(stub_with(hosts), "h1");
    app.cx_answered(
        "sshkey.list",
        &json!({"keys": [{"file": format!("/k/{bad}"), "in_agent": true}]}),
    );
    for text in drawn(&app).into_iter().chain(spoken_rows(&app)) {
        assert!(
            !text.chars().any(|c| c.is_control() || c == '\u{202e}'),
            "{text:?}"
        );
        assert!(text.chars().count() < 1000);
    }
}

#[test]
fn no_secret_field_exists() {
    const ALLOWED: [&str; 12] = [
        "host_id",
        "host",
        "user",
        "port",
        "proxy_jump",
        "identity_file",
        "group",
        "environment",
        "tags",
        "upload_dir",
        "forward_agent",
        "identities_only",
    ];
    let mut app = on(stub(), "h1");
    press(&mut app, Stop::MoreOptions);
    retype(&mut app, Field::UploadDir, "/srv/in");
    named(&mut app, NamedKey::Enter);
    press(&mut app, Stop::Field(Field::IdentitiesOnly));
    retype(&mut app, Field::Tags, "eu,");
    let all = edits(&app);
    assert_eq!(all.len(), 3, "{all:?}");
    assert_eq!(all[2]["tags"], json!(["postgres", "eu"]));
    for edit in all {
        for key in edit.as_object().expect("params").keys() {
            assert!(ALLOWED.contains(&key.as_str()), "{key}");
        }
    }
    let _ = app_at(440, stub(), manage());
}

#[test]
fn what_scrolls_never_shows_under_the_footer_or_over_the_tabs() {
    let mut app = app_at(440, stub(), manage());
    select_host(&mut app, "h1");
    super::switch_tab(&mut app, super::SETTINGS);
    press(&mut app, Stop::MoreOptions);
    let footer = draw::rect_of(&app, Stop::Test).expect("footer")[1];
    let tabs = draw::rect_of(&app, Stop::Tabs).expect("tabs");
    for scrolled in [0.0, 10_000.0] {
        draw::scroll_by(&mut app, scrolled);
        let mut scene = crate::app::gpu::UiScene::default();
        let size = app.geometry().viewport;
        crate::app::cx::view::draw(&app, &mut scene, size[2], size[3]);
        for text in scene.texts() {
            if ![
                "More options",
                "Upload folder",
                "Address",
                "Use only this key",
            ]
            .contains(&text.text.as_str())
            {
                continue;
            }
            let [_, y, _, h] = text.clip.unwrap_or(text.rect);
            assert!(
                h == 0.0 || (y + h <= footer && y >= tabs[1] + tabs[3]),
                "{} at {y}+{h}, footer {footer}",
                text.text
            );
        }
    }
}

/// A typed edit saves by itself and the last one can be undone.
#[path = "panel_undo_tests.rs"]
mod undo;

/// The same, against a real Core and two windows.
#[path = "panel_undo_real_tests.rs"]
mod undo_real;

/// A host opens on what can be done with it; its settings are the last tab.
#[path = "panel_overview_tests.rs"]
mod overview;

/// Saved before it is used.
#[path = "panel_settle_tests.rs"]
mod settle;

/// Taken exactly or not at all.
#[path = "exact_text_tests.rs"]
mod exact;

/// Pressed by a screen reader.
#[path = "a11y_bound_tests.rs"]
mod bound;

/// A service older than this window.
#[path = "older_tests.rs"]
mod older;

/// An edit the service was too busy for is not refused: the next Connect sends it again.
#[test]
fn a_busy_edit_is_sent_again_by_the_next_connect() {
    let mut stub = stub();
    stub.replies.insert(
        "host.edit".to_owned(),
        Err(seyal_protocol::ErrorBody::new(
            "busy",
            "the service is busy",
        )),
    );
    let mut app = on(stub, "h1");
    retype(&mut app, Field::User, "deploy");
    named(&mut app, NamedKey::Enter);
    let sent = edits(&app).len();
    assert_eq!(sent, 1);
    assert!(!spoken_rows(&app).iter().any(|r| r.contains("invalid")));
    assert!(!super::settle(&mut app, "h1"), "still not saved");
    assert_eq!(edits(&app).len(), sent + 1);
    let view = app.cx.view.stub.as_mut().expect("stub");
    view.replies.remove("host.edit");
    assert!(super::settle(&mut app, "h1"));
    assert_eq!(edits(&app).len(), sent + 2);
}

/// Return in Connect through saves what was typed, or the host called exactly that: never
/// another whose name only starts with it.
#[test]
fn connect_through_never_takes_another_host_for_the_one_typed() {
    let named_hosts = |labels: &[&str]| {
        let mut all = fleet();
        for (i, label) in labels.iter().enumerate() {
            let mut row = all[1].clone();
            row["host_id"] = json!(format!("g{i}"));
            row["label"] = json!(label);
            row["host"] = json!(format!("{label}.example"));
            row["user"] = json!("ops");
            all.push(row);
        }
        all
    };
    for (labels, text, want) in [
        (["gw-old", "gw"], "gw", "ops@gw.example"),
        (["gw-prod", "gw-test"], "gw", "gw"),
    ] {
        let mut app = on(stub_with(named_hosts(&labels)), "h1");
        press(&mut app, Stop::Field(Field::Through));
        named(&mut app, NamedKey::Escape);
        app.cx_text(text);
        named(&mut app, NamedKey::Enter);
        assert_eq!(
            edits(&app)[0]["proxy_jump"],
            json!(format!("me@bastion.example,{want}")),
            "{labels:?}"
        );
    }
}

/// A label that reads like an address does not stand for one that goes elsewhere.
#[test]
fn connect_through_keeps_the_address_typed_over_a_label_like_it() {
    for text in ["ops@gw", "gw:2222", "ops@gw:2222"] {
        let mut all = fleet();
        let mut row = all[1].clone();
        row["host_id"] = json!("g0");
        row["label"] = json!(text);
        row["host"] = json!("elsewhere.example");
        row["user"] = json!("ops");
        all.push(row);
        let mut app = on(stub_with(all), "h1");
        press(&mut app, Stop::Field(Field::Through));
        named(&mut app, NamedKey::Escape);
        app.cx_text(text);
        named(&mut app, NamedKey::Enter);
        assert_eq!(
            edits(&app)[0]["proxy_jump"],
            json!(format!("me@bastion.example,{text}")),
        );
    }
}

/// An IPv6 address goes in brackets wherever a port may follow it.
#[test]
fn an_ipv6_jump_host_is_written_in_brackets() {
    for (port, want, shown) in [
        (json!(2222), "ops@[fd00::1]:2222", "ops@[fd00::1]:2222"),
        (Value::Null, "ops@[fd00::1]", "ops@fd00::1"),
    ] {
        let mut all = fleet();
        all[1]["host"] = json!("fd00::1");
        all[1]["user"] = json!("ops");
        all[1]["port"] = port;
        let label = all[1]["label"].as_str().unwrap().to_owned();
        let mut app = on(stub_with(all), "h1");
        press(&mut app, Stop::Field(Field::Through));
        let rows = menu::rows(&app);
        let at = rows.iter().position(|r| r.title == label).expect("listed");
        assert_eq!(rows[at].hint.as_deref(), Some(shown));
        menu::run(&mut app, at);
        assert_eq!(
            edits(&app)[0]["proxy_jump"],
            json!(format!("me@bastion.example,{want}"))
        );
    }
}

/// A shown address with brackets is still the address as typed without them.
#[test]
fn a_bracketed_address_matches_what_is_typed_either_way() {
    for typed in ["me@[fd00::1]:2222", "me@fd00::1:2222"] {
        assert!(
            crate::app::cx::hosts::same_address(typed, "me@[fd00::1]:2222"),
            "{typed}"
        );
    }
}

/// A host from the SSH config is never said to use port 22 when that is not known.
#[test]
fn an_imported_hosts_port_is_the_configs_or_said_to_be() {
    for (reply, want) in [
        (None, "From your SSH config"),
        (
            Some(json!({"candidates": [{"alias": "prod-db",
                "effective": {"hostname": "db.example", "user": "ops", "port": 2222}}]})),
            "2222",
        ),
    ] {
        let mut all = fleet();
        all[0]["ssh_alias"] = json!("prod-db");
        all[0]["source"] = json!("/srv/cfg");
        all[0]["port"] = Value::Null;
        let mut app = on(stub_with(all), "h1");
        if let Some(reply) = reply {
            app.cx_answered("host.import_ssh_config", &reply);
        }
        for unlocked in [false, true] {
            if unlocked {
                press(&mut app, Stop::CardEdit);
                named(&mut app, NamedKey::Tab);
            }
            assert!(
                spoken_rows(&app)
                    .iter()
                    .any(|r| r.starts_with(&format!("Port, {want}"))),
                "{unlocked}: {:?}",
                spoken_rows(&app)
            );
            assert!(!says(&app, "22"), "{:?}", drawn(&app));
            assert!(!says(&app, "From\u{2026}"), "read whole: {:?}", drawn(&app));
        }
    }
}

/// Several tags pasted at once: the refused one and all after it stay typed.
#[test]
fn tags_after_a_refused_one_are_not_lost() {
    let mut app = on(stub(), "h1");
    press(&mut app, Stop::Field(Field::Tags));
    app.cx_text("eu west,prod,db");
    assert!(edits(&app).is_empty(), "{:?}", edits(&app));
    let draft = app.cx.panel.drafts.get("h1", Field::Tags).expect("kept");
    assert_eq!(draft.text, "eu west,prod,db");
    assert!(draft.error.is_some());
}

fn keys_reply() -> Value {
    json!({"keys": [{"file": "/home/x/.ssh/work", "in_agent": true},
        {"file": "/home/x/.ssh/id_ed25519", "in_agent": false}]})
}

/// A menu opened before the keys were read keeps the row that was lit, by what it is.
#[test]
fn the_key_list_keeps_its_lit_row_when_the_keys_arrive() {
    // A host with no key: Default stays lit, though the keys go in above it.
    let mut app = on(stub(), "h2");
    press(&mut app, Stop::Field(Field::Key));
    assert_eq!(menu::rows(&app).len(), 1);
    assert!(app.cx_answered("sshkey.list", &keys_reply()));
    named(&mut app, NamedKey::Enter);
    assert!(
        edits(&app).iter().all(|e| e["identity_file"].is_null()),
        "{:?}",
        edits(&app)
    );
    // A host with a key: its own is lit once it is listed, and nothing else is saved.
    let mut app = on(stub(), "h1");
    press(&mut app, Stop::Field(Field::Key));
    app.cx_answered("sshkey.list", &keys_reply());
    named(&mut app, NamedKey::Enter);
    assert!(
        edits(&app)
            .iter()
            .all(|e| e["identity_file"] == "/home/x/.ssh/id_ed25519"),
        "{:?}",
        edits(&app)
    );
}

/// The line that says keys are left out is not taken for Default.
#[test]
fn a_list_with_keys_left_out_keeps_default_lit() {
    let mut app = on(stub(), "h2");
    press(&mut app, Stop::Field(Field::Key));
    let mut reply = keys_reply();
    reply["omitted"] = json!(3);
    app.cx_answered("sshkey.list", &reply);
    let at = menu::lit(&app).expect("lit");
    assert_eq!(menu::rows(&app)[at].title, "Default (ssh decides)");
}

/// The host menu keeps its lit row when rows above it come and go.
#[test]
fn the_host_menu_keeps_its_lit_row_when_a_pane_opens() {
    let mut app = on(stub(), "h2");
    menu::open_host_menu(&mut app, "h2", None);
    named(&mut app, NamedKey::ArrowDown);
    let lit = |app: &App| menu::rows(app)[menu::lit(app).expect("lit")].title.clone();
    let (before, count) = (lit(&app), menu::rows(&app).len());
    give_pane(&mut app, "h2", "staging-web");
    assert!(menu::rows(&app).len() > count, "a row came in above");
    assert_eq!(lit(&app), before);
}

/// The wheel reaches every row of a long pick list.
#[test]
fn the_wheel_scrolls_a_long_pick_list() {
    let mut all = fleet();
    for i in 0..30 {
        let mut row = all[1].clone();
        row["host_id"] = json!(format!("g{i}"));
        row["label"] = json!(format!("extra-{i:02}"));
        row["group"] = json!(format!("zz-{i:02}"));
        all.push(row);
    }
    let mut app = on(stub_with(all), "h1");
    press(&mut app, Stop::Field(Field::Group));
    let count = menu::rows(&app).len();
    assert!(count > 20, "{count}");
    let shown = |app: &App| -> Vec<usize> {
        let area = crate::app::cx::view::view_area(app);
        let (_, rows) = menu::placed(app, area).expect("open");
        rows.into_iter().map(|(i, _)| i).collect()
    };
    assert!(!shown(&app).contains(&(count - 1)));
    let [x, y, w, _] = {
        let area = crate::app::cx::view::view_area(&app);
        menu::placed(&app, area).expect("open").0
    };
    app.pointer = (
        f64::from((x + w * 0.5) * app.scale),
        f64::from((y + 30.0) * app.scale),
    );
    crate::app::cx::view::wheel(
        &mut app,
        winit::event::MouseScrollDelta::LineDelta(0.0, -60.0),
    );
    assert!(shown(&app).contains(&(count - 1)), "{:?}", shown(&app));
    crate::app::cx::view::wheel(
        &mut app,
        winit::event::MouseScrollDelta::LineDelta(0.0, 60.0),
    );
    assert!(shown(&app).contains(&0), "{:?}", shown(&app));
}

/// A refused value that stops a connect is come back to where it can be read and changed.
#[test]
fn a_refused_draft_is_shown_as_typed_when_it_is_come_back_to() {
    let mut all = fleet();
    all[0]["ssh_alias"] = json!("prod-db");
    all[0]["source"] = json!("/srv/cfg");
    let mut app = on(stub_with(all), "h1");
    press(&mut app, Stop::CardEdit);
    retype(&mut app, Field::Port, "70000");
    named(&mut app, NamedKey::Tab);
    app.cx_close();
    app.cx_show(manage());
    select_host(&mut app, "h1");
    assert!(!crate::app::cx::panel::settle(&mut app, "h1"));
    assert!(says(&app, "70000"), "{:?}", drawn(&app));

    // An upload folder is under More options: they open.
    let mut app = on(stub(), "h1");
    app.cx
        .panel
        .drafts
        .set("h1", Field::UploadDir, "relative".into());
    app.cx
        .panel
        .drafts
        .refuse("h1", Field::UploadDir, "Must be absolute.".into());
    assert!(!crate::app::cx::panel::settle(&mut app, "h1"));
    assert!(app.cx.panel.more);
}

#[path = "rest_tests.rs"]
mod rest;

/// Pages of the SSH config, key states and the shared tag rule.
#[path = "r17_tests.rs"]
mod r17;

#[path = "panel_keep_tests.rs"]
mod keep;

#[test]
fn removing_reads_the_host_fresh_at_the_press_not_the_list_drawn_earlier() {
    let mut app = on(stub_with(fleet_hosts()), "h4");
    // After the view was drawn, something else connected the host and opened a forward.
    let mut now = fleet_hosts();
    now[3]["state"] = json!("connected");
    now[3]["forwards_open"] = json!(1);
    app.cx
        .view
        .stub
        .as_mut()
        .expect("the stand-in")
        .replies
        .insert("host.list".to_owned(), Ok(json!(now)));
    press(&mut app, Stop::Remove);
    let card = app.confirm.clone().expect("it asks");
    assert!(card.detail.contains("connection closes"), "{}", card.detail);
    assert!(sent_named(&app, "host.remove").is_empty());
    // A connection being made by anybody counts, and so does a list that cannot be read.
    let mut making = fleet_hosts();
    making[3]["connecting"] = json!(true);
    let mut app = on(stub_with(fleet_hosts()), "h4");
    app.cx
        .view
        .stub
        .as_mut()
        .unwrap()
        .replies
        .insert("host.list".into(), Ok(json!(making)));
    press(&mut app, Stop::Remove);
    assert!(
        app.confirm.is_some(),
        "a connection being made is cancelled by removal"
    );
    let mut app = on(stub_with(fleet_hosts()), "h4");
    app.cx
        .view
        .stub
        .as_mut()
        .unwrap()
        .replies
        .insert("host.list".into(), Ok(json!("odd")));
    press(&mut app, Stop::Remove);
    assert!(app.confirm.is_some(), "an answer that is not a list asks");
}
