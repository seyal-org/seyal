use super::*;

#[test]
fn the_sidebar_button_toggles_and_search_opens_the_palette() {
    let mut app = window();
    let was = app.panels.sidebar_on;
    ck!(app, tool_point(&app, |t| *t == Tool::Sidebar));
    assert_ne!(app.panels.sidebar_on, was);
    ck!(app, tool_point(&app, |t| *t == Tool::Sidebar));
    assert_eq!(app.panels.sidebar_on, was);
    let width = app.geometry().viewport[2];
    let toolbar = Toolbar::new(&app, width);
    let search = toolbar.control_rect(&Tool::Jump).expect("Search shows");
    let bell = toolbar.control_rect(&Tool::Attention).expect("the bell");
    assert!(search[0] + search[2] <= bell[0], "before the bell");
    assert_eq!(search[2], search[3], "Search is a compact button");
    // A click on it opens the same palette the shortcut and the menu open.
    assert!(app.overlay != Overlay::Palette);
    ck!(app, tool_point(&app, |t| *t == Tool::Jump));
    assert!(app.overlay == Overlay::Palette);
    app.settle_palette();
    assert!(!app.filtered.is_empty(), "the palette lists actions");
}

#[test]
fn search_remains_available_when_top_tabs_overflow() {
    let mut app = window();
    let width = app.geometry().viewport[2];
    assert!(Toolbar::new(&app, width).has_jump(), "room at {width} pt");
    // Narrow: leave room for search and the bell.
    app.viewport_size = (400, 480);
    app.refresh_layout();
    let narrow = Toolbar::new(&app, app.geometry().viewport[2]);
    assert!(narrow.has_jump());
    assert!(narrow.control_rect(&Tool::Attention).is_some());
    // Many tabs: preserve the controls and use the tab switcher.
    app.viewport_size = (800, 480);
    let workspace = app.workspace.clone();
    for _ in 0..12 {
        app.call("tab.create", json!({"workspace": workspace}));
    }
    app.refresh_layout();
    let width = app.geometry().viewport[2];
    let crowded = Toolbar::new(&app, width);
    assert!(crowded.has_jump());
    assert!(crowded.sessions_button().is_some());
}
