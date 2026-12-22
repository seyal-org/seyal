//! The engine API on top of libghostty-vt. The only module allowed to name it.

use std::{
    cell::{Cell as Cell_, RefCell},
    rc::Rc,
};

use super::api::{
    BOLD, Cell, Cursor, CursorStyle as ApiCursorStyle, Engine, FAINT, HYPERLINK, ITALIC, Image,
    ImagePlacement, Key, KeyPress, Match, MouseAction, MouseButton, MouseEvent, PromptMark, Result,
    Rgb, SELECTED, STRIKE, Screen, Scroll, ScrollState, Select, SelectUnit, Theme, UNDERLINE, WIDE,
    WheelEvent,
};
use libghostty_vt::{
    RenderState, Terminal, TerminalOptions,
    alloc::{Allocator, Bytes},
    fmt::Format,
    key,
    kitty::graphics::{self, DecodePng, DecodedImage, ImageFormat, Layer, PlacementIterator},
    mouse, paste,
    render::{CellIterator, CursorVisualStyle, RowIterator},
    screen::{CellWide, GridRef, Screen as ActiveScreen, TrackedGridRef},
    selection::{FormatOptions, SelectLineOptions, SelectWordOptions, Selection},
    style::{Palette, PaletteIndex, PaletteMask, RgbColor, Underline},
    terminal::{
        ConformanceLevel, CursorStyle, DeviceAttributeFeature, DeviceAttributes, DeviceType, Mode,
        Point, PointCoordinate, PointSpace, PrimaryDeviceAttributes, ScrollViewport,
        SecondaryDeviceAttributes, SizeReportSize, TertiaryDeviceAttributes,
    },
};

use super::marks;

use marks::{Event, Scanner, ShellPhase};

pub(crate) fn parse_color(value: &str) -> Option<Rgb> {
    let rgb = RgbColor::parse(value).ok()?;
    Some(Rgb(rgb.r, rgb.g, rgb.b))
}

pub(crate) fn parse_palette_entry(value: &str) -> Option<(u8, Rgb)> {
    let (index, rgb) = Palette::parse_palette_entry(value).ok()?;
    Some((index.0, Rgb(rgb.r, rgb.g, rgb.b)))
}

/// Prompts remembered per pane; older ones stop being jump targets.
const MAX_PROMPTS: usize = 1000;

/// A prompt the shell announced.
struct Prompt {
    at: TrackedGridRef,
    /// Where the command line starts (OSC 133;B), once the shell said so.
    input: Option<TrackedGridRef>,
    /// Its command has started running.
    ran: bool,
    exit: Option<i32>,
}

/// History limit for one pane, in bytes (the VT library default).
pub const MAX_SCROLLBACK: usize = 10_000_000;

pub struct VtEngine {
    terminal: Terminal<'static, 'static>,
    render: RenderState<'static>,
    row_iter: RowIterator<'static>,
    cell_iter: CellIterator<'static>,
    encoder: key::Encoder<'static>,
    mouse: mouse::Encoder<'static>,
    replies: Rc<RefCell<Vec<u8>>>,
    bell: Rc<Cell_<bool>>,
    clipboard: Rc<RefCell<Vec<String>>>,
    /// Where the current selection drag began.
    anchor: Option<(TrackedGridRef, SelectUnit, ActiveScreen)>,
    /// Option plus a letter sends Escape and the letter, not what Option types.
    option_as_alt: bool,
    scanner: Scanner,
    /// xterm modifyOtherKeys level the program asked for.
    other_keys: super::keymodes::ModifyOtherKeys,
    prompts: Vec<Prompt>,
    /// What OSC 7 last said: host and path.
    cwd: Option<(String, String)>,
    status: Vec<String>,
    last_exit: Option<i32>,
    commands_finished: u64,
    shell_phase: ShellPhase,
    /// Columns and rows, and the pixels in a cell, which images are sized by.
    grid: (u16, u16),
    cell_px: (u32, u32),
    /// What the engine answers for window size queries (CSI 14/16/18 t); `None` while the pixel
    /// size of a cell is unknown, so a program gets silence rather than a made-up answer.
    size_report: Rc<Cell_<Option<SizeReportSize>>>,
    placements: PlacementIterator<'static>,
}

/// Most image data kept per pane, in bytes.
const IMAGE_STORAGE: u64 = 64 * 1024 * 1024;
/// Largest image sent to the window, in pixels (48 MB as RGBA, under the protocol's message limit).
const IMAGE_PIXELS: u64 = 12 * 1024 * 1024;

/// Reads PNG images sent with the kitty graphics protocol.
struct PngDecoder;

