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
        let color = menu
            .actions
            .iter()
            .position(|action| *action == super::super::panels::SidebarMenuAction::CustomColor);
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
        (
            "Sidebar: Workspaces and Tabs",
            "ui.sidebar_mode",
            "workspaces",
        ),
        ("Tabs: In the Title Bar", "ui.tabs", "titlebar"),
        ("Appearance: Dark", "ui.appearance", "dark"),
        ("Palette: Aurora", "ui.dark_palette", "aurora"),
        ("Terminal Colours: Match the App Theme", "term.theme", "app"),
        (
            "Pane Headers: Folder and Program",
            "ui.pane_header",
            "detailed",
        ),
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

fn sidebar_app() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1200, 720);
    app.setup_layout();
    app.refresh_layout();
    app
}

fn setting(app: &App, key: &str) -> Value {
    app.call("settings.get", json!({"key": key}))["value"].clone()
}

#[test]
fn the_sidebar_command_switches_full_and_compact_and_never_hides_it() {
    let mut app = sidebar_app();
    assert_eq!(setting(&app, "ui.sidebar"), "expanded");
    app.run_command(crate::app::keys::Command::CompactSidebar);
    assert_eq!(setting(&app, "ui.sidebar"), "collapsed");
    assert!(app.panels.rail && app.panels.sidebar_on);
    app.run_command(crate::app::keys::Command::CompactSidebar);
    assert_eq!(setting(&app, "ui.sidebar"), "expanded");
    assert!(!app.panels.rail && app.panels.sidebar_on);
    // Hidden comes back in full.
    app.run_command(crate::app::keys::Command::ToggleSidebar);
    assert!(!app.panels.sidebar_on);
    app.run_command(crate::app::keys::Command::CompactSidebar);
    assert!(app.panels.sidebar_on && !app.panels.rail);
}

#[test]
fn tabs_in_the_title_bar_keep_the_sidebar_for_agents_and_processes() {
    let mut app = sidebar_app();
    app.call("settings.set", json!({"key":"ui.tabs","value":"titlebar"}));
    app.read_panel_settings();
    assert!(app.panels.tabs_titlebar);
    assert!(app.panels.sidebar_on, "the sidebar stays");
    let rect = app.geometry().left_panel.expect("a sidebar");
    let layout = app.panels.sidebar_view(rect);
    assert_eq!(
        layout.agents.section,
        [rect[0], rect[1], rect[2], rect[3] - 44.0],
        "the section is the whole sidebar above the host chip"
    );
    assert!(layout.host[2] > 0.0, "the chip shows in this mode too");
    // Hidden still hides it.
    app.call("settings.set", json!({"key":"ui.sidebar","value":"hidden"}));
    app.read_panel_settings();
    assert!(app.geometry().left_panel.is_none());
    // And the compact rail keeps the section too.
    app.call(
        "settings.set",
        json!({"key":"ui.sidebar","value":"collapsed"}),
    );
    app.call("settings.set", json!({"key":"ui.tabs","value":"sidebar"}));
    app.read_panel_settings();
    let rect = app.geometry().left_panel.expect("the rail");
    assert!(app.panels.sidebar_view(rect).agents.rail);
}

fn menu_actions(app: &App) -> Vec<crate::app::panels::SidebarMenuAction> {
    app.panels.workspace_menu.as_ref().unwrap().actions.clone()
}

#[test]
fn right_click_targets_have_their_own_menus() {
    use crate::app::panels::SidebarMenuAction::*;
    let mut app = sidebar_app();
    // Empty sidebar space.
    let rect = app.geometry().left_panel.unwrap();
    let layout = app.panels.sidebar_view(rect);
    let y = layout
        .rows
        .last()
        .map_or(rect[1] + 200.0, |(r, _)| r[1] + r[3] + 30.0);
    app.pointer = (f64::from(rect[0] + 100.0), f64::from(y));
    app.open_workspace_row_menu();
    assert_eq!(
        menu_actions(&app),
        [NewTab, CollapseToRail, MoveTabsToTitleBar]
    );
    app.finish_workspace_menu(Some(1));
    assert!(app.panels.rail, "Collapse to Rail");
    app.pointer = (40.0, 300.0);
    app.open_workspace_row_menu();
    assert_eq!(
        menu_actions(&app),
        [NewTab, ExpandSidebar, MoveTabsToTitleBar]
    );
    app.finish_workspace_menu(Some(1));
    assert!(!app.panels.rail, "Expand Sidebar");
    // Move Tabs to Title Bar, then the tray's own menu moves them back.
    app.pointer = (f64::from(rect[0] + 100.0), f64::from(y));
    app.open_workspace_row_menu();
    app.finish_workspace_menu(Some(2));
    assert!(app.panels.tabs_titlebar);
    app.sync();
    let width = app.geometry().viewport[2];
    let tray = crate::app::chrome::Toolbar::new(&app, width)
        .tray()
        .expect("a tray");
    app.pointer = (f64::from(tray[0] + tray[2] - 2.0), f64::from(tray[1] + 2.0));
    app.open_workspace_row_menu();
    assert_eq!(menu_actions(&app), [MoveTabsToSidebar]);
    app.finish_workspace_menu(Some(0));
    assert!(!app.panels.tabs_titlebar);
    // The workspace button.
    let button = crate::app::chrome::Toolbar::new(&app, width)
        .workspace_button()
        .unwrap();
    app.pointer = (f64::from(button[0] + 3.0), f64::from(button[1] + 3.0));
    app.open_workspace_row_menu();
    assert_eq!(app.overlay, Overlay::WorkspaceMenu);
    assert!(menu_actions(&app).contains(&RenameWorkspace));
    app.finish_workspace_menu(None);
}

