use super::*;
use seyal_core::runtime::Runtime;
use std::process::Command;

fn repo(tag: &str) -> std::path::PathBuf {
    let dir = std::fs::canonicalize(crate::test_support::root())
        .unwrap()
        .join(format!("seyal-panel-ui-{tag}-{}", std::process::id()));
    let _ = crate::test_support::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q", "-b", "work"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    dir
}

fn app_in(dir: &std::path::Path) -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1280, 760);
    app.cell = (8.0, 16.0);
    app.setup_layout();
    let pane = app.focused.clone();
    let script = format!("cd {} && sleep 30", dir.display());
    app.rt
        .call(
            "pane.restore",
            json!({"pane":pane,"argv":["/bin/sh","-c",script],"cols":80,"rows":24}),
        )
        .unwrap();
    app.call("files.roots", json!({"set":[dir]}));
    app.refresh_layout();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app
        .panels
        .focused_row()
        .and_then(|r| r.branch.as_ref())
        .is_none()
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(50));
        app.refresh_panels();
    }
    app
}

#[test]
fn panels_shrink_the_grid_show_changes_and_browse_without_running_anything() {
    let dir = repo("grid");
    let mut app = app_in(&dir);
    // The panel is closed by default; this walk-through is about `auto`.
    app.call(
        "settings.set",
        json!({"key":"ui.right_panel","value":"auto"}),
    );
    app.read_panel_settings();
    let row = app
        .panels
        .focused_row()
        .expect("a focused pane row")
        .clone();
    assert_eq!(row.branch.as_deref(), Some("work"));
    assert_eq!(row.folder, dir.file_name().unwrap().to_string_lossy());

    // The sidebar is on by default and gives the grid less room; hiding it gives it back.
    let with_sidebar = app.geometry().workspace;
    assert!(app.geometry().left_panel.is_some() && with_sidebar[0] > 100.0);
    app.toggle_panel("right");
    app.panels.focus = None;
    assert!(app.geometry().right_panel.is_none());
    let sidebar_only = app.geometry().workspace;
    assert!(
        sidebar_only[2] > with_sidebar[2],
        "closing the right panel gives its room back"
    );
    app.set_panel("right", true, false);
    app.toggle_panel("sidebar");
    assert!(app.geometry().left_panel.is_none());
    assert_eq!(app.geometry().workspace[0], app.window_inset());
    assert_eq!(
        app.panels.focus, None,
        "closing a panel leaves the keyboard alone"
    );
    app.toggle_panel("sidebar");
    assert_eq!(app.panels.focus, Some(PanelFocus::Sidebar));
    app.panels.focus = None;

    // The repository has a change, so the right panel shows by itself (auto).
    app.panels.changes_at = None;
    app.refresh_panels();
    assert_eq!(app.panels.changes.files.len(), 1);
    assert_eq!(app.panels.changes.files[0].status, 'M');
    assert!(app.panels.right_shown() && app.geometry().right_panel.is_some());
    assert_eq!(app.geometry().workspace[2], with_sidebar[2]);
    app.toggle_panel("right");
    assert!(app.geometry().right_panel.is_none(), "the command hides it");

    // Enter on a changed file opens its diff in a new pane.
    let panes = |app: &App| app.last_layout["model"]["panes"].as_array().unwrap().len();
    let before = panes(&app);
    app.set_panel("changes", true, true);
    app.panel_key(&WinitKey::Named(NamedKey::Enter));
    assert_eq!(panes(&app), before + 1, "the diff pane");

    // The explorer lists the folder; Enter on a file types its name and does not run it.
    app.action("pane.focus", json!({"pane":row.pane}));
    app.set_panel("files", true, true);
    assert_eq!(app.panels.files.dir, dir.to_string_lossy());
    assert!(app.panels.files.entries.iter().any(|e| e.name == "a.txt"));
    assert!(app.panels.files.entries.iter().all(|e| e.name != ".git"));
    let at = app
        .panels
        .files
        .entries
        .iter()
        .position(|e| e.name == "a.txt")
        .unwrap();
    app.panels.files.selected = at + usize::from(app.panels.files.has_parent());
    app.panel_key(&WinitKey::Named(NamedKey::Enter));
    assert_eq!(
        app.panels.focus, None,
        "the terminal has the keyboard again"
    );
    let session = app.active_session().unwrap().to_owned();
    let deadline = Instant::now() + Duration::from_secs(5);
    let typed = loop {
        let seen = app
            .rt
            .screen(&session)
            .is_some_and(|(screen, _)| super::super::screen_contains(&screen, "a.txt"));
        if seen || Instant::now() > deadline {
            break seen;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(typed, "the file name was typed into the terminal");
    let _ = crate::test_support::remove_own(dir);
}

#[test]
fn panes_cwd_and_git_root_are_authorized_by_default_other_folders_can_be_allowed() {
    let dir = repo("auth");
    let mut app = app_in(&dir);

    // Open files panel; the pane's cwd should be authorized automatically
    app.panels.files.origin.clear();
    app.set_panel("files", true, true);
    assert!(
        !app.panels.files.denied,
        "pane's cwd should be authorized by default"
    );
    assert!(app.panels.files.entries.iter().any(|e| e.name == "a.txt"));

    // Navigate to a folder that's not authorized (outside pane cwd and git root)
    let unauthorized = dir.with_file_name(format!("seyal-panel-ui-other-{}", std::process::id()));
    std::fs::create_dir_all(&unauthorized).unwrap();
    std::fs::write(unauthorized.join("other.txt"), "").unwrap();

    // Clear roots to test the allow flow
    app.call("files.roots", json!({"set":[]}));
    app.panels
        .files
        .origin
        .clone_from(&unauthorized.to_string_lossy().to_string());
    app.load_files(unauthorized.to_string_lossy().to_string());
    assert!(app.panels.files.denied && app.panels.files.entries.is_empty());

    // Press Enter to allow
    app.panel_key(&WinitKey::Named(NamedKey::Enter));
    assert!(
        !app.panels.files.denied,
        "folder should be allowed after pressing Enter"
    );
    assert!(
        app.panels
            .files
            .entries
            .iter()
            .any(|e| e.name == "other.txt")
    );

    let _ = crate::test_support::remove_own(dir);
    let _ = crate::test_support::remove_own(&unauthorized);
}

#[test]
fn workspace_color_menu_updates_the_selected_workspace_and_resets_it() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1200, 720);
    app.setup_layout();
    let original = app.workspace.clone();
    let created = app.call("workspace.create", json!({"name":"Other"}));
    let other = created["workspace"].as_str().unwrap().to_owned();
    app.refresh_layout();
    for (input, expected) in [("#954d9c", Some("#954d9c")), ("", None)] {
        app.sidebar_menu_for_target(NavigationTarget::Workspace(other.clone()));
        let menu = app.panels.workspace_menu.as_ref().unwrap();
        let color = menu.actions.iter().position(|action| {
            *action == super::super::panels::SidebarMenuAction::ChangeWorkspaceColor
        });
        app.finish_workspace_menu(color);
        assert!(app.editing_workspace_color());
        app.query = "#+12345".to_owned();
        app.finish_workspace_rename(true);
        assert!(
            app.editing_workspace_color(),
            "invalid input keeps the editor open"
        );
        app.query = input.to_owned();
        app.finish_workspace_rename(true);
        app.refresh_layout();
        let model = &app.last_layout["model"];
        let workspace = model["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|workspace| workspace["id"] == other)
            .unwrap();
        assert_eq!(workspace["color"].as_str(), expected);
        assert_eq!(app.workspace, original);
    }
}

#[test]
fn appearance_commands_filter_and_apply_their_typed_settings() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1200, 720);
    app.reset_palette_items();

    let live_presets = appearance_palette_entries(true, true).collect::<Vec<_>>();
    for (label, key, value) in [
        ("Sidebar: Tabs Only", "ui.sidebar_mode", "tabs"),
        ("Sidebar: Tabs and Panes", "ui.sidebar_mode", "panes"),
        ("Tabs: In the Title Bar", "ui.tabs", "titlebar"),
        ("Appearance: Dark", "ui.appearance", "dark"),
        ("Palette: Aurora", "ui.dark_palette", "aurora"),
        ("Terminal Theme: Light", "term.theme", "light"),
        ("Pane Headers: Three Lines", "ui.pane_header", "detailed"),
    ] {
        let rows = app.preset_rows();
        let entry = rows.iter().find(|entry| entry["name"] == label).unwrap();
        assert!(super::super::palette::action_matches(entry, label));
        assert!(entry["run"]["params"].get("config").is_none());
        let live = live_presets
            .iter()
            .find(|preset| preset["name"] == label)
            .unwrap();
        assert_eq!(live["run"]["params"]["config"], true);
        app.open_palette_for(label);
        assert_eq!(app.call("settings.get", json!({"key":key}))["value"], value);
    }
}

