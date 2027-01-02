//! Layout shared by the toolbar, pane geometry and the native window's drag hit test.
use super::*;
use crate::app::scene::Geometry;

pub(super) const SIDEBAR_STRIP_HEIGHT: f32 = 42.0;
const SIDEBAR_HEADER_HEIGHT: f32 = 82.0;
const PANE_TOP: f32 = 8.0;

/// The icon strip fits in an expanded sidebar. A rail or hidden sidebar keeps the window bar.
pub(super) fn sidebar_frame(app: &App, geometry: Geometry) -> Option<Rect> {
    let sidebar = geometry.left_panel?;
    (!app.panels.tabs_titlebar && !app.panels.rail_shown()).then_some(sidebar)
}

pub(in crate::app) fn window_geometry(app: &App, mut geometry: Geometry) -> Geometry {
    if sidebar_frame(app, geometry).is_none() {
        return geometry;
    }
    let top = (PANE_TOP - app.appearance.metrics.pane_gap * 0.5)
        .max(0.0)
        .min(geometry.workspace[1]);
    let move_up = geometry.workspace[1] - top;
    geometry.workspace[1] = top;
    geometry.workspace[3] += move_up;
    if let Some(panel) = &mut geometry.right_panel {
        panel[1] = top;
        panel[3] += move_up;
    }
    if let Some(sidebar) = &mut geometry.left_panel {
        sidebar[1] = SIDEBAR_HEADER_HEIGHT.min(geometry.viewport[3]);
        sidebar[3] = geometry.viewport[3] - sidebar[1];
    }
    geometry
}

pub(in crate::app) fn window_drag_strip(app: &App, geometry: Geometry) -> Rect {
    match sidebar_frame(app, geometry) {
        Some(sidebar) => [
            0.0,
            0.0,
            sidebar[2],
            SIDEBAR_STRIP_HEIGHT.min(geometry.viewport[3]),
        ],
        None => [
            0.0,
            0.0,
            geometry.viewport[2],
            TITLE_HEIGHT.min(geometry.viewport[3]),
        ],
    }
}

/// The region the toolbar paints above the panes (the whole title bar or just the sidebar).
pub(in crate::app) fn toolbar_surface(app: &App, geometry: Geometry) -> Rect {
    sidebar_frame(app, geometry).map_or([0.0, 0.0, geometry.viewport[2], TITLE_HEIGHT], |sidebar| {
        [0.0, 0.0, sidebar[2], sidebar[1]]
    })
}

/// These controls have a group independent of the sidebar footer.
pub(in crate::app) const A11Y_WINDOW_CONTROLS: u64 = 0x7801_0005;
const WINDOW_CONTROLS: [(u64, &str, super::Tool); 3] = [
    (0x7801_0002, "Search", super::Tool::Jump),
    (0x7801_0003, "Bell", super::Tool::Attention),
    (0x7801_0004, "Right panel", super::Tool::Panel),
];

/// The close button the title bar gives a page tab in front when it has no capsule.
pub(in crate::app) const A11Y_CLOSE_PAGE_TAB: u64 = 0x7801_0006;

/// The title bar's own close button of the page tab in front, when it has one.
fn page_close(app: &App, toolbar: &super::Toolbar) -> Option<String> {
    let id = app.window_tabs.front_id()?;
    let tool = super::Tool::TabClose(id.to_owned());
    toolbar.control_rect(&tool).map(|_| id.to_owned())
}

pub(in crate::app) fn window_control_rows(app: &App) -> Vec<(u64, String, bool)> {
    let toolbar = super::Toolbar::new(app, app.geometry().viewport[2]);
    let mut rows: Vec<(u64, String, bool)> = WINDOW_CONTROLS
        .iter()
        .filter(|(_, _, tool)| toolbar.control_rect(tool).is_some())
        .map(|(id, label, _)| (*id, (*label).into(), false))
        .collect();
    if let Some(id) = page_close(app, &toolbar) {
        let title = app
            .window_tabs
            .get(&id)
            .map_or_else(String::new, |t| app.window_tabs.title_of(t));
        rows.push((A11Y_CLOSE_PAGE_TAB, format!("Close {title} tab"), false));
    }
    rows
}

pub(in crate::app) fn is_window_control(node: accesskit::NodeId) -> bool {
    node.0 == A11Y_CLOSE_PAGE_TAB || WINDOW_CONTROLS.iter().any(|(id, _, _)| *id == node.0)
}

pub(in crate::app) fn activate_window_control(app: &mut App, node: accesskit::NodeId) -> bool {
    let toolbar = super::Toolbar::new(app, app.geometry().viewport[2]);
    if node.0 == A11Y_CLOSE_PAGE_TAB {
        let Some(id) = page_close(app, &toolbar) else {
            return false;
        };
        app.request_close_window_tab(&id);
        app.sync();
        return true;
    }
    let Some((_, _, tool)) = WINDOW_CONTROLS.iter().find(|(id, _, _)| *id == node.0) else {
        return false;
    };
    if toolbar.control_rect(tool).is_none() {
        return false;
    }
    match tool {
        super::Tool::Jump => app.open_palette_list(""),
        super::Tool::Attention => app.show_notifications(),
        super::Tool::Panel => app.toggle_panel("right"),
        _ => return false,
    }
    app.sync();
    true
}
