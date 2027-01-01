use super::*;

fn finger(app: &mut App, physical_dy: f64) {
    use winit::dpi::PhysicalPosition;
    use winit::event::{MouseScrollDelta, TouchPhase};
    app.wheel_phased(
        MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, physical_dy)),
        TouchPhase::Moved,
    );
}

/// How far the content has moved from the top, in logical points.
fn content_offset(app: &App) -> f32 {
    let built = app.settings_built().expect("sheet");
    let sheet = sheet(app);
    built.heights[..sheet.scroll].iter().sum::<f32>() + sheet.scroll_px
}

#[test]
fn the_sheet_follows_the_fingers_exactly_in_physical_pixels() {
    let mut app = open();
    app.scale = 2.0;
    app.viewport_size = (2600, 1640);
    app.cell = (16.0, 34.0);
    app.setup_layout();
    goto(&mut app, "Interface");
    let built = app.settings_built().unwrap();
    let total: f32 = built.heights.iter().sum();
    let max = total - built.rows_h;
    assert!(max > 100.0, "the Interface page is longer than the window");
    assert_eq!(content_offset(&app), 0.0);
    // Fingers up 60 physical pixels (natural scrolling gives a negative delta): the content
    // moves 30 points toward its end, at scale 2.
    finger(&mut app, -60.0);
    assert!((content_offset(&app) - 30.0).abs() < 0.01);
    // Many small events add up to the same distance as one.
    for _ in 0..10 {
        finger(&mut app, -6.0);
    }
    assert!((content_offset(&app) - 60.0).abs() < 0.01);
    // The other way moves it back by the same distance.
    finger(&mut app, 40.0);
    assert!((content_offset(&app) - 40.0).abs() < 0.01);
    // A notched wheel moves one row-equivalent (a cell, 17 points) a notch.
    app.wheel(winit::event::MouseScrollDelta::LineDelta(0.0, -1.0));
    assert!((content_offset(&app) - 57.0).abs() < 0.01);
    // Clamped at both ends.
    finger(&mut app, 100_000.0);
    assert_eq!(content_offset(&app), 0.0);
    finger(&mut app, -1_000_000.0);
    assert!((content_offset(&app) - max).abs() < 0.01);
    // Reaching the end shows the last item whole, and no control outside the area is reachable.
    let built = app.settings_built().unwrap();
    for hit in built.hits.iter().filter(|h| h.target.in_rows()) {
        assert!(hit.rect[1] + hit.rect[3] <= built.rows_area[1] + built.rows_area[3] + 0.5);
    }
    // Non-finite deltas change nothing.
    let before = content_offset(&app);
    finger(&mut app, f64::NAN);
    assert_eq!(content_offset(&app), before);
}

#[test]
fn a_settings_control_at_the_scroll_edge_neither_hovers_nor_draws_a_sliver() {
    let mut app = open();
    app.scale = 2.0;
    app.viewport_size = (2600, 1640);
    app.setup_layout();
    goto(&mut app, "Interface");

    let target = Target::Toggle("ui.shortcut_hints".into());
    let built = app.settings_built().unwrap();
    let [x, y, width, height] = built
        .hits
        .iter()
        .find(|hit| hit.target == target)
        .unwrap()
        .rect;
    let top = built.rows_area[1];
    let scrolled = |app: &mut App, visible: f32| {
        let offset = y + height - top - visible;
        let (item, px) = super::super::draw::position_of(&built.heights, offset);
        let sheet = app.settings_sheet.as_mut().unwrap();
        sheet.scroll = item;
        sheet.scroll_px = px;
    };
    let scene_at = |app: &App, pointer| {
        let mut env = app.settings_env();
        env.pointer = pointer;
        let mut scene = UiScene::default();
        let built = super::super::draw::build(sheet(app), &env, Some(&mut scene));
        assert!(!built.hits.iter().any(|hit| hit.target == target));
        scene
    };

    scrolled(&mut app, 8.0);
    let hovered = scene_at(&app, Some([x + width * 0.5, top + 3.0]));
    let resting = scene_at(&app, None);
    assert!(
        hovered == resting,
        "a partially visible control should not hover"
    );

    scrolled(&mut app, 0.75);
    let thin = scene_at(&app, None);
    assert!(
        !thin.shapes().iter().any(|shape| {
            shape.rect[0] >= x
                && shape.rect[0] < x + width
                && shape.rect[1] == top
                && shape.rect[3] <= 1.0
        }),
        "the remaining two pixels of the clipped control should not be drawn"
    );
}

