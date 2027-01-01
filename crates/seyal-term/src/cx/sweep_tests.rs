//! The window as a whole, after the popover: issue 555's "no host action without a host", the
//! one Connections row of the palette, the two chords, and a walk with the keyboard alone.

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::panel::Stop;
use super::view::tests::{Stub, fleet_hosts, stub_with};
use crate::app::cx::panel::fields::Field;
use crate::app::keyboard::KeyInput;
use crate::app::ui_tests::app_with_real_tabs;
use crate::app::{App, Overlay};

/// The palette rows that left (issue 555): the action, and the title it had there.
const FORMER: [(&str, &str); 7] = [
    ("host.add", "Add Remote Host\u{2026}"),
    ("host.connect", "Connect to Host\u{2026}"),
    ("host.disconnect", "Disconnect Host"),
    ("host.edit", "Edit Host\u{2026}"),
    ("host.remove", "Remove Host\u{2026}"),
    ("forward.open", "Forward a Port\u{2026}"),
    ("forward.close", "Stop Port Forward"),
];

fn window() -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.reduced_motion = true;
    app.window_focused = true;
    app.viewport_size = (1488, 846);
    app.cell = (8.0, 16.0);
    app
}

fn send(app: &mut App, mods: ModifiersState, key: WinitKey, text: Option<&str>) {
    app.modifiers = mods;
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: text.map(str::to_owned),
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
    app.settle_palette();
}

fn key(app: &mut App, named: NamedKey) {
    let text = (named == NamedKey::Space).then_some(" ");
    send(app, ModifiersState::empty(), WinitKey::Named(named), text);
}

fn typing(app: &mut App, words: &str) {
    for c in words.chars() {
        if c == ' ' {
            key(app, NamedKey::Space);
        } else {
            let text = c.to_string();
            let as_key = WinitKey::Character(text.as_str().into());
            send(app, ModifiersState::empty(), as_key, Some(&text));
        }
    }
}

/// ⌘ on macOS; elsewhere the chord of the default key table with Ctrl in its place.
fn chord(app: &mut App, shift: bool, alt: bool, c: &str) {
    let mut mods = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    if shift {
        mods |= ModifiersState::SHIFT;
    }
    if alt {
        mods |= ModifiersState::ALT;
    }
    send(app, mods, WinitKey::Character(c.into()), Some(c));
}

fn palette(app: &mut App, words: &str) {
    chord(app, true, false, "p");
    assert!(app.overlay == Overlay::Palette, "the palette opened");
    typing(app, words);
    app.refilter_now();
    app.settle_palette();
}

fn titles(app: &App) -> Vec<String> {
    app.filtered
        .iter()
        .filter_map(|r| r["title"].as_str().map(str::to_owned))
        .collect()
}

fn add_host(app: &mut App, label: &str) -> String {
    app.call(
        "host.add",
        json!({"label": label, "host": format!("{label}.example"), "user": "ops"}),
    )["host_id"]
        .as_str()
        .expect("host")
        .to_owned()
}