impl DecodePng for PngDecoder {
    fn decode_png<'alloc>(
        &mut self,
        alloc: &'alloc Allocator<'_>,
        data: &[u8],
    ) -> Option<DecodedImage<'alloc>> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().ok()?;
        let info = reader.info();
        if u64::from(info.width) * u64::from(info.height) > IMAGE_PIXELS {
            return None;
        }
        let mut buf = vec![0; reader.output_buffer_size()?];
        let frame = reader.next_frame(&mut buf).ok()?;
        let pixels = &buf[..frame.buffer_size()];
        let rgba: Vec<u8> = match frame.color_type {
            png::ColorType::Rgba => pixels.to_vec(),
            png::ColorType::Rgb => pixels
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            png::ColorType::GrayscaleAlpha => pixels
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            png::ColorType::Grayscale => pixels.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => return None,
        };
        let mut bytes = Bytes::new_with_alloc(alloc, rgba.len()).ok()?;
        bytes.copy_from_slice(&rgba);
        Some(DecodedImage {
            width: frame.width,
            height: frame.height,
            data: bytes,
        })
    }
}

impl VtEngine {
    pub fn new(cols: u16, rows: u16) -> Result<Self> {
        Self::with_scrollback(cols, rows, MAX_SCROLLBACK)
    }

    /// `scrollback` is the most history to keep, in bytes.
    pub fn with_scrollback(cols: u16, rows: u16, scrollback: usize) -> Result<Self> {
        let mut terminal = Terminal::new(TerminalOptions {
            cols: cols.max(1),
            rows: rows.max(1),
            max_scrollback: scrollback.max(100_000),
        })?;
        // Emoji sequences, flags and combining marks are one cell, as modern programs expect; a
        // program that does not want this can turn the mode off (DEC 2027).
        terminal.set_mode(Mode::GRAPHEME_CLUSTER, true)?;
        let replies = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&replies);
        terminal.on_pty_write(move |_, data| sink.borrow_mut().extend_from_slice(data))?;
        let bell = Rc::new(Cell_::new(false));
        let rang = Rc::clone(&bell);
        terminal.on_bell(move |_| rang.set(true))?;
        let clipboard = Rc::new(RefCell::new(Vec::new()));
        let queue = Rc::clone(&clipboard);
        terminal.on_clipboard_write(move |_, write| {
            use libghostty_vt::terminal::ClipboardLocation;
            if write.location() != ClipboardLocation::Standard {
                return Ok(());
            }
            for c in write.contents() {
                let mut q = queue.borrow_mut();
                if c.mime == "text/plain"
                    && !c.data.is_empty()
                    && c.data.len() <= super::api::MAX_CLIPBOARD_BYTES
                    && q.len() < super::api::MAX_CLIPBOARD_QUEUE
                {
                    q.push(c.data.to_owned());
                }
            }
            Ok(())
        })?;
        // Full-screen programs such as vim wait for this reply at start-up.
        terminal.on_device_attributes(|_| {
            Some(DeviceAttributes {
                primary: PrimaryDeviceAttributes::new(
                    ConformanceLevel::VT220,
                    &[DeviceAttributeFeature::ANSI_COLOR],
                ),
                secondary: SecondaryDeviceAttributes {
                    device_type: DeviceType::VT220,
                    firmware_version: 1,
                    rom_cartridge: 0,
                },
                tertiary: TertiaryDeviceAttributes { unit_id: 0 },
            })
        })?;
        // Window size queries answer from the grid and the cell size the window last reported.
        let size_report = Rc::new(Cell_::new(None));
        let size = Rc::clone(&size_report);
        terminal.on_size(move |_| size.get())?;
        // The decoder and storage limit switch the kitty graphics protocol on.
        graphics::set_png_decoder(Some(Box::new(PngDecoder)))?;
        terminal.set_kitty_image_storage_limit(IMAGE_STORAGE)?;
        Ok(Self {
            terminal,
            render: RenderState::new()?,
            row_iter: RowIterator::new()?,
            cell_iter: CellIterator::new()?,
            encoder: key::Encoder::new()?,
            mouse: mouse::Encoder::new()?,
            replies,
            anchor: None,
            option_as_alt: false,
            grid: (cols.max(1), rows.max(1)),
            cell_px: (0, 0),
            size_report,
            placements: PlacementIterator::new()?,
            bell,
            clipboard,
            scanner: Scanner::default(),
            other_keys: Default::default(),
            prompts: Vec::new(),
            cwd: None,
            status: Vec::new(),
            last_exit: None,
            commands_finished: 0,
            shell_phase: ShellPhase::Unknown,
        })
    }

    fn mark(&mut self, event: Event) {
        match event {
            Event::Cwd { host, path } => self.cwd = Some((host, path)),
            Event::Status(body) => {
                if self.status.len() < 32 {
                    self.status.push(body);
                }
            }
            Event::PromptStart => {
                if !matches!(self.shell_phase, ShellPhase::Completed(_)) {
                    self.shell_phase = ShellPhase::Prompt;
                }
                self.prompt_start();
            }
            Event::InputStart => self.input_start(),
            Event::OutputStart => {
                self.shell_phase = ShellPhase::Running;
                if let Some(p) = self.prompts.last_mut() {
                    p.ran = true;
                }
            }
            Event::CommandEnd(code) => {
                // D also appears without C when shell integration only marks completion.
                self.shell_phase = ShellPhase::Completed(code);
                // Retain the historical prompt/exit API convention for code-less marks.
                let code = code.unwrap_or(0);
                self.last_exit = Some(code);
                self.commands_finished += 1;
                if let Some(p) = self.prompts.last_mut().filter(|p| p.exit.is_none()) {
                    p.exit = Some(code);
                }
            }
        }
    }

    pub(crate) fn shell_phase(&self) -> ShellPhase {
        self.shell_phase
    }

    fn prompt_start(&mut self) {
        // Full-screen programs have no prompts, and the marks are for the
        // shell's own screen.
        if !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary)) {
            return;
        }
        let Ok(y) = self.terminal.cursor_y() else {
            return;
        };
        let here = Point::Active(PointCoordinate {
            x: 0,
            y: u32::from(y),
        });
        // A prompt drawn again (after a resize, or when Enter was pressed on an
        // empty line) is still the same prompt.
        if let Some(last) = self
            .prompts
            .last_mut()
            .filter(|p| !p.ran && p.exit.is_none())
            && last.at.set(&mut self.terminal, here).is_ok()
        {
            last.input = None;
            return;
        }
        let Ok(at) = self.terminal.track_grid_ref(here) else {
            return;
        };
        self.prompts.push(Prompt {
            at,
            input: None,
            ran: false,
            exit: None,
        });
        if self.prompts.len() > MAX_PROMPTS {
            self.prompts.remove(0);
        }
    }

    /// The prompt's text ended at the cursor: the command line starts here.
    fn input_start(&mut self) {
        if !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary)) {
            return;
        }
        let (Ok(x), Ok(y)) = (self.terminal.cursor_x(), self.terminal.cursor_y()) else {
            return;
        };
        let here = Point::Active(PointCoordinate { x, y: u32::from(y) });
        let Some(prompt) = self.prompts.last_mut().filter(|p| !p.ran) else {
            return;
        };
        if let Ok(at) = self.terminal.track_grid_ref(here) {
            prompt.input = Some(at);
        }
    }

    /// Where the command line being typed starts, in viewport cells.
    fn input_cell(&mut self) -> Option<Cursor> {
        let prompt = self.prompts.last().filter(|p| !p.ran && p.exit.is_none())?;
        let at = prompt.input.as_ref()?.point(PointSpace::Viewport).ok()??;
        Some(Cursor {
            x: at.x,
            y: u16::try_from(at.y).ok()?,
        })
    }

    /// Prompts still in the scrollback, as rows from the top of the whole screen.
    fn prompt_rows(&mut self) -> Vec<u32> {
        // History the scrollback limit has dropped takes its marks with it.
        self.prompts
            .retain(|p| p.at.point(PointSpace::Screen).is_ok_and(|p| p.is_some()));
        let mut rows: Vec<u32> = self
            .prompts
            .iter()
            .filter_map(|p| p.at.point(PointSpace::Screen).ok().flatten())
            .map(|p| p.y)
            .collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }
}

