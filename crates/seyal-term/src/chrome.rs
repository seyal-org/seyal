use super::{
    App, Overlay, PaneView, Value, active_workspace_tabs,
    appearance::{HeaderDensity, PaneSignals, Status},
    gpu::{Motion, UiColor, UiScene, UiShape, UiText},
    scene::{
        HEADER_HEIGHT, PANE_CONTROL_COUNT, PANE_CONTROL_SIZE, POP_OUT_MIN_WIDTH, Point, Rect,
        TITLE_HEIGHT, contains, pane_control_count,
    },
    tabstrip::{CLOSE_SIZE, TAB_GAP, TAB_MAX_WIDTH, TAB_MIN_ACTIVE, TAB_MIN_WIDTH},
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
pub(super) const LOCAL_HOST: &str = if cfg!(target_os = "macos") {
    "This Mac"
} else {
    "Local"
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Icon {
    Sidebar,
    Bell,
    ChevronRight,
    ChevronDown,
    Search,
    /// A remote machine: a monitor on a stand.
    Remote,
    PanelRight,
    Add,
    Overflow,
    /// Nothing running: a ring with a dot in it.
    Idle,
    /// Four arrows: the grab handle of a pane header.
    Move,
    SplitRight,
    SplitDown,
    Zoom,
    Restore,
    Close,
    /// Two overlapping squares: a pane lifting out of the tiling.
    PopOut,
}

/// A down chevron turned by `turn` (0 is down, 1 is up) about `center`, for a disclosure that
/// rotates as it opens.
pub(super) fn chevron_turned(scene: &mut UiScene, center: Point, turn: f32, color: UiColor) {
    let (sin, cos) = (turn * std::f32::consts::PI).sin_cos();
    let at = |dx: f32, dy: f32| {
        [
            center[0] + dx * cos - dy * sin,
            center[1] + dx * sin + dy * cos,
        ]
    };
    scene.shape(UiShape::stroke(at(-4.0, -2.0), at(0.0, 2.0), 1.5, color));
    scene.shape(UiShape::stroke(at(0.0, 2.0), at(4.0, -2.0), 1.5, color));
}

pub(super) fn icon(scene: &mut UiScene, center: Point, kind: Icon, color: UiColor) {
    let [x, y] = center;
    let frame = |scene: &mut UiScene, w: f32, h: f32| {
        scene.shape(UiShape {
            rect: [x - w / 2.0, y - h / 2.0, w, h],
            border: color,
            radii: [2.5; 4],
            snap: true,
            ..Default::default()
        });
    };
    // Bars sit on whole device pixels so a stroke is never split across a partial column.
    let bar = |scene: &mut UiScene, [dx, dy, w, h]: Rect| {
        scene.shape(UiShape {
            rect: [x + dx, y + dy, w, h],
            fill: color,
            radii: [0.6; 4],
            snap: true,
            ..Default::default()
        });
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
    // One round-capped stroke, so the width is the same on every row of the diagonal.
    let diagonal_wide = |scene: &mut UiScene, width: f32, x0: f32, y0: f32, x1: f32, y1: f32| {
        scene.shape(UiShape::stroke(
            [x + x0, y + y0],
            [x + x1, y + y1],
            width,
            color,
        ));
    };
    let diagonal = |scene: &mut UiScene, x0: f32, y0: f32, x1: f32, y1: f32| {
        diagonal_wide(scene, 1.7, x0, y0, x1, y1);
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
        // Chevrons are thin (1.5 pt): they are disclosure marks, not controls.
        Icon::ChevronRight => {
            diagonal_wide(scene, 1.5, -2.0, -4.0, 2.0, 0.0);
            diagonal_wide(scene, 1.5, 2.0, 0.0, -2.0, 4.0);
        }
        Icon::ChevronDown => {
            diagonal_wide(scene, 1.5, -4.0, -2.0, 0.0, 2.0);
            diagonal_wide(scene, 1.5, 0.0, 2.0, 4.0, -2.0);
        }
        Icon::Bell => {
            // The dome, the rim and the clapper.
            scene.shape(UiShape {
                rect: [x - 4.75, y - 6.0, 9.5, 10.0],
                border: color,
                border_width: Some(1.3),
                radii: [4.75, 4.75, 1.5, 1.5],
                ..Default::default()
            });
            bar(scene, [-6.25, 3.25, 12.5, 1.4]);
            dot(scene, 0.0, 6.4, 1.5);
        }
        Icon::Search => {
            shape(scene, [x - 5.0, y - 5.0, 8.5, 8.5], 4.25, NONE, color);
            diagonal(scene, 2.0, 2.0, 5.0, 5.0);
        }
        Icon::Remote => {
            scene.shape(UiShape {
                rect: [x - 6.5, y - 6.0, 13.0, 9.0],
                border: color,
                border_width: Some(1.3),
                radii: [2.0; 4],
                snap: true,
                ..Default::default()
            });
            bar(scene, [-0.6, 3.0, 1.2, 2.0]);
            bar(scene, [-3.5, 4.6, 7.0, 1.2]);
        }
        Icon::Idle => {
            shape(scene, [x - 6.5, y - 6.5, 13.0, 13.0], 6.5, NONE, color);
            dot(scene, 0.0, 0.0, 1.5);
        }
        // Four arrows on a cross, each head two short strokes (the same 1.4 pt line as the other
        // glyphs).
        Icon::Move => {
            diagonal_wide(scene, 1.4, 0.0, -6.5, 0.0, 6.5);
            diagonal_wide(scene, 1.4, -6.5, 0.0, 6.5, 0.0);
            for (dx, dy) in [(0.0_f32, -1.0_f32), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)] {
                // The head's two strokes lean back from the tip, 2.8 pt each way.
                let tip = (dx * 6.5, dy * 6.5);
                let (px, py) = (dy.abs(), dx.abs());
                for side in [-1.0, 1.0] {
                    let end = (
                        tip.0 - dx * 2.8 + side * px * 2.8,
                        tip.1 - dy * 2.8 + side * py * 2.8,
                    );
                    diagonal_wide(scene, 1.4, tip.0, tip.1, end.0, end.1);
                }
            }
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
        Icon::PopOut => {
            // A square behind and one in front, each an outline, offset toward the corner.
            for (dx, dy) in [(-2.0, -2.0), (2.0, 2.0)] {
                scene.shape(UiShape {
                    rect: [x + dx - 4.5, y + dy - 4.5, 9.0, 9.0],
                    border: color,
                    border_width: Some(1.3),
                    radii: [2.0; 4],
                    snap: true,
                    ..Default::default()
                });
            }
        }
        // A light 11 pt cross (1.4 pt stroke): a dismiss mark, not a control, so it never reads
        // bolder than the text beside it.
        Icon::Close => {
            diagonal_wide(scene, 1.4, -3.2, -3.2, 3.2, 3.2);
            diagonal_wide(scene, 1.4, 3.2, -3.2, -3.2, 3.2);
        }
    }
}

/// The "Jump to anything" field: a tray-filled capsule with a search glyph, its text and the
/// palette chord at the right.
fn draw_jump(scene: &mut UiScene, [x, y, w, h]: Rect, hot: bool, colors: ChromeColors) {
    let t3 = super::tokens::text_tertiary(colors.dark);
    shape(
        scene,
        [x, y, w, h],
        11.0,
        if hot {
            super::tokens::hover(colors.dark)
        } else {
            super::tokens::tray(colors.dark)
        },
        NONE,
    );
    icon(scene, [x + 11.0 + 7.0, y + h * 0.5], Icon::Search, t3);
    let chord = super::kit::format_chord(JUMP_CHORD, super::kit::MAC);
    let chord_w = super::kit::text_width(&chord, 11.0) + 4.0;
    label(
        scene,
        [
            x + 11.0 + 14.0 + 8.0,
            y,
            (w - 10.0 - chord_w - 33.0 - 8.0).max(0.0),
            h,
        ],
        "Jump to anything",
        12.5,
        super::tokens::text_on_tray(colors.dark),
        false,
    );
    label(
        scene,
        [x + w - 10.0 - chord_w, y, chord_w, h],
        &chord,
        11.0,
        t3,
        false,
    );
}

/// The palette's shortcut as the key table writes it (the field shows it, formatted).
const JUMP_CHORD: &str = if cfg!(target_os = "macos") {
    "cmd+shift+p"
} else {
    "ctrl+shift+p"
};

/// An icon button: the hover wash only under the pointer; `lit` (an open popover or a shown
/// panel) darkens the icon.
fn button(scene: &mut UiScene, rect: Rect, kind: Icon, hot: bool, lit: bool, colors: ChromeColors) {
    if hot {
        shape(scene, rect, 9.0, super::tokens::hover(colors.dark), NONE);
    }
    icon(
        scene,
        [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
        kind,
        if hot || lit {
            colors.text
        } else {
            super::tokens::text_secondary(colors.dark)
        },
    );
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Tool {
    /// The workspace button: opens the workspace dropdown.
    Workspaces,
    /// The tab overflow list.
    Sessions,
    Sidebar,
    Attention,
    Panel,
    NewTab,
    /// The "Jump to anything" field: opens the command palette.
    Jump,
    Tab(String),
    TabClose(String),
    /// The quiet tile of an empty rail (no hit in the bar: it only carries a tooltip).
    RailEmpty,
    /// The rail's host tile.
    RailHost,
}

/// Icon buttons in the title bar are 30 pt squares, centred on the bar.
const BUTTON: f32 = 30.0;
const BUTTON_GAP: f32 = 2.0;
/// The "Jump to anything" field (the approved design): 190 x 32 pt before the bell, 8 pt from it.
pub(super) const JUMP_WIDTH: f32 = 190.0;
const JUMP_HEIGHT: f32 = 32.0;
const JUMP_GAP: f32 = 8.0;
/// The room kept between the workspace button and the field.
const JUMP_CLEAR: f32 = 24.0;
const BAR_PAD_RIGHT: f32 = 14.0;
/// A capsule's padding (left, right) around its tile, name and the room kept for the close
/// button; the gap between those parts.
const CAPSULE_PAD_LEFT: f32 = 8.0;
const CAPSULE_PAD_RIGHT: f32 = 12.0;
const CAPSULE_GAP: f32 = 8.0;
const CAPSULE_TILE: f32 = 18.0;
/// Space between the tray and the "+" / "⋯" buttons beside it.
const TRAY_BUTTONS_GAP: f32 = 6.0;

fn centered(x: f32, w: f32, h: f32) -> Rect {
    [x, (TITLE_HEIGHT - h) * 0.5, w, h]
}

/// A capsule's natural width: padding, tile and name, with the room kept for the close button
/// (shown on the active capsule and the one under the pointer, so the name never shortens for
/// it). It has no path: the pane header and the hover card carry the context.
fn capsule_width(title: &str) -> f32 {
    let name = super::kit::text_width_w(title, 13.0, super::kit::Weight::Medium);
    let lead = CAPSULE_PAD_LEFT + CAPSULE_TILE + CAPSULE_GAP + name;
    (lead + CAPSULE_PAD_RIGHT.max(CLOSE_SIZE + 6.0)).clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH)
}

/// Where the title-bar strip stands: the clipped viewport, the whole content and each
/// capsule's place along it.
#[derive(Clone, Debug, Default)]
pub(super) struct StripInfo {
    /// The part of the bar the capsules show in.
    pub view: Rect,
    pub content: f32,
    pub offset: f32,
    /// `(start, width)` of every tab along the content.
    pub spans: Vec<(f32, f32)>,
    pub active: usize,
}

impl StripInfo {
    pub(super) fn max_offset(&self) -> f32 {
        (self.content - self.view[2]).max(0.0)
    }
}

pub(super) struct Toolbar {
    controls: Vec<(Rect, Tool)>,
    /// `(hit rect, index, tab, whole capsule)`: a capsule scrolled partly out of view is hit only
    /// where it shows, and drawn whole under a clip.
    tabs: Vec<(Rect, usize, Value, Rect)>,
    strip: Option<StripInfo>,
    /// The rounded tray behind the title-bar tab capsules, when tabs are in the title bar.
    tray: Option<Rect>,
    /// `(first shown, count shown, total)` tabs.
    #[cfg_attr(not(test), allow(dead_code))]
    window: Option<(usize, usize, usize)>,
}

/// The tray and the capsules in it (`docs/design/design-system.md` §3, §5).
const TRAY_HEIGHT: f32 = 42.0;
const TRAY_Y: f32 = (TITLE_HEIGHT - TRAY_HEIGHT) * 0.5;
const TRAY_PAD: f32 = 4.0;
const CAPSULE_Y: f32 = TRAY_Y + TRAY_PAD;
const CAPSULE_HEIGHT: f32 = TRAY_HEIGHT - 2.0 * TRAY_PAD;

/// Tabs are in the title bar when `ui.tabs` says so, and whenever there is no sidebar to hold
/// them: it is hidden or the window is too narrow for it.
pub(super) fn tabs_in_titlebar(app: &App) -> bool {
    app.panels.tabs_titlebar || app.geometry().left_panel.is_none()
}

impl Toolbar {
    /// The title bar's controls. The "Jump to anything" field shows when the bar has room for it
    /// beside the workspace button; tabs in the title bar keep priority over it.
    pub(crate) fn new(app: &App, width: f32) -> Self {
        let with = Self::build(app, width, true);
        if !with.has_jump() || !tabs_in_titlebar(app) {
            return with;
        }
        let without = Self::build(app, width, false);
        let shown = |bar: &Self| bar.window.map_or(0, |(_, count, _)| count);
        if shown(&without) > shown(&with)
            || (without.control_rect(&Tool::NewTab).is_some()
                && with.control_rect(&Tool::NewTab).is_none())
        {
            without
        } else {
            with
        }
    }

    /// Whether the "Jump to anything" field is in the bar.
    pub(crate) fn has_jump(&self) -> bool {
        self.control_rect(&Tool::Jump).is_some()
    }

    pub(crate) fn build(app: &App, width: f32, jump: bool) -> Self {
        let mut controls = Vec::new();
        let pointer = app.logical_pointer();
        // Left: the sidebar toggle, then the workspace button (traffic lights come before).
        let mut x = title_start(app);
        controls.push((centered(x, BUTTON, BUTTON), Tool::Sidebar));
        x += BUTTON + 8.0;
        let workspace =
            super::workspaces::button_rect(app, app.chrome_colors(), x, (width * 0.3).min(260.0));
        controls.push((workspace, Tool::Workspaces));
        let left_end = workspace[0] + workspace[2];
        // Right, from the edge in: the right-panel toggle, then the bell. The palette has no
        // button: it opens on its shortcut and from the menu.
        let mut tools_left = width - BAR_PAD_RIGHT;
        let place = |tools_left: &mut f32, size: f32, floor: f32| {
            (*tools_left - size >= floor).then(|| {
                *tools_left -= size;
                *tools_left
            })
        };
        if let Some(at) = place(&mut tools_left, BUTTON, left_end + 8.0) {
            controls.push((centered(at, BUTTON, BUTTON), Tool::Panel));
            tools_left -= BUTTON_GAP;
        }
        if let Some(at) = place(&mut tools_left, BUTTON, left_end + 8.0) {
            controls.push((centered(at, BUTTON, BUTTON), Tool::Attention));
            tools_left -= JUMP_GAP;
            if jump && let Some(at) = place(&mut tools_left, JUMP_WIDTH, left_end + JUMP_CLEAR) {
                controls.push((centered(at, JUMP_WIDTH, JUMP_HEIGHT), Tool::Jump));
                tools_left -= JUMP_GAP;
            }
        }
        if !tabs_in_titlebar(app) {
            return Self {
                controls,
                tabs: Vec::new(),
                strip: None,
                tray: None,
                window: None,
            };
        }
        // Tabs are in the title bar: a tray after the workspace button holds content-sized
        // capsules, and the "+" and "⋯" buttons follow it, outside the tray.
        let tray_start = left_end + 8.0;
        let region_end = tools_left - 6.0;
        let tabs = active_workspace_tabs(&app.last_layout);
        let active = tabs
            .iter()
            .position(|tab| tab["id"] == app.tab)
            .unwrap_or(0);
        let natural: Vec<f32> = tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| capsule_width(&super::tab_jump::title_of(app, tab, index)))
            .collect();
        let mins: Vec<f32> = (0..tabs.len())
            .map(|index| {
                if index == active {
                    TAB_MIN_ACTIVE
                } else {
                    TAB_MIN_WIDTH
                }
            })
            .collect();
        let gaps = |n: usize| TAB_GAP * n.saturating_sub(1) as f32;
        let room = (region_end - tray_start - 2.0 * TRAY_PAD - TRAY_BUTTONS_GAP - BUTTON).max(0.0);
        // The tabs share the room, down to their minimums. Past that the strip scrolls, and the
        // "⋯" button (all tabs) takes a slot of its own.
        let scrolls = !tabs.is_empty() && mins.iter().sum::<f32>() + gaps(tabs.len()) > room;
        let room = if scrolls { room - BUTTON } else { room }.max(0.0);
        let widths = super::tabstrip::fit_widths(&natural, &mins, room);
        let content = widths.iter().sum::<f32>() + gaps(tabs.len());
        let view_x = tray_start + TRAY_PAD;
        let view_w = if scrolls { room } else { content.min(room) };
        let max_offset = (content - view_w).max(0.0);
        let offset = app
            .tab_strip
            .offset(std::time::Instant::now())
            .clamp(0.0, max_offset);
        let mut x = view_x - offset;
        let mut slots = Vec::new();
        let mut spans = Vec::new();
        let (mut first_seen, mut seen) = (0, 0);
        if room >= TAB_MIN_WIDTH {
            let view = [view_x, CAPSULE_Y, view_w, CAPSULE_HEIGHT];
            for (index, tab) in tabs.iter().enumerate() {
                let each = widths[index];
                spans.push((x - view_x + offset, each));
                let whole = [x, CAPSULE_Y, each, CAPSULE_HEIGHT];
                let shown_from = x.max(view_x);
                let shown_to = (x + each).min(view_x + view_w);
                x += each + TAB_GAP;
                if shown_to - shown_from < 1.0 {
                    continue;
                }
                if seen == 0 {
                    first_seen = index;
                }
                seen += 1;
                let bounds = [shown_from, CAPSULE_Y, shown_to - shown_from, CAPSULE_HEIGHT];
                let whole_in_view =
                    whole[0] >= view[0] - 0.5 && whole[0] + whole[2] <= view[0] + view[2] + 0.5;
                if let Some(id) = tab["id"].as_str() {
                    // The close button shows on the active tab and the one under the pointer.
                    if whole_in_view && (index == active || contains(bounds, pointer)) {
                        let close = [
                            whole[0] + each - CLOSE_SIZE - 6.0,
                            CAPSULE_Y + (CAPSULE_HEIGHT - CLOSE_SIZE) * 0.5,
                            CLOSE_SIZE,
                            CLOSE_SIZE,
                        ];
                        controls.push((close, Tool::TabClose(id.to_owned())));
                    }
                    controls.push((bounds, Tool::Tab(id.to_owned())));
                }
                slots.push((bounds, index, tab.clone(), whole));
            }
        }
        let window = (seen > 0).then_some((first_seen, seen, tabs.len()));
        let strip = (!tabs.is_empty() && room >= TAB_MIN_WIDTH).then_some(StripInfo {
            view: [view_x, CAPSULE_Y, view_w, CAPSULE_HEIGHT],
            content,
            offset,
            spans,
            active,
        });
        let x = view_x + view_w + TAB_GAP;
        // The tray hugs what it holds; with nothing laid out there is none.
        let tray = strip.as_ref().map(|_| {
            [
                tray_start,
                TRAY_Y,
                (x - TAB_GAP + TRAY_PAD - tray_start).max(0.0),
                TRAY_HEIGHT,
            ]
        });
        let mut at = tray.map_or(tray_start, |t| t[0] + t[2] + TRAY_BUTTONS_GAP);
        if at + BUTTON <= region_end {
            controls.push((centered(at, BUTTON, BUTTON), Tool::NewTab));
            at += BUTTON;
        }
        if scrolls && at + BUTTON <= region_end {
            controls.push((centered(at, BUTTON, BUTTON), Tool::Sessions));
        }
        Self {
            controls,
            tabs: slots,
            strip,
            tray,
            window,
        }
    }

    /// How the strip sits, when tabs are in the title bar and there is room for them.
    pub(crate) fn strip(&self) -> Option<&StripInfo> {
        self.strip.as_ref()
    }

    /// The tray's rectangle, when tabs are in the title bar.
    pub(crate) fn tray(&self) -> Option<Rect> {
        self.tray
    }

    /// `(first shown, count shown, total)` tabs when the title bar holds tabs.
    #[cfg(test)]
    pub(crate) fn tab_window(&self) -> Option<(usize, usize, usize)> {
        self.window
    }

    /// The "⋯" button's rect, when tabs overflow the title bar.
    pub(crate) fn sessions_button(&self) -> Option<Rect> {
        self.controls
            .iter()
            .find_map(|(rect, tool)| matches!(tool, Tool::Sessions).then_some(*rect))
    }

    /// The rect of a button (not a tab).
    pub(crate) fn control_rect(&self, wanted: &Tool) -> Option<Rect> {
        self.controls
            .iter()
            .find_map(|(rect, tool)| (tool == wanted).then_some(*rect))
    }

    /// The workspace button's rect.
    pub(crate) fn workspace_button(&self) -> Option<Rect> {
        self.controls
            .iter()
            .find_map(|(rect, tool)| matches!(tool, Tool::Workspaces).then_some(*rect))
    }

    /// Where the visible tabs are, left to right.
    pub(crate) fn tab_slots(&self) -> Vec<(Rect, String)> {
        self.tabs
            .iter()
            .filter_map(|(rect, _, tab, _)| Some((*rect, tab["id"].as_str()?.to_owned())))
            .collect()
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
        draw_bottom_margin(scene, geometry.status_line(), colors);
        if app.snapshot_mode {
            // Stand-ins for the system's traffic lights in captures.
            for (index, fill) in [[255, 95, 87, 255], [254, 188, 46, 255], [40, 200, 64, 255]]
                .into_iter()
                .enumerate()
            {
                shape(
                    scene,
                    [
                        20.0 + index as f32 * 20.0,
                        (TITLE_HEIGHT - 12.0) * 0.5,
                        12.0,
                        12.0,
                    ],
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
                Tool::Workspaces => {
                    super::workspaces::draw_button(scene, app, rect, colors);
                    continue;
                }
                Tool::Sidebar => Icon::Sidebar,
                Tool::Sessions => Icon::Overflow,
                Tool::Attention => {
                    let count = app.attention_count();
                    let on = hot || app.overlay == Overlay::Bell;
                    button(scene, rect, Icon::Bell, hot, on, colors);
                    if count > 0 {
                        let text = if count > 9 {
                            "9+".to_owned()
                        } else {
                            count.to_string()
                        };
                        // The needs-you colour, like the workspace button's pip, with a 2 pt ring in
                        // the window colour so it reads as cut out of the bar.
                        let pill = [rect[0] + rect[2] - 16.0, rect[1] - 3.0, 20.0, 20.0];
                        scene.shape(UiShape {
                            rect: pill,
                            fill: colors.status_color(Status::AwaitingInput),
                            border: colors.canvas,
                            border_width: Some(2.0),
                            radii: [10.0; 4],
                            ..Default::default()
                        });
                        scene.text(UiText {
                            rect: pill,
                            text,
                            color: [255; 4],
                            size: 9.5,
                            weight: true,
                            align_center: true,
                            ..UiText::default()
                        });
                    }
                    continue;
                }
                Tool::Jump => {
                    draw_jump(scene, rect, hot, colors);
                    continue;
                }
                Tool::Panel => Icon::PanelRight,
                Tool::NewTab => Icon::Add,
                Tool::Tab(_) | Tool::TabClose(_) | Tool::RailEmpty | Tool::RailHost => continue,
            };
            // A panel toggle keeps its quiet ink while its panel is shown, as in the design; only
            // an open popover darkens its button.
            let selected = match tool {
                Tool::Sessions => app.overlay == Overlay::Sessions,
                _ => false,
            };
            button(scene, rect, kind, hot, selected, colors);
        }
        let tray_start = scene.len();
        if let Some(tray) = self.tray {
            shape(scene, tray, 15.0, super::tokens::tray(colors.dark), NONE);
        }
        let tabs_start = scene.len();
        for (hit, index, tab, rect) in &self.tabs {
            let [x, y, w, h] = *rect;
            let active = tab["id"] == app.tab;
            let hot = contains(*hit, pointer);
            let tab_id = tab["id"].as_str();
            let status = tab_id
                .and_then(|id| app.panels.tab_status(id))
                .filter(|_| app.appearance.show_status);
            let title = super::tab_jump::title_of(app, tab, *index);
            let drop = app
                .drop_preview
                .as_ref()
                .is_some_and(|(target, edge)| tab["id"] == *target && edge == "tab");
            let surface = if active {
                super::tokens::raised(colors.dark).0
            } else {
                colors.bar
            };
            if active {
                scene.shape(super::gpu::UiShape {
                    lens: super::gpu::LensKind::Tabs,
                    ..super::tokens::raised_shape(*rect, 11.0, colors.dark)
                });
            } else if hot || drop {
                shape(scene, *rect, 11.0, super::tokens::hover(colors.dark), NONE);
            }
            if drop {
                shape(scene, *rect, 11.0, NONE, colors.accent);
            }
            // The tile carries the program and, as its corner dot, the verified status.
            let tile = 18.0;
            super::process_tile::draw(
                scene,
                [x + 8.0, y + (h - tile) * 0.5],
                tile,
                tab_id
                    .and_then(|id| app.panels.tab_tile(id))
                    .filter(|_| app.appearance.show_process_icon),
                status,
                surface,
                colors,
            );
            let title_x = x + CAPSULE_PAD_LEFT + tile + CAPSULE_GAP;
            let shows_close = active || hot;
            // The close button sits at the right end; the name ends before it.
            let text_end = x + w
                - if shows_close {
                    CLOSE_SIZE + 6.0 + CAPSULE_GAP
                } else {
                    CAPSULE_PAD_RIGHT
                };
            scene.text(UiText {
                rect: [title_x, y, (text_end - title_x).max(0.0), h],
                text: title,
                size: 13.0,
                color: if active { colors.text } else { colors.muted },
                medium: true,
                ellipsize_middle: true,
                ..UiText::default()
            });
        }
        if let Some(strip) = &self.strip {
            // Capsules scrolled partly out of view are cut at the strip's edge, and a fade there
            // says that more tabs wait beyond it.
            scene.clip_from(tabs_start, strip.view);
            strip_fades(scene, strip, colors.bar, super::tokens::tray(colors.dark));
        }
        for &(rect, ref tool) in &self.controls {
            if matches!(tool, Tool::TabClose(_)) {
                let hot = contains(rect, pointer);
                if hot {
                    shape(scene, rect, 6.0, super::tokens::hover(colors.dark), NONE);
                }
                icon(
                    scene,
                    [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
                    Icon::Close,
                    if hot {
                        colors.text
                    } else {
                        super::tokens::text_tertiary(colors.dark)
                    },
                );
            }
        }
        app.panels.slide_spans[0].set((tabs_start, scene.len()));
        // `tin`: the tab tray drops in on the spring, rising from 6 pt above, when the tabs
        // move to the title bar.
        if let (Some(tray), Some(at)) = (self.tray, app.tray_at)
            && app.motion_allowed()
        {
            let age = at.elapsed();
            if age < super::motion::TRAY {
                let t = super::motion::Curve::SPRING
                    .at(age.as_secs_f32() / super::motion::TRAY.as_secs_f32());
                scene.fade_from(tray_start, t.clamp(0.0, 1.0));
                scene.transform_from(tray_start, [tray[0], tray[1]], -6.0 * (1.0 - t), 1.0);
            }
        }
    }
}

/// The width of the fade at a scrolled strip's edge.
const STRIP_FADE: f32 = 22.0;

/// Fades the strip's edges into the tray where tabs hide beyond them (stacked bands: a
/// horizontal gradient is not a shape the renderer has).
fn strip_fades(scene: &mut UiScene, strip: &StripInfo, bar: UiColor, tray: UiColor) {
    const BANDS: usize = 11;
    // The tray is a veil over the bar: the fade needs the colour the eye sees there.
    let a = f32::from(tray[3]) / 255.0;
    let tray: UiColor = std::array::from_fn(|i| {
        if i == 3 {
            255
        } else {
            (f32::from(bar[i]) * (1.0 - a) + f32::from(tray[i]) * a).round() as u8
        }
    });
    let [x, y, w, h] = strip.view;
    let width = STRIP_FADE.min(w * 0.3);
    let band = width / BANDS as f32;
    let mut paint = |at: f32, alpha: f32| {
        let mut fill = tray;
        fill[3] = (255.0 * alpha) as u8;
        shape(scene, [at, y, band + 0.5, h], 0.0, fill, NONE);
    };
    for i in 0..BANDS {
        // Opaque at the edge, clear toward the middle.
        let alpha = (1.0 - (i as f32 + 0.5) / BANDS as f32).powf(1.3);
        if strip.offset > 0.5 {
            paint(x + i as f32 * band, alpha);
        }
        if strip.offset < strip.max_offset() - 0.5 {
            paint(x + w - (i as f32 + 1.0) * band, alpha);
        }
    }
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
        // Clear of the three traffic lights (20 pt in, 20 pt apart).
        88.0
    } else {
        14.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PaneControl {
    SplitRight,
    SplitDown,
    Zoom,
    Close,
    /// Lifts the pane out of the tiling, or puts it back (Pop In). Only on a tab with more than
    /// one pane, and the first control to drop out of a narrow header.
    PopOut,
}

impl PaneControl {
    pub(crate) const ALL: [Self; PANE_CONTROL_COUNT] =
        [Self::SplitRight, Self::SplitDown, Self::Zoom, Self::Close];

    /// The control's name for the pane's state: zoomed or not, floating or tiled.
    pub(crate) fn label_for(self, zoomed: bool, floating: bool) -> &'static str {
        match self {
            Self::PopOut if floating => "Pop in pane",
            other => other.label(zoomed),
        }
    }

    pub(crate) fn label(self, zoomed: bool) -> &'static str {
        match self {
            Self::PopOut => "Pop out pane",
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
                Self::PopOut => "⌘⌥O",
            }
        } else {
            match self {
                Self::SplitRight => "Ctrl+Shift+D",
                Self::SplitDown => "Ctrl+Shift+E",
                // Ctrl+Shift+Z reopens a closed pane, so zoom is the header double-click.
                Self::Zoom => "double-click header",
                Self::Close => "Ctrl+Shift+W",
                Self::PopOut => "Ctrl+Alt+O",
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
            Self::PopOut => Icon::PopOut,
        }
    }
}

/// The controls of a header, in one row at its right edge. A narrow header has fewer of them
/// (see [`pane_control_count`]); they never wrap onto a second row. `pop_out` adds Pop Out (Pop
/// In while floating) at the left end of the row, where it is the first to drop out.
pub(super) fn header_buttons(
    [x, y, w, h]: Rect,
    pop_out: bool,
) -> impl Iterator<Item = (Rect, PaneControl)> {
    let size = PANE_CONTROL_SIZE;
    let standard = pane_control_count(w);
    let mut controls: Vec<PaneControl> = PaneControl::ALL
        .into_iter()
        .skip(PANE_CONTROL_COUNT - standard)
        .collect();
    if pop_out && standard == PANE_CONTROL_COUNT && w >= POP_OUT_MIN_WIDTH {
        controls.insert(0, PaneControl::PopOut);
    }
    let count = controls.len();
    let top = ((HEADER_HEIGHT - size) * 0.5).max(0.0);
    let margin = (w - count as f32 * size).clamp(0.0, 6.0);
    controls
        .into_iter()
        .enumerate()
        .filter_map(move |(col, control)| {
            let left = w - margin - (count - col) as f32 * size;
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
#[cfg(test)]
pub(super) fn signal_halo(
    scene: &mut UiScene,
    app: &App,
    card: Rect,
    status: Option<Status>,
    colors: ChromeColors,
) {
    signal_halo_pulsing(scene, app, card, status, colors, true);
}

/// [`signal_halo`] where `pulsing` says the needs-you ring may still pulse: it pulses three
/// times when a pane starts needing you, then holds still (`App::needs_pulsing`).
pub(super) fn signal_halo_pulsing(
    scene: &mut UiScene,
    app: &App,
    card: Rect,
    status: Option<Status>,
    colors: ChromeColors,
    pulsing: bool,
) {
    let signals = app.appearance.signals;
    let (state, wanted) = match status {
        Some(Status::AwaitingInput | Status::Approval) => (
            Status::AwaitingInput,
            if pulsing { Motion::Pulse } else { Motion::None },
        ),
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

pub(super) fn card(
    scene: &mut UiScene,
    bounds: Rect,
    colors: ChromeColors,
    body: UiColor,
    edge: Option<UiColor>,
    elevation: super::tokens::Elevation,
) {
    if bounds[2] <= 0.0 || bounds[3] <= 0.0 {
        return;
    }
    let color = edge.unwrap_or(colors.border);
    // The plain card edge is a 0.5 pt hairline ring (half of `ui.border_width`, so the default
    // is the design's 0.5); a state edge (needs you, failed) keeps the full width to read.
    let width = if color == colors.border {
        colors.metrics.border * 0.5
    } else {
        colors.metrics.border
    };
    scene.shape(UiShape {
        rect: bounds,
        fill: body,
        border: color,
        border_width: Some(width),
        radii: [colors.metrics.pane_radius; 4],
        shadows: super::tokens::elevation(elevation, colors.dark),
        ..Default::default()
    });
}

#[derive(Default)]
pub(super) struct HeaderText<'a> {
    pub title: &'a str,
    pub cwd: Option<&'a str>,
    pub process: Option<&'a str>,
    /// What the tile stands for when that is not `process` (see `PaneRow::tile`).
    pub tile: Option<&'a str>,
    pub status: Option<Status>,
    /// Where the pane runs, when that is not this machine.
    pub location: Option<&'a super::connections::Chip>,
}

/// Whether a pane's header controls are drawn: on the focused pane and on the one under the
/// pointer. They stay in place and keep their hit targets (and accessibility actions) on every
/// pane, so showing them is only a matter of drawing.
pub(super) fn controls_visible(app: &App, view: &PaneView, card: Rect) -> bool {
    if view.pane == app.focused {
        return true;
    }
    let pane = app.geometry().view(view);
    app.overlay == Overlay::None
        && contains(card, app.pane_pointer(view, &pane, app.logical_pointer()))
}

/// The status pill: a tinted capsule with a dot and the word in the status colour (deepened on
/// light finishes). Text plus dot, never colour alone. Returns the width used, 0 if it does not
/// fit.
/// The width of the chip [`status_pill`] draws for `status`.
pub(super) fn status_pill_width(status: Status) -> f32 {
    (status.label().chars().count() as f32 * 10.5 * 0.56 + 26.0).min(132.0)
}

pub(super) fn status_pill(
    scene: &mut UiScene,
    [x, y, w, h]: Rect,
    status: Status,
    colors: ChromeColors,
) -> f32 {
    let word = status.label();
    let size = 10.5;
    let width = status_pill_width(status);
    if width > w {
        return 0.0;
    }
    let rect = [x + w - width, y + (h - 18.0) * 0.5, width, 18.0];
    let base = colors.status_color(status);
    let mut tint = base;
    tint[3] = if colors.dark { 40 } else { 36 };
    shape(scene, rect, 9.0, tint, NONE);
    let (dx, dy) = (rect[0] + 10.0, rect[1] + 9.0);
    if matches!(status, Status::Background(_)) {
        // A hollow ring says "waiting" without colour.
        shape(scene, [dx - 3.5, dy - 3.5, 7.0, 7.0], 3.5, NONE, base);
    } else {
        shape(scene, [dx - 3.0, dy - 3.0, 6.0, 6.0], 3.0, base, NONE);
    }
    let text = colors.status_ink(status);
    label(
        scene,
        [rect[0] + 17.0, rect[1], width - 20.0, 18.0],
        &word,
        size,
        text,
        true,
    );
    width
}

/// Header text size and the process tile beside it (`docs/design/design-system.md` §3, §4).
const HEADER_TITLE_SIZE: f32 = 12.5;
const HEADER_PATH_SIZE: f32 = 12.0;
const HEADER_TILE: f32 = 20.0;

/// The pane header's grab handle: its leading tile, with a little room around it. `None` when
/// the header is too narrow to carry a tile (it then has no handle either).
pub(super) fn header_handle([x, y, w, h]: Rect) -> Option<Rect> {
    let first_line = HEADER_HEIGHT.min(h);
    (w >= 60.0 && first_line >= HEADER_TILE + 4.0).then_some([
        x + 14.0 - 4.0,
        y + (first_line - HEADER_TILE) * 0.5 - 4.0,
        HEADER_TILE + 8.0,
        HEADER_TILE + 8.0,
    ])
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
        tile,
        status,
        location,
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
    // The card is the surface and the header never takes a state wash: a pane that needs you
    // or failed shows it on its edge, and the status chip says it in words.
    if signals != PaneSignals::Classic
        && !focused
        && matches!(shown_status, Some(Status::Working | Status::Running))
    {
        // A line while the program works: it says "busy" without drawing the eye. It is 1 pt,
        // inside the card's rounded corners, and the focused pane hides it (the focus ring and
        // the status chip already mark that pane). Full signals sweep a light along a working
        // agent's line (on the GPU); otherwise it is still.
        let line = shown_status.unwrap_or(Status::Working);
        let inner = radius.min(w * 0.25);
        scene.shape(UiShape {
            rect: [
                x + border + inner,
                y + border,
                w - 2.0 * (border + inner),
                1.0,
            ],
            fill: colors.status_color(line),
            motion: if line == Status::Working {
                app.signal_motion(signals, Motion::Sweep)
            } else {
                Motion::None
            },
            ..Default::default()
        });
    }
    let pane = app.geometry().view(view);
    let pointer = app.pane_pointer(view, &pane, app.logical_pointer());
    let zoomed = app.zoomed(&view.pane);
    let pop_out = app.pop_out_state(&view.pane);
    let mut right = x + w - 8.0;
    // The pane controls are tertiary ink on every pane, focused or not.
    let color = super::tokens::text_tertiary(colors.dark);
    let wanted = controls_visible(app, view, pane.card);
    // They fade and slide in over 160 ms and out the same way.
    let reveal = app.controls_reveal(&view.pane, wanted);
    let show_controls = reveal > 0.0;
    let controls_start = scene.len();
    for (rect, control) in header_buttons(bounds, pop_out.is_some()) {
        // Room is reserved only while the controls are (or are about to be) shown: a pane
        // without them gives the title and path the whole header.
        if wanted {
            right = right.min(rect[0] - 4.0);
        }
        if !show_controls {
            continue;
        }
        if app.overlay == Overlay::None && contains(rect, pointer) {
            shape(
                scene,
                rect,
                colors.metrics.radius + 3.0,
                super::tokens::hover(colors.dark),
                NONE,
            );
        }
        icon(
            scene,
            [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
            control.icon(zoomed),
            if contains(rect, pointer) {
                colors.text
            } else {
                color
            },
        );
    }
    if show_controls && reveal < 1.0 {
        scene.fade_from(controls_start, reveal);
        scene.transform_from(controls_start, [x + w, y], -4.0 * (1.0 - reveal), 1.0);
    }
    let first_line = HEADER_HEIGHT.max(colors.metrics.text_size + 5.0).min(h);
    let mid = y + first_line * 0.5;
    let tile_x = x + 14.0;
    let mut title_x = x + 14.0;
    if w >= 60.0 && first_line >= HEADER_TILE + 4.0 {
        // Over the tile the header can be grabbed: the program's logo gives way to four arrows
        // while the pointer is there (or the pane is being dragged), which is how a person learns
        // that the header moves the pane.
        let dragging = app.pane_drag.as_deref() == Some(view.pane.as_str()) && app.pane_drag_moved;
        let over = app.overlay == Overlay::None
            && header_handle(bounds).is_some_and(|rect| contains(rect, pointer));
        let grab = app.handle_reveal(&view.pane, over || dragging);
        let at = [tile_x, mid - HEADER_TILE * 0.5];
        let logo = scene.len();
        super::process_tile::draw(
            scene,
            at,
            HEADER_TILE,
            tile.or(process).filter(|_| appearance.show_process_icon),
            None,
            colors.canvas,
            colors,
        );
        if grab > 0.0 {
            let glyph = scene.len();
            scene.fade_range(logo, glyph, 1.0 - grab);
            shape(
                scene,
                [at[0], at[1], HEADER_TILE, HEADER_TILE],
                super::process_tile::tile_radius(HEADER_TILE),
                super::tokens::tray(colors.dark),
                NONE,
            );
            icon(
                scene,
                [at[0] + HEADER_TILE * 0.5, at[1] + HEADER_TILE * 0.5],
                Icon::Move,
                super::tokens::text_secondary(colors.dark),
            );
            scene.fade_from(glyph, grab);
        }
        title_x = tile_x + HEADER_TILE + 10.0;
    }
    let process = process
        .filter(|_| appearance.show_process)
        .filter(|process| !process.eq_ignore_ascii_case(title));
    let status = status
        .filter(|_| appearance.show_status)
        .filter(|status| *status != Status::Idle || process.is_some());
    let minimal = appearance.header == HeaderDensity::Minimal;
    let cwd = cwd.filter(|_| appearance.show_cwd);
    // Every width is measured in the face it is drawn in.
    let title_weight = if focused {
        super::kit::Weight::Semibold
    } else {
        super::kit::Weight::Medium
    };
    let alloc = allocate_header(
        right - title_x,
        HeaderWant {
            title: super::kit::text_width_w(title, HEADER_TITLE_SIZE, title_weight),
            location: location.map_or(0.0, super::connections::location_width),
            path: cwd
                .filter(|_| minimal)
                .map_or(0.0, |cwd| super::kit::text_width(cwd, HEADER_PATH_SIZE)),
            chip: status.filter(|_| minimal).map(status_pill_width),
        },
    );
    scene.text(UiText {
        rect: [title_x, y, alloc.title, first_line],
        text: title.to_owned(),
        color: if focused {
            colors.text
        } else {
            super::tokens::text_secondary(colors.dark)
        },
        size: HEADER_TITLE_SIZE,
        weight: focused,
        medium: !focused,
        ellipsize_middle: true,
        ..UiText::default()
    });
    let mut cursor = title_x + alloc.title + HEADER_GAP;
    if let Some(place) = location.filter(|_| alloc.location > 0.0) {
        // The host's name and state, right after the title.
        let used = super::connections::draw_location(
            scene,
            [cursor, y, alloc.location, first_line],
            place,
            colors,
        );
        if used > 0.0 {
            cursor += used + 8.0;
        }
    }
    if minimal {
        // The muted tilde path (its start elided so the folder stays visible), then the chip.
        if let Some(cwd) = cwd.filter(|_| alloc.path > 0.0) {
            scene.text(UiText {
                rect: [cursor, y, alloc.path, first_line],
                text: cwd.to_owned(),
                color: super::tokens::text_secondary(colors.dark),
                size: HEADER_PATH_SIZE,
                ellipsize_start: true,
                ..UiText::default()
            });
            cursor += alloc.path + 8.0;
        }
        if let Some(status) = status {
            match alloc.chip {
                ChipForm::Full => {
                    status_pill(
                        scene,
                        [cursor, y, status_pill_width(status), first_line],
                        status,
                        colors,
                    );
                }
                ChipForm::Dot => status_dot(scene, [cursor, mid], status, colors),
                ChipForm::None => {}
            }
        }
    } else {
        let title_size = colors.metrics.text_size;
        let detail_size = title_size - 1.0;
        let row_height = appearance.header_detail_height();
        let mut detail_y = y + first_line;
        let detail_x = tile_x.min(x + 8.0 + w * 0.25);
        let detail_width = x + w - 8.0 - detail_x;
        if appearance.header == HeaderDensity::Detailed && appearance.show_cwd {
            if let Some(cwd) = cwd {
                scene.text(UiText {
                    rect: [
                        detail_x,
                        detail_y,
                        detail_width,
                        row_height.min(y + h - detail_y),
                    ],
                    text: cwd.to_owned(),
                    color: colors.muted,
                    size: detail_size,
                    ellipsize_start: true,
                    ..UiText::default()
                });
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
            colors,
        );
    }
}

/// Points between the title and what follows it on the first line.
const HEADER_GAP: f32 = 10.0;
/// Room a status dot takes (a 8 pt dot).
const STATUS_DOT: f32 = 8.0;
/// The least a path is worth drawing at.
const PATH_MIN: f32 = 28.0;

/// How the status chip is drawn when the header is short of room: the word and dot, or a
/// coloured dot alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChipForm {
    Full,
    Dot,
    None,
}

/// The widths a header's first line would like, in points.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct HeaderWant {
    pub title: f32,
    pub location: f32,
    pub path: f32,
    /// The full status chip, if there is a status on this line.
    pub chip: Option<f32>,
}

/// What the first line gives each part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct HeaderAlloc {
    pub title: f32,
    pub location: f32,
    pub path: f32,
    pub chip: ChipForm,
}

/// Shares `avail` points (from the title's left edge to where the controls start, or the right
/// padding when none are shown) by priority: the title is never cut while it fits, then the
/// status chip (its word, else a dot), then the host chip, and the path takes what is left and
/// is the first to be cut or dropped (and always before the status word gives way to a dot). Only a title that cannot fit beside even a dot is cut.
pub(super) fn allocate_header(avail: f32, want: HeaderWant) -> HeaderAlloc {
    let avail = avail.max(0.0);
    let space = |chip: f32| chip + HEADER_GAP;
    let (chip, chip_space) = match want.chip {
        Some(full) if want.title + space(full) <= avail => (ChipForm::Full, space(full)),
        Some(_) => (ChipForm::Dot, space(STATUS_DOT)),
        None => (ChipForm::None, 0.0),
    };
    let (chip, chip_space) = if chip == ChipForm::Dot && avail < chip_space + 24.0 {
        (ChipForm::None, 0.0)
    } else {
        (chip, chip_space)
    };
    let title = want.title.min((avail - chip_space).max(0.0));
    let mut rest = avail - title - chip_space;
    let mut location = 0.0;
    if want.location > 0.0 {
        let room = rest - HEADER_GAP;
        if room >= want.location.min(48.0) {
            location = want.location.min(room);
            rest -= location + HEADER_GAP;
        }
    }
    let room = rest - HEADER_GAP;
    // The path is metadata and elides first: while the status word is down to a dot (or gone)
    // the path is already gone.
    let path = if want.path > 0.0 && room >= PATH_MIN && chip != ChipForm::Dot {
        want.path.min(room)
    } else {
        0.0
    };
    HeaderAlloc {
        title,
        location,
        path,
        chip,
    }
}

/// The status as a coloured dot centred on `at`, for a header too narrow for the chip's word.
/// A waiting background task stays a hollow ring, so the shape still says something.
fn status_dot(scene: &mut UiScene, [x, y]: Point, status: Status, colors: ChromeColors) {
    let base = colors.status_color(status);
    let rect = [x, y - STATUS_DOT * 0.5, STATUS_DOT, STATUS_DOT];
    if matches!(status, Status::Background(_)) {
        shape(scene, rect, STATUS_DOT * 0.5, NONE, base);
    } else {
        shape(scene, rect, STATUS_DOT * 0.5, base, NONE);
    }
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
    super::kit::popover_surface(
        scene,
        [x, y, w, 30.0],
        super::kit::Radius::HoverCard,
        colors,
    );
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
    super::kit::popover_surface(
        scene,
        [x, y, w, 34.0],
        super::kit::Radius::HoverCard,
        colors,
    );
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
    // The case switch is a kit button: lit (primary) while case matters, quiet otherwise.
    super::kit::pill_button(
        scene,
        toggle,
        "Aa",
        if case_sensitive {
            super::kit::ButtonKind::Primary
        } else {
            super::kit::ButtonKind::Secondary
        },
        super::kit::ButtonState::default(),
        None,
        colors,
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
    fn every_pane_edge_is_a_hairline_ring_and_a_state_edge_keeps_the_border_width() {
        use crate::app::appearance::Appearance;
        let colors = Appearance::default().colors(true, false);
        for signals in [PaneSignals::Quiet, PaneSignals::Full] {
            for status in [None, Some(Status::AwaitingInput), Some(Status::Failed)] {
                let mut scene = UiScene::default();
                let edge = colors.pane_edge(status, signals);
                card(
                    &mut scene,
                    [0.0, 0.0, 100.0, 80.0],
                    colors,
                    NONE,
                    Some(edge),
                    crate::app::tokens::Elevation::Card,
                );
                let shapes = scene.shapes();
                assert_eq!(shapes.len(), 1);
                // A plain edge is the 0.5 pt hairline ring; a state edge keeps the full width.
                let width = if edge == colors.border {
                    colors.metrics.border * 0.5
                } else {
                    colors.metrics.border
                };
                assert_eq!(shapes[0].border_width, Some(width));
                assert_eq!(shapes[0].border, edge);
                assert_eq!(shapes[0].radii, [colors.metrics.pane_radius; 4]);
            }
        }
        // Panes are rounded cards with room between them.
        assert_eq!(colors.metrics.pane_radius, 14.0);
    }
    use crate::app::scene::Geometry;

    #[test]
    fn header_controls_stay_in_one_row_and_thin_out_as_the_header_narrows() {
        let mut previous = PANE_CONTROL_COUNT;
        for width in [480, 240, 200, 150, 112, 88, 66, 44] {
            let geometry = Geometry::new((width, 400), 1.0, (8.0, 16.0));
            let [x, y, w, h] = geometry.pane([0.0, 0.0, 1.0, 1.0]).header;
            let buttons = header_buttons([x, y, w, h], false).collect::<Vec<_>>();
            assert_eq!(buttons.len(), pane_control_count(w));
            assert!(buttons.len() <= previous, "fewer controls as it narrows");
            previous = buttons.len();
            // One row: every control shares the same top, and the last one is Close.
            assert!(buttons.iter().all(|(r, _)| r[1] == buttons[0].0[1]));
            if let Some((_, control)) = buttons.last() {
                assert_eq!(*control, PaneControl::Close);
            }
            for (i, ([left, top, bw, bh], _)) in buttons.iter().copied().enumerate() {
                assert_eq!([bw, bh], [24.0, 24.0]);
                assert!(left >= x && left + bw <= x + w);
                assert!(top >= y && top + bh <= y + h);
                assert!(buttons.iter().enumerate().all(|(j, (other, _))| {
                    i == j || !contains(*other, [left + bw / 2.0, top + bh / 2.0])
                }));
            }
        }
        assert_eq!(pane_control_count(480.0), 4);
        assert_eq!(pane_control_count(100.0), 0);
    }

    #[test]
    fn header_density_changes_content_height_without_moving_the_controls() {
        // 460 pt leaves an even grid height under the title bar and the 6 pt bottom margin, so a
        // half-height pane lands on a whole point.
        let geometry = Geometry::new((733, 460), 1.0, (8.0, 16.0));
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
            let current = header_buttons(pane.header, false).collect::<Vec<_>>();
            assert_eq!(current.len(), 4);
            if let Some(previous) = &buttons {
                assert!(previous == &current);
            }
            buttons = Some(current);
            header_heights.push(pane.header[3]);
            assert!(pane.content[1] > pane.header[1] + pane.header[3]);
            assert!(pane.content[1] + pane.content[3] <= pane.card[1] + pane.card[3]);
        }
        // 42 pt first line, 15 pt for each detail line.
        assert_eq!(header_heights, [42.0, 57.0, 72.0]);
        appearance.show_header = false;
        let hidden = geometry
            .with_appearance(appearance)
            .pane([0.5, 0.5, 0.5, 0.5]);
        assert_eq!(hidden.header[3], 0.0);
        assert_eq!(header_buttons(hidden.header, false).count(), 0);
        assert_eq!(
            hidden.content[1] - hidden.card[1],
            appearance.metrics.pane_padding
        );
    }

    fn want(title: f32, path: f32, chip: Option<f32>) -> HeaderWant {
        HeaderWant {
            title,
            location: 0.0,
            path,
            chip,
        }
    }

    #[test]
    fn a_narrow_header_keeps_the_title_whole_and_gives_way_with_the_path_then_the_chip_word() {
        // 600 pt window with a split: the pane header has about 150 pt after the tile and the
        // controls. The title (40) and the chip (70) fit; the path is what is cut.
        let got = allocate_header(150.0, want(40.0, 120.0, Some(70.0)));
        assert_eq!(got.title, 40.0);
        assert_eq!(got.chip, ChipForm::Full);
        assert!(got.path == 0.0 || got.path <= 150.0 - 40.0 - 80.0 - 10.0);
        // A little narrower: the word gives way to a dot, the title stays whole.
        let got = allocate_header(90.0, want(60.0, 100.0, Some(70.0)));
        assert_eq!((got.title, got.chip, got.path), (60.0, ChipForm::Dot, 0.0));
        // The path never outlives the chip's word: with room for the title, a dot and a sliver of
        // path, the path is still dropped.
        let got = allocate_header(130.0, want(60.0, 120.0, Some(70.0)));
        assert_eq!((got.chip, got.path), (ChipForm::Dot, 0.0), "{got:?}");
        // Narrower than the title: only then is it cut, and never to nothing beside the dot.
        let got = allocate_header(50.0, want(80.0, 100.0, Some(70.0)));
        assert!(got.title > 0.0 && got.title < 80.0, "{got:?}");
        assert_eq!(got.chip, ChipForm::Dot);
        assert_eq!(got.path, 0.0);
        // No room for a dot beside a readable title: the title takes it all.
        let got = allocate_header(30.0, want(80.0, 0.0, Some(70.0)));
        assert_eq!((got.title, got.chip), (30.0, ChipForm::None));
    }

    #[test]
    fn a_split_header_shows_short_titles_whole_and_a_wide_one_frees_the_hidden_controls_room() {
        // A split pane: 190 pt from the title to the controls.
        for title in [14.0, 22.0, 30.0] {
            let got = allocate_header(190.0 - 96.0, want(title, 0.0, None));
            assert_eq!(got.title, title, "a short title is never cut");
        }
        // Wide pane, controls hidden (not hovered): their 100 pt go to the path.
        let (avail, controls) = (330.0, 100.0);
        let shown = allocate_header(avail - controls, want(50.0, 200.0, Some(70.0)));
        let hidden = allocate_header(avail, want(50.0, 200.0, Some(70.0)));
        assert_eq!((shown.chip, hidden.chip), (ChipForm::Full, ChipForm::Full));
        assert!(hidden.path > shown.path);
        assert!(
            hidden.path >= 190.0,
            "nearly the whole path fits with nothing reserved"
        );
        assert!(shown.path < 200.0);
        // Everything the line draws stays within the room.
        for got in [shown, hidden] {
            let chip = if got.chip == ChipForm::Full {
                70.0 + 10.0
            } else {
                0.0
            };
            assert!(got.title + HEADER_GAP + got.path + chip <= avail + 0.01);
        }
    }

    #[test]
    fn the_host_chip_comes_before_the_path_and_the_path_is_dropped_when_too_short_to_read() {
        let got = allocate_header(
            200.0,
            HeaderWant {
                title: 50.0,
                location: 80.0,
                path: 120.0,
                chip: None,
            },
        );
        assert_eq!(got.location, 80.0);
        assert!(got.path < 120.0 && got.path >= PATH_MIN);
        let got = allocate_header(
            155.0,
            HeaderWant {
                title: 50.0,
                location: 80.0,
                path: 120.0,
                chip: None,
            },
        );
        assert_eq!(got.location, 80.0);
        assert_eq!(got.path, 0.0, "a sliver of path is not drawn");
    }
}

#[cfg(test)]
#[path = "chrome_status_chip_tests.rs"]
mod status_chip_tests;
