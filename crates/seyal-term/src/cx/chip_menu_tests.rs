//! The host chip's menus. Core is stood in for wherever an item would run something, so no test
//! starts ssh and nothing is contacted.

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::*;
use crate::app::cx::recovery::Stub;
use crate::app::keyboard::KeyInput;
use crate::app::ui_tests::app_with_real_tabs;
use crate::clipboard::RealClipboard;

/// A window with one local pane and a saved host that Core knows, with one open forward rule's
/// worth of records and nothing running anywhere else.
fn window() -> (App, String) {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    let host = app.call(
        "host.add",
        json!({"label": "orders-db", "host": "10.0.4.21", "user": "ops"}),
    )["host_id"]
        .as_str()
        .expect("host id")
        .to_owned();
    app.cx.recovery.stub = Some(Stub::default());
    app.force_dirty = true;
    app.sync();
    (app, host)
}

fn set_row(app: &mut App, extra: Value) {
    let mut row = json!({"pane": app.focused, "workspace": app.workspace, "tab": app.tab});
    for (key, value) in extra.as_object().into_iter().flatten() {
        row[key] = value.clone();
    }
    app.panels
        .replace_pane_rows(panels::pane_rows(&json!({"rows": [row]})));
}

fn typed(app: &mut App, destination: &str, user: Option<&str>, port: Option<u16>) {
    set_row(
        app,
        json!({"identity": {"typed": {"destination": destination, "user": user, "port": port}}}),
    );
}

fn saved(app: &mut App, host: &str) {
    set_row(
        app,
        json!({"host": "ops@10.0.4.21", "saved_host": {"id": host, "label": "orders-db"}}),
    );
}

/// Presses the chip of the focused pane, where it is drawn.
fn press_chip(app: &mut App) -> bool {
    let pane = app.focused.clone();
    let Some([x, y, w, h]) = app.pane_location_rect(&pane) else {
        return false;
    };
    app.chip_menu_click(&pane, (x + w * 0.5, y + h * 0.5))
}

fn menu(app: &App) -> &Menu {
    app.cx.chip.open.as_ref().expect("menu")
}

fn labels(app: &App) -> Vec<String> {
    menu(app).items.iter().map(|i| i.label.clone()).collect()
}

/// Presses the item that says `label`, where it is drawn.
fn pick(app: &mut App, label: &str) {
    let [_, _, width, height] = app.geometry().viewport;
    let at = menu(app)
        .items
        .iter()
        .position(|i| i.label == label)
        .unwrap_or_else(|| panic!("no {label}"));
    let (_, [x, y, w, h]) = place(menu(app), width, height).rows[at];
    assert!(app.chip_menu_pick((x + w * 0.5, y + h * 0.5)));
}

fn asked(app: &App) -> Vec<(String, Value)> {
    app.cx
        .recovery
        .stub
        .as_ref()
        .map(|stub| stub.asked.clone())
        .unwrap_or_default()
}

fn key(app: &mut App, key: WinitKey) {
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
}

#[test]
fn a_typed_ssh_chip_says_likely_and_opens_the_three_item_menu() {
    let (mut app, _) = window();
    typed(&mut app, "10.0.4.40", Some("deploy"), None);
    let chip = app
        .pane_location(app.panels.pane_metadata(&app.focused))
        .expect("chip");
    assert_eq!(chip.label, "10.0.4.40 (likely)");
    assert!(press_chip(&mut app));
    assert!(app.cx_open());
    assert_eq!(menu(&app).caption, "10.0.4.40 (likely)");
    assert_eq!(
        labels(&app),
        ["Save as Host\u{2026}", "New Pane Here", "Copy Address"]
    );
    assert_eq!(
        menu(&app).footer,
        Some("Forwards and files need a saved host.")
    );
    app.chip_menu_close();
    assert_eq!(
        app.chip_rows()[0].1,
        "10.0.4.40, likely: read from the command, not confirmed, host menu"
    );
}

