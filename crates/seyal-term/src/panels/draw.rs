use super::*;

pub(super) fn is_light(colors: ChromeColors) -> bool {
    colors.canvas[0] > 128
}

pub(super) fn state_color(state: &str, colors: ChromeColors) -> UiColor {
    match state {
        "blocked" => colors.danger,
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

fn draw_workspace(
    scene: &mut UiScene,
    rect: Rect,
    workspace: &navigator::WorkspaceRow,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
    index: usize,
) {
    let keyed = state.focus == Some(PanelFocus::Sidebar) && state.sidebar_sel == index;
    if keyed || contains(rect, pointer) {
        shape(
            scene,
            rect,
            5.0,
            colors.surface,
            if keyed { colors.accent } else { NONE },
        );
    }
    let [x, y, w, h] = rect;
    if workspace.active {
        shape(
            scene,
            [x + 1.0, y + 8.0, 2.0, h - 16.0],
            1.0,
            colors.accent,
            NONE,
        );
    }
    let count_width = if workspace.tabs > 1 { 46.0 } else { 0.0 };
    label(
        scene,
        [x + 9.0, y, w - count_width - 38.0, h],
        &workspace.name,
        13.0,
        colors.text,
        workspace.active,
    );
    if workspace.tabs > 1 {
        label(
            scene,
            [x + w - 68.0, y, 48.0, h],
            &format!("{} tabs", workspace.tabs),
            10.5,
            colors.muted,
            false,
        );
    }
    if let Some(dot) = state.workspace_attention(&workspace.id) {
        draw_dot(
            scene,
            [x + w - 16.0, y + (h - 8.0) * 0.5, 8.0, 8.0],
            dot,
            colors,
        );
    }
}

pub(in crate::app) fn draw_sidebar(
    scene: &mut UiScene,
    rect: Rect,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let [x, y, w, h] = rect;
    shape(scene, rect, 8.0, colors.bar, NONE);
    shape(scene, [x + w - 1.0, y, 1.0, h], 0.0, colors.border, NONE);
    let (layout, lines) = state.activity_view(rect);
    let [hx, hy, hw, hh] = layout.header;
    if contains(layout.header, pointer) {
        shape(scene, layout.header, 7.0, colors.surface, NONE);
    }
    label(
        scene,
        [hx + 6.0, hy, hw - 28.0, hh],
        "Workspaces",
        13.0,
        colors.text,
        true,
    );
    label(
        scene,
        [hx + hw - 18.0, hy, 14.0, hh],
        "⌄",
        13.0,
        colors.muted,
        false,
    );
    if contains(layout.add, pointer) {
        shape(scene, layout.add, 7.0, colors.surface, NONE);
    }
    let [ax, ay, aw, ah] = layout.add;
    label(
        scene,
        [ax + 8.0, ay, aw - 8.0, ah],
        "+",
        16.0,
        colors.accent,
        true,
    );
    let count = state.navigator_len();
    if count == 0 {
        label(
            scene,
            layout.label,
            "No workspaces yet",
            11.0,
            colors.muted,
            false,
        );
    } else if let (Some((_, first)), Some((_, last))) = (layout.rows.first(), layout.rows.last())
        && count > layout.visible
    {
        let range = format!("{}–{} of {count}", first + 1, last + 1);
        label(scene, layout.label, &range, 10.5, colors.muted, false);
    }
    for &(mut r, index) in &layout.rows {
        let Some(entry) = state.navigator.get(index) else {
            continue;
        };
        let row = match entry {
            NavigatorRow::Workspace(workspace) => {
                draw_workspace(scene, r, workspace, state, pointer, colors, index);
                continue;
            }
            NavigatorRow::Tab(tab) => {
                let row = [r[0] + 12.0, r[1], r[2] - 12.0, r[3]];
                let keyed = state.focus == Some(PanelFocus::Sidebar) && state.sidebar_sel == index;
                if keyed || contains(row, pointer) {
                    shape(
                        scene,
                        row,
                        7.0,
                        colors.surface,
                        if keyed { colors.accent } else { NONE },
                    );
                }
                label(
                    scene,
                    [row[0] + 8.0, row[1], 14.0, row[3]],
                    if tab.active { "▾" } else { "▸" },
                    12.0,
                    colors.muted,
                    false,
                );
                label(
                    scene,
                    [row[0] + 24.0, row[1], row[2] - 32.0, row[3]],
                    &tab.name,
                    12.0,
                    colors.text,
                    tab.active,
                );
                continue;
            }
            NavigatorRow::Pane(i) => &state.rows[*i],
        };
        r[0] += 24.0;
        r[2] -= 24.0;
        let hot = contains(r, pointer);
        let keyed = state.focus == Some(PanelFocus::Sidebar) && state.sidebar_sel == index;
        if row.focused || hot || keyed {
            shape(
                scene,
                r,
                5.0,
                if row.focused {
                    std::array::from_fn(|i| {
                        ((u16::from(colors.surface[i]) * 4 + u16::from(colors.accent[i])) / 5) as u8
                    })
                } else {
                    colors.surface
                },
                if keyed { colors.accent } else { NONE },
            );
        }
        let [x, y, w, _] = r;
        match &row.agent {
            Some(a) => {
                let dot = state
                    .dot_for(&row.pane)
                    .unwrap_or_else(|| Dot::of(&a.state, false));
                draw_dot(scene, [x + 8.0, y + 8.0, 8.0, 8.0], dot, colors);
            }
            None => shape(
                scene,
                [x + 8.0, y + 8.0, 8.0, 8.0],
                4.0,
                colors.border,
                NONE,
            ),
        }
        label(
            scene,
            [x + 21.0, y + 2.0, w - 28.0, 17.0],
            &row.title,
            12.5,
            colors.text,
            row.focused,
        );
        match &row.agent {
            Some(agent) => {
                let chip_w = 62.0;
                label(
                    scene,
                    [x + 21.0, y + 17.0, w - 28.0 - chip_w, 15.0],
                    &format!("{} · {}", agent.name, state_text(&agent.state)),
                    11.0,
                    state_color(&agent.state, colors),
                    false,
                );
                let observed = agent.source == "observed";
                let chip = [x + w - chip_w - 6.0, y + 18.0, chip_w, 14.0];
                shape(
                    scene,
                    chip,
                    7.5,
                    if observed { colors.canvas } else { NONE },
                    if observed {
                        colors.accent
                    } else {
                        colors.border
                    },
                );
                label(
                    scene,
                    [chip[0] + 6.0, chip[1], chip_w - 8.0, chip[3]],
                    evidence_text(&agent.source),
                    9.0,
                    if observed {
                        colors.accent
                    } else {
                        colors.muted
                    },
                    observed,
                );
            }
            None => label(
                scene,
                [x + 21.0, y + 17.0, w - 28.0, 15.0],
                &row.branch.as_ref().map_or_else(
                    || row.folder.clone(),
                    |branch| format!("{} · {branch}", row.folder),
                ),
                11.0,
                colors.muted,
                false,
            ),
        }
    }
    let [ax, ay, aw, ah] = layout.activity;
    // A thin rule separates the pane list from the activity block.
    if ah > 0.0 {
        shape(scene, [ax, ay - 4.0, aw, 1.0], 0.0, colors.border, NONE);
    }
    for (i, r) in visible_act_lines(&layout, lines.len()) {
        let line = &lines[i];
        let [x, y, w, h] = r;
        let clickable = line.click().is_some();
        let hot = clickable && contains(r, pointer);
        let keyed = state.focus == Some(PanelFocus::Sidebar) && state.sidebar_sel == count + i;
        let urgent = matches!(
            line,
            ActLine::Agent {
                dot: Dot::Blocked,
                ..
            }
        );
        if hot || urgent || keyed {
            shape(
                scene,
                r,
                7.0,
                if hot || keyed { colors.surface } else { NONE },
                if keyed {
                    colors.accent
                } else if urgent {
                    colors.danger
                } else {
                    NONE
                },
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
                let mark = if *open { "⌄" } else { "›" };
                label(
                    scene,
                    [x + 4.0, y, 14.0, h],
                    mark,
                    12.0,
                    colors.muted,
                    false,
                );
                label(
                    scene,
                    [x + 18.0, y, w - 60.0, h],
                    name,
                    12.0,
                    colors.text,
                    true,
                );
                if *alert > 0 {
                    label(
                        scene,
                        [x + 18.0 + 62.0, y, w - 62.0 - 18.0 - 34.0, h],
                        &format!("{alert} need you"),
                        11.0,
                        colors.danger,
                        true,
                    );
                }
                if *count > 0 {
                    shape(
                        scene,
                        [x + w - 28.0, y + 3.0, 24.0, h - 6.0],
                        8.0,
                        colors.canvas,
                        NONE,
                    );
                    label(
                        scene,
                        [x + w - 24.0, y, 20.0, h],
                        &count.to_string(),
                        11.0,
                        colors.text,
                        false,
                    );
                }
            }
            ActLine::Agent {
                name, dot, depth, ..
            } => {
                let ind = 10.0 + f32::from(*depth) * 12.0;
                draw_dot(scene, [x + ind, y + h * 0.5 - 4.0, 8.0, 8.0], *dot, colors);
                let word = dot.word();
                let word_w = 62.0;
                label(
                    scene,
                    [x + ind + 16.0, y, w - ind - 16.0 - word_w - 6.0, h],
                    name,
                    12.0,
                    colors.text,
                    *dot == Dot::Blocked,
                );
                label(
                    scene,
                    [x + w - word_w - 6.0, y, word_w, h],
                    word,
                    10.5,
                    if *dot == Dot::Blocked {
                        colors.danger
                    } else {
                        colors.muted
                    },
                    *dot == Dot::Blocked,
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
    for &(r, action) in &layout.actions {
        let hot = contains(r, pointer);
        shape(
            scene,
            r,
            8.0,
            if hot { colors.surface } else { colors.canvas },
            colors.border,
        );
        label(
            scene,
            [r[0] + 8.0, r[1], r[2] - 12.0, r[3]],
            action.label(),
            11.5,
            if hot { colors.text } else { colors.muted },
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
