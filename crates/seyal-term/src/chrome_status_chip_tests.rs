use super::*;
use seyal_core::runtime::Runtime;

#[test]
fn the_signal_ring_lies_inside_the_card_and_only_for_full_signals() {
    let mut app = App::with_runtime(None, Runtime::new());
    let colors = crate::app::appearance::Appearance::default().colors(true, false);
    let card = [100.0, 50.0, 200.0, 120.0];
    let mut count = |signals: PaneSignals, status: Status| {
        app.appearance.signals = signals;
        let mut scene = UiScene::default();
        signal_halo(&mut scene, &app, card, Some(status), colors);
        scene
            .shapes()
            .into_iter()
            .map(|s| s.rect)
            .collect::<Vec<_>>()
    };
    for signals in [PaneSignals::Classic, PaneSignals::Quiet] {
        assert!(count(signals, Status::Failed).is_empty());
    }
    assert!(count(PaneSignals::Full, Status::Working).is_empty());
    let rects = count(PaneSignals::Full, Status::Failed);
    assert_eq!(rects.len(), 1);
    let [x, y, w, h] = rects[0];
    assert!(x >= card[0] && y >= card[1], "starts inside the card");
    assert!(
        x + w <= card[0] + card[2] && y + h <= card[1] + card[3],
        "ends inside it"
    );
}

#[test]
fn p10_exit_pill_keeps_the_original_dot_geometry() {
    let colors = crate::app::appearance::Appearance::default().colors(true, false);
    let mut scene = UiScene::default();
    let width = status_pill_words(
        &mut scene,
        [0.0, 0.0, 150.0, 34.0],
        Status::Exited,
        "Exited",
        colors,
    );
    assert_eq!(scene.shapes()[1].rect, [157.0 - width, 14.0, 6.0, 6.0]);
}

#[test]
fn p10_menu_marks_use_readable_ink_and_keep_exit_dots() {
    use crate::app::{kit, tokens};

    let colors = crate::app::appearance::Appearance::default().colors(true, false);
    let mut selected = UiScene::default();
    kit::status_chip(
        &mut selected,
        [0.0, 0.0, 100.0, 32.0],
        Status::Working,
        true,
        colors,
    );
    assert!(!selected.shapes().is_empty());
    assert!(
        selected
            .shapes()
            .iter()
            .all(|shape| shape.fill == tokens::ON_LENS)
    );

    let mut ended = UiScene::default();
    assert!(
        kit::status_chip(
            &mut ended,
            [0.0, 0.0, 100.0, 32.0],
            Status::Exited,
            false,
            colors,
        ) > 0.0
    );
    assert_eq!(ended.shapes().len(), 1);
}

#[test]
fn p10_legacy_background_wait_uses_the_shared_waiting_mark() {
    use crate::app::kit;

    let colors = crate::app::appearance::Appearance::default().colors(true, false);
    let draw = |status| {
        let mut scene = UiScene::default();
        kit::status_chip(&mut scene, [0.0, 0.0, 100.0, 32.0], status, false, colors);
        scene
    };
    let legacy = draw(Status::Background(Some(2)));
    assert!(!legacy.shapes().is_empty());
    assert_eq!(legacy.shapes().len(), draw(Status::Waiting).shapes().len());
}

#[test]
fn p10_sidebar_tabs_use_full_pane_height_and_titlebar_tabs_keep_the_bar() {
    let mut app = App::with_runtime(None, Runtime::new());
    for width in [760, 1280] {
        app.viewport_size = (width, 720);
        app.panels.tabs_titlebar = false;
        let geometry = app.geometry();
        assert_eq!(geometry.pane([0.0, 0.0, 1.0, 1.0]).card[1], 8.0);
        let toolbar = Toolbar::new(&app, width as f32);
        for tool in [Tool::Jump, Tool::Attention, Tool::Panel] {
            let rect = toolbar.control_rect(&tool).expect("sidebar control");
            assert!(rect[0] + rect[2] <= geometry.left_panel.unwrap()[2]);
        }

        app.panels.tabs_titlebar = true;
        assert_eq!(app.geometry().workspace[1], TITLE_HEIGHT);
    }
}

#[test]
fn p10_plain_failed_shells_keep_their_legacy_dot() {
    let colors = crate::app::appearance::Appearance::default().colors(true, false);
    let mut scene = UiScene::default();
    let width = paint_status_pill(
        &mut scene,
        [0.0, 0.0, 150.0, 34.0],
        Status::Failed,
        "Failed (exit 2)",
        PaneStatusStyle::Process,
        colors,
    );
    assert_eq!(scene.shapes().len(), 2);
    assert_eq!(scene.shapes()[1].rect, [157.0 - width, 14.0, 6.0, 6.0]);
}

#[test]
fn p10_both_header_allocations_keep_the_actual_mark_width() {
    let style = PaneStatusStyle::Agent;
    let width = style.compact_width(Status::Working);
    assert_eq!(width, 12.0);
    let got = allocate_header(
        50.0,
        HeaderWant {
            title: 80.0,
            chip: Some(90.0),
            compact_chip: width,
            ..HeaderWant::default()
        },
    );
    assert_eq!(got.chip, ChipForm::Dot);
    assert_eq!(got.title + HEADER_GAP + width, 50.0);
    let colors = crate::app::appearance::Appearance::default().colors(true, false);
    let mut scene = UiScene::default();
    header_rows(
        &mut scene,
        [0.0, 30.0, width - 1.0, 36.0],
        [None, None],
        Some((Status::Working, "Working".into())),
        style,
        colors,
    );
    assert!(scene.shapes().is_empty());
    header_rows(
        &mut scene,
        [0.0, 30.0, width, 36.0],
        [None, None],
        Some((Status::Working, "Working".into())),
        style,
        colors,
    );
    assert!(!scene.shapes().is_empty());
}