#[test]
fn a_tab_menu_offers_to_move_the_tabs_and_the_workspace_menu_has_a_swatch_row() {
    use crate::app::panels::SidebarMenuAction::*;
    let mut app = sidebar_app();
    let tab = app.tab.clone();
    app.sidebar_menu_for_target(NavigationTarget::Tab(tab));
    assert_eq!(menu_actions(&app), [RenameTab, MoveTabsToTitleBar]);
    app.finish_workspace_menu(None);
    let workspace = app.workspace.clone();
    app.sidebar_menu_for_target(NavigationTarget::Workspace(workspace.clone()));
    let menu = app.panels.workspace_menu.as_ref().unwrap();
    assert!(menu.caption.is_some(), "the caption names the workspace");
    let orb = menu.actions.iter().position(|a| *a == Color(3)).unwrap();
    app.finish_workspace_menu(Some(orb));
    app.refresh_layout();
    let color = app.last_layout["model"]["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == workspace)
        .unwrap()["color"]
        .clone();
    let expected =
        crate::app::panels::color_hex(crate::app::panels::swatch_color(3, app.chrome_colors()));
    assert_eq!(color, expected);
    // The workspace's own colour is the ringed orb the next time.
    app.sidebar_menu_for_target(NavigationTarget::Workspace(workspace));
    assert_eq!(
        app.panels.workspace_menu.as_ref().unwrap().current_color,
        Some(3)
    );
    let menu = app.panels.workspace_menu.as_ref().unwrap();
    let selected = menu
        .actions
        .iter()
        .position(|a| *a == Color(3))
        .expect("the current colour swatch");
    let mut scene = crate::app::gpu::UiScene::default();
    crate::app::panels::draw_workspace_menu(
        &mut scene,
        menu,
        1200.0,
        720.0,
        selected,
        app.chrome_colors(),
    );
    let swatches: Vec<_> = scene
        .shapes()
        .into_iter()
        .filter(|s| s.radial.is_some())
        .collect();
    assert!(
        swatches.iter().all(|s| (s.rect[2] - 18.0).abs() < 0.01),
        "colour-menu swatches draw at 18 pt"
    );
    let rings: Vec<_> = scene
        .shapes()
        .into_iter()
        .filter(|s| {
            s.radial.is_none()
                && s.fill[3] == 0
                && (s.rect[2] - s.rect[3]).abs() < 0.01
                && (s.rect[2] - 24.0).abs() < 0.01
        })
        .collect();
    assert!(
        !rings.is_empty(),
        "the current-colour ring is 24 pt around the 18 pt swatch"
    );
    let selected_rings: Vec<_> = scene
        .shapes()
        .into_iter()
        .filter(|s| {
            s.radial.is_none()
                && s.fill[3] == 0
                && (s.rect[2] - s.rect[3]).abs() < 0.01
                && (s.rect[2] - 28.0).abs() < 0.01
        })
        .collect();
    assert!(
        !selected_rings.is_empty(),
        "the selected ring is 28 pt around the 18 pt swatch"
    );
}

#[test]
fn a_double_click_renames_a_tab_in_place_from_the_mouse_and_the_keyboard() {
    let mut app = sidebar_app();
    let tab = app.tab.clone();
    let rect = app.geometry().left_panel.unwrap();
    let layout = app.panels.sidebar_view(rect);
    let (row, _) = layout.rows[0];
    app.pointer = (f64::from(row[0] + 90.0), f64::from(row[1] + 10.0));
    app.last_name_click = None;
    assert!(app.panel_click_at_pointer());
    assert!(app.inline_rename.is_none());
    assert!(app.panel_click_at_pointer());
    assert_eq!(app.inline_rename, Some(NavigationTarget::Tab(tab.clone())));
    assert!(app.renaming_sidebar_item());
    let field = app
        .inline_rename_rect()
        .expect("the field is where the name is");
    assert!(field[1] >= row[1] && field[1] + field[3] <= row[1] + row[3] + 1.0);
    // Typing replaces the selected name; Enter keeps it.
    app.workspace_rename_text("Deploy");
    app.workspace_rename_key(&WinitKey::Named(NamedKey::Enter));
    assert!(!app.renaming_sidebar_item() && app.inline_rename.is_none());
    app.refresh_layout();
    let name = app.last_layout["model"]["workspaces"][0]["tabs"][0]["name"].clone();
    assert_eq!(name, "Deploy");
    // Escape cancels.
    app.rename_tab_at(&tab);
    assert!(app.inline_rename_rect().is_some());
    app.workspace_rename_text("Nope");
    app.workspace_rename_key(&WinitKey::Named(NamedKey::Escape));
    app.refresh_layout();
    assert_eq!(
        app.last_layout["model"]["workspaces"][0]["tabs"][0]["name"],
        "Deploy"
    );
    // A click away keeps the edit; an empty one is dropped.
    app.rename_tab_at(&tab);
    app.workspace_rename_text("Logs");
    app.pointer = (600.0, 400.0);
    app.left_press();
    assert!(!app.renaming_sidebar_item());
    app.refresh_layout();
    assert_eq!(
        app.last_layout["model"]["workspaces"][0]["tabs"][0]["name"],
        "Logs"
    );
}

#[test]
fn the_agents_section_keeps_its_fold_and_height_in_settings() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1200, 720);
    app.setup_layout();
    let get = |app: &App, key: &str| app.call("settings.get", json!({"key": key}))["value"].clone();
    assert_eq!(get(&app, "ui.agents_collapsed"), false);
    app.toggle_agents_section();
    assert_eq!(get(&app, "ui.agents_collapsed"), true);
    // A fresh read (a restart reads the same settings) finds it folded.
    app.panels.agents_collapsed = false;
    app.read_panel_settings();
    assert!(app.panels.agents_collapsed);
    // A height the person dragged to is saved when the drag ends and read back.
    app.panels.agents_drag = Some((0.0, 0.0));
    app.panels.agents_height = 300.4;
    app.end_agents_drag();
    assert_eq!(get(&app, "ui.agents_height"), 300);
    app.panels.agents_height = 0.0;
    app.read_panel_settings();
    assert_eq!(app.panels.agents_height, 300.0);
}

