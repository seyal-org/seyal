use super::*;
use crate::app::chrome::{Icon, icon};

/// Tab-row metrics (`docs/design/design-system.md` §3, §4).
const TILE_SIZE: f32 = 28.0;
const TITLE_SIZE: f32 = 13.0;
const SUBTITLE_SIZE: f32 = 11.0;

pub(super) fn is_light(colors: ChromeColors) -> bool {
    !colors.dark
}

pub(super) fn state_color(state: &str, colors: ChromeColors) -> UiColor {
    match state {
        "blocked" | "failed" => colors.danger,
        "working" => colors.text,
        _ => colors.muted,
    }
}

pub(super) fn card(scene: &mut UiScene, rect: Rect, colors: ChromeColors, focused: bool) {
    shape(
        scene,
        rect,
        12.0,
        colors.bar,
        if focused {
            colors.accent
        } else {
            colors.border
        },
    );
}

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
                crate::app::tokens::hover(colors.dark)
            },
            if keyed { colors.accent } else { NONE },
        );
    }
}

/// The raised lens behind the active tab, the full height of its row.
fn lens(scene: &mut UiScene, rect: Rect, colors: ChromeColors) {
    use crate::app::tokens;
    scene.shape(tokens::raised_shape(rect, tokens::RADIUS_LENS, colors.dark));
}