#[test]
fn save_as_host_opens_new_host_with_the_address() {
    for (port, text) in [
        (None, "deploy@10.0.4.40"),
        (Some(2222), "deploy@10.0.4.40:2222"),
    ] {
        let (mut app, _) = window();
        typed(&mut app, "10.0.4.40", Some("deploy"), port);
        assert!(press_chip(&mut app));
        pick(&mut app, "Save as Host\u{2026}");
        assert_eq!(app.overlay, Overlay::ConnectionsView);
        let shown = app.cx.request.clone().expect("request");
        assert!(shown.new_host);
        assert_eq!(shown.text.as_deref(), Some(text));
        assert!(!app.chip_menu_open());
    }
}

/// A pane's `ssh` line can say more than an address. Only Core can name its own route
/// (`typed_id`); without that the person chooses, whatever else was typed to that address.
#[test]
fn new_pane_here_opens_only_the_panes_own_route_and_else_asks() {
    let remembered = json!({"enabled": true, "hosts": [
        {"id": "t_2", "user": "deploy", "host": "10.0.4.40", "port": null}]});
    let row = |port: Option<u16>, id: Option<&str>, replay: bool| {
        json!({"identity": {"typed": {"destination": "10.0.4.40", "user": "deploy",
            "port": port, "typed_id": id, "replay": replay}}})
    };
    let new_pane = |list: &Value, row: Value| {
        let (mut app, _) = window();
        let stub = app.cx.recovery.stub.as_mut().expect("stub");
        stub.replies.insert("host.typed_list".into(), list.clone());
        set_row(&mut app, row);
        assert!(press_chip(&mut app));
        pick(&mut app, "New Pane Here");
        let opened: Vec<_> = asked(&app)
            .into_iter()
            .filter(|(name, _)| name == "remote.open_typed")
            .collect();
        (app, opened)
    };
    let (app, opened) = new_pane(&remembered, row(None, Some("t_9"), true));
    let want =
        json!({"pane": app.focused, "placement": "split", "dir": "right", "typed_id": "t_9"});
    assert_eq!(opened, [("remote.open_typed".into(), want)]);
    for (list, port, id, replay, text) in [
        (&remembered, None, None, true, "deploy@10.0.4.40"),
        (&Value::Null, None, None, true, "deploy@10.0.4.40"),
        (
            &Value::Null,
            Some(2222),
            None,
            true,
            "deploy@10.0.4.40:2222",
        ),
        (&remembered, None, Some("t_2"), false, "deploy@10.0.4.40"),
    ] {
        let (app, opened) = new_pane(list, row(port, id, replay));
        assert!(opened.is_empty(), "{opened:?}");
        assert_eq!(app.overlay, Overlay::QuickConnect);
        assert_eq!(
            app.cx.request.as_ref().and_then(|r| r.text.as_deref()),
            Some(text)
        );
    }
}

/// Core says the line was nothing but user, host and port: those write it again in full.
#[test]
fn a_plain_line_with_no_remembered_route_opens_that_address_as_a_split() {
    let row = |port: Option<u16>, id: Option<&str>, plain: bool| {
        json!({"identity": {"typed": {"destination": "10.0.4.40", "user": "deploy",
            "port": port, "typed_id": id, "replay": true, "plain": plain}}})
    };
    for (port, text) in [
        (None, "deploy@10.0.4.40"),
        (Some(2222), "ssh -p 2222 deploy@10.0.4.40"),
    ] {
        let (mut app, _) = window();
        set_row(&mut app, row(port, None, true));
        assert!(press_chip(&mut app));
        pick(&mut app, "New Pane Here");
        let want = json!({"pane": app.focused, "placement": "split", "dir": "right", "text": text});
        assert_eq!(
            asked(&app).last(),
            Some(&("remote.open_typed".into(), want))
        );
    }
    // The route Core remembers wins; without `plain` the person chooses.
    let (mut app, _) = window();
    set_row(&mut app, row(None, Some("t_9"), true));
    assert!(press_chip(&mut app));
    pick(&mut app, "New Pane Here");
    assert_eq!(asked(&app).last().expect("asked").1["typed_id"], "t_9");
    let (mut app, _) = window();
    set_row(&mut app, row(None, None, false));
    assert!(press_chip(&mut app));
    pick(&mut app, "New Pane Here");
    assert!(asked(&app).iter().all(|(n, _)| n != "remote.open_typed"));
    assert_eq!(app.overlay, Overlay::QuickConnect);
}

