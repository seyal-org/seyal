//! What a program has asked of its terminal, read back from the engine: the colours it set
//! itself, and how it wants keys, pastes and the mouse sent to it. A live handoff replays them,
//! because the program does not ask again; diagnostics report the colours.

use super::{Mode, Rgb, VtEngine, rgb};

/// The colours in force and the theme's defaults under them (`None`: the engine's own).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Colors {
    pub(crate) background: Option<Rgb>,
    pub(crate) foreground: Option<Rgb>,
    pub(crate) theme_background: Option<Rgb>,
    pub(crate) theme_foreground: Option<Rgb>,
}

impl Colors {
    /// The program chose the background itself (OSC 11).
    pub(crate) fn program_background(&self) -> bool {
        self.background != self.theme_background
    }

    /// The program chose the text colour itself (OSC 10).
    pub(crate) fn program_foreground(&self) -> bool {
        self.foreground != self.theme_foreground
    }
}

/// Modes that change what a program is sent. Of the mouse encodings the engine uses the one set
/// last, and programs that set several end with the SGR form, so that comes after the older ones.
const INPUT_MODES: [Mode; 13] = [
    Mode::DECCKM,
    Mode::KEYPAD_KEYS,
    Mode::X10_MOUSE,
    Mode::NORMAL_MOUSE,
    Mode::BUTTON_MOUSE,
    Mode::ANY_MOUSE,
    Mode::UTF8_MOUSE,
    Mode::URXVT_MOUSE,
    Mode::SGR_MOUSE,
    Mode::SGR_PIXELS_MOUSE,
    Mode::FOCUS_EVENT,
    Mode::BRACKETED_PASTE,
    Mode::COLOR_SCHEME_REPORT,
];

impl VtEngine {
    pub(crate) fn colors(&self) -> Colors {
        Colors {
            background: self.terminal.bg_color().ok().flatten().map(rgb),
            foreground: self.terminal.fg_color().ok().flatten().map(rgb),
            theme_background: self.terminal.default_bg_color().ok().flatten().map(rgb),
            theme_foreground: self.terminal.default_fg_color().ok().flatten().map(rgb),
        }
    }

    /// VT that puts a new terminal showing the same screen into the same input modes and colours.
    pub(crate) fn carried_state(&self) -> String {
        let mut out = String::new();
        // On in a new terminal, so their off state has to be said too.
        for mode in [Mode::ALT_SCROLL, Mode::GRAPHEME_CLUSTER] {
            if matches!(self.terminal.mode(mode), Ok(false)) {
                out.push_str(&format!("\x1b[?{}l", mode.value()));
            }
        }
        for mode in INPUT_MODES {
            if matches!(self.terminal.mode(mode), Ok(true)) {
                out.push_str(&format!("\x1b[?{}h", mode.value()));
            }
        }
        if let Ok(flags) = self.terminal.kitty_keyboard_flags()
            && !flags.is_empty()
        {
            out.push_str(&format!("\x1b[={}u", flags.bits()));
        }
        if self.other_keys.level() != 0 {
            out.push_str(&format!("\x1b[>4;{}m", self.other_keys.level()));
        }
        let colors = self.colors();
        for (code, set, colour) in [
            (10, colors.program_foreground(), colors.foreground),
            (11, colors.program_background(), colors.background),
        ] {
            if let (true, Some(Rgb(r, g, b))) = (set, colour) {
                out.push_str(&format!("\x1b]{code};rgb:{r:02x}/{g:02x}/{b:02x}\x1b\\"));
            }
        }
        out
    }
}
