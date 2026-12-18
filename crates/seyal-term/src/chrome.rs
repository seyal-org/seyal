use super::{
    App, Overlay, PaneView, Value, active_workspace_tabs,
    appearance::{HeaderDensity, PaneSignals, Status},
    gpu::{Motion, UiColor, UiScene, UiShape, UiText},
    scene::{
        HEADER_HEIGHT, PANE_CONTROL_COUNT, PANE_CONTROL_SIZE, Point, Rect, TITLE_HEIGHT, contains,
        pane_control_columns,
    },
    tabstrip::{CLOSE_SIZE, TAB_GAP, TAB_MAX_WIDTH, tab_title},
    tween,
};
use seyal_protocol::screen::Rgb;

pub(super) use super::appearance::ChromeColors;

#[cfg(any(feature = "embedded", test))]
impl ChromeColors {
    pub(crate) fn new(Rgb(r, g, b): Rgb, high_contrast: bool) -> Self {
        super::appearance::Appearance::default().colors(
            u16::from(r) + u16::from(g) + u16::from(b) <= 400,
            high_contrast,
        )
    }
}

pub(super) fn rgb(Rgb(r, g, b): Rgb) -> UiColor {
    [r, g, b, 255]
}

pub(super) fn shape(scene: &mut UiScene, rect: Rect, radius: f32, fill: UiColor, border: UiColor) {
    if rect[2] > 0.0 && rect[3] > 0.0 {
        scene.shape(UiShape {
            rect,
            fill,
            border,
            radii: [radius; 4],
            ..Default::default()
        });
    }
}

pub(super) fn label(
    scene: &mut UiScene,
    rect: Rect,
    text: &str,
    size: f32,
    color: UiColor,
    weight: bool,
) {
    label_with(scene, rect, text, size, color, weight, false);
}

/// A label that elides its middle, for names whose end tells them apart.
pub(super) fn name_label(
    scene: &mut UiScene,
    rect: Rect,
    text: &str,
    size: f32,
    color: UiColor,
    weight: bool,
) {
    label_with(scene, rect, text, size, color, weight, true);
}

fn label_with(
    scene: &mut UiScene,
    rect: Rect,
    text: &str,
    size: f32,
    color: UiColor,
    weight: bool,
    ellipsize_middle: bool,
) {
    if rect[2] > 0.0 && rect[3] > 0.0 && !text.is_empty() {
        scene.text(UiText {
            rect,
            text: text.to_owned(),
            color,
            size,
            weight,
            ellipsize_middle,
            ..Default::default()
        });
    }
}

const NONE: UiColor = [0; 4];
const PALETTE_WIDTH: f32 = 184.0;
const PALETTE_MIN_TEXT_WIDTH: f32 = 150.0;
pub(super) const LOCAL_HOST: &str = if cfg!(target_os = "macos") {
    "This Mac"
} else {
    "Local"
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Icon {
    Sidebar,
    Terminal,
    TabLayout,
    FolderClosed,
    FolderOpen,
    ChevronRight,
    ChevronDown,
    Attention,
    Search,
    PanelRight,
    Add,
    Overflow,
    SplitRight,
    SplitDown,
    Zoom,
    Restore,
    Close,
}

pub(super) fn icon(scene: &mut UiScene, center: Point, kind: Icon, color: UiColor) {
    let [x, y] = center;
    let frame = |scene: &mut UiScene, w: f32, h: f32| {
        shape(scene, [x - w / 2.0, y - h / 2.0, w, h], 2.5, NONE, color);
    };
    let bar = |scene: &mut UiScene, [dx, dy, w, h]: Rect| {
        shape(scene, [x + dx, y + dy, w, h], 0.6, color, NONE);
    };
    let dot = |scene: &mut UiScene, dx, dy, r| {
        shape(
            scene,
            [x + dx - r, y + dy - r, r * 2.0, r * 2.0],
            r,
            color,
            NONE,
        );
    };
    let diagonal = |scene: &mut UiScene, x0: f32, y0: f32, x1: f32, y1: f32| {
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).ceil() as usize;
        for step in 0..=steps {
            let t = step as f32 / steps.max(1) as f32;
            dot(scene, x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, 0.85);
        }
    };
    match kind {
        Icon::Sidebar | Icon::PanelRight | Icon::SplitRight | Icon::SplitDown => {
            frame(scene, 14.0, 12.0);
            match kind {
                Icon::Sidebar => bar(scene, [-3.0, -5.0, 1.25, 10.0]),
                Icon::PanelRight => bar(scene, [2.0, -5.0, 1.25, 10.0]),
                Icon::SplitRight => bar(scene, [-0.6, -5.0, 1.25, 10.0]),
                _ => bar(scene, [-6.0, -0.6, 12.0, 1.25]),
            }
        }
        Icon::ChevronRight => {
            diagonal(scene, -2.0, -4.0, 2.0, 0.0);
            diagonal(scene, 2.0, 0.0, -2.0, 4.0);
        }
        Icon::ChevronDown => {
            diagonal(scene, -4.0, -2.0, 0.0, 2.0);
            diagonal(scene, 0.0, 2.0, 4.0, -2.0);
        }
        Icon::TabLayout => {
            bar(scene, [-6.0, -5.0, 12.0, 3.2]);
            bar(scene, [-6.0, -0.7, 5.5, 5.7]);
            bar(scene, [0.5, -0.7, 5.5, 5.7]);
        }
        Icon::FolderClosed => {
            shape(scene, [x - 7.5, y - 6.0, 6.5, 4.0], 1.4, color, NONE);
            shape(scene, [x - 7.5, y - 4.0, 15.0, 10.5], 2.0, color, NONE);
        }
        Icon::FolderOpen => {
            let mut back = color;
            back[3] = (u16::from(back[3]) * 45 / 100) as u8;
            shape(scene, [x - 7.5, y - 6.0, 12.5, 11.5], 2.0, back, NONE);
            shape(scene, [x - 5.0, y - 2.0, 13.0, 8.5], 2.0, color, NONE);
        }
        Icon::Terminal => {
            frame(scene, 14.0, 12.0);
            diagonal(scene, -3.5, -2.0, -1.0, 0.0);
            diagonal(scene, -1.0, 0.0, -3.5, 2.0);
            bar(scene, [0.0, 1.0, 4.0, 1.2]);
        }
        Icon::Attention => {
            shape(scene, [x - 7.5, y - 5.0, 15.0, 10.0], 5.0, NONE, color);
            dot(scene, 0.0, 0.0, 2.0);
        }
        Icon::Search => {
            shape(scene, [x - 5.0, y - 5.0, 8.5, 8.5], 4.25, NONE, color);
            diagonal(scene, 2.0, 2.0, 5.0, 5.0);
        }
        Icon::Add => {
            bar(scene, [-5.0, -0.75, 10.0, 1.5]);
            bar(scene, [-0.75, -5.0, 1.5, 10.0]);
        }
        Icon::Overflow => {
            for dx in [-4.0, 0.0, 4.0] {
                dot(scene, dx, 0.0, 1.05);
            }
        }
        Icon::Zoom | Icon::Restore => {
            let (far, near): (f32, f32) = if kind == Icon::Zoom {
                (5.0, 0.75)
            } else {
                (3.25, 7.5)
            };
            for direction in [-1.0, 1.0] {
                let x0 = (direction * far).min(direction * near);
                let y0 = (-direction * far).min(-direction * near);
                let length = (far - near).abs() + 1.2;
                bar(scene, [x0 - 0.6, -direction * far - 0.6, length, 1.2]);
                bar(scene, [direction * far - 0.6, y0 - 0.6, 1.2, length]);
            }
        }
        Icon::Close => {
            diagonal(scene, -3.6, -3.6, 3.6, 3.6);
            diagonal(scene, 3.6, -3.6, -3.6, 3.6);
        }
    }
}