#[test]
fn former_host_rows_are_gone_and_each_action_needs_a_host() {
    let mut app = window();
    let host = add_host(&mut app, "orders-db");
    for (action, title) in FORMER {
        // (a) Neither Core's palette search nor the palette itself lists it, even by name.
        let asked = json!({"query": title, "visibility": ["primary", "advanced"],
            "catalogued": true, "limit": 30});
        let found = app.rt.call("actions.search", asked).expect("search");
        let rows = found["results"].as_array().expect("rows");
        assert!(rows.iter().all(|r| r["id"] != action), "{action}: {rows:?}");
        let mut typed = window();
        palette(&mut typed, title.trim_end_matches('\u{2026}'));
        assert!(
            typed.filtered.iter().all(|r| r["name"] != action),
            "{action}: {:?}",
            titles(&typed)
        );
        // Nor do the commands of the SSH pill.
        let mut pilled = window();
        palette(
            &mut pilled,
            &format!("ssh {}", title.split(' ').next().expect("word")),
        );
        assert!(
            pilled.filtered.iter().all(|r| r["title"] != title),
            "{action}: {:?}",
            titles(&pilled)
        );
        // (b) Core refuses it without what it acts on.
        let refused = app.rt.call(action, json!({})).expect_err(action);
        assert_eq!(refused.code, "invalid_params", "{action}");
    }
    // (c) On a host, the menu offers it with the host filled in, or the Forwards tab does.
    let asked = json!({"row": "host", "context": {"host_id": host}, "limit": 20});
    let menu = app.rt.call("actions.search", asked).expect("menu");
    let offered: Vec<(&str, &str)> = menu["results"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|r| {
            assert_eq!(r["row"]["param"], "host_id", "{r}");
            (
                r["id"].as_str().unwrap_or(""),
                r["row"]["title"].as_str().unwrap_or(""),
            )
        })
        .collect();
    for want in [
        // "Connect to Host…": a terminal on the saved host.
        ("remote.open_session", "New Tab"),
        ("host.disconnect", "Disconnect Host"),
        ("host.edit", "Add to Favorites"),
        ("host.remove", "Remove Host"),
        // The Forwards tab turns forwards on and off (`cx/pages_tests.rs`, `Cmd::Open` and
        // `Cmd::Close` carry the host and the forward).
        ("connections.show", "Forwards\u{2026}"),
    ] {
        assert!(offered.contains(&want), "{want:?}: {offered:?}");
    }
    // `host.add` acts on no host: it is Connections' New Host.
    app.cx_ask(json!({"view": "manage", "new_host": true}));
    assert!(app.overlay == Overlay::ConnectionsView);
    let spoken = app.cx_accessible().rows;
    assert!(spoken.iter().any(|r| r.1.starts_with("Save")), "{spoken:?}");
}

#[test]
fn no_palette_command_asks_for_a_host_it_cannot_name() {
    let app = window();
    let mut listed: Vec<Value> = Vec::new();
    loop {
        let asked = json!({"query": "", "visibility": ["primary", "advanced"],
            "catalogued": true, "limit": 100, "offset": listed.len()});
        let page = app.rt.call("actions.search", asked).expect("search");
        let rows = page["results"].as_array().expect("rows").clone();
        if rows.is_empty() {
            break;
        }
        listed.extend(rows);
    }
    assert!(listed.len() > 40, "the whole list was read");
    // The window's forms never ask for a host or a forward, so no listed command may need one.
    let unnamed: Vec<&str> = listed
        .iter()
        .filter(|a| {
            a["args"].as_array().into_iter().flatten().any(|p| {
                p["required"] == true
                    && matches!(p["name"].as_str(), Some("host_id" | "forward_id"))
            })
        })
        .filter_map(|a| a["id"].as_str())
        // Opens Quick Connect to pick the host instead of a form.
        .filter(|id| *id != "remote.open_session")
        .collect();
    assert_eq!(unnamed, Vec::<&str>::new());
}

#[test]
fn the_palette_has_one_connections_row() {
    let app = window();
    let all = app
        .rt
        .call("actions.list", json!({"presentation": true}))
        .expect("actions");
    let primary: Vec<&str> = all
        .as_array()
        .expect("actions")
        .iter()
        .filter(|a| {
            a["presentation"]["visibility"] == "primary"
                && a["presentation"]["group"] == "Connections"
        })
        .filter_map(|a| a["id"].as_str())
        .collect();
    assert_eq!(primary, ["connections.show"]);
    let mut app = window();
    palette(&mut app, "connections");
    let rows: Vec<&Value> = app
        .filtered
        .iter()
        .filter(|r| r["title"] == "Connections")
        .collect();
    assert_eq!(rows.len(), 1, "{:?}", titles(&app));
    assert_eq!(rows[0]["name"], "connections.show");
}

#[test]
fn shift_cmd_k_opens_quick_connect_and_the_palette_row_opens_the_same_list() {
    let mut app = window();
    add_host(&mut app, "orders-db");
    let listed =
        |app: &App| -> Vec<String> { app.cx_accessible().rows.into_iter().map(|r| r.1).collect() };
    chord(&mut app, true, false, "k");
    assert!(app.overlay == Overlay::QuickConnect);
    let by_chord = listed(&app);
    assert!(
        by_chord.iter().any(|r| r.starts_with("orders-db")),
        "{by_chord:?}"
    );
    key(&mut app, NamedKey::Escape);
    assert!(app.overlay == Overlay::None);
    palette(&mut app, "connections");
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["title"] == "Connections")
        .expect("the row");
    // The embedded Core answers `events.poll` with the events themselves.
    let events = |app: &App, after: u64| -> Vec<Value> {
        let asked = json!({"after": after, "timeout_ms": 0, "limit": 128});
        let batch = app.rt.call("events.poll", asked).expect("events");
        batch.as_array().cloned().expect("events")
    };
    // As the window does: what Core has said so far is applied first (the chord's own echo).
    let earlier = events(&app, 0);
    let seen = earlier
        .iter()
        .filter_map(|e| e["seq"].as_u64())
        .max()
        .unwrap_or(0);
    app.apply_events(Value::Array(earlier));
    assert!(app.overlay == Overlay::Palette);
    key(&mut app, NamedKey::Enter);
    // The row runs the action; the window shows what Core then says (`connections.show`).
    let said = events(&app, seen);
    app.apply_events(Value::Array(said));
    assert!(app.overlay == Overlay::QuickConnect);
    assert_eq!(listed(&app), by_chord);
}

