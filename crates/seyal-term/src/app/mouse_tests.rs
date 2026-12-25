//! Pointer policy through the handlers the window's mouse events call: real moves, presses,
//! drags and wheel turns in, observable layout, selection, overlay and screen state out.

use super::ui_tests::{screen_text_of, serve_for_window_tests, window_on};
use super::*;
use winit::dpi::PhysicalPosition;
use winit::event::{MouseScrollDelta, TouchPhase};
use winit::keyboard::ModifiersState;

macro_rules! mv {
    ($app:ident, $point:expr) => {{
        let point: Point = $point;
        move_to(&mut $app, point)
    }};
}

macro_rules! ck {
    ($app:ident, $point:expr) => {{
        let point: Point = $point;
        click_at(&mut $app, point)
    }};
}

fn move_to(app: &mut App, point: Point) {
    app.cursor_moved(PhysicalPosition::new(
        f64::from(point[0] * app.scale),
        f64::from(point[1] * app.scale),
    ));
}

fn press(app: &mut App) {
    app.left_press();
}

fn release(app: &mut App) {
    app.left_release();
}

fn click_at(app: &mut App, point: Point) {
    move_to(app, point);
    press(app);
    release(app);
}

fn window() -> App {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    // These tests click tabs in the bar, so they put the tabs there.
    app.call("settings.set", json!({"key":"ui.tabs","value":"titlebar"}));
    app.read_panel_settings();
    assert!(app.panels.tabs_titlebar);
    app
}

/// Splits the focused pane to the right and returns (left, right) pane ids.
fn two_panes(app: &mut App) -> (String, String) {
    let first = app.views.first().expect("one pane").pane.clone();
    app.call("pane.split", json!({"pane":first,"dir":"right"}));
    app.refresh_layout();
    assert_eq!(app.views.len(), 2);
    let mut views = app.views.clone();
    views.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
    (views[0].pane.clone(), views[1].pane.clone())
}

fn view(app: &App, pane: &str) -> PaneView {
    app.views
        .iter()
        .find(|v| v.pane == pane)
        .expect("pane view")
        .clone()
}

fn geometry_of(app: &App, pane: &str) -> PaneGeometry {
    app.geometry().view(&view(app, pane))
}

fn content_point(app: &App, pane: &str) -> Point {
    let content = geometry_of(app, pane).content;
    [content[0] + 6.0, content[1] + 6.0]
}

/// A point in a pane's header that is not over one of its buttons.
fn header_point(app: &App, pane: &str) -> Point {
    let header = geometry_of(app, pane).header;
    [header[0] + 10.0, header[1] + header[3] * 0.5]
}

/// The vertical seam between the two panes of a left/right split.
fn seam(app: &App) -> Point {
    let left = app
        .views
        .iter()
        .min_by(|a, b| a.rect[0].total_cmp(&b.rect[0]))
        .expect("view");
    let [x, y, w, h] = app.geometry().workspace;
    [x + (left.rect[0] + left.rect[2]) * w, y + h * 0.5]
}

fn left_share(app: &App) -> f32 {
    app.views
        .iter()
        .min_by(|a, b| a.rect[0].total_cmp(&b.rect[0]))
        .expect("view")
        .rect[2]
}

/// The centre of the first toolbar control matching `want`, found by probing the title bar.
fn tool_point(app: &App, want: impl Fn(&Tool) -> bool) -> Point {
    let width = app.geometry().viewport[2];
    let toolbar = Toolbar::new(app, width);
    let bottom = TITLE_HEIGHT;
    let mut y = 2.0;
    while y < bottom {
        let mut x = 0.0;
        while x < width {
            if toolbar.hit([x, y]).is_some_and(&want) {
                return [x, y];
            }
            x += 2.0;
        }
        y += 2.0;
    }
    panic!("no matching toolbar control");
}

/// A point on the title bar that no control covers (the empty part of the bar).
fn empty_bar_point(app: &App) -> Point {
    let width = app.geometry().viewport[2];
    let toolbar = Toolbar::new(app, width);
    let strip = [0.0, 0.0, width, TITLE_HEIGHT];
    let y = TITLE_HEIGHT * 0.5;
    let mut x = width - 2.0;
    while x > 0.0 {
        if contains(strip, [x, y]) && toolbar.hit([x, y]).is_none() {
            return [x, y];
        }
        x -= 2.0;
    }
    panic!("no empty part of the tab strip");
}

fn tab_ids(app: &App) -> Vec<String> {
    active_workspace_tabs(&app.last_layout)
        .iter()
        .filter_map(|t| t["id"].as_str().map(str::to_owned))
        .collect()
}

fn wait_for(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        app.force_dirty = true;
        app.sync();
        if done(app) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("never saw {what}:\n{}", screen_text_of(app));
}

fn selection_text(app: &App, session: &str) -> String {
    app.call("session.selection", json!({"session":session}))["text"]
        .as_str()
        .unwrap_or("")
        .to_owned()
}

/// Selection changes reach the terminal engine asynchronously: wait for the expected text.
fn expect_selection(app: &mut App, session: &str, want: &str) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if selection_text(app, session) == want {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(
        selection_text(app, session),
        want,
        "screen when the wait ended:\n{}",
        screen_text_of(app)
    );
}

/// Whether some screen row is exactly `line`.
fn has_line(app: &App, line: &str) -> bool {
    screen_text_of(app).lines().any(|l| l.trim_end() == line)
}

/// What the event loop does once a closing popover's animation has run its course.
fn finish_overlay_close(app: &mut App) {
    if app.popover_transition.is_some_and(|(_, opening)| !opening) {
        app.overlay = Overlay::None;
        app.popover_transition = None;
    }
}

fn type_line(app: &mut App, line: &str) {
    let session = app.active_session().expect("session").to_owned();
    app.call(
        "session.send_text",
        json!({"session":session,"text":format!("{line}\r")}),
    );
}

/// The pointer position over cell (col, row) of the focused pane's content.
fn cell_point(app: &App, pane: &str, col: usize, row: usize) -> Point {
    let content = geometry_of(app, pane).content;
    [
        content[0] + (col as f32 + 0.5) * app.cell.0 / app.scale,
        content[1] + (row as f32 + 0.5) * app.cell.1 / app.scale,
    ]
}

/// Waits until the shell has finished running `echo <line>`, and returns the cell where the
/// output line starts. The echoed command alone (the terminal's own echo, the shell redrawing it)
/// is not the output, and the output is not final while the new prompt is still to come or
/// anything else is still arriving: a row read earlier can sit one row off by the time the
/// pointer acts on it. So the output must be a row of its own, followed by the next prompt, and
/// the whole screen must have stayed the same over several syncs.
fn settled_output(app: &mut App, pane: &str, line: &str) -> (usize, usize) {
    let mut previous = String::new();
    let mut steady = 0;
    wait_for(app, &format!("the finished output {line:?}"), |a| {
        let text = screen_text_of(a);
        let rows: Vec<&str> = text.lines().map(str::trim_end).collect();
        let prompt_follows = rows
            .iter()
            .rposition(|row| *row == line)
            .is_some_and(|at| rows.iter().skip(at + 1).any(|row| !row.is_empty()));
        steady = if prompt_follows && text == previous {
            steady + 1
        } else {
            0
        };
        previous = text;
        steady >= 4
    });
    find_on_screen(app, pane, line).expect("output row")
}