#[test]
fn a_panel_asked_for_in_a_narrow_window_opens_and_the_other_gives_way() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (595, 700);
    app.scale = 1.0;
    app.setup_layout();
    app.set_panel("sidebar", true, false);
    assert!(app.panel_plan().left > 0.0, "the sidebar opens at 595 pt");
    app.set_panel("files", true, false);
    let plan = app.panel_plan();
    assert!(
        plan.right > 0.0 && plan.left == 0.0,
        "the last asked wins: {plan:?}"
    );
    assert!(app.panels.sidebar_on, "the setting is kept");
    // Asking for the sidebar again brings it back and the right panel yields.
    app.toggle_panel("sidebar");
    let plan = app.panel_plan();
    assert!(plan.left > 0.0 && plan.right == 0.0, "{plan:?}");
    assert!(app.panels.right_shown(), "the right panel setting is kept");
    // Wider windows keep both.
    app.viewport_size = (1200, 700);
    let plan = app.panel_plan();
    assert!(
        plan.left > 0.0 && plan.right > 0.0 && !plan.rail,
        "{plan:?}"
    );
}

#[test]
fn show_changes_on_an_agent_row_lists_its_repositories_and_escape_goes_back() {
    use crate::app::panels::{AgentNode, SidebarMenuAction::ShowAgentChanges};
    let mut app = sidebar_app();
    app.panels.activity.agents.push(AgentNode {
        name: "fixer".into(),
        title: "Fixer".into(),
        named: true,
        kind: None,
        depth: 0,
        message: None,
        dot: crate::app::agent_ui::Dot::Working,
        parent: None,
        place: None,
        subagents: vec![],
        unseen: false,
    });
    app.panels.activity.tree = vec![0];
    let rect = app.geometry().left_panel.unwrap();
    let layout = app.panels.sidebar_view(rect);
    let (row, _) = layout.agents.rows[0];
    app.pointer = (f64::from(row[0] + 20.0), f64::from(row[1] + 10.0));
    app.open_workspace_row_menu();
    assert_eq!(menu_actions(&app), [ShowAgentChanges]);
    app.finish_workspace_menu(Some(0));
    assert!(
        app.panels.agent_changes.is_some(),
        "the agent's view opened"
    );
    // No agent by that name in Core: the view says the reading failed instead of guessing.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.panels.agent_changes.as_ref().unwrap().loaded && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        app.refresh_panels();
    }
    assert!(app.panels.agent_changes.as_ref().unwrap().error.is_some());
    // Escape returns to the focused pane's own changes.
    app.panels.focus = Some(PanelFocus::Right);
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Escape)));
    assert!(app.panels.agent_changes.is_none());
}

