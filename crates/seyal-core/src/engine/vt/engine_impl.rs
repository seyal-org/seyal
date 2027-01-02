//! `Engine` for `VtEngine`: feed, screen, selection, search, input encoding.

use super::{super::api::Mods, keys::physical, *};

impl VtEngine {
    pub(super) fn history_format(
        &self,
        back: u64,
        count: usize,
        styled: bool,
        unwrap: bool,
        raw: bool,
    ) -> Result<(String, u64)> {
        let total = self.terminal.scrollbar()?.total;
        let cols = self.terminal.cols()?;
        if total == 0 || cols == 0 || count == 0 {
            return Ok((String::new(), total));
        }
        let end = total.saturating_sub(1).saturating_sub(back);
        let start = end.saturating_sub(count as u64 - 1);
        let clamp = |v: u64| u32::try_from(v).unwrap_or(u32::MAX);
        let sel = Selection::new(
            &self.terminal,
            self.terminal.grid_ref(Point::Screen(Coordinate {
                x: 0,
                y: clamp(start),
            }))?,
            self.terminal.grid_ref(Point::Screen(Coordinate {
                x: cols - 1,
                y: clamp(end),
            }))?,
            false,
        );
        let format = if styled { Format::Vt } else { Format::Plain };
        let extras = if raw { Extras::NONE } else { Extras::DEFAULT };
        let text = formatted(&self.terminal, sel, format, unwrap, extras)?;
        let text = if styled && !raw {
            text_and_styles(&text)
        } else {
            text
        };
        Ok((text, total))
    }

    /// A prompt mark is still live on a continuation line. Check the prompt record because
    /// the public shell phase preserves the previous exit status across the next prompt.
    /// `shell_owns_pty` says whether the local login shell holds the foreground of the PTY.
    /// Only then is a keyboard protocol that is switched on the shell's own request (fish 4
    /// turns one on at every prompt), not a program's; in any other case a protocol that is
    /// on keeps the keys as the program asked for them.
    pub(crate) fn modified_return_at_prompt(
        &self,
        press: &KeyPress,
        shell_owns_pty: impl FnOnce() -> bool,
    ) -> bool {
        let Mods {
            shift,
            ctrl,
            alt,
            logo,
        } = press.mods;
        press.key == Key::Enter
            && (shift || ctrl)
            // zsh and other prompt editors can bind Option-Return themselves.
            && !alt
            && !logo
            && matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary))
            && self
                .prompts
                .last()
                .is_some_and(|p| !p.ran && p.exit.is_none())
            && shell_owns_pty()
    }

    /// Whether the other (full screen) screen is up.
    #[cfg(test)]
    pub(crate) fn alt_screen(&self) -> bool {
        matches!(self.terminal.active_screen(), Ok(ActiveScreen::Alternate))
    }

    /// Updates the default blink, leaving any active DECSCUSR override in effect.
    pub(crate) fn set_default_cursor_blink(&mut self, blink: bool) -> Result<()> {
        self.terminal.enable_default_cursor_blink(blink)?;
        Ok(())
    }

    /// Whether a drag can go on from where the last selection began: not once its line has left
    /// the scrollback or the program has switched screens.
    fn anchor_usable(&self) -> Result<bool> {
        let Some((anchor, _, screen)) = &self.anchor else {
            return Ok(false);
        };
        Ok(self.terminal.active_screen()? == *screen && anchor.snapshot(&self.terminal)?.is_some())
    }

    /// Drops alternate-screen and mouse modes left behind when the local login shell has
    /// resumed. The caller verifies shell ownership through the PTY foreground process group.
    pub(crate) fn recover_shell_modes(&mut self) -> bool {
        if !matches!(
            self.shell_phase,
            ShellPhase::Prompt | ShellPhase::Completed(_)
        ) {
            return false;
        }
        if matches!(self.terminal.is_mouse_tracking(), Ok(true)) {
            self.feed(b"\x1b[?9;1000;1001;1002;1003;1005;1006;1015;1016l");
        }
        if matches!(self.terminal.active_screen(), Ok(ActiveScreen::Alternate)) {
            self.feed(b"\x1b[?47;1047;1049l");
        }
        if matches!(self.terminal.mode(Mode::DECCKM), Ok(true)) {
            self.feed(b"\x1b[?1l");
        }
        if matches!(self.terminal.mode(Mode::KEYPAD_KEYS), Ok(true)) {
            self.feed(b"\x1b>");
        }
        true
    }

    /// A cheap gate before asking the PTY which process group owns the terminal.
    pub(crate) fn shell_modes_may_need_recovery(&self) -> bool {
        matches!(
            self.shell_phase,
            ShellPhase::Prompt | ShellPhase::Completed(_)
        ) && (matches!(self.terminal.is_mouse_tracking(), Ok(true))
            || matches!(self.terminal.active_screen(), Ok(ActiveScreen::Alternate))
            || matches!(self.terminal.mode(Mode::DECCKM), Ok(true))
            || matches!(self.terminal.mode(Mode::KEYPAD_KEYS), Ok(true)))
    }
}

