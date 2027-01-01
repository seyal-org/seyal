use super::*;
use crate::app::ui_tests::app_with_real_tabs;

#[test]
fn common_searches_keep_their_best_commands_at_the_top() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1200, 720);
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.settle_palette();

    // The first key is also the v1.0.0 leader in the same two-tab fixture, except for
    // quit, undo and record below. Copy and font keep the release order of their fallback rows.
    let cases: &[(&str, &[&str])] = &[
        ("rename", &["pane.title", "tab.rename", "workspace.rename"]),
        (
            "split",
            &[
                "pane.split",
                "pane.split#Split Pane Down",
                "pane.rotate_split",
            ],
        ),
        ("close", &["pane.close", "pane.close_others", "closed.list"]),
        (
            "theme",
            &["theme.apply", "theme.import", palette_rows::THEME_FILE_ROW],
        ),
        (
            "copy",
            &["copymode.enter", "Keyboard Shortcuts…", "Check for Updates"],
        ),
        ("find", &["session.find", "session.search", "closed.list"]),
        (
            "font",
            &[
                "font.adjust",
                "Keyboard Shortcuts…",
                "pane.focus_directional",
            ],
        ),
        (
            "layout",
            &[
                "layout.columns",
                "layout.template.load",
                "layout.template.save",
            ],
        ),
        (
            "connect",
            &[
                "connections.show",
                "connections.show#Manage Connections",
                "Keyboard Shortcuts…",
            ],
        ),
        ("agent", &["agent.close", "agent.interrupt", "agent.start"]),
        (
            "settings",
            &["Settings…", "settings.reset", "workspace.defaults"],
        ),
        (
            "shortcut",
            &["keys.bind", "Keyboard Shortcuts…", "keys.preset"],
        ),
        (
            "save",
            &[
                "layout.template.save",
                "layout.template.load",
                "checkpoint.create",
            ],
        ),
        ("quit", &["core.stop", "Pane Signals: Quiet"]),
        ("new", &["agent.start", "tab.create", "workspace.create"]),
        ("undo", &["edit.undo", "closed.reopen_last", "closed.list"]),
        ("zoom", &["pane.zoom_toggle"]),
        (
            "record",
            &["capture.toggle", "capture.start", "capture.stop"],
        ),
        (
            "workspace",
            &[
                "workspace.defaults",
                "workspace.defaults#Workspace Colour…",
                "workspace.close",
            ],
        ),
        (
            "tab",
            &[
                "Tabs: In the Sidebar",
                "Tabs: In the Title Bar",
                "Sidebar: Tabs Only",
            ],
        ),
    ];
    for &(query, expected) in cases {
        app.query = query.into();
        app.refilter_now();
        let rows = app.filtered.iter().take_while(|row| row["more"] != true);
        let first: Vec<_> = rows.clone().take(3).map(palette_rows::key_of).collect();
        assert_eq!(first, expected, "first rows for {query:?}");
        // The undo recovery commands lead, then literal titles still precede other results.
        let prioritized = if query == "undo" { expected.len() } else { 0 };
        assert!(
            rows.clone()
                .skip(prioritized)
                .map(|row| crate::app::palette::title_rank(row, query) >= 3)
                .is_sorted(),
            "title matches buried for {query:?}"
        );
        let release_leader = match query {
            "quit" => "Pane Signals: Quiet", // Scattered letters used to hide the actual quit row.
            "undo" => "pane.reopen",         // Undo is now a command of its own.
            "record" => "Keyboard Shortcuts…", // Record Pane and the recording commands lead.
            _ => continue,
        };
        assert!(
            rows.skip(1)
                .any(|row| palette_rows::key_of(row) == release_leader),
            "v1.0.0 leader for {query:?} is still listed below the title matches"
        );
    }
    // The old name still finds the renamed command, through its search words.
    app.query = "connect agent status".into();
    app.refilter_now();
    assert!(
        app.filtered
            .iter()
            .any(|row| palette_rows::key_of(row) == "hooks.install"),
        "the old words still find it"
    );
}
