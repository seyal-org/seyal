use super::*;

#[test]
fn themes_page_can_pin_light_or_dark_and_system_follows_the_os() {
    let mut app = open();
    app.os_dark = true;
    app.settings();
    goto(&mut app, "Themes");
    let shown = page_texts(&mut app);
    assert!(shown.iter().any(|t| t == "Appearance"), "{shown:?}");
    assert!(shown.iter().any(|t| t == "System"), "{shown:?}");
    assert!(shown.iter().any(|t| t == "Light"), "{shown:?}");
    assert!(shown.iter().any(|t| t == "Dark"), "{shown:?}");
    assert_eq!(
        sheet(&app).model.get("ui.appearance").unwrap().ctl,
        model::Ctl::Segmented
    );
    assert!(
        shown
            .iter()
            .any(|t| t.contains("System follows the operating system")),
        "{shown:?}"
    );
    assert!(app.chrome_colors().dark, "System follows a dark OS");

    app.settings_activate(Target::Option("ui.appearance".into(), 1));
    assert_eq!(value(&app, "ui.appearance"), "light");
    assert!(
        !app.chrome_colors().dark,
        "Light stays light while the OS is dark"
    );
    let shown = page_texts(&mut app);
    assert!(
        shown.iter().any(|t| t.contains("Light is pinned")),
        "{shown:?}"
    );
    let (_, notes) = app.settings_tree();
    assert!(
        notes
            .iter()
            .any(|n| n.contains("Porcelain is the theme in use now")),
        "{notes:?}"
    );

    app.settings_activate(Target::Option("ui.appearance".into(), 2));
    assert_eq!(value(&app, "ui.appearance"), "dark");
    app.os_dark = false;
    app.settings();
    assert!(
        app.chrome_colors().dark,
        "Dark stays dark while the OS is light"
    );

    app.settings_activate(Target::Option("ui.appearance".into(), 0));
    assert_eq!(value(&app, "ui.appearance"), "system");
    app.os_dark = false;
    app.settings();
    assert!(
        !app.chrome_colors().dark,
        "System follows the OS after a pin"
    );

    app.settings_activate(Target::Search);
    app.settings_text("Appearance");
    assert!(
        sheet(&app).results.iter().any(|key| key == "ui.appearance"),
        "{:?}",
        sheet(&app).results
    );
}

#[test]
fn an_open_themes_page_follows_appearance_changed_outside_the_sheet() {
    let mut app = open();
    app.os_dark = true;
    app.settings();
    goto(&mut app, "Themes");
    app.call(
        "settings.set",
        json!({"key": "ui.appearance", "value": "light"}),
    );
    app.apply_events(json!([{"kind": "settings.changed", "seq": 1}]));
    assert_eq!(value(&app, "ui.appearance"), "light");
    assert!(
        !app.chrome_colors().dark,
        "Light stays light while the OS is dark"
    );
    let shown = page_texts(&mut app);
    assert!(
        shown.iter().any(|t| t.contains("Light is pinned")),
        "{shown:?}"
    );
    assert_eq!(
        sheet(&app)
            .model
            .get("ui.appearance")
            .unwrap()
            .value
            .as_str(),
        Some("light")
    );
}

#[test]
fn a_light_or_dark_pin_leaves_terminal_colour_overrides_on_the_operating_system() {
    let mut app = open();
    app.os_dark = true;
    app.call(
        "settings.set",
        json!({"key": "ui.appearance", "value": "light"}),
    );
    app.settings();
    assert!(
        !app.chrome_colors().dark,
        "Light pins chrome while the OS is dark"
    );
    let porcelain = app.current_theme.clone();

    app.call(
        "settings.set",
        json!({"key": "term.theme", "value": "porcelain"}),
    );
    app.settings();
    let pinned_terminal = app.current_theme.clone();
    app.call(
        "settings.set",
        json!({"key": "ui.appearance", "value": "dark"}),
    );
    app.settings();
    assert!(app.chrome_colors().dark, "Dark pins chrome");
    assert_eq!(
        app.current_theme, pinned_terminal,
        "an explicit terminal palette stays put when appearance is pinned"
    );

    app.call(
        "settings.set",
        json!({"key": "term.theme", "value": "terminal_config"}),
    );
    app.os_dark = true;
    app.call(
        "settings.set",
        json!({"key": "ui.appearance", "value": "light"}),
    );
    app.settings();
    assert!(!app.chrome_colors().dark);
    assert_ne!(
        app.current_theme, porcelain,
        "terminal_config follows a dark OS while appearance is pinned light"
    );
    let os_dark_terminal = app.current_theme.clone();
    app.os_dark = false;
    app.settings();
    assert_ne!(
        app.current_theme, os_dark_terminal,
        "terminal_config follows the OS while appearance stays pinned"
    );

    app.call(
        "settings.set",
        json!({"key": "term.theme_mode", "value": "auto"}),
    );
    app.call(
        "settings.set",
        json!({"key": "term.theme_light", "value": "porcelain"}),
    );
    app.call(
        "settings.set",
        json!({"key": "term.theme_dark", "value": "graphite"}),
    );
    app.os_dark = true;
    app.call(
        "settings.set",
        json!({"key": "ui.appearance", "value": "light"}),
    );
    app.settings();
    assert!(!app.chrome_colors().dark);
    assert_eq!(
        app.current_theme.background,
        Theme::seyal_dark().background,
        "auto terminal themes follow the OS while appearance is pinned"
    );
}

#[test]
fn an_os_appearance_change_while_pinned_updates_terminal_overrides() {
    let mut app = open();
    app.os_dark = true;
    app.call(
        "settings.set",
        json!({"key": "ui.appearance", "value": "light"}),
    );
    app.call(
        "settings.set",
        json!({"key": "term.theme", "value": "terminal_config"}),
    );
    app.settings();
    assert!(
        !app.chrome_colors().dark,
        "Light stays light while the OS is dark"
    );
    let dark_os_terminal = app.current_theme.clone();
    app.apply_os_appearance(Some(false));
    assert!(
        !app.chrome_colors().dark,
        "Light stays pinned after the OS turns light"
    );
    assert_ne!(
        app.current_theme, dark_os_terminal,
        "terminal_config follows a later OS change while appearance stays pinned"
    );
    let light_os_terminal = app.current_theme.clone();
    app.apply_os_appearance(None);
    assert_eq!(
        app.current_theme, light_os_terminal,
        "a failed probe keeps the last known OS appearance"
    );
}
