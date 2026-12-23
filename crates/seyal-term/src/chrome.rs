use super::{
    App, Overlay, PaneView, Value, active_workspace_tabs,
    appearance::{HeaderDensity, PaneSignals, Status},
    gpu,
    gpu::{Motion, UiColor, UiScene, UiShape, UiText},
    kit, motion, process_tile,
    scene::{
        HEADER_EXTRA_LINE, HEADER_HEIGHT, PANE_CONTROL_COUNT, PANE_CONTROL_SIZE, POP_OUT_MIN_WIDTH,
        Point, Rect, TITLE_HEIGHT, contains, pane_control_count,
    },
    tab_jump, tabstrip,
    tabstrip::{CLOSE_SIZE, TAB_GAP, TAB_MAX_WIDTH, TAB_MIN_ACTIVE, TAB_MIN_WIDTH},
    tokens, workspaces,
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
    let start = scene.len();
    let (sin, cos) = (turn * std::f32::consts::PI).sin_cos();
    let at = |dx: f32, dy: f32| {
        [
            center[0] + dx * cos - dy * sin,
            center[1] + dx * sin + dy * cos,
        ]
    };
    scene.shape(UiShape::stroke(at(-4.0, -2.0), at(0.0, 2.0), 1.5, color));
    scene.shape(UiShape::stroke(at(0.0, 2.0), at(4.0, -2.0), 1.5, color));
    scene.transform_from(start, center, 0.0, super::icon_metrics::LINE_SCALE);
}

pub(super) fn icon(scene: &mut UiScene, center: Point, kind: Icon, color: UiColor) {
    let start = scene.len();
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
        // Chevrons are drawn at 1.5 pt, then scaled 0.9 about the centre (1.35 pt).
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
        // A light 11 pt cross (1.4 pt stroke), then scaled 0.9 about the centre: a dismiss mark,
        // not a control, so it never reads bolder than the text beside it.
        Icon::Close => {
            diagonal_wide(scene, 1.4, -3.2, -3.2, 3.2, 3.2);
            diagonal_wide(scene, 1.4, 3.2, -3.2, -3.2, 3.2);
        }
    }
    scene.transform_from(start, center, 0.0, super::icon_metrics::LINE_SCALE);
}

#[path = "chrome/toolbar.rs"]
mod toolbar;
pub(super) use toolbar::{PaneControl, Tool, Toolbar, tabs_in_titlebar};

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
    /// The chip's words when they are not `status`'s own (a plain pane's "Failed (exit 2)").
    pub status_words: Option<&'a str>,
    /// Where the pane runs, when that is not this machine.
    pub location: Option<&'a super::connections::Chip>,
    /// Core guessed from the program's name that the pane works on another machine.
    pub likely_remote: bool,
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
    status_pill_width_for(&status.label())
}

/// The chip's text size, and the room before its words (edge, dot, gap) and after them.
const PILL_TEXT: f32 = 10.5;
const PILL_LEAD: f32 = 17.0;
const PILL_TRAIL: f32 = 7.0;

/// The width of a chip that says `word`: its words as shaped in the face they are drawn in, with
/// the same room after them as before the dot.
pub(super) fn status_pill_width_for(word: &str) -> f32 {
    let drawn = super::kit::text_width_w(word, PILL_TEXT, super::kit::Weight::Semibold);
    (PILL_LEAD + drawn + PILL_TRAIL).min(132.0)
}

pub(super) fn status_pill(
    scene: &mut UiScene,
    rect: Rect,
    status: Status,
    colors: ChromeColors,
) -> f32 {
    status_pill_words(scene, rect, status, &status.label(), colors)
}

/// [`status_pill`] in `status`'s colour with other words, such as "Failed (exit 2)".
pub(super) fn status_pill_words(
    scene: &mut UiScene,
    [x, y, w, h]: Rect,
    status: Status,
    word: &str,
    colors: ChromeColors,
) -> f32 {
    let size = PILL_TEXT;
    let width = status_pill_width_for(word);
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
        [
            rect[0] + PILL_LEAD,
            rect[1],
            width - PILL_LEAD - PILL_TRAIL,
            18.0,
        ],
        word,
        size,
        text,
        true,
    );
    width
}