#[test]
fn view_activity_from_the_sidebar_opens_and_focuses_the_right_panel() {
    let mut app = sidebar_app();
    let pane = app.focused.clone();
    let sidebar = app.geometry().left_panel.unwrap();
    let link = app
        .panels
        .sidebar_view(sidebar)
        .agents
        .activity_link
        .unwrap();
    app.pointer = (f64::from(link[0] + 8.0), f64::from(link[1] + 8.0));
    assert!(app.panel_click_at_pointer());
    assert_eq!(app.panels.mode, RightMode::Activity);
    assert_eq!(app.panels.focus, Some(PanelFocus::Right));
    assert!(app.geometry().right_panel.is_some());
    assert_eq!(app.focused, pane);

    let tree = app.accessible_tree(&mut Default::default(), &[], &app.geometry());
    let (_, link) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("View activity"))
        .unwrap();
    assert!(link.supports_action(accesskit::Action::Click));
    assert!(!link.supports_action(accesskit::Action::ShowContextMenu));

    app.set_panel("activity", false, false);
    app.activate_accessible_navigation(NavigationTarget::ViewActivity);
    assert_eq!(app.panels.mode, RightMode::Activity);
    assert_eq!(app.panels.focus, Some(PanelFocus::Right));
}

#[test]
fn activity_refresh_preserves_wheel_scroll_and_keyboard_navigation_follows_selection() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    let processes: Vec<_> = (0..120)
        .map(|id| json!({"id":id,"label":"worker"}))
        .collect();
    let state = json!({"rows": [], "activity":{"background":processes}});
    app.apply_panel_state(state.clone());
    let panel = app.geometry().right_panel.unwrap();
    let layout = right_layout(panel, RightMode::Activity, app.panels.list_len());
    app.pointer = (
        f64::from(layout.list[0] + 8.0),
        f64::from(layout.list[1] + 8.0),
    );
    assert!(app.panel_wheel(25));
    assert_eq!(app.panels.act_first, 25);
    assert_eq!(app.panels.act_sel, 0);
    app.apply_panel_state(state);
    assert_eq!(app.panels.act_first, 25);

    assert!(app.panel_key(&WinitKey::Named(NamedKey::End)));
    assert_eq!(app.panels.act_sel, 119);
    assert!(app.panels.act_first > 25);
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Home)));
    assert_eq!(app.panels.act_sel, 0);
    assert_eq!(app.panels.act_first, 0);
}

#[test]
fn activity_run_history_keeps_rows_on_error_and_clears_only_on_success() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, false);
    app.panels.activity.runs = super::super::panels::parse_runs(&json!({"items":[{
        "run_id":"run-kept","agent":"worker","state":"running","disposition":"live"
    }]}));
    app.apply_panel_state(
        json!({"rows":[],"_activity_ticket":0,"_activity_epoch":app.rt.restarts(),"_activity_runs":{"error":{
            "code":"unavailable","message":"retry"
        }}}),
    );
    assert_eq!(app.panels.activity.runs.len(), 1);
    assert!(app.panels.activity.runs_notice.is_some());

    app.apply_panel_state(
        json!({"rows":[],"_activity_ticket":0,"_activity_epoch":app.rt.restarts(),"_activity_runs":{"ok":{"items":[]}}}),
    );
    assert!(app.panels.activity.runs.is_empty());
    assert!(app.panels.activity.runs_notice.is_none());
    assert_eq!(app.panels.activity_runs_supported, Some(true));

    app.apply_panel_state(
        json!({"rows":[],"_activity_ticket":0,"_activity_epoch":app.rt.restarts(),"_activity_runs":{"error":{
            "code":"unknown_method","message":"missing"
        }}}),
    );
    assert_eq!(app.panels.activity_runs_supported, Some(false));
    assert!(
        app.panels
            .activity
            .runs_notice
            .as_deref()
            .unwrap()
            .contains("unavailable")
    );
    assert_eq!(app.panels.act_rows()[0].name, "Run history unavailable");
}

