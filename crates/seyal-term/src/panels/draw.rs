use super::*;
use crate::app::chrome::{Icon, icon};
use crate::app::tween::Surface;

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
            if selected { selection } else { colors.surface },
            if keyed { colors.accent } else { NONE },
        );
    }
}

/// The soft card behind the selected workspace: a tinted fill with a faint accent edge.
fn workspace_card(scene: &mut UiScene, rect: Rect, colors: ChromeColors) {
    let mut edge = colors.accent;
    edge[3] = edge[3].min(90);
    shape(
        scene,
        rect,
        colors.metrics.radius + 4.0,
        colors.workspace_selection,
        edge,
    );
}

/// The filled chip behind the selected tab or pane, a little shorter than its row slot.
fn child_chip(scene: &mut UiScene, [x, y, w, h]: Rect, colors: ChromeColors) {
    shape(
        scene,
        [x, y + 2.0, w, h - 4.0],
        colors.metrics.radius + 2.0,
        colors.selection,
        NONE,
    );
}

fn disclosure(scene: &mut UiScene, x: f32, y: f32, expanded: bool, color: UiColor) {
    let kind = if expanded {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    icon(scene, [x, y], kind, color);
}

pub(super) fn draw_workspace(
    scene: &mut UiScene,
    rect: Rect,
    workspace: &navigator::WorkspaceRow,
    state: &PanelsState,
    appearance: &crate::app::appearance::Appearance,
    colors: ChromeColors,
) {
    let [x, y, w, h] = rect;
    let overview = state.tree_depth == TreeDepth::Workspaces;
    let title_size = colors.metrics.sidebar_title_size();
    let title_height = if overview { title_size + 9.0 } else { h };
    let mid = y + title_height * 0.5;
    let swatch = workspace
        .color
        .unwrap_or_else(|| colors.workspace_color(workspace.index));
    icon(
        scene,
        [x + ROW_ICON_X, mid],
        if workspace.expanded {
            Icon::FolderOpen
        } else {
            Icon::FolderClosed
        },
        swatch,
    );
    let layout = workspace_row_layout(
        [x, y, w, title_height],
        workspace.tab_count,
        title_size,
        !overview && workspace.tab_count > 0,
    );
    if layout.disclosure[2] >= 10.0 {
        disclosure(
            scene,
            layout.disclosure[0] + layout.disclosure[2] * 0.5,
            mid,
            workspace.expanded,
            colors.sidebar_muted,
        );
    }
    // One dot per distinct state among the panes, ending where the disclosure or count begins. The
    // overview rows say the state in words instead.
    let dot_pitch = 10.0;
    let dots = if overview || !appearance.show_status {
        &[][..]
    } else {
        &workspace.states[..]
    };
    let dots_right = if layout.count[2] > 0.0 {
        layout.count[0]
    } else {
        x + w - 7.0
    } - 5.0;
    let mut title = layout.title;
    let room = (title[2] - 24.0).max(0.0);
    let shown = dots.len().min((room / dot_pitch) as usize);
    for (i, status) in dots.iter().take(shown).enumerate() {
        status_dot(
            scene,
            dots_right - 3.5 - (shown - 1 - i) as f32 * dot_pitch,
            mid,
            *status,
            colors,
        );
    }
    title[2] = (title[2] - shown as f32 * dot_pitch).max(0.0);
    name_label(
        scene,
        title,
        &workspace.name,
        title_size,
        colors.sidebar_text,
        true,
    );
    label(
        scene,
        layout.count,
        &workspace.tab_count.to_string(),
        colors.metrics.text_size - 1.0,
        colors.sidebar_muted,
        false,
    );
    if !overview {
        return;
    }
    let subtitle_height = colors.metrics.text_size + 1.0;
    let mut subtitle = [
        layout.title[0],
        y + title_height - 1.0,
        x + w - layout.title[0] - 8.0,
        subtitle_height,
    ];
    if appearance.show_cwd
        && let Some(detail) = state.workspace_detail(workspace)
    {
        label(
            scene,
            subtitle,
            &detail,
            colors.metrics.text_size - 1.0,
            colors.sidebar_muted,
            false,
        );
        subtitle[1] += subtitle_height;
    }
    if appearance.show_status
        && let Some(status) = workspace.status
    {
        status_dot(
            scene,
            subtitle[0] + 3.5,
            subtitle[1] + subtitle[3] * 0.5,
            status,
            colors,
        );
        subtitle[0] += 12.0;
        subtitle[2] -= 12.0;
        label(
            scene,
            subtitle,
            &status.label(),
            colors.metrics.text_size - 1.0,
            colors.sidebar_text,
            false,
        );
    }
}

fn trailing_count(
    scene: &mut UiScene,
    [x, y, w, h]: Rect,
    text: &str,
    colors: ChromeColors,
    inset: f32,
) {
    let size = colors.metrics.text_size - 2.0;
    let width = text.chars().count() as f32 * size * 0.6;
    label(
        scene,
        [x + w - inset - width, y, width, h],
        text,
        size,
        colors.sidebar_muted,
        false,
    );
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

fn status_dot(scene: &mut UiScene, x: f32, y: f32, status: Status, colors: ChromeColors) {
    // Background work is a hollow ring, so it differs from the filled dots without colour.
    if matches!(status, Status::Background(_)) {
        shape(
            scene,
            [x - 3.5, y - 3.5, 7.0, 7.0],
            3.5,
            NONE,
            colors.status_color(status),
        );
        return;
    }
    shape(
        scene,
        [x - 3.5, y - 3.5, 7.0, 7.0],
        3.5,
        colors.status_color(status),
        NONE,
    );
}

pub(in crate::app) fn draw_sidebar(
    scene: &mut UiScene,
    rect: Rect,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
    slide: &dyn Fn(Surface, &str, Rect) -> Rect,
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
    if state.tree_depth == TreeDepth::Workspaces && h > SIDEBAR_FOOTER * 2.0 {
        let top = y + h - SIDEBAR_FOOTER;
        shape(
            scene,
            [x + 12.0, top + SIDEBAR_FOOTER * 0.5 - 3.5, 7.0, 7.0],
            3.5,
            NONE,
            colors.sidebar_muted,
        );
        label(
            scene,
            [x + 24.0, top, w - 31.0, SIDEBAR_FOOTER],
            "Local machine",
            text_size - 2.0,
            colors.sidebar_muted,
            false,
        );
    }
    let (layout, lines) = state.activity_view(rect);
    let [hx, hy, hw, hh] = layout.header;
    label(
        scene,
        [hx + 5.0, hy, hw - 5.0, hh],
        "Workspaces",
        colors.metrics.sidebar_title_size() + 1.0,
        colors.sidebar_text,
        true,
    );
    if contains(layout.add, pointer) {
        shape(
            scene,
            layout.add,
            colors.metrics.radius,
            colors.selection,
            NONE,
        );
    }
    let [ax, ay, aw, ah] = layout.add;
    icon(
        scene,
        [ax + aw * 0.5, ay + ah * 0.5],
        Icon::Add,
        colors.sidebar_text,
    );
    let count = state.navigator_len();
    if count == 0 {
        label(
            scene,
            layout.label,
            "No workspaces yet",
            text_size - 1.0,
            colors.sidebar_muted,
            false,
        );
    }
    // The selection slides under every row's text, so it is drawn before any of it.
    for &(row_rect, index) in &layout.rows {
        let Some(entry) = state.navigator.get(index) else {
            continue;
        };
        let indent = match entry {
            NavigatorRow::Workspace(_) => 0.0,
            NavigatorRow::Tab(_) => SIDEBAR_DEPTH_INSET,
            NavigatorRow::Pane(_) => 2.0 * SIDEBAR_DEPTH_INSET,
        };
        let r = [
            row_rect[0] + indent,
            row_rect[1],
            row_rect[2] - indent,
            row_rect[3],
        ];
        match entry {
            NavigatorRow::Workspace(workspace) if workspace.active => {
                workspace_card(
                    scene,
                    slide(Surface::WorkspaceSelection, &workspace.id, r),
                    colors,
                );
            }
            // With panes listed, the focused pane carries the selection; the tab only does
            // while it is collapsed.
            NavigatorRow::Tab(tab) if tab.active && !tab.expanded => {
                child_chip(scene, slide(Surface::TabRowSelection, &tab.id, r), colors);
            }
            NavigatorRow::Pane(pane) if pane.focused => {
                child_chip(scene, slide(Surface::PaneRowSelection, &pane.id, r), colors);
            }
            _ => {}
        }
    }
    for &(row_rect, index) in &layout.rows {
        let Some(entry) = state.navigator.get(index) else {
            continue;
        };
        let keyed = state.focus == Some(PanelFocus::Sidebar) && state.sidebar_sel == index;
        let indent = match entry {
            NavigatorRow::Workspace(_) => 0.0,
            NavigatorRow::Tab(_) => SIDEBAR_DEPTH_INSET,
            NavigatorRow::Pane(_) => 2.0 * SIDEBAR_DEPTH_INSET,
        };
        let [x, y, w, h] = row_rect;
        let (x, w) = (x + indent, w - indent);
        let r = [x, y, w, h];
        let mid = y + h * 0.5;
        match entry {
            NavigatorRow::Workspace(workspace) => {
                highlight(
                    scene,
                    r,
                    false,
                    keyed,
                    pointer,
                    colors,
                    colors.workspace_selection,
                );
                draw_workspace(scene, r, workspace, state, appearance, colors);
            }
            NavigatorRow::Tab(tab) => {
                // With panes listed, the focused pane carries the selection; the tab only does
                // while it is collapsed.
                highlight(scene, r, false, keyed, pointer, colors, colors.surface);
                if state.tree_depth == TreeDepth::Panes && tab.pane_count > 0 {
                    disclosure(
                        scene,
                        x + SIDEBAR_CHEVRON,
                        mid,
                        tab.expanded,
                        colors.sidebar_muted,
                    );
                }
                icon(
                    scene,
                    [x + 27.0, mid],
                    Icon::TabLayout,
                    colors.sidebar_muted,
                );
                let status = tab.status.filter(|_| appearance.show_status);
                let inset = if status.is_some() { 17.0 } else { 7.0 };
                let count = tab.pane_count.to_string();
                name_label(
                    scene,
                    [x + 36.0, y, w - 49.0 - inset, h],
                    &tab.title,
                    text_size + 1.0,
                    if tab.active {
                        colors.sidebar_text
                    } else {
                        colors.sidebar_muted
                    },
                    tab.active,
                );
                trailing_count(scene, r, &count, colors, inset);
                if let Some(status) = status {
                    status_dot(scene, x + w - 7.0, mid, status, colors);
                }
            }
            NavigatorRow::Pane(pane) => {
                highlight(scene, r, false, keyed, pointer, colors, colors.surface);
                if pane.focused {
                    shape(
                        scene,
                        [x + 1.0, y + 6.0, 2.0, h - 12.0],
                        1.0,
                        pane.workspace_color
                            .unwrap_or_else(|| colors.workspace_color(pane.workspace_index)),
                        NONE,
                    );
                }
                icon(scene, [x + 12.0, mid], Icon::Terminal, colors.sidebar_muted);
                let status = pane.status.filter(|_| appearance.show_status);
                let title = pane.label(appearance.show_cwd);
                let process = pane.process.as_deref().filter(|process| {
                    appearance.show_process && !title.eq_ignore_ascii_case(process)
                });
                let info = match (process, status) {
                    (Some(process), Some(status)) => {
                        Some(format!("{process} · {}", status.label()))
                    }
                    (Some(process), None) => Some(process.to_owned()),
                    (None, Some(status)) => Some(status.label().to_owned()),
                    (None, None) => None,
                };
                let inset = 25.0;
                let text_width = w - inset - 16.0;
                let title_rect = if info.is_some() {
                    [x + inset, y + 1.0, text_width, h * 0.5]
                } else {
                    [x + inset, y, text_width, h]
                };
                label(
                    scene,
                    title_rect,
                    title,
                    text_size,
                    if pane.focused {
                        colors.sidebar_text
                    } else {
                        colors.sidebar_muted
                    },
                    pane.focused,
                );
                if let Some(info) = info {
                    label(
                        scene,
                        [x + inset, mid, text_width, h * 0.5 - 1.0],
                        &info,
                        text_size - 1.0,
                        colors.sidebar_muted,
                        false,
                    );
                }
                if let Some(status) = status {
                    status_dot(scene, x + w - 7.0, mid, status, colors);
                }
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
                    state.navigator.iter().find_map(|row| match row {
                        NavigatorRow::Workspace(w) if w.id == place.workspace => {
                            Some(w.name.as_str())
                        }
                        _ => None,
                    })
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
            SidebarMenuAction::CloseWorkspace
                | SidebarMenuAction::CopyWorkspaceId
                | SidebarMenuAction::NewWorkspace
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
            menu.labels
                .get(index)
                .filter(|text| !text.is_empty())
                .map_or(action.label(), String::as_str),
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