/// The pane cell (column, row) of the last occurrence of `needle` in the window's screen, which
/// is laid out in window cells: the pane's own cells start at its slot. Blank cells carry no
/// text, so each one counts as a space here to keep the columns.
fn find_on_screen(app: &App, pane: &str, needle: &str) -> Option<(usize, usize)> {
    let slot = geometry_of(app, pane).slot;
    let screen = app.screen.as_ref()?;
    screen
        .rows
        .iter()
        .enumerate()
        .rev()
        .find_map(|(row, cells)| {
            let line: String = cells
                .iter()
                .map(|cell| {
                    if cell.text.is_empty() {
                        " "
                    } else {
                        cell.text.as_str()
                    }
                })
                .collect();
            let byte = line.find(needle)?;
            let col = line[..byte].chars().count();
            Some((col.checked_sub(slot[0])?, row.checked_sub(slot[1])?))
        })
}

#[test]
fn drop_edges_follow_the_nearest_side_and_the_middle_swaps() {
    assert_eq!(drop_edge(0.5, 0.5), "center");
    assert_eq!(drop_edge(0.25, 0.75), "center");
    assert_eq!(drop_edge(0.05, 0.5), "left");
    assert_eq!(drop_edge(0.95, 0.5), "right");
    assert_eq!(drop_edge(0.5, 0.05), "top");
    assert_eq!(drop_edge(0.5, 0.95), "bottom");
    assert_eq!(drop_edge(0.1, 0.9), "left");
    let rect = [10.0, 20.0, 100.0, 50.0];
    assert_eq!(pane_drop_indicator(rect, "left"), [10.0, 20.0, 32.0, 50.0]);
    assert_eq!(pane_drop_indicator(rect, "right"), [78.0, 20.0, 32.0, 50.0]);
    assert_eq!(pane_drop_indicator(rect, "top"), [10.0, 20.0, 100.0, 16.0]);
    assert_eq!(pane_drop_indicator(rect, "bottom")[1], 54.0);
    assert_eq!(pane_drop_indicator(rect, "center"), rect);
}

#[test]
fn clicking_a_pane_focuses_it_and_the_layout_agrees() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    ck!(app, content_point(&app, &left));
    assert_eq!(app.focused, left);
    app.refresh_layout();
    assert_eq!(app.focused, left);
    ck!(app, content_point(&app, &right));
    assert_eq!(app.focused, right);
}

#[test]
fn pointer_cells_track_the_pane_under_the_pointer() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    let session = view(&app, &right).session;
    mv!(app, cell_point(&app, &right, 3, 2));
    assert_eq!(app.pointer_cell_for_session(&session), Some((3, 2)));
    assert_eq!(
        app.pane_at(app.logical_pointer())
            .map(|(v, _, _)| v.pane.clone()),
        Some(right)
    );
    mv!(app, content_point(&app, &left));
    assert_eq!(
        app.pane_at(app.logical_pointer())
            .map(|(v, _, _)| v.pane.clone()),
        Some(left)
    );
    // Outside every card nothing is under the pointer.
    mv!(app, [1.0, 1.0]);
    assert!(app.pane_at(app.logical_pointer()).is_none());
}

#[test]
fn dragging_a_divider_resizes_the_split_and_a_double_click_rebalances_it() {
    let mut app = window();
    two_panes(&mut app);
    assert!((left_share(&app) - 0.5).abs() < 0.01);
    let start = seam(&app);
    mv!(app, start);
    assert!(app.divider_at_pointer().is_some());
    press(&mut app);
    assert!(app.resize_drag.is_some());
    mv!(app, [start[0] + 80.0, start[1]]);
    assert!(app.resize_preview.is_some());
    release(&mut app);
    assert!(app.resize_drag.is_none() && app.resize_preview.is_none());
    assert!(left_share(&app) > 0.55, "left share {}", left_share(&app));
    // Shrinking works the other way.
    let grown = left_share(&app);
    let at = seam(&app);
    mv!(app, at);
    // A press this soon after the first would count as a double click (a rebalance), not a drag.
    app.last_divider_click = None;
    press(&mut app);
    assert!(app.resize_drag.is_some(), "the second drag never started");
    mv!(app, [at[0] - 160.0, at[1]]);
    release(&mut app);
    let shrunk = left_share(&app);
    assert!(shrunk < grown - 0.05, "shrunk {shrunk} from {grown}");
    assert!(
        (shrunk - 0.5).abs() > 0.01,
        "the split must be off balance before rebalancing"
    );
    // Two quick presses on the seam balance the panes again.
    let at = seam(&app);
    mv!(app, at);
    app.last_divider_click = None;
    press(&mut app);
    release(&mut app);
    press(&mut app);
    assert!(
        (left_share(&app) - 0.5).abs() < 0.01,
        "left share {}",
        left_share(&app)
    );
    assert!(app.resize_drag.is_none());
}

#[test]
fn a_divider_drag_is_clamped_and_never_collapses_a_pane() {
    let mut app = window();
    two_panes(&mut app);
    let start = seam(&app);
    mv!(app, start);
    press(&mut app);
    assert!(app.resize_drag.is_some(), "the drag never started");
    mv!(app, [start[0] + 5000.0, start[1]]);
    release(&mut app);
    // The divider moved a long way, so the clamp (not an untouched split) is what is measured.
    assert!(left_share(&app) > 0.8, "left share {}", left_share(&app));
    assert!(left_share(&app) <= 0.93, "left share {}", left_share(&app));
    assert_eq!(app.views.len(), 2);
}

#[test]
fn the_cursor_over_a_divider_is_only_offered_outside_overlays() {
    let mut app = window();
    two_panes(&mut app);
    mv!(app, seam(&app));
    assert_eq!(
        app.divider_at_pointer().map(|h| h.axis),
        Some(DividerAxis::Vertical)
    );
    app.overlay = Overlay::Palette;
    assert!(app.divider_at_pointer().is_none());
    app.overlay = Overlay::None;
    mv!(app, content_point(&app, &app.views[0].pane.clone()));
    assert!(app.divider_at_pointer().is_none());
}

