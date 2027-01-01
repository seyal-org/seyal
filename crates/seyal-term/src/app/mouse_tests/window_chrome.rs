use super::*;

#[test]
fn the_sidebar_button_toggles_and_the_jump_field_opens_the_palette() {
    let mut app = window();
    let was = app.panels.sidebar_on;
    ck!(app, tool_point(&app, |t| *t == Tool::Sidebar));
    assert_ne!(app.panels.sidebar_on, was);
    ck!(app, tool_point(&app, |t| *t == Tool::Sidebar));
    assert_eq!(app.panels.sidebar_on, was);
    // The title bar has the "Jump to anything" field with the palette chord, left of the bell.
    let width = app.geometry().viewport[2];
    let toolbar = Toolbar::new(&app, width);
    let field = toolbar.control_rect(&Tool::Jump).expect("the field shows");
    let bell = toolbar.control_rect(&Tool::Attention).expect("the bell");
    assert!(field[0] + field[2] <= bell[0], "before the bell");
    assert_eq!((field[2], field[3]), (190.0, 32.0));
    let mut scene = UiScene::default();
    toolbar.draw(&mut scene, &app, width, app.chrome_colors());
    let texts: Vec<_> = scene.texts().iter().map(|t| t.text.clone()).collect();
    assert!(texts.iter().any(|t| t == "Jump to anything"), "{texts:?}");
    let chord = if cfg!(target_os = "macos") {
        "\u{21e7}\u{2318}P"
    } else {
        "Ctrl+Shift+P"
    };
    assert!(texts.iter().any(|t| t == chord), "{texts:?}");
    // A click on it opens the same palette the shortcut and the menu open.
    assert!(app.overlay != Overlay::Palette);
    ck!(app, tool_point(&app, |t| *t == Tool::Jump));
    assert!(app.overlay == Overlay::Palette);
    app.settle_palette();
    assert!(!app.filtered.is_empty(), "the palette lists actions");
}

#[test]
fn the_jump_field_hides_in_a_narrow_bar_and_before_the_title_bar_tabs_lose_room() {
    let mut app = window();
    let width = app.geometry().viewport[2];
    assert!(Toolbar::new(&app, width).has_jump(), "room at {width} pt");
    // Narrow: no room beside the workspace button, so no field (the bell and panel stay).
    app.viewport_size = (400, 480);
    app.refresh_layout();
    let narrow = Toolbar::new(&app, app.geometry().viewport[2]);
    assert!(!narrow.has_jump());
    assert!(narrow.control_rect(&Tool::Attention).is_some());
    // Many tabs: the field gives its room to them.
    app.viewport_size = (800, 480);
    let workspace = app.workspace.clone();
    for _ in 0..12 {
        app.call("tab.create", json!({"workspace": workspace}));
    }
    app.refresh_layout();
    let width = app.geometry().viewport[2];
    let crowded = Toolbar::new(&app, width);
    assert!(!crowded.has_jump(), "tabs keep the room");
    let with_field = Toolbar::build(&app, width, true);
    assert!(
        crowded.tab_window().unwrap().1 > with_field.tab_window().unwrap().1,
        "more tabs show without the field"
    );
}

