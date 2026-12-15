use super::{
    App, Overlay, PaneView, Value, active_workspace_tabs,
    agent_ui::Dot,
    gpu::{UiColor, UiScene, UiShape, UiText},
    scene::{
        PANE_CONTROL_COUNT, PANE_CONTROL_SIZE, Point, Rect, TITLE_HEIGHT, contains,
        pane_control_columns,
    },
    tabstrip::{CLOSE_SIZE, TAB_GAP, TAB_HEIGHT, TAB_MAX_WIDTH, TAB_MIN_WIDTH, TAB_Y, tab_title},
};
use seyal_protocol::screen::Rgb;

#[derive(Clone, Copy)]
pub(super) struct ChromeColors {
    pub canvas: UiColor,
    pub bar: UiColor,
    pub surface: UiColor,
    pub border: UiColor,
    pub text: UiColor,
    pub muted: UiColor,
    pub accent: UiColor,
    /// An agent that needs the person.
    pub danger: UiColor,
    focus: UiColor,
}

impl ChromeColors {
    pub(crate) fn new(Rgb(r, g, b): Rgb, high_contrast: bool) -> Self {
        if u16::from(r) + u16::from(g) + u16::from(b) > 400 {
            Self {
                canvas: [232, 235, 241, 255],
                bar: [242, 244, 248, 255],
                surface: [255, 255, 255, 255],
                border: [205, 211, 223, 255],
                text: [32, 40, 55, 255],
                muted: [86, 98, 119, 255],
                accent: [34, 91, 175, 255],
                danger: [196, 43, 43, 255],
                focus: [124, 159, 213, 255],
            }
        } else {
            Self {
                canvas: [23, 25, 31, 255],
                bar: [29, 31, 38, 255],
                surface: [41, 45, 55, 255],
                border: [53, 58, 70, 255],
                text: [238, 240, 245, 255],
                muted: [159, 169, 185, 255],
                accent: [132, 182, 253, 255],
                danger: [240, 98, 98, 255],
                focus: if high_contrast {
                    [132, 182, 253, 255]
                } else {
                    [78, 109, 155, 255]
                },
            }
        }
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
    if rect[2] > 0.0 && rect[3] > 0.0 && !text.is_empty() {
        scene.text(UiText {
            rect,
            text: text.to_owned(),
            color,
            size,
            weight,
            ..Default::default()
        });
    }
}

const NONE: UiColor = [0; 4];
const PALETTE_HINT_WIDTH: f32 = 58.0;
pub(super) const LOCAL_HOST: &str = if cfg!(target_os = "macos") {
    "This Mac"
} else {
    "Local"
};

/// The dot of a pane's agent: its live state with the unseen flag of the activity list.
fn pane_dot(app: &App, pane: &str) -> Option<Dot> {
    app.panels.dot_for(pane)
}

/// The most urgent dot among the agents of a tab.
pub(super) fn tab_agent_dot(app: &App, tab: &Value) -> Option<Dot> {
    fn walk(app: &App, node: &Value) -> Option<Dot> {
        if let Some(pane) = node["pane"].as_str() {
            pane_dot(app, pane)
        } else if node["type"] == "split" {
            match (walk(app, &node["a"]), walk(app, &node["b"])) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            }
        } else {
            None
        }
    }
    walk(app, &tab["root"])
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Icon {
    Sidebar,
    Terminal,
    Folder,
    ChevronRight,
    ChevronDown,
    Attention,
    Palette,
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
        Icon::Folder => {
            shape(scene, [x - 7.0, y - 5.5, 7.0, 5.0], 1.5, NONE, color);
            shape(scene, [x - 7.0, y - 3.5, 14.0, 9.0], 2.0, NONE, color);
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
        Icon::Palette => label(
            scene,
            [x - 7.0, y - 10.0, 16.0, 20.0],
            "⌘",
            14.0,
            color,
            false,
        ),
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
    tabs: Vec<(Rect, Value)>,
}

impl Toolbar {
    pub(crate) fn new(app: &App, width: f32) -> Self {
        let left = if cfg!(target_os = "macos") || app.snapshot_mode {
            76.0
        } else {
            8.0
        };
        let right = width - 8.0;
        let pointer = app.logical_pointer();
        let mut controls = Vec::new();
        let mut slots = Vec::new();
        let mut tab_start = left;
        if right - left >= 64.0 {
            controls.push(([left, CONTROL_Y, 28.0, CONTROL_HEIGHT], Tool::Sidebar));
            tab_start = left + 32.0;
        }
        let mut tools_left = right;
        if right - left >= 100.0 {
            for tool in [Tool::Panel, Tool::Attention, Tool::Palette] {
                // The palette shows the key that opens it when there is room.
                let w = if tool == Tool::Palette && width >= 900.0 {
                    PALETTE_HINT_WIDTH
                } else {
                    28.0
                };
                tools_left -= w;
                controls.push(([tools_left, CONTROL_Y, w, CONTROL_HEIGHT], tool));
                tools_left -= 2.0;
            }
        }
        let tab_end = tools_left - 6.0;
        let button = NEW_TAB_WIDTH + TAB_GAP;
        let tabs = active_workspace_tabs(&app.last_layout);
        let available = (tab_end - tab_start - button).max(0.0);
        let fit = |span: f32| ((span + TAB_GAP) / (TAB_MIN_WIDTH + TAB_GAP)) as usize;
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
        if count > 0 && span >= TAB_MIN_WIDTH {
            let active = tabs
                .iter()
                .position(|tab| tab["id"] == app.tab)
                .unwrap_or(0);
            let each = ((span - TAB_GAP * count.saturating_sub(1) as f32) / count as f32)
                .min(TAB_MAX_WIDTH);
            let first = active.saturating_add(1).saturating_sub(count);
            for tab in tabs.into_iter().skip(first).take(count) {
                let bounds = [x, TAB_Y, each, TAB_HEIGHT];
                if let Some(id) = tab["id"].as_str() {
                    // The close button shows on the active tab and the one under the pointer.
                    if tab["id"] == app.tab || contains(bounds, pointer) {
                        let close = [
                            x + each - CLOSE_SIZE - 6.0,
                            TAB_Y + (TAB_HEIGHT - CLOSE_SIZE) * 0.5,
                            CLOSE_SIZE,
                            CLOSE_SIZE,
                        ];
                        controls.push((close, Tool::TabClose(id.to_owned())));
                    }
                    controls.push((bounds, Tool::Tab(id.to_owned())));
                }
                slots.push((bounds, tab));
                x += each + TAB_GAP;
            }
        }
        if overflow {
            controls.push((
                [x, CONTROL_Y, NEW_TAB_WIDTH, CONTROL_HEIGHT],
                Tool::Sessions,
            ));
            x += button;
        }
        if x + NEW_TAB_WIDTH <= tab_end + NEW_TAB_WIDTH {
            controls.push(([x, CONTROL_Y, NEW_TAB_WIDTH, CONTROL_HEIGHT], Tool::NewTab));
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
            .filter_map(|(rect, tab)| Some((*rect, tab["id"].as_str()?.to_owned())))
            .collect()
    }

    pub(crate) fn hit(&self, pointer: Point) -> Option<&Tool> {
        self.controls
            .iter()
            .find_map(|(rect, tool)| contains(*rect, pointer).then_some(tool))
    }

    pub(crate) fn draw(&self, scene: &mut UiScene, app: &App, width: f32, colors: ChromeColors) {
        shape(
            scene,
            [0.0, 0.0, width, TITLE_HEIGHT - 2.0],
            0.0,
            colors.bar,
            NONE,
        );
        shape(
            scene,
            [0.0, TITLE_HEIGHT - 3.0, width, 1.0],
            0.0,
            colors.border,
            NONE,
        );
        if app.snapshot_mode {
            for (index, fill) in [[255, 95, 87, 255], [254, 188, 46, 255], [40, 200, 64, 255]]
                .into_iter()
                .enumerate()
            {
                shape(
                    scene,
                    [14.0 + index as f32 * 20.0, 11.0, 12.0, 12.0],
                    6.0,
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
                Tool::Palette if rect[2] > 30.0 => {
                    if hot || app.overlay == Overlay::Palette {
                        shape(scene, rect, 6.0, colors.surface, NONE);
                    }
                    label(
                        scene,
                        [rect[0] + 4.0, rect[1], rect[2] - 4.0, rect[3]],
                        if cfg!(target_os = "macos") {
                            "⌘⇧P"
                        } else {
                            "Ctrl+⇧P"
                        },
                        11.0,
                        if hot { colors.text } else { colors.muted },
                        false,
                    );
                    continue;
                }
                Tool::Palette => Icon::Palette,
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
        let panes = app.last_layout["model"]["panes"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        for (rect, tab) in &self.tabs {
            let [x, y, w, h] = *rect;
            let active = tab["id"] == app.tab;
            let hot = contains(*rect, pointer);
            let agent = tab_agent_dot(app, tab);
            let title = tab_title(tab, panes, active.then_some(app.focused.as_str()));
            let drop = app
                .drop_preview
                .as_ref()
                .is_some_and(|(target, edge)| tab["id"] == *target && edge == "tab");
            if active || hot || drop {
                shape(
                    scene,
                    *rect,
                    7.0,
                    colors.surface,
                    if drop { colors.accent } else { NONE },
                );
            }
            if active {
                shape(
                    scene,
                    [x + 8.0, y + h - 2.0, w - 16.0, 2.0],
                    1.0,
                    colors.accent,
                    NONE,
                );
            }
            icon(
                scene,
                [x + 15.0, y + h * 0.5],
                Icon::Terminal,
                if active || agent.is_some() {
                    colors.accent
                } else {
                    colors.muted
                },
            );
            let reserve = if active || hot {
                CLOSE_SIZE + 10.0
            } else {
                8.0
            };
            label(
                scene,
                [x + 29.0, y, (w - 29.0 - reserve).max(0.0), h],
                &title,
                12.0,
                if active { colors.text } else { colors.muted },
                active,
            );
            if let Some(dot) = agent {
                super::agent_ui::draw_dot(
                    scene,
                    [x + w - reserve - 12.0, y + h * 0.5 - 4.0, 8.0, 8.0],
                    dot,
                    colors,
                );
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
    let rows = PANE_CONTROL_COUNT.div_ceil(columns);
    let margin = (w - columns as f32 * size).clamp(0.0, 6.0);
    let top = ((h - rows as f32 * size) * 0.5).max(0.0);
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

pub(super) fn card(
    scene: &mut UiScene,
    bounds: Rect,
    colors: ChromeColors,
    body: UiColor,
    focused: bool,
) {
    shape(
        scene,
        bounds,
        10.0,
        body,
        if focused { colors.focus } else { colors.border },
    );
}

pub(super) fn header(
    scene: &mut UiScene,
    app: &App,
    view: &PaneView,
    bounds: Rect,
    title: &str,
    cwd: Option<&str>,
    colors: ChromeColors,
) {
    let [x, y, w, h] = bounds;
    if w < 24.0 || h < 14.0 {
        return;
    }
    let focused = view.pane == app.focused;
    let pane = app.geometry().pane(view.rect);
    let pointer = app.pane_pointer(view, &pane, app.logical_pointer());
    let zoomed = app.zoomed(&view.pane);
    let mut right = x + w - 8.0;
    let color = if focused { colors.accent } else { colors.muted };
    for (rect, control) in header_buttons(bounds) {
        right = right.min(rect[0] - 4.0);
        if matches!(app.overlay, Overlay::None | Overlay::Work) && contains(rect, pointer) {
            shape(scene, rect, 6.0, colors.surface, NONE);
        }
        icon(
            scene,
            [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
            control.icon(zoomed),
            color,
        );
    }
    if right - x < 26.0 {
        return;
    }
    icon(scene, [x + 16.0, y + h * 0.5], Icon::Terminal, color);
    let info = app.agent_status.get(&view.pane);
    if let Some(dot) = pane_dot(app, &view.pane) {
        super::agent_ui::draw_dot(
            scene,
            [right - 16.0, y + h * 0.5 - 4.0, 8.0, 8.0],
            dot,
            colors,
        );
    }
    let title = info.map_or(title, |(agent, _, _)| agent);
    let detail = match (cwd, info) {
        (Some(cwd), Some((_, state, source))) => format!("{cwd}  ·  {state} ({source})"),
        (Some(cwd), None) => cwd.to_owned(),
        (None, Some((_, state, source))) => format!("{state} ({source})"),
        (None, None) => String::new(),
    };
    let left = x + 29.0;
    let available = (right - left).max(0.0);
    // A narrow header gives all its room to the title; the cwd and agent detail return with width.
    let detail_start = if detail.is_empty() || available < 110.0 {
        right
    } else {
        left + (title.chars().take(23).count() as f32 * 6.6 + 8.0).min(available * 0.55)
    };
    label(
        scene,
        [left, y, detail_start - left - 3.0, h],
        title,
        12.0,
        colors.text,
        true,
    );
    label(
        scene,
        [detail_start, y, right - detail_start, h],
        &detail,
        11.5,
        colors.muted,
        false,
    );
    shape(
        scene,
        [x + 8.0, y + h - 1.0, w - 16.0, 1.0],
        0.0,
        colors.border,
        NONE,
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
        y + (h - 18.0) * 0.5,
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
