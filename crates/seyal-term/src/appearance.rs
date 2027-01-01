use serde_json::Value;

use super::gpu::UiColor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Waiting,
    Working,
    /// A question or dialog for the person (`?`).
    AwaitingInput,
    /// A permission prompt (`!`).
    Approval,
    /// The turn is over but tasks it started still run; the count is shown when Core gives it.
    /// It does not need the person.
    Background(Option<u32>),
    Running,
    Succeeded,
    Completed,
    Failed,
    OnHold,
    Idle,
    /// The program ended; that says it is over, not that the work succeeded.
    Exited,
    Lost,
    /// The last report lapsed and nothing newer says what the program is doing.
    Stale,
}

impl Status {
    pub(super) fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "waiting" => Self::Waiting,
            "on_hold" => Self::OnHold,
            "needs_you" => Self::AwaitingInput,
            "working" => Self::Working,
            "awaiting_input" | "blocked" => Self::AwaitingInput,
            "approval" => Self::Approval,
            "background" => Self::Background(None),
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "completed" | "done" => Self::Completed,
            "failed" => Self::Failed,
            "lost" => Self::Lost,
            "idle" => Self::Idle,
            _ => return None,
        })
    }

    pub(super) fn label(self) -> String {
        match self {
            Self::Background(Some(count)) => format!("Waiting on background ({count})"),
            other => other.word().to_owned(),
        }
    }

    /// The short word a state tag shows on a row or a tab: approvals and questions ask for the person, and
    /// background work is one word, so no tag is ever wider than the row can give it.
    pub(super) fn tag(self) -> String {
        match self {
            Self::Approval | Self::AwaitingInput => "Needs you".to_owned(),
            Self::Background(_) => "Background".to_owned(),
            other => other.word().to_owned(),
        }
    }

    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting",
            Self::Working => "Working",
            Self::AwaitingInput => "Needs you",
            Self::Approval => "Approval",
            Self::Background(_) => "Waiting on background",
            Self::Running => "Running",
            Self::Succeeded => "Succeeded",
            Self::Completed => "Done",
            Self::Failed => "Failed",
            Self::OnHold => "On hold",
            Self::Idle => "Idle",
            Self::Exited => "Exited",
            Self::Lost => "Lost",
            Self::Stale => "Out of date",
        }
    }

    /// Whether the person has to act: an approval or a question. Background work does not.
    pub(super) fn needs_you(self) -> bool {
        matches!(self, Self::AwaitingInput | Self::Approval)
    }

    /// Fallback order for services that omit the projected priority.
    pub(super) fn priority(self) -> u8 {
        match self {
            Self::Approval | Self::AwaitingInput => 9,
            Self::Failed => 8,
            Self::OnHold => 7,
            Self::Working => 6,
            Self::Waiting => 5,
            Self::Background(_) => 4,
            Self::Running | Self::Succeeded => 3,
            Self::Completed => 2,
            Self::Lost => 1,
            Self::Idle | Self::Exited | Self::Stale => 0,
        }
    }

    /// Worth showing on a workspace: something works, waits for the person or went wrong.
    pub(super) fn is_prominent(self) -> bool {
        matches!(
            self,
            Self::Working | Self::OnHold | Self::Failed | Self::AwaitingInput | Self::Approval
        )
    }
}

/// Core's display state. Its absence on a reply with projection fields means the row has
/// no mark. An older service may omit those fields and still supply legacy status details.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct StateMark {
    pub status: Status,
    pub word: String,
    priority: Option<u8>,
}

impl StateMark {
    pub(super) fn parse(value: &Value) -> Option<Self> {
        let status = Status::parse(value["state_id"].as_str()?)?;
        // Core can project sixteen 32-character dependency names with separators.
        let word = super::panels::plain(value["state_word"].as_str()?, 600);
        let priority = value["state_priority"]
            .as_u64()
            .and_then(|priority| u8::try_from(priority).ok());
        Some(Self {
            status,
            word,
            priority,
        })
    }

    pub(super) fn rank(&self) -> (bool, u8) {
        self.priority
            .map_or((false, self.status.priority()), |priority| (true, priority))
    }
}