#[test]
fn header_buttons_split_zoom_and_close_an_idle_pane_in_silence() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let header = geometry_of(&app, &pane).header;
    let button = |control: PaneControl| {
        let (rect, _) = chrome::header_buttons(header, false)
            .find(|(_, c)| *c == control)
            .expect("button");
        [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5]
    };
    ck!(app, button(PaneControl::SplitRight));
    app.refresh_layout();
    assert_eq!(app.views.len(), 2);
    let target = app.views[0].pane.clone();
    let header = geometry_of(&app, &target).header;
    let (rect, _) = chrome::header_buttons(header, false)
        .find(|(_, c)| *c == PaneControl::SplitDown)
        .expect("button");
    ck!(app, [rect[0] + 3.0, rect[1] + 3.0]);
    app.refresh_layout();
    assert_eq!(app.views.len(), 3);
    // Close asks first and leaves every pane in place until it is accepted.
    let target = app.views[0].pane.clone();
    let header = geometry_of(&app, &target).header;
    let (rect, _) = chrome::header_buttons(header, false)
        .find(|(_, c)| *c == PaneControl::Close)
        .expect("button");
    ck!(app, [rect[0] + 3.0, rect[1] + 3.0]);
    // The pane is an idle shell: nothing would be lost, so it closes at once and says nothing.
    assert!(app.strip.is_none() && app.overlay == Overlay::None);
    assert!(app.undo_toast.is_none());
    app.refresh_layout();
    assert_eq!(app.views.len(), 2);
    assert!(app.views.iter().all(|v| v.pane != target));
}

#[test]
fn hovering_a_header_control_marks_the_window_dirty() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let header = geometry_of(&app, &pane).header;
    let (rect, control) = chrome::header_buttons(header, false)
        .next()
        .expect("button");
    mv!(app, [header[0] + 2.0, header[1] + 2.0]);
    app.force_dirty = false;
    mv!(app, [rect[0] + 2.0, rect[1] + 2.0]);
    assert!(app.force_dirty);
    assert_eq!(
        app.header_control_at(app.logical_pointer())
            .map(|(p, _, c)| (p.to_owned(), c)),
        Some((pane, control))
    );
    // An unchanged position is not a move.
    app.force_dirty = false;
    mv!(app, [rect[0] + 2.0, rect[1] + 2.0]);
    assert!(!app.force_dirty);
}

#[test]
fn double_clicking_a_header_zooms_the_pane_and_again_restores_it() {
    let mut app = window();
    let (left, _) = two_panes(&mut app);
    let at = header_point(&app, &left);
    mv!(app, at);
    press(&mut app);
    release(&mut app);
    assert_eq!(app.focused, left);
    press(&mut app);
    app.refresh_layout();
    let zoomed = app.views.len();
    assert_eq!(zoomed, 1, "zoom shows only the pane");
    let at = header_point(&app, &left);
    mv!(app, at);
    release(&mut app);
    press(&mut app);
    release(&mut app);
    press(&mut app);
    app.refresh_layout();
    assert_eq!(app.views.len(), 2);
}

#[test]
fn dragging_a_header_onto_another_pane_edge_moves_the_pane_there() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    mv!(app, header_point(&app, &left));
    press(&mut app);
    assert!(app.pane_drag.is_some());
    // Not yet a drag: a few pixels is still a click.
    mv!(
        app,
        [
            header_point(&app, &left)[0] + 1.0,
            header_point(&app, &left)[1]
        ]
    );
    assert!(app.drop_preview.is_none());
    let card = geometry_of(&app, &right).card;
    mv!(app, [card[0] + card[2] - 4.0, card[1] + card[3] * 0.5]);
    assert_eq!(app.drop_preview, Some((right.clone(), "right".into())));
    release(&mut app);
    assert!(app.pane_drag.is_none() && app.drop_preview.is_none());
    assert!(
        view(&app, &left).rect[0] > view(&app, &right).rect[0],
        "left pane moved right"
    );
    assert_eq!(app.focused, left);
}

#[test]
fn dropping_a_header_on_the_middle_of_a_pane_swaps_them() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    mv!(app, header_point(&app, &left));
    press(&mut app);
    let card = geometry_of(&app, &right).card;
    mv!(app, [card[0] + card[2] * 0.5, card[1] + card[3] * 0.5]);
    assert_eq!(app.drop_preview, Some((right.clone(), "center".into())));
    release(&mut app);
    assert!(view(&app, &left).rect[0] > view(&app, &right).rect[0]);
}

#[test]
fn dropping_a_header_on_the_empty_title_bar_moves_the_pane_to_a_new_tab() {
    let mut app = window();
    let (left, _) = two_panes(&mut app);
    let tabs = tab_ids(&app).len();
    mv!(app, header_point(&app, &left));
    press(&mut app);
    let empty = empty_bar_point(&app);
    mv!(app, empty);
    assert_eq!(app.drop_preview, Some((String::new(), "newtab".into())));
    release(&mut app);
    app.refresh_layout();
    assert_eq!(tab_ids(&app).len(), tabs + 1);
}

#[test]
fn a_header_click_without_movement_only_focuses() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    ck!(app, content_point(&app, &right));
    let before = (view(&app, &left).rect, view(&app, &right).rect);
    ck!(app, header_point(&app, &left));
    assert_eq!(app.focused, left);
    assert_eq!((view(&app, &left).rect, view(&app, &right).rect), before);
}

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

#[test]
fn the_new_tab_button_adds_a_tab_and_clicking_a_tab_activates_it() {
    let mut app = window();
    let first = tab_ids(&app);
    assert_eq!(first.len(), 1);
    ck!(app, tool_point(&app, |t| *t == Tool::NewTab));
    app.refresh_layout();
    let tabs = tab_ids(&app);
    assert_eq!(tabs.len(), 2);
    let added = tabs
        .iter()
        .find(|t| !first.contains(t))
        .expect("new tab")
        .clone();
    assert_eq!(app.tab, added);
    ck!(app, tool_point(&app, |t| *t == Tool::Tab(first[0].clone())));
    assert_eq!(app.tab, first[0]);
    release(&mut app);
    assert!(app.tab_drag.is_none());
}

#[test]
fn dragging_a_tab_past_its_neighbour_reorders_the_tabs() {
    let mut app = window();
    ck!(app, tool_point(&app, |t| *t == Tool::NewTab));
    app.refresh_layout();
    let before = tab_ids(&app);
    assert_eq!(before.len(), 2);
    let from = tool_point(&app, |t| *t == Tool::Tab(before[0].clone()));
    mv!(app, from);
    press(&mut app);
    assert!(app.tab_drag.is_some());
    // A small wobble is not a drag.
    mv!(app, [from[0] + 1.0, from[1]]);
    assert!(app.tab_drag.as_ref().is_some_and(|d| !d.moved));
    let width = app.geometry().viewport[2];
    let slots = Toolbar::new(&app, width).tab_slots();
    let last = slots.last().expect("slot").0;
    mv!(app, [last[0] + last[2] - 2.0, from[1]]);
    assert!(
        app.tab_drag
            .as_ref()
            .is_some_and(|d| d.moved && d.to == Some(1))
    );
    release(&mut app);
    assert!(app.tab_drag.is_none());
    app.refresh_layout();
    assert_eq!(tab_ids(&app), vec![before[1].clone(), before[0].clone()]);
}