/// Header text size and the process tile beside it (`docs/design/design-system.md` §3, §4).
const HEADER_TITLE_SIZE: f32 = 12.5;
const HEADER_PATH_SIZE: f32 = 12.0;
const HEADER_TILE: f32 = super::icon_metrics::TILE_ROW;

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
        status_words,
        location,
        likely_remote,
    } = text;
    // The pane's environment label (CONN-004), drawn just before the location.
    let environment = app
        .panels
        .pane_metadata(&view.pane)
        .and_then(|row| row.environment.as_ref());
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
        title_x = tile_x + HEADER_TILE + super::icon_metrics::TILE_LABEL_GAP;
    }
    let process = process
        .filter(|_| appearance.show_process)
        .filter(|process| !process.eq_ignore_ascii_case(title));
    let status = status
        .filter(|_| appearance.show_status)
        .filter(|status| *status != Status::Idle || process.is_some());
    let words = status.map(|status| status_words.map_or_else(|| status.label(), str::to_owned));
    let cwd = cwd.filter(|_| appearance.show_cwd);
    // Every density is one header row: what it adds after the title is metadata on that row
    // (the folder, the program, or both), elided first by `allocate_header`. It never adds rows
    // or moves the terminal down.
    let detail = header_detail(appearance.header, cwd, process, likely_remote);
    // With more rows (`ui.pane_header_lines`) the detail leaves the title's row: two rows put it
    // on the second; three put the folder on the second and the program, a "likely remote"
    // note and the status chip on the third, moving up when a row above has nothing to say.
    // Controls and the grab handle stay on the first.
    let lines = appearance.header_lines.clamp(1, 3);
    let (detail, second, third) = match lines {
        1 => (detail, None, None),
        2 => (None, detail, None),
        _ => (
            None,
            cwd.map(str::to_owned),
            header_detail(HeaderDensity::Compact, None, process, likely_remote),
        ),
    };
    let chip_on_first = lines < 3;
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
            location: location.map_or(0.0, super::connections::location_width)
                + environment.map_or(0.0, |tag| tag.width() + 8.0),
            path: detail
                .as_deref()
                .map_or(0.0, |text| super::kit::text_width(text, HEADER_PATH_SIZE)),
            chip: words
                .as_deref()
                .filter(|_| chip_on_first)
                .map(status_pill_width_for),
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
    // The environment label first, then the host's name and state, right after the title.
    let mut place_room = alloc.location;
    if let Some(tag) = environment.filter(|_| place_room > 0.0) {
        let used =
            super::environment_tag::draw(scene, [cursor, y, place_room, first_line], tag, colors);
        if used > 0.0 {
            cursor += used + 8.0;
            place_room = (place_room - used - 8.0).max(0.0);
        }
    }
    if let Some(place) = location.filter(|_| place_room > 0.0) {
        let used = super::connections::draw_location(
            scene,
            [cursor, y, place_room, first_line],
            place,
            colors,
        );
        if used > 0.0 {
            cursor += used + 8.0;
        }
    }
    // The muted folder and program (the start elided so the end stays visible), then the chip.
    if let Some(text) = detail.filter(|_| alloc.path > 0.0) {
        scene.text(UiText {
            rect: [cursor, y, alloc.path, first_line],
            text,
            color: super::tokens::text_secondary(colors.dark),
            size: HEADER_PATH_SIZE,
            ellipsize_start: true,
            ..UiText::default()
        });
        cursor += alloc.path + 8.0;
    }
    if lines > 1 {
        header_rows(
            scene,
            [title_x, mid, x + w - 14.0 - title_x, y + h - mid],
            [second, third],
            status.zip(words.clone()).filter(|_| !chip_on_first),
            colors,
        );
    }
    if let Some(status) = status.filter(|_| chip_on_first) {
        match alloc.chip {
            ChipForm::Full => {
                let words = words.unwrap_or_default();
                status_pill_words(
                    scene,
                    [cursor, y, status_pill_width_for(&words), first_line],
                    status,
                    &words,
                    colors,
                );
            }
            ChipForm::Dot => status_dot(scene, [cursor, mid], status, colors),
            ChipForm::None => {}
        }
    }
}