#[test]
fn p10_fifteen_top_tabs_have_a_counted_overflow() {
    let app = crate::app::ui_tests::app_with_tabs(15);
    let toolbar = Toolbar::new(&app, 1000.0);
    let omitted = 15 - toolbar.tab_slots().len();
    assert!(omitted > 0);
    assert!(toolbar.has_jump());
    let mut scene = UiScene::default();
    toolbar.draw(&mut scene, &app, 1000.0, app.chrome_colors());
    let more = toolbar.sessions_button().expect("overflow");
    let point = [more[0] + more[2] / 2.0, more[1] + more[3] / 2.0];
    assert!(matches!(toolbar.hit(point), Some(Tool::Sessions)));
    assert!(
        scene
            .texts()
            .iter()
            .any(|text| text.text == format!("{omitted} more"))
    );
}

#[test]
fn p10_connections_footer_is_named_and_opens_the_existing_view() {
    let mut app = crate::app::ui_tests::app_with_tabs(1);
    let geometry = app.geometry();
    let sidebar = geometry.left_panel.expect("sidebar");
    let layout = app.panels.sidebar_view(sidebar);
    assert!(layout.rows.is_empty());
    let [x, y, w, h] = layout.host;
    let mut scene = UiScene::default();
    draw_connections_footer(
        &mut scene,
        layout.host,
        &app.host_chip(),
        false,
        false,
        app.chrome_colors(),
    );
    assert!(scene.texts().iter().any(|text| text.text == "Connections"));
    let controls = window_control_rows(&app);
    for label in ["Search", "Bell", "Right panel"] {
        assert!(controls.iter().any(|(_, text, _)| text == label));
    }
    app.pointer = (
        f64::from(x + w / 2.0) * f64::from(app.scale),
        f64::from(y + h / 2.0) * f64::from(app.scale),
    );
    assert!(app.panel_click_at_pointer());
    assert!(
        app.overlay == Overlay::QuickConnect,
        "the row opens the list"
    );
}

#[test]
fn p10_keyboard_shows_the_next_agent_card_immediately() {
    use winit::keyboard::{Key, NamedKey};

    let mut app = crate::app::ui_tests::app_with_tabs(1);
    app.panels.activity = crate::app::panels::parse_activity(&serde_json::json!({
        "activity":{"agents":[
            {"agent":"lead","kind":"codex","state":"working","state_secs":240},
            {"agent":"tests","kind":"codex","state":"working","state_secs":25,"parent":"lead"}
        ]}
    }));
    app.panels.focus = Some(crate::app::panels::PanelFocus::Sidebar);
    let row_card = |app: &App| {
        let geometry = app.geometry();
        let toolbar = Toolbar::new(app, geometry.viewport[2]);
        let mut scene = UiScene::default();
        app.draw_hints(&mut scene, &toolbar, &geometry, app.chrome_colors());
        scene
            .texts()
            .iter()
            .map(|text| text.text.clone())
            .collect::<Vec<_>>()
    };
    assert!(app.panel_key(&Key::Named(NamedKey::ArrowDown)));
    let lead = row_card(&app);
    assert!(lead.iter().any(|text| text == "lead"));
    assert!(lead.iter().any(|text| text.contains("for 4 min")));
    assert!(app.panel_key(&Key::Named(NamedKey::ArrowDown)));
    let child = row_card(&app);
    assert!(child.iter().any(|text| text == "tests"));
    assert!(!child.iter().any(|text| text == "lead"));
}

#[test]
fn p10c_accessible_window_controls_work_with_no_sidebar_and_over_other_views() {
    use crate::app::accessibility::AccessibilityIds;
    let mut app = crate::app::ui_tests::app_with_tabs(1);
    app.panels.sidebar_on = false;
    let mut ids = AccessibilityIds::default();
    let controls = window_control_rows(&app);
    let geometry = app.geometry();
    assert!(geometry.left_panel.is_none());
    for tab in [true, false] {
        // The Connections tab is a tab of the window; the review view is still a layer.
        if tab {
            app.show_connections_for_test();
        } else {
            app.leave_window_tab();
            app.open_review_tab();
        }
        let tree = app.accessible_tree(&mut ids, &[], &geometry);
        for (id, label, _) in &controls {
            assert!(tree.nodes.iter().any(|(key, node)| {
                *key == accesskit::NodeId(*id) && node.label() == Some(label)
            }));
        }
        let search = accesskit::NodeId(
            controls
                .iter()
                .find(|(_, label, _)| label == "Search")
                .unwrap()
                .0,
        );
        assert!(!app.cx_accessible_click(search));
        assert!(app.accessible_chip_click(search));
        assert_eq!(app.overlay, Overlay::Palette);
        app.set_overlay(Overlay::None);
    }
}

#[test]
fn p10c_the_sidebar_strip_does_not_overpaint_the_focus_glow_on_the_pane() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (760, 520);
    app.panels.tabs_titlebar = false;
    let geometry = app.geometry();
    let painted = toolbar_surface(&app, geometry);
    let strip = window_drag_strip(&app, geometry);
    assert_eq!(painted[2], strip[2]);
    let card = geometry.pane([0.0, 0.0, 1.0, 1.0]).card;
    assert!(card[0] >= painted[2]);
    assert!(card[1] < strip[3]);
}