#[test]
fn middle_clicking_a_tab_asks_to_close_it_and_accepting_closes_it() {
    let mut app = window();
    ck!(app, tool_point(&app, |t| *t == Tool::NewTab));
    app.refresh_layout();
    let tabs = tab_ids(&app);
    let target = tabs[0].clone();
    mv!(app, tool_point(&app, |t| *t == Tool::Tab(target.clone())));
    app.middle_press();
    assert!(app.overlay == Overlay::Confirm);
    assert_eq!(tab_ids(&app).len(), 2, "nothing closes before the answer");
    // Cancel keeps it.
    let layout = app.confirm_layout().expect("card");
    ck!(app, [layout.cancel[0] + 4.0, layout.cancel[1] + 4.0]);
    app.refresh_layout();
    assert_eq!(tab_ids(&app).len(), 2);
    finish_overlay_close(&mut app);
    assert!(app.overlay == Overlay::None);
    mv!(app, tool_point(&app, |t| *t == Tool::Tab(target.clone())));
    app.middle_press();
    let layout = app.confirm_layout().expect("card");
    ck!(app, [layout.accept[0] + 4.0, layout.accept[1] + 4.0]);
    app.refresh_layout();
    assert_eq!(tab_ids(&app), vec![tabs[1].clone()]);
}

#[test]
fn a_middle_click_off_the_tabs_or_under_an_overlay_does_nothing() {
    let mut app = window();
    mv!(app, content_point(&app, &app.views[0].pane.clone()));
    app.middle_press();
    assert!(app.overlay == Overlay::None);
    mv!(app, tool_point(&app, |t| matches!(t, Tool::Tab(_))));
    app.overlay = Overlay::Palette;
    app.middle_press();
    assert!(app.overlay == Overlay::Palette && app.confirm.is_none());
}

#[test]
fn pointer_focus_follows_only_when_enabled_and_nothing_else_holds_the_pointer() {
    let mut app = window();
    let (left, right) = two_panes(&mut app);
    ck!(app, content_point(&app, &right));
    assert_eq!(app.focused, right);
    mv!(app, content_point(&app, &left));
    assert_eq!(app.focused, right, "off by default");
    app.focus_follows_pointer = true;
    app.overlay = Overlay::Palette;
    // Over the pane that is not focused, so a missing overlay guard would move the focus.
    mv!(app, content_point(&app, &left));
    assert_eq!(app.focused, right, "not under an overlay");
    app.overlay = Overlay::None;
    mv!(app, content_point(&app, &right));
    app.selecting = Some("busy".into());
    mv!(app, content_point(&app, &left));
    assert_eq!(app.focused, right, "not while selecting");
    app.selecting = None;
    mv!(
        app,
        [
            content_point(&app, &left)[0] + 1.0,
            content_point(&app, &left)[1]
        ]
    );
    assert_eq!(app.focused, left);
}

#[test]
fn a_press_on_the_scrim_keeps_and_is_used_up() {
    let mut app = window();
    let (_left, right) = two_panes(&mut app);
    ck!(app, content_point(&app, &right));
    app.strip = Some(
        match pane_close::plan(
            &pane_close::Facts {
                pane: right.clone(),
                name: "api".into(),
                program: Some("node".into()),
                undo_secs: 10,
                reopen_key: "Cmd+Shift+T".into(),
                ..Default::default()
            },
            true,
        ) {
            pane_close::Plan::Ask(s) => *s,
            pane_close::Plan::Now { .. } => panic!("a running program asks"),
        },
    );
    // The scrim: a corner of the window, clear of the centred dialog.
    ck!(app, [4.0, 4.0]);
    assert!(app.strip.is_none(), "a press on the scrim counts as Cancel");
    assert_eq!(
        app.focused, right,
        "the dialog is modal: the press went no further"
    );
    assert_eq!(app.views.len(), 2);
}

#[test]
fn a_click_on_another_panes_close_button_only_cancels_the_open_dialog() {
    let mut app = window();
    // In the 800x480 test window the centred dialog's top edge (y=70) covers the header close
    // buttons (the click lands at y=71), so the click is inside the dialog and correctly used
    // up. At 800x720 the dialog's top sits at y=190, clear of the headers.
    app.viewport_size = (800, 720);
    let (left, right) = two_panes(&mut app);
    app.strip = Some(
        match pane_close::plan(
            &pane_close::Facts {
                pane: right.clone(),
                name: "api".into(),
                program: Some("node".into()),
                undo_secs: 10,
                reopen_key: "Cmd+Shift+T".into(),
                ..Default::default()
            },
            true,
        ) {
            pane_close::Plan::Ask(s) => *s,
            pane_close::Plan::Now { .. } => panic!("a running program asks"),
        },
    );
    // The real click path: the left (idle) pane's own close button.
    let header = geometry_of(&app, &left).header;
    let (rect, _) = chrome::header_buttons(header, false)
        .find(|(_, c)| *c == PaneControl::Close)
        .expect("button");
    let point = [rect[0] + 3.0, rect[1] + 3.0];
    assert!(
        !app.strip_layout().expect("dialog").contains(point),
        "the close button is outside the dialog, on the scrim"
    );
    ck!(app, point);
    assert!(app.strip.is_none(), "the open dialog counted as Cancel");
    assert!(
        app.undo_toast.is_none(),
        "and the click went no further: nothing closed"
    );
    app.refresh_layout();
    assert!(app.views.iter().any(|v| v.pane == left));
    assert!(app.views.iter().any(|v| v.pane == right));
}

