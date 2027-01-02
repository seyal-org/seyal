use super::*;
use crate::app::chrome::{Icon, icon};

/// Tab-row metrics (`docs/design/design-system.md` §3, §4).
const TILE_SIZE: f32 = crate::app::icon_metrics::TILE_ROW;
const TITLE_SIZE: f32 = 13.0;
const SUBTITLE_SIZE: f32 = 12.0;

fn highlight(
    scene: &mut UiScene,
    rect: Rect,
    selected: bool,
    keyed: bool,
    pointer: Point,
    colors: ChromeColors,
    selection: UiColor,
) {
    if selected || keyed || contains(rect, pointer) {
        shape(
            scene,
            rect,
            colors.metrics.radius,
            if selected {
                selection
            } else {
                crate::app::tokens::row_hover(colors.dark)
            },
            if keyed {
                crate::app::tokens::text_tertiary(colors.dark)
            } else {
                NONE
            },
        );
    }
}

/// The raised lens behind the active tab, the full height of its row.
fn lens(scene: &mut UiScene, rect: Rect, colors: ChromeColors) {
    use crate::app::tokens;
    scene.shape(tokens::raised_shape(rect, tokens::RADIUS_LENS, colors.dark));
}

/// The tile for a tab or pane: the program's tile, or the neutral one when
/// `ui.show_process_icon` is off.
#[allow(clippy::too_many_arguments)]
pub(super) fn tile(
    scene: &mut UiScene,
    origin: [f32; 2],
    size: f32,
    process: Option<&str>,
    status: Option<Status>,
    surface: UiColor,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
) {
    crate::app::process_tile::draw(
        scene,
        origin,
        size,
        process.filter(|_| appearance.show_process_icon),
        status.filter(|_| appearance.show_status),
        surface,
        colors,
    );
}

/// The tile of a window tab: the servers glyph, whatever the settings say about program icons.
fn window_tile(
    scene: &mut UiScene,
    origin: [f32; 2],
    size: f32,
    glyph: Option<&str>,
    surface: UiColor,
    colors: ChromeColors,
) {
    crate::app::process_tile::draw_kind(
        scene,
        origin,
        size,
        glyph.map_or(
            crate::app::process_tile::TileKind::Servers,
            crate::app::process_tile::TileKind::Action,
        ),
        None,
        surface,
        colors,
    );
}

/// The tab row's subtitle: the program, the branch, then the last folder of the path (the tab's
/// workspace is not named: the tab list is one workspace's).
pub(super) fn tab_subtitle(
    tab: &navigator::TabRow,
    appearance: &super::super::appearance::Appearance,
) -> Option<String> {
    if tab.window {
        return tab.detail.clone();
    }
    let folder = tab
        .directory
        .as_deref()
        .filter(|_| appearance.show_cwd)
        .map(super::folder_name);
    let process = tab
        .process
        .as_deref()
        .map(|process| crate::app::process_tile::shown_program(process, tab.tile.as_deref()))
        .filter(|process| appearance.show_process && !process.is_empty());
    let parts: Vec<String> = [
        process,
        tab.branch.clone().filter(|b| !b.is_empty()),
        folder,
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(super::SEPARATOR))
}

/// Where a tab row draws its tile, and where its text starts. The hold-key hints and the tests
/// read the same geometry, so a badge placed over the tile never reaches the text.
pub(in crate::app) fn tab_row_tile([x, y, _, h]: Rect) -> Rect {
    let size = TILE_SIZE.min(h - 8.0);
    [
        x + crate::app::icon_metrics::SIDEBAR_TILE_INSET,
        y + (h - size) * 0.5,
        size,
        size,
    ]
}

/// The x where a tab row's title and subtitle begin.
pub(in crate::app) fn tab_row_text_x(row: Rect) -> f32 {
    let tile = tab_row_tile(row);
    tile[0] + tile[2] + crate::app::icon_metrics::TILE_LABEL_GAP
}