/// Every control of every page can be reached with Tab and with Shift+Tab, at a large and a small
/// window, with and without the setting names, and with the arrow keys moving between. A control
/// counts as reached only when it has focus and is wholly in view at that moment, and focus
/// never falls back to the first control because the page moved.
#[test]
fn tab_and_shift_tab_reach_every_control_of_every_page_wholly_in_view() {
    let tab = |app: &mut App, back: bool| {
        app.settings_key(&WinitKey::Named(NamedKey::Tab), None, back);
    };
    for size in [(1300u32, 820u32), (900, 600)] {
        for names in [false, true] {
            let mut app = open();
            app.viewport_size = size;
            app.setup_layout();
            app.settings_sheet.as_mut().unwrap().show_names = names;
            let sections = sheet(&app).model.sections();
            for (index, label) in sections.iter().map(|s| &s.label).enumerate() {
                app.settings_activate(Target::Section(index));
                let full = |app: &App| {
                    super::super::draw::build_with(sheet(app), &app.settings_env(), None, true).hits
                };
                let order: Vec<Target> = full(&app).into_iter().map(|h| h.target).collect();
                let expected: Vec<&Target> = order.iter().filter(|t| t.in_rows()).collect();
                for back in [false, true] {
                    let place = format!("{label} at {size:?}, names {names}, back {back}");
                    app.settings_sheet.as_mut().unwrap().scroll = 0;
                    app.settings_sheet.as_mut().unwrap().scroll_px = 0.0;
                    app.settings_sheet.as_mut().unwrap().focus = Target::Section(index);
                    let mut reached: Vec<Target> = Vec::new();
                    let mut at = order.iter().position(|t| *t == Target::Section(index));
                    for _ in 0..order.len() + 2 {
                        tab(&mut app, back);
                        let focus = sheet(&app).focus.clone();
                        let want = at.map(|i| {
                            (i as i32 + if back { -1 } else { 1 }).rem_euclid(order.len() as i32)
                                as usize
                        });
                        assert_eq!(
                            order.iter().position(|t| *t == focus),
                            want,
                            "{place}: focus left the tab order"
                        );
                        at = want;
                        let built = app.settings_built().unwrap();
                        assert!(
                            built.hits.iter().any(|h| h.target == focus),
                            "{place}: {focus:?} has focus but is not wholly in view"
                        );
                        if focus.in_rows() && !reached.contains(&focus) {
                            reached.push(focus);
                        }
                    }
                    let missed: Vec<&&Target> =
                        expected.iter().filter(|t| !reached.contains(t)).collect();
                    assert!(missed.is_empty(), "{place}: never reached {missed:?}");
                }
                // Arrow keys scroll, and the focus stays on a control that can be seen.
                let first = expected.first().map(|t| (*t).clone());
                if let Some(first) = first {
                    app.settings_sheet.as_mut().unwrap().focus = first;
                    for key in [NamedKey::ArrowDown, NamedKey::ArrowUp] {
                        for _ in 0..order.len() {
                            app.settings_key(&WinitKey::Named(key), None, false);
                            let focus = sheet(&app).focus.clone();
                            if focus.in_rows() {
                                let built = app.settings_built().unwrap();
                                assert!(
                                    built.hits.iter().any(|h| h.target == focus),
                                    "{label} at {size:?}, names {names}: {key:?} left {focus:?} off screen"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn tab_and_shift_tab_reveal_the_neighbor_from_a_scrolled_settings_page() {
    for back in [false, true] {
        let mut app = open();
        app.viewport_size = (900, 600);
        app.setup_layout();
        goto(&mut app, "Interface");
        let full = super::super::draw::build_with(sheet(&app), &app.settings_env(), None, true);
        let order: Vec<_> = full
            .hits
            .into_iter()
            .filter(|hit| hit.target.in_rows())
            .map(|hit| hit.target)
            .collect();

        // Scroll away from the focused end of the page. Focus follows the first visible
        // control when scrolling down, and the last visible control when scrolling up.
        let end = if back {
            &order[0]
        } else {
            order.last().unwrap()
        };
        app.settings_focus_target(end.clone());
        let before_wheel = content_offset(&app);
        finger(&mut app, if back { -180.0 } else { 180.0 });
        let scrolled = content_offset(&app);
        assert!(scrolled > 0.0 && scrolled != before_wheel);
        let focus = &sheet(&app).focus;
        assert_ne!(focus, end);
        let index = order.iter().position(|target| target == focus).unwrap();
        let next = &order[if back { index - 1 } else { index + 1 }];
        let built = app.settings_built().unwrap();
        assert!(built.hits.iter().any(|hit| &hit.target == focus));
        assert!(
            !built.hits.iter().any(|hit| &hit.target == next),
            "the next control must start outside the fully visible area, back {back}"
        );

        app.settings_key(&WinitKey::Named(NamedKey::Tab), None, back);
        assert_eq!(&sheet(&app).focus, next, "back {back}");
        let built = app.settings_built().unwrap();
        assert!(built.hits.iter().any(|hit| &hit.target == next));
        let offset = content_offset(&app);
        assert!(if back {
            offset < scrolled
        } else {
            offset > scrolled
        });
    }
}

/// No text on any page is wider than the box it is drawn in (a renderer cuts such text with an
/// ellipsis), at a large and a small window. Widths are shaped in the system UI face, in each
/// text's own weight.
#[test]
fn no_text_on_any_page_is_wider_than_its_box() {
    use crate::app::gpu::text_measure::{self, W};
    if !text_measure::install_system_ui_for_tests() {
        crate::test_support::skipped("no usable UI face on this machine");
        return;
    }
    let width = |t: &crate::app::gpu::UiText| -> f32 {
        let weight = if t.weight {
            W::Semibold
        } else if t.medium {
            W::Medium
        } else {
            W::Regular
        };
        text_measure::width(&t.text, t.size, weight).unwrap_or(0.0)
    };
    for size in [(1300u32, 820u32), (900, 600)] {
        let mut app = open();
        app.viewport_size = size;
        app.setup_layout();
        let sections = sheet(&app).model.sections();
        for (index, label) in sections.iter().map(|s| &s.label).enumerate() {
            app.settings_activate(Target::Section(index));
            let items = app.settings_built().unwrap().heights.len();
            for names in [false, true] {
                app.settings_sheet.as_mut().unwrap().show_names = names;
                for scroll in 0..=items {
                    app.settings_sheet.as_mut().unwrap().scroll = scroll;
                    let mut scene = UiScene::default();
                    app.draw_settings(&mut scene);
                    for t in scene.texts() {
                        let wide = width(t);
                        assert!(
                            wide <= t.rect[2] + 0.5,
                            "{label} at {size:?}: {:?} is {wide:.1} wide in a {:.1} box",
                            t.text,
                            t.rect[2]
                        );
                    }
                }
            }
        }
    }
}

fn press(app: &mut App, named: NamedKey, mods: ModifiersState) {
    app.modifiers = mods;
    app.settings_record_key(&WinitKey::Named(named));
    app.modifiers = ModifiersState::empty();
}

fn press_char(app: &mut App, c: &str, mods: ModifiersState) {
    app.modifiers = mods;
    app.settings_record_key(&WinitKey::Character(c.into()));
    app.modifiers = ModifiersState::empty();
}

fn chord_of(app: &App, action: &str) -> Vec<String> {
    app.call("keys.list", json!({}))["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["action"] == action)
        .map(|b| b["chord"].as_str().unwrap().to_owned())
        .collect()
}

fn binding_index(app: &App, action: &str) -> usize {
    sheet(app)
        .bindings
        .iter()
        .position(|b| b.action == action)
        .unwrap_or_else(|| panic!("no binding for {action}"))
}

#[test]
fn recording_a_shortcut_needs_a_modifier_asks_on_a_clash_and_escape_cancels() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    app.settings_activate(Target::Record("keys.prefix".into()));
    assert!(app.settings_recording());
    // A bare letter never becomes a shortcut.
    press_char(&mut app, "k", ModifiersState::empty());
    assert!(app.settings_recording());
    assert!(sheet(&app).record_note.as_deref().unwrap().contains("Ctrl"));
    // Escape cancels and changes nothing.
    press(&mut app, NamedKey::Escape, ModifiersState::empty());
    assert!(!app.settings_recording());
    assert_eq!(value(&app, "keys.prefix"), "ctrl+b");
    // A chord is taken.
    app.settings_activate(Target::Record("keys.prefix".into()));
    press_char(&mut app, "g", ModifiersState::CONTROL);
    assert!(!app.settings_recording());
    assert_eq!(value(&app, "keys.prefix"), "ctrl+g");
    // A chord another binding holds asks first and needs the same keys again.
    let held = sheet(&app).bindings[0].chord.clone();
    let (key, mods) = {
        // Rebuild the pressed key from the held chord (ctrl+shift+w and the like).
        let mut m = ModifiersState::empty();
        let mut ch = String::new();
        for part in held.split('+') {
            match part {
                "ctrl" => m |= ModifiersState::CONTROL,
                "shift" => m |= ModifiersState::SHIFT,
                "alt" => m |= ModifiersState::ALT,
                "cmd" | "super" => m |= ModifiersState::SUPER,
                other => ch = other.to_owned(),
            }
        }
        (ch, m)
    };
    if key.chars().count() == 1 && !mods.is_empty() {
        app.settings_activate(Target::Record("keys.prefix".into()));
        press_char(&mut app, &key, mods);
        assert!(app.settings_recording(), "the first press only asks");
        assert!(
            sheet(&app)
                .record_note
                .as_deref()
                .unwrap()
                .contains("Already used by")
        );
        assert_eq!(value(&app, "keys.prefix"), "ctrl+g");
        press_char(&mut app, &key, mods);
        assert!(!app.settings_recording());
        assert_eq!(value(&app, "keys.prefix"), held);
    }
}

#[test]
fn recording_a_binding_moves_it_and_the_same_chord_keeps_it() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    let i = binding_index(&app, "pane.close");
    let old = sheet(&app).bindings[i].chord.clone();
    // The same chord again must not delete the binding.
    app.settings_rebind(i, &old);
    assert!(
        app.displayed_bindings()
            .iter()
            .any(|b| b["action"] == "pane.close" && b["chord"] == old),
        "{old} survived"
    );
    assert!(sheet(&app).notice.as_deref().unwrap().contains("already"));
    // A new chord replaces it.
    app.settings_rebind(i, "ctrl+alt+j");
    let now = chord_of(&app, "pane.close");
    assert!(now.contains(&"ctrl+alt+j".to_owned()), "{now:?}");
    assert!(!now.contains(&old), "{now:?}");
    assert!(
        !app.displayed_bindings()
            .iter()
            .any(|b| b["action"] == "pane.close" && b["chord"] == old)
    );
    assert_eq!(
        app.command_chord(keys::Command::ClosePane),
        Some(kit::format_chord("ctrl+alt+j", kit::MAC))
    );
}

#[test]
fn moving_find_opens_the_search_field_on_the_new_chord() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    let index = binding_index(&app, "session.find");
    app.settings_rebind(index, "ctrl+alt+j");
    app.close_settings();

    let old_modifiers = if kit::MAC {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL | ModifiersState::SHIFT
    };
    for (key, modifiers) in [
        ("f", old_modifiers),
        ("j", ModifiersState::CONTROL | ModifiersState::ALT),
    ] {
        app.modifiers = modifiers;
        let key = WinitKey::Character(key.into());
        app.handle_key(&keyboard::KeyInput {
            logical: key.clone(),
            bare: key,
            text: None,
            repeat: false,
        });
        assert_eq!(app.find.is_some(), modifiers != old_modifiers);
    }
    assert!(app.overlay == Overlay::Find);
}

#[test]
fn moving_a_custom_binding_keeps_the_window_default_from_reappearing() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    let old = sheet(&app).bindings[binding_index(&app, "pane.close")]
        .chord
        .clone();
    app.rt
        .call(
            "keys.bind",
            json!({"chord": old, "action":"pane.close", "replace":true}),
        )
        .unwrap();
    app.close_settings();
    app.open_settings(None);
    goto(&mut app, "Shortcuts");
    let index = binding_index(&app, "pane.close");
    let new = "ctrl+alt+j";
    app.settings_rebind(index, new);
    assert!(
        chord_of(&app, "pane.close")
            .iter()
            .any(|chord| chord == new)
    );
    assert!(super::super::super::keyboard::window_chord_disabled(
        &app.user_bindings,
        &old
    ));
}

#[test]
fn p08_moving_bindings_over_window_fallbacks_disables_the_old_chords() {
    let (balance, arrange, arrange_mods) = if kit::MAC {
        (
            "cmd+b",
            "ctrl+cmd+tab",
            ModifiersState::CONTROL | ModifiersState::SUPER,
        )
    } else {
        (
            "ctrl+alt+shift+b",
            "ctrl+shift+tab",
            ModifiersState::CONTROL | ModifiersState::SHIFT,
        )
    };
    for old in [balance, arrange, "f11"] {
        let mut app = open();
        app.rt
            .call("keys.bind", json!({"chord": old, "action":"pane.balance"}))
            .unwrap();
        app.close_settings();
        app.open_settings(None);
        goto(&mut app, "Shortcuts");
        let index = binding_index(&app, "pane.balance");
        let new = "ctrl+alt+j";
        app.settings_rebind(index, new);
        assert!(
            chord_of(&app, "pane.balance")
                .iter()
                .any(|chord| chord == new)
        );
        assert_eq!(app.shortcut_move_conflict(old, "global"), None, "{old}");

        if old == arrange {
            app.close_settings();
            app.modifiers = arrange_mods;
            let key = WinitKey::Named(NamedKey::Tab);
            app.handle_key(&keyboard::KeyInput {
                logical: key.clone(),
                bare: key,
                text: None,
                repeat: false,
            });
            assert!(!app.window_mode, "{old} still opened Arrange Panes");
        }
    }
}

#[test]
fn p08c_moving_a_window_shortcut_refuses_an_occupied_chord() {
    let mut app = open();
    let occupied = "ctrl+alt+j";
    app.rt
        .call(
            "keys.bind",
            json!({"chord": occupied, "action":"pane.balance"}),
        )
        .unwrap();
    app.reload_user_bindings();
    goto(&mut app, "Shortcuts");
    let i = binding_index(&app, "edit.undo");
    let source = sheet(&app).bindings[i].chord.clone();
    app.settings_rebind(i, occupied);
    let notice = sheet(&app).notice.as_deref().unwrap();
    assert!(notice.to_lowercase().contains("balance"), "{notice}");
    assert!(chord_of(&app, "pane.balance").contains(&occupied.into()));
    assert_eq!(sheet(&app).bindings[i].chord, source);

    let free = "ctrl+alt+u";
    app.settings_rebind(i, free);
    assert!(chord_of(&app, "edit.undo").contains(&free.into()));
    assert!(super::super::super::keyboard::window_chord_disabled(
        &app.user_bindings,
        &source
    ));
    assert_eq!(
        app.command_chord(keys::Command::Undo),
        Some(kit::format_chord(free, kit::MAC))
    );
    app.modifiers = ModifiersState::CONTROL | ModifiersState::ALT;
    assert!(app.user_binding_claims(&WinitKey::Character("u".into())));
    app.modifiers = ModifiersState::empty();
    app.settings_reset_shortcuts();
    assert!(!super::super::super::keyboard::window_chord_disabled(
        &app.user_bindings,
        &source
    ));
    app.settings_activate(Target::Undo);
    assert!(super::super::super::keyboard::window_chord_disabled(
        &app.user_bindings,
        &source
    ));
    assert!(chord_of(&app, "edit.undo").contains(&free.into()));
}

#[test]
fn recording_ends_on_any_other_click_page_change_search_or_close() {
    let mut app = open();
    goto(&mut app, "Shortcuts");
    for other in [
        Target::Section(0),
        Target::Search,
        Target::Names,
        Target::Back,
    ] {
        app.settings_activate(Target::Record("keys.prefix".into()));
        assert!(app.settings_recording());
        app.settings_activate(other.clone());
        assert!(!app.settings_recording(), "{other:?} ends the recorder");
    }
    // Recording the same control again keeps it recording; a click on nothing ends it.
    app.settings_activate(Target::Record("keys.prefix".into()));
    app.settings_activate(Target::Record("keys.prefix".into()));
    assert!(app.settings_recording());
    app.pointer = (1295.0, 815.0);
    app.settings_click();
    assert!(!app.settings_recording());
    // Closing drops the recorder with the sheet, so keys go back to the terminal.
    app.settings_activate(Target::Record("keys.prefix".into()));
    app.close_settings();
    assert!(!app.settings_recording());
}

#[test]
fn back_and_forward_walk_the_pages_and_remember_at_most_fifty() {
    let mut app = open();
    goto(&mut app, "Terminal");
    goto(&mut app, "Privacy");
    app.settings_activate(Target::Back);
    assert_eq!(
        sheet(&app).model.sections()[sheet(&app).section].label,
        "Terminal"
    );
    app.settings_activate(Target::Back);
    assert_eq!(sheet(&app).section, 0);
    app.settings_activate(Target::Forward);
    assert_eq!(
        sheet(&app).model.sections()[sheet(&app).section].label,
        "Terminal"
    );
    // Going somewhere new drops what was ahead.
    goto(&mut app, "Advanced");
    app.settings_activate(Target::Forward);
    assert_eq!(
        sheet(&app).model.sections()[sheet(&app).section].label,
        "Advanced"
    );
    // A long walk keeps only the last fifty pages.
    for n in 0..200 {
        let i = if n % 2 == 0 { 1 } else { 2 };
        app.settings_activate(Target::Section(i));
    }
    assert_eq!(sheet(&app).history.len(), super::super::HISTORY_MAX);
    assert_eq!(sheet(&app).cursor, super::super::HISTORY_MAX - 1);
    for _ in 0..80 {
        app.settings_activate(Target::Back);
    }
    assert_eq!(sheet(&app).cursor, 0);
}

#[test]
fn accepting_a_consent_puts_focus_on_the_control_the_row_really_has() {
    let mut app = open();
    // A slider with consent.
    goto(&mut app, "Advanced");
    app.settings_set("timeline.snapshot_interval_secs", json!(30));
    assert!(matches!(sheet(&app).popup, Some(Popup::Consent { .. })));
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(value(&app, "timeline.snapshot_interval_secs"), 30);
    assert_eq!(
        sheet(&app).focus,
        Target::Slider("timeline.snapshot_interval_secs".into())
    );
    // A config-file-only row has no editor, only its copy button.
    app.settings_set(
        "update.release_source",
        json!("https://example.invalid/r.json"),
    );
    assert!(matches!(sheet(&app).popup, Some(Popup::Consent { .. })));
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(
        sheet(&app).focus,
        Target::CopyToml("update.release_source".into())
    );
    // A switch still gets its switch.
    app.settings_set("timeline.snapshots", json!(true));
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(
        sheet(&app).focus,
        Target::Toggle("timeline.snapshots".into())
    );
}

#[test]
fn copy_toml_of_a_grouped_row_copies_every_member() {
    let mut app = open();
    goto(&mut app, "Themes");
    app.settings_activate(Target::CopyToml("ui.status_working".into()));
    let copied = sheet(&app).copied.clone().unwrap();
    for k in [
        "status_working",
        "status_waiting",
        "status_running",
        "status_failed",
        "status_idle",
    ] {
        assert!(copied.contains(k), "{k} in {copied}");
    }
    assert_eq!(copied.matches("[ui]").count(), 1, "{copied}");
}

#[test]
fn chips_add_remove_and_never_repeat_a_family() {
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_set("term.font_fallbacks", json!("Alpha Mono,Beta Mono"));
    {
        let sheet = app.settings_sheet.as_mut().unwrap();
        *sheet.fonts.lock().unwrap() = Some(vec![
            "Alpha Mono".into(),
            "Beta Mono".into(),
            "Gamma Mono".into(),
        ]);
        sheet.fonts_started = true;
    }
    app.settings_activate(Target::ChipAdd("term.font_fallbacks".into()));
    let s = sheet(&app)
        .model
        .get("term.font_fallbacks")
        .unwrap()
        .clone();
    let offered: Vec<String> = sheet(&app)
        .select_options(&s)
        .into_iter()
        .map(|o| o.1)
        .collect();
    assert_eq!(
        offered,
        ["Gamma Mono"],
        "families already chosen are not offered"
    );
    app.settings_activate(Target::Pick(0));
    assert_eq!(
        value(&app, "term.font_fallbacks"),
        "Alpha Mono,Beta Mono,Gamma Mono"
    );
    app.settings_activate(Target::ChipRemove("term.font_fallbacks".into(), 0));
    assert_eq!(value(&app, "term.font_fallbacks"), "Beta Mono,Gamma Mono");
    assert_eq!(
        sheet(&app).focus,
        Target::ChipAdd("term.font_fallbacks".into())
    );
    // The scan runs off the UI thread: a list opened before it ends says so.
    let mut app = open();
    goto(&mut app, "Terminal");
    app.settings_sheet.as_mut().unwrap().fonts_started = true;
    app.settings_activate(Target::Select("term.font_family".into()));
    assert!(sheet(&app).fonts_loading());
    assert!(texts(&app).iter().any(|t| t.contains("Loading fonts")));
}

#[test]
fn a_slider_drag_writes_once_on_release_and_a_consent_slider_asks_first() {
    let mut app = open();
    goto(&mut app, "Terminal");
    let key = "term.font_size";
    let before = value(&app, key);
    reveal(&mut app, &Target::Slider(key.into()));
    let hit = app
        .settings_hits()
        .into_iter()
        .find(|h| h.target == Target::Slider(key.into()))
        .expect("slider");
    let y = hit.rect[1] + hit.rect[3] / 2.0;
    app.pointer = (f64::from(hit.rect[0] + 20.0), f64::from(y));
    app.left_press();
    // Held: the value is shown but nothing is written yet.
    assert_eq!(value(&app, key), before);
    assert!(sheet(&app).drag.is_some());
    app.pointer = (f64::from(hit.rect[0] + hit.rect[2] - 20.0), f64::from(y));
    app.settings_drag_moved();
    assert_eq!(value(&app, key), before);
    let wanted = sheet(&app).drag.clone().unwrap().1;
    app.settings_release();
    assert_eq!(value(&app, key), wanted);
    assert!(sheet(&app).drag.is_none());
    // A second release writes nothing more.
    let sets = sheet(&app).model.get(key).unwrap().value.clone();
    app.settings_release();
    assert_eq!(sheet(&app).model.get(key).unwrap().value, sets);
    // A consent setting asks on release, and the value stays until it is accepted.
    goto(&mut app, "Advanced");
    let ckey = "timeline.snapshot_interval_secs";
    let old = value(&app, ckey);
    reveal(&mut app, &Target::Slider(ckey.into()));
    let hit = app
        .settings_hits()
        .into_iter()
        .find(|h| h.target == Target::Slider(ckey.into()))
        .expect("slider");
    let y = hit.rect[1] + hit.rect[3] / 2.0;
    app.pointer = (f64::from(hit.rect[0] + hit.rect[2] - 12.0), f64::from(y));
    app.left_press();
    app.settings_release();
    assert!(matches!(sheet(&app).popup, Some(Popup::Consent { .. })));
    assert_eq!(value(&app, ckey), old);
}

#[test]
fn the_file_list_puts_the_way_up_then_folders_then_files_and_hides_dotfiles() {
    let root = crate::test_support::root().join(format!("files-{}", std::process::id()));
    let _ = crate::test_support::remove_own(&root);
    std::fs::create_dir_all(root.join("beta")).unwrap();
    std::fs::create_dir_all(root.join("Alpha")).unwrap();
    std::fs::create_dir_all(root.join(".hidden")).unwrap();
    for f in ["zed.toml", "apple.toml", ".secret"] {
        std::fs::write(root.join(f), b"").unwrap();
    }
    let Popup::Files { entries, dir, .. } = super::super::file_popup("term.theme_file", &root)
    else {
        panic!("a file list");
    };
    assert_eq!(dir, root.display().to_string());
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["..", "Alpha", "beta", "apple.toml", "zed.toml"]);
    assert!(entries[1].1 && entries[2].1 && !entries[3].1);
    // Choosing a folder opens it, the way up goes back, a file is saved as the value.
    let mut app = open();
    goto(&mut app, "Themes");
    app.settings_sheet.as_mut().unwrap().popup =
        Some(super::super::file_popup("term.theme_file", &root));
    app.settings_activate(Target::Pick(2));
    let Some(Popup::Files { dir, .. }) = &sheet(&app).popup else {
        panic!("still a list");
    };
    assert!(dir.ends_with("beta"));
    app.settings_activate(Target::Pick(0));
    let Some(Popup::Files { dir, .. }) = &sheet(&app).popup else {
        panic!("still a list");
    };
    assert_eq!(*dir, root.display().to_string());
    app.settings_activate(Target::Pick(4));
    assert!(sheet(&app).popup.is_none());
    assert_eq!(
        value(&app, "term.theme_file"),
        root.join("zed.toml").display().to_string()
    );
    let _ = crate::test_support::remove_own(&root);
}

#[test]
fn animation_runs_only_with_motion_and_only_for_the_time_it_takes() {
    let mut app = open();
    app.animations = true;
    app.reduced_motion = false;
    app.os_reduced_motion = false;
    app.os_high_contrast = false;
    assert!(app.motion_allowed());
    goto(&mut app, "Terminal");
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    // The change is dated an hour ahead, so a stalled test thread cannot let its 180 ms run out
    // between the change and the check.
    let hour = std::time::Duration::from_secs(3600);
    for a in &mut app.settings_sheet.as_mut().unwrap().anims {
        a.at = Instant::now() + hour;
    }
    assert!(app.settings_animating(), "a fresh change moves");
    // After its time it is over, and an idle sheet asks for no frames.
    for a in &mut app.settings_sheet.as_mut().unwrap().anims {
        a.at -= hour + std::time::Duration::from_secs_f32(super::super::ANIM_SECS + 0.05);
    }
    assert!(!app.settings_animating());
    // With reduced motion nothing is recorded or asked for.
    app.settings_sheet.as_mut().unwrap().anims.clear();
    app.reduced_motion = true;
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    assert!(!app.settings_animating());
    assert!(sheet(&app).anims.is_empty());
}

#[test]
fn discovered_selects_render_with_the_machine_choices_and_keep_the_default() {
    let mut app = open();
    for (page, key, none) in [
        ("General", "shell.program", "Login shell"),
        ("Notifications", "notify.sound_done", "None"),
        ("Browser", "browser.executable", "Automatic"),
    ] {
        goto(&mut app, page);
        let s = sheet(&app).model.get(key).unwrap().clone();
        assert_eq!(s.ctl, model::Ctl::Select, "{key}");
        let options = sheet(&app).select_options(&s);
        assert_eq!(options[0].0, json!(""), "{key} starts with the empty value");
        assert_eq!(options[0].1, none, "{key}");
        let default = s.default.as_str().unwrap_or("");
        assert!(
            default.is_empty() || options.iter().any(|o| o.0 == json!(default)),
            "{key} keeps its default"
        );
        // The row shows the current choice as a label, never as a raw path or empty text.
        reveal(&mut app, &Target::Select(key.into()));
        let shown = sheet(&app).model.get(key).unwrap().display_value();
        assert!(texts(&app).contains(&shown), "{key} shows {shown}");
    }
}

fn ms(since: std::time::Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// Time budgets for the paths a click and a frame take, with every row of the registry loaded.
/// The numbers are printed so a run shows how far under the budget it is (`--nocapture`).
/// Wall-clock budgets mean nothing while the hundreds of other tests in this binary share the
/// cores, so it runs on its own, after the rest, in `scripts/test.sh fast` and `full`
/// (`make test`, `make test-full`). Like Core's timing benchmark, the budgets are for a reference
/// machine: hosted CI runners are left out (one took 13 ms for a page switch, the budget is 8).
#[test]
#[ignore = "reference-machine timing budgets: run alone by scripts/test.sh fast and full"]
fn opening_switching_pages_changing_a_value_and_drawing_stay_inside_their_budgets() {
    let t = std::time::Instant::now();
    let mut app = open();
    let open_ms = ms(t);
    let rows = sheet(&app).model.settings.len();
    assert!(rows > 100, "{rows} rows");
    let release = !cfg!(debug_assertions);
    // Debug builds are about ten times slower than the shipped one; the budget scales with it.
    let scale = if release { 1.0 } else { 12.0 };

    // The best of three walks over every page: a loaded machine slows one walk, not all.
    let n = sheet(&app).model.sections().len();
    let mut switch_ms = f64::MAX;
    for _ in 0..3 {
        let t = std::time::Instant::now();
        for i in 0..n {
            app.settings_activate(Target::Section(i));
        }
        switch_ms = switch_ms.min(ms(t) / n as f64);
    }

    let mut scene = UiScene::default();
    let t = std::time::Instant::now();
    for _ in 0..20 {
        scene = UiScene::default();
        app.draw_settings(&mut scene);
    }
    let draw_ms = ms(t) / 20.0;

    goto(&mut app, "Terminal");
    let t = std::time::Instant::now();
    app.settings_activate(Target::Toggle("term.cursor_blink".into()));
    let change_ms = ms(t);

    let t = std::time::Instant::now();
    app.settings_hover_moved();
    let hover_ms = ms(t);
    drop(scene);

    println!(
        "settings timings ({}): open {open_ms:.1} ms, section switch {switch_ms:.2} ms, frame {draw_ms:.2} ms, value change {change_ms:.2} ms, hover {hover_ms:.2} ms, {rows} rows",
        if release { "release" } else { "debug" }
    );
    assert!(switch_ms < 8.0 * scale, "section switch {switch_ms:.2} ms");
    assert!(draw_ms < 8.0 * scale, "frame {draw_ms:.2} ms");
    assert!(change_ms < 25.0 * scale, "value change {change_ms:.2} ms");
    assert!(hover_ms < 4.0 * scale, "hover {hover_ms:.2} ms");
    assert!(open_ms < 250.0 * scale, "open {open_ms:.1} ms");
}

#[test]
fn a_page_fade_asks_for_a_rebuild_every_frame_and_one_more_when_it_ends() {
    let mut app = open();
    app.animations = true;
    app.reduced_motion = false;
    app.os_reduced_motion = false;
    app.os_high_contrast = false;
    assert!(app.motion_allowed());
    // Idle: no frames.
    assert!(!app.settings_frame_due());
    goto(&mut app, "Terminal");
    // Dated an hour ahead, so a stalled test thread cannot let the fade run out mid-check.
    let hour = std::time::Duration::from_secs(3600);
    for a in &mut app.settings_sheet.as_mut().unwrap().anims {
        a.at = Instant::now() + hour;
    }
    assert!(app.settings_animating());
    assert!(
        app.settings_frame_due(),
        "a fade in progress needs a fresh scene"
    );
    // Time passes beyond the fade: the last frame was mid-fade, so one more is due.
    for a in &mut app.settings_sheet.as_mut().unwrap().anims {
        a.at -= hour + std::time::Duration::from_secs_f32(super::super::ANIM_SECS + 0.1);
    }
    assert!(!app.settings_animating());
    assert!(app.settings_frame_due(), "the resting state is drawn once");
    assert!(!app.settings_frame_due(), "then idle again: zero frames");
    assert!(
        app.settings_sheet
            .as_ref()
            .unwrap()
            .anims
            .iter()
            .all(|a| a.at.elapsed().as_secs_f32() > super::super::ANIM_SECS)
    );
}

#[test]
fn the_page_data_is_read_off_the_click_path_and_pages_say_loading_until_it_lands() {
    let mut app = open();
    let bindings = sheet(&app).bindings.clone();
    assert!(!bindings.is_empty());
    {
        let sheet = app.settings_sheet.as_mut().unwrap();
        sheet.bindings.clear();
        sheet.integrations.clear();
        sheet.page_loading = true;
    }
    goto(&mut app, "Shortcuts");
    assert!(
        page_texts(&mut app)
            .iter()
            .any(|t| t.contains("Loading shortcuts"))
    );
    goto(&mut app, "Agents");
    assert!(
        page_texts(&mut app)
            .iter()
            .any(|t| t.contains("Looking for agent programs"))
    );
    app.settings_page_data();
    assert!(!sheet(&app).page_loading);
    assert_eq!(sheet(&app).bindings, bindings);

    let load_inventory = |app: &mut App, harnesses: Value| {
        let raw = super::super::fetch_page_data(|method, _| match method {
            "actions.search" => Ok(json!({"results": []})),
            "integration.inventory" => Ok(json!({"harnesses": harnesses})),
            "keys.conflicts" => Ok(json!({"conflicts": [], "problems": []})),
            _ => panic!("unexpected page data request {method}"),
        });
        let sheet = app.settings_sheet.as_mut().unwrap();
        sheet.page_loading = true;
        *sheet.page_slot.lock().unwrap() = Some(raw);
        app.settings_poll();
    };
    let path = "/opt/test-agents/bin/codex";
    load_inventory(
        &mut app,
        json!([{"kind": "codex", "installed": true, "path": path}]),
    );
    assert!(!sheet(&app).page_loading);
    assert_eq!(sheet(&app).integrations[0].path, path);
    assert!(page_texts(&mut app).iter().any(|text| text == "Codex"));
    let all = page_texts(&mut app).join("\n");
    assert!(!all.contains("Found at"), "{all}");
    assert!(!all.contains(path), "{all}");
    assert!(all.contains("Found on this machine"), "{all}");
    load_inventory(&mut app, json!([]));
    let all = page_texts(&mut app).join("\n");
    assert!(
        all.contains("No agent programs found on this machine yet."),
        "{all}"
    );
    assert!(!all.contains("Found on this machine"), "{all}");
}

#[test]
fn a_click_hides_focus_rings_and_a_key_shows_them() {
    let mut app = open();
    goto(&mut app, "Terminal");
    assert!(!sheet(&app).keyboard_focus);
    app.settings_key(&WinitKey::Named(NamedKey::Tab), None, false);
    assert!(sheet(&app).keyboard_focus);
    // Blank space inside the sheet (a click outside it closes it).
    app.pointer = (350.0, 600.0);
    app.settings_click();
    assert!(!sheet(&app).keyboard_focus);
}

#[test]
fn the_navigator_starts_below_the_window_buttons() {
    let app = open();
    let hits = app.settings_hits();
    let search = hits.iter().find(|h| h.target == Target::Search).unwrap();
    assert!(search.rect[1] >= 36.0, "search at {:?}", search.rect);
    let first = hits
        .iter()
        .find(|h| h.target == Target::Section(0))
        .unwrap();
    assert!(first.rect[1] >= search.rect[1] + search.rect[3]);
}

#[test]
fn booleans_are_switches_and_long_choices_are_popups() {
    let app = open();
    let ctl = |key: &str| sheet(&app).model.get(key).unwrap().ctl;
    // An on/off choice stored as words is a switch like every other boolean.
    assert_eq!(ctl("core.restore"), model::Ctl::Toggle);
    assert_eq!(ctl("confirm.pane"), model::Ctl::Toggle);
    // Two to five fixed choices are chips, however long (they wrap rather than drop); a list the
    // machine supplies keeps its pick list.
    assert_eq!(ctl("quit.behavior"), model::Ctl::Segmented);
    assert_eq!(ctl("shell.program"), model::Ctl::Select);
    // Two short options stay segmented.
    assert_eq!(ctl("term.font_style"), model::Ctl::Segmented);
    // Turning the word switch writes the word.
    let mut app = open();
    let before = value(&app, "core.restore");
    app.settings_activate(Target::Toggle("core.restore".into()));
    assert_ne!(value(&app, "core.restore"), before);
    assert!(matches!(
        value(&app, "core.restore").as_str(),
        Some("on" | "off")
    ));
}

#[test]
fn sidebar_depth_shows_only_while_tabs_are_placed_in_the_sidebar() {
    let mut app = open();
    goto(&mut app, "Interface");
    let on_page = |app: &mut App| page_texts(app).iter().any(|t| t == "Sidebar depth");
    app.call(
        "settings.set",
        json!({"key": "ui.tabs", "value": "sidebar"}),
    );
    app.settings_reload();
    assert!(
        on_page(&mut app),
        "depth applies with the tabs in the sidebar"
    );
    app.call(
        "settings.set",
        json!({"key": "ui.tabs", "value": "titlebar"}),
    );
    app.settings_reload();
    assert!(!on_page(&mut app), "no tabs in the sidebar, so no depth");
}

#[test]
fn a_description_wraps_to_two_lines_and_only_longer_text_is_cut() {
    let app = open();
    let all = texts(&app);
    assert!(
        all.iter().any(|t| t.ends_with("service starts.")),
        "a two line description is whole: {all:?}"
    );
}

/// Page widths to check: the normal floating sheet (680 pt wide, `NAV_WIDTH` navigator, 20 pt
/// page padding each side), and a 610 pt window's sheet.
const SHEET_PAGE_W: f32 = 680.0 - super::super::draw::NAV_WIDTH - 40.0;
const NARROWEST_PAGE_W: f32 = 610.0 - super::super::draw::NAV_WIDTH - 40.0;

#[test]
fn every_setting_description_fits_beside_its_control_in_four_lines_or_stacked_in_three() {
    let app = open();
    let sheet = sheet(&app);
    let data = model::PageData::default();
    let mut cut = Vec::new();
    let mut beside = 0;
    for width in [SHEET_PAGE_W, NARROWEST_PAGE_W] {
        for sec in sheet.model.sections() {
            for item in sheet.model.section_items(&sec.id, &data) {
                if let model::Item::Row(row) = item {
                    let layout = super::super::rows::row_layout(sheet, &row, width, true);
                    let limit = if layout.inline { 4 } else { 3 };
                    beside += usize::from(layout.inline);
                    if layout.help_cut || layout.help.len() > limit {
                        cut.push(format!("{width}: {}: {}", row.title, row.help));
                    }
                }
            }
        }
    }
    assert!(beside > 0, "some rows keep their control beside the text");
    assert!(
        cut.is_empty(),
        "descriptions cut short:\n{}",
        cut.join("\n")
    );
}

#[test]
fn every_row_beside_its_control_has_the_same_text_column_and_right_edge() {
    let app = open();
    let sheet = sheet(&app);
    let data = model::PageData::default();
    let mut seen = 0;
    for sec in sheet.model.sections() {
        for item in sheet.model.section_items(&sec.id, &data) {
            if let model::Item::Row(row) = item {
                let layout = super::super::rows::row_layout(sheet, &row, SHEET_PAGE_W, true);
                if layout.inline && layout.controls.len() == 1 {
                    seen += 1;
                    let expect = SHEET_PAGE_W
                        - 2.0 * super::super::rows::PAD_X
                        - super::super::rows::CTL_COL
                        - 12.0;
                    assert!(
                        (layout.text_w - expect).abs() < 0.01,
                        "{}: text column {} not {expect}",
                        row.title,
                        layout.text_w
                    );
                    let c = layout.controls[0];
                    assert!(
                        (c[0] + c[2] - (SHEET_PAGE_W - super::super::rows::PAD_X)).abs() < 0.01,
                        "{}: control ends at {}",
                        row.title,
                        c[0] + c[2]
                    );
                }
            }
        }
    }
    assert!(
        seen > 10,
        "{seen} single-control rows sit beside their text"
    );
}

#[test]
fn durations_read_in_the_largest_whole_unit() {
    use super::super::model::human_seconds;
    assert_eq!(human_seconds(10), "10 seconds");
    assert_eq!(human_seconds(60), "1 minute");
    assert_eq!(human_seconds(90), "90 seconds");
    assert_eq!(human_seconds(3600), "1 hour");
    assert_eq!(human_seconds(7200), "2 hours");
    assert_eq!(human_seconds(86_400), "1 day");
}

#[test]
fn the_tab_placement_control_and_the_hint_delay_slider_sit_beside_their_text() {
    // The contract is measured in the macOS system UI face; the wider faces on Linux stack this row.
    if !cfg!(target_os = "macos") || !crate::app::gpu::text_measure::install_system_ui_for_tests() {
        crate::test_support::skipped("needs the macOS system UI face");
        return;
    }
    let app = open();
    let sheet = sheet(&app);
    let data = model::PageData::default();
    let mut seen = 0;
    for sec in sheet.model.sections() {
        for item in sheet.model.section_items(&sec.id, &data) {
            if let model::Item::Row(row) = item {
                let key = &sheet.model.settings[row.members[0]].key;
                if key == "ui.tabs" {
                    seen += 1;
                    let layout = super::super::rows::row_layout(sheet, &row, SHEET_PAGE_W, true);
                    assert!(layout.inline, "{} stacks at the normal width", row.title);
                    assert!(layout.text_w >= 140.0, "{}: {}", row.title, layout.text_w);
                    assert!(!layout.help_cut);
                }
            }
        }
    }
    assert_eq!(seen, 1);
}

#[test]
fn the_footer_note_wraps_instead_of_being_cut_in_a_narrow_window() {
    if !crate::app::gpu::text_measure::install_system_ui_for_tests() {
        crate::test_support::skipped("no usable UI face on this machine");
        return;
    }
    let mut app = open();
    app.viewport_size = (610, 600);
    app.setup_layout();
    let all = texts(&app);
    let note = "Changes apply at once. This window does not save to a config file.";
    let at = all
        .iter()
        .position(|t| note.starts_with(t.as_str()) && t.starts_with("Changes"))
        .expect("the footer note is drawn");
    let mut shown = all[at].clone();
    let mut next = at + 1;
    while shown != note && next < all.len() {
        shown = format!("{shown} {}", all[next]);
        next += 1;
    }
    assert_eq!(
        shown, note,
        "the whole note, over at most two lines: {all:?}"
    );
    assert!(!all.iter().any(|t| t.ends_with('\u{2026}')));
}

#[test]
fn tab_placement_is_one_three_way_control_over_ui_tabs_and_ui_sidebar() {
    let mut app = open();
    goto(&mut app, "Interface");
    let place = |app: &App| sheet(app).model.get("ui.tabs").unwrap().options.clone();
    let labels: Vec<String> = place(&app).into_iter().map(|(_, l)| l).collect();
    assert_eq!(labels, ["Sidebar", "Rail", "Title bar"]);
    let shown = |app: &App| sheet(app).model.get("ui.tabs").unwrap().value.clone();
    assert_eq!(shown(&app), "sidebar");
    app.settings_activate(Target::Option("ui.tabs".into(), 1));
    assert_eq!(value(&app, "ui.tabs"), "sidebar");
    assert_eq!(value(&app, "ui.sidebar"), "collapsed");
    assert_eq!(shown(&app), "rail");
    app.settings_activate(Target::Option("ui.tabs".into(), 2));
    assert_eq!(value(&app, "ui.tabs"), "titlebar");
    assert_eq!(shown(&app), "titlebar");
    app.settings_activate(Target::Option("ui.tabs".into(), 0));
    assert_eq!(value(&app, "ui.tabs"), "sidebar");
    assert_eq!(value(&app, "ui.sidebar"), "expanded");
    assert_eq!(shown(&app), "sidebar");
    // A hidden sidebar has no tab list: the tabs are in the title bar.
    app.call(
        "settings.set",
        json!({"key": "ui.sidebar", "value": "hidden"}),
    );
    app.settings_reload();
    assert_eq!(shown(&app), "titlebar");
    // Reset puts both settings back.
    app.settings_activate(Target::Option("ui.tabs".into(), 1));
    app.settings_reset("ui.tabs");
    assert_eq!(value(&app, "ui.sidebar"), "expanded");
    assert_eq!(value(&app, "ui.tabs"), "sidebar");
}

#[test]
fn the_sidebar_width_is_shown_in_points_like_the_right_panel_width() {
    let app = open();
    let s = sheet(&app).model.get("ui.sidebar_width").unwrap();
    // Stored in cells; shown in points, using the same step the sidebar itself uses.
    let points = (41.0 * panel_ctl::SIDEBAR_CELL_WIDTH).round();
    assert_eq!(s.display(&s.value), format!("{points} points"));
    let r = sheet(&app).model.get("ui.right_panel_width").unwrap();
    assert!(r.display(&r.value).ends_with("points"));
}

#[test]
fn the_sheet_is_680_by_600_centred_and_shrinks_to_fit_a_small_window() {
    use super::super::draw::sheet_rect;
    assert_eq!(sheet_rect([1180.0, 740.0]), [250.0, 64.0, 680.0, 600.0]);
    assert_eq!(sheet_rect([610.0, 600.0]), [16.0, 16.0, 578.0, 568.0]);
    let app = open();
    let built = app.settings_built().unwrap();
    assert_eq!(built.panel, sheet_rect([1300.0, 820.0]));
    for hit in &built.hits {
        let p = built.panel;
        assert!(
            hit.rect[0] >= p[0] && hit.rect[0] + hit.rect[2] <= p[0] + p[2],
            "{:?} leaves the sheet",
            hit.target
        );
    }
}

#[test]
fn a_click_on_the_scrim_closes_the_sheet() {
    let mut app = open();
    app.pointer = (5.0, 5.0);
    app.settings_click();
    assert!(!app.settings_open());
}

/// Blurry text is text sampled between pixels. A settled sheet is drawn with no transform (the
/// popover progress is exactly 1, the scale-and-slide of opening and closing is off), and every
/// text starts on a whole device pixel at every display scale, as the main window's text does.
#[test]
fn a_settled_sheet_has_the_identity_transform_and_pixel_aligned_text() {
    let mut app = open();
    app.popover_transition = None;
    assert_eq!(app.popover_progress(Instant::now()), (1.0, true));
    assert_eq!(app.popover_raw_progress(Instant::now()), (1.0, true));
    for scale in [1.0_f32, 1.5, 2.0, 3.0] {
        app.scale = scale;
        for section in ["General", "Interface", "Themes", "Terminal", "Agents"] {
            goto(&mut app, section);
            let mut scene = UiScene::default();
            app.draw_settings(&mut scene);
            assert!(!scene.texts().is_empty());
            for t in scene.texts() {
                for origin in [t.rect[0], t.rect[1]] {
                    let device = origin * scale;
                    assert!(
                        (device - device.round()).abs() < 1e-3,
                        "{:?} starts at {origin} pt = {device} px at scale {scale} ({section})",
                        t.text
                    );
                }
            }
        }
    }
}

/// The terminal colours in force for this window, as the panes get them.
fn pane_background(app: &App) -> [u8; 3] {
    let bg = app.current_theme.background;
    [bg.0, bg.1, bg.2]
}

fn set(app: &App, key: &str, value: Value) {
    app.rt
        .call("settings.set", json!({"key": key, "value": value}))
        .unwrap_or_else(|e| panic!("{key}: {}", e.message));
}

#[test]
fn a_fresh_sheet_opens_on_the_first_section_general() {
    let app = open();
    let sheet = sheet(&app);
    assert_eq!(sheet.section, 0);
    assert_eq!(sheet.model.sections()[0].label, "General");
    assert!(texts(&app).iter().any(|t| t == "Restore layout on start"));
}

#[test]
fn values_an_older_settings_window_wrote_leave_the_panes_on_the_theme() {
    // What the older window wrote to the config file: term.theme auto (or light, dark) with
    // theme_mode fixed, and Aurora for dark appearance.
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    set(&app, "ui.appearance", json!("dark"));
    set(&app, "ui.dark_palette", json!("aurora"));
    set(&app, "term.theme_mode", json!("fixed"));
    for older in ["auto", "dark", "light"] {
        set(&app, "term.theme", json!(older));
        app.settings();
        assert_eq!(pane_background(&app), [0x13, 0x1c, 0x27], "{older}");
    }
    // Choosing the other dark theme in Settings recolours the panes.
    app.viewport_size = (1300, 820);
    app.setup_layout();
    app.open_settings(None);
    goto(&mut app, "Themes");
    app.settings_activate(Target::Option("ui.dark_palette".into(), 0));
    assert_eq!(value(&app, "ui.dark_palette"), "graphite");
    assert_eq!(pane_background(&app), [0x1d, 0x1e, 0x22]);
}

#[test]
fn a_deliberate_terminal_palette_wins_and_the_themes_page_offers_the_way_back() {
    let mut app = open();
    set(&app, "ui.appearance", json!("dark"));
    set(&app, "ui.dark_palette", json!("aurora"));
    app.settings();
    goto(&mut app, "Themes");
    let note = "The terminal colours do not follow the theme";
    assert!(
        !texts(&app).iter().any(|t| t == note),
        "no override, no note"
    );
    // An explicit pin wins over the theme, and the page says so.
    set(&app, "term.theme", json!("porcelain"));
    app.settings_changed(None);
    assert_eq!(pane_background(&app), [255, 255, 255], "the pin wins");
    reveal(
        &mut app,
        &Target::Config(model::ConfigAction::UseThemeColours),
    );
    let shown = texts(&app);
    assert!(shown.iter().any(|t| t == note), "{shown:?}");
    assert!(
        shown.iter().any(|t| t.contains("term.theme is porcelain")),
        "{shown:?}"
    );
    // Its button puts the panes back on the theme.
    app.settings_activate(Target::Config(model::ConfigAction::UseThemeColours));
    assert_eq!(value(&app, "term.theme"), "app");
    assert_eq!(pane_background(&app), [0x13, 0x1c, 0x27]);
    assert!(!texts(&app).iter().any(|t| t == note));
    // Following the terminal's own config is an override too.
    set(&app, "term.theme", json!("terminal_config"));
    app.settings_changed(None);
    assert!(texts(&app).iter().any(|t| t == note));
}

#[test]
fn an_interface_font_set_outside_the_window_is_shown_with_a_way_back() {
    let mut app = open();
    goto(&mut app, "Terminal");
    let note = "Window font";
    assert!(!texts(&app).iter().any(|t| t == note));
    set(&app, "ui.font", json!("Menlo"));
    app.settings_changed(None);
    let shown = page_texts(&mut app);
    assert!(shown.iter().any(|t| t == note), "{shown:?}");
    app.settings_activate(Target::Config(model::ConfigAction::UseSystemFont));
    assert_eq!(value(&app, "ui.font"), "system");
    assert!(!page_texts(&mut app).iter().any(|t| t == note));
}

/// A shortcut a file asked for and did not get is said on the Shortcuts page, above the list
/// (#145); with none, the page has no such line.
#[test]
fn the_shortcuts_page_says_which_shortcuts_from_files_were_not_applied() {
    let app = open();
    let sheet = sheet(&app);
    let notes = |problems: &[String]| -> Vec<String> {
        let data = model::PageData {
            key_problems: problems,
            ..model::PageData::default()
        };
        sheet
            .model
            .section_items("shortcuts", &data)
            .into_iter()
            .filter_map(|i| match i {
                model::Item::Note(t) => Some(t),
                _ => None,
            })
            .collect()
    };
    assert!(notes(&[]).iter().all(|t| !t.contains("not applied")));
    let one = vec!["config.toml line 4, keys.bogus: no such command".to_owned()];
    assert!(
        notes(&one).contains(
            &"A shortcut from your files was not applied. config.toml line 4, keys.bogus: no such command"
                .to_owned()
        ),
        "{:?}",
        notes(&one)
    );
    let two = vec![one[0].clone(), "Saved shortcut ctrl+alt+j: gone".to_owned()];
    assert!(notes(&two).iter().any(|t| {
        t.starts_with("2 shortcuts from your files were not applied.") && t.ends_with("(+1 more)")
    }));
}