#[test]
fn asking_about_a_second_running_pane_replaces_the_open_dialog_and_keeps_the_first() {
    let mut app = window();
    let first = app.views.first().expect("one pane").pane.clone();
    let run = |app: &mut App, dir: &str| {
        app.call(
            "pane.split",
            json!({"pane":first,"dir":dir,"argv":["/bin/sh","-c","sleep 30"]}),
        )["pane"]
            .as_str()
            .expect("pane")
            .to_owned()
    };
    let a = run(&mut app, "right");
    let b = run(&mut app, "down");
    app.refresh_layout();
    let end = Instant::now() + Duration::from_secs(10);
    while app.call("session.running", json!({}))["items"]
        .as_array()
        .is_none_or(|i| i.len() < 2)
    {
        assert!(
            Instant::now() < end,
            "both programs never showed as running"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    app.request_pane_close(&a);
    assert!(
        app.strip.as_ref().is_some_and(|s| s.pane == a),
        "asking about the first"
    );
    // A second close that asks (the shortcut, the palette) replaces the open dialog.
    app.request_pane_close(&b);
    let strip = app.strip.as_ref().expect("a strip is open");
    assert_eq!(strip.pane, b, "the second question replaced the first");
    app.refresh_layout();
    assert!(
        app.views.iter().any(|v| v.pane == a) && app.views.iter().any(|v| v.pane == b),
        "the first counted as Keep and nothing was closed yet"
    );
}

#[test]
fn a_triple_click_selects_the_line() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(&mut app, "echo alpha-beta gamma_delta");
    let (line_col, row) = settled_output(&mut app, &pane, "alpha-beta gamma_delta");
    let col = line_col
        + "alpha-beta gamma_delta"
            .find("gamma_delta")
            .expect("needle in line");
    let point = cell_point(&app, &pane, col + 2, row);
    mv!(app, point);
    press(&mut app);
    assert!(app.selecting.is_some());
    release(&mut app);
    assert!(app.selecting.is_none());
    // The remaining presses go back to back: nothing may sit between them and the click window.
    press(&mut app);
    release(&mut app);
    press(&mut app);
    release(&mut app);
    assert_eq!(app.last_mouse_click.as_ref().map(|c| c.4), Some(3));
    expect_selection(&mut app, &session, "alpha-beta gamma_delta");
}

#[test]
fn a_double_click_selects_the_word_under_the_pointer() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(&mut app, "echo alpha-beta gamma_delta");
    let (line_col, row) = settled_output(&mut app, &pane, "alpha-beta gamma_delta");
    let col = line_col
        + "alpha-beta gamma_delta"
            .find("gamma_delta")
            .expect("needle in line");
    mv!(app, cell_point(&app, &pane, col + 2, row));
    press(&mut app);
    release(&mut app);
    press(&mut app);
    release(&mut app);
    assert_eq!(app.last_mouse_click.as_ref().map(|c| c.4), Some(2));
    expect_selection(&mut app, &session, "gamma_delta");
}

#[test]
fn dragging_across_cells_selects_exactly_that_text() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(&mut app, "echo 0123456789abcdef");
    let (col, row) = settled_output(&mut app, &pane, "0123456789abcdef");
    mv!(app, cell_point(&app, &pane, col + 2, row));
    press(&mut app);
    assert_eq!(app.selecting.as_deref(), Some(session.as_str()));
    mv!(app, cell_point(&app, &pane, col + 6, row));
    release(&mut app);
    expect_selection(&mut app, &session, "23456");
    // Shift-click extends the selection to a later cell instead of starting a new one.
    app.modifiers = ModifiersState::SHIFT;
    mv!(app, cell_point(&app, &pane, col + 9, row));
    press(&mut app);
    release(&mut app);
    app.modifiers = ModifiersState::empty();
    expect_selection(&mut app, &session, "23456789");
}

#[test]
fn copy_puts_exactly_the_selected_text_on_the_clipboard_and_nothing_without_a_selection() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    let mut clipboard = crate::clipboard::FakeClipboard {
        text: Some("before".into()),
        image: None,
    };
    // Nothing selected yet: Copy leaves the clipboard as it was.
    app.copy_selection(&mut clipboard);
    assert_eq!(clipboard.text.as_deref(), Some("before"));
    type_line(&mut app, "echo 0123456789abcdef");
    let (col, row) = settled_output(&mut app, &pane, "0123456789abcdef");
    mv!(app, cell_point(&app, &pane, col + 2, row));
    press(&mut app);
    mv!(app, cell_point(&app, &pane, col + 6, row));
    release(&mut app);
    expect_selection(&mut app, &session, "23456");
    app.copy_selection(&mut clipboard);
    assert_eq!(clipboard.text.as_deref(), Some("23456"));
}

#[test]
fn a_click_with_pointer_jitter_inside_its_cell_selects_nothing() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(&mut app, "echo jitter-check");
    let (col, row) = settled_output(&mut app, &pane, "jitter-check");
    let point = cell_point(&app, &pane, col + 2, row);
    mv!(app, point);
    press(&mut app);
    // A real click moves a pixel or two between press and release, staying in the same cell.
    mv!(app, [point[0] + 1.0, point[1] + 1.0]);
    release(&mut app);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(selection_text(&app, &session), "");
    // Leaving the cell still starts a drag selection.
    mv!(app, cell_point(&app, &pane, col + 1, row));
    press(&mut app);
    mv!(app, cell_point(&app, &pane, col + 4, row));
    release(&mut app);
    expect_selection(&mut app, &session, "itte");
}

#[test]
fn clicks_on_different_cells_start_fresh_selections() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(&mut app, "echo one two");
    let (col, row) = settled_output(&mut app, &pane, "one two");
    ck!(app, cell_point(&app, &pane, col, row));
    ck!(app, cell_point(&app, &pane, col + 4, row));
    assert_eq!(app.last_mouse_click.as_ref().map(|c| c.4), Some(1));
    ck!(app, cell_point(&app, &pane, col + 4, row));
    assert_eq!(app.last_mouse_click.as_ref().map(|c| c.4), Some(2));
    expect_selection(&mut app, &session, "two");
}

#[test]
fn the_wheel_scrolls_back_through_output_and_forward_again() {
    let mut app = window();
    type_line(&mut app, "seq 1 300");
    wait_for(&mut app, "the last line", |a| has_line(a, "300"));
    let bottom = screen_text_of(&app);
    assert!(!bottom.contains("\n10\n"));
    let pane = app.views[0].pane.clone();
    mv!(app, content_point(&app, &pane));
    app.wheel(MouseScrollDelta::LineDelta(0.0, 10.0));
    wait_for(&mut app, "scrollback", |a| {
        !has_line(a, "300") && has_line(a, "290")
    });
    let scrolled = screen_text_of(&app);
    assert_ne!(scrolled, bottom);
    app.wheel(MouseScrollDelta::LineDelta(0.0, -200.0));
    wait_for(&mut app, "the bottom again", |a| has_line(a, "300"));
}

#[test]
fn a_wheel_over_the_gap_still_scrolls_the_active_session() {
    let mut app = window();
    type_line(&mut app, "seq 1 300");
    wait_for(&mut app, "the last line", |a| has_line(a, "300"));
    mv!(app, [1.0, 1.0]);
    assert!(app.pane_at(app.logical_pointer()).is_none());
    app.wheel(MouseScrollDelta::LineDelta(0.0, 10.0));
    wait_for(&mut app, "scrollback", |a| !has_line(a, "300"));
}

#[test]
fn a_program_that_asked_for_the_mouse_gets_the_click_and_shift_keeps_it_local() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(&mut app, "printf '\\033[?1000h\\033[?1006h'; cat -v");
    wait_for(&mut app, "mouse reporting on", |a| {
        a.rt.screen(&session)
            .is_some_and(|(screen, _)| screen.mouse)
    });
    mv!(app, cell_point(&app, &pane, 4, 3));
    press(&mut app);
    assert!(app.mouse_drag.is_some());
    assert!(app.selecting.is_none());
    release(&mut app);
    assert!(app.mouse_drag.is_none());
    // The program echoes the press and the release it was sent, at the clicked cell.
    wait_for(&mut app, "the press report", |a| {
        let text = screen_text_of(a);
        text.contains("[<0;5;4M") && text.contains("[<0;5;4m")
    });
    // With Shift held the terminal keeps the click for its own selection.
    app.modifiers = ModifiersState::SHIFT;
    mv!(app, cell_point(&app, &pane, 4, 1));
    press(&mut app);
    assert!(app.mouse_drag.is_none());
    assert!(app.selecting.is_some());
    release(&mut app);
    app.modifiers = ModifiersState::empty();
}

