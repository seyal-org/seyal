//! Screen, cell and key types shared by the service and clients (re-exported as
//! `seyal_core::engine::api`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;
pub const STRIKE: u8 = 8;
/// A cell whose glyph covers this column and the next.
pub const WIDE: u8 = 16;
pub const SELECTED: u8 = 32;
/// A cell that is part of an OSC 8 hyperlink; `Engine::hyperlink_at` has the address.
pub const HYPERLINK: u8 = 64;
/// Faint (SGR 2): the foreground is drawn at reduced strength.
/// Bit 128 is the last free bit of the `u8` flags; a further attribute needs a wider field.
pub const FAINT: u8 = 128;

/// One grid cell with colours already resolved (inverse and palette applied).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    /// Grapheme cluster; empty for a blank cell or a wide-glyph spacer.
    pub text: String,
    pub fg: Rgb,
    pub bg: Rgb,
    pub flags: u8,
}

pub type Row = Vec<Cell>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub x: u16,
    pub y: u16,
}

/// The shape of the cursor: set in the config, or by a program (DECSCUSR).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CursorStyle {
    #[default]
    Block,
    Bar,
    Underline,
    /// An outline; the engine never picks it, a window shows it for panes without focus.
    Hollow,
}

/// An inline image (kitty graphics protocol) shown over the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImagePlacement {
    /// The program's id for the image, for asking the engine for its pixels.
    pub id: u32,
    /// Changes whenever the image's pixels may have; unique across all images.
    pub generation: u64,
    /// Top-left cell in the viewport; negative once scrolled partly out.
    pub col: i32,
    pub row: i32,
    /// Pixel offset inside that cell.
    pub x_offset: u32,
    pub y_offset: u32,
    /// Size on screen, in pixels.
    pub width: u32,
    pub height: u32,
    /// Cells covered.
    pub cols: u32,
    pub rows: u32,
    /// The part of the image shown, in image pixels: x, y, width, height.
    pub source: [u32; 4],
    /// Below zero the image sits under the text.
    pub z: i32,
}

/// The pixels of an inline image, as RGBA.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Where the viewport sits in the scrollback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrollState {
    /// Lines kept above the live screen.
    pub history: u64,
    /// Lines the viewport is scrolled up from the live screen.
    pub offset: u64,
}

/// Where a shell said a prompt starts (OSC 133), in viewport rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptMark {
    pub row: u16,
    /// Exit status of the command typed at this prompt, once it has finished.
    pub exit: Option<i32>,
}

/// What the viewport currently shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    pub cols: u16,
    pub rows: Vec<Row>,
    /// Per row: it continues on the next row because the line was too long (soft wrap).
    pub wrapped: Vec<bool>,
    pub cursor: Option<Cursor>,
    /// The cursor's shape and whether it blinks, as the program last asked for.
    pub cursor_style: CursorStyle,
    pub cursor_blink: bool,
    /// Inline images in view, lowest layer first.
    pub images: Vec<ImagePlacement>,
    pub scroll: ScrollState,
    pub background: Rgb,
    /// The default text colour, which a program or the shell's theme may have set.
    pub foreground: Rgb,
    /// The program wants mouse events instead of the user selecting text.
    pub mouse: bool,
    /// A full-screen program is showing, not the shell's own scrolling screen.
    pub alt_screen: bool,
    pub title: String,
    /// Prompts in view, if the shell reports them.
    pub marks: Vec<PromptMark>,
    /// Where the command line being typed starts (the shell marked the end of its prompt), if
    /// that is in view.
    pub input_start: Option<Cursor>,
    /// The shell's directory on this machine (OSC 7), if it reports one.
    pub cwd: Option<String>,
    /// Exit status of the last command that finished, if the shell reports it.
    pub last_exit: Option<i32>,
    /// Commands the shell reported finished (OSC 133;D) since the session started; a counter, so
    /// callers can tell "a new command ended" even when the exit status repeats.
    pub commands_finished: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scroll {
    /// Negative is up, towards older output.
    Lines(i32),
    /// Negative is up.
    Pages(i32),
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Key {
    /// A key that types a character; the value is the unshifted character.
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// F1 to F12.
    Function(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyPress {
    pub key: Key,
    pub mods: Mods,
    /// Text the platform says the key produced, if any.
    pub text: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectUnit {
    Cell,
    Word,
    Line,
}

/// Mouse selection, in viewport cells. The selection follows its text as the
/// view scrolls and output arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Select {
    /// Drops any selection and anchors a new one. `Word` and `Line` select
    /// immediately.
    Start {
        x: u16,
        y: u16,
        unit: SelectUnit,
    },
    /// Selects from the anchor to here.
    Extend {
        x: u16,
        y: u16,
    },
    Clear,
}

/// Where a search found its text. `line` counts from the oldest line kept;
/// `start` and `len` count characters of that line as `Engine::search` reads it:
/// each cell's text, a blank cell as one space, a wide glyph's spacer as nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Match {
    pub line: u64,
    pub start: u32,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

/// A mouse event in viewport cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MouseEvent {
    pub action: MouseAction,
    /// `None` for motion with no button held.
    pub button: Option<MouseButton>,
    pub x: u16,
    pub y: u16,
    pub mods: Mods,
}

/// Vertical wheel input. Negative lines move up, and the pointer uses viewport cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WheelEvent {
    pub lines: i32,
    #[serde(default)]
    pub x: u16,
    #[serde(default)]
    pub y: u16,
    #[serde(default)]
    pub mods: Mods,
}

/// The terminal's default colours, before any overrides from the application running in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theme {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    /// For Seyal's own highlights, such as the focused pane's border.
    pub accent: Rgb,
    pub ansi: [Rgb; 16],
    #[serde(default, skip_serializing_if = "ExtendedPalette::is_default")]
    pub palette: ExtendedPalette,
}