/// Header rows after the first, below the title's row centre `mid`, in `[x, mid, w, h]` (`h`
/// reaches the header's bottom). Each row is one row-height below the one before, the title's
/// included, so the spacing is even. What there is fills the rows from the top: a row with
/// nothing to say is skipped, never left blank between the title and the text under it (the
/// header keeps its height, so panes side by side stay level). Each text is muted, its start
/// elided so the end stays visible; the status chip follows the last text (or has a row of its
/// own when there is none), a dot when the row is short of room. A row that does not fit is not
/// drawn.
fn header_rows(
    scene: &mut UiScene,
    [x, mid, w, h]: Rect,
    rows: [Option<String>; 2],
    chip: Option<(Status, String)>,
    colors: ChromeColors,
) {
    let mut rows: Vec<Option<String>> = rows.into_iter().flatten().map(Some).collect();
    if rows.is_empty() && chip.is_some() {
        rows.push(None);
    }
    let count = rows.len();
    let pitch = HEADER_EXTRA_LINE;
    for (i, text) in rows.into_iter().enumerate() {
        let top = mid + (i + 1) as f32 * pitch - pitch * 0.5;
        if w <= 0.0 || top + pitch > mid + h + 0.5 {
            return;
        }
        let row_chip = chip.as_ref().filter(|_| i + 1 == count);
        let chip_w = row_chip.map_or(0.0, |(_, words)| status_pill_width_for(words) + 8.0);
        let room = if chip_w > 0.0 && chip_w > w * 0.5 {
            w - STATUS_DOT - 8.0
        } else {
            w - chip_w
        };
        let mut cursor = x;
        if let Some(text) = text.filter(|_| room > PATH_MIN) {
            let width = super::kit::text_width(&text, HEADER_PATH_SIZE).min(room);
            scene.text(UiText {
                rect: [x, top, width, pitch],
                text,
                color: super::tokens::text_secondary(colors.dark),
                size: HEADER_PATH_SIZE,
                ellipsize_start: true,
                ..UiText::default()
            });
            cursor += width + 8.0;
        }
        if let Some((status, words)) = row_chip {
            let left = x + w - cursor;
            let full = status_pill_width_for(words);
            if full <= left {
                status_pill_words(scene, [cursor, top, full, pitch], *status, words, colors);
            } else if STATUS_DOT <= left {
                status_dot(scene, [cursor, top + pitch * 0.5], *status, colors);
            }
        }
    }
}

/// The muted text after the title: the folder, the program, or both by density, and "likely
/// remote" in words when the pane's place is only a guess from the program's name.
pub(super) fn header_detail(
    density: HeaderDensity,
    cwd: Option<&str>,
    process: Option<&str>,
    likely_remote: bool,
) -> Option<String> {
    let base: Option<String> = match density {
        HeaderDensity::Minimal => cwd.map(str::to_owned),
        HeaderDensity::Compact => process.map(str::to_owned),
        HeaderDensity::Detailed => match (cwd, process) {
            (Some(cwd), Some(process)) => Some(format!("{cwd} \u{b7} {process}")),
            (one, other) => one.or(other).map(str::to_owned),
        },
    };
    if !likely_remote {
        return base;
    }
    Some(match base {
        Some(base) => format!("{base} \u{b7} likely remote"),
        None => "likely remote".to_owned(),
    })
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
    fn a_guessed_remote_pane_says_likely_remote_in_words_at_every_density() {
        use HeaderDensity::*;
        for density in [Minimal, Compact, Detailed] {
            let text = header_detail(density, Some("~/app"), Some("ssh"), true).unwrap();
            assert!(text.ends_with("likely remote"), "{density:?}: {text}");
            let plain = header_detail(density, Some("~/app"), Some("ssh"), false).unwrap();
            assert!(!plain.contains("remote"), "{density:?}: {plain}");
        }
        assert_eq!(
            header_detail(Compact, None, None, true).as_deref(),
            Some("likely remote")
        );
        assert_eq!(header_detail(Compact, None, None, false), None);
    }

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
    fn header_density_never_changes_the_header_height_or_moves_the_controls() {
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
        // One 42 pt row in every density: detail shares the title's row.
        assert_eq!(header_heights, [42.0, 42.0, 42.0]);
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
