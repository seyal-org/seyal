use super::*;

#[test]
fn layout_picker_keeps_warning_and_controls_in_a_narrow_large_text_card() {
    let state = State {
        open: Some(Offer {
            id: 1,
            count: 4,
            bindings: HashMap::new(),
            presets: PRESETS
                .iter()
                .map(|(id, _, _)| Choice {
                    id: (*id).into(),
                    picture: Vec::new(),
                    columns: Some(36),
                    minimum_rect: None,
                    overflow: 0,
                    unavailable: None,
                })
                .collect(),
            saved: Vec::new(),
        }),
        focus: Some(Hit::Preset(6)),
        lease: Some("lease".into()),
        ..State::default()
    };
    let layout = card::Layout::new([0.0, 345.0, 345.0, 12.0], 403.0, 21.0, &state);
    assert!(layout.columns < 4);
    assert!(
        layout
            .controls
            .iter()
            .any(|(_, hit)| *hit == Hit::Preset(6))
    );
    assert!(layout.controls.iter().any(|(_, hit)| *hit == Hit::Cancel));
    for (rect, hit) in &layout.controls {
        let [x, y, w, h] = *rect;
        assert_eq!(layout.hit([x + w / 2.0, y + h / 2.0]).as_ref(), Some(hit));
    }
}

#[cfg(feature = "embedded")]
fn window() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1280, 720);
    app.cell = (9.0, 18.0);
    let workspace = app
        .rt
        .call("workspace.create", json!({"name":"test"}))
        .unwrap();
    let command = r#"printf 'layout-picker-ready\n'; exec sleep 30"#;
    let tab = app
        .rt
        .call(
            "tab.create",
            json!({"workspace":workspace["workspace"],"argv":["/bin/sh","-c",command]}),
        )
        .unwrap();
    for _ in 0..3 {
        app.rt
            .call(
                "pane.split",
                json!({"pane":tab["pane"],"dir":"right","argv":["/bin/sh","-c",command]}),
            )
            .unwrap();
    }
    app.refresh_layout();
    app
}

#[cfg(feature = "embedded")]
#[test]
fn layout_picker_keyboard_preview_and_focus_loss_preserve_terminal_state() {
    let mut app = window();
    ui_tests::render_until(&mut app, "layout-picker-ready");
    let before = app.last_layout.clone();
    let sizes = app.pane_sizes.clone();
    let original_cards: Vec<_> = app
        .views
        .iter()
        .map(|pane| app.geometry().view(pane).card)
        .collect();
    let paints_original_cards = |app: &App| {
        let shapes = app.underlay.shapes();
        original_cards
            .iter()
            .all(|bounds| shapes.iter().any(|shape| shape.rect == *bounds))
    };
    assert!(paints_original_cards(&app));
    app.run_command(keys::Command::ChooseLayout);
    assert_eq!(app.overlay, Overlay::ChooseLayout);
    let warning = |app: &App| {
        app.layout_picker.open.as_ref().unwrap().presets[6].warning_columns(app.geometry())
    };
    assert!(warning(&app).is_some());
    app.viewport_size.0 = 2000;
    assert!(warning(&app).is_none());
    app.viewport_size.0 = 1280;
    let key = |key| keyboard::KeyInput {
        logical: WinitKey::Named(key),
        bare: WinitKey::Named(key),
        text: None,
        repeat: false,
    };
    app.handle_key(&key(NamedKey::ArrowRight));
    assert!(app.layout_picker_previewing());
    assert_eq!(app.last_layout, before);
    app.sync();
    assert_eq!(app.pane_sizes, sizes);
    assert!(
        !paints_original_cards(&app),
        "the frame uses preview geometry"
    );
    app.handle_key(&key(NamedKey::Escape));
    assert!(!app.layout_picker_previewing());
    assert!(
        paints_original_cards(&app),
        "Esc restores the frame geometry"
    );
    assert_eq!(app.rt.call("layout.get", json!({})).unwrap(), before);

    app.overlay = Overlay::None;
    app.run_command(keys::Command::ChooseLayout);
    app.handle_key(&key(NamedKey::ArrowRight));
    assert!(app.layout_picker_previewing());
    app.window_focus_changed(false);
    assert!(!app.layout_picker_previewing());
    assert_eq!(app.rt.call("layout.get", json!({})).unwrap(), before);
}