/// Optional 256-colour overrides. Older themes leave the extended palette at its defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtendedPalette {
    /// Explicit overrides of palette indices 16 through 255.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub indexed: BTreeMap<u8, Rgb>,
    /// Generate unset extended colours from the theme's ANSI and default colours.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generate: bool,
    /// Interpolate from the background to the foreground in light as well as dark themes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub harmonious: bool,
}

impl ExtendedPalette {
    fn is_default(&self) -> bool {
        !self.generate && !self.harmonious && self.indexed.is_empty()
    }
}

impl Theme {
    /// The built-in dark terminal colours.
    pub fn seyal_dark() -> Theme {
        let c = |hex: u32| Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
        Theme {
            foreground: c(0xdee4ee),
            background: c(0x1d1e22),
            cursor: c(0xc9c4ff),
            accent: c(0x8f86ff),
            ansi: [
                c(0x7d85a9),
                c(0xff7b8e),
                c(0x6fd49a),
                c(0xffb454),
                c(0x7aa2ff),
                c(0xc39bff),
                c(0x45d1c1),
                c(0xc5cae0),
                c(0x969dc2),
                c(0xff9aa9),
                c(0x8ee6b2),
                c(0xffc97a),
                c(0x9bb8ff),
                c(0xd6b8ff),
                c(0x7fe3d6),
                c(0xe6e8f5),
            ],
            palette: ExtendedPalette::default(),
        }
    }
}

impl Theme {
    /// Light, after the mockup's light theme.
    pub fn seyal_light() -> Theme {
        let c = |hex: u32| Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
        Theme {
            foreground: c(0x364153),
            background: c(0xffffff),
            cursor: c(0x4a3df0),
            accent: c(0x4a3df0),
            ansi: [
                c(0x2a2f47),
                c(0xb4233c),
                c(0x0b7f4a),
                c(0xa35a00),
                c(0x2a5bd7),
                c(0x7a3fd1),
                c(0x0b7f74),
                c(0x5b627a),
                c(0x5b627a),
                c(0xd73954),
                c(0x0f8656),
                c(0xab6400),
                c(0x446fdd),
                c(0x8f58d8),
                c(0x128479),
                c(0x707588),
            ],
            palette: ExtendedPalette::default(),
        }
    }
}

impl Theme {
    /// Sand: the warm light finish's terminal colours. The pane card is the finish's surface, the
    /// text its ink and the cursor its accent; the colour palette is the light one.
    pub fn seyal_sand() -> Theme {
        let c = |hex: u32| Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
        Theme {
            foreground: c(0x4f463c),
            background: c(0xfffcf6),
            cursor: c(0xa85923),
            accent: c(0xa85923),
            ..Theme::seyal_light()
        }
    }

    /// Aurora: the blue-green dark finish's terminal colours, on the same footing as Sand.
    pub fn seyal_aurora() -> Theme {
        let c = |hex: u32| Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
        Theme {
            foreground: c(0xd9e4ee),
            background: c(0x131c27),
            cursor: c(0x68d1bf),
            accent: c(0x68d1bf),
            ..Theme::seyal_dark()
        }
    }
}

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

