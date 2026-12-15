use serde_json::Value;

use super::gpu::UiColor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Working,
    AwaitingInput,
    Approval,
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
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "completed" | "done" => Self::Completed,
            "failed" => Self::Failed,
            "idle" => Self::Idle,
            _ => return None,
        })
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::AwaitingInput => "Awaiting input",
            Self::Approval => "Awaiting approval",
            Self::Running => "Running",
            Self::Succeeded => "Succeeded",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Idle => "Idle",
        }
    }

    pub(super) fn priority(self) -> u8 {
        match self {
            Self::Failed => 4,
            Self::Approval | Self::AwaitingInput => 3,
            Self::Working => 2,
            Self::Running | Self::Succeeded => 1,
            Self::Idle | Self::Completed => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum HeaderDensity {
    Minimal,
    #[default]
    Compact,
    Detailed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Metrics {
    pub text_size: f32,
    pub pane_padding: f32,
    pub pane_gap: f32,
    pub border: f32,
    pub radius: f32,
    pub pane_radius: f32,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            text_size: 12.0,
            pane_padding: 10.0,
            pane_gap: 2.0,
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
    pub show_cwd: bool,
    pub show_process: bool,
    pub show_process_icon: bool,
    pub show_status: bool,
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
            header: HeaderDensity::Compact,
            show_cwd: true,
            show_process: true,
            show_process_icon: false,
            show_status: true,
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
                border: number("ui.border_width", defaults.metrics.border),
                radius: number("ui.corner_radius", defaults.metrics.radius),
                pane_radius: number("ui.pane_radius", defaults.metrics.pane_radius),
            },
            header: match text("ui.pane_header") {
                Some("minimal") => HeaderDensity::Minimal,
                Some("detailed") => HeaderDensity::Detailed,
                _ => HeaderDensity::Compact,
            },
            show_cwd: enabled("ui.show_pane_cwd", defaults.show_cwd),
            show_process: enabled("ui.show_process", defaults.show_process),
            show_process_icon: enabled("ui.show_process_icon", defaults.show_process_icon),
            show_status: enabled("ui.show_pane_status", defaults.show_status),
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
            workspace_header: palette.workspace_header,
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
            focused_header: if self.accent.is_some() {
                tint(palette.pane_header, accent, if dark { 14 } else { 8 })
            } else {
                palette.focused_header
            },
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
    pub workspace_header: UiColor,
    pub sidebar_text: UiColor,
    pub sidebar_muted: UiColor,
    pub selection: UiColor,
    pub workspace_selection: UiColor,
    pub accent: UiColor,
    pub danger: UiColor,
    pub focus: UiColor,
    pub pane_header: UiColor,
    pub focused_header: UiColor,
    workspaces: [UiColor; 4],
    statuses: [UiColor; 5],
    pub metrics: Metrics,
}

impl ChromeColors {
    pub(super) fn workspace_color(self, index: usize) -> UiColor {
        self.workspaces[index % self.workspaces.len()]
    }

    pub(super) fn status_color(self, status: Status) -> UiColor {
        self.statuses[match status {
            Status::Working => 0,
            Status::AwaitingInput | Status::Approval => 1,
            Status::Running | Status::Succeeded => 2,
            Status::Failed => 3,
            Status::Completed | Status::Idle => 4,
        }]
    }
}

struct Palette {
    canvas: UiColor,
    bar: UiColor,
    surface: UiColor,
    border: UiColor,
    text: UiColor,
    muted: UiColor,
    sidebar: UiColor,
    workspace_header: UiColor,
    sidebar_text: UiColor,
    sidebar_muted: UiColor,
    selection: UiColor,
    workspace_selection: UiColor,
    accent: UiColor,
    focus: UiColor,
    pane_header: UiColor,
    focused_header: UiColor,
}

const LIGHT: Palette = Palette {
    canvas: color(0xf2f4f8),
    bar: color(0xeaedf2),
    surface: color(0xffffff),
    border: color(0xd9dfe7),
    text: color(0x364153),
    muted: color(0x677389),
    sidebar: color(0xf2f4f8),
    workspace_header: color(0xf8fafc),
    sidebar_text: color(0x0d0d0d),
    sidebar_muted: color(0x5d5d5d),
    selection: color(0xdee7f8),
    workspace_selection: color(0xe2e9f6),
    accent: color(0x3662e3),
    focus: color(0x6f94e6),
    pane_header: color(0xf5f7fa),
    focused_header: color(0xe9f0fe),
};

const GRAPHITE: Palette = Palette {
    canvas: color(0x242a33),
    bar: color(0x242a33),
    surface: color(0x191c22),
    border: color(0x373a41),
    text: color(0xdee4ee),
    muted: color(0xa8b3c7),
    sidebar: color(0x242a33),
    workspace_header: color(0x242a33),
    sidebar_text: color(0xdee4ee),
    sidebar_muted: color(0xa8b3c7),
    selection: color(0x38455d),
    workspace_selection: color(0x323e50),
    accent: color(0x8aa9f9),
    focus: color(0x8aa9f9),
    pane_header: color(0x191c22),
    focused_header: color(0x263143),
};

const SAND: Palette = Palette {
    canvas: color(0xefeae1),
    bar: color(0xefeae1),
    surface: color(0xfffcf6),
    border: color(0xe5e1da),
    text: color(0x4f463c),
    muted: color(0x716454),
    sidebar: color(0xefeae1),
    workspace_header: color(0xf6f1e8),
    sidebar_text: color(0x4f463c),
    sidebar_muted: color(0x716454),
    selection: color(0xe7dac5),
    workspace_selection: color(0xebe1d1),
    accent: color(0xa85923),
    focus: color(0xa85923),
    pane_header: color(0xfffcf6),
    focused_header: color(0xf4ead9),
};

const AURORA: Palette = Palette {
    canvas: color(0x1e2b3a),
    bar: color(0x1e2b3a),
    surface: color(0x131c27),
    border: color(0x313a45),
    text: color(0xd9e4ee),
    muted: color(0xa4b5c7),
    sidebar: color(0x1e2b3a),
    workspace_header: color(0x1e2b3a),
    sidebar_text: color(0xd9e4ee),
    sidebar_muted: color(0xa4b5c7),
    selection: color(0x2c474c),
    workspace_selection: color(0x294046),
    accent: color(0x68d1bf),
    focus: color(0x68d1bf),
    pane_header: color(0x131c27),
    focused_header: color(0x20363d),
};

const fn color(hex: u32) -> UiColor {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255]
}

fn hex_color(value: &str) -> Option<UiColor> {
    let hex = value.trim().strip_prefix('#')?;
    (hex.len() == 6).then_some(())?;
    u32::from_str_radix(hex, 16).ok().map(color)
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
}