#[test]
fn a_palette_preset_runs_when_its_visible_row_is_clicked() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1200, 720);
    app.setup_layout();
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.query = "Sidebar: Tabs Only".into();
    app.refilter_now();
    app.filtered
        .retain(|entry| entry["name"] == "Sidebar: Tabs Only");
    app.popover_transition = None;
    // The first row is wherever the palette puts it: find it by looking.
    let y = (0..720)
        .map(|y| y as f32)
        .find(|y| {
            super::super::popover::palette_hit(&app, 1200.0, 720.0, [600.0, *y])
                == Some(super::super::popover::PaletteHit::Row(0))
        })
        .expect("the preset row is on screen");
    app.pointer = (600.0, f64::from(y + 4.0));
    app.left_press();
    assert_eq!(
        app.call("settings.get", json!({"key":"ui.sidebar_mode"}))["value"],
        "tabs"
    );
    assert!(app.overlay == Overlay::None);
}

#[test]
fn sidebar_edge_drag_previews_width_and_saves_on_release() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1200, 720);
    app.setup_layout();
    let initial = app.panel_plan().left;
    let setting =
        |app: &App| app.call("settings.get", json!({"key":"ui.sidebar_width"}))["value"].clone();
    assert_eq!(setting(&app), 41);
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(initial - 1.0),
        160.0,
    ));
    app.left_press();
    assert!(app.sidebar_drag.is_some());

    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(initial + 49.0),
        160.0,
    ));
    assert_eq!(app.panel_plan().left, initial + 50.0);
    assert_eq!(setting(&app), 41);

    app.left_release();
    assert_eq!(setting(&app), 49);
    assert_eq!(app.panel_plan().left, sidebar_width(49.0));

    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(sidebar_width(49.0)),
        160.0,
    ));
    app.left_press();
    app.cursor_moved(winit::dpi::PhysicalPosition::new(350.0, 160.0));
    app.end_sidebar_drag(false);
    assert_eq!(setting(&app), 49);
    assert_eq!(app.panel_plan().left, sidebar_width(49.0));
}