/// How much a pane's border and header say about its state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PaneSignals {
    /// Only the status in the header.
    Classic,
    /// Also an edge on a pane that needs you or failed, and a 1 pt top line while it works on an
    /// unfocused pane. Nothing moves.
    #[default]
    Quiet,
    /// Quiet plus a halo around a pane that needs you or failed, a pulse on the one that needs
    /// you and a light moving along a working pane's top line. Motion runs only while the
    /// window is visible and motion is allowed, and for a bounded number of panes.
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum HeaderDensity {
    #[default]
    Minimal,
    Compact,
    Detailed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Metrics {
    pub text_size: f32,
    pub pane_padding: f32,
    pub pane_gap: f32,
    /// Points kept between the pane grid and the window's left and right edges (macOS only).
    pub window_inset: f32,
    pub border: f32,
    pub radius: f32,
    pub pane_radius: f32,
}

impl Metrics {
    pub(super) fn sidebar_title_size(self) -> f32 {
        self.text_size + 2.0
    }

    /// Text that informs (details, subtitles, captions): the interface size, never below the
    /// type scale's floor.
    pub(super) fn info_size(self) -> f32 {
        self.text_size.max(super::tokens::INFO_MIN)
    }

    /// A name (row title, tab, header): one point above the interface size, never below 13.
    pub(super) fn name_size(self) -> f32 {
        (self.text_size + 1.0).max(super::tokens::NAME_SIZE)
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            text_size: 12.0,
            pane_padding: 18.0,
            pane_gap: 10.0,
            window_inset: 5.0,
            border: 1.0,
            radius: 5.0,
            pane_radius: 14.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    System,
    Light,
    Dark,
}

/// Native window chrome requested by Appearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NativeAppearance {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Appearance {
    mode: Mode,
    sand: bool,
    aurora: bool,
    accent: Option<UiColor>,
    workspaces: [UiColor; 4],
    /// A status colour the person set; `None` keeps the finish's default (`STATUS_LIGHT`/`STATUS_DARK`).
    statuses: [Option<UiColor>; 5],
    pub metrics: Metrics,
    pub header: HeaderDensity,
    /// Rows a pane header uses (`ui.pane_header_lines`, 1 to 3).
    pub header_lines: u8,
    pub show_header: bool,
    pub show_cwd: bool,
    pub show_process: bool,
    pub show_process_icon: bool,
    /// A shell at its prompt takes the tile of its folder's project.
    pub process_icons_context: bool,
    pub show_status: bool,
    pub signals: PaneSignals,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            mode: Mode::System,
            sand: false,
            aurora: false,
            accent: None,
            workspaces: [0x3662e3, 0x439288, 0xca3a31, 0x883ae1].map(color),
            statuses: [None; 5],
            metrics: Metrics::default(),
            header: HeaderDensity::Minimal,
            header_lines: 1,
            show_header: true,
            show_cwd: true,
            show_process: true,
            show_process_icon: true,
            process_icons_context: true,
            show_status: true,
            signals: PaneSignals::Quiet,
        }
    }
}

