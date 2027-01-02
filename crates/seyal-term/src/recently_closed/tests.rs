use super::*;
use serde_json::json;

#[test]
fn the_shortcut_falls_back_on_an_old_service_and_its_menu_items_are_disabled() {
    use crate::app::menu_model::{EditLabels, Entry, MenuAction, MenuState, model};
    use seyal_protocol::ErrorBody;
    let mut methods = Vec::new();
    let old = reopen_last(|method, params| {
        methods.push(method.to_owned());
        assert_eq!(params, json!({}));
        match method {
            "closed.list" => Err(ErrorBody::new("unknown_method", "no action closed.list")),
            "pane.reopen" => Ok(json!({"pane":"old-pane"})),
            other => panic!("unexpected action {other}"),
        }
    })
    .unwrap();
    assert_eq!(methods, ["closed.list", "pane.reopen"]);
    assert_eq!(old["pane"], "old-pane");

    let state = MenuState {
        edits: EditLabels::from_reply(&json!({"error":{"code":"unknown_method"}})),
        ..MenuState::default()
    };
    assert_eq!(model(&state).into_iter().flat_map(|menu| menu.entries).filter(
        |entry| matches!(entry, Entry::Item(item)
            if matches!(item.action, MenuAction::RecentlyClosed | MenuAction::UndoEdit | MenuAction::RedoEdit)
            && !item.enabled)
    ).count(), 3);
}

#[test]
fn back_to_back_shortcuts_read_the_new_list_and_skip_a_failed_item() {
    use seyal_protocol::ErrorBody;
    let mut ids = vec!["bad", "2", "1"];
    let mut call = |method: &str, params: Value| match method {
        LIST => Ok(json!({"items":ids.iter().map(|id| {
            json!({"id":id,"name":id,"restore":"a new shell"})
        }).collect::<Vec<_>>()})),
        REOPEN if params["id"] == "bad" => Err(ErrorBody::new(
            "restore_failed",
            "Couldn’t restore one pane.",
        )),
        REOPEN => {
            let id = params["id"].as_str().unwrap();
            ids.retain(|item| item != &id);
            Ok(json!({"pane":id}))
        }
        other => panic!("unexpected action {other}"),
    };
    let first = reopen_last(&mut call).unwrap();
    assert_eq!(first["pane"], "2");
    assert_eq!(first["notice"], "Couldn’t restore one pane.");
    assert_eq!(reopen_last(&mut call).unwrap()["pane"], "1");
}

#[test]
fn recently_closed_lists_live_first_and_preserves_restore_outcomes() {
    let list = RecentlyClosed::from_reply(
        json!({"items": [
            {"id": "5", "name": "incident", "kind": "tab", "pane_count": 3, "restore": "a new shell"},
            {"id": "4", "name": "orders-db", "kind": "pane", "restore": "connects again",
             "panes": [{"saved_host_label": "orders-db"}], "reconnect_required": true},
            {"id": "3", "name": "Write login tests", "kind": "pane", "restore": "its conversation"},
            {"id": "2", "name": "shop", "kind": "pane", "restore": "as it was", "live_remaining_secs": 8},
            {"id": "1", "name": "api", "kind": "pane", "restore": "a new shell",
             "panes": [{"cwd": "/work/api"}]}
        ]}),
        0,
    );
    let rows = list.rows("");
    assert_eq!(rows[0]["title"], "shop");
    assert_eq!(rows[0]["section"], "Still running, 8 seconds left");
    assert_eq!(rows[1]["badge"], "Same layout, new shells");
    assert_eq!(rows[2]["badge"], "Connects again");
    assert_eq!(rows[3]["badge"], "Continues its conversation");
    assert_eq!(list.rows("WORK API")[0]["title"], "api");
    assert_eq!(list.action(&rows[2]), Some(json!({"id": "4"})));
}

#[test]
fn recently_closed_distinguishes_loading_empty_failed_and_unavailable() {
    assert_eq!(
        RecentlyClosed::Loading.empty("").0,
        "Loading Recently Closed…"
    );
    let list = RecentlyClosed::from_reply(json!({"items": []}), 0);
    assert_eq!(list.empty("").0, "No recently closed tabs or panes");
    let failed = RecentlyClosed::from_reply(json!({"error": {"message": "Try again."}}), 0);
    assert_eq!(failed.empty("").0, "Couldn’t load Recently Closed");
    assert_eq!(failed.empty("").1, "Try again.");
    let list = RecentlyClosed::from_reply(
        json!({"items": [{
            "id": "1", "kind": "pane", "name": "orders-db", "restore": "connects again",
            "available": false, "reason": "The saved host was removed."
        }]}),
        0,
    );
    let rows = list.rows("");
    assert_eq!(rows[0]["reason"], "The saved host was removed.");
    assert_eq!(list.action(&rows[0]), None);
}