fn disclosure(scene: &mut UiScene, x: f32, y: f32, expanded: bool, color: UiColor) {
    let kind = if expanded {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    icon(scene, [x, y], kind, color);
}

/// Where an agent runs, as "workspace · folder". Parts that repeat each other are shown once.
pub(super) fn agent_context(workspace: Option<&str>, directory: Option<&str>) -> Option<String> {
    match (workspace, directory) {
        (Some(workspace), Some(directory)) if !workspace.eq_ignore_ascii_case(directory) => {
            Some(format!("{workspace} \u{b7} {directory}"))
        }
        (workspace, directory) => workspace.or(directory).map(str::to_owned),
    }
}

/// The tile for a tab or pane: the program's tile, or the neutral one when
/// `ui.show_process_icon` is off.
#[allow(clippy::too_many_arguments)]
fn tile(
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

/// The tab row's subtitle: the tilde path, then the program.
pub(super) fn tab_subtitle(
    tab: &navigator::TabRow,
    appearance: &super::super::appearance::Appearance,
) -> Option<String> {
    let cwd = tab.directory.as_deref().filter(|_| appearance.show_cwd);
    let process = tab
        .process
        .as_deref()
        .map(crate::app::process_tile::program_name)
        .filter(|process| {
            appearance.show_process
                && !process.is_empty()
                && !tab.title.eq_ignore_ascii_case(process)
        });
    match (cwd, process) {
        (Some(cwd), Some(process)) => Some(format!("{cwd} \u{b7} {process}")),
        (Some(text), None) => Some(text.to_owned()),
        (None, Some(text)) => Some(text),
        (None, None) => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_tab_row(
    scene: &mut UiScene,
    r: Rect,
    tab: &navigator::TabRow,
    keyed: bool,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
) {
    let [x, y, w, h] = r;
    let mid = y + h * 0.5;
    // The lens marks the selection: this row, unless its panes are listed and one of them is
    // the selected row.
    if tab.active && !tab.expanded {
        lens(scene, r, colors);
    }
    highlight(scene, r, false, keyed, pointer, colors, colors.surface);
    // A disclosure chevron only on a tab with panes to list. When any tab has one, every tile
    // moves over so the tiles stay in a column.
    let nests = state.tree_depth == TreeDepth::Panes && tab.pane_count > 1;
    let gutter = state.tree_depth == TreeDepth::Panes
        && state
            .navigator
            .iter()
            .any(|row| matches!(row, NavigatorRow::Tab(other) if other.pane_count > 1));
    if nests {
        disclosure(scene, x + 11.0, mid, tab.expanded, colors.sidebar_muted);
    }
    let tile_size = TILE_SIZE.min(h - 8.0);
    let tile_x = x + 10.0 + if gutter { 12.0 } else { 0.0 };
    let surface = if tab.active && !tab.expanded {
        crate::app::tokens::raised(colors.dark).0
    } else {
        colors.sidebar
    };
    tile(
        scene,
        [tile_x, mid - tile_size * 0.5],
        tile_size,
        tab.process.as_deref(),
        tab.status,
        surface,
        colors,
        appearance,
    );
    let text_x = tile_x + tile_size + 10.0;
    let mut right = x + w - 10.0;
    if let Some(status) = tab.status.filter(|_| appearance.show_status) {
        // The word needs room beside a readable title; the tile's dot carries the state alone
        // on a narrow sidebar.
        let room = right - text_x - 64.0;
        let used = crate::app::chrome::status_pill(
            scene,
            [right - room.max(0.0), y, room.max(0.0), h],
            status,
            colors,
        );
        if used > 0.0 {
            right -= used + 6.0;
        }
    }
    let text_w = (right - text_x).max(0.0);
    let subtitle = tab_subtitle(tab, appearance);
    let (title_rect, subtitle_rect) = match subtitle {
        Some(_) => (
            [text_x, y + 6.0, text_w, 18.0],
            [text_x, y + 24.0, text_w, 15.0],
        ),
        None => ([text_x, y, text_w, h], [0.0; 4]),
    };
    scene.text(UiText {
        rect: title_rect,
        text: tab.title.clone(),
        color: colors.sidebar_text,
        size: TITLE_SIZE,
        weight: tab.active,
        medium: !tab.active,
        ellipsize_middle: true,
        ..UiText::default()
    });
    if let Some(subtitle) = subtitle {
        scene.text(UiText {
            rect: subtitle_rect,
            text: subtitle,
            color: colors.sidebar_muted,
            size: SUBTITLE_SIZE,
            ellipsize_start: true,
            ..UiText::default()
        });
    }
}

fn draw_pane_row(
    scene: &mut UiScene,
    r: Rect,
    pane: &navigator::TerminalRow,
    keyed: bool,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
) {
    let [x, y, w, h] = r;
    let mid = y + h * 0.5;
    let text_size = colors.metrics.text_size;
    if pane.focused {
        lens(scene, r, colors);
    }
    highlight(scene, r, false, keyed, pointer, colors, colors.surface);
    let tile_size = 18.0_f32.min(h - 6.0);
    let surface = if pane.focused {
        crate::app::tokens::raised(colors.dark).0
    } else {
        colors.sidebar
    };
    tile(
        scene,
        [x + 8.0, mid - tile_size * 0.5],
        tile_size,
        pane.process.as_deref(),
        pane.status,
        surface,
        colors,
        appearance,
    );
    let title = pane.label(appearance.show_cwd);
    // Status in words when there is one, else the program.
    let info = match pane.status.filter(|_| appearance.show_status) {
        Some(status) => Some((status.label(), true)),
        None => pane
            .process
            .as_deref()
            .filter(|process| appearance.show_process && !title.eq_ignore_ascii_case(process))
            .map(|process| (process.to_owned(), false)),
    };
    let text_x = x + 8.0 + tile_size + 9.0;
    let info_w = info.as_ref().map_or(0.0, |(text, _)| {
        (text.chars().count() as f32 * (text_size - 1.0) * 0.56 + 6.0).min((x + w - text_x) * 0.45)
    });
    label(
        scene,
        [text_x, y, (x + w - text_x - info_w - 10.0).max(0.0), h],
        title,
        text_size,
        if pane.focused {
            colors.sidebar_text
        } else {
            colors.sidebar_muted
        },
        pane.focused,
    );
    if let Some((text, status)) = info {
        label(
            scene,
            [x + w - info_w - 8.0, y, info_w, h],
            &text,
            text_size - 1.0,
            if status {
                colors.sidebar_text
            } else {
                colors.sidebar_muted
            },
            false,
        );
    }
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
        shape(scene, r, 15.0, tokens::hover(colors.dark), NONE);
    }
    if keyed {
        shape(scene, r, 15.0, NONE, colors.accent);
    }
    let surface = if tab.active {
        tokens::raised(colors.dark).0
    } else {
        colors.sidebar
    };
    let top = y + (h - 32.0 - 5.0 - 13.0) * 0.5;
    tile(
        scene,
        [x + (w - 32.0) * 0.5, top],
        32.0,
        tab.process.as_deref(),
        tab.status,
        surface,
        colors,
        appearance,
    );
    scene.text(UiText {
        rect: [x + 3.0, top + 32.0 + 5.0, w - 6.0, 13.0],
        text: tab.title.clone(),
        color: if tab.active {
            colors.sidebar_text
        } else {
            colors.sidebar_muted
        },
        size: 10.5,
        weight: tab.active,
        medium: !tab.active,
        align_center: true,
        ellipsize_middle: true,
        ..UiText::default()
    });
}

pub(in crate::app) fn draw_sidebar(
    scene: &mut UiScene,
    rect: Rect,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
) {
    let [x, y, w, h] = rect;
    let text_size = colors.metrics.text_size;
    shape(scene, rect, 0.0, colors.sidebar, NONE);
    let border = colors.metrics.border;
    shape(
        scene,
        [x + w - border, y, border, h],
        0.0,
        colors.border,
        NONE,
    );
    let (layout, lines) = state.activity_view(rect);
    let tabs = state
        .navigator
        .iter()
        .filter(|row| matches!(row, NavigatorRow::Tab(_)))
        .count();
    if !state.rail {
        // One segment, selected: the raised lens in a tray.
        let [hx, hy, _, hh] = layout.header;
        let title_size = 12.0;
        let count = tabs.to_string();
        let seg_w = 12.0 + 4.0 * title_size * 0.58 + 6.0 + count.len() as f32 * 6.5 + 12.0;
        let tray = [hx, hy, seg_w + 4.0, hh];
        shape(
            scene,
            tray,
            crate::app::tokens::RADIUS_LENS + 2.0,
            crate::app::tokens::tray(colors.dark),
            NONE,
        );
        scene.shape(crate::app::tokens::raised_shape(
            [hx + 2.0, hy + 2.0, seg_w, hh - 4.0],
            crate::app::tokens::RADIUS_LENS,
            colors.dark,
        ));
        label(
            scene,
            [hx + 14.0, hy, 40.0, hh],
            "Tabs",
            title_size,
            colors.sidebar_text,
            true,
        );
        label(
            scene,
            [hx + 14.0 + 4.0 * title_size * 0.58 + 6.0, hy, 28.0, hh],
            &count,
            colors.metrics.text_size - 1.0,
            colors.sidebar_muted,
            false,
        );
    }
    if contains(layout.add, pointer) {
        shape(
            scene,
            layout.add,
            9.0,
            crate::app::tokens::hover(colors.dark),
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
    let count = state.navigator_len();
    if count == 0 && !state.rail {
        label(
            scene,
            layout.label,
            "No tabs yet",
            text_size - 1.0,
            colors.sidebar_muted,
            false,
        );
    }
    for &(row_rect, index) in &layout.rows {
        let Some(entry) = state.navigator.get(index) else {
            continue;
        };
        let keyed = state.focus == Some(PanelFocus::Sidebar) && state.sidebar_sel == index;
        match entry {
            NavigatorRow::Tab(tab) if state.rail => {
                draw_rail_item(scene, row_rect, tab, keyed, pointer, colors, appearance);
            }
            NavigatorRow::Tab(tab) => {
                draw_tab_row(
                    scene, row_rect, tab, keyed, state, pointer, colors, appearance,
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
                );
            }
        }
    }
    // Each section is a rounded, bordered card pinned to the bottom of the sidebar.
    let spans: Vec<(usize, Rect)> = visible_act_lines(&layout, lines.len()).collect();
    for card in act_cards(&lines, &spans) {
        shape(scene, card, 10.0, colors.canvas, colors.border);
    }
    for (i, r) in visible_act_lines(&layout, lines.len()) {
        let line = &lines[i];
        let [x, y, w, h] = r;
        let clickable = line.click().is_some();
        let hot = clickable && contains(r, pointer);
        let keyed = state.focus == Some(PanelFocus::Sidebar) && state.sidebar_sel == count + i;
        // Approval and input need the person; background work does not, so it never tints a row.
        let urgent = matches!(line, ActLine::Agent { dot, .. } if dot.needs_you());
        if hot || urgent || keyed {
            // An urgent agent gets a tinted row, not an outline: the outline read as a text field.
            // The status dot and the words on the row carry the state without colour.
            let mut tint = colors.status_color(Status::AwaitingInput);
            tint[3] = 24;
            shape(
                scene,
                [x + 3.0, y, w - 6.0, h],
                7.0,
                if hot || keyed { colors.surface } else { tint },
                if keyed { colors.accent } else { NONE },
            );
        }
        match line {
            ActLine::Header {
                agents,
                count,
                open,
                alert,
            } => {
                let name = if *agents { "Agents" } else { "Background" };
                label(
                    scene,
                    [x + 12.0, y, w - 70.0, h],
                    name,
                    14.0,
                    colors.text,
                    true,
                );
                if *count > 0 {
                    icon(
                        scene,
                        [x + w - 14.0, y + h * 0.5],
                        if *open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        },
                        colors.muted,
                    );
                }
                if *alert > 0 {
                    label(
                        scene,
                        [x + 68.0, y, w - 124.0, h],
                        &format!("{alert} needs you"),
                        11.0,
                        colors.status_color(Status::AwaitingInput),
                        true,
                    );
                }
                if *count > 0 {
                    label(
                        scene,
                        [
                            x + w - 30.0 - 7.0 * count.to_string().len() as f32,
                            y,
                            24.0,
                            h,
                        ],
                        &count.to_string(),
                        12.0,
                        colors.sidebar_muted,
                        false,
                    );
                }
            }
            ActLine::Agent {
                name,
                message,
                dot,
                depth,
                place,
            } => {
                let ind = 10.0 + f32::from(*depth) * 12.0;
                let ring = crate::app::chrome::STATUS_RING;
                draw_dot(scene, [x + ind - 2.0, y + 3.0, ring, ring], *dot, colors);
                let workspace = place.as_ref().and_then(|place| {
                    state
                        .workspace_names
                        .get(&place.workspace)
                        .map(String::as_str)
                });
                let directory = place
                    .as_ref()
                    .and_then(|place| state.pane_metadata(&place.pane))
                    .map(|row| row.folder.as_str())
                    // A folder named like the agent only repeats the row's own title.
                    .filter(|folder| !folder.eq_ignore_ascii_case(name));
                let workspace_and_directory = agent_context(workspace, directory);
                let text = [x + ind + 16.0, y + 2.0, w - ind - 22.0, 16.0];
                // The status word sits at the right of the name line when it fits; otherwise
                // it leads the secondary line, and the mark alone still carries the state.
                let word = dot.word();
                let word_width = word.chars().count() as f32 * 6.4 + 4.0;
                let name_width = name.chars().count() as f32 * 6.8 + 8.0;
                let word_fits = text[2] - name_width >= word_width;
                let detail = match (message, workspace_and_directory.as_deref(), word_fits) {
                    (Some(message), _, _) => message.clone(),
                    (None, Some(context), true) => context.to_owned(),
                    (None, Some(context), false) => format!("{word} · {context}"),
                    (None, None, true) => String::new(),
                    (None, None, false) => word.to_owned(),
                };
                label(
                    scene,
                    [
                        text[0],
                        text[1],
                        text[2] - if word_fits { word_width } else { 0.0 },
                        text[3],
                    ],
                    name,
                    12.0,
                    colors.text,
                    dot.needs_you(),
                );
                if word_fits {
                    label(
                        scene,
                        [text[0] + text[2] - word_width, text[1], word_width, text[3]],
                        word,
                        10.5,
                        if dot.needs_you() {
                            colors.status_color(Status::AwaitingInput)
                        } else {
                            colors.sidebar_muted
                        },
                        dot.needs_you(),
                    );
                }
                label(
                    scene,
                    [text[0], y + 17.0, text[2], h - 18.0],
                    &detail,
                    11.0,
                    colors.sidebar_muted,
                    false,
                );
            }
            ActLine::Sub { kind, .. } => label(
                scene,
                [x + 34.0, y, w - 40.0, h],
                &format!("↳ {kind}"),
                11.0,
                colors.muted,
                false,
            ),
            ActLine::Bg {
                label: text,
                owner,
                secs,
                ..
            } => {
                let tail = match owner {
                    Some(o) => format!("{o} · {}", run_text(*secs)),
                    None => run_text(*secs),
                };
                let tail_w = 78.0;
                label(
                    scene,
                    [x + 10.0, y, w - 16.0 - tail_w, h],
                    text,
                    11.5,
                    colors.text,
                    false,
                );
                label(
                    scene,
                    [x + w - tail_w - 6.0, y, tail_w, h],
                    &tail,
                    10.5,
                    colors.muted,
                    false,
                );
            }
            ActLine::More { rest, .. } => label(
                scene,
                [x + 10.0, y, w - 16.0, h],
                &if *rest == 0 {
                    "back to top".to_owned()
                } else {
                    format!("+{rest} more")
                },
                11.0,
                colors.muted,
                false,
            ),
        }
    }
}

pub(in crate::app) fn draw_workspace_menu(
    scene: &mut UiScene,
    menu: &SidebarMenu,
    width: f32,
    height: f32,
    selected: usize,
    colors: ChromeColors,
) {
    let (frame, rows) = workspace_menu_layout(menu.anchor, width, height, &menu.actions);
    shape(scene, frame, 8.0, colors.bar, colors.border);
    for (index, (rect, action)) in rows.into_iter().zip(&menu.actions).enumerate() {
        if matches!(
            action,
            SidebarMenuAction::CloseWorkspace | SidebarMenuAction::CopyWorkspaceId
        ) {
            shape(
                scene,
                [rect[0] + 5.0, rect[1] - 4.0, rect[2] - 10.0, 1.0],
                0.0,
                colors.border,
                NONE,
            );
        }
        if selected == index {
            shape(scene, rect, 5.0, colors.surface, NONE);
        }
        let [x, y, w, h] = rect;
        label(
            scene,
            [x + 8.0, y, w - 16.0, h],
            action.label(),
            12.0,
            if *action == SidebarMenuAction::CloseWorkspace {
                colors.danger
            } else {
                colors.text
            },
            false,
        );
    }
}

pub(super) fn diff_fill(kind: DiffKind, light: bool) -> UiColor {
    match (kind, light) {
        (DiffKind::Add, false) => [46, 160, 67, 46],
        (DiffKind::Add, true) => [46, 160, 67, 40],
        (DiffKind::Del, false) => [248, 81, 73, 46],
        (DiffKind::Del, true) => [220, 50, 47, 36],
        _ => NONE,
    }
}

pub(super) fn diff_text(kind: DiffKind, colors: ChromeColors) -> UiColor {
    match kind {
        DiffKind::Add => {
            if is_light(colors) {
                [26, 110, 48, 255]
            } else {
                [126, 214, 148, 255]
            }
        }
        DiffKind::Del => {
            if is_light(colors) {
                [176, 36, 34, 255]
            } else {
                [255, 140, 134, 255]
            }
        }
        DiffKind::Hunk => colors.accent,
        DiffKind::Meta => colors.muted,
        DiffKind::Context => colors.text,
    }
}

pub(super) fn status_color(status: char, colors: ChromeColors) -> UiColor {
    match status {
        'A' => diff_text(DiffKind::Add, colors),
        'D' => diff_text(DiffKind::Del, colors),
        'M' | 'R' | 'C' | 'T' => colors.accent,
        _ => colors.muted,
    }
}

pub(in crate::app) fn draw_right(
    scene: &mut UiScene,
    rect: Rect,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    card(scene, rect, colors, state.focus == Some(PanelFocus::Right));
    let layout = right_layout(rect, state.mode, state.list_len());
    for (r, mode) in layout.tabs {
        let active = state.mode == mode;
        if active || contains(r, pointer) {
            shape(
                scene,
                r,
                8.0,
                colors.surface,
                if active { colors.border } else { NONE },
            );
        }
        label(
            scene,
            [r[0] + 10.0, r[1], r[2] - 12.0, r[3]],
            if mode == RightMode::Changes {
                "Changes"
            } else {
                "Files"
            },
            12.0,
            if active { colors.text } else { colors.muted },
            active,
        );
    }
    let close = layout.close;
    if contains(close, pointer) {
        shape(scene, close, 6.0, colors.surface, NONE);
    }
    label(
        scene,
        [close[0] + 7.0, close[1], 16.0, close[3]],
        "×",
        15.0,
        colors.muted,
        false,
    );
    match state.mode {
        RightMode::Changes => draw_changes(scene, &layout, state, pointer, colors),
        RightMode::Files => draw_files(scene, &layout, state, pointer, colors),
    }
}

pub(super) fn row_chrome(
    scene: &mut UiScene,
    rect: Rect,
    selected: bool,
    keyed: bool,
    pointer: Point,
    colors: ChromeColors,
) {
    if selected || contains(rect, pointer) {
        shape(
            scene,
            rect,
            6.0,
            colors.surface,
            if keyed { colors.accent } else { NONE },
        );
    }
}

pub(super) fn draw_changes(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let changes = &state.changes;
    let branch = state
        .focused_row()
        .and_then(|r| r.branch.as_deref())
        .map_or(String::new(), |b| format!("  ·  {b}"));
    let title = if changes.repo.is_empty() {
        "No repository".to_owned()
    } else {
        format!(
            "{}{}  ·  {} changed",
            folder_name(&changes.repo),
            branch,
            changes.files.len()
        )
    };
    label(scene, layout.title, &title, 11.5, colors.muted, false);
    let keyed = state.focus == Some(PanelFocus::Right);
    if let Some(error) = &changes.error {
        label(
            scene,
            [layout.list[0], layout.list[1], layout.list[2], 36.0],
            error,
            11.5,
            colors.muted,
            false,
        );
        return;
    }
    if changes.files.is_empty() {
        let message = if changes.repo.is_empty() {
            "The focused pane is not in a git repository"
        } else if state.loading.is_some() {
            "Reading changes…"
        } else {
            "No changes in this repository"
        };
        label(
            scene,
            [layout.list[0], layout.list[1], layout.list[2], 20.0],
            message,
            12.0,
            colors.muted,
            false,
        );
        return;
    }
    let visible = layout.list_rows();
    for (n, file) in changes
        .files
        .iter()
        .enumerate()
        .skip(state.first)
        .take(visible)
    {
        let r = [
            layout.list[0],
            layout.list[1] + (n - state.first) as f32 * LIST_ROW,
            layout.list[2],
            LIST_ROW,
        ];
        row_chrome(scene, r, n == state.selected, keyed, pointer, colors);
        label(
            scene,
            [r[0] + 8.0, r[1], 14.0, r[3]],
            &file.status.to_string(),
            11.5,
            status_color(file.status, colors),
            true,
        );
        label(
            scene,
            [r[0] + 26.0, r[1], r[2] - 30.0, r[3]],
            &shorten_path(&file.path, (r[2] / 6.4) as usize),
            11.5,
            colors.text,
            n == state.selected,
        );
    }
    let body = layout.body;
    if body[3] < 40.0 {
        return;
    }
    shape(scene, body, 8.0, colors.canvas, colors.border);
    let Some(file) = state.selected_file() else {
        return;
    };
    label(
        scene,
        [body[0] + 8.0, body[1], body[2] - 16.0, 22.0],
        &format!("{}   ⏎ open in pane", file.path),
        11.0,
        colors.muted,
        true,
    );
    let lines = diff_lines(&changes.diff, &file.path);
    if lines.is_empty() {
        label(
            scene,
            [body[0] + 8.0, body[1] + 24.0, body[2] - 16.0, 18.0],
            "No text diff for this file",
            11.5,
            colors.muted,
            false,
        );
        return;
    }
    let light = is_light(colors);
    let rows = layout.diff_rows();
    for (i, (kind, text)) in lines.iter().skip(state.diff_first).take(rows).enumerate() {
        let r = [
            body[0] + 4.0,
            body[1] + 24.0 + i as f32 * DIFF_LINE,
            body[2] - 8.0,
            DIFF_LINE,
        ];
        let fill = diff_fill(*kind, light);
        if fill[3] > 0 {
            shape(scene, r, 2.0, fill, NONE);
        }
        label(
            scene,
            [r[0] + 3.0, r[1], r[2] - 6.0, r[3]],
            text,
            10.5,
            diff_text(*kind, colors),
            *kind == DiffKind::Hunk,
        );
    }
    if changes.truncated && state.diff_first + rows >= lines.len() {
        label(
            scene,
            [
                body[0] + 8.0,
                body[1] + body[3] - 18.0,
                body[2] - 16.0,
                16.0,
            ],
            "Diff cut short",
            10.5,
            colors.muted,
            false,
        );
    }
}

pub(super) fn draw_files(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let files = &state.files;
    label(
        scene,
        layout.title,
        &shorten_path(&files.dir, (layout.title[2] / 6.2) as usize),
        11.5,
        colors.muted,
        false,
    );
    if files.dir.is_empty() {
        label(
            scene,
            [layout.list[0], layout.list[1], layout.list[2], 20.0],
            "The focused pane has no folder yet",
            12.0,
            colors.muted,
            false,
        );
        return;
    }
    if files.denied {
        label(
            scene,
            [layout.list[0], layout.list[1], layout.list[2], 20.0],
            "This folder is not allowed for browsing",
            12.0,
            colors.text,
            true,
        );
        label(
            scene,
            [layout.list[0], layout.list[1] + 22.0, layout.list[2], 20.0],
            "⏎ allow it",
            12.0,
            colors.accent,
            false,
        );
        return;
    }
    if let Some(error) = &files.error {
        label(
            scene,
            [layout.list[0], layout.list[1], layout.list[2], 20.0],
            error,
            12.0,
            colors.muted,
            false,
        );
        return;
    }
    let keyed = state.focus == Some(PanelFocus::Right);
    let parent = usize::from(files.has_parent());
    let visible = layout.list_rows();
    for n in files.first..files.row_count().min(files.first + visible) {
        let r = [
            layout.list[0],
            layout.list[1] + (n - files.first) as f32 * LIST_ROW,
            layout.list[2],
            LIST_ROW,
        ];
        row_chrome(scene, r, n == files.selected, keyed, pointer, colors);
        let (glyph, name, dir) = if n < parent {
            ("↑", "..".to_owned(), true)
        } else {
            let e = &files.entries[n - parent];
            (if e.dir { "▸" } else { "·" }, e.name.clone(), e.dir)
        };
        label(
            scene,
            [r[0] + 8.0, r[1], 14.0, r[3]],
            glyph,
            11.5,
            if dir { colors.accent } else { colors.muted },
            false,
        );
        label(
            scene,
            [r[0] + 26.0, r[1], r[2] - 30.0, r[3]],
            &name,
            11.5,
            colors.text,
            dir,
        );
    }
    if files.entries.is_empty() {
        label(
            scene,
            [
                layout.list[0],
                layout.list[1] + LIST_ROW,
                layout.list[2],
                20.0,
            ],
            "Folder is empty",
            12.0,
            colors.muted,
            false,
        );
    }
}

/// The rectangles of the activity cards: one per section, from its header to the line before the
/// next header, with a small gap between cards.
pub(super) fn act_cards(lines: &[ActLine], spans: &[(usize, Rect)]) -> Vec<Rect> {
    let mut cards: Vec<Rect> = Vec::new();
    for &(index, rect) in spans {
        match (&lines[index], cards.last_mut()) {
            (ActLine::Header { .. }, _) | (_, None) => cards.push(rect),
            (_, Some(card)) => card[3] = rect[1] + rect[3] - card[1],
        }
    }
    let last = cards.len().saturating_sub(1);
    for (i, card) in cards.iter_mut().enumerate() {
        card[3] += if i == last { 3.0 } else { -4.0 };
    }
    cards
}