fn button(scene: &mut UiScene, rect: Rect, kind: Icon, hot: bool, colors: ChromeColors) {
    if hot {
        shape(scene, rect, 6.0, colors.surface, NONE);
    }
    icon(
        scene,
        [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
        kind,
        if hot { colors.text } else { colors.muted },
    );
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Tool {
    /// The tab overflow list.
    Sessions,
    Sidebar,
    Attention,
    Palette,
    /// The name of the active workspace: opens the list to switch to another.
    Workspace,
    Connections,
    Panel,
    NewTab,
    Tab(String),
    TabClose(String),
}

const CONTROL_Y: f32 = 5.0;
const CONTROL_HEIGHT: f32 = 26.0;
const NEW_TAB_WIDTH: f32 = 26.0;

pub(super) struct Toolbar {
    controls: Vec<(Rect, Tool)>,
    tabs: Vec<(Rect, usize, Value)>,
}

impl Toolbar {
    pub(crate) fn new(app: &App, width: f32) -> Self {
        let title_x = title_start(app);
        let right = width - 8.0;
        let pointer = app.logical_pointer();
        let mut controls = Vec::new();
        let mut slots = Vec::new();
        let mut tools_left = right;
        for tool in [Tool::Panel, Tool::Sidebar, Tool::Attention] {
            if tools_left - 28.0 >= title_x + 48.0 {
                tools_left -= 28.0;
                controls.push(([tools_left, CONTROL_Y, 28.0, CONTROL_HEIGHT], tool));
                tools_left -= 2.0;
            }
        }
        if tools_left - 82.0 >= width * 0.5 + PALETTE_MIN_TEXT_WIDTH * 0.5 + 8.0 {
            tools_left -= 82.0;
            controls.push((
                [tools_left, CONTROL_Y, 82.0, CONTROL_HEIGHT],
                Tool::Connections,
            ));
            tools_left -= 2.0;
        }
        let jump_width = PALETTE_WIDTH
            .min((tools_left - width * 0.5 - 6.0) * 2.0)
            .min((width * 0.5 - title_x - 58.0) * 2.0);
        if jump_width >= PALETTE_MIN_TEXT_WIDTH {
            controls.push((
                [(width - jump_width) * 0.5, 6.0, jump_width, 22.0],
                Tool::Palette,
            ));
        } else if tools_left - 28.0 >= title_x + 48.0 {
            controls.push((
                [tools_left - 28.0, CONTROL_Y, 28.0, CONTROL_HEIGHT],
                Tool::Palette,
            ));
        }
        // The workspace name sits where the app name was, as a switcher. It yields to the
        // jump box when the window is narrow.
        let name_room = (width - jump_width.max(0.0)) * 0.5 - title_x - 10.0;
        if name_room >= 72.0 && !app.active_workspace_name().is_empty() {
            let wanted = app.active_workspace_name().chars().count() as f32 * 7.4 + 70.0;
            controls.push((
                [
                    title_x - 6.0,
                    CONTROL_Y,
                    wanted.clamp(96.0, 230.0).min(name_room),
                    CONTROL_HEIGHT,
                ],
                Tool::Workspace,
            ));
        }
        let [tab_start, tab_y, tab_width, tab_height] = app.geometry().tab_strip();
        let tab_end = (tab_start + tab_width).min(width);
        let tab_control_y = tab_y + (tab_height - CONTROL_HEIGHT).max(0.0) * 0.5;
        let button = NEW_TAB_WIDTH + TAB_GAP;
        let tabs = active_workspace_tabs(&app.last_layout);
        let available = (tab_end - tab_start - button).max(0.0);
        // Many tabs shrink to a compact width (a third narrower) so more stay on screen.
        let metrics = app.appearance.metrics;
        let min_width = if tabs.len() > metrics.tab_compact_after {
            (metrics.tab_min_width * 0.65).max(44.0)
        } else {
            metrics.tab_min_width
        };
        let fit = |span: f32| ((span + TAB_GAP) / (min_width + TAB_GAP)) as usize;
        let overflow = tabs.len() > fit(available);
        let span = if overflow {
            available - button
        } else {
            available
        }
        .max(0.0);
        let count = if overflow {
            fit(span).max(1).min(tabs.len())
        } else {
            tabs.len()
        };
        let mut x = tab_start;
        if count > 0 && span >= min_width && tab_height >= CONTROL_HEIGHT {
            let active = tabs
                .iter()
                .position(|tab| tab["id"] == app.tab)
                .unwrap_or(0);
            let extra_tabs = count.saturating_sub(1) as f32;
            let usable = span - TAB_GAP * extra_tabs;
            let equal = (usable / count as f32).min(TAB_MAX_WIDTH);
            // The active tab always carries its close button. Give its title the spare width.
            // Every tab is the same width, selected or not: choosing one must not reflow the
            // others while its pill slides.
            let active_width = equal;
            let inactive_width = equal;
            let first = active.saturating_add(1).saturating_sub(count);
            for (index, tab) in tabs.iter().enumerate().skip(first).take(count) {
                let each = if tab["id"] == app.tab {
                    active_width
                } else {
                    inactive_width
                };
                let bounds = [x, tab_y, each, tab_height];
                if let Some(id) = tab["id"].as_str() {
                    // The close button shows on the active tab and the one under the pointer.
                    if tab["id"] == app.tab || contains(bounds, pointer) {
                        let close = [
                            x + each - CLOSE_SIZE - 6.0,
                            tab_y + (tab_height - CLOSE_SIZE) * 0.5,
                            CLOSE_SIZE,
                            CLOSE_SIZE,
                        ];
                        controls.push((close, Tool::TabClose(id.to_owned())));
                    }
                    controls.push((bounds, Tool::Tab(id.to_owned())));
                }
                slots.push((bounds, index, tab.clone()));
                x += each + TAB_GAP;
            }
        }
        if overflow && x + NEW_TAB_WIDTH <= tab_end && tab_height >= CONTROL_HEIGHT {
            controls.push((
                [x, tab_control_y, NEW_TAB_WIDTH, CONTROL_HEIGHT],
                Tool::Sessions,
            ));
            x += button;
        }
        if x + NEW_TAB_WIDTH <= tab_end && tab_height >= CONTROL_HEIGHT {
            controls.push((
                [x, tab_control_y, NEW_TAB_WIDTH, CONTROL_HEIGHT],
                Tool::NewTab,
            ));
        }
        Self {
            controls,
            tabs: slots,
        }
    }

    /// Where the visible tabs are, left to right.
    pub(crate) fn tab_slots(&self) -> Vec<(Rect, String)> {
        self.tabs
            .iter()
            .filter_map(|(rect, _, tab)| Some((*rect, tab["id"].as_str()?.to_owned())))
            .collect()
    }

    pub(crate) fn rect_of(&self, wanted: &Tool) -> Option<Rect> {
        self.controls
            .iter()
            .find_map(|(rect, tool)| (tool == wanted).then_some(*rect))
    }

    pub(crate) fn hit(&self, pointer: Point) -> Option<&Tool> {
        self.controls
            .iter()
            .find_map(|(rect, tool)| contains(*rect, pointer).then_some(tool))
    }

    pub(crate) fn draw(&self, scene: &mut UiScene, app: &App, width: f32, colors: ChromeColors) {
        let geometry = app.geometry();
        shape(
            scene,
            [0.0, 0.0, width, TITLE_HEIGHT],
            0.0,
            colors.bar,
            NONE,
        );
        let title_x = title_start(app);
        if !self
            .controls
            .iter()
            .any(|(_, tool)| *tool == Tool::Workspace)
        {
            label(
                scene,
                [title_x, 0.0, 52.0, TITLE_HEIGHT],
                "Seyal",
                colors.metrics.text_size,
                colors.text,
                true,
            );
        }
        shape(scene, geometry.tab_strip_fill(), 0.0, colors.bar, NONE);
        draw_bottom_margin(scene, geometry.status_line(), colors);
        if app.snapshot_mode {
            for (index, fill) in [[255, 95, 87, 255], [254, 188, 46, 255], [40, 200, 64, 255]]
                .into_iter()
                .enumerate()
            {
                shape(
                    scene,
                    [9.5 + index as f32 * 15.5, 11.5, 10.0, 10.0],
                    5.0,
                    fill,
                    NONE,
                );
            }
        }
        let pointer = app.logical_pointer();
        for &(rect, ref tool) in &self.controls {
            let hot = contains(rect, pointer);
            let kind = match tool {
                Tool::Sidebar => Icon::Sidebar,
                Tool::Sessions => Icon::Overflow,
                Tool::Connections => {
                    if hot {
                        shape(scene, rect, colors.metrics.radius, colors.surface, NONE);
                    }
                    label(
                        scene,
                        [rect[0] + 7.0, rect[1], rect[2] - 13.0, rect[3]],
                        "Connections",
                        colors.metrics.text_size - 1.0,
                        colors.text,
                        false,
                    );
                    continue;
                }
                Tool::Attention => {
                    let count = app.attention_count();
                    let on = hot || app.overlay == Overlay::Bell;
                    button(scene, rect, Icon::Attention, on, colors);
                    if count > 0 {
                        let text = if count > 9 {
                            "9+".to_owned()
                        } else {
                            count.to_string()
                        };
                        let pill = [rect[0] + rect[2] - 9.0, rect[1] - 2.0, 15.0, 14.0];
                        shape(scene, pill, 7.0, colors.accent, colors.bar);
                        label(
                            scene,
                            [pill[0] + 3.0, pill[1], pill[2] - 3.0, pill[3]],
                            &text,
                            9.0,
                            colors.canvas,
                            true,
                        );
                    }
                    continue;
                }
                Tool::Palette if rect[2] >= PALETTE_MIN_TEXT_WIDTH => {
                    let [x, y, w, h] = rect;
                    shape(
                        scene,
                        rect,
                        colors.metrics.radius,
                        colors.surface,
                        if hot || app.overlay == Overlay::Palette {
                            colors.accent
                        } else {
                            colors.border
                        },
                    );
                    icon(scene, [x + 14.0, y + h * 0.5], Icon::Search, colors.muted);
                    label(
                        scene,
                        [x + 23.0, y, w - 73.0, h],
                        "Jump to anything",
                        10.0,
                        colors.muted,
                        false,
                    );
                    scene.text(UiText {
                        rect: [x + w - 56.0, y, 44.0, h],
                        text: if cfg!(target_os = "macos") {
                            "⌘⇧P"
                        } else {
                            "Ctrl+⇧P"
                        }
                        .into(),
                        size: 10.0,
                        color: colors.muted,
                        align_right: true,
                        ..Default::default()
                    });
                    continue;
                }
                Tool::Workspace => {
                    draw_workspace_switcher(scene, app, rect, hot, colors);
                    continue;
                }
                Tool::Palette => Icon::Search,
                Tool::Panel => Icon::PanelRight,
                Tool::NewTab => Icon::Add,
                Tool::Tab(_) | Tool::TabClose(_) => continue,
            };
            let selected = match tool {
                Tool::Sidebar => app.panels.sidebar_on,
                Tool::Panel => app.panels.right_shown(),
                Tool::Sessions => app.overlay == Overlay::Sessions,
                _ => false,
            };
            button(scene, rect, kind, hot || selected, colors);
        }
        let workspace_color = app.active_workspace_color(colors);
        // The tabs sit in one soft rounded capsule, with a raised pill on the selected one.
        if let (Some(first), Some(last)) = (self.tabs.first(), self.tabs.last()) {
            let (a, b) = (first.0, last.0);
            let capsule = [
                a[0] - 3.0,
                a[1] + 2.0,
                b[0] + b[2] - a[0] + 6.0,
                (a[3] - 4.0).max(0.0),
            ];
            shape(
                scene,
                capsule,
                (capsule[3] * 0.5).min(14.0),
                tween::mix_color(colors.bar, colors.text, 0.09),
                NONE,
            );
        }
        // Every fill first, then every title: a sliding pill must never cover a title.
        for pass in 0..3 {
            for (rect, index, tab) in &self.tabs {
                let [x, y, w, h] = *rect;
                let active = tab["id"] == app.tab;
                let hot = contains(*rect, pointer);
                let status = tab["id"]
                    .as_str()
                    .and_then(|id| app.panels.tab_status(id))
                    .filter(|_| app.appearance.show_status);
                let title = tab_title(tab, *index);
                let drop = app
                    .drop_preview
                    .as_ref()
                    .is_some_and(|(target, edge)| tab["id"] == *target && edge == "tab");
                if pass == 0 {
                    // Every tab is its own outlined pill, a step stronger under the pointer.
                    shape(
                        scene,
                        pill(*rect),
                        PILL_RADIUS,
                        if hot {
                            tween::mix_color(colors.bar, colors.text, 0.12)
                        } else {
                            tween::mix_color(colors.bar, colors.text, 0.04)
                        },
                        tween::mix_color(colors.bar, colors.border, 0.7),
                    );
                }
                if pass == 1 {
                    // The selected tab's pill and stripe slide from the previously selected tab.
                    let selected = active.then(|| {
                        app.tween(
                            tween::Surface::TabSelection,
                            tab["id"].as_str().unwrap_or_default(),
                            *rect,
                            tween::SELECTION,
                        )
                    });
                    if drop || active {
                        shape(
                            scene,
                            pill(selected.unwrap_or(*rect)),
                            PILL_RADIUS,
                            colors.surface,
                            if drop {
                                colors.accent
                            } else if active {
                                colors.border
                            } else {
                                NONE
                            },
                        );
                    }
                    // Settled, the selected tab has only its full stripe; while sliding, the tab it
                    // left or is reaching shows the dimmed one underneath.
                    if selected != Some(*rect) {
                        let (stripe, stripe_color) =
                            tab_stripe(pill(*rect), false, workspace_color, colors);
                        shape(scene, stripe, 1.0, stripe_color, NONE);
                    }
                    if let Some(slid) = selected {
                        let (stripe, stripe_color) =
                            tab_stripe(pill(slid), true, workspace_color, colors);
                        shape(scene, stripe, 1.0, stripe_color, NONE);
                    }
                    if let Some(status) = status {
                        shape(
                            scene,
                            [x + 11.0, y + h * 0.5 - 3.5, 7.0, 7.0],
                            3.5,
                            // Background work is a hollow ring: it does not need the person.
                            if matches!(status, Status::Background(_)) {
                                NONE
                            } else {
                                colors.status_color(status)
                            },
                            if matches!(status, Status::Background(_)) {
                                colors.status_color(status)
                            } else {
                                NONE
                            },
                        );
                    }
                }
                if pass == 2 {
                    // Plain text, with the status dot only when the tab has a verified status.
                    let label_inset = if status.is_some() { 28.0 } else { 16.0 };
                    let reserve = if active || hot {
                        CLOSE_SIZE + 10.0
                    } else {
                        8.0
                    };
                    name_label(
                        scene,
                        [x + label_inset, y, (w - label_inset - reserve).max(0.0), h],
                        &title,
                        colors.metrics.text_size,
                        colors.text,
                        active,
                    );
                }
            }
        }
        for &(rect, ref tool) in &self.controls {
            if matches!(tool, Tool::TabClose(_)) {
                let hot = contains(rect, pointer);
                if hot {
                    shape(scene, rect, 5.0, colors.canvas, NONE);
                }
                icon(
                    scene,
                    [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
                    Icon::Close,
                    if hot { colors.text } else { colors.muted },
                );
            }
        }
    }
}

/// The workspace name with a chevron, and one small pill summarising every other workspace:
/// the count of those that need you or failed, else a quiet "+N". Details are in the list.
fn draw_workspace_switcher(
    scene: &mut UiScene,
    app: &App,
    rect: Rect,
    hot: bool,
    colors: ChromeColors,
) {
    use super::panels::NavigatorRow;
    let [x, y, w, h] = rect;
    if hot || app.overlay == Overlay::Palette {
        shape(
            scene,
            rect,
            colors.metrics.radius + 2.0,
            colors.surface,
            NONE,
        );
    }
    let others: Vec<_> = app
        .panels
        .navigator
        .iter()
        .filter_map(|row| match row {
            NavigatorRow::Workspace(workspace) if !workspace.active => Some(workspace),
            _ => None,
        })
        .collect();
    let urgent = others
        .iter()
        .filter(|workspace| {
            workspace
                .states
                .iter()
                .any(|status| status.needs_you() || *status == Status::Failed)
        })
        .count();
    let top = others
        .iter()
        .flat_map(|workspace| workspace.states.iter().copied())
        .max_by_key(|status| status.priority());
    let pill_width = if others.is_empty() { 0.0 } else { 30.0 };
    let name = app.active_workspace_name();
    name_label(
        scene,
        [x + 8.0, y, (w - 34.0 - pill_width).max(0.0), h],
        &name,
        colors.metrics.text_size + 1.0,
        colors.text,
        true,
    );
    icon(
        scene,
        [x + w - 12.0, y + h * 0.5],
        Icon::ChevronDown,
        colors.muted,
    );
    if !others.is_empty() {
        let pill = [
            x + w - 22.0 - pill_width,
            y + (h - 18.0) * 0.5,
            pill_width,
            18.0,
        ];
        shape(
            scene,
            pill,
            9.0,
            tween::mix_color(colors.bar, colors.text, 0.08),
            NONE,
        );
        let dot = top.map_or(colors.muted, |status| colors.status_color(status));
        shape(
            scene,
            [pill[0] + 7.0, pill[1] + 5.0, 8.0, 8.0],
            4.0,
            dot,
            NONE,
        );
        let text = if urgent > 0 {
            urgent.to_string()
        } else {
            format!("+{}", others.len().min(99))
        };
        label(
            scene,
            [pill[0] + 17.0, pill[1], pill[2] - 17.0, pill[3]],
            &text,
            colors.metrics.text_size - 1.5,
            colors.muted,
            true,
        );
    }
}

const PILL_RADIUS: f32 = 11.0;

pub(super) fn tab_stripe_size(w: f32, h: f32, colors: ChromeColors) -> (f32, f32) {
    ((w * 0.4).min(28.0), stripe_thickness(colors).min(h))
}

/// The raised pill inside a tab's slot: inset so neighbours and the capsule show around it.
fn pill([x, y, w, h]: Rect) -> Rect {
    [x, y + 4.0, w, (h - 8.0).max(0.0)]
}

/// The stripe along the top of a tab (see `stripe_thickness`), in the workspace colour: full strength on the
/// active tab and the same colour dimmed on the others.
fn tab_stripe(
    tab: Rect,
    active: bool,
    workspace: UiColor,
    colors: ChromeColors,
) -> (Rect, UiColor) {
    let [x, y, w, h] = tab;
    // A short rounded underline at the foot of the pill, not a rule across its top.
    let (width, thickness) = tab_stripe_size(w, h, colors);
    (
        [
            x + (w - width) * 0.5,
            y + h - thickness - 4.0,
            width,
            thickness,
        ],
        colors.workspace_border(workspace, active),
    )
}

/// Fills the margin under the pane grid with the chrome colour. The window has no status row:
/// the pane count is on the workspace row.
fn draw_bottom_margin(scene: &mut UiScene, bounds: Rect, colors: ChromeColors) {
    let [x, y, w, h] = bounds;
    if w > 0.0 && h > 0.0 {
        shape(scene, [x, y, w, h], 0.0, colors.sidebar, NONE);
    }
}

fn title_start(app: &App) -> f32 {
    if cfg!(target_os = "macos") || app.snapshot_mode {
        78.0
    } else {
        12.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PaneControl {
    SplitRight,
    SplitDown,
    Zoom,
    Close,
}

impl PaneControl {
    pub(crate) const ALL: [Self; PANE_CONTROL_COUNT] =
        [Self::SplitRight, Self::SplitDown, Self::Zoom, Self::Close];

    pub(crate) fn label(self, zoomed: bool) -> &'static str {
        match self {
            Self::SplitRight => "Split right",
            Self::SplitDown => "Split down",
            Self::Zoom if zoomed => "Restore split view",
            Self::Zoom => "Expand pane",
            Self::Close => "Close pane",
        }
    }

    pub(crate) fn shortcut(self) -> String {
        if cfg!(target_os = "macos") {
            match self {
                Self::SplitRight => "⌘D",
                Self::SplitDown => "⇧⌘D",
                Self::Zoom => "⌘Z",
                Self::Close => "⌘W",
            }
        } else {
            match self {
                Self::SplitRight => "Ctrl+Shift+D",
                Self::SplitDown => "Ctrl+Shift+E",
                // Ctrl+Shift+Z reopens a closed pane, so zoom is the header double-click.
                Self::Zoom => "double-click header",
                Self::Close => "Ctrl+Shift+W",
            }
        }
        .to_owned()
    }

    fn icon(self, zoomed: bool) -> Icon {
        match self {
            Self::SplitRight => Icon::SplitRight,
            Self::SplitDown => Icon::SplitDown,
            Self::Zoom if zoomed => Icon::Restore,
            Self::Zoom => Icon::Zoom,
            Self::Close => Icon::Close,
        }
    }
}

pub(super) fn header_buttons([x, y, w, h]: Rect) -> impl Iterator<Item = (Rect, PaneControl)> {
    let size = PANE_CONTROL_SIZE;
    let columns = pane_control_columns(w);
    let margin = (w - columns as f32 * size).clamp(0.0, 6.0);
    let top = ((HEADER_HEIGHT - size) * 0.5).max(0.0);
    PaneControl::ALL
        .into_iter()
        .enumerate()
        .filter_map(move |(i, control)| {
            let row = i / columns;
            let col = i % columns;
            let count = (PANE_CONTROL_COUNT - row * columns).min(columns);
            let left = w - margin - (count - col) as f32 * size;
            let top = top + row as f32 * size;
            (left >= 0.0 && top + size <= h).then_some(([x + left, y + top, size, size], control))
        })
}

pub(super) fn header_tooltip(
    scene: &mut UiScene,
    bounds: Rect,
    text: &str,
    viewport: Rect,
    colors: ChromeColors,
) {
    let width = (text.len() as f32 * 7.0 + 16.0).min(viewport[2]);
    let x = (bounds[0] + bounds[2] * 0.5 - width * 0.5)
        .clamp(0.0, (viewport[2] - width - 4.0).max(0.0));
    let y = if bounds[1] + bounds[3] + 30.0 <= viewport[3] {
        bounds[1] + bounds[3] + 4.0
    } else {
        (bounds[1] - 28.0).max(0.0)
    };
    shape(
        scene,
        [x, y, width, 24.0],
        5.0,
        colors.surface,
        colors.border,
    );
    label(
        scene,
        [x + 8.0, y, width - 16.0, 24.0],
        text,
        11.0,
        colors.text,
        false,
    );
}

/// A soft ring just inside a pane's edge for a pane that needs you or failed, when full pane
/// signals are on. Inside, because the gap between panes leaves no room outside. The one that
/// needs you pulses (on the GPU, within the motion budget); a failure holds still. Drawn after
/// the card and header so it lies over their fills.
pub(super) fn signal_halo(
    scene: &mut UiScene,
    app: &App,
    card: Rect,
    status: Option<Status>,
    colors: ChromeColors,
) {
    let signals = app.appearance.signals;
    let (state, wanted) = match status {
        Some(Status::AwaitingInput | Status::Approval) => (Status::AwaitingInput, Motion::Pulse),
        Some(Status::Failed) => (Status::Failed, Motion::None),
        _ => return,
    };
    if signals != PaneSignals::Full || card[2] <= 0.0 || card[3] <= 0.0 {
        return;
    }
    let mut ring = colors.status_color(state);
    ring[3] = 120;
    let inset = colors.metrics.border * 2.0;
    let width = 2.0;
    if card[2] <= 2.0 * (inset + width) || card[3] <= 2.0 * (inset + width) {
        return;
    }
    scene.shape(UiShape {
        rect: [
            card[0] + inset,
            card[1] + inset,
            card[2] - 2.0 * inset,
            card[3] - 2.0 * inset,
        ],
        fill: NONE,
        border: ring,
        border_width: Some(width),
        radii: [(colors.metrics.pane_radius - inset).max(0.0); 4],
        motion: if wanted == Motion::None {
            Motion::None
        } else {
            app.signal_motion(signals, wanted)
        },
        ..Default::default()
    });
}

/// The neutral focus line just inside a state-coloured pane edge, at the one border width.
pub(super) fn focus_line(scene: &mut UiScene, card: Rect, colors: ChromeColors, color: UiColor) {
    let border = colors.metrics.border;
    if card[2] <= 4.0 * border || card[3] <= 4.0 * border {
        return;
    }
    scene.shape(UiShape {
        rect: [
            card[0] + border,
            card[1] + border,
            card[2] - 2.0 * border,
            card[3] - 2.0 * border,
        ],
        fill: NONE,
        border: color,
        border_width: Some(border),
        radii: [(colors.metrics.pane_radius - border).max(0.0); 4],
        ..Default::default()
    });
}

pub(super) fn card(
    scene: &mut UiScene,
    bounds: Rect,
    colors: ChromeColors,
    body: UiColor,
    edge: Option<UiColor>,
) {
    if bounds[2] <= 0.0 || bounds[3] <= 0.0 {
        return;
    }
    let color = edge.unwrap_or(colors.border);
    scene.shape(UiShape {
        rect: bounds,
        fill: body,
        border: color,
        border_width: Some(colors.metrics.border),
        radii: [colors.metrics.pane_radius; 4],
        ..Default::default()
    });
}

#[derive(Default)]
pub(super) struct HeaderText<'a> {
    pub title: &'a str,
    pub cwd: Option<&'a str>,
    pub process: Option<&'a str>,
    pub status: Option<Status>,
}

pub(super) fn header(
    scene: &mut UiScene,
    app: &App,
    view: &PaneView,
    bounds: Rect,
    text: HeaderText<'_>,
    colors: ChromeColors,
) {
    let HeaderText {
        title,
        cwd,
        process,
        status,
    } = text;
    let [x, y, w, h] = bounds;
    if w < PANE_CONTROL_SIZE || h < 14.0 {
        return;
    }
    let appearance = app.appearance;
    let focused = view.pane == app.focused;
    let border = colors.metrics.border.min(w * 0.5).min(h * 0.5);
    let radius = (colors.metrics.pane_radius - border).max(0.0);
    let signals = appearance.signals;
    let shown_status = status.filter(|_| appearance.show_status);
    scene.shape(UiShape {
        rect: [x + border, y + border, w - 2.0 * border, h - border],
        fill: colors.pane_header_fill(shown_status, signals),
        radii: [radius, radius, 0.0, 0.0],
        ..Default::default()
    });
    if signals != PaneSignals::Classic
        && matches!(shown_status, Some(Status::Working | Status::Running))
    {
        // A line while the program works: it says "busy" without drawing the eye. Full signals
        // sweep a light along a working agent's line (on the GPU); otherwise it is still.
        let line = shown_status.unwrap_or(Status::Working);
        scene.shape(UiShape {
            rect: [x + border, y + border, w - 2.0 * border, 2.0],
            fill: colors.status_color(line),
            radii: [radius, radius, 0.0, 0.0],
            motion: if line == Status::Working {
                app.signal_motion(signals, Motion::Sweep)
            } else {
                Motion::None
            },
            ..Default::default()
        });
    }
    let pane = app.geometry().pane(view.rect);
    let pointer = app.pane_pointer(view, &pane, app.logical_pointer());
    let zoomed = app.zoomed(&view.pane);
    let mut right = x + w - 8.0;
    let color = if focused { colors.accent } else { colors.muted };
    for (rect, control) in header_buttons(bounds) {
        right = right.min(rect[0] - 4.0);
        if matches!(app.overlay, Overlay::None | Overlay::Work) && contains(rect, pointer) {
            shape(scene, rect, colors.metrics.radius, colors.surface, NONE);
        }
        icon(
            scene,
            [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
            control.icon(zoomed),
            color,
        );
    }
    let first_line = HEADER_HEIGHT.max(colors.metrics.text_size + 5.0).min(h);
    let title_x = x + 29.0;
    if right - x >= 26.0 {
        icon(
            scene,
            [x + 16.0, y + HEADER_HEIGHT.min(h) * 0.5],
            Icon::Terminal,
            color,
        );
    }
    let process = process
        .filter(|_| appearance.show_process)
        .filter(|process| !process.eq_ignore_ascii_case(title));
    let status = status.filter(|_| appearance.show_status);
    let title_size = colors.metrics.text_size;
    let detail_size = title_size - 1.0;
    if appearance.header == HeaderDensity::Minimal {
        let cwd = cwd.filter(|_| appearance.show_cwd);
        let process = process.filter(|process| !process.eq_ignore_ascii_case(title));
        let status = status.filter(|status| *status != Status::Idle || process.is_some());
        let has_details = cwd.is_some() || process.is_some() || status.is_some();
        let detail_x = if has_details && right - title_x >= 56.0 {
            title_x
                + (title.chars().count() as f32 * title_size * 0.55 + 10.0)
                    .min((right - title_x) * 0.52)
        } else {
            right
        };
        label(
            scene,
            [title_x, y, detail_x - title_x, first_line],
            title,
            title_size,
            colors.text,
            true,
        );
        pane_detail(
            scene,
            [detail_x, y, right - detail_x, first_line],
            cwd,
            process,
            status,
            appearance,
            colors,
        );
    } else {
        label(
            scene,
            [title_x, y, right - title_x, first_line],
            title,
            title_size,
            colors.text,
            true,
        );
        let row_height = appearance.header_detail_height();
        let control_rows = PANE_CONTROL_COUNT.div_ceil(pane_control_columns(w));
        let mut detail_y = y + first_line + (control_rows - 1) as f32 * PANE_CONTROL_SIZE;
        let cwd = cwd.filter(|_| appearance.show_cwd);
        let detail_x = title_x.min(x + 8.0 + w * 0.25);
        let detail_width = x + w - 8.0 - detail_x;
        if appearance.header == HeaderDensity::Detailed && appearance.show_cwd {
            if let Some(cwd) = cwd {
                label(
                    scene,
                    [
                        detail_x,
                        detail_y,
                        detail_width,
                        row_height.min(y + h - detail_y),
                    ],
                    cwd,
                    detail_size,
                    colors.muted,
                    false,
                );
            }
            detail_y += row_height;
        }
        pane_detail(
            scene,
            [
                detail_x,
                detail_y,
                detail_width,
                row_height.min(y + h - detail_y),
            ],
            cwd.filter(|_| appearance.header == HeaderDensity::Compact),
            process,
            status,
            appearance,
            colors,
        );
    }
    shape(
        scene,
        [x + border, y + h - border, w - 2.0 * border, border],
        0.0,
        colors.border,
        NONE,
    );
}

/// The tab stripe is two border widths (2 pt at the default width of 1), so it follows
/// `ui.border_width` but never gets thinner than 2 pt.
fn stripe_thickness(colors: ChromeColors) -> f32 {
    (colors.metrics.border * 2.0).max(2.0)
}
pub(super) const STATUS_RING: f32 = 13.0;

/// The glyph a status shows inside its ring, so state is never colour alone. A working agent
/// shows a ring with a dot and a running command a solid disc (drawn, not characters).
fn status_glyph(status: Status) -> Option<&'static str> {
    match status {
        Status::Working | Status::Running => None,
        Status::Approval => Some("!"),
        Status::AwaitingInput => Some("?"),
        Status::Background(_) => Some("\u{2026}"),
        Status::Succeeded | Status::Completed => Some("\u{2713}"),
        Status::Failed => Some("\u{2715}"),
        Status::Idle => Some("\u{2013}"),
    }
}

/// The ring and glyph of a status in `rect` (a square). A running command is a solid disc and
/// a working agent a ring with a dot, so the two differ by shape even without colour or the
/// word. Shared by pane headers and the Agents card.
pub(super) fn status_mark(scene: &mut UiScene, rect: Rect, status: Status, colors: ChromeColors) {
    let [x, top, ring, _] = rect;
    let color = colors.status_color(status);
    let solid = matches!(status, Status::Running);
    shape(
        scene,
        rect,
        ring * 0.5,
        if solid { color } else { NONE },
        color,
    );
    match status_glyph(status) {
        // Background work: a ring with three small dots, drawn as shapes so they stay centred.
        Some(_) if matches!(status, Status::Background(_)) => {
            let dot = 2.0;
            let gap = 1.6;
            let left = x + (ring - 3.0 * dot - 2.0 * gap) * 0.5;
            for i in 0..3 {
                shape(
                    scene,
                    [
                        left + i as f32 * (dot + gap),
                        top + (ring - dot) * 0.5,
                        dot,
                        dot,
                    ],
                    dot * 0.5,
                    color,
                    NONE,
                );
            }
        }
        Some(glyph) => scene.text(UiText {
            rect,
            text: glyph.to_owned(),
            size: 8.5,
            color,
            weight: true,
            align_center: true,
            ..Default::default()
        }),
        None if solid => {}
        None => {
            let dot = 4.0;
            shape(
                scene,
                [x + (ring - dot) * 0.5, top + (ring - dot) * 0.5, dot, dot],
                dot * 0.5,
                color,
                NONE,
            );
        }
    }
}

/// A ring with a glyph and the status word, left-aligned in `bounds`. Returns the width used.
/// The word is dropped when it would not fit; the ring and glyph still carry the state.
fn status_chip(
    scene: &mut UiScene,
    bounds: Rect,
    status: Status,
    size: f32,
    colors: ChromeColors,
) -> f32 {
    let [x, y, w, h] = bounds;
    let ring = STATUS_RING.min(h);
    let top = y + (h - ring) * 0.5;
    status_mark(scene, [x, top, ring, ring], status, colors);
    let word = status.label();
    let word = word.as_str();
    let word_width = word.chars().count() as f32 * size * 0.62;
    // The word needs a full text row; a shorter one keeps the ring and glyph only.
    if h >= 13.0 && w - ring - 4.0 >= word_width {
        label(
            scene,
            [x + ring + 4.0, y, word_width + 2.0, h],
            word,
            size,
            colors.text,
            true,
        );
        ring + 4.0 + word_width + 8.0
    } else {
        ring + 5.0
    }
}

fn pane_detail(
    scene: &mut UiScene,
    bounds: Rect,
    cwd: Option<&str>,
    process: Option<&str>,
    status: Option<Status>,
    appearance: super::appearance::Appearance,
    colors: ChromeColors,
) {
    let [mut x, y, w, h] = bounds;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let right = x + w;
    let detail_size = colors.metrics.text_size - 1.0;
    if let Some(cwd) = cwd {
        let width = if process.is_some() || status.is_some() {
            (cwd.chars().count() as f32 * detail_size * 0.55 + 4.0).min(w * 0.58)
        } else {
            w
        };
        label(
            scene,
            [x, y, width, h],
            cwd,
            detail_size,
            colors.muted,
            false,
        );
        x += width + 5.0;
    }
    if let Some(status) = status.filter(|_| right - x >= 14.0 && h >= 9.0) {
        x += status_chip(scene, [x, y, right - x, h], status, detail_size, colors);
    }
    if appearance.show_process_icon && process.is_some() && h >= 12.0 && right - x >= 17.0 {
        icon(scene, [x + 7.0, y + h * 0.5], Icon::Terminal, colors.muted);
        x += 17.0;
    }
    let detail = match process {
        Some(text) => text,
        None => return,
    };
    label(
        scene,
        [x, y, right - x, h],
        detail,
        detail_size,
        colors.muted,
        false,
    );
}

pub(super) fn banner(scene: &mut UiScene, workspace: Rect, colors: ChromeColors, message: &str) {
    let w = (workspace[2] - 16.0).min(470.0);
    let x = workspace[0] + (workspace[2] - w) * 0.5;
    let y = workspace[1] + workspace[3] - 42.0;
    shape(scene, [x, y, w, 30.0], 8.0, colors.surface, colors.border);
    label(
        scene,
        [x + 12.0, y, w - 24.0, 30.0],
        message,
        12.0,
        colors.text,
        false,
    );
}

/// The find-in-scrollback bar: query, match position and the case toggle.
pub(super) fn find_bar(
    scene: &mut UiScene,
    workspace: Rect,
    colors: ChromeColors,
    query: &str,
    status: &str,
    case_sensitive: bool,
) {
    let w = (workspace[2] - 16.0).min(380.0);
    let x = workspace[0] + workspace[2] - w - 8.0;
    let y = workspace[1] + 8.0;
    shape(scene, [x, y, w, 34.0], 10.0, colors.surface, colors.border);
    label(
        scene,
        [x + 12.0, y, 40.0, 34.0],
        "Find",
        12.0,
        colors.muted,
        false,
    );
    label(
        scene,
        [x + 52.0, y, w - 52.0 - 112.0, 34.0],
        &format!("{query}\u{258f}"),
        13.0,
        colors.text,
        false,
    );
    label(
        scene,
        [x + w - 112.0, y, 70.0, 34.0],
        status,
        12.0,
        colors.muted,
        false,
    );
    let toggle = [x + w - 38.0, y + 5.0, 28.0, 24.0];
    if case_sensitive {
        shape(scene, toggle, 6.0, colors.canvas, colors.accent);
    }
    label(
        scene,
        [toggle[0] + 5.0, toggle[1], 22.0, 24.0],
        "Aa",
        12.0,
        if case_sensitive {
            colors.text
        } else {
            colors.muted
        },
        case_sensitive,
    );
}

/// A pane header marker while typing goes to every pane of the tab.
pub(super) fn broadcast_badge(scene: &mut UiScene, header: Rect, colors: ChromeColors) {
    let w = 74.0;
    let [x, y, hw, h] = header;
    if hw < w + 140.0 {
        return;
    }
    let rect = [
        x + hw - 4.0 * 24.0 - 12.0 - w,
        y + (HEADER_HEIGHT.min(h) - 18.0) * 0.5,
        w,
        18.0,
    ];
    shape(scene, rect, 9.0, colors.surface, colors.accent);
    label(
        scene,
        [rect[0] + 8.0, rect[1], w - 12.0, 18.0],
        "BROADCAST",
        9.0,
        colors.accent,
        true,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pane_edge_is_drawn_at_the_one_border_width() {
        use crate::app::appearance::Appearance;
        let colors = Appearance::default().colors(true, false);
        for signals in [PaneSignals::Quiet, PaneSignals::Full] {
            for status in [None, Some(Status::AwaitingInput), Some(Status::Failed)] {
                for focused in [false, true] {
                    let mut scene = UiScene::default();
                    let edge = colors.pane_edge(status, focused, signals);
                    card(
                        &mut scene,
                        [0.0, 0.0, 100.0, 80.0],
                        colors,
                        NONE,
                        Some(edge),
                    );
                    if let Some(line) = colors.focus_line(status, focused, signals) {
                        focus_line(&mut scene, [0.0, 0.0, 100.0, 80.0], colors, line);
                    }
                    let shapes = scene.shapes();
                    // The card, plus the neutral focus line only for a focused state edge.
                    assert_eq!(shapes.len(), 1 + usize::from(focused && status.is_some()));
                    for shape in &shapes {
                        assert_eq!(shape.border_width, Some(colors.metrics.border));
                    }
                    assert_eq!(shapes[0].border, edge);
                    // Rounded cards by default; `ui.pane_radius = 0` makes them square.
                    assert_eq!(shapes[0].radii, [colors.metrics.pane_radius; 4]);
                }
            }
        }
        assert_eq!(colors.metrics.pane_radius, 10.0);
    }
    use crate::app::scene::Geometry;

    #[test]
    fn header_controls_fit_normal_and_narrow_tiles_at_full_size() {
        for width in [480, 112, 88, 66, 44] {
            let geometry = Geometry::new((width, 400), 1.0, (8.0, 16.0), false);
            let [x, y, w, h] = geometry.pane([0.0, 0.0, 1.0, 1.0]).header;
            let buttons = header_buttons([x, y, w, h]).collect::<Vec<_>>();
            assert_eq!(buttons.len(), 4);
            for (i, ([left, top, bw, bh], control)) in buttons.iter().copied().enumerate() {
                assert_eq!(control, PaneControl::ALL[i]);
                assert_eq!([bw, bh], [24.0, 24.0]);
                assert!(left >= x && left + bw <= x + w);
                assert!(top >= y && top + bh <= y + h);
                assert!(buttons.iter().enumerate().all(|(j, (other, _))| {
                    i == j || !contains(*other, [left + bw / 2.0, top + bh / 2.0])
                }));
            }
        }
    }

    #[test]
    fn header_density_changes_content_height_without_moving_the_controls() {
        // 464 pt leaves an even grid height under the 6 pt bottom margin, so a half-height pane
        // lands on a whole point.
        let geometry = Geometry::new((733, 464), 1.0, (8.0, 16.0), false);
        let mut appearance = super::super::appearance::Appearance::default();
        let mut buttons = None;
        let mut header_heights = Vec::new();
        for density in [
            HeaderDensity::Minimal,
            HeaderDensity::Compact,
            HeaderDensity::Detailed,
        ] {
            appearance.header = density;
            let pane = geometry
                .with_appearance(appearance)
                .pane([0.5, 0.5, 0.5, 0.5]);
            let current = header_buttons(pane.header).collect::<Vec<_>>();
            assert_eq!(current.len(), 4);
            if let Some(previous) = &buttons {
                assert!(previous == &current);
            }
            buttons = Some(current);
            header_heights.push(pane.header[3]);
            assert!(pane.content[1] > pane.header[1] + pane.header[3]);
            assert!(pane.content[1] + pane.content[3] <= pane.card[1] + pane.card[3]);
        }
        assert_eq!(header_heights, [29.0, 44.0, 59.0]);
        appearance.show_header = false;
        let hidden = geometry
            .with_appearance(appearance)
            .pane([0.5, 0.5, 0.5, 0.5]);
        assert_eq!(hidden.header[3], 0.0);
        assert_eq!(header_buttons(hidden.header).count(), 0);
        assert_eq!(
            hidden.content[1] - hidden.card[1],
            appearance.metrics.pane_padding
        );
    }

    #[test]
    fn narrow_headers_keep_room_for_the_title() {
        for width in [480.0f32, 300.0, 200.0, 117.0, 90.0] {
            let controls = header_buttons([0.0, 0.0, width, 80.0])
                .map(|(r, _)| r[0])
                .fold(width, f32::min);
            let space = controls - 29.0;
            if width >= 117.0 {
                assert!(
                    space >= 24.0,
                    "width {width}: only {space}px left for the title"
                );
            }
        }
        // One row of four controls only when the title keeps at least ~96px beside them.
        assert_eq!(pane_control_columns(192.0), 4);
        assert_eq!(pane_control_columns(191.0), 2);
    }
}

#[cfg(test)]
#[path = "chrome_status_chip_tests.rs"]
mod status_chip_tests;
