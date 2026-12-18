use serde_json::Value;

use super::gpu::UiColor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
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
    Idle,
}

impl Status {
    pub(super) fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "working" => Self::Working,
            "awaiting_input" | "blocked" => Self::AwaitingInput,
            "approval" => Self::Approval,
            "background" => Self::Background(None),
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "completed" | "done" => Self::Completed,
            "failed" => Self::Failed,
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

    fn word(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::AwaitingInput => "Needs input",
            Self::Approval => "Awaiting approval",
            Self::Background(_) => "Waiting on background",
            Self::Running => "Running",
            Self::Succeeded => "Succeeded",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Idle => "Idle",
        }
    }

    /// Whether the person has to act: an approval or a question. Background work does not.
    pub(super) fn needs_you(self) -> bool {
        matches!(self, Self::AwaitingInput | Self::Approval)
    }

    pub(super) fn priority(self) -> u8 {
        match self {
            Self::Failed => 4,
            Self::Approval | Self::AwaitingInput => 3,
            Self::Working => 2,
            Self::Running | Self::Succeeded | Self::Background(_) => 1,
            Self::Idle | Self::Completed => 0,
        }
    }
}

/// How much a pane's border and header say about its state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PaneSignals {
    /// Only the status in the header.
    Classic,
    /// Also an edge and header tint for a pane that needs you or failed, and a top line while
    /// it works. Nothing moves.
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
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            text_size: 12.0,
            pane_padding: 10.0,
            pane_gap: 2.0,
            window_inset: 5.0,
            border: 1.0,
            radius: 5.0,
            pane_radius: 0.0,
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Appearance {
    mode: Mode,
    sand: bool,
    aurora: bool,
    accent: Option<UiColor>,
    workspaces: [UiColor; 4],
    statuses: [UiColor; 5],
    pub metrics: Metrics,
    pub header: HeaderDensity,
    pub show_header: bool,
    pub show_cwd: bool,
    pub show_process: bool,
    pub show_process_icon: bool,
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
            statuses: [0x3662e3, 0xcc7c2e, 0x4ca154, 0xca3a31, 0x97a2b6].map(color),
            metrics: Metrics::default(),
            header: HeaderDensity::Minimal,
            show_header: true,
            show_cwd: true,
            show_process: true,
            show_process_icon: false,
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
            statuses: std::array::from_fn(|i| {
                text(statuses[i])
                    .and_then(hex_color)
                    .unwrap_or(defaults.statuses[i])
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
            show_header: enabled("ui.show_pane_header", defaults.show_header),
            show_cwd: enabled("ui.show_pane_cwd", defaults.show_cwd),
            show_process: enabled("ui.show_process", defaults.show_process),
            show_process_icon: enabled("ui.show_process_icon", defaults.show_process_icon),
            show_status: enabled("ui.show_pane_status", defaults.show_status),
            signals: match text("ui.pane_signals") {
                Some("classic") => PaneSignals::Classic,
                Some("full") => PaneSignals::Full,
                _ => PaneSignals::Quiet,
            },
        }
    }

    pub(super) fn header_lines(self) -> usize {
        match self.header {
            HeaderDensity::Minimal => 0,
            HeaderDensity::Compact => {
                usize::from(self.show_cwd || self.show_process || self.show_status)
            }
            HeaderDensity::Detailed => {
                usize::from(self.show_cwd) + usize::from(self.show_process || self.show_status)
            }
        }
    }

    pub(super) fn header_detail_height(self) -> f32 {
        self.metrics.text_size + 3.0
    }

    pub(super) fn colors(self, os_dark: bool, high_contrast: bool) -> ChromeColors {
        let dark = match self.mode {
            Mode::System => os_dark,
            Mode::Light => false,
            Mode::Dark => true,
        };
        let palette = match (dark, self.sand, self.aurora) {
            (false, false, _) => LIGHT,
            (false, true, _) => SAND,
            (true, _, false) => GRAPHITE,
            (true, _, true) => AURORA,
        };
        let accent = self.accent.unwrap_or(palette.accent);
        let selection = if self.accent.is_some() {
            tint(palette.sidebar, accent, if dark { 28 } else { 13 })
        } else {
            palette.selection
        };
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
            selection,
            workspace_selection: if self.accent.is_some() {
                tint(palette.sidebar, accent, if dark { 20 } else { 10 })
            } else {
                palette.workspace_selection
            },
            accent,
            danger: self.statuses[3],
            focus: if high_contrast || self.accent.is_some() {
                accent
            } else {
                palette.focus
            },
            pane_header: palette.pane_header,
            workspaces: self.workspaces,
            statuses: self.statuses,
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
    pub selection: UiColor,
    pub workspace_selection: UiColor,
    pub accent: UiColor,
    pub danger: UiColor,
    pub focus: UiColor,
    pub pane_header: UiColor,
    workspaces: [UiColor; 4],
    statuses: [UiColor; 5],
    pub metrics: Metrics,
}

impl ChromeColors {
    pub(super) fn workspace_color(self, index: usize) -> UiColor {
        self.workspaces[index % self.workspaces.len()]
    }

    /// The pane card edge colour. A pane that needs you or failed shows that state (unless
    /// signals are Classic); otherwise focus is a brighter neutral edge. Every edge is drawn at
    /// the same single border width, so the header and the body read as one hairline; a focused
    /// pane that shows a state keeps focus visible with [`Self::focus_line`]. Workspace colour
    /// lives on tabs and the sidebar.
    pub(super) fn pane_edge(
        self,
        status: Option<Status>,
        focused: bool,
        signals: PaneSignals,
    ) -> UiColor {
        match status {
            Some(status) if status.needs_you() && signals != PaneSignals::Classic => {
                self.status_color(Status::AwaitingInput)
            }
            Some(Status::Failed) if signals != PaneSignals::Classic => {
                self.status_color(Status::Failed)
            }
            _ if focused => self.text,
            _ => self.border,
        }
    }

    /// The neutral line just inside the edge of a focused pane whose edge already shows a state,
    /// at the same single width, so focus never depends on colour or weight.
    pub(super) fn focus_line(
        self,
        status: Option<Status>,
        focused: bool,
        signals: PaneSignals,
    ) -> Option<UiColor> {
        (focused && self.pane_edge(status, false, signals) != self.border).then_some(self.text)
    }

    /// The pane header fill: tinted toward the state colour for a pane that needs you or failed.
    pub(super) fn pane_header_fill(self, status: Option<Status>, signals: PaneSignals) -> UiColor {
        match status {
            Some(status) if status.needs_you() && signals != PaneSignals::Classic => tint(
                self.pane_header,
                self.status_color(Status::AwaitingInput),
                16,
            ),
            Some(Status::Failed) if signals != PaneSignals::Classic => {
                tint(self.pane_header, self.status_color(Status::Failed), 16)
            }
            _ => self.pane_header,
        }
    }

    pub(super) fn workspace_border(self, workspace: UiColor, focused: bool) -> UiColor {
        if focused {
            workspace
        } else {
            tint(self.border, workspace, if self.dark { 39 } else { 26 })
        }
    }

    pub(super) fn status_color(self, status: Status) -> UiColor {
        self.statuses[match status {
            Status::Working => 0,
            Status::AwaitingInput | Status::Approval => 1,
            Status::Running | Status::Succeeded | Status::Completed => 2,
            Status::Failed => 3,
            Status::Idle => 4,
            Status::Background(_) => return self.background_mark(),
        }]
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
    selection: UiColor,
    workspace_selection: UiColor,
    accent: UiColor,
    focus: UiColor,
    pane_header: UiColor,
}

const LIGHT: Palette = Palette {
    canvas: color(0xf2f4f8),
    bar: color(0xeaedf2),
    surface: color(0xffffff),
    border: color(0xd9dfe7),
    text: color(0x293447),
    muted: color(0x515e74),
    sidebar: color(0xf2f4f8),
    sidebar_text: color(0x0d0d0d),
    sidebar_muted: color(0x485367),
    selection: color(0xdee7f8),
    workspace_selection: color(0xe2e9f6),
    accent: color(0x3662e3),
    focus: color(0x6f94e6),
    pane_header: color(0xf5f7fa),
};

const GRAPHITE: Palette = Palette {
    canvas: color(0x242a33),
    bar: color(0x242a33),
    surface: color(0x191c22),
    border: color(0x373a41),
    text: color(0xe7edf6),
    muted: color(0xb7c3d6),
    sidebar: color(0x242a33),
    sidebar_text: color(0xe7edf6),
    sidebar_muted: color(0xb7c3d6),
    selection: color(0x38455d),
    workspace_selection: color(0x323e50),
    accent: color(0x8aa9f9),
    focus: color(0x8aa9f9),
    pane_header: color(0x222730),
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
    selection: color(0xe7dac5),
    workspace_selection: color(0xebe1d1),
    accent: color(0xa85923),
    focus: color(0xa85923),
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
    selection: color(0x2c474c),
    workspace_selection: color(0x294046),
    accent: color(0x68d1bf),
    focus: color(0x68d1bf),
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
fn contrast(a: UiColor, b: UiColor) -> f32 {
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
    fn pane_edges_show_urgent_state_and_a_neutral_focus_that_does_not_depend_on_colour() {
        let colors = Appearance::default().colors(true, false);
        let quiet = PaneSignals::Quiet;
        // Unfocused and quiet: the plain border.
        assert_eq!(colors.pane_edge(None, false, quiet), colors.border);
        // Focus is the text colour: visible without any hue, and never a heavier stroke.
        assert_eq!(colors.pane_edge(None, true, quiet), colors.text);
        // A pane that needs you or failed shows that state, focused or not.
        let amber = colors.status_color(Status::AwaitingInput);
        assert_eq!(
            colors.pane_edge(Some(Status::Approval), false, quiet),
            amber
        );
        assert_eq!(
            colors.pane_edge(Some(Status::AwaitingInput), true, quiet),
            amber
        );
        assert_eq!(
            colors.pane_edge(Some(Status::Failed), false, quiet),
            colors.status_color(Status::Failed)
        );
        // Working, done and idle never recolour the edge.
        for status in [
            Status::Working,
            Status::Running,
            Status::Succeeded,
            Status::Idle,
        ] {
            assert_eq!(colors.pane_edge(Some(status), false, quiet), colors.border);
        }
        // Full shows the same edges as Quiet.
        let full = PaneSignals::Full;
        assert_eq!(
            colors.pane_edge(Some(Status::Failed), false, full),
            colors.status_color(Status::Failed)
        );
        assert_eq!(colors.pane_edge(Some(Status::Approval), true, full), amber);
        assert_eq!(colors.pane_edge(None, true, full), colors.text);
        assert_eq!(
            colors.pane_edge(Some(Status::Working), false, full),
            colors.border
        );
        // A focused pane that shows a state keeps a neutral line inside it; others have none.
        for signals in [quiet, full] {
            assert_eq!(
                colors.focus_line(Some(Status::Failed), true, signals),
                Some(colors.text)
            );
            assert_eq!(
                colors.focus_line(Some(Status::Failed), false, signals),
                None
            );
            assert_eq!(colors.focus_line(None, true, signals), None);
            assert_eq!(
                colors.focus_line(Some(Status::Working), true, signals),
                None
            );
        }
        assert_eq!(
            colors.focus_line(Some(Status::Failed), true, PaneSignals::Classic),
            None
        );
        // Classic keeps every edge neutral.
        let classic = PaneSignals::Classic;
        assert_eq!(
            colors.pane_edge(Some(Status::Failed), false, classic),
            colors.border
        );
        assert_eq!(
            colors.pane_header_fill(Some(Status::Failed), classic),
            colors.pane_header
        );
        assert_ne!(
            colors.pane_header_fill(Some(Status::Failed), quiet),
            colors.pane_header
        );
        assert_eq!(
            colors.pane_header_fill(Some(Status::Working), quiet),
            colors.pane_header
        );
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
        assert_eq!(defaults.colors(false, false).sidebar, color(0xf2f4f8));
        assert_eq!(defaults.colors(true, false).surface, color(0x191c22));
        let configured = Appearance::from_settings(&json!([
            {"key": "ui.appearance", "value": "light"},
            {"key": "ui.light_palette", "value": "sand"},
            {"key": "ui.accent", "value": "#ab1234"},
            {"key": "ui.workspace_colors", "value": "#112233,#223344,#334455,#445566"},
            {"key": "ui.status_failed", "value": "#cc0000"},
        ]));
        let colors = configured.colors(true, false);
        assert!(!colors.dark);
        assert_eq!(colors.surface, color(0xfffcf6));
        assert_eq!(colors.accent, color(0xab1234));
        assert_ne!(colors.selection, SAND.selection);
        assert_ne!(colors.workspace_selection, SAND.workspace_selection);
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