#[cfg(feature = "embedded")]
#[test]
fn layout_picker_saves_renames_and_undoes_a_deletion_with_the_shared_editor() {
    let mut app = window();
    app.run_command(keys::Command::ChooseLayout);
    app.press_layout_control(Hit::Save);
    app.layout_picker_text(&"é".repeat(100));
    assert!(app.layout_picker.editing.as_ref().unwrap().text.len() <= NAME_LIMIT);
    app.layout_picker_key(&WinitKey::Named(NamedKey::Escape), None);
    app.press_layout_control(Hit::Save);
    app.ime_commit("Pair".into());
    app.layout_picker_key(&WinitKey::Named(NamedKey::Enter), None);
    assert_eq!(app.layout_picker.open.as_ref().unwrap().saved[0].id, "Pair");
    app.focus_layout_control(Hit::Saved(0));
    app.press_layout_control(Hit::Rename);
    app.ime_commit("Review".into());
    app.layout_picker_key(&WinitKey::Named(NamedKey::Enter), None);
    assert_eq!(
        app.layout_picker.open.as_ref().unwrap().saved[0].id,
        "Review"
    );
    app.focus_layout_control(Hit::Saved(0));
    app.press_layout_control(Hit::Delete);
    assert!(app.layout_picker.open.as_ref().unwrap().saved.is_empty());
    app.press_layout_control(Hit::Undo);
    assert_eq!(
        app.layout_picker.open.as_ref().unwrap().saved[0].id,
        "Review"
    );
}

#[cfg(feature = "embedded")]
#[test]
fn layout_picker_scene_draws_light_tokens_width_and_status() {
    let mut app = window();
    app.rt
        .call(
            "settings.set",
            json!({"key":"ui.appearance","value":"light"}),
        )
        .unwrap();
    app.rt
        .call("settings.set", json!({"key":"ui.text_size","value":20}))
        .unwrap();
    app.settings();
    app.run_command(keys::Command::ChooseLayout);
    app.focus_layout_control(Hit::Preset(6));
    let mut scene = UiScene::default();
    app.draw_layout_picker(&mut scene);
    let colors = app.chrome_colors();
    assert!(!colors.dark);
    let texts = scene.texts();
    let title = texts.iter().find(|text| text.text == TITLE).unwrap();
    assert_eq!(title.color, colors.text);
    assert!(title.size >= 24.0);
    let layout = card::Layout::for_app(&app);
    let (bounds, _) = layout
        .controls
        .iter()
        .find(|(_, hit)| *hit == Hit::Preset(6))
        .unwrap();
    let selected = scene
        .shapes()
        .into_iter()
        .find(|shape| shape.rect == *bounds)
        .unwrap();
    for text in texts
        .iter()
        .filter(|text| scene::contains(*bounds, [text.rect[0], text.rect[1]]))
    {
        assert!(
            tokens::ink_contrast(text.color, selected.fill) >= 4.5,
            "{}",
            text.text
        );
    }
    assert!(texts.iter().any(|text| text.text == "Three columns"));
    let warning = app.layout_picker.open.as_ref().unwrap().presets[6]
        .warning_columns(app.geometry())
        .unwrap();
    assert!(
        texts
            .iter()
            .any(|text| text.text.contains(&format!("{warning} letters wide")))
    );
    assert!(
        texts
            .iter()
            .any(|text| text.text.contains("No saved layouts"))
    );

    app.layout_picker.open = None;
    app.layout_picker.pending = Some((1, Operation::Open));
    let mut loading = UiScene::default();
    app.draw_layout_picker(&mut loading);
    assert!(
        loading
            .texts()
            .iter()
            .any(|text| text.text == "Loading layouts…")
    );

    app.layout_picker.pending = None;
    app.layout_picker.message = Some("The service could not list layouts.".into());
    let mut failed = UiScene::default();
    app.draw_layout_picker(&mut failed);
    assert!(
        failed
            .texts()
            .iter()
            .any(|text| text.text == "The service could not list layouts.")
    );
}

#[cfg(feature = "embedded")]
#[test]
fn layout_picker_leaves_card_open_when_the_same_pane_gets_a_new_session() {
    let mut app = window();
    app.open_layout_picker();
    app.focus_layout_control(Hit::Preset(1));
    assert!(app.layout_picker_previewing());
    let mut updated = app.last_layout.clone();
    updated["model"]["panes"][0]["session"] = json!("s-reconnected");
    app.apply_layout(updated);
    assert_eq!(app.overlay, Overlay::ChooseLayout);
    assert!(!app.layout_picker_previewing());
    assert!(!app.layout_picker.ready());
    assert_eq!(app.layout_picker_a11y_status(), STALE_TAB);
}