impl VtEngine {
    fn write_vt(&mut self, mut bytes: &[u8]) {
        // After an alternate-screen resize, the primary buffer may expose more of its
        // history to writes. Check it immediately when a mode change or reset restores
        // it, before later bytes in this same read can overwrite the revealed rows.
        while self.command_results.reflow_after_alternate {
            let Some(end) = bytes
                .iter()
                .position(|b| matches!(b, b'h' | b'l' | b'r' | b'c'))
            else {
                break;
            };
            self.terminal.vt_write(&bytes[..=end]);
            bytes = &bytes[end + 1..];
            if matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary)) {
                self.validate_command_ranges();
                self.refresh_command_ranges();
            }
        }
        self.terminal.vt_write(bytes);
    }
}

impl Engine for VtEngine {
    fn feed(&mut self, bytes: &[u8]) {
        // What reaches the engine is what the guard lets through (see `guard`).
        let mut guard = std::mem::take(&mut self.guard);
        let geometry = guard::Geometry {
            cols: self.grid.0,
            rows: self.grid.1,
            cell: self.cell_px,
        };
        let bytes = guard.filter(bytes, geometry);
        self.other_keys.feed(bytes);
        // Each mark is read where the cursor is when it arrives, so the bytes
        // are handed over in pieces that end at one.
        let mut from = 0;
        for (i, byte) in bytes.iter().enumerate() {
            if let Some(event) = self.scanner.push(*byte) {
                self.write_vt(&bytes[from..=i]);
                from = i + 1;
                self.mark(event);
            }
        }
        self.write_vt(&bytes[from..]);
        self.guard = guard;
    }