/// Open Connections, pick a host, change a field, test the connection and close: no press of a
/// mouse button anywhere.
#[test]
fn keyboard_alone_reaches_every_control() {
    let mut app = window();
    let core = app
        .rt
        .call("actions.search", json!({"row": "host", "limit": 20}))
        .expect("Core's host rows");
    let stub: Stub = stub_with(fleet_hosts()).with("actions.search", core);
    app.cx.view.stub = Some(stub);
    chord(&mut app, true, true, "k");
    assert!(app.overlay == Overlay::ConnectionsView, "⌥⇧⌘K");

    // ↓ picks a host.
    let before = app.cx_selected_host();
    let mut picked = None;
    for _ in 0..4 {
        key(&mut app, NamedKey::ArrowDown);
        picked = app.cx_selected_host();
        if picked.is_some() && picked != before {
            break;
        }
    }
    let picked = picked.expect("↓ selects a host");
    assert_ne!(Some(&picked), before.as_ref());

    // ⇥ goes on into the panel, field by field.
    let reach = |app: &mut App, wanted: Stop| {
        for _ in 0..48 {
            if app.cx.panel.stop == wanted {
                return;
            }
            key(app, NamedKey::Tab);
        }
        panic!("⇥ never reaches {wanted:?}");
    };
    // The fields are the last tab: ⇥ to the tabs, → to Settings, then on to the port.
    reach(&mut app, Stop::Tabs);
    for _ in 0..4 {
        key(&mut app, NamedKey::ArrowRight);
    }
    reach(&mut app, Stop::Field(Field::Port));
    for _ in 0..8 {
        key(&mut app, NamedKey::Backspace);
    }
    typing(&mut app, "2222");
    key(&mut app, NamedKey::Tab);
    let sent = |app: &App, name: &str| -> Vec<Value> {
        let stub = app.cx.view.stub.as_ref().expect("stub");
        stub.sent
            .iter()
            .chain(&stub.launched)
            .filter(|(n, _)| n == name)
            .map(|(_, p)| p.clone())
            .collect()
    };
    assert_eq!(
        sent(&app, "host.edit"),
        [json!({"host_id": picked, "port": 2222})]
    );

    // Test Connection, then esc closes its card.
    reach(&mut app, Stop::Test);
    assert!(sent(&app, "host.check").is_empty(), "nothing tests itself");
    key(&mut app, NamedKey::Enter);
    assert_eq!(sent(&app, "host.check").len(), 1);
    key(&mut app, NamedKey::Escape);
    assert!(app.overlay == Overlay::ConnectionsView, "the card closed");

    // Esc steps out and then closes the view.
    for _ in 0..4 {
        if app.overlay == Overlay::None {
            break;
        }
        key(&mut app, NamedKey::Escape);
    }
    assert!(app.overlay == Overlay::None);
}

#[test]
fn no_popover_code_remains() {
    fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("src") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    sources(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    // Written in two halves so that this file does not match itself.
    let gone = [
        concat!("toggle_", "connections"),
        concat!("connections::", "Popover"),
        concat!("connections_", "list"),
        concat!("connections_", "click"),
        concat!("popover_", "area"),
    ];
    let mut found = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("source");
        for (at, line) in text.lines().enumerate() {
            // `Overlay::ConnectionsView` is the view that took its place.
            let line = line.replace("Overlay::ConnectionsView", "");
            let overlay = line.contains(concat!("Overlay::", "Connections"));
            if overlay || gone.iter().any(|word| line.contains(word)) {
                found.push(format!("{}:{}", file.display(), at + 1));
            }
        }
    }
    assert_eq!(found, Vec::<String>::new());
}