#[test]
fn copy_address_copies_the_cleaned_address() {
    let (mut app, _) = window();
    typed(
        &mut app,
        "10.0.4.40\u{202e}\u{1b}",
        Some("deploy"),
        Some(2222),
    );
    assert!(press_chip(&mut app));
    RealClipboard::reset();
    pick(&mut app, "Copy Address");
    assert_eq!(
        RealClipboard::peek().as_deref(),
        Some("deploy@10.0.4.40:2222")
    );
    assert!(asked(&app).is_empty());
}

#[test]
fn a_typed_chip_offers_no_forwards_or_files() {
    let (mut app, _) = window();
    typed(&mut app, "10.0.4.40", None, None);
    assert!(press_chip(&mut app));
    for label in labels(&app) {
        assert!(
            !["Forwards", "Upload", "Download"]
                .iter()
                .any(|w| label.starts_with(w)),
            "{label}"
        );
    }
}

#[test]
fn a_saved_host_chip_lists_the_boards_items_in_order_with_counts() {
    let (mut app, host) = window();
    app.call(
        "token.issue",
        json!({"label": "bot", "kind": "agent", "subject": "demo-agent", "ttl_secs": 3600,
            "scopes": ["read"], "hosts": [host]}),
    );
    saved(&mut app, &host);
    assert!(press_chip(&mut app));
    assert_eq!(menu(&app).caption, "orders-db \u{b7} ops@10.0.4.21");
    assert_eq!(
        labels(&app),
        [
            "New Pane Here",
            "Forwards\u{2026}",
            "Upload File\u{2026}",
            "Download File\u{2026}",
            "Host Details",
            "Install Key\u{2026}",
            "Activity",
            "Agent Access",
        ]
    );
    let right: Vec<&str> = menu(&app).items.iter().map(|i| i.right.as_str()).collect();
    // No forward is open, so its count is blank; one grant names the host.
    assert_eq!(right, ["", "", "", "", "", "", "", "1"]);
    assert!(menu(&app).items.iter().all(|i| i.enabled));
    assert!(menu(&app).items[4].ruled);
    app.chip_menu_close();
    assert_eq!(app.chip_rows()[0].1, "orders-db, host menu");
}

#[test]
fn a_restored_saved_pane_has_no_file_copies() {
    let (mut app, host) = window();
    set_row(
        &mut app,
        json!({"saved_host": {"id": host, "label": "orders-db"}}),
    );
    assert!(press_chip(&mut app));
    let off: Vec<&str> = menu(&app)
        .items
        .iter()
        .filter(|i| !i.enabled)
        .map(|i| i.label.as_str())
        .collect();
    assert_eq!(off, ["Upload File\u{2026}", "Download File\u{2026}"]);
}

#[test]
fn each_saved_item_calls_the_right_action_for_this_pane() {
    let (mut app, host) = window();
    let pane = app.focused.clone();
    saved(&mut app, &host);
    assert!(press_chip(&mut app));
    pick(&mut app, "New Pane Here");
    assert_eq!(
        asked(&app),
        [(
            "remote.open_session".to_owned(),
            json!({"host_id": host, "pane": pane, "placement": "split", "dir": "right"})
        )]
    );
    for (label, tab) in [
        ("Forwards\u{2026}", "forwards"),
        ("Host Details", "details"),
        ("Activity", "activity"),
        ("Agent Access", "agents"),
        ("Install Key\u{2026}", "details"),
    ] {
        saved(&mut app, &host);
        assert!(press_chip(&mut app), "{label}");
        pick(&mut app, label);
        assert_eq!(app.overlay, Overlay::ConnectionsView, "{label}");
        let shown = app.cx.request.clone().expect("request");
        assert_eq!(shown.host_id.as_deref(), Some(host.as_str()), "{label}");
        assert_eq!(shown.tab.as_deref(), Some(tab), "{label}");
        app.cx_close();
    }
    assert_eq!(
        app.cx.card,
        Some(crate::app::cx::cards::Card::InstallKey {
            host_id: host.clone(),
            key: None
        })
    );
    for (label, form) in [
        ("Upload File\u{2026}", "host.copy_to"),
        ("Download File\u{2026}", "host.copy_from"),
    ] {
        app.set_overlay(Overlay::None);
        app.popover_transition = None;
        saved(&mut app, &host);
        assert!(press_chip(&mut app), "{label}");
        pick(&mut app, label);
        assert_eq!(app.overlay, Overlay::Palette, "{label}");
        // The form opens once its worker has answered.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.form.is_none() {
            assert!(std::time::Instant::now() < until, "{label}: no form");
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.poll_palette();
        }
        let opened = app.form.as_ref().expect("form");
        assert_eq!(opened.action, form, "{label}");
        assert_eq!(opened.preset["host_id"], host.as_str(), "{label}");
        assert!(asked(&app).len() == 1, "a form asks Core to copy nothing");
    }
}