#[cfg(feature = "embedded")]
#[test]
fn layout_picker_surfaces_unsaved_edits() {
    let mut app = window();
    app.open_layout_picker();
    let mut reply = json!({"saved":"Pair","persisted":false});
    cx::requests::attach(&mut reply, &cx::requests::tag("layout-picker", 17));
    app.layout_picker.pending = Some((17, Operation::Save));
    assert!(app.layout_picker_answer(&reply));
    assert_eq!(app.overlay, Overlay::ChooseLayout);
    assert_eq!(app.layout_picker_a11y_status(), UNSAVED_LAYOUT);
}

#[cfg(feature = "embedded")]
#[test]
fn layout_picker_keep_installs_the_destination_and_reports_an_unsaved_change() {
    let mut app = window();
    app.open_layout_picker();
    let previous = app.tab.clone();
    let mut reply = layout_picker_call(
        |method, args| app.rt.call(method, args),
        ACTION,
        json!({
            "operation":"apply","lease":app.layout_picker.lease,
            "preset":"one_pane","new_tab":true,
        }),
        true,
    );
    let destination = reply["tab"].as_str().unwrap().to_owned();
    assert_ne!(previous, destination);
    assert_eq!(app.tab, previous);

    reply["persisted"] = json!(false);
    let mut tag = cx::requests::tag("layout-picker", 42);
    tag["apply"] = json!(true);
    cx::requests::attach(&mut reply, &tag);
    app.layout_picker.pending = Some((42, Operation::Apply));
    app.input_transition.pending = true;
    assert!(app.layout_picker_answer(&reply));
    assert_eq!(app.tab, destination);
    assert_eq!(app.overlay, Overlay::None);
    assert!(!app.input_transition.holds_input());
    assert!(app.announcement_now().contains(UNSAVED_LAYOUT));
}

#[cfg(feature = "embedded")]
#[test]
fn layout_picker_opens_from_the_palette_menu_and_a_custom_shortcut() {
    let mut app = window();
    app.animations = false;
    app.open_palette_list("choose layout");
    app.refilter_now();
    app.selected = app
        .filtered
        .iter()
        .position(|row| row["title"] == "Choose Layout…" && row["name"] == ACTION)
        .expect("chooser in palette");
    let (mods, key) = keys::default_chord(kit::MAC, ACTION, None).unwrap();
    assert_eq!(
        app.effective_command_key(keys::Command::ChooseLayout, kit::MAC),
        Some(palette_rows::chord_string(mods, key))
    );
    let press = |app: &mut App, key: WinitKey| {
        app.handle_key(&keyboard::KeyInput {
            bare: key.clone(),
            logical: key,
            text: None,
            repeat: false,
        });
    };
    press(&mut app, WinitKey::Named(NamedKey::Enter));
    assert_eq!(app.overlay, Overlay::ChooseLayout);
    app.close_layout_picker();

    #[cfg(target_os = "macos")]
    {
        app.apply_menu_action(menu_model::MenuAction::Command(keys::Command::ChooseLayout));
        assert_eq!(app.overlay, Overlay::ChooseLayout);
        app.close_layout_picker();
    }

    app.reread.bindings_loaded = false;
    app.modifiers = if kit::MAC {
        ModifiersState::SUPER | ModifiersState::SHIFT
    } else {
        ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT
    };
    press(&mut app, WinitKey::Character("l".into()));
    assert_eq!(app.overlay, Overlay::None);
    app.reread.bindings_loaded = true;
    press(&mut app, WinitKey::Character("l".into()));
    assert_eq!(app.overlay, Overlay::ChooseLayout);
    app.close_layout_picker();

    let rebound = if kit::MAC { "alt+cmd+l" } else { "ctrl+alt+l" };
    app.user_bindings = vec![json!({"default":false,"action":ACTION,"chord":rebound})];
    assert_eq!(
        app.effective_command_key(keys::Command::ChooseLayout, kit::MAC)
            .as_deref(),
        Some(rebound)
    );
    app.modifiers = ModifiersState::ALT
        | if kit::MAC {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        };
    press(&mut app, WinitKey::Character("l".into()));
    assert_eq!(app.overlay, Overlay::ChooseLayout);
}

