//! Two lines of the Connections requirement: `⌥⏎` splits for a typed address too, and Quick
//! Connect changes nothing saved but what was decided it may.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::*;
use crate::app::keyboard::KeyInput;

#[test]
fn option_return_splits_for_a_typed_address() {
    let mut app = opened_with(Stub::default());
    no_contexts(&mut app);
    let pane = app.focused.clone();
    type_in(&mut app, "deploy@10.0.4.41");
    answer(&mut app, "host.read_address", address("deploy@10.0.4.41"));
    enter(&mut app, ModifiersState::ALT);
    let want = json!({"text": "deploy@10.0.4.41", "pane": pane, "placement": "split",
        "dir": "right"});
    assert_eq!(acts(&app), [("remote.open_typed".into(), want)]);
}

#[test]
fn option_return_splits_for_an_address_typed_in_the_palettes_pill() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    let words = app.rt.call("palette.scopes", json!({})).expect("words");
    let stub = Stub::default()
        .with("palette.scopes", words)
        .with("host.read_address", address("deploy@10.0.4.41"));
    app.cx.quick.stub = Some(stub);
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.settle_palette();
    let press = |app: &mut App, mods: ModifiersState, key: WinitKey, text: Option<&str>| {
        app.modifiers = mods;
        app.handle_key(&KeyInput {
            logical: key.clone(),
            bare: key,
            text: text.map(str::to_owned),
            repeat: false,
        });
        app.modifiers = ModifiersState::empty();
        app.settle_palette();
    };
    let none = ModifiersState::empty();
    for c in ["s", "s", "h"] {
        press(&mut app, none, WinitKey::Character(c.into()), Some(c));
    }
    press(&mut app, none, WinitKey::Named(NamedKey::Space), Some(" "));
    for c in "deploy@10.0.4.41".chars() {
        let c = c.to_string();
        press(
            &mut app,
            none,
            WinitKey::Character(c.as_str().into()),
            Some(&c),
        );
    }
    let pane = app.focused.clone();
    press(
        &mut app,
        ModifiersState::ALT,
        WinitKey::Named(NamedKey::Enter),
        None,
    );
    let opened: Vec<&Value> = sent(&app)
        .iter()
        .filter(|(name, _)| name == "remote.open_typed")
        .map(|(_, params)| params)
        .collect();
    let want = json!({"text": "deploy@10.0.4.41", "pane": pane, "placement": "split",
        "dir": "right"});
    assert_eq!(opened, [&want]);
}

/// What only reads, asks to be shown something, or opens and ends a connection: none of it
/// changes what is saved.
const CHANGES_NOTHING: [&str; 16] = [
    "host.list",
    "host.typed_list",
    "host.read_address",
    "host.import_ssh_config",
    "host.status",
    "connections.environments",
    "connections.show",
    "palette.scopes",
    "kube.contexts",
    "settings.get",
    "actions.search",
    "remote.open_session",
    "remote.open_typed",
    "remote.reopen_session",
    "host.disconnect",
    "pane.focus",
];

fn remembered_and_recent(stub: Stub) -> Stub {
    stub.with(
        "host.typed_list",
        json!({"hosts": [{"id": "t1", "display": "deploy@10.0.4.40", "host": "10.0.4.40",
            "user": "deploy", "last_ms": 1, "replay": true}]}),
    )
    .with("kube.open_pane", json!({}))
}

fn aliases_answered(app: &mut App) {
    answer(
        app,
        "host.import_ssh_config",
        json!({"path": "/c", "dry_run": true, "candidates": [{"alias": "staging-web",
            "status": "new", "effective": {"hostname": "w", "user": "d", "port": 22}}]}),
    );
}

/// The two cards that between them hold a row of every kind: with saved hosts (one that signs
/// in, one whose `ssh` ended, a starred one), a remembered host and a Kubernetes context; and
/// with none, where the config's aliases and this computer are listed.
fn card_of(saved: bool) -> App {
    let end = json!({"at_ms": super::now(), "reason": "no_answer", "pane": "p9"});
    let stub = if saved {
        hosts(&[
            host(
                "h1",
                "signing-in",
                json!({"state": "connecting", "last_opened_ms": 3}),
            ),
            host("h2", "ended", json!({"last_end": end, "last_opened_ms": 2})),
            host("h3", "plain", json!({"favorite": true})),
        ])
    } else {
        Stub::default()
    };
    let mut app = opened_with(remembered_and_recent(stub));
    if saved {
        app.conn.connecting.insert("h1".into());
    } else {
        aliases_answered(&mut app);
    }
    answer(
        &mut app,
        "kube.contexts",
        json!({"contexts": [], "recent": [{"context": "staging-eu", "namespace": null,
            "last_ms": 4}]}),
    );
    app
}