#[test]
fn recently_closed_edit_menu_names_available_changes() {
    use crate::app::menu_model::{Entry, MenuAction, MenuState, action_for, id_of, model};
    let state = MenuState {
        edits: crate::app::menu_model::EditLabels::from_reply(
            &json!({"undo": {"label": "Undo Delete Layout"}, "redo": null}),
        ),
        ..MenuState::default()
    };
    let edit = model(&state)
        .into_iter()
        .find(|menu| menu.title == "Edit")
        .unwrap();
    let item = |action| {
        edit.entries
            .iter()
            .find_map(|entry| match entry {
                Entry::Item(item) if item.action == action => Some(item),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(item(MenuAction::UndoEdit).title, "Undo Delete Layout");
    assert!(item(MenuAction::UndoEdit).enabled);
    assert!(!item(MenuAction::RedoEdit).enabled);
    let history = model(&state)
        .into_iter()
        .find(|menu| menu.title == "History")
        .unwrap();
    assert!(history.entries.iter().any(|entry| matches!(
        entry, Entry::Item(item) if item.title == "Recently Closed…" && item.action == MenuAction::RecentlyClosed
    )));
    assert_eq!(
        action_for(&id_of(&MenuAction::RecentlyClosed)),
        Some(MenuAction::RecentlyClosed)
    );
}

#[test]
fn recently_closed_keyboard_confirmation_and_mouse_hit_share_the_same_rows() {
    use crate::app::{Overlay, popover, ui_tests::empty_app};
    use winit::keyboard::{Key, NamedKey};

    let mut app = empty_app();
    app.animations = false;
    super::scenes::apply(&mut app, &json!({"state": "ready"})).unwrap();
    let (width, height) = (720.0, 640.0);
    let find_row = (0..height as u32).find_map(|point| {
        match popover::palette_hit(&app, width, height, [width * 0.5, point as f32]) {
            Some(popover::PaletteHit::Row(i)) if app.filtered[i]["title"] == "orders-db" => Some(i),
            _ => None,
        }
    });
    assert!(find_row.is_some());
    app.pick_text("orders");
    assert_eq!(app.filtered.len(), 1);
    app.pick_key(&Key::Named(NamedKey::Enter), false);
    assert_eq!(app.overlay, Overlay::Confirm);
    let card = app.confirm.as_ref().unwrap();
    assert_eq!(card.action, REOPEN);
    assert_eq!(card.params, json!({"id": "2"}));
    assert_eq!(card.accepted_params(), json!({"id": "2", "confirm": true}));
    assert_eq!(card.focus, 0);
    app.confirm_key(&Key::Named(NamedKey::Escape));
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn recently_closed_narrow_large_text_keeps_the_recovery_outcome_and_focus_visible() {
    use crate::app::{gpu::UiScene, popover, ui_tests::empty_app};
    use winit::keyboard::{Key, NamedKey};

    let mut app = empty_app();
    super::scenes::apply(&mut app, &json!({"state": "ready", "text_size": 19})).unwrap();
    for _ in 0..3 {
        app.pick_key(&Key::Named(NamedKey::ArrowDown), false);
    }
    assert_eq!(app.filtered[app.selected]["title"], "orders-db");
    let mut scene = UiScene::default();
    popover::draw_overlay(&app, &mut scene, 320.0, 280.0);
    assert!(
        scene
            .texts()
            .iter()
            .any(|text| text.text == "Connects again")
    );
    assert!(
        scene
            .texts()
            .iter()
            .any(|text| text.text == "orders-db" && text.size > 19.0)
    );
    assert!(scene.texts().iter().all(|text| {
        let [x, y, w, h] = text.rect;
        x >= 0.0 && y >= 0.0 && x + w <= 320.0 && y + h <= 280.0
    }));
}

/// Supplies matching render evidence even on hosts where the CLI snapshot socket is unavailable.
#[test]
#[ignore = "writes developer captures to SEYAL_RECENTLY_CLOSED_CAPTURES"]
fn recently_closed_capture_offscreen_scenes() {
    use crate::app::{gpu::create_headless, snapshot::write_snapshot, ui_tests::empty_app};

    let output: std::path::PathBuf = std::env::var_os("SEYAL_RECENTLY_CLOSED_CAPTURES")
        .expect("name a capture directory")
        .into();
    std::fs::create_dir_all(&output).expect("create capture directory");
    let (mut painter, info, hardware) = match pollster::block_on(create_headless()) {
        Ok(gpu) => gpu,
        Err(error) => {
            crate::test_support::skipped(&format!("Recently Closed capture GPU: {error}"));
            return;
        }
    };
    eprintln!(
        "Recently Closed capture adapter: {} ({:?}, hardware={hardware})",
        info.name, info.device_type
    );
    for (name, state, width, height, light) in [
        ("before", None, 960, 620, false),
        ("loading", Some("loading"), 960, 620, false),
        ("empty", Some("empty"), 960, 620, false),
        ("failed", Some("failed"), 960, 620, false),
        ("ready", Some("ready"), 960, 620, false),
        ("light-compact", Some("ready"), 360, 480, true),
    ] {
        let mut app = empty_app();
        let scale = 2.0;
        let size = (width * 2, height * 2);
        app.viewport_size = size;
        app.scale = scale;
        app.snapshot_mode = true;
        app.animations = false;
        app.reduced_motion = true;
        app.os_reduced_motion = true;
        app.call(
            "settings.set",
            json!({"key": "ui.appearance", "value": if light { "light" } else { "dark" }}),
        );
        app.settings();
        painter.set_ui_font(&app.ui_font);
        painter.set_font_size(app.font_size);
        app.cell = painter.resize_viewport(size.0, size.1, scale);
        if let Some(state) = state {
            let text_size = if light { 19 } else { 12 };
            super::scenes::apply(&mut app, &json!({"state": state, "text_size": text_size}))
                .unwrap();
        }
        app.force_dirty = true;
        app.sync();
        let frame = app
            .render_snapshot(&mut painter, 0.0)
            .expect("compose scene");
        let readback = frame
            .readback(painter.device(), painter.queue())
            .expect("read scene");
        let file = output.join(format!("recently-closed-{name}.png"));
        write_snapshot(file.to_str().unwrap(), readback).expect("save visual evidence");
    }
}

#[test]
fn recently_closed_startup_storage_warning_is_visible_even_when_replayed() {
    let mut app = crate::app::ui_tests::empty_app();
    app.apply_events(json!([{
        "seq": 1,
        "kind": "closed.storage_warning",
        "replayed": true,
        "data": {"message": "The damaged file was kept aside for recovery."}
    }]));
    assert_eq!(app.notices.len(), 1);
    assert!(
        app.notices
            .recent()
            .any(|notice| notice.text.contains("kept aside"))
    );
}

#[test]
fn cmd_k_on_a_closed_row_offers_reopen_and_it_does_what_return_does() {
    use crate::app::{Overlay, ui_tests::empty_app};
    use winit::keyboard::{Key, ModifiersState, NamedKey};

    let mut app = empty_app();
    app.animations = false;
    super::scenes::apply(&mut app, &json!({"state": "ready"})).unwrap();
    app.pick_text("orders");
    app.palette_actions_key = "cmd+k".into();
    app.modifiers = ModifiersState::SUPER;
    app.pick_key(&Key::Character("k".into()), false);
    app.modifiers = ModifiersState::empty();
    let menu = app
        .pick
        .as_ref()
        .and_then(|p| p.menu.clone())
        .expect("a menu");
    assert_eq!(menu.subject.kind, "closed");
    assert_eq!(menu.items.len(), 1);
    assert_eq!(menu.items[0].title, "Reopen");
    app.pick_key(&Key::Named(NamedKey::Enter), false);
    // The row reconnects a saved host, so it asks, exactly as Return does.
    assert_eq!(app.overlay, Overlay::Confirm);
    assert_eq!(app.confirm.as_ref().unwrap().params, json!({"id": "2"}));
}

#[test]
fn a_right_press_on_a_closed_row_opens_the_same_list_as_cmd_k() {
    use crate::app::{popover, ui_tests::empty_app};
    let mut app = empty_app();
    app.animations = false;
    super::scenes::apply(&mut app, &json!({"state": "ready"})).unwrap();
    let [_, _, width, height] = app.geometry().viewport;
    let at = (0..height as u32)
        .find_map(|y| {
            let point = [width * 0.5, y as f32];
            match popover::palette_hit(&app, width, height, point) {
                Some(popover::PaletteHit::Row(i)) if app.filtered[i]["title"] == "orders-db" => {
                    Some(point)
                }
                _ => None,
            }
        })
        .expect("the row is on screen");
    app.pointer = (f64::from(at[0]), f64::from(at[1]));
    app.open_workspace_row_menu();
    let menu = app
        .pick
        .as_ref()
        .and_then(|p| p.menu.clone())
        .expect("a menu");
    assert_eq!(menu.subject.kind, "closed");
    assert_eq!(menu.subject.label, "orders-db");
    assert_eq!(menu.items[0].title, "Reopen");
}

/// The first shape a closed row draws is its tile: its fill is the kind's own colour.
fn tile_fill_of(icon: &str) -> crate::app::gpu::UiColor {
    use crate::app::{appearance::Appearance, gpu::UiScene};
    let mut scene = UiScene::default();
    let chrome = Appearance::default().colors(true, false);
    let row = json!({"closed_row":true,"title":"t","description":"d","badge":"b",
        "icon":icon,"available":true});
    draw::row(&mut scene, [0.0, 0.0, 400.0, 44.0], &row, false, chrome, 1.0);
    scene.shapes()[0].fill
}

#[test]
fn a_closed_agent_takes_the_agent_colour_and_a_closed_terminal_the_shell_colour() {
    use crate::app::{appearance::Appearance, gpu::UiScene, process_tile};
    let chrome = Appearance::default().colors(true, false);
    let plain = |token: Option<&str>| {
        let mut scene = UiScene::default();
        process_tile::draw(&mut scene, [0.0, 0.0], 32.0, token, None, [0; 4], chrome);
        scene.shapes()[0].fill
    };
    let agent_token = process_tile::agent_token("agent");
    assert_eq!(tile_fill_of("agent"), plain(Some(agent_token.as_str())));
    assert_eq!(tile_fill_of("terminal"), plain(None));
    assert_ne!(tile_fill_of("agent"), tile_fill_of("terminal"), "two kinds, two colours");
}