#[test]
fn wheel_accumulates_fractional_pixels_and_lines_until_the_target_changes() {
    let mut wheel = mouse::WheelRemainder::default();
    let terminal = mouse::WheelDestination::Terminal("s1".into());
    let pixels = |y| MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, y));
    let no_mods = ModifiersState::empty();
    assert_eq!(
        wheel.accumulate(&terminal, no_mods, pixels(5.0), MOVED, 20.0),
        0
    );
    assert_eq!(
        wheel.accumulate(&terminal, no_mods, pixels(23.0), MOVED, 20.0),
        -1
    );
    assert_eq!(
        wheel.accumulate(
            &terminal,
            no_mods,
            MouseScrollDelta::LineDelta(0.0, 0.75),
            MOVED,
            20.0
        ),
        -1
    );
    assert_eq!(
        wheel.accumulate(&terminal, no_mods, pixels(-9.0), MOVED, 20.0),
        0
    );
    assert_eq!(
        wheel.accumulate(&terminal, no_mods, pixels(-20.0), MOVED, 20.0),
        1
    );
    assert_eq!(
        wheel.accumulate(&terminal, ModifiersState::SHIFT, pixels(-12.0), MOVED, 20.0),
        0
    );
    assert_eq!(
        wheel.accumulate(
            &mouse::WheelDestination::Sidebar,
            ModifiersState::SHIFT,
            pixels(-12.0),
            MOVED,
            20.0
        ),
        0
    );
}

const MOVED: TouchPhase = TouchPhase::Moved;

#[test]
fn a_gesture_never_leaves_a_partial_row_for_the_next_one() {
    let mut wheel = mouse::WheelRemainder::default();
    let terminal = mouse::WheelDestination::Terminal("s1".into());
    let none = ModifiersState::empty();
    let pixels = |y| MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, y));
    // The sign is the one the system already chose for natural scrolling or not.
    assert_eq!(
        wheel.accumulate(&terminal, none, pixels(-30.0), MOVED, 20.0),
        1
    );
    // The leftover half row is dropped when the finger lifts or momentum ends.
    assert_eq!(
        wheel.accumulate(&terminal, none, pixels(0.0), TouchPhase::Ended, 20.0),
        0
    );
    assert_eq!(
        wheel.accumulate(&terminal, none, pixels(-12.0), MOVED, 20.0),
        0
    );
    // A fresh gesture also starts clean.
    assert_eq!(
        wheel.accumulate(&terminal, none, pixels(-12.0), TouchPhase::Started, 20.0),
        0
    );
    assert_eq!(
        wheel.accumulate(&terminal, none, pixels(-12.0), MOVED, 20.0),
        1
    );
    // Fast flicks keep every row.
    assert_eq!(
        wheel.accumulate(&terminal, none, pixels(-110.0), MOVED, 20.0),
        5
    );
    assert_eq!(
        wheel.accumulate(&terminal, none, pixels(-10.0), MOVED, 20.0),
        1
    );
    // Line deltas from a notched wheel carry over fractions the same way.
    let line = MouseScrollDelta::LineDelta(0.0, -0.5);
    assert_eq!(wheel.accumulate(&terminal, none, line, MOVED, 20.0), 0);
    assert_eq!(wheel.accumulate(&terminal, none, line, MOVED, 20.0), 1);
}

#[test]
fn the_wheel_scrolls_overflowing_title_bar_tabs_and_a_tab_switch_follows_the_active_one() {
    let mut app = window();
    let workspace = app.workspace.clone();
    for _ in 0..16 {
        app.call("tab.create", json!({"workspace": workspace}));
    }
    app.refresh_layout();
    app.sync();
    let width = app.geometry().viewport[2];
    let strip = |app: &App| Toolbar::new(app, width).strip().cloned().expect("a strip");
    let before = strip(&app);
    assert!(before.max_offset() > 0.0, "the strip overflows");
    let tray = Toolbar::new(&app, width).tray().expect("tray");
    mv!(app, [tray[0] + tray[2] * 0.5, tray[1] + tray[3] * 0.5]);
    // The active tab is the newest, so the strip follows it to the end.
    assert!((app.tab_strip.target() - before.max_offset()).abs() < 0.5);
    app.tab_strip
        .jump_to(before.max_offset(), std::time::Instant::now());
    // A trackpad moves it under the fingers, point for point.
    app.wheel(MouseScrollDelta::PixelDelta(PhysicalPosition::new(
        0.0,
        f64::from(72.0 * app.scale),
    )));
    assert!((strip(&app).offset - (before.max_offset() - 72.0)).abs() < 0.5);
    // Horizontal travel scrolls it too, forward.
    app.wheel(MouseScrollDelta::PixelDelta(PhysicalPosition::new(
        -f64::from(36.0 * app.scale),
        0.0,
    )));
    assert!((strip(&app).offset - (before.max_offset() - 36.0)).abs() < 0.5);
    // Scrolling back exposes the first tab, and never runs past either end.
    for _ in 0..80 {
        app.wheel(MouseScrollDelta::LineDelta(0.0, 1.0));
    }
    assert!(app.tab_strip.target() <= 0.01);
    app.tab_strip.jump_to(0.0, std::time::Instant::now());
    let first = Toolbar::new(&app, width).tab_window().unwrap();
    assert_eq!(first.0, 0, "the first tab shows again");
    for _ in 0..200 {
        app.wheel(MouseScrollDelta::LineDelta(0.0, -1.0));
    }
    assert!((app.tab_strip.target() - before.max_offset()).abs() < 0.5);
    // Choosing a tab that is out of sight brings it in, whichever way it was chosen.
    app.tab_strip
        .jump_to(before.max_offset(), std::time::Instant::now());
    let ids = tab_ids(&app);
    app.call("tab.activate", json!({"tab": ids[0]}));
    app.refresh_layout();
    app.sync();
    let after = strip(&app);
    let (start, each) = after.spans[after.active];
    let target = app.tab_strip.target();
    assert!(
        start >= target - 0.5 && start + each <= target + after.view[2] + 0.5,
        "tab 0 is within [{target}, {target} + {}]",
        after.view[2]
    );
}