/// Every key Quick Connect can be given, on every row, and every button of every row: the only
/// saved things it changes are a host's star (the decided exception, `favorite key`) and the
/// forgetting of a remembered entry, which the card offers as `Remove` beside it.
#[test]
fn quick_connect_changes_nothing_saved_but_the_favorite_and_a_remembered_entry() {
    let mut targets: Vec<(bool, Target)> = Vec::new();
    let mut buttons: BTreeSet<String> = BTreeSet::new();
    for saved in [true, false] {
        let app = card_of(saved);
        for (_, row) in rows::rows(&items(&app)) {
            targets.push((saved, row.target.clone()));
            buttons.extend(row.buttons.iter().map(|b| format!("{b:?}")));
        }
    }
    let kinds: BTreeSet<&str> = targets
        .iter()
        .map(|(_, t)| match t {
            Target::Host(_) => "saved",
            Target::Typed(_) => "remembered",
            Target::Config(..) => "alias",
            Target::Kube { .. } => "context",
            Target::Local => "local",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds.len(), 5, "{targets:?}");
    let offered = ["Cancel", "Remove", "Retry", "Save", "ShowOutput"];
    assert!(
        buttons.iter().all(|b| offered.contains(&b.as_str())),
        "{buttons:?}"
    );
    assert!(
        buttons.contains("Remove") && buttons.contains("Save"),
        "{buttons:?}"
    );

    let mut keys: Vec<WinitKey> = "abcdefghijklmnopqrstuvwxyz0123456789,./;'[]\\-=`"
        .chars()
        .map(|c| WinitKey::Character(c.to_string().as_str().into()))
        .collect();
    keys.extend(
        [
            NamedKey::Delete,
            NamedKey::Backspace,
            NamedKey::Tab,
            NamedKey::Space,
            NamedKey::Enter,
            NamedKey::F2,
            NamedKey::Insert,
        ]
        .map(WinitKey::Named),
    );
    let primary = primary_mod();
    let mods = [
        ModifiersState::empty(),
        primary,
        primary | ModifiersState::SHIFT,
        ModifiersState::ALT,
        // The shipped favorite key uses Ctrl on every system.
        ModifiersState::CONTROL,
    ];
    let mut changed: BTreeSet<String> = BTreeSet::new();
    let note = |app: &App, changed: &mut BTreeSet<String>| {
        for (name, params) in sent(app) {
            if CHANGES_NOTHING.contains(&name.as_str()) || name == "kube.open_pane" {
                continue;
            }
            let fields: Vec<&str> = params
                .as_object()
                .into_iter()
                .flat_map(|all| all.keys().map(String::as_str))
                .collect();
            changed.insert(format!("{name} {fields:?}"));
        }
    };
    for (saved, target) in &targets {
        for mods in mods {
            let mut app = card_of(*saved);
            for key in &keys {
                if app.overlay != Overlay::QuickConnect {
                    note(&app, &mut changed);
                    app = card_of(*saved);
                }
                app.cx.quick.field.clear();
                app.cx.quick.picked = Some(target.clone());
                app.cx.quick.focus = None;
                press(&mut app, mods, key.clone(), None);
            }
            note(&app, &mut changed);
        }
        for button in [
            rows::Button::Cancel,
            rows::Button::Retry,
            rows::Button::ShowOutput,
            rows::Button::Save,
            rows::Button::Remove,
        ] {
            let mut app = card_of(*saved);
            act::press_button(&mut app, target, button);
            note(&app, &mut changed);
        }
    }
    let want: BTreeSet<String> = [
        r#"host.edit ["favorite", "host_id"]"#,
        r#"host.typed_remove ["id"]"#,
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(changed, want);
}
