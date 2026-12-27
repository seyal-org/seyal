//! The title bar's "⋯" overflow: a dropdown anchored under the button, with a filter, two-line rows
//! (tile, name, `~/path · program`, status), a scrolling list and a "New Tab" footer. It lists the
//! active workspace's tabs; activating one is the existing `tab.activate` action. Child of
//! `popover`; the layout, hit-testing and drawing share one [`Layout`].

use crate::app::appearance::ChromeColors;
use crate::app::chrome::{Icon, Toolbar};
use crate::app::gpu::{UiRect, UiScene};
use crate::app::kit::{self, Leading, RowSpec, RowState};
use crate::app::process_tile::TileKind;
use crate::app::scene::{TITLE_HEIGHT, contains};
use crate::app::tab_jump::{self, TabEntry};
use crate::app::{App, Overlay};

pub(in crate::app) const WIDTH: f32 = 340.0;
/// Rows visible at once before the list scrolls.
pub(in crate::app) const MAX_ROWS: usize = 8;
const GAP: f32 = 6.0;
const EDGE: f32 = 8.0;
const EMPTY_HEIGHT: f32 = 132.0;

#[derive(Debug, PartialEq, Eq)]
pub(in crate::app) enum SessionTarget {
    Session(String),
    NewSession,
}

#[derive(Debug, PartialEq)]
pub(in crate::app) struct SessionHit {
    pub(in crate::app) rect: UiRect,
    pub(in crate::app) target: SessionTarget,
}

/// The tabs the list shows: the active workspace's, narrowed by the filter (name, path, program).
pub(in crate::app) fn filtered_tabs(app: &App) -> Vec<TabEntry> {
    let query = crate::app::form::trim_spaces(&app.query).to_lowercase();
    tab_jump::tabs(app, false)
        .into_iter()
        .filter(|tab| tab.matches(&query))
        .collect()
}

/// How many rows fit under the anchor in a window `height` tall.
fn capacity(top: f32, height: f32) -> usize {
    let fixed =
        kit::FIELD_HEIGHT + 8.0 + kit::RULE_HEIGHT + kit::ROW_MENU + 2.0 * kit::SURFACE_PADDING;
    (((height - top - fixed - EDGE) / kit::ROW_TWO_LINE)
        .floor()
        .max(1.0) as usize)
        .min(MAX_ROWS)
}

/// The first row shown: the stored scroll position, moved only as far as the selection needs.
pub(in crate::app) fn first_row(app: &App, total: usize, rows: usize) -> usize {
    kit::keep_in_view(
        app.overflow_first,
        app.selected.min(total.saturating_sub(1)),
        total,
        rows,
    )
}

pub(in crate::app) struct Layout {
    pub panel: UiRect,
    pub field: UiRect,
    /// The scrolling area (rows only, or the empty state).
    pub viewport: UiRect,
    pub tabs: Vec<TabEntry>,
    pub first: usize,
    /// The rows drawn, as indexes into `tabs`.
    pub rows: Vec<(usize, UiRect)>,
    pub rule: f32,
    pub footer: UiRect,
    pub capacity: usize,
}

/// Where the dropdown hangs from: under the "⋯" button, else at the right edge of the title bar.
fn anchor(app: &App, width: f32) -> UiRect {
    Toolbar::new(app, width)
        .sessions_button()
        .unwrap_or([width - 56.0, 0.0, 30.0, TITLE_HEIGHT])
}

pub(in crate::app) fn layout(app: &App, width: f32, height: f32) -> Layout {
    let anchor = anchor(app, width);
    let x = (anchor[0] + anchor[2] - WIDTH).clamp(EDGE, (width - WIDTH - EDGE).max(EDGE));
    let y = anchor[1] + anchor[3] + GAP;
    let tabs = filtered_tabs(app);
    let pad = kit::SURFACE_PADDING;
    let inner_w = WIDTH - 2.0 * pad;
    let field = [
        x + pad + 2.0,
        y + pad + 2.0,
        inner_w - 4.0,
        kit::FIELD_HEIGHT,
    ];
    let top = field[1] + kit::FIELD_HEIGHT + 6.0;
    let capacity = capacity(top, height);
    let shown = tabs.len().min(capacity);
    let first = first_row(app, tabs.len(), capacity);
    let list_h = if tabs.is_empty() {
        EMPTY_HEIGHT
    } else {
        shown as f32 * kit::ROW_TWO_LINE
    };
    let viewport = [x + pad, top, inner_w, list_h];
    let rows = (first..first + shown)
        .map(|index| {
            let at = top + (index - first) as f32 * kit::ROW_TWO_LINE;
            (index, [x + pad, at, inner_w, kit::ROW_TWO_LINE])
        })
        .collect();
    let rule = top + list_h;
    let footer = [x + pad, rule + kit::RULE_HEIGHT, inner_w, kit::ROW_MENU];
    Layout {
        panel: [x, y, WIDTH, footer[1] + kit::ROW_MENU + pad - y],
        field,
        viewport,
        tabs,
        first,
        rows,
        rule,
        footer,
        capacity,
    }
}