pub trait Engine {
    /// Feeds bytes read from the PTY.
    fn feed(&mut self, bytes: &[u8]);
    /// Bytes the terminal wants written back to the PTY (query replies).
    fn take_replies(&mut self) -> Vec<u8>;
    fn resize(&mut self, cols: u16, rows: u16) -> Result<()>;
    /// Moves the viewport.
    fn scroll(&mut self, scroll: Scroll);
    /// Route wheel input to the viewport or return the program's input bytes.
    fn wheel(&mut self, event: WheelEvent) -> Vec<u8>;
    fn select(&mut self, select: Select) -> Result<()>;
    fn selected_text(&mut self) -> Result<Option<String>>;
    /// The bytes for a mouse event; empty unless the program asked for them.
    fn encode_mouse(&mut self, event: &MouseEvent) -> Result<Vec<u8>>;
    /// Applies a palette, or with `None` goes back to the standard colours so
    /// that the shell's own theme decides.
    fn set_theme(&mut self, theme: Option<&Theme>) -> Result<()>;
    /// On macOS, whether the Option key acts as Alt (an Escape prefix) instead of
    /// typing its special characters.
    fn set_option_as_alt(&mut self, on: bool);
    /// The cursor a program gets until it asks for another (DECSCUSR 0).
    fn set_default_cursor(&mut self, style: CursorStyle, blink: bool) -> Result<()>;
    /// The size of one cell in pixels, which inline images are scaled by.
    fn set_cell_size(&mut self, width: u32, height: u32) -> Result<()>;
    /// The cell size last given to `set_cell_size`, (0, 0) before any.
    fn cell_size(&self) -> (u32, u32);
    /// The pixels of an image a placement names, if the engine still has them.
    fn image(&mut self, id: u32) -> Option<Image>;
    /// Whether the bell rang since the last call.
    fn take_bell(&mut self) -> bool;
    /// Text a program asked to put on the clipboard (OSC 52) since the last call. At most
    /// `MAX_CLIPBOARD_QUEUE` writes of `MAX_CLIPBOARD_BYTES` each are kept; the rest are dropped.
    fn take_clipboard(&mut self) -> Vec<String>;
    /// Whether the program asked for bracketed paste (DEC mode 2004).
    fn bracketed_paste(&mut self) -> bool;
    /// Status payloads (OSC 7501) the program sent since the last call; at most a few are kept.
    fn take_status(&mut self) -> Vec<String>;
    /// The bytes announcing focus, if the program asked for them.
    fn focus_report(&mut self, focused: bool) -> Vec<u8>;
    /// The program is part-way through repainting (synchronized output).
    fn is_repainting(&self) -> bool;
    /// Prepares clipboard text for the PTY.
    fn encode_paste(&mut self, text: &str) -> Result<Vec<u8>>;
    /// Scrolls so the previous (`direction < 0`) or next prompt is at the top;
    /// past the last one, back to the live screen. False if nothing moved.
    fn jump_prompt(&mut self, direction: i32) -> bool;
    /// The directory the shell last reported with OSC 7, if it is on this
    /// machine.
    fn cwd(&self) -> Option<String>;
    fn screen(&mut self) -> Result<Screen>;
    /// Every place `query` occurs in the history and the screen, oldest first,
    /// at most `limit` of them. A match does not continue over a line break.
    fn search(&mut self, query: &str, case_sensitive: bool, limit: usize) -> Result<Vec<Match>>;
    /// Up to `count` lines of the whole history-plus-screen text ending at the last
    /// non-empty line, `back` lines above the bottom, as plain text or with VT styling.
    /// `unwrap` joins soft-wrapped rows. Returns (text, total lines in history and screen).
    fn history_text(
        &mut self,
        back: u64,
        count: usize,
        styled: bool,
        unwrap: bool,
    ) -> Result<(String, u64)>;
    /// The OSC 8 hyperlink under a viewport cell, if any.
    fn hyperlink_at(&mut self, x: u16, y: u16) -> Result<Option<String>>;
    /// Encodes a key press according to the terminal's current modes.
    fn encode_key(&mut self, press: &KeyPress) -> Result<Vec<u8>>;
}

/// Most clipboard writes the engine queues between two polls.
pub const MAX_CLIPBOARD_QUEUE: usize = 8;
/// Largest single clipboard write the engine passes on.
pub const MAX_CLIPBOARD_BYTES: usize = 1 << 20;

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Rgb) -> f64 {
        let f = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
    }

    pub(crate) fn contrast(a: Rgb, b: Rgb) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn every_ansi_colour_is_readable_on_the_default_background() {
        for (name, t) in [
            ("dark", Theme::seyal_dark()),
            ("light", Theme::seyal_light()),
        ] {
            for (i, c) in t.ansi.iter().enumerate() {
                let r = contrast(*c, t.background);
                assert!(r >= 4.5, "{name} ansi {i}: {r:.2}:1 on the background");
            }
            assert!(contrast(t.foreground, t.background) >= 4.5);
        }
    }
}