impl VtEngine {
    /// The images in view, lowest layer first.
    fn placements(&mut self) -> Result<Vec<ImagePlacement>> {
        let graphics = self.terminal.kitty_graphics()?;
        if graphics.generation()? == 0 {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for layer in [Layer::BelowBg, Layer::BelowText, Layer::AboveText] {
            let mut placements = self.placements.update(&graphics)?;
            placements.set_layer(layer)?;
            while let Some(p) = placements.next() {
                let id = p.image_id()?;
                let Some(image) = graphics.image(id) else {
                    continue;
                };
                let info = p.placement_render_info(&image, &self.terminal)?;
                if !info.viewport_visible || info.pixel_width == 0 || info.pixel_height == 0 {
                    continue;
                }
                out.push(ImagePlacement {
                    id,
                    generation: image.generation()?,
                    col: info.viewport_col,
                    row: info.viewport_row,
                    x_offset: p.x_offset()?,
                    y_offset: p.y_offset()?,
                    width: info.pixel_width,
                    height: info.pixel_height,
                    cols: info.grid_cols,
                    rows: info.grid_rows,
                    source: [
                        info.source_x,
                        info.source_y,
                        info.source_width,
                        info.source_height,
                    ],
                    z: p.z()?,
                });
            }
        }
        Ok(out)
    }
}

/// First and last cell, in whole-screen coordinates, of the unit at `at`.
fn span(
    terminal: &Terminal<'_, '_>,
    at: GridRef<'_>,
    unit: SelectUnit,
) -> Result<[PointCoordinate; 2]> {
    let place = |r: &GridRef<'_>| -> Result<PointCoordinate> {
        Ok(terminal
            .point_from_grid_ref(r, PointSpace::Screen)?
            .unwrap_or(PointCoordinate { x: 0, y: 0 }))
    };
    let here = place(&at)?;
    let selection = match unit {
        SelectUnit::Cell => None,
        SelectUnit::Word => terminal.select_word(SelectWordOptions::new(at))?,
        SelectUnit::Line => terminal.select_line(SelectLineOptions::new(at))?,
    };
    // A blank cell has no word; it stands for itself.
    Ok(match selection {
        Some(s) => [place(&s.start())?, place(&s.end())?],
        None => [here, here],
    })
}

fn rgb(c: RgbColor) -> Rgb {
    Rgb(c.r, c.g, c.b)
}

mod engine_impl;
mod keys;
#[cfg(test)]
mod tests;