#[test]
fn the_sidebar_keeps_its_scroll_offset_when_tabs_move_to_the_title_bar_and_back() {
    let mut app = window();
    app.panels.sidebar_first = 3;
    app.call("settings.set", json!({"key":"ui.tabs","value":"sidebar"}));
    app.read_panel_settings();
    app.call("settings.set", json!({"key":"ui.tabs","value":"titlebar"}));
    app.read_panel_settings();
    app.call("settings.set", json!({"key":"ui.tabs","value":"sidebar"}));
    app.read_panel_settings();
    assert_eq!(app.panels.sidebar_first, 3);
}

/// A window wide enough for two panes to show every header control.
fn wide_window() -> App {
    let mut app = window();
    app.viewport_size = (1800, 900);
    app
}

fn pop_out_point(app: &App, pane: &str) -> Option<Point> {
    let header = geometry_of(app, pane).header;
    chrome::header_buttons(header, app.pop_out_state(pane).is_some())
        .find(|(_, c)| *c == PaneControl::PopOut)
        .map(|(rect, _)| [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5])
}

#[test]
fn pop_out_is_offered_only_with_more_than_one_pane() {
    let mut app = wide_window();
    let only = app.views[0].pane.clone();
    assert_eq!(app.pop_out_state(&only), None);
    assert!(pop_out_point(&app, &only).is_none());
    let (left, right) = two_panes(&mut app);
    assert_eq!(app.pop_out_state(&left), Some(false));
    assert!(pop_out_point(&app, &right).is_some());
    // The action is refused with one pane, and the tab is left as it was.
    let solo = window();
    let pane = solo.views[0].pane.clone();
    let error = solo
        .rt
        .call("pane.float", json!({"pane":pane}))
        .expect_err("one pane");
    assert!(error.message.contains("one pane"), "{}", error.message);
}