/// Every text of the open card, in every window and text size, is drawn whole inside its room.
#[cfg(feature = "embedded")]
#[test]
fn layout_picker_cuts_no_words_and_stays_inside_the_workspace_in_small_windows() {
    for (size, width, height) in [
        (14, 1280, 760),
        (20, 1280, 760),
        (14, 760, 520),
        (20, 760, 520),
    ] {
        let mut app = window();
        app.viewport_size = (width, height);
        app.rt
            .call("settings.set", json!({"key":"ui.text_size","value":size}))
            .unwrap();
        app.settings();
        app.run_command(keys::Command::ChooseLayout);
        let layout = card::Layout::for_app(&app);
        let geometry = app.geometry();
        assert!(
            layout.panel[1] >= geometry.workspace[1] + scene::HEADER_HEIGHT,
            "{size} {width}: the card covers the pane headers"
        );
        assert!(
            layout.panel[1] + layout.panel[3] <= geometry.workspace[1] + geometry.workspace[3],
            "{size} {width}: the card leaves the workspace"
        );
        let mut scene = UiScene::default();
        app.draw_layout_picker(&mut scene);
        for text in scene.texts() {
            if text.text.ends_with('\u{2026}')
                && layout.controls.iter().any(|(r, hit)| {
                    matches!(hit, Hit::Preset(_))
                        && scene::contains(*r, [text.rect[0], text.rect[1]])
                })
            {
                panic!("{size} {width}: cut text {:?}", text.text);
            }
            // The panes count in the header has its own room; this checks the pictures.
            if !layout
                .controls
                .iter()
                .any(|(r, _)| scene::contains(*r, [text.rect[0], text.rect[1]]))
            {
                continue;
            }
            let weight = if text.weight {
                crate::app::kit::Weight::Semibold
            } else {
                crate::app::kit::Weight::Regular
            };
            assert!(
                crate::app::kit::text_width_w(&text.text, text.size, weight) <= text.rect[2] + 1.0,
                "{size} {width}: {:?} is wider than its room",
                text.text
            );
        }
        // The text size is process-wide state that other tests measure with: put it back.
        app.rt
            .call("settings.set", json!({"key":"ui.text_size","value":12}))
            .unwrap();
        app.settings();
    }
}

/// At 760 x 520 the last layout can be reached with the keys and the wheel, the chooser starts on
/// one that fits, and a layout that does not fit says so plainly, in the same words for a screen
/// reader.
#[cfg(feature = "embedded")]
#[test]
fn layout_picker_reaches_every_layout_in_a_small_window_and_says_why_one_is_dimmed() {
    let mut app = window();
    ui_tests::render_until(&mut app, "layout-picker-ready");
    app.viewport_size = (760, 520);
    app.run_command(keys::Command::ChooseLayout);
    assert!(!app.layout_picker.stale, "{:?}", app.layout_picker.message);
    let geometry = app.geometry();
    let offer = app.layout_picker.open.as_ref().unwrap();
    let fits = offer
        .presets
        .iter()
        .position(|item| item.warning_columns(geometry).is_none());
    if let Some(first) = fits {
        assert_eq!(app.layout_picker.choice, Some(Hit::Preset(first)));
    }
    let dimmed = offer
        .presets
        .iter()
        .position(|item| item.warning_columns(geometry).is_some())
        .expect("at this size some layout does not fit");
    let columns = offer.presets[dimmed].warning_columns(geometry).unwrap();
    let said = words::too_narrow(columns);
    assert_eq!(said, format!("Panes would be {columns} letters wide"));
    let tree = app.layout_picker_a11y();
    assert!(
        tree.rows.iter().any(|(_, row, _)| row.contains(&said)),
        "a screen reader hears {said}"
    );
    assert!(card::Layout::for_app(&app).scroll.1 < card::Layout::for_app(&app).scroll.2);
    for _ in 0..8 {
        if app.layout_picker.focus == Some(Hit::Preset(PRESETS.len() - 1)) {
            break;
        }
        app.layout_picker_wheel(winit::event::MouseScrollDelta::LineDelta(0.0, -1.0));
    }
    assert_eq!(
        app.layout_picker.focus,
        Some(Hit::Preset(PRESETS.len() - 1))
    );
    assert!(
        card::Layout::for_app(&app)
            .controls
            .iter()
            .any(|(_, hit)| *hit == Hit::Preset(PRESETS.len() - 1))
    );
}