impl Appearance {
    pub(super) fn from_settings(settings: &Value) -> Self {
        let lookup = |key: &str| {
            settings
                .as_array()?
                .iter()
                .find(|entry| entry["key"] == key)
                .map(|entry| &entry["value"])
        };
        let text = |key| lookup(key).and_then(Value::as_str);
        let number = |key, default| {
            lookup(key)
                .and_then(Value::as_f64)
                .map_or(default, |n| n as f32)
        };
        let enabled = |key, default| lookup(key).and_then(Value::as_bool).unwrap_or(default);
        let defaults = Self::default();
        let workspaces = text("ui.workspace_colors")
            .and_then(|value| {
                let mut entries = value.split(',');
                let swatches = [
                    hex_color(entries.next()?)?,
                    hex_color(entries.next()?)?,
                    hex_color(entries.next()?)?,
                    hex_color(entries.next()?)?,
                ];
                entries.next().is_none().then_some(swatches)
            })
            .unwrap_or(defaults.workspaces);
        let statuses = [
            "ui.status_working",
            "ui.status_waiting",
            "ui.status_running",
            "ui.status_failed",
            "ui.status_idle",
        ];
        Self {
            mode: match text("ui.appearance") {
                Some("light") => Mode::Light,
                Some("dark") => Mode::Dark,
                _ => Mode::System,
            },
            sand: text("ui.light_palette") == Some("sand"),
            aurora: text("ui.dark_palette") == Some("aurora"),
            accent: text("ui.accent").and_then(hex_color),
            workspaces,
            // Only a colour the person set counts: the core's own defaults stand in for "unset",
            // so each finish keeps its readable default (`STATUS_LIGHT` / `STATUS_DARK`).
            statuses: std::array::from_fn(|i| {
                let entry = settings
                    .as_array()?
                    .iter()
                    .find(|entry| entry["key"] == statuses[i])?;
                (entry["source"] != "default")
                    .then(|| entry["value"].as_str().and_then(hex_color))
                    .flatten()
            }),
            metrics: Metrics {
                text_size: number("ui.text_size", defaults.metrics.text_size),
                pane_padding: number("ui.pane_padding", defaults.metrics.pane_padding),
                pane_gap: number("ui.pane_gap", defaults.metrics.pane_gap),
                window_inset: number("ui.window_inset", defaults.metrics.window_inset),
                border: number("ui.border_width", defaults.metrics.border),
                radius: number("ui.corner_radius", defaults.metrics.radius),
                pane_radius: number("ui.pane_radius", defaults.metrics.pane_radius),
            },
            header: match text("ui.pane_header") {
                Some("compact") => HeaderDensity::Compact,
                Some("detailed") => HeaderDensity::Detailed,
                _ => HeaderDensity::Minimal,
            },
            header_lines: number("ui.pane_header_lines", 1.0).clamp(1.0, 3.0) as u8,
            show_header: enabled("ui.show_pane_header", defaults.show_header),
            show_cwd: enabled("ui.show_pane_cwd", defaults.show_cwd),
            show_process: enabled("ui.show_process", defaults.show_process),
            show_process_icon: enabled("ui.show_process_icon", defaults.show_process_icon),
            process_icons_context: enabled(
                "ui.process_icons_context",
                defaults.process_icons_context,
            ),
            show_status: enabled("ui.show_pane_status", defaults.show_status),
            signals: match text("ui.pane_signals") {
                Some("classic") => PaneSignals::Classic,
                Some("full") => PaneSignals::Full,
                _ => PaneSignals::Quiet,
            },
        }
    }

    /// System follows the operating system. Light and Dark pin the app.
    pub(super) fn follows_system(self) -> bool {
        self.mode == Mode::System
    }

    /// Native window chrome for this setting. System asks the platform to follow
    /// the operating system; Light and Dark pin that side.
    pub(super) fn native_appearance(self) -> NativeAppearance {
        match self.mode {
            Mode::System => NativeAppearance::System,
            Mode::Light => NativeAppearance::Light,
            Mode::Dark => NativeAppearance::Dark,
        }
    }

    /// macOS can clear a native pin with `None`. Other platforms must not: X11
    /// writes Dark for that value.
    pub(super) fn system_resets_native_theme() -> bool {
        cfg!(target_os = "macos")
    }

    /// Whether chrome and the terminal should be dark: the pin, or the operating system.
    pub(super) fn resolved_dark(self, os_dark: bool) -> bool {
        match self.mode {
            Mode::System => os_dark,
            Mode::Light => false,
            Mode::Dark => true,
        }
    }

