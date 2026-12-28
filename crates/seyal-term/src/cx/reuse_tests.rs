//! Return on an unsaved host that is already open goes to it: a remembered host or an alias of
//! the SSH config, or an address typed just now. Core says which panes run `ssh` exactly that
//! way (`reuse`); chords for a new pane and pasted commands always open one.

use serde_json::{Value, json};

use super::*;
use crate::app::keyboard::KeyInput;

fn remembered() -> Value {
    json!({"hosts": [{"id": "t1", "display": "deploy@10.0.4.40", "host": "10.0.4.40",
        "user": "deploy", "last_ms": 1, "replay": true}]})
}

fn aliases() -> Value {
    let home = std::env::var("HOME").unwrap_or_default();
    json!({"path": format!("{home}/.ssh/config"), "dry_run": true, "candidates": [
        {"alias": "staging-web", "status": "new",
         "effective": {"hostname": "web.example", "user": "deploy", "port": 22}}]})
}

/// Quick Connect with one remembered host and one alias listed, `opened` answering the open.
fn card(opened: Result<Value, ErrorBody>) -> App {
    let mut stub = Stub::default().with("host.typed_list", remembered());
    stub.replies.insert("remote.open_typed".into(), opened);
    let mut app = opened_with(stub);
    answer(&mut app, "host.import_ssh_config", aliases());
    app
}

/// Return, or a chord of it, on the row titled `title`.
fn take(app: &mut App, title: &str, mods: ModifiersState) {
    app.cx.quick.picked = Some(row(app, title).target);
    enter(app, mods);
}

fn opens(app: &App) -> Vec<Value> {
    sent(app)
        .iter()
        .filter(|(name, _)| name == "remote.open_typed")
        .map(|(_, params)| params.clone())
        .collect()
}

fn focused_on(app: &App) -> Vec<Value> {
    sent(app)
        .iter()
        .filter(|(name, _)| name == "pane.focus")
        .map(|(_, params)| params["pane"].clone())
        .collect()
}

const ROWS: [(&str, &str, &str); 2] = [
    ("deploy@10.0.4.40", "typed_id", "t1"),
    ("staging-web", "text", "staging-web"),
];

#[test]
fn return_asks_to_reuse_and_goes_to_the_pane_core_names() {
    for (title, key, value) in ROWS {
        let mut app = card(Ok(json!({"existing": ["p7", "p9"]})));
        take(&mut app, title, ModifiersState::empty());
        let asked = opens(&app);
        assert_eq!(asked.len(), 1, "{title}: {asked:?}");
        assert_eq!(
            (&asked[0][key], &asked[0]["reuse"]),
            (&json!(value), &json!(true))
        );
        assert_eq!(focused_on(&app), [json!("p7")], "{title}");
        assert_eq!(app.overlay, Overlay::None, "{title}");
    }
}

/// The pane of those Core names that was used last: the focused one first.
#[test]
fn the_most_recent_of_the_open_panes_is_gone_to() {
    let mut app = card(Ok(Value::Null));
    let here = app.focused.clone();
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies.insert(
        "remote.open_typed".into(),
        Ok(json!({"existing": ["p7", here.clone()]})),
    );
    take(&mut app, "staging-web", ModifiersState::empty());
    assert_eq!(focused_on(&app), [json!(here)]);
}

#[test]
fn a_chord_for_a_new_pane_never_asks_to_reuse() {
    for mods in [primary_mod(), ModifiersState::ALT] {
        for (title, ..) in ROWS {
            let mut app = card(Ok(json!({"pane": "p2"})));
            take(&mut app, title, mods);
            let asked = opens(&app);
            assert_eq!(asked.len(), 1, "{title}");
            assert!(asked[0].get("reuse").is_none(), "{title}: {asked:?}");
            assert!(focused_on(&app).is_empty());
        }
    }
}

#[test]
fn an_unremembered_address_reuses_on_return_but_chords_and_pasted_lines_open_new_panes() {
    for how in [How::Return, How::NewTab, How::SplitRight] {
        for text in ["ops@192.0.2.15", "ssh ops@192.0.2.15"] {
            let reuse = how == How::Return && !text.starts_with("ssh ");
            let opened = if reuse {
                json!({"existing": ["p7"]})
            } else {
                json!({"pane": "p2"})
            };
            let mut app = card(Ok(opened));
            act::connect(&mut app, &Target::Connect(text.into()), how);
            let asked = opens(&app);
            assert_eq!(asked.len(), 1, "{text} {how:?}");
            assert_eq!(asked[0]["text"], text);
            assert_eq!(
                asked[0]["reuse"].as_bool(),
                reuse.then_some(true),
                "{text} {how:?}"
            );
            assert_eq!(
                focused_on(&app),
                if reuse { vec![json!("p7")] } else { vec![] }
            );
        }
    }
}

/// A service from before `reuse` refuses it: the pane is then opened as it always was.
#[test]
fn an_older_service_opens_as_before() {
    let refused = Err(ErrorBody::new(
        "invalid_params",
        r#"remote.open_typed has no parameter "reuse"; it takes text, pane, placement"#,
    ));
    let mut app = card(refused);
    take(&mut app, "staging-web", ModifiersState::empty());
    let asked = opens(&app);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(asked[0]["reuse"], json!(true));
    assert!(asked[1].get("reuse").is_none());
}

/// The palette's own rows go the same way.
#[test]
fn return_on_an_unsaved_host_in_the_palette_asks_to_reuse() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    let words = app.rt.call("palette.scopes", json!({})).expect("words");
    let mut stub = Stub::default()
        .with("palette.scopes", words)
        .with("host.typed_list", remembered());
    stub.replies
        .insert("remote.open_typed".into(), Ok(json!({"existing": ["p7"]})));
    app.cx.quick.stub = Some(stub);
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.settle_palette();
    let press = |app: &mut App, key: WinitKey, text: Option<&str>| {
        app.handle_key(&KeyInput {
            logical: key.clone(),
            bare: key,
            text: text.map(str::to_owned),
            repeat: false,
        });
        app.settle_palette();
    };
    for c in ["s", "s", "h"] {
        press(&mut app, WinitKey::Character(c.into()), Some(c));
    }
    press(&mut app, WinitKey::Named(NamedKey::Space), Some(" "));
    app.selected = app
        .filtered
        .iter()
        .position(|r| r["title"] == "deploy@10.0.4.40")
        .unwrap_or_else(|| panic!("{:?}", app.filtered));
    press(&mut app, WinitKey::Named(NamedKey::Enter), None);
    let asked = opens(&app);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0]["reuse"], json!(true));
    assert_eq!(focused_on(&app), [json!("p7")]);
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn a_refusal_to_open_an_address_is_reported_without_a_second_request() {
    let invalid = Err(ErrorBody::new("invalid_params", "This address is invalid"));
    let mut app = card(invalid);
    take(&mut app, "staging-web", ModifiersState::empty());
    assert_eq!(opens(&app).len(), 1);
    assert_eq!(
        app.cx.quick.error.as_deref(),
        Some("This address is invalid")
    );
}
