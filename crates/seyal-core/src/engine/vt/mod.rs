//! The engine API on top of libghostty-vt. The only module allowed to name it.

use std::{
    cell::{Cell as Cell_, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::OnceLock,
};

use super::api::{
    BOLD, Cell, Cursor, CursorStyle as ApiCursorStyle, Engine, FAINT, HYPERLINK, ITALIC, Image,
    ImagePlacement, Key, KeyPress, Match, MouseAction, MouseButton, MouseEvent, PromptMark, Result,
    Rgb, SELECTED, STRIKE, Screen, Scroll, ScrollState, Select, SelectUnit, Theme, UNDERLINE, WIDE,
    WheelEvent,
};
use libghostty_vt::{
    RenderState, Terminal,
    alloc::{Allocator, Bytes},
    color::{Palette, PaletteIndex, PaletteMask, Rgb as RgbColor},
    fmt::{Extras, Format, Formatter},
    grid_ref::{GridRef, TrackedGridRef},
    key,
    kitty::graphics::{self, ImageFormat, Layer, PlacementIterator},
    mode::Mode,
    mouse, paste,
    point::{Coordinate, Point, Space},
    render::{CellIterator, RowIterator},
    report::SizeReportSize,
    screen::{CellWide, Screen as ActiveScreen},
    selection::Selection,
    style::{StyleColor, Underline},
    sys::{DecodePng, DecodedImage, PNG_DECODER},
    terminal::{CursorStyle, ScrollViewport},
};

use super::marks;

use host::Host;
use marks::{Event, Scanner, ShellPhase};

pub(crate) mod carry;
pub(crate) mod command_results;
pub(crate) mod history;

/// Installs the PNG decoder. The engine takes it once per process and only before it is used for
/// anything else, so everything here that calls the engine without a terminal comes through this
/// first. The error repeats for every caller: without the decoder no terminal is made.
fn prepare() -> Result<()> {
    static READY: OnceLock<bool> = OnceLock::new();
    static DECODER: PngDecoder = PngDecoder;
    if *READY.get_or_init(|| PNG_DECODER.install(&DECODER).is_ok()) {
        Ok(())
    } else {
        Err("the terminal engine was used before its image decoder was installed".into())
    }
}

/// The Zig optimize mode of the engine this binary is linked to, as the engine itself reports it:
/// `ReleaseSafe` and `Debug` keep the engine's own safety checks. Fuzzing asserts it.
pub fn engine_optimize_mode() -> Result<String> {
    prepare()?;
    Ok(format!("{:?}", libghostty_vt::build_info::optimize_mode()?))
}

pub(crate) fn parse_color(value: &str) -> Option<Rgb> {
    prepare().ok()?;
    let rgb = RgbColor::parse(value).ok()?;
    Some(Rgb(rgb.r, rgb.g, rgb.b))
}

pub(crate) fn parse_palette_entry(value: &str) -> Option<(u8, Rgb)> {
    prepare().ok()?;
    let (index, rgb) = Palette::parse_palette_entry(value).ok()?;
    Some((index.0, Rgb(rgb.r, rgb.g, rgb.b)))
}

/// Prompts remembered per pane; older ones stop being jump targets.
const MAX_PROMPTS: usize = 1000;

/// A prompt the shell announced.
struct Prompt {
    at: TrackedGridRef<'static>,
    /// Where the command line starts (OSC 133;B), once the shell said so.
    input: Option<TrackedGridRef<'static>>,
    /// Its command has started running.
    ran: bool,
    exit: Option<i32>,
}

/// History limit for one pane, in bytes (the VT library default).
pub const MAX_SCROLLBACK: usize = 10_000_000;

pub struct VtEngine {
    terminal: Terminal<'static>,
    render: RenderState<'static>,
    row_iter: RowIterator<'static>,
    cell_iter: CellIterator<'static>,
    encoder: key::Encoder<'static>,
    mouse: mouse::Encoder<'static>,
    replies: Rc<RefCell<Vec<u8>>>,
    bell: Rc<Cell_<bool>>,
    clipboard: Rc<RefCell<Vec<String>>>,
    /// Where the current selection drag began.
    anchor: Option<(TrackedGridRef<'static>, SelectUnit, ActiveScreen)>,
    /// Option plus a letter sends Escape and the letter, not what Option types.
    option_as_alt: bool,
    scanner: Scanner,
    guard: guard::Guard,
    history_links: bool,
    /// xterm modifyOtherKeys level the program asked for.
    other_keys: super::keymodes::ModifyOtherKeys,
    prompts: Vec<Prompt>,
    command_results: command_results::Results,
    /// What OSC 7 last said: host and path.
    cwd: Option<(String, String)>,
    status: Vec<String>,
    last_exit: Option<i32>,
    commands_finished: u64,
    prompt_starts: u64,
    shell_phase: ShellPhase,
    kube_front: Option<bool>,
    /// A report came after the last command started (OSC 133;C).
    kube_fresh: bool,
    /// Columns and rows, and the pixels in a cell, which images are sized by.
    grid: (u16, u16),
    cell_px: (u32, u32),
    /// What the engine answers for window size queries (CSI 14/16/18 t); `None` while the pixel
    /// size of a cell is unknown, so a program gets silence rather than a made-up answer.
    size_report: Rc<Cell_<Option<SizeReportSize>>>,
    placements: PlacementIterator<'static>,
}

/// Most bytes one APC sequence may buffer.
const APC_MAX_BYTES: usize = 1024 * 1024;
/// Most image data kept per pane, in bytes.
const IMAGE_STORAGE: u64 = 64 * 1024 * 1024;
/// Largest image sent to the window, in pixels (48 MB as RGBA, under the protocol's message limit).
const IMAGE_PIXELS: u64 = 12 * 1024 * 1024;

/// Reads PNG images sent with the kitty graphics protocol.
struct PngDecoder;

impl DecodePng for PngDecoder {
    fn decode_png<'alloc>(
        &self,
        alloc: &'alloc Allocator<'_>,
        data: &[u8],
    ) -> Option<DecodedImage<'alloc>> {
        // A panic in the decoder must not unwind into the library's C frames.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode(alloc, data)))
            .ok()
            .flatten()
    }
}