pub(in crate::app) fn hits(app: &App, width: f32, height: f32) -> Vec<SessionHit> {
    if app.overlay != Overlay::Sessions {
        return Vec::new();
    }
    let layout = layout(app, width, height);
    layout
        .rows
        .iter()
        .map(|(index, rect)| SessionHit {
            rect: *rect,
            target: SessionTarget::Session(layout.tabs[*index].id.clone()),
        })
        .chain([SessionHit {
            rect: layout.footer,
            target: SessionTarget::NewSession,
        }])
        .collect()
}

/// The row index under `point`, for hover-selects-row and wheel clamping.
pub(in crate::app) fn row_at(app: &App, width: f32, height: f32, point: [f32; 2]) -> Option<usize> {
    layout(app, width, height)
        .rows
        .iter()
        .find_map(|(index, rect)| contains(*rect, point).then_some(*index))
}

/// The chord that opens a new tab, shown in the footer.
fn new_tab_chord() -> String {
    crate::app::keys::default_chord(kit::MAC, "tab.create", None)
        .map(|(mods, key)| {
            kit::join_labels(
                &crate::app::keys::chord_labels(kit::MAC, mods, key),
                kit::MAC,
            )
        })
        .unwrap_or_default()
}

pub(in crate::app) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let colors = app.chrome_colors();
    let layout = layout(app, width, height);
    kit::popover_surface(scene, layout.panel, kit::Radius::Popover, colors);
    kit::filter_field(
        scene,
        layout.field,
        &app.query,
        &app.preedit,
        "Filter tabs\u{2026}",
        colors,
    );
    if layout.tabs.is_empty() {
        kit::empty_state(
            scene,
            layout.viewport,
            TileKind::Process(None),
            "No matching tabs",
            "Try a tab name, a folder or a program.",
            None,
            colors,
        );
    }
    // With the pointer on the footer the footer holds the lens, not the keyboard's row.
    let footer_hot = contains(layout.footer, app.logical_pointer());
    // Past the last row nothing is chosen, and no row is lit.
    let selected = app.selected;
    for (index, rect) in &layout.rows {
        let tab = &layout.tabs[*index];
        let lit = *index == selected && !footer_hot;
        draw_row(scene, *rect, tab, lit, app, colors);
    }
    kit::scroll_affordance(
        scene,
        layout.viewport,
        layout.first,
        layout.rows.len(),
        layout.tabs.len(),
        kit::surface_fill(colors),
        colors,
    );
    kit::menu_rule(scene, layout.panel[0], layout.rule, WIDTH, colors);
    let chord = new_tab_chord();
    kit::menu_row(
        scene,
        layout.footer,
        &RowSpec {
            leading: Leading::Icon(Icon::Add),
            hint: (!chord.is_empty()).then_some(chord.as_str()),
            ..RowSpec::new("New Tab")
        },
        if footer_hot {
            RowState::Selected
        } else {
            RowState::Normal
        },
        colors,
    );
}

fn draw_row(
    scene: &mut UiScene,
    rect: UiRect,
    tab: &TabEntry,
    selected: bool,
    app: &App,
    colors: ChromeColors,
) {
    let detail = tab.detail();
    let hint = tab
        .quick_slot()
        .map(|n| kit::format_chord(&format!("cmd+{n}"), kit::MAC));
    let spec = RowSpec {
        detail: Some(detail.as_str()),
        // A status says more than a number: the chip takes the place of the quick slot.
        hint: tab.status.is_none().then_some(hint.as_deref()).flatten(),
        leading: Leading::Tile(TileKind::Process(tab.process.as_deref())),
        status: tab.status,
        checked: tab.id == app.tab,
        ..RowSpec::new(&tab.title)
    };
    let state = if selected {
        RowState::Selected
    } else {
        RowState::Normal
    };
    kit::menu_row(scene, rect, &spec, state, colors);
}

impl App {
    /// After the keyboard moves the selection: scroll the list just far enough to show it, and
    /// remember that position (the wheel continues from it).
    pub(in crate::app) fn overflow_follow_selection(&mut self) {
        let [_, _, width, height] = self.geometry().viewport;
        let layout = layout(self, width, height);
        self.overflow_first = layout.first;
    }
}