#[test]
fn an_accessible_activity_process_opens_its_pane_after_reordering() {
    let mut app = sidebar_app();
    let pane = app.focused.clone();
    let tab = app.tab.clone();
    app.new_tab();
    assert_ne!(app.focused, pane);
    app.set_panel("activity", true, false);
    let mut processes: Vec<_> = (0..120)
        .map(|id| {
            json!({
                "id": id, "label": format!("process-{id}"), "pane": pane, "tab": tab
            })
        })
        .collect();
    let mut ids = super::super::accessibility::AccessibilityIds::default();
    app.panels.activity =
        super::super::panels::parse_activity(&json!({"activity":{"background": processes}}));
    assert_eq!(app.panels.list_len(), 120);
    assert_eq!(app.panels.act_items().len(), 121);
    let tree = app.accessible_tree(&mut ids, &[], &app.geometry());
    let (id, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.label()
                .is_some_and(|label| label.starts_with("process-119,"))
        })
        .expect("last process is exposed");
    assert!(node.supports_action(accesskit::Action::Click));
    let id = *id;

    processes.reverse();
    app.panels.activity =
        super::super::panels::parse_activity(&json!({"activity":{"background": processes}}));
    let tree = app.accessible_tree(&mut ids, &[], &app.geometry());
    assert!(tree.nodes.iter().any(|(node_id, node)| {
        *node_id == id
            && node
                .label()
                .is_some_and(|label| label.starts_with("process-119,"))
    }));
    app.accessibility_ids = ids;
    assert!(app.activate_accessible_activity(id));
    assert_eq!(app.focused, pane);
}

#[test]
fn run_prune_uses_the_exact_preview_digest_only_after_a_second_confirmation() {
    let card = super::agent_changes::run_prune_confirmation("run-1", "sha256:preview", 2);
    assert_eq!(card.action, "run.prune");
    assert_eq!(card.params["digest"], "sha256:preview");
    assert_eq!(card.params["run_id"], "run-1");
    assert_eq!(card.label, "Prune");
    assert_eq!(card.confirm_value, None);
    assert_eq!(card.rich.as_ref().unwrap().typed, None);
}

#[test]
fn stale_run_detail_reply_cannot_replace_the_newly_selected_run() {
    let mut app = sidebar_app();
    app.panels.run_view_generation = 8;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-b".into(),
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 1,
        connection_epoch: app.rt.restarts(),
        run_id: "run-a".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 7,
        cursor: None,
        operation: super::RunIoOperation::Open { live: false },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"run":{"run_id":"run-a"}}),
    });
    assert_eq!(
        app.panels
            .run_evidence
            .as_ref()
            .map(|run| run.run_id.as_str()),
        Some("run-b")
    );
}

#[test]
fn run_update_refreshes_now_and_tasks_without_changing_view() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_view_generation = 4;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-live".into(),
        agent: "worker".into(),
        pane: Some("p-run".into()),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Tasks,
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 8,
        connection_epoch: app.rt.restarts(),
        run_id: "run-live".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 4,
        cursor: None,
        operation: super::RunIoOperation::Update,
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.panels.run_update_inflight = true;
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"run":{
            "run_id":"run-live","agent":"worker","disposition":"live",
            "pane":"p-run",
            "state":"working","source":"observed","turns":1,"tools":2,
            "task_count":1,"tasks":{"t9":{"status":"running","delivery":"pending","source":"hook"}}
        },"agent":null,"requests":{"items":[
            {"id":"req-for-run","status":"pending","return_pane":"p-run","title":"Approve write","kind":"permission"},
            {"id":"req-other","status":"pending","return_pane":"p-other","title":"Other","kind":"permission"}
        ]}}),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.view, crate::app::panels::RunView::Tasks);
    assert_eq!(run.run_state, "working");
    assert_eq!(run.turns, Some(1));
    assert_eq!(run.tasks.len(), 1);
    assert_eq!(run.tasks[0].id, "t9");
    assert_eq!(run.tasks[0].status, "running");
    assert_eq!(run.approvals.len(), 1);
    assert_eq!(run.approvals[0].id, "req-for-run");
}