    pub(super) fn colors(self, os_dark: bool, _high_contrast: bool) -> ChromeColors {
        let dark = self.resolved_dark(os_dark);
        let palette = match (dark, self.sand, self.aurora) {
            (false, false, _) => LIGHT,
            (false, true, _) => SAND,
            (true, _, false) => GRAPHITE,
            (true, _, true) => AURORA,
        };
        let accent = self.accent.unwrap_or(palette.accent);
        let defaults = if dark { STATUS_DARK } else { STATUS_LIGHT };
        let statuses: [UiColor; 5] =
            std::array::from_fn(|i| self.statuses[i].unwrap_or_else(|| color(defaults[i])));
        // A chip's label ink: the default per finish, or the person's own colour (which
        // `ChromeColors::status_ink` then nudges until it reads).
        let status_inks: [UiColor; 5] = std::array::from_fn(|i| {
            self.statuses[i].unwrap_or_else(|| {
                color(if dark {
                    STATUS_DARK[i]
                } else {
                    STATUS_INK_LIGHT[i]
                })
            })
        });
        ChromeColors {
            dark,
            canvas: palette.canvas,
            bar: palette.bar,
            surface: palette.surface,
            border: palette.border,
            text: palette.text,
            muted: palette.muted,
            sidebar: palette.sidebar,
            sidebar_text: palette.sidebar_text,
            sidebar_muted: palette.sidebar_muted,
            accent,
            // A margin over 4.5 so a surface a shade darker (the dialog's choice card) still reads.
            danger: super::tokens::readable(
                statuses[3],
                &[
                    palette.canvas,
                    palette.sidebar,
                    palette.surface,
                    super::tokens::popover_fill(dark),
                    super::tokens::composite(
                        super::tokens::field(dark),
                        super::tokens::popover_fill(dark),
                    ),
                ],
                4.6,
            ),
            danger_fill: self.statuses[3].unwrap_or_else(|| color(DANGER_FILL)),
            pane_header: palette.pane_header,
            workspaces: self.workspaces,
            statuses,
            status_inks,
            metrics: self.metrics,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ChromeColors {
    pub dark: bool,
    pub canvas: UiColor,
    pub bar: UiColor,
    pub surface: UiColor,
    pub border: UiColor,
    pub text: UiColor,
    pub muted: UiColor,
    pub sidebar: UiColor,
    pub sidebar_text: UiColor,
    pub sidebar_muted: UiColor,
    pub accent: UiColor,
    /// The danger ink: red text and marks on the finish's surfaces.
    pub danger: UiColor,
    /// The destructive fill behind white text.
    pub danger_fill: UiColor,
    pub pane_header: UiColor,
    workspaces: [UiColor; 4],
    statuses: [UiColor; 5],
    status_inks: [UiColor; 5],
    pub metrics: Metrics,
}

impl ChromeColors {
    /// These colours for content drawn on a card of fill `body`: when the card is darker or
    /// lighter than the finish, the ink, edge and surfaces come from the matching finish, so the
    /// text and icons on it always read.
    pub(super) fn on_card(self, body: UiColor) -> Self {
        let dark = super::tokens::is_dark(body);
        if dark == self.dark {
            return self;
        }
        let palette = if dark { &GRAPHITE } else { &LIGHT };
        Self {
            dark,
            canvas: body,
            surface: body,
            border: palette.border,
            text: palette.text,
            muted: palette.muted,
            pane_header: body,
            ..self
        }
    }

    pub(super) fn workspace_color(self, index: usize) -> UiColor {
        self.workspaces[index % self.workspaces.len()]
    }

    /// The pane card edge colour. A pane that needs you or failed shows that state (unless
    /// signals are Classic); every other edge is the plain border. Every edge is drawn at the
    /// same single border width, so the header and the body read as one hairline. Focus is the
    /// accent ring drawn around the card, outside this edge, so it never hides a state.
    pub(super) fn pane_edge(self, status: Option<Status>, signals: PaneSignals) -> UiColor {
        match status {
            Some(status) if status.needs_you() && signals != PaneSignals::Classic => {
                self.status_color(Status::AwaitingInput)
            }
            Some(Status::Failed) if signals != PaneSignals::Classic => {
                self.status_color(Status::Failed)
            }
            _ => self.border,
        }
    }

    /// The ink of a status chip's word: readable (4.5:1) on the chip's tint over every chrome
    /// surface. The dot, ring and edge keep the brighter [`Self::status_color`].
    pub(super) fn status_ink(self, status: Status) -> UiColor {
        let base = self.status_color(status);
        let ink = self.status_inks[Self::status_index(status)];
        let tints: Vec<UiColor> = [
            self.canvas,
            self.sidebar,
            self.surface,
            self.pane_header,
            self.bar,
        ]
        .iter()
        .map(|surface| chip_tint_over(*surface, base, self.dark))
        .collect();
        super::tokens::readable(ink, &tints, 4.5)
    }

    fn status_index(status: Status) -> usize {
        match status {
            Status::Working => 0,
            Status::AwaitingInput | Status::Approval => 1,
            Status::Running | Status::Succeeded | Status::Completed => 2,
            Status::Failed => 3,
            Status::OnHold => 4,
            Status::Waiting
            | Status::Idle
            | Status::Background(_)
            | Status::Exited
            | Status::Lost
            | Status::Stale => 4,
        }
    }

    pub(super) fn status_color(self, status: Status) -> UiColor {
        if let Status::Background(_) = status {
            return self.background_mark();
        }
        self.statuses[Self::status_index(status)]
    }

    /// The colour of the background-work ring and dots: the idle colour, darkened or lightened
    /// toward the theme's muted text colour until it reaches 3:1 (non-text graphics) against the
    /// chrome surfaces it is drawn on. A theme whose idle colour already does keeps it.
    pub(super) fn background_mark(self) -> UiColor {
        let idle = self.statuses[4];
        let surfaces = [self.pane_header, self.sidebar, self.surface, self.bar];
        (0..=20u16)
            .map(|step| tint(idle, self.muted, step * 5))
            .find(|c| surfaces.iter().all(|s| contrast(*c, *s) >= 3.0))
            .unwrap_or(self.muted)
    }
}

/// The five colours a palette tile shows: canvas, sidebar, surface, text and accent. `None` for a
/// name that is not a window palette.
pub(super) fn palette_sample(name: &str) -> Option<[UiColor; 5]> {
    let p = match name {
        "light" => &LIGHT,
        "sand" => &SAND,
        "graphite" => &GRAPHITE,
        "aurora" => &AURORA,
        _ => return None,
    };
    Some([p.canvas, p.sidebar, p.surface, p.text, p.accent])
}

struct Palette {
    canvas: UiColor,
    bar: UiColor,
    surface: UiColor,
    border: UiColor,
    text: UiColor,
    muted: UiColor,
    sidebar: UiColor,
    sidebar_text: UiColor,
    sidebar_muted: UiColor,
    accent: UiColor,
    pane_header: UiColor,
}

/// The status colours (working, needs you, running, failed, idle) for dots, rings, edges and
/// chip tints on the light finishes, and the brighter set that reads on the dark ones. One
/// source for every surface; a colour the person sets wins on both finishes.
const STATUS_LIGHT: [u32; 5] = [0x3662e3, 0xe08a1e, 0x2fa14a, 0xd9453b, 0x97a2b6];
const STATUS_DARK: [u32; 5] = [0x82a6ff, 0xffb246, 0x5fd07a, 0xff857a, 0xa8b1c4];
/// Chip label inks on the light finishes: darker than the dot so the word reads at 4.5:1 on its
/// tint. The dark finishes use [`STATUS_DARK`] itself.
const STATUS_INK_LIGHT: [u32; 5] = [0x2a4fc4, 0x85500a, 0x1d6b2f, 0xa82019, 0x566073];
/// The destructive fill behind white text (both finishes).
const DANGER_FILL: u32 = 0xc8392f;

/// The status chip's tint over `surface`: the status colour at 16 % (dark) or 14 % (light).
pub(super) fn chip_tint_over(surface: UiColor, base: UiColor, dark: bool) -> UiColor {
    let a = if dark { 40 } else { 36 };
    tint(surface, base, a * 100 / 255 + 1)
}

/// Porcelain: the default light finish (design system §2).
const LIGHT: Palette = Palette {
    canvas: color(0xf1f1f4),
    bar: color(0xf1f1f4),
    surface: color(0xffffff),
    border: color(0xe3e3e8),
    text: color(0x1c1c1f),
    muted: color(0x5e5e66),
    sidebar: color(0xf1f1f4),
    sidebar_text: color(0x1c1c1f),
    sidebar_muted: color(0x5e5e66),
    accent: color(0x2f6bff),
    pane_header: color(0xffffff),
};

/// Graphite: the default dark finish (design system §2).
const GRAPHITE: Palette = Palette {
    canvas: color(0x17181b),
    bar: color(0x17181b),
    surface: color(0x1d1e22),
    border: color(0x2c2d32),
    text: color(0xececf0),
    muted: color(0xa8a9b1),
    sidebar: color(0x17181b),
    sidebar_text: color(0xececf0),
    sidebar_muted: color(0xa8a9b1),
    accent: color(0x4b82ff),
    pane_header: color(0x1d1e22),
};

const SAND: Palette = Palette {
    canvas: color(0xefeae1),
    bar: color(0xefeae1),
    surface: color(0xfffcf6),
    border: color(0xe5e1da),
    text: color(0x4f463c),
    muted: color(0x716454),
    sidebar: color(0xefeae1),
    sidebar_text: color(0x4f463c),
    sidebar_muted: color(0x716454),
    accent: color(0xa85923),
    pane_header: color(0xfffcf6),
};

const AURORA: Palette = Palette {
    canvas: color(0x1e2b3a),
    bar: color(0x1e2b3a),
    surface: color(0x131c27),
    border: color(0x313a45),
    text: color(0xd9e4ee),
    muted: color(0xa4b5c7),
    sidebar: color(0x1e2b3a),
    sidebar_text: color(0xd9e4ee),
    sidebar_muted: color(0xa4b5c7),
    accent: color(0x68d1bf),
    pane_header: color(0x192535),
};

const fn color(hex: u32) -> UiColor {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255]
}

pub(super) fn hex_color(value: &str) -> Option<UiColor> {
    let hex = value.trim().strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(())?;
    u32::from_str_radix(hex, 16).ok().map(color)
}

fn luminance(c: UiColor) -> f32 {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// WCAG contrast ratio of two colours.
pub(super) fn contrast(a: UiColor, b: UiColor) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn tint(base: UiColor, accent: UiColor, amount: u16) -> UiColor {
    std::array::from_fn(|i| {
        ((u16::from(base[i]) * (100 - amount) + u16::from(accent[i]) * amount) / 100) as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shared_state_ids_parse_and_rank_on_hold_between_failure_and_done() {
        assert_eq!(Status::AwaitingInput.word(), "Needs you");
        assert_eq!(Status::parse("waiting").map(Status::word), Some("Waiting"));
        assert_eq!(Status::parse("on_hold").map(Status::word), Some("On hold"));
        let ranks = [Status::Failed, Status::OnHold, Status::Completed].map(Status::priority);
        assert!(ranks[0] > ranks[1]);
        assert!(ranks[1] > ranks[2]);
    }

    #[test]
    fn canonical_states_keep_the_core_order_in_term_aggregates() {
        let statuses = [
            Status::AwaitingInput,
            Status::Failed,
            Status::OnHold,
            Status::Working,
            Status::Waiting,
            Status::Completed,
            Status::Lost,
        ];
        for earlier in 0..statuses.len() {
            for later in (earlier + 1)..statuses.len() {
                assert!(statuses[earlier].priority() > statuses[later].priority());
            }
        }
    }

    #[test]
    fn pane_edges_show_urgent_state_and_leave_focus_to_the_ring() {
        let colors = Appearance::default().colors(true, false);
        let quiet = PaneSignals::Quiet;
        assert_eq!(colors.pane_edge(None, quiet), colors.border);
        // A pane that needs you or failed shows that state.
        let amber = colors.status_color(Status::AwaitingInput);
        assert_eq!(colors.pane_edge(Some(Status::Approval), quiet), amber);
        assert_eq!(colors.pane_edge(Some(Status::AwaitingInput), quiet), amber);
        assert_eq!(
            colors.pane_edge(Some(Status::Failed), quiet),
            colors.status_color(Status::Failed)
        );
        // Working, done and idle never recolour the edge.
        for status in [
            Status::Working,
            Status::Running,
            Status::Succeeded,
            Status::Idle,
        ] {
            assert_eq!(colors.pane_edge(Some(status), quiet), colors.border);
        }
        // Full shows the same edges as Quiet.
        let full = PaneSignals::Full;
        assert_eq!(
            colors.pane_edge(Some(Status::Failed), full),
            colors.status_color(Status::Failed)
        );
        assert_eq!(colors.pane_edge(Some(Status::Approval), full), amber);
        assert_eq!(colors.pane_edge(Some(Status::Working), full), colors.border);
        // Classic keeps every edge neutral.
        let classic = PaneSignals::Classic;
        assert_eq!(
            colors.pane_edge(Some(Status::Failed), classic),
            colors.border
        );
    }

    #[test]
    fn pane_header_lines_default_to_one_and_are_clamped() {
        assert_eq!(Appearance::from_settings(&json!({})).header_lines, 1);
        for (value, want) in [(json!(2), 2), (json!(3), 3), (json!(7), 3), (json!(0), 1)] {
            let s = json!([{"key": "ui.pane_header_lines", "value": value}]);
            assert_eq!(Appearance::from_settings(&s).header_lines, want, "{value}");
        }
    }

    #[test]
    fn pane_signals_default_to_quiet_and_classic_is_selectable() {
        assert_eq!(
            Appearance::from_settings(&json!({})).signals,
            PaneSignals::Quiet
        );
        let classic = json!([{"key": "ui.pane_signals", "value": "classic"}]);
        assert_eq!(
            Appearance::from_settings(&classic).signals,
            PaneSignals::Classic
        );
        let junk = json!([{"key": "ui.pane_signals", "value": "loud"}]);
        assert_eq!(Appearance::from_settings(&junk).signals, PaneSignals::Quiet);
        let full = json!([{"key": "ui.pane_signals", "value": "full"}]);
        assert_eq!(Appearance::from_settings(&full).signals, PaneSignals::Full);
    }

    #[test]
    fn appearance_follows_the_system_and_explicit_presets_and_accents_take_precedence() {
        let defaults = Appearance::default();
        assert!(defaults.follows_system());
        assert_eq!(defaults.native_appearance(), NativeAppearance::System);
        assert_eq!(
            Appearance::system_resets_native_theme(),
            cfg!(target_os = "macos")
        );
        assert!(defaults.resolved_dark(true));
        assert!(!defaults.resolved_dark(false));
        assert_eq!(defaults.colors(false, false).sidebar, color(0xf1f1f4));
        assert_eq!(defaults.colors(true, false).surface, color(0x1d1e22));
        let configured = Appearance::from_settings(&json!([
            {"key": "ui.appearance", "value": "light"},
            {"key": "ui.light_palette", "value": "sand"},
            {"key": "ui.accent", "value": "#ab1234"},
            {"key": "ui.workspace_colors", "value": "#112233,#223344,#334455,#445566"},
            {"key": "ui.status_failed", "value": "#cc0000"},
        ]));
        assert!(!configured.follows_system());
        assert_eq!(configured.native_appearance(), NativeAppearance::Light);
        assert!(!configured.resolved_dark(true));
        let dark = Appearance::from_settings(&json!([{"key": "ui.appearance", "value": "dark"}]));
        assert_eq!(dark.native_appearance(), NativeAppearance::Dark);
        assert!(dark.resolved_dark(false));
        let colors = configured.colors(true, false);
        assert!(!colors.dark);
        assert_eq!(colors.surface, color(0xfffcf6));
        assert_eq!(colors.accent, color(0xab1234));
        assert_eq!(colors.sidebar_text, SAND.sidebar_text);
        assert_eq!(colors.sidebar_muted, SAND.sidebar_muted);
        assert_eq!(colors.workspace_color(5), color(0x223344));
        assert_eq!(colors.status_color(Status::Failed), color(0xcc0000));
    }

    #[test]
    fn the_background_mark_keeps_three_to_one_contrast_on_every_surface_in_every_theme() {
        for (os_dark, sand, aurora) in [
            (false, false, false),
            (false, true, false),
            (true, false, false),
            (true, false, true),
        ] {
            let appearance = Appearance {
                sand,
                aurora,
                ..Appearance::default()
            };
            let colors = appearance.colors(os_dark, false);
            let mark = colors.status_color(Status::Background(None));
            for surface in [
                colors.pane_header,
                colors.sidebar,
                colors.surface,
                colors.bar,
            ] {
                assert!(
                    contrast(mark, surface) >= 3.0,
                    "{os_dark} {sand} {aurora}: {:.2}",
                    contrast(mark, surface)
                );
            }
        }
        // A theme whose idle grey is already readable keeps it untouched.
        let dark = Appearance::default().colors(true, false);
        assert_eq!(
            dark.status_color(Status::Background(None)),
            dark.status_color(Status::Idle)
        );
        // The light idle grey is too faint as a thin mark, so the background mark is darker.
        let light = Appearance {
            mode: Mode::Light,
            ..Appearance::default()
        }
        .colors(false, false);
        assert_ne!(
            light.status_color(Status::Background(None)),
            light.status_color(Status::Idle)
        );
    }
}

#[cfg(test)]
#[path = "contrast_tests.rs"]
mod contrast_tests;