/// `selection` is absent when the caller draws one gliding lens under every row.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_tab_row_with(
    scene: &mut UiScene,
    r: Rect,
    tab: &navigator::TabRow,
    word: Option<(Status, String)>,
    keyed: bool,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
    selection: Option<Rect>,
) {
    let [x, y, w, h] = r;
    let mid = y + h * 0.5;
    // The lens marks the selection: this row, unless its panes are listed and one of them is
    // the selected row.
    if let Some(rect) = selection {
        lens(scene, rect, colors);
    }
    highlight(scene, r, false, keyed, pointer, colors, colors.surface);
    let tile_size = TILE_SIZE.min(h - 8.0);
    let tile_x = x + crate::app::icon_metrics::SIDEBAR_TILE_INSET;
    let surface = if tab.active {
        crate::app::tokens::raised(colors.dark).0
    } else {
        colors.sidebar
    };
    let text_x = tab_row_text_x(r);
    let mut right = x + w - 10.0;
    // Reserve the compact mark before drawing the title; the full word belongs to the card.
    let status = word
        .or_else(|| tab.status.map(|status| (status, status.tag())))
        .filter(|_| appearance.show_status);
    if tab.window {
        window_tile(
            scene,
            [tile_x, mid - tile_size * 0.5],
            tile_size,
            tab.tile.as_deref(),
            surface,
            colors,
        );
    } else {
        tile(
            scene,
            [tile_x, mid - tile_size * 0.5],
            tile_size,
            tab.tile.as_deref().or(tab.process.as_deref()),
            None,
            surface,
            colors,
            appearance,
        );
    }
    let subtitle = tab_subtitle(tab, appearance);
    right = text_x
        + crate::app::kit::trailing_tab_mark(
            scene,
            [text_x, y, right - text_x, h],
            status.map(|(status, _)| status),
            colors,
        );
    // CONN-004: the environment badge, compact (label and lock, no "Protected" word), only
    // while the title keeps room.
    if let Some(tag) = &tab.environment {
        let compact = crate::app::environment_tag::compact_width(tag);
        if right - compact - 6.0 - text_x >= 72.0 {
            let used = crate::app::environment_tag::draw(
                scene,
                [right - compact, y, compact, h],
                tag,
                colors,
            );
            if used > 0.0 {
                right -= used + 6.0;
            }
        } else if tag.protected && right - text_x >= 30.0 {
            crate::app::environment_tag::draw_tab_lock(scene, [right - 10.0, mid], tag, colors);
            right -= 15.0;
        }
    }
    let text_w = (right - text_x).max(0.0);
    let (title_rect, subtitle_rect) = match subtitle {
        Some(_) => (
            [text_x, y + 6.0, text_w, 18.0],
            [text_x, y + 24.0, text_w, 15.0],
        ),
        None => ([text_x, y, text_w, h], [0.0; 4]),
    };
    crate::app::kit::state_row(
        scene, title_rect, &tab.title, None, TITLE_SIZE, tab.active, colors,
    );
    if let Some(subtitle) = subtitle {
        let shown = crate::app::kit::fit_middle(
            &subtitle,
            SUBTITLE_SIZE,
            crate::app::kit::Weight::Regular,
            text_w,
        );
        scene.text(UiText {
            rect: subtitle_rect,
            text: shown,
            color: colors.sidebar_muted,
            size: SUBTITLE_SIZE,
            ..UiText::default()
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pane_row(
    scene: &mut UiScene,
    r: Rect,
    pane: &navigator::TerminalRow,
    keyed: bool,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
    own_lens: bool,
) {
    let [x, y, w, h] = r;
    let mid = y + h * 0.5;
    let text_size = colors.metrics.text_size;
    if own_lens && pane.focused {
        lens(scene, r, colors);
    }
    highlight(scene, r, false, keyed, pointer, colors, colors.surface);
    let tile_size = crate::app::icon_metrics::TILE_COMPACT.min(h - 6.0);
    let surface = if pane.focused {
        crate::app::tokens::raised(colors.dark).0
    } else {
        colors.sidebar
    };
    tile(
        scene,
        [
            x + crate::app::icon_metrics::NESTED_TILE_INSET,
            mid - tile_size * 0.5,
        ],
        tile_size,
        pane.tile.as_deref().or(pane.process.as_deref()),
        None,
        surface,
        colors,
        appearance,
    );
    let title = pane.label(appearance.show_cwd);
    // The program on the right, never the state: that is the tab's chip.
    let info = pane
        .process
        .as_deref()
        .filter(|process| appearance.show_process && !title.eq_ignore_ascii_case(process))
        .map(|process| crate::app::process_tile::shown_program(process, pane.tile.as_deref()));
    let text_x = x + 8.0 + tile_size + 9.0;
    let info_w = info.as_ref().map_or(0.0, |text| {
        (text.chars().count() as f32 * (colors.metrics.info_size()) * 0.56 + 6.0)
            .min((x + w - text_x) * 0.45)
    });
    label(
        scene,
        [text_x, y, (x + w - text_x - info_w - 10.0).max(0.0), h],
        title,
        text_size,
        colors.sidebar_text,
        false,
    );
    if let Some(text) = info {
        label(
            scene,
            [x + w - info_w - 8.0, y, info_w, h],
            &text,
            colors.metrics.info_size(),
            crate::app::tokens::text_secondary(colors.dark),
            false,
        );
    }
}

/// The disclosure at the right end of a workspace group header: a click there folds or opens
/// the group without switching to it.
pub(in crate::app) fn workspace_header_chevron([x, y, w, h]: Rect) -> Rect {
    let size = 26.0_f32.min(w);
    [x + w - size, y, size, h]
}

/// A workspace group header (`ui.sidebar_mode = workspaces`): the orb in the tab tiles' column,
/// the name, a pip counting the tabs that need the person (or a dot for the most urgent other
/// state), the tab count and the disclosure.
#[allow(clippy::too_many_arguments)]
fn draw_workspace_header(
    scene: &mut UiScene,
    r: Rect,
    workspace: &navigator::WorkspaceRow,
    keyed: bool,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
    turn: f32,
) {
    use crate::app::tokens;
    let [_, y, _, h] = r;
    let mid = y + h * 0.5;
    highlight(scene, r, false, keyed, pointer, colors, colors.surface);
    let tile = tab_row_tile(r);
    let orb = 14.0_f32.min(h - 8.0);
    let color = workspace
        .color
        .unwrap_or_else(|| colors.workspace_color(workspace.index));
    crate::app::workspaces::orb(scene, [tile[0] + tile[2] * 0.5, mid], orb, color);
    let chevron = workspace_header_chevron(r);
    crate::app::chrome::chevron_turned(
        scene,
        [chevron[0] + chevron[2] * 0.5, mid],
        turn,
        tokens::text_secondary(colors.dark),
    );
    let mut right = chevron[0] - 2.0;
    let count = workspace.tab_count.to_string();
    let count_w = crate::app::kit::text_width(&count, SUBTITLE_SIZE) + 2.0;
    label(
        scene,
        [right - count_w, y, count_w, h],
        &count,
        SUBTITLE_SIZE,
        tokens::text_secondary(colors.dark),
        false,
    );
    right -= count_w + 6.0;
    if appearance.show_status {
        if workspace.waiting > 0 {
            let pip_w = if workspace.waiting > 9 { 20.0 } else { 16.0 };
            crate::app::workspaces::pip(scene, [right - pip_w, mid], workspace.waiting, colors);
            right -= pip_w + 6.0;
        } else if let Some(status) = workspace.status.filter(|s| s.is_prominent()) {
            let d = crate::app::kit::MarkSize::List.points();
            crate::app::kit::state_mark(
                scene,
                [right - d * 0.5, mid],
                status,
                crate::app::kit::MarkSize::List,
                colors,
            );
            right -= d + 6.0;
        }
    }
    let text_x = tab_row_text_x(r);
    scene.text(UiText {
        rect: [text_x, y, (right - text_x).max(0.0), h],
        text: workspace.name.clone(),
        color: colors.sidebar_text,
        size: TITLE_SIZE,
        weight: true,
        ellipsize_middle: true,
        ..UiText::default()
    });
}

fn draw_rail_item(
    scene: &mut UiScene,
    r: Rect,
    tab: &navigator::TabRow,
    keyed: bool,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
) {
    use crate::app::tokens;
    let [x, y, w, h] = r;
    if tab.active {
        // The selected item sits in a raised card.
        scene.shape(tokens::raised_shape(r, 15.0, colors.dark));
    } else if contains(r, pointer) {
        shape(scene, r, 15.0, tokens::row_hover(colors.dark), NONE);
    }
    if keyed {
        shape(scene, r, 15.0, NONE, tokens::text_tertiary(colors.dark));
    }
    let surface = if tab.active {
        tokens::raised(colors.dark).0
    } else {
        colors.sidebar
    };
    let rail = crate::app::icon_metrics::TILE_RAIL;
    let top = y + (h - rail - 5.0 - 13.0) * 0.5;
    if tab.window {
        window_tile(
            scene,
            [x + (w - rail) * 0.5, top],
            rail,
            tab.tile.as_deref(),
            surface,
            colors,
        );
    } else {
        tile(
            scene,
            [x + (w - rail) * 0.5, top],
            rail,
            tab.tile.as_deref().or(tab.process.as_deref()),
            tab.status
                .map(|status| crate::app::kit::lifecycle_mark(status).unwrap_or(status)),
            surface,
            colors,
            appearance,
        );
    }
    scene.text(UiText {
        rect: [x + 3.0, top + rail + 5.0, w - 6.0, 13.0],
        text: tab.title.clone(),
        color: if tab.active {
            colors.sidebar_text
        } else {
            colors.sidebar_muted
        },
        size: 12.0,
        weight: tab.active,
        medium: !tab.active,
        align_center: true,
        ellipsize_middle: true,
        ..UiText::default()
    });
}

/// The flat tab list shares its selection inset with the Agents section.
fn tab_lens_rect(state: &PanelsState, sidebar: Rect, row: Rect) -> Rect {
    if state.tree_depth == TreeDepth::Workspaces {
        return row;
    }
    let inset = super::agents::ROW_INSET;
    [
        sidebar[0] + inset,
        row[1],
        (sidebar[2] - 2.0 * inset).max(0.0),
        row[3],
    ]
}

/// The selection lens's target in the sidebar: the active tab row, or the focused pane row.
pub(super) fn lens_target(
    state: &PanelsState,
    sidebar: Rect,
    rows: &[(Rect, usize)],
) -> Option<Rect> {
    rows.iter()
        .find_map(|&(r, index)| match state.navigator.get(index)? {
            NavigatorRow::Tab(tab) if tab.active && !state.rail_shown() => {
                Some(tab_lens_rect(state, sidebar, r))
            }
            NavigatorRow::Pane(pane) if pane.focused && !state.rail_shown() => {
                let [x, y, w, h] = r;
                Some([x + SIDEBAR_CHILD_INSET, y, w - SIDEBAR_CHILD_INSET, h])
            }
            _ => None,
        })
}

/// A hook that receives the selection lens's target rect (`None` when nothing is selected) and
/// returns the rect to draw this frame, so the lens can glide between rows.
pub(in crate::app) type LensGlide<'a> = &'a mut dyn FnMut(Option<Rect>) -> Option<Rect>;

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn draw_sidebar_with(
    scene: &mut UiScene,
    rect: Rect,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
    mut glide: Option<LensGlide<'_>>,
) {
    // No edge line: the sidebar's tint and the pane cards' gap separate it from the panes.
    shape(scene, rect, 0.0, colors.sidebar, NONE);
    let layout = state.sidebar_view(rect);
    // The list's heading names what its top level is: tabs, or workspaces with tabs in them.
    let groups = state.tree_depth == TreeDepth::Workspaces && !state.rail_shown();
    let heading = if groups { "Workspaces" } else { "Tabs" };
    let tabs = state
        .navigator
        .iter()
        .filter(|row| {
            if groups {
                matches!(row, NavigatorRow::Workspace(_))
            } else {
                matches!(row, NavigatorRow::Tab(_))
            }
        })
        .count();
    if !state.rail_shown() && !state.tabs_titlebar {
        let [hx, hy, _, hh] = layout.header;
        crate::app::kit::section_header(
            scene,
            [hx - 10.0, hy, layout.header[2], hh],
            heading,
            Some(tabs),
            None,
            crate::app::kit::HeaderStyle::Group,
            colors,
        );
    }
    if !state.tabs_titlebar {
        if contains(layout.add, pointer) {
            shape(
                scene,
                layout.add,
                9.0,
                crate::app::tokens::row_hover(colors.dark),
                NONE,
            );
        }
        let [ax, ay, aw, ah] = layout.add;
        icon(
            scene,
            [ax + aw * 0.5, ay + ah * 0.5],
            Icon::Add,
            colors.sidebar_muted,
        );
    }
    let count = state.navigator_len();
    if count == 0 && !state.rail_shown() && !state.tabs_titlebar {
        label(
            scene,
            layout.label,
            "No tabs yet",
            colors.metrics.info_size(),
            colors.sidebar_muted,
            false,
        );
    }
    // With a glide hook the one lens is drawn first, under every row, wherever it is this frame.
    let own_lens = glide.is_none();
    if let Some(glide) = glide.as_mut()
        && let Some(at) = glide(lens_target(state, rect, &layout.rows))
    {
        lens(scene, at, colors);
    }
    let rows_start = scene.len();
    for &(row_rect, index) in &layout.rows {
        let Some(entry) = state.navigator.get(index) else {
            continue;
        };
        let keyed = state.focus == Some(PanelFocus::Sidebar)
            && state.keyboard_focus
            && state.agent_keyboard.is_none()
            && state.sidebar_sel == index;
        match entry {
            NavigatorRow::Workspace(workspace) => {
                // Down while open, right while folded; it does not animate.
                let turn = if workspace.expanded { 0.0 } else { -0.5 };
                draw_workspace_header(
                    scene, row_rect, workspace, keyed, pointer, colors, appearance, turn,
                );
            }
            NavigatorRow::Tab(tab) if state.rail_shown() => {
                draw_rail_item(scene, row_rect, tab, keyed, pointer, colors, appearance);
            }
            NavigatorRow::Tab(tab) => {
                draw_tab_row_with(
                    scene,
                    row_rect,
                    tab,
                    state.tab_word(tab),
                    keyed,
                    pointer,
                    colors,
                    appearance,
                    (own_lens && tab.active).then(|| tab_lens_rect(state, rect, row_rect)),
                );
            }
            NavigatorRow::Pane(pane) => {
                let [x, y, w, h] = row_rect;
                let inset = SIDEBAR_CHILD_INSET;
                draw_pane_row(
                    scene,
                    [x + inset, y, w - inset, h],
                    pane,
                    keyed,
                    pointer,
                    colors,
                    appearance,
                    own_lens,
                );
            }
        }
    }
    // A workspace switch slides the old workspace's rows out and the new ones in; a list of
    // every workspace stays where it is.
    let rows_end = if groups { rows_start } else { scene.len() };
    state.slide_spans[1].set((rows_start, rows_end));
    if let Some((rect, hidden)) = layout.more
        && hidden > 0
    {
        super::rail_more_tile(scene, rect, hidden, colors);
    }
    if layout.scroll_area[2] > 0.0 && layout.scroll_area[3] > 0.0 {
        // The list scrolls: fades where rows hide and a thumb (K8), over the sidebar's own fill.
        let shown = layout
            .rows
            .iter()
            .filter(|(_, i)| *i >= layout.first)
            .count();
        let mut fill = colors.sidebar;
        fill[3] = 255;
        crate::app::kit::scroll_affordance(
            scene,
            layout.scroll_area,
            layout.first,
            shown,
            layout.total,
            fill,
            colors,
        );
    }
    draw_agents(scene, &layout.agents, state, pointer, colors, appearance);
}

#[cfg(test)]
pub(in crate::app) fn draw_workspace_menu(
    scene: &mut UiScene,
    menu: &SidebarMenu,
    width: f32,
    height: f32,
    selected: usize,
    colors: ChromeColors,
) {
    let shown = |action: SidebarMenuAction| {
        action
            .chord()
            .map(|chord| crate::app::kit::format_chord(chord, crate::app::kit::MAC))
    };
    draw_workspace_menu_with(scene, menu, width, height, selected, colors, &shown);
}

/// The menu with the keys `chords` gives for each action: the person's own keys, not the defaults.
#[allow(
    clippy::too_many_arguments,
    reason = "the menu's own inputs plus the keys"
)]
pub(in crate::app) fn draw_workspace_menu_with(
    scene: &mut UiScene,
    menu: &SidebarMenu,
    width: f32,
    height: f32,
    selected: usize,
    colors: ChromeColors,
    chords: &dyn Fn(SidebarMenuAction) -> Option<String>,
) {
    use crate::app::kit::{self, HeaderStyle, Leading, Radius, RowSpec, RowState};
    use crate::app::menu_glyphs::Glyph;
    let layout = workspace_menu_layout(menu.anchor, width, height, menu);
    kit::popover_surface(scene, layout.frame, Radius::Popover, colors);
    if let (Some(rect), Some((orb, name))) = (layout.caption, &menu.caption) {
        shape(
            scene,
            [rect[0] + 12.0, rect[1] + 7.0, 11.0, 11.0],
            5.5,
            *orb,
            NONE,
        );
        let mut shifted = rect;
        shifted[0] += 18.0;
        shifted[2] -= 18.0;
        kit::section_header(
            scene,
            shifted,
            name,
            None,
            None,
            HeaderStyle::Caption(None),
            colors,
        );
    }
    if let Some(rect) = layout.color_caption {
        kit::section_header(
            scene,
            rect,
            "Change Color",
            None,
            None,
            HeaderStyle::Caption(None),
            colors,
        );
    }
    for &top in &layout.rules {
        kit::menu_rule(
            scene,
            layout.frame[0] + kit::SURFACE_PADDING,
            top,
            layout.frame[2] - 2.0 * kit::SURFACE_PADDING,
            colors,
        );
    }
    for (index, (&rect, &action)) in layout.items.iter().zip(&menu.actions).enumerate() {
        let on = selected == index;
        if let SidebarMenuAction::Color(n) = action {
            let orb = swatch_color(n, colors);
            let draw = crate::app::icon_metrics::ORB_SWATCH;
            let drawn = [
                rect[0] + (rect[2] - draw) * 0.5,
                rect[1] + (rect[3] - draw) * 0.5,
                draw,
                draw,
            ];
            crate::app::workspaces::orb(
                scene,
                [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
                draw,
                orb,
            );
            // Rings follow the drawn 18 pt circle. The 22 pt hit rect stays on `rect`.
            if menu.current_color == Some(n) {
                shape(
                    scene,
                    grow(drawn, 3.0),
                    (draw + 6.0) * 0.5,
                    NONE,
                    colors.text,
                );
            }
            if on {
                shape(
                    scene,
                    grow(drawn, 5.0),
                    (draw + 10.0) * 0.5,
                    NONE,
                    colors.accent,
                );
            }
            continue;
        }
        // The terminal's menu and a tab's menu are words and keys, with no icons: the labels
        // line up.
        let plain = menu.actions.iter().any(|a| {
            matches!(
                a,
                SidebarMenuAction::CopySelection | SidebarMenuAction::MoveTab
            )
        });
        let leading = if plain {
            Leading::None
        } else {
            match action {
                SidebarMenuAction::RenameWorkspace
                | SidebarMenuAction::RenameTab
                | SidebarMenuAction::CustomColor
                | SidebarMenuAction::RenamePane => Leading::Glyph(Glyph::Pen),
                SidebarMenuAction::ShowAgentChanges
                | SidebarMenuAction::ShowAgentRun
                | SidebarMenuAction::ConfigureRecovery => Leading::Glyph(Glyph::Lines),
                SidebarMenuAction::StopAgent | SidebarMenuAction::InterruptAgent => {
                    Leading::Icon(Icon::Close)
                }
                SidebarMenuAction::RenameAgent => Leading::Glyph(Glyph::Pen),
                SidebarMenuAction::PassToAgent => Leading::Glyph(Glyph::Arrows),
                SidebarMenuAction::MovePaneToTab
                | SidebarMenuAction::MoveTab
                | SidebarMenuAction::GoToAgent => Leading::Glyph(Glyph::Arrows),
                SidebarMenuAction::CopySelection
                | SidebarMenuAction::PasteText
                | SidebarMenuAction::FindInPane
                | SidebarMenuAction::SplitPaneRight
                | SidebarMenuAction::SplitPaneDown
                | SidebarMenuAction::ZoomPane
                | SidebarMenuAction::CloseOtherTabs => Leading::None,
                SidebarMenuAction::CloseTab | SidebarMenuAction::ClosePane => {
                    Leading::Icon(Icon::Close)
                }
                SidebarMenuAction::RevealDirectory | SidebarMenuAction::DownloadFromHost => {
                    Leading::Glyph(Glyph::Folder)
                }
                SidebarMenuAction::CopyWorkspaceId => Leading::Glyph(Glyph::Copy),
                SidebarMenuAction::CloseWorkspace => Leading::Glyph(Glyph::Trash),
                SidebarMenuAction::MoveTabsToTitleBar => Leading::Glyph(Glyph::TitleBar),
                SidebarMenuAction::NewTab => Leading::Icon(Icon::Add),
                SidebarMenuAction::ClearStatus => Leading::Icon(Icon::Close),
                SidebarMenuAction::SnoozeStatus | SidebarMenuAction::RestoreStatus => Leading::None,
                _ => Leading::Icon(Icon::Sidebar),
            }
        };
        let hint = chords(action);
        let mut spec = RowSpec::new(action.label());
        spec.leading = leading;
        spec.destructive = action.destructive();
        spec.hint = hint.as_deref();
        kit::menu_row(
            scene,
            rect,
            &spec,
            if on {
                RowState::Selected
            } else {
                RowState::Normal
            },
            colors,
        );
    }
}

fn grow([x, y, w, h]: Rect, by: f32) -> Rect {
    [x - by, y - by, w + 2.0 * by, h + 2.0 * by]
}