#[test]
fn the_menu_takes_input_and_esc_returns_the_keyboard_to_the_pane() {
    let (mut app, host) = window();
    saved(&mut app, &host);
    assert!(press_chip(&mut app));
    assert_eq!(menu(&app).selected, 0);
    key(&mut app, WinitKey::Named(NamedKey::ArrowDown));
    assert_eq!(menu(&app).selected, 1);
    key(&mut app, WinitKey::Named(NamedKey::ArrowUp));
    key(&mut app, WinitKey::Named(NamedKey::ArrowUp));
    assert_eq!(menu(&app).selected, 7);
    assert!(app.cx_open(), "keys, paste and drops come to the menu");
    assert!(app.cx_drop(None));
    key(&mut app, WinitKey::Named(NamedKey::Escape));
    assert!(!app.cx_open());
    // A press beside it closes it too.
    assert!(press_chip(&mut app));
    assert!(app.chip_menu_pick((1279.0, 719.0)));
    assert!(!app.cx_open());
    // And an overlay that opens replaces it.
    assert!(press_chip(&mut app));
    app.cx_ask(json!({"view": "quick"}));
    assert!(app.cx.chip.open.is_none());
}

#[test]
fn a_local_pane_and_an_unknown_location_have_no_menu() {
    let (mut app, _) = window();
    for extra in [
        json!({}),
        json!({"endpoint": "unknown", "identity": {"typed": {"destination": "10.0.4.40"}}}),
        // An ssh destination that no saved profile opened.
        json!({"host": "me@elsewhere.example"}),
    ] {
        set_row(&mut app, extra.clone());
        assert_eq!(app.chip_kind(&app.focused), None, "{extra}");
        assert!(!press_chip(&mut app), "{extra}");
        assert!(app.chip_rows().is_empty(), "{extra}");
    }
}

#[test]
fn hostile_destinations_are_cleaned() {
    let (mut app, _) = window();
    let long = format!("a\u{1b}]0;x\u{7}\u{202e}{}", "b".repeat(200));
    typed(&mut app, &long, Some("de\u{2066}ploy"), None);
    assert!(press_chip(&mut app));
    let said = format!(
        "{} {:?}",
        menu(&app).caption,
        menu(&app).typed.as_ref().expect("typed")
    );
    assert!(!said.contains(['\u{1b}', '\u{7}', '\u{202e}', '\u{2066}']));
    assert!(menu(&app).caption.chars().count() < 100);
}

#[test]
fn a_typed_chip_says_why_it_is_only_likely_under_the_pointer() {
    let (mut app, _) = window();
    typed(&mut app, "10.0.4.40", None, None);
    assert_eq!(app.chip_tooltip(), None);
    let pane = app.focused.clone();
    let [x, y, w, h] = app.pane_location_rect(&pane).expect("chip");
    let scale = f64::from(app.scale);
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(x + w * 0.5) * scale,
        f64::from(y + h * 0.5) * scale,
    ));
    // The pointer's move may have read the rows again.
    typed(&mut app, "10.0.4.40", None, None);
    assert_eq!(
        app.chip_tooltip().map(|(_, words)| words).as_deref(),
        Some("10.0.4.40, likely: read from the command, not confirmed")
    );
}