    fn jump_prompt(&mut self, direction: i32) -> bool {
        if !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary)) {
            return false;
        }
        let Ok(bar) = self.terminal.scrollbar() else {
            return false;
        };
        let top = u32::try_from(bar.offset).unwrap_or(u32::MAX);
        let rows = self.prompt_rows();
        let target = if direction < 0 {
            rows.iter().rev().find(|y| **y < top)
        } else {
            rows.iter().find(|y| **y > top)
        };
        // The live screen's own prompts cannot be scrolled to the top.
        let last = u32::try_from(bar.total.saturating_sub(bar.len)).unwrap_or(u32::MAX);
        if direction > 0 && top >= last {
            return false;
        }
        let y = match target {
            Some(y) => (*y).min(last),
            None if direction > 0 => last,
            None => return false,
        };
        self.terminal
            .scroll_viewport(ScrollViewport::Delta(y as isize - top as isize))
            .is_ok()
    }

    fn cwd(&self) -> Option<String> {
        let (host, path) = self.cwd.as_ref()?;
        marks::is_local(host).then(|| path.clone())
    }

    fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.replies.borrow_mut())
    }

    // The only writer of `size_report`, which answers CSI 14/16/18 t: any change to the grid or
    // the cell size must come through here, or those replies go stale.
    fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        let old_grid = self.grid;
        self.grid = (cols.max(1), rows.max(1));
        let reflow_results = self.grid != old_grid
            && matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary));
        if reflow_results {
            self.validate_command_ranges();
        }
        self.terminal
            .resize(self.grid.0, self.grid.1, self.cell_px.0, self.cell_px.1)?;
        if reflow_results {
            self.refresh_command_ranges();
        } else if self.grid != old_grid && self.command_results.is_enrolled() {
            self.command_results.reflow_after_alternate = true;
        }
        self.size_report
            .set(
                (self.cell_px.0 > 0 && self.cell_px.1 > 0).then_some(SizeReportSize {
                    rows: self.grid.1,
                    columns: self.grid.0,
                    cell_width: self.cell_px.0,
                    cell_height: self.cell_px.1,
                }),
            );
        Ok(())
    }

    fn cell_size(&self) -> (u32, u32) {
        self.cell_px
    }

    fn set_cell_size(&mut self, width: u32, height: u32) -> Result<()> {
        self.cell_px = (width, height);
        // Through `resize` on purpose: it is the one place that refreshes `size_report`.
        self.resize(self.grid.0, self.grid.1)
    }

    fn image(&mut self, id: u32) -> Option<Image> {
        let graphics = self.terminal.kitty_graphics().ok()?;
        let image = graphics.image(id)?;
        let (width, height) = (image.width().ok()?, image.height().ok()?);
        if u64::from(width) * u64::from(height) > IMAGE_PIXELS
            || image.compression().ok()? != graphics::Compression::None
        {
            return None;
        }
        let data = image.data().ok()??;
        let rgba: Vec<u8> = match image.format().ok()? {
            ImageFormat::Rgba => data.to_vec(),
            ImageFormat::Rgb => data
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            ImageFormat::GrayAlpha => data
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            ImageFormat::Gray => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            _ => return None,
        };
        (rgba.len() as u64 == u64::from(width) * u64::from(height) * 4).then_some(Image {
            generation: image.generation().ok()?,
            width,
            height,
            rgba,
        })
    }

    fn wheel(&mut self, WheelEvent { lines, x, y, mods }: WheelEvent) -> Vec<u8> {
        if lines == 0 {
            return Vec::new();
        }
        let repeat = lines.unsigned_abs().min(100) as usize;
        if !mods.shift && matches!(self.terminal.is_mouse_tracking(), Ok(true)) {
            let one = self
                .encode_mouse(&MouseEvent {
                    action: MouseAction::Press,
                    button: Some(if lines < 0 {
                        MouseButton::WheelUp
                    } else {
                        MouseButton::WheelDown
                    }),
                    x,
                    y,
                    mods,
                })
                .unwrap_or_default();
            return one.repeat(repeat);
        }
        if !mods.shift
            && matches!(self.terminal.mode(Mode::ALT_SCROLL), Ok(true))
            && matches!(self.terminal.active_screen(), Ok(ActiveScreen::Alternate))
        {
            let press = KeyPress {
                key: if lines < 0 { Key::Up } else { Key::Down },
                mods,
                text: None,
            };
            let one = self.encode_key(&press).unwrap_or_default();
            return one.repeat(repeat);
        }
        self.scroll(Scroll::Lines(lines));
        Vec::new()
    }

    fn scroll(&mut self, scroll: Scroll) {
        let viewport = match scroll {
            Scroll::Lines(n) => ScrollViewport::Delta(n as isize),
            Scroll::Pages(n) => {
                let page = self.terminal.rows().unwrap_or(1).saturating_sub(1).max(1);
                ScrollViewport::Delta(n as isize * page as isize)
            }
            Scroll::Top => ScrollViewport::Top,
            Scroll::Bottom => ScrollViewport::Bottom,
        };
        // Scrolling only fails for a kind of movement the engine does not know.
        let _ = self.terminal.scroll_viewport(viewport);
    }

    fn select(&mut self, select: Select) -> Result<()> {
        let point = |x: u16, y: u16| -> Result<Point> {
            Ok(Point::Viewport(Coordinate {
                x: x.min(self.terminal.cols()?.saturating_sub(1)),
                y: u32::from(y.min(self.terminal.rows()?.saturating_sub(1))),
            }))
        };
        let (here, anchor) = match select {
            Select::Clear => {
                self.anchor = None;
                self.terminal.set_selection(None)?;
                return Ok(());
            }
            Select::Start { x, y, unit } => {
                let here = point(x, y)?;
                let screen = self.terminal.active_screen()?;
                self.anchor = Some((self.terminal.track_grid_ref(here)?, unit, screen));
                self.terminal.set_selection(None)?;
                if unit == SelectUnit::Cell {
                    return Ok(());
                }
                (here, &self.anchor)
            }
            Select::Extend { x, y } => {
                let here = point(x, y)?;
                if !self.anchor_usable()? {
                    // Shift-drag is how text is selected while a program has the mouse, so it
                    // is also tried when there is nothing to extend: it starts here.
                    let screen = self.terminal.active_screen()?;
                    let anchor = self.terminal.track_grid_ref(here)?;
                    self.anchor = Some((anchor, SelectUnit::Cell, screen));
                    self.terminal.set_selection(None)?;
                    return Ok(());
                }
                (here, &self.anchor)
            }
        };
        let Some((anchor, unit, _)) = anchor else {
            return Ok(());
        };
        let Some(anchor) = anchor.snapshot(&self.terminal)? else {
            return Ok(());
        };
        let a = span(&self.terminal, anchor, *unit)?;
        let b = span(&self.terminal, self.terminal.grid_ref(here)?, *unit)?;
        let order = |p: &Coordinate| (p.y, p.x);
        let start = if order(&a[0]) <= order(&b[0]) {
            a[0]
        } else {
            b[0]
        };
        let end = if order(&a[1]) >= order(&b[1]) {
            a[1]
        } else {
            b[1]
        };
        let selection = Selection::new(
            &self.terminal,
            self.terminal.grid_ref(Point::Screen(start))?,
            self.terminal.grid_ref(Point::Screen(end))?,
            false,
        );
        self.terminal.set_selection(Some(selection))?;
        Ok(())
    }

    fn history_text(
        &mut self,
        back: u64,
        count: usize,
        styled: bool,
        unwrap: bool,
    ) -> Result<(String, u64)> {
        self.history_format(back, count, styled, unwrap, false)
    }

    fn selected_text(&mut self) -> Result<Option<String>> {
        let Some(sel) = self.terminal.selection()? else {
            return Ok(None);
        };
        Ok(Some(format_text(&self.terminal, sel, Format::Plain, true)?))
    }

    fn encode_mouse(&mut self, event: &MouseEvent) -> Result<Vec<u8>> {
        let (cols, rows) = (self.terminal.cols()?, self.terminal.rows()?);
        let (cell_width, cell_height) = (self.cell_px.0.max(1), self.cell_px.1.max(1));
        let center = |cell: u16, count: u16, size: u32| {
            let cell = u32::from(cell.min(count.saturating_sub(1)));
            cell.saturating_mul(size).saturating_add(size / 2) as f32
        };
        let mut mods = key::Mods::empty();
        mods.set(key::Mods::SHIFT, event.mods.shift);
        mods.set(key::Mods::CTRL, event.mods.ctrl);
        mods.set(key::Mods::ALT, event.mods.alt);
        mods.set(key::Mods::SUPER, event.mods.logo);
        let button = event.button.map(|b| match b {
            MouseButton::Left => mouse::Button::Left,
            MouseButton::Middle => mouse::Button::Middle,
            MouseButton::Right => mouse::Button::Right,
            MouseButton::WheelUp => mouse::Button::Four,
            MouseButton::WheelDown => mouse::Button::Five,
        });
        let mut out = mouse::Event::new()?;
        out.set_action(match event.action {
            MouseAction::Press => mouse::Action::Press,
            MouseAction::Release => mouse::Action::Release,
            MouseAction::Motion => mouse::Action::Motion,
        })
        .set_button(button)
        .set_mods(mods)
        // The encoder uses the center pixel for pixel reporting and derives the cell for
        // protocols that report columns and rows.
        .set_position(mouse::Position {
            x: center(event.x, cols, cell_width),
            y: center(event.y, rows, cell_height),
        });
        let mut bytes = Vec::new();
        self.mouse
            .set_options_from_terminal(&self.terminal)
            .set_size(mouse::EncoderSize {
                screen_width: u32::from(cols).saturating_mul(cell_width),
                screen_height: u32::from(rows).saturating_mul(cell_height),
                cell_width,
                cell_height,
                padding_top: 0,
                padding_bottom: 0,
                padding_right: 0,
                padding_left: 0,
            })?
            .set_any_button_pressed(event.button.is_some() && event.action != MouseAction::Release)
            .encode_to_vec(&out, &mut bytes)?;
        Ok(bytes)
    }

    fn set_theme(&mut self, theme: Option<&Theme>) -> Result<()> {
        let c = |c: Rgb| RgbColor {
            r: c.0,
            g: c.1,
            b: c.2,
        };
        let Some(theme) = theme else {
            self.terminal
                .set_default_fg_color(None)?
                .set_default_bg_color(None)?
                .set_default_cursor_color(None)?
                .set_default_color_palette(None)?;
            self.render = RenderState::new()?;
            return Ok(());
        };
        let mut palette = Palette::default();
        for (index, colour) in (0..).zip(theme.ansi) {
            palette.set(PaletteIndex(index), c(colour));
        }
        let mut preserve = PaletteMask::new();
        for (&index, &colour) in theme.palette.indexed.range(16..) {
            let index = PaletteIndex(index);
            palette.set(index, c(colour));
            preserve.set(index);
        }
        let background = c(theme.background);
        let foreground = c(theme.foreground);
        if theme.palette.generate {
            palette = Palette::generate(
                Some(&palette),
                Some(&preserve),
                background,
                foreground,
                theme.palette.harmonious,
            );
        }
        self.terminal
            .set_default_fg_color(Some(foreground))?
            .set_default_bg_color(Some(background))?
            .set_default_cursor_color(Some(c(theme.cursor)))?
            .set_default_color_palette(Some(palette))?;
        // The snapshot keeps the old palette until something else changes.
        self.render = RenderState::new()?;
        Ok(())
    }

    fn set_default_cursor(&mut self, style: ApiCursorStyle, blink: bool) -> Result<()> {
        let style = match style {
            ApiCursorStyle::Block => CursorStyle::Block,
            ApiCursorStyle::Bar => CursorStyle::Bar,
            ApiCursorStyle::Underline => CursorStyle::Underline,
            ApiCursorStyle::Hollow => CursorStyle::BlockHollow,
        };
        self.terminal
            .set_default_cursor_style(Some(style))?
            .enable_default_cursor_blink(blink)?;
        // The engine applies these at once unless the program chose its own (DECSCUSR), which
        // stays. Writing a reset here would drop that choice and could split a partial escape.
        Ok(())
    }

    fn set_option_as_alt(&mut self, on: bool) {
        self.option_as_alt = on;
    }

    fn take_bell(&mut self) -> bool {
        self.bell.take()
    }

    fn take_clipboard(&mut self) -> Vec<String> {
        std::mem::take(&mut *self.clipboard.borrow_mut())
    }

    fn bracketed_paste(&mut self) -> bool {
        matches!(self.terminal.mode(Mode::BRACKETED_PASTE), Ok(true))
    }

    fn take_status(&mut self) -> Vec<String> {
        std::mem::take(&mut self.status)
    }

    fn focus_report(&mut self, focused: bool) -> Vec<u8> {
        if !matches!(self.terminal.mode(Mode::FOCUS_EVENT), Ok(true)) {
            return Vec::new();
        }
        if focused { b"\x1b[I" } else { b"\x1b[O" }.to_vec()
    }

    fn is_repainting(&self) -> bool {
        matches!(self.terminal.mode(Mode::SYNC_OUTPUT), Ok(true))
    }

    fn encode_paste(&mut self, text: &str) -> Result<Vec<u8>> {
        let bracketed = self.terminal.mode(Mode::BRACKETED_PASTE)?;
        let mut data = text.as_bytes().to_vec();
        // Room for the two six-byte bracket sequences.
        let mut out = vec![0; data.len() + 16];
        let written = paste::encode(&mut data, bracketed, &mut out)?;
        out.truncate(written);
        Ok(out)
    }

    fn screen(&mut self) -> Result<Screen> {
        let bar = self.terminal.scrollbar()?;
        // The colours in force, read from the terminal itself: the render
        // snapshot only notices a program's colour change at its next redraw.
        // A colour a program set, else the default a theme set, else standard
        // black on white-on-black: never the snapshot's stale copy.
        let effective_bg = self.terminal.bg_color().ok().flatten();
        let effective_fg = self.terminal.fg_color().ok().flatten();
        let theme_bg = self.terminal.default_bg_color().ok().flatten();
        let theme_fg = self.terminal.default_fg_color().ok().flatten();
        let default_bg = effective_bg.or(theme_bg).map_or(Rgb(0, 0, 0), rgb);
        let default_fg = effective_fg.or(theme_fg).map_or(Rgb(255, 255, 255), rgb);
        let snapshot = self.render.update(&self.terminal)?;
        let cols = snapshot.cols()?;
        let mut rows = Vec::with_capacity(snapshot.rows()? as usize);
        let mut wrapped = Vec::with_capacity(snapshot.rows()? as usize);

        let mut row_iter = self.row_iter.update(&snapshot)?;
        let mut runs: Vec<placeholder::Run> = Vec::new();
        let mut y = 0u16;
        while let Some(row) = row_iter.next() {
            let mut cells = Vec::with_capacity(cols as usize);
            // Cells that stand for part of an image (Unicode placeholders), only looked for in
            // rows the engine flagged as holding one.
            let has_placeholders = row.raw_row()?.has_kitty_virtual_placeholder()?;
            let mut placeholder_cells: Vec<(u16, placeholder::CellInfo)> = Vec::new();
            let mut x = 0u16;
            let mut cell_iter = self.cell_iter.update(row)?;
            while let Some(cell) = cell_iter.next() {
                let style = cell.style()?;
                let mut is_placeholder = false;
                if has_placeholders {
                    let chars = cell.graphemes()?;
                    if chars.first() == Some(&placeholder::PLACEHOLDER) {
                        is_placeholder = true;
                        let id = |c: StyleColor| match c {
                            StyleColor::Palette(p) => placeholder::color_id(Some(p.0), None),
                            StyleColor::Rgb(c) => {
                                placeholder::color_id(None, Some((c.r, c.g, c.b)))
                            }
                            StyleColor::None => 0,
                        };
                        placeholder_cells.push((
                            x,
                            placeholder::CellInfo::new(
                                id(style.fg_color),
                                id(style.underline_color),
                                &chars[1..],
                            ),
                        ));
                    }
                }
                let mut fg = cell.fg_color()?.map_or(default_fg, rgb);
                let mut bg = cell.bg_color()?.map_or(default_bg, rgb);
                if style.inverse {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let mut flags = 0;
                if style.bold {
                    flags |= BOLD;
                }
                if style.italic {
                    flags |= ITALIC;
                }
                if style.faint {
                    flags |= FAINT;
                }
                if style.underline != Underline::None {
                    flags |= UNDERLINE;
                }
                if style.strikethrough {
                    flags |= STRIKE;
                }
                if cell.raw_cell()?.wide()? == CellWide::Wide {
                    flags |= WIDE;
                }
                if cell.is_selected()? {
                    flags |= SELECTED;
                }
                if cell.raw_cell()?.has_hyperlink()?
                    && !(self.history_links && history::private_cell(&self.terminal, x, y))
                {
                    flags |= HYPERLINK;
                }
                x = x.saturating_add(1);
                let mut text = String::new();
                if !is_placeholder && !style.invisible && cell.graphemes_len()? > 0 {
                    cell.graphemes_utf8(&mut text)?;
                }
                cells.push(Cell {
                    text,
                    fg,
                    bg,
                    flags,
                });
            }
            rows.push(cells);
            wrapped.push(row.raw_row()?.is_wrapped()?);
            runs.extend(placeholder::runs_in_row(y, &placeholder_cells));
            y = y.saturating_add(1);
        }

        let cursor = if snapshot.cursor_visible()? {
            snapshot
                .cursor_viewport()?
                .map(|c| Cursor { x: c.x, y: c.y })
        } else {
            None
        };
        let cursor_style = match snapshot.cursor_visual_style()? {
            CursorStyle::Bar => ApiCursorStyle::Bar,
            CursorStyle::Underline => ApiCursorStyle::Underline,
            CursorStyle::BlockHollow => ApiCursorStyle::Hollow,
            _ => ApiCursorStyle::Block,
        };
        let cursor_blink = snapshot.cursor_blinking()?;
        let images = self.placements(&runs)?;
        let history = bar.total.saturating_sub(bar.len);
        let alt_screen = matches!(self.terminal.active_screen(), Ok(ActiveScreen::Alternate));
        let height = u32::from(self.terminal.rows().unwrap_or(0));
        let marks = if alt_screen {
            Vec::new()
        } else {
            self.prompts
                .iter()
                .filter_map(|p| {
                    let at = p.at.point(Space::Viewport).ok().flatten()?;
                    // Rows past the viewport's end are reported, not refused.
                    Some(PromptMark {
                        row: u16::try_from(at.y).ok().filter(|_| at.y < height)?,
                        exit: p.exit,
                    })
                })
                .collect()
        };
        Ok(Screen {
            cols,
            rows,
            wrapped,
            cursor,
            cursor_style,
            cursor_blink,
            images,
            scroll: ScrollState {
                history,
                offset: history.saturating_sub(bar.offset),
            },
            background: default_bg,
            foreground: default_fg,
            mouse: self.terminal.is_mouse_tracking()?,
            alt_screen,
            marks,
            input_start: if alt_screen { None } else { self.input_cell() },
            cwd: self.cwd(),
            last_exit: self.last_exit,
            commands_finished: self.commands_finished,
            // Programs choose this text; it ends up in window and tab titles.
            title: self
                .terminal
                .title()
                .map(String::from_utf8_lossy)?
                .chars()
                .filter(|c| !c.is_control())
                .take(200)
                .collect(),
        })
    }

    fn search(&mut self, query: &str, case_sensitive: bool, limit: usize) -> Result<Vec<Match>> {
        let fold = |c: char| {
            if case_sensitive {
                c
            } else {
                c.to_lowercase().next().unwrap_or(c)
            }
        };
        let needle: Vec<char> = query.chars().map(fold).collect();
        if needle.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let total = self.terminal.scrollbar()?.total;
        let cols = self.terminal.cols()?;
        if total == 0 || cols == 0 {
            return Ok(Vec::new());
        }
        let text = self.history_text(0, usize::MAX, false, false)?.0;
        let mut found = Vec::new();
        for (line, text) in text.split('\n').enumerate() {
            let chars: Vec<char> = text.chars().map(fold).collect();
            if chars.len() < needle.len() {
                continue;
            }
            let mut at = 0;
            while at + needle.len() <= chars.len() {
                if chars[at..at + needle.len()] == needle[..] {
                    found.push(Match {
                        line: line as u64,
                        start: at as u32,
                        len: needle.len() as u32,
                    });
                    if found.len() >= limit {
                        return Ok(found);
                    }
                    at += needle.len();
                } else {
                    at += 1;
                }
            }
        }
        Ok(found)
    }

    fn hyperlink_at(&mut self, x: u16, y: u16) -> Result<Option<String>> {
        const MAX_URI: usize = 8192;
        let at = Point::Viewport(Coordinate {
            x: x.min(self.terminal.cols()?.saturating_sub(1)),
            y: u32::from(y.min(self.terminal.rows()?.saturating_sub(1))),
        });
        let cell = self.terminal.grid_ref(at)?;
        let mut buf = vec![0u8; 2048];
        let len = match cell.hyperlink_uri(&mut buf) {
            Ok(len) => len,
            Err(libghostty_vt::error::Error::OutOfSpace { required }) => {
                buf = vec![0u8; required.min(1 << 20)];
                cell.hyperlink_uri(&mut buf)?
            }
            Err(e) => return Err(e.into()),
        };
        buf.truncate(len);
        // The address is chosen by the program that printed it. Past the length a URI may have,
        // or with a control character in it, it is not a link we hand to anything.
        let uri = String::from_utf8_lossy(&buf).into_owned();
        Ok((len > 0
            && len <= MAX_URI
            && !history::private_link(&uri)
            && !uri.chars().any(char::is_control))
        .then_some(uri))
    }

    fn encode_key(&mut self, press: &KeyPress) -> Result<Vec<u8>> {
        if let Some(bytes) = self.line_edit_bytes(press) {
            return Ok(bytes);
        }
        // The encoder has no legacy bytes for these three (it wants them told apart from Tab,
        // Return and Escape), so a program that negotiated nothing would get none.
        let Mods {
            shift,
            ctrl,
            alt,
            logo,
        } = press.mods;
        if let Key::Char(c @ ('i' | 'm' | '[')) = press.key
            && ctrl
            && !(shift || alt || logo)
            && self.other_keys.level() != 2
            && !self.kitty_keys()
        {
            return Ok(ctrl_byte(c).into_iter().collect());
        }
        let mut event = key::Event::new()?;
        let mut mods = key::Mods::empty();
        mods.set(key::Mods::SHIFT, press.mods.shift);
        mods.set(key::Mods::CTRL, press.mods.ctrl);
        mods.set(key::Mods::ALT, press.mods.alt);
        mods.set(key::Mods::SUPER, press.mods.logo);
        event
            .set_action(key::Action::Press)
            .set_key(physical(press.key))
            .set_mods(mods);
        if let Key::Char(c) = press.key {
            event.set_unshifted_codepoint(c);
        }
        if let Some(text) = &press.text {
            // The encoder derives control codes itself and must not be given them.
            if !text.chars().any(char::is_control) {
                if press.mods.shift {
                    event.set_consumed_mods(key::Mods::SHIFT);
                }
                event.set_utf8(Some(text.as_str()));
            }
        }
        let mut out = Vec::new();
        self.encoder.set_options_from_terminal(&self.terminal);
        // The call above turns it off again, and on a Mac the encoder then drops the Alt of a
        // key that has text, under the enhanced protocols too.
        if self.option_as_alt {
            self.encoder.set_macos_option_as_alt(key::OptionAsAlt::True);
        }
        self.encoder.encode_to_vec(&event, &mut out)?;
        // Alt plus a character, in the legacy encoding (a keyboard protocol's answer, a CSI
        // sequence, is kept). The encoder differs between platforms here (macOS drops the Alt of
        // text, Linux prefixes the unshifted character), so it is decided once, here:
        // - text the Mac composed (Option+b typing a symbol) is sent as typed, without ESC;
        // - otherwise ESC and the typed character (Shift applied; the window's text for a shifted
        //   symbol, else the key's own character, so a script's Alt+Shift+1 is ESC 1: the layout
        //   is not known), or only the character when the program reset mode 1036;
        // - with Ctrl, ESC and the control code (Shift does not change it, as in xterm).
        if press.mods.alt
            && !press.mods.logo
            && self.other_keys.level() != 2
            && !(out.len() > 2 && out.starts_with(b"\x1b["))
            && let Key::Char(c) = press.key
        {
            let prefix = !matches!(self.terminal.mode(Mode::ALT_ESC_PREFIX), Ok(false));
            let mut bytes = Vec::new();
            if prefix {
                bytes.push(0x1b);
            }
            if press.mods.ctrl {
                if let Some(b) = ctrl_byte(c) {
                    bytes.push(b);
                    return Ok(bytes);
                }
            } else {
                let own = if press.mods.shift {
                    c.to_ascii_uppercase()
                } else {
                    c
                };
                let text = press
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
                match text {
                    Some(t) if !t.is_ascii() && t != own.to_string() && !self.option_as_alt => {
                        return Ok(t.as_bytes().to_vec());
                    }
                    Some(t) if self.option_as_alt || (t.is_ascii() && t.len() == 1) => {
                        bytes.extend_from_slice(t.as_bytes())
                    }
                    _ => bytes.extend_from_slice(own.to_string().as_bytes()),
                }
                return Ok(bytes);
            }
        }
        // modifyOtherKeys level 2: a character key with ctrl/alt/super becomes CSI 27;mods;code ~.
        // Skipped when the program uses the kitty protocol (the encoder already answered in CSI-u).
        if self.other_keys.level() == 2
            && let Key::Char(c) = press.key
            && (press.mods.ctrl || press.mods.alt || press.mods.logo)
            && !out.starts_with(b"\x1b[")
        {
            let mods = 1
                + u32::from(press.mods.shift)
                + 2 * u32::from(press.mods.alt)
                + 4 * u32::from(press.mods.ctrl)
                + 8 * u32::from(press.mods.logo);
            return Ok(format!("\x1b[27;{mods};{}~", c as u32).into_bytes());
        }
        Ok(out)
    }
}