#[test]
fn run_updated_events_share_the_snapshot_and_live_apply_path_and_retry_at_ticket_cap() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-live".into(),
        disposition: "live".into(),
        ..Default::default()
    });
    app.panels.run_io_tickets.extend([1, 2, 3, 4]);

    // Snapshot captures use the same apply_events path as the live window. A full ticket
    // queue records one follow-up instead of dropping the opaque invalidation.
    app.apply_events(json!([{
        "seq": 1,
        "kind": "run.updated",
        "data": {"run_id":"run-live"}
    }]));
    assert_eq!(app.panels.run_update_pending.as_deref(), Some("run-live"));
    app.apply_events(json!([{
        "seq": 2,
        "kind": "run.updated",
        "data": {"run_id":"run-live"}
    }]));
    assert_eq!(app.panels.run_update_pending.as_deref(), Some("run-live"));

    // A missed event batch invalidates the currently visible live detail as well.
    app.panels.run_update_pending = None;
    app.apply_events(json!([{"kind":"events.gap"}]));
    assert_eq!(app.panels.run_update_pending.as_deref(), Some("run-live"));

    app.panels.run_update_pending = None;
    app.set_panel("activity", true, true);
    app.apply_events(json!([{
        "seq": 3,
        "kind": "run.updated",
        "data": {"run_id":"run-live"}
    }]));
    assert!(app.panels.run_update_pending.is_none());
}

#[test]
fn run_reply_view_keeps_only_exact_run_untrusted_reply_and_matching_prompt_generation() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-reply".into(),
        disposition: "closed".into(),
        view: crate::app::panels::RunView::Reply,
        prompt_excerpts: vec![(8, "previous prompt".into()), (9, "matching prompt".into())],
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 41,
        connection_epoch: app.rt.restarts(),
        run_id: "run-reply".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: app.panels.run_view_generation,
        cursor: None,
        operation: super::RunIoOperation::Reply,
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({
            "run_id":"run-reply", "generation":9, "text":"A safe reply\nsecond line",
            "source":"protocol", "untrusted":true, "availability":"complete",
            "provenance":"retained"
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.reply_generation, Some(9));
    assert_eq!(run.reply_availability, "complete");
    assert_eq!(run.reply_text.as_deref(), Some("A safe reply\nsecond line"));
    assert_eq!(run.reply_source.as_deref(), Some("protocol"));

    let bad_ticket = super::RunIoTicket {
        id: 42,
        connection_epoch: app.rt.restarts(),
        run_id: "run-reply".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: app.panels.run_view_generation,
        cursor: None,
        operation: super::RunIoOperation::Reply,
    };
    app.panels.run_io_tickets.insert(bad_ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket: bad_ticket,
        result: json!({
            "run_id":"other-run", "generation":9, "text":"wrong run",
            "source":"protocol", "untrusted":true, "availability":"complete",
            "provenance":"retained"
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert!(run.reply_text.is_none());
    assert_eq!(
        run.reply_error.as_deref(),
        Some("Core returned an unbound reply")
    );
}

#[test]
fn live_timeline_refresh_follows_only_the_live_edge_and_marks_older_views() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-timeline".into(),
        disposition: "live".into(),
        view: crate::app::panels::RunView::Timeline,
        timeline: vec!["#1 · task · hook".into()],
        timeline_next: 1,
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 50,
        connection_epoch: app.rt.restarts(),
        run_id: "run-timeline".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: app.panels.run_view_generation,
        cursor: Some(1),
        operation: super::RunIoOperation::Timeline { after: 1 },
    };
    app.panels.run_evidence.as_mut().unwrap().timeline_inflight = Some(1);
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"items":[{"seq":2,"kind":"task","source":"hook","data":{"status":"done"}}],"next":2,"more":false}),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(run.timeline.len(), 2);
    assert_eq!(run.timeline_next, 2);
    assert_eq!(run.timeline_inflight, None);
    assert!(!run.timeline_new_activity);

    app.panels.first = 0;
    app.panels.selected = 0;
    let run = app.panels.run_evidence.as_mut().unwrap();
    run.timeline_more = true;
    run.timeline_new_activity = true;
    run.timeline_inflight = Some(2);
    let ticket = super::RunIoTicket {
        id: 51,
        connection_epoch: app.rt.restarts(),
        run_id: "run-timeline".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: app.panels.run_view_generation,
        cursor: Some(2),
        operation: super::RunIoOperation::Timeline { after: 2 },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"items":[{"seq":3,"kind":"task","source":"hook","data":{"status":"running"}}],"next":3,"more":true}),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(app.panels.first, 0);
    assert_eq!(app.panels.selected, 0);
    assert!(run.timeline_new_activity);
}

#[test]
fn focusing_an_agent_clears_run_detail_and_drops_queued_reply() {
    let mut app = sidebar_app();
    app.panels.run_view_generation = 9;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-a".into(),
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 4,
        connection_epoch: app.rt.restarts(),
        run_id: "run-a".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 9,
        cursor: None,
        operation: super::RunIoOperation::Open { live: false },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.after_action("agent.focus", &json!({"focused":true}));
    assert!(app.panels.run_evidence.is_none());
    assert!(app.panels.run_io_tickets.is_empty());
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"run":{"run_id":"run-a"}}),
    });
    assert!(app.panels.run_evidence.is_none());
}