fn decode<'alloc>(alloc: &'alloc Allocator<'_>, data: &[u8]) -> Option<DecodedImage<'alloc>> {
    {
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
        let mut bytes = Bytes::new_zeroed_in(alloc, rgba.len()).ok()?;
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
        prepare()?;
        let mut terminal = Terminal::new(cols.max(1), rows.max(1))?;
        // The engine's own history default is one page, so the limit is always set.
        terminal.set_scrollback_max_bytes(scrollback.max(100_000))?;
        // Emoji sequences, flags and combining marks are one cell, as modern programs expect; a
        // program that does not want this can turn the mode off (DEC 2027).
        terminal.set_mode(Mode::GRAPHEME_CLUSTER, true)?;
        // The unused glyph protocol would let output hold hundreds of MB per pane, and one APC
        // is bounded well under that: nothing in Seyal sends either.
        terminal.enable_glyph_protocol(false)?;
        terminal.set_apc_max_bytes(APC_MAX_BYTES)?;
        // Answers made of text the program chose, or of what is on the screen, are never typed
        // into the PTY. Off by default in the engine; said here so a new default cannot turn
        // them on.
        terminal.enable_title_report(false)?;
        terminal.enable_xt_checksum_report(false)?;
        let replies = Rc::new(RefCell::new(Vec::new()));
        let bell = Rc::new(Cell_::new(false));
        let clipboard = Rc::new(RefCell::new(Vec::new()));
        // Window size queries answer from the grid and the cell size the window last reported.
        let size_report = Rc::new(Cell_::new(None));
        // Only these reach Seyal. Clipboard reads, notifications, window resizes, progress and
        // program status are not registered, so the engine ignores or refuses them.
        terminal
            .register_effects(Host {
                replies: Rc::clone(&replies),
                bell: Rc::clone(&bell),
                clipboard: Rc::clone(&clipboard),
                size: Rc::clone(&size_report),
            })?
            .with_on_pty_write()?
            .with_on_xtversion()?
            .with_on_bell()?
            .with_on_clipboard_write()?
            .with_on_device_attributes()?
            .with_on_size()?;
        // Images come in the terminal's own stream: a program (or a remote host) must not name a
        // file or shared memory of this machine for the engine to read.
        terminal.allow_kitty_image_from_file(false)?;
        terminal.allow_kitty_image_from_shared_mem(false)?;
        terminal.set_kitty_image_storage_limit(IMAGE_STORAGE)?;
        let mut mouse = mouse::Encoder::new()?;
        // Cell mouse reports have no new position until the pointer enters another cell.
        // The encoder keeps SGR pixel motion and resets tracking after mode or size changes.
        mouse.set_track_last_cell(true);
        Ok(Self {
            terminal,
            render: RenderState::new()?,
            row_iter: RowIterator::new()?,
            cell_iter: CellIterator::new()?,
            encoder: key::Encoder::new()?,
            mouse,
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
            guard: Default::default(),
            history_links: false,
            other_keys: Default::default(),
            prompts: Vec::new(),
            command_results: Default::default(),
            cwd: None,
            status: Vec::new(),
            last_exit: None,
            commands_finished: 0,
            prompt_starts: 0,
            shell_phase: ShellPhase::Unknown,
            kube_front: None,
            kube_fresh: false,
        })
    }

    fn mark(&mut self, event: Event) {
        match event {
            Event::CommandReport(report) => self.command_report(&report),
            Event::Cwd { host, path } => self.cwd = Some((host, path)),
            // The same alert a BEL gives; the runtime rate-limits it and honours `term.bell`.
            Event::Notify => self.bell.set(true),
            Event::KubeFront(same) => {
                self.kube_front = Some(same);
                self.kube_fresh = true;
            }
            Event::Status(body) => {
                if self.status.len() < 32 {
                    self.status.push(body);
                }
            }
            Event::PromptStart => {
                self.prompt_starts = self.prompt_starts.wrapping_add(1);
                if !matches!(self.shell_phase, ShellPhase::Completed(_)) {
                    self.shell_phase = ShellPhase::Prompt;
                }
                self.prompt_start();
            }
            Event::InputStart => {
                self.command_input_start();
                self.input_start();
            }
            Event::OutputStart => {
                self.shell_phase = ShellPhase::Running;
                self.kube_fresh = false;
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

    /// The shell's latest `KubeFront` report, if it has made one.
    pub(crate) fn kube_front(&self) -> Option<bool> {
        self.kube_front
    }

    pub(crate) fn kube_fresh(&self) -> bool {
        self.kube_fresh
    }

    pub(crate) fn shell_phase(&self) -> ShellPhase {
        self.shell_phase
    }

    pub(crate) fn prompt_starts(&self) -> u64 {
        self.prompt_starts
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
        let here = Point::Active(Coordinate {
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
        let here = Point::Active(Coordinate { x, y: u32::from(y) });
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
        let at = prompt.input.as_ref()?.point(Space::Viewport).ok()??;
        Some(Cursor {
            x: at.x,
            y: u16::try_from(at.y).ok()?,
        })
    }

    /// Prompts still in the scrollback, as rows from the top of the whole screen.
    fn prompt_rows(&mut self) -> Vec<u32> {
        // History the scrollback limit has dropped takes its marks with it.
        self.prompts
            .retain(|p| p.at.point(Space::Screen).is_ok_and(|p| p.is_some()));
        let mut rows: Vec<u32> = self
            .prompts
            .iter()
            .filter_map(|p| p.at.point(Space::Screen).ok().flatten())
            .map(|p| p.y)
            .collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }
}

impl VtEngine {
    /// The images in view, lowest layer first. `runs` are the Unicode placeholder cells on screen,
    /// each drawn as the slice of its image they stand for, below the text.
    fn placements(&mut self, runs: &[placeholder::Run]) -> Result<Vec<ImagePlacement>> {
        let graphics = self.terminal.kitty_graphics()?;
        if graphics.generation()? == 0 {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        // The grid (`c`, `r`) each virtual placement asked for, by (image, placement), and the
        // first one seen for each image (what a run with no placement id uses). Hash maps keep
        // this linear however many placements a program makes.
        let mut grids: HashMap<(u32, u32), (u32, u32)> = HashMap::new();
        let mut first_grid: HashMap<u32, (u32, u32)> = HashMap::new();
        for layer in [
            Layer::BELOW_BACKGROUND,
            Layer::BELOW_TEXT,
            Layer::ABOVE_TEXT,
        ] {
            let mut placements = self.placements.update(&graphics)?;
            placements.set_layer(layer)?;
            while let Some(p) = placements.next() {
                let id = p.image_id()?;
                if p.is_virtual()? {
                    // The binding gives the id whatever its kind, so a placement made without
                    // `p=` (an internal id) can also be named by a run's underline colour.
                    let grid = (p.columns()?, p.rows()?);
                    grids.entry((id, p.placement_id()?)).or_insert(grid);
                    first_grid.entry(id).or_insert(grid);
                    continue;
                }
                let Some(image) = graphics.image(id) else {
                    continue;
                };
                let info = p.render_info(&image, &self.terminal)?;
                let (size, source) = (info.pixel_size, info.source_rect);
                let Some(at) = info.viewport else {
                    continue;
                };
                if size.width == 0 || size.height == 0 {
                    continue;
                }
                out.push(ImagePlacement {
                    id,
                    generation: image.generation()?,
                    col: at.col,
                    row: at.row,
                    x_offset: p.x_offset()?,
                    y_offset: p.y_offset()?,
                    width: size.width,
                    height: size.height,
                    cols: info.grid_size.cols,
                    rows: info.grid_size.rows,
                    source: [source.x, source.y, source.width, source.height],
                    z: p.z()?,
                });
            }
        }
        let (cell_w, cell_h) = (self.cell_px.0, self.cell_px.1);
        if cell_w == 0 || cell_h == 0 {
            return Ok(out);
        }
        for run in runs {
            let Some(image) = graphics.image(run.image_id) else {
                continue;
            };
            // A placement id picks that placement; without one, the image's first virtual one.
            let grid = if run.placement_id == 0 {
                first_grid.get(&run.image_id)
            } else {
                grids.get(&(run.image_id, run.placement_id))
            };
            let Some(&(cols, rows)) = grid else {
                continue;
            };
            let (width, height) = (image.width()?, image.height()?);
            let (grid_cols, grid_rows) =
                placeholder::default_grid((cols, rows), (width, height), (cell_w, cell_h));
            let Some(d) = placeholder::draw(
                run,
                placeholder::Sizes {
                    image_width: width,
                    image_height: height,
                    grid_cols,
                    grid_rows,
                    cell_width: cell_w,
                    cell_height: cell_h,
                },
            ) else {
                continue;
            };
            out.push(ImagePlacement {
                id: run.image_id,
                generation: image.generation()?,
                col: i32::from(run.x),
                row: i32::from(run.y),
                x_offset: d.x_offset,
                y_offset: d.y_offset,
                width: d.width,
                height: d.height,
                cols: run.width,
                rows: 1,
                source: d.source,
                // Below the text, as the cells' own glyphs would be: a cursor or underline on a
                // placeholder cell stays visible.
                z: -1,
            });
        }
        Ok(out)
    }
}

/// First and last cell, in whole-screen coordinates, of the unit at `at`.
fn span(terminal: &Terminal<'_>, at: GridRef<'_>, unit: SelectUnit) -> Result<[Coordinate; 2]> {
    let place = |r: &GridRef<'_>| -> Result<Coordinate> {
        Ok(terminal
            .point_from_grid_ref(*r, Space::Screen)?
            .unwrap_or(Coordinate { x: 0, y: 0 }))
    };
    let here = place(&at)?;
    let selection = match unit {
        SelectUnit::Cell => None,
        SelectUnit::Word => terminal.select_word(at).finish()?,
        SelectUnit::Line => terminal.select_line(at).finish()?,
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

mod diacritics;
mod engine_impl;
mod guard;
mod host;
mod keys;
mod placeholder;
#[cfg(test)]
mod tests;