/// The text of `selection`, without trailing blanks. `unwrap` joins lines the terminal wrapped.
pub(super) fn format_text(
    terminal: &Terminal<'static>,
    selection: Selection<'_>,
    format: Format,
    unwrap: bool,
) -> Result<String> {
    let text = formatted(terminal, selection, format, unwrap, Extras::DEFAULT)?;
    Ok(match format {
        Format::Vt => text_and_styles(&text),
        _ => text,
    })
}

fn formatted(
    terminal: &Terminal<'static>,
    selection: Selection<'_>,
    format: Format,
    unwrap: bool,
    extras: Extras,
) -> Result<String> {
    let mut formatter = Formatter::new(terminal)?;
    formatter
        .set_format(format)?
        .set_extras(extras)?
        .set_unwrap(unwrap)?
        .set_trim(true)?
        .set_selection(Some(selection))?;
    let bytes = formatter.format_alloc(None)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Styled text as Seyal hands it out: text, colours and attributes. It is read as well as
/// replayed, so the engine's steps over blank cells (`CSI <n> C`) become spaces, which keep words
/// apart for a reader that drops the escape sequences, and link targets (OSC 8), which such a
/// reader would never see, are left out.
fn text_and_styles(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\x1b') {
        let (before, sequence) = rest.split_at(at);
        out.push_str(before);
        if let Some((_, after)) = sequence
            .strip_prefix("\x1b]8;")
            .and_then(|link| link.split_once("\x1b\\"))
        {
            rest = after;
            continue;
        }
        if let Some(body) = sequence.strip_prefix("\x1b[") {
            let digits = body.bytes().take_while(u8::is_ascii_digit).count();
            // A step is never wider than the grid, whose width is a u16.
            if let (Ok(n), Some(after)) = (
                body[..digits].parse::<u16>(),
                body[digits..].strip_prefix('C'),
            ) {
                out.extend(std::iter::repeat_n(' ', usize::from(n)));
                rest = after;
                continue;
            }
        }
        out.push('\x1b');
        rest = &sequence[1..];
    }
    out.push_str(rest);
    out
}

/// The control code of Ctrl plus a character, as a terminal sends it.
fn ctrl_byte(c: char) -> Option<u8> {
    match c {
        'a'..='z' => Some(c as u8 - b'a' + 1),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        ' ' | '@' => Some(0),
        '^' => Some(0x1e),
        '_' => Some(0x1f),
        '?' => Some(0x7f),
        _ => None,
    }
}