#[test]
fn save_as_host_from_the_chip_carries_the_route_and_a_port_of_22() {
    let (mut app, _) = window();
    set_row(
        &mut app,
        json!({"identity": {"typed": {"destination": "web", "port": 22, "replay": true,
            "plain": false, "jump": "bastion", "config_file": "/c/work.conf"}}}),
    );
    assert!(press_chip(&mut app));
    pick(&mut app, "Save as Host\u{2026}");
    let shown = app.cx.request.clone().expect("request");
    assert_eq!(
        shown.text.as_deref(),
        Some("ssh -p 22 -J bastion -F /c/work.conf web")
    );
    // A typed 22 opens again as typed.
    let (mut app, _) = window();
    set_row(
        &mut app,
        json!({"identity": {"typed": {"destination": "web", "port": 22, "replay": true,
            "plain": true}}}),
    );
    assert!(press_chip(&mut app));
    pick(&mut app, "New Pane Here");
    assert_eq!(
        asked(&app).last().expect("asked").1["text"],
        "ssh -p 22 web"
    );
}

#[test]
fn a_cleaned_destination_is_copied_but_never_saved_or_opened() {
    let (mut app, _) = window();
    typed(&mut app, "we\u{200b}b", None, None);
    assert!(press_chip(&mut app));
    assert_eq!(labels(&app), ["Copy Address"]);
}

#[test]
fn save_from_the_chip_says_what_a_replayable_line_loses() {
    let (mut app, _) = window();
    set_row(
        &mut app,
        json!({"identity": {"typed": {"destination": "web", "replay": true, "plain": false,
            "other_options": true}}}),
    );
    assert!(press_chip(&mut app));
    pick(&mut app, "Save as Host\u{2026}");
    let mut scene = UiScene::default();
    app.cx_draw(&mut scene, 1280.0, 720.0);
    let said: Vec<&str> = scene.texts().iter().map(|t| t.text.as_str()).collect();
    assert!(
        said.iter().any(|t| t.contains("remote command")),
        "{said:?}"
    );
}

/// The pane's menu counts the grants for an ssh destination on the host's machine, whoever the
/// user, and no other: from what Core itself answers.
#[test]
fn a_saved_host_chip_counts_destinations_on_the_hosts_machine() {
    let (mut app, host) = window();
    for to in ["root@10.0.4.21", "10.0.4.21", "ops@10.0.4.22"] {
        app.call(
            "token.issue",
            json!({"label": to, "kind": "agent", "subject": "demo-agent", "ttl_secs": 3600,
                "scopes": ["read", "control"], "hosts": [to]}),
        );
    }
    saved(&mut app, &host);
    assert!(press_chip(&mut app));
    let agents = menu(&app).items.iter().find(|i| i.label == "Agent Access");
    assert_eq!(agents.expect("listed").right, "2");
}

/// An overlay opened by another route closes the chip's menu for good.
#[test]
fn another_overlay_closes_the_chip_menu() {
    let (mut app, host) = window();
    saved(&mut app, &host);
    assert!(press_chip(&mut app));
    app.set_overlay(Overlay::Palette);
    app.set_overlay(Overlay::None);
    assert!(!app.chip_menu_open());
}

#[test]
fn a_cut_pane_title_is_said_whole_under_the_pointer_and_to_a_screen_reader() {
    let (mut app, _) = window();
    let pane = app.focused.clone();
    let long = "Rewrite the payment retry loop so failures back off ".repeat(3);
    let long = long.trim();
    set_row(&mut app, json!({"agent_title": long}));
    assert_eq!(app.cut_title_tooltip(), None, "the pointer is elsewhere");
    let view = app
        .views
        .iter()
        .find(|v| v.pane == pane)
        .expect("view")
        .clone();
    let [hx, hy, _, hh] = app.geometry().view(&view).header;
    let scale = f64::from(app.scale);
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(hx + 60.0) * scale,
        f64::from(hy + hh * 0.5) * scale,
    ));
    set_row(&mut app, json!({"agent_title": long}));
    assert_eq!(
        app.cut_title_tooltip().map(|(_, words)| words).as_deref(),
        Some(long),
        "the whole title, not the cut one"
    );
    // The screen reader's name for the pane is the whole title too.
    assert_eq!(app.header_words(&pane, None).0, long);
    // A title that fits is not said again.
    set_row(&mut app, json!({"agent_title": "Short task"}));
    assert_eq!(app.cut_title_tooltip(), None);
}