fn drag_sidebar_edge(app: &mut App, from: f32, to: f32) {
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(from - 1.0),
        160.0,
    ));
    app.left_press();
    assert!(
        app.sidebar_drag.is_some(),
        "the edge at {from} -> {to} is draggable: {:?} {:?} rail {} pointer {:?}",
        app.panel_plan(),
        app.geometry().left_panel,
        app.panels.rail,
        app.logical_pointer()
    );
    app.cursor_moved(winit::dpi::PhysicalPosition::new(f64::from(to), 160.0));
}

#[test]
fn dragging_the_sidebar_narrower_than_the_snap_width_makes_it_the_rail_and_back() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1200, 720);
    app.setup_layout();
    let sidebar =
        |app: &App| app.call("settings.get", json!({"key":"ui.sidebar"}))["value"].clone();
    let initial = app.panel_plan().left;
    assert_eq!(sidebar(&app), "expanded");
    assert!(!app.panels.rail);

    // Past the snap width the preview is already the rail, and release keeps it.
    drag_sidebar_edge(&mut app, initial, 120.0);
    assert_eq!(app.panel_plan().left, RAIL_WIDTH);
    app.left_release();
    assert_eq!(sidebar(&app), "collapsed");
    assert!(app.panels.rail);
    assert_eq!(app.panel_plan().left, RAIL_WIDTH);
    assert_eq!(
        app.call("settings.get", json!({"key":"ui.sidebar_width"}))["value"],
        41,
        "the expanded width is remembered"
    );

    // Short of the snap width the rail stays.
    drag_sidebar_edge(&mut app, RAIL_WIDTH, 140.0);
    assert_eq!(app.panel_plan().left, RAIL_WIDTH);
    app.left_release();
    assert_eq!(sidebar(&app), "collapsed");

    // Dragging the rail's edge out past the snap width expands it to that width.
    drag_sidebar_edge(&mut app, RAIL_WIDTH, 300.0);
    assert!(app.panel_plan().left > 200.0);
    app.left_release();
    assert_eq!(sidebar(&app), "expanded");
    assert!(!app.panels.rail);
    assert_eq!(
        app.call("settings.get", json!({"key":"ui.sidebar_width"}))["value"],
        48
    );
}

#[test]
fn a_double_click_on_the_sidebar_edge_resets_its_width() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1200, 720);
    app.setup_layout();
    app.call("settings.set", json!({"key":"ui.sidebar_width","value":60}));
    app.read_panel_settings();
    let wide = app.panel_plan().left;
    assert_eq!(wide, sidebar_width(60.0));
    let edge = winit::dpi::PhysicalPosition::new(f64::from(wide - 1.0), 160.0);
    app.cursor_moved(edge);
    app.left_press();
    app.left_release();
    assert_eq!(app.panel_plan().left, wide, "one click changes nothing");
    app.left_press();
    app.left_release();
    assert_eq!(app.panel_plan().left, sidebar_width(41.0));
    assert_eq!(
        app.call("settings.get", json!({"key":"ui.sidebar_width"}))["value"],
        41
    );
}