#[test]
fn activity_run_pages_keep_selection_and_resolve_lineage_across_pages() {
    let mut app = sidebar_app();
    app.set_panel("activity", true, true);
    app.panels.activity.runs = (0..20)
        .map(|index| crate::app::panels::RunItem {
            run_id: format!("run-{index:02}"),
            started_ms: 100 - index as u64,
            agent: "worker".into(),
            state: crate::app::panels::RunState::Running,
            disposition: "live".into(),
            source: "observed".into(),
            activity: String::new(),
            pinned: false,
            needs_attention: false,
            root_run_id: Some("run-root".into()),
            parent_run_id: if index == 0 {
                Some("run-not-loaded".into())
            } else {
                None
            },
            depth: 0,
        })
        .collect();
    let cursor = json!({"started_ms":1,"run_id":"run-19"});
    let as_of = json!({"started_ms":100,"run_id":"run-19"});
    app.panels.activity.runs_cursor = Some(cursor.clone());
    app.panels.activity.runs_as_of = Some(as_of.clone());
    app.panels.activity.runs_more = true;
    app.panels.activity_runs_ticket = 7;
    app.panels.act_sel = 19;
    let reply = super::ActivityRunsReply {
        ticket: 7,
        connection_epoch: app.rt.restarts(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        cursor: Some(cursor),
        as_of: Some(as_of.clone()),
        result: json!({
            "items":(20..25).map(|index| json!({
                "run_id":format!("run-{index:02}"),"agent":"worker","state":"running",
                "disposition":"live","source":"observed","root_run_id":"run-root",
                "parent_run_id":"run-19"
            })).collect::<Vec<_>>(),
            "cursor":null,"as_of":as_of,"more":false
        }),
    };
    let mut stale = reply.clone();
    stale.connection_epoch = stale.connection_epoch.wrapping_add(1);
    app.activity_runs_finished(stale);
    assert_eq!(
        app.panels.activity.runs.len(),
        20,
        "late page from an old connection is dropped"
    );
    app.activity_runs_finished(reply);
    assert_eq!(app.panels.activity.runs.len(), 25);
    let parent = app
        .panels
        .activity
        .runs
        .iter()
        .position(|run| run.run_id == "run-19")
        .unwrap();
    let child = app
        .panels
        .activity
        .runs
        .iter()
        .position(|run| run.run_id == "run-20")
        .unwrap();
    assert!(parent < child, "known parent precedes its later-page child");
    assert_eq!(app.panels.activity.runs[child].depth, 1);
    assert_eq!(
        app.panels
            .activity
            .runs
            .iter()
            .find(|run| run.run_id == "run-00")
            .unwrap()
            .depth,
        0,
        "missing parent stays explicit and unindented"
    );
    assert_eq!(
        app.panels.act_rows()[app.panels.act_sel].run_id.as_deref(),
        Some("run-19")
    );
    assert!(!app.panels.activity.runs_more);
}

#[test]
fn run_tasks_open_exact_metadata_and_never_show_the_task_prompt() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_view_generation = 12;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-task-parent".into(),
        view: crate::app::panels::RunView::Tasks,
        tasks: vec![crate::app::panels::RunTask {
            id: "task-42".into(),
            status: "running".into(),
            delivery: "sent".into(),
            source: "hook".into(),
            child_run_id: Some("run-task-child".into()),
            detail: None,
        }],
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 5,
        connection_epoch: app.rt.restarts(),
        run_id: "run-task-parent".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 12,
        cursor: None,
        operation: super::RunIoOperation::Task {
            task_id: "task-42".into(),
        },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({
            "id":"task-42","title":"Review parser","stage":"doing",
            "blocked":false,"work":"workspace","prompt":"private prompt must stay hidden"
        }),
    });
    let task = &app.panels.run_evidence.as_ref().unwrap().tasks[0];
    assert_eq!(task.id, "task-42");
    assert!(task.detail.as_deref().unwrap().contains("Review parser"));
    assert!(!task.detail.as_deref().unwrap().contains("private prompt"));
    assert!(
        super::super::panels::accessible_panels(&app.panels, true, &mut app.accessibility_ids)[0]
            .label
            .contains("Tasks and pending approvals")
    );
}