#[test]
fn pop_out_floats_the_pane_and_the_same_control_pops_it_in_without_a_new_shell() {
    let mut app = wide_window();
    let (left, right) = two_panes(&mut app);
    let session = view(&app, &right).session;
    let tile = view(&app, &right).rect;
    app.transition = None;
    ck!(app, pop_out_point(&app, &right).expect("control"));
    app.refresh_layout();
    app.transition = None;
    let floating = view(&app, &right);
    assert!(floating.floating && !view(&app, &left).floating);
    assert_eq!(floating.session, session, "the same shell");
    assert_eq!(app.views.last().unwrap().pane, right, "drawn last, on top");
    assert_eq!(view(&app, &left).rect, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(app.pop_out_state(&right), Some(true));
    // The control now says Pop in, from the same place.
    ck!(app, pop_out_point(&app, &right).expect("control"));
    app.refresh_layout();
    let back = view(&app, &right);
    assert!(!back.floating);
    assert_eq!(back.session, session);
    assert_eq!(back.rect, tile, "back at its previous spot");
}

#[test]
fn float_hit_zones_pick_move_or_the_right_resize() {
    let card = [100.0, 100.0, 300.0, 200.0];
    let header = [100.0, 100.0, 300.0, 42.0];
    let resize = |left, right, top, bottom| {
        Some(FloatGrab::Resize {
            left,
            right,
            top,
            bottom,
        })
    };
    assert_eq!(
        float_grab(card, header, [250.0, 120.0]),
        Some(FloatGrab::Move)
    );
    assert_eq!(
        float_grab(card, header, [250.0, 200.0]),
        None,
        "the terminal"
    );
    assert_eq!(
        float_grab(card, header, [102.0, 200.0]),
        resize(true, false, false, false)
    );
    assert_eq!(
        float_grab(card, header, [398.0, 200.0]),
        resize(false, true, false, false)
    );
    assert_eq!(
        float_grab(card, header, [250.0, 101.0]),
        resize(false, false, true, false)
    );
    assert_eq!(
        float_grab(card, header, [250.0, 299.0]),
        resize(false, false, false, true)
    );
    assert_eq!(
        float_grab(card, header, [104.0, 104.0]),
        resize(true, false, true, false)
    );
    assert_eq!(
        float_grab(card, header, [396.0, 296.0]),
        resize(false, true, false, true)
    );
    assert_eq!(
        float_grab(card, header, [97.5, 200.0]),
        resize(true, false, false, false)
    );
    assert_eq!(float_grab(card, header, [50.0, 200.0]), None);
    use winit::window::CursorIcon as C;
    assert_eq!(
        resize(true, false, false, false).unwrap().cursor(false),
        C::EwResize
    );
    assert_eq!(
        resize(false, false, false, true).unwrap().cursor(false),
        C::NsResize
    );
    assert_eq!(
        resize(true, false, true, false).unwrap().cursor(false),
        C::NwseResize
    );
    assert_eq!(
        resize(false, true, true, false).unwrap().cursor(false),
        C::NeswResize
    );
}

#[test]
fn float_drag_math_keeps_the_card_inside_with_a_minimum_size() {
    let start = [0.2, 0.2, 0.4, 0.4];
    let grid = [1000.0, 500.0];
    let min = [0.25, 0.3];
    assert_eq!(
        float_dragged(FloatGrab::Move, start, [100.0, 50.0], grid, min),
        [0.3, 0.3, 0.4, 0.4]
    );
    assert_eq!(
        float_dragged(FloatGrab::Move, start, [9000.0, 9000.0], grid, min),
        [0.6, 0.6, 0.4, 0.4]
    );
    let east = FloatGrab::Resize {
        left: false,
        right: true,
        top: false,
        bottom: false,
    };
    assert_eq!(
        float_dragged(east, start, [-900.0, 0.0], grid, min),
        [0.2, 0.2, 0.25, 0.4]
    );
    assert_eq!(
        float_dragged(east, start, [9000.0, 0.0], grid, min),
        [0.2, 0.2, 0.8, 0.4]
    );
    let north_west = FloatGrab::Resize {
        left: true,
        right: false,
        top: true,
        bottom: false,
    };
    let r = float_dragged(north_west, start, [-9000.0, -9000.0], grid, min);
    assert_eq!(r, [0.0, 0.0, 0.6, 0.6]);
    let r = float_dragged(north_west, start, [9000.0, 9000.0], grid, min);
    assert!(
        (r[0] - 0.35).abs() < 1e-6 && (r[2] - 0.25).abs() < 1e-6,
        "{r:?}"
    );
}

#[test]
fn a_drag_whose_card_was_docked_elsewhere_ends_at_the_first_refusal() {
    let mut app = wide_window();
    let (_, right) = two_panes(&mut app);
    app.call("pane.float", json!({"pane":right}));
    app.refresh_layout();
    app.transition = None;
    let at = app.geometry().view(&view(&app, &right)).header;
    mv!(app, [at[0] + 30.0, at[1] + 20.0]);
    press(&mut app);
    assert!(app.float_drag.is_some());
    // Another client docks the card while the button is still down.
    app.rt.call("pane.dock", json!({"pane":right})).unwrap();
    mv!(app, [at[0] - 90.0, at[1] + 35.0]);
    assert!(app.float_drag.is_none(), "the drag ends at the refusal");
    // Further moves before the button comes up do nothing more.
    mv!(app, [at[0] - 120.0, at[1] + 45.0]);
    release(&mut app);
    assert!(!view(&app, &right).floating);
}

#[test]
fn header_drag_moves_and_edge_drag_resizes_through_the_action_and_the_shell_survives() {
    let mut app = wide_window();
    let (_, right) = two_panes(&mut app);
    let session = view(&app, &right).session;
    app.call("pane.float", json!({"pane":right}));
    app.refresh_layout();
    app.transition = None;
    let start = app.geometry().view_rect(&view(&app, &right));
    let at = app.geometry().view(&view(&app, &right)).header;
    // Move by the header.
    mv!(app, [at[0] + 30.0, at[1] + 20.0]);
    press(&mut app);
    assert!(app.float_drag.is_some());
    mv!(app, [at[0] + 30.0 - 120.0, at[1] + 20.0 + 15.0]);
    release(&mut app);
    assert!(app.float_drag.is_none());
    let moved = view(&app, &right).rect;
    assert!(
        moved[0] < start[0] && moved[1] > start[1],
        "{start:?} -> {moved:?}"
    );
    assert_eq!([moved[2], moved[3]], [start[2], start[3]]);
    // Core holds the same rectangle (the action stored it).
    let stored = app.call("layout.get", json!({}))["model"]["workspaces"][0]["tabs"][0]["floating"]
        ["rect"]
        .clone();
    assert!((stored[0].as_f64().unwrap() as f32 - moved[0]).abs() < 1e-5);
    // Resize from the bottom-right corner.
    let card = app.geometry().view(&view(&app, &right)).card;
    mv!(app, [card[0] + card[2] - 2.0, card[1] + card[3] - 2.0]);
    press(&mut app);
    assert!(matches!(
        app.float_drag.as_ref().map(|d| d.grab),
        Some(FloatGrab::Resize {
            right: true,
            bottom: true,
            ..
        })
    ));
    mv!(app, [card[0] + card[2] + 40.0, card[1] + card[3] + 30.0]);
    release(&mut app);
    let grown = view(&app, &right).rect;
    assert!(
        grown[2] >= moved[2]
            && grown[3] >= moved[3]
            && (grown[2] > moved[2] || grown[3] > moved[3])
    );
    assert_eq!(grown[0], moved[0]);
    // Never a new shell.
    assert_eq!(view(&app, &right).session, session);
    assert!(app.views.iter().all(|v| v.session != String::new()));
}

#[test]
fn a_small_window_clamps_the_card_to_a_usable_size_inside_the_grid() {
    let app = window();
    let geometry = app.geometry();
    let [_, _, w, h] = geometry.workspace;
    let r = geometry.float_rect([0.9, 0.95, 0.05, 0.05]);
    assert!(r[2] * w >= scene::FLOAT_MIN_SIZE[0].min(w) - 0.01);
    assert!(r[3] * h >= scene::FLOAT_MIN_SIZE[1].min(h) - 0.01);
    assert!(r[0] + r[2] <= 1.0 + 1e-6 && r[1] + r[3] <= 1.0 + 1e-6 && r[0] >= 0.0 && r[1] >= 0.0);
}

#[test]
fn pop_out_drops_out_of_a_narrow_header_before_any_other_control() {
    let with = |w: f32| chrome::header_buttons([0.0, 0.0, w, 42.0], true).count();
    let without = |w: f32| chrome::header_buttons([0.0, 0.0, w, 42.0], false).count();
    assert_eq!(with(400.0), 5);
    assert_eq!(without(400.0), 4);
    for w in [260.0, 240.0, 200.0, 150.0, 100.0] {
        assert_eq!(with(w), without(w), "{w}");
    }
    let first = chrome::header_buttons([0.0, 0.0, 400.0, 42.0], true)
        .next()
        .unwrap()
        .1;
    assert_eq!(first, PaneControl::PopOut);
}

#[test]
fn the_pane_header_handle_is_its_leading_tile_and_nothing_else() {
    let app = window();
    let view = app.views.first().expect("a pane");
    let header = app.geometry().pane(view.rect).header;
    let handle = chrome::header_handle(header).expect("a handle");
    let over = |p: Point| app.header_handle_at(p);
    assert_eq!(
        over([handle[0] + handle[2] * 0.5, handle[1] + handle[3] * 0.5]),
        Some(view.pane.clone())
    );
    // The title beside it and the pane's text below it are not the handle.
    assert_eq!(over([handle[0] + handle[2] + 30.0, handle[1] + 10.0]), None);
    assert_eq!(over([handle[0] + 5.0, header[1] + header[3] + 30.0]), None);
    // Too narrow for a tile: no handle.
    assert!(chrome::header_handle([0.0, 0.0, 50.0, 42.0]).is_none());
}

#[test]
fn a_drag_and_a_double_click_are_copied_on_release_only_when_the_setting_is_on() {
    use crate::clipboard::RealClipboard;
    RealClipboard::reset();
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(&mut app, "echo 0123456789abcdef");
    let (col, row) = settled_output(&mut app, &pane, "0123456789abcdef");
    // Off by default: the selection stays and nothing is handed to the system clipboard.
    mv!(app, cell_point(&app, &pane, col + 2, row));
    press(&mut app);
    mv!(app, cell_point(&app, &pane, col + 6, row));
    release(&mut app);
    expect_selection(&mut app, &session, "23456");
    app.deliver_core_clipboard(&mut RealClipboard);
    assert_eq!(RealClipboard::peek(), None);
    app.call(
        "settings.set",
        json!({"key":"term.copy_on_release","value":true}),
    );
    // A drag.
    mv!(app, cell_point(&app, &pane, col + 1, row));
    press(&mut app);
    mv!(app, cell_point(&app, &pane, col + 4, row));
    release(&mut app);
    expect_selection(&mut app, &session, "1234");
    app.deliver_core_clipboard(&mut RealClipboard);
    assert_eq!(RealClipboard::peek().as_deref(), Some("1234"));
    // A plain click selects nothing and must not replace what was copied.
    let (cc, cr) = settled_output(&mut app, &pane, "0123456789abcdef");
    let before = RealClipboard::peek();
    ck!(app, cell_point(&app, &pane, cc + 8, cr));
    std::thread::sleep(Duration::from_millis(200));
    app.deliver_core_clipboard(&mut RealClipboard);
    assert_eq!(RealClipboard::peek(), before);
    // A double click selects a word and copies it too, though it is no drag.
    type_line(&mut app, "echo one two");
    let (col, row) = settled_output(&mut app, &pane, "one two");
    ck!(app, cell_point(&app, &pane, col + 4, row));
    ck!(app, cell_point(&app, &pane, col + 4, row));
    expect_selection(&mut app, &session, "two");
    app.deliver_core_clipboard(&mut RealClipboard);
    assert_eq!(RealClipboard::peek().as_deref(), Some("two"));
}