#[test]
fn run_approval_opens_only_the_matching_pending_pane_request() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_view_generation = 13;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-approval".into(),
        agent: "worker".into(),
        disposition: "live".into(),
        pane: Some("pane-1".into()),
        view: crate::app::panels::RunView::Tasks,
        approvals: vec![crate::app::panels::RunApproval {
            id: "request-1".into(),
            title: "Allow file write".into(),
            kind: "permission".into(),
        }],
        ..Default::default()
    });
    let ticket = super::RunIoTicket {
        id: 6,
        connection_epoch: app.rt.restarts(),
        run_id: "run-approval".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 13,
        cursor: None,
        operation: super::RunIoOperation::Approval {
            request_id: "request-1".into(),
        },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({"items":[
            {"id":"request-elsewhere","status":"pending","return_pane":"pane-2"},
            {"id":"request-1","status":"pending","return_pane":"pane-1","title":"Allow file write"}
        ]}),
    });
    assert_eq!(app.pending_requests[0]["id"], "request-1");
    assert_eq!(app.pending_requests[0]["return_pane"], "pane-1");

    app.pending_requests.clear();
    app.pending_total = 0;
    app.panels.run_evidence.as_mut().unwrap().disposition = "closed".into();
    let stale_ticket = super::RunIoTicket {
        id: 8,
        connection_epoch: app.rt.restarts(),
        run_id: "run-approval".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 13,
        cursor: None,
        operation: super::RunIoOperation::Approval {
            request_id: "request-1".into(),
        },
    };
    app.panels.run_io_tickets.insert(stale_ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket: stale_ticket.clone(),
        result: json!({"items":[
            {"id":"request-1","status":"pending","return_pane":"pane-1"}
        ]}),
    });
    assert!(
        app.pending_requests.is_empty(),
        "closed-run pane reuse is inert"
    );
}

#[test]
fn run_tasks_show_newest_numeric_ids_and_keep_selection_by_id() {
    let mut app = sidebar_app();
    app.set_panel("changes", true, true);
    app.panels.run_view_generation = 14;
    app.panels.selected = 1;
    app.panels.run_evidence = Some(crate::app::panels::RunEvidence {
        run_id: "run-task-order".into(),
        view: crate::app::panels::RunView::Tasks,
        tasks: vec![
            crate::app::panels::RunTask {
                id: "t8".into(),
                status: "done".into(),
                ..Default::default()
            },
            crate::app::panels::RunTask {
                id: "t7".into(),
                status: "running".into(),
                ..Default::default()
            },
            crate::app::panels::RunTask {
                id: "t6".into(),
                status: "open".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let tasks = (1..=12)
        .map(|number| {
            (
                format!("t{number}"),
                json!({"status":if number == 8 || number == 2 { "running" } else { "done" },"delivery":"sent","source":"hook"}),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let ticket = super::RunIoTicket {
        id: 7,
        connection_epoch: app.rt.restarts(),
        run_id: "run-task-order".into(),
        checkout: String::new(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
        activity_view: false,
        view_generation: 14,
        cursor: None,
        operation: super::RunIoOperation::Open { live: false },
    };
    app.panels.run_io_tickets.insert(ticket.id);
    app.run_io_finished(super::RunIoReply {
        ticket,
        result: json!({
            "run":{"run_id":"run-task-order","agent":"worker","pane":"old-pane","driver":"fixture-driver","state":"idle","state_since_ms":123,"stalled":true,"disposition":"closed","source":"observed","tasks":tasks,"worktrees":[{"path":"/fixture/worktree","link_kind":"managed","files":[{"path":"src/ledger.rs"}]}],"repos":["/fixture/repo"],"home":{"path":"/fixture/home"}},
            "timeline":{"items":[],"next":0,"more":false},
            "requests":{"items":[{"id":"stale-request","status":"pending","return_pane":"old-pane"}]}
        }),
    });
    let run = app.panels.run_evidence.as_ref().unwrap();
    assert_eq!(
        run.tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        ["t12", "t11", "t10", "t9", "t8", "t7", "t6", "t5", "t2"]
    );
    assert!(run.tasks_truncated);
    assert_eq!(run.unresolved_tasks_included, 1);
    assert_eq!(run.unresolved_tasks_omitted, 0);
    assert_eq!(run.task_count, Some(12));
    assert_eq!(run.driver.as_deref(), Some("fixture-driver"));
    assert_eq!(run.state_since_ms, Some(123));
    assert_eq!(run.stalled, Some(true));
    assert_eq!(run.known_files, ["src/ledger.rs"]);
    assert_eq!(run.repo_count, Some(1));
    assert_eq!(run.home_path.as_deref(), Some("/fixture/home"));
    assert!(
        run.approvals.is_empty(),
        "a reused pane cannot attach a closed-run request"
    );
    assert_eq!(
        run.tasks
            .iter()
            .find(|task| task.id == "t8")
            .unwrap()
            .status,
        "running"
    );
    assert_eq!(
        app.panels.selected, 5,
        "selection follows t7 after numeric reorder"
    );
}
