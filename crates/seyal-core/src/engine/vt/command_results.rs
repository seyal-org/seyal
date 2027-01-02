//! Keep shell-reported boundaries on the primary screen as it scrolls and reflows.

use std::{
    collections::VecDeque,
    time::{Duration, Instant, SystemTime},
};

use serde::{Deserialize, Serialize};

use super::{
    ActiveScreen, CellWide, Coordinate, Format, Point, Selection, Space, Terminal, TrackedGridRef,
    VtEngine, engine_impl::format_text,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Part {
    #[default]
    Output,
    Command,
    Both,
}

#[derive(Serialize)]
pub(crate) struct ResultMeta {
    pub(crate) id: u64,
    exit: i32,
    elapsed_ms: u64,
    first_row: Option<u32>,
    last_row: u32,
    command_row: Option<u32>,
    free_from_col: Option<u16>,
    output_start: Option<Position>,
    output_end: Position,
    output_lines: usize,
    command_lines: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    command_unavailable: Option<Omission>,
    beginning_gone: bool,
}

#[derive(Clone, Copy, Serialize)]
struct Position {
    col: u16,
    row: u32,
}

impl From<Coordinate> for Position {
    fn from(at: Coordinate) -> Self {
        Self {
            col: at.x,
            row: at.y,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Copied {
    pub(crate) result: ResultMeta,
    pub text: String,
    lines: usize,
    beginning_gone: bool,
    untrusted_transcript: bool,
}

pub(crate) enum Query {
    List,
    Copy { id: Option<u64>, part: Part },
}

pub(crate) enum Reply {
    List(Vec<ResultMeta>),
    Copy(Box<Copied>),
    Unavailable,
}

#[derive(Default)]
pub(super) struct Results {
    key: Option<String>,
    prompt: Option<TrackedGridRef<'static>>,
    input: Option<TrackedGridRef<'static>>,
    pending: Option<Pending>,
    finished: VecDeque<Finished>,
    next_id: u64,
    retained_command_bytes: usize,
    pub(super) reflow_after_alternate: bool,
}

type Pin = TrackedGridRef<'static>;

#[derive(Deserialize, Serialize)]
struct Boundary<A = Pin> {
    cell: A,
    after: bool,
}

#[derive(Deserialize, Serialize)]
struct Command<A = Pin> {
    prompt: Option<A>,
    input: Option<A>,
    text: Result<String, Omission>,
    start: Option<Boundary<A>>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Omission {
    HistoryUnavailable,
    TooLong,
    PaneBudget,
    Unreported,
}

fn command_text(encoded: &str) -> Result<String, Omission> {
    match encoded {
        "!history" => Err(Omission::HistoryUnavailable),
        "!too_long" => Err(Omission::TooLong),
        _ => match super::marks::decode(encoded) {
            Some(text) if text.len() > MAX_COMMAND_BYTES => Err(Omission::TooLong),
            Some(text) if !text.is_empty() => Ok(text),
            _ => Err(Omission::Unreported),
        },
    }
}

fn text_len(text: &Result<String, Omission>) -> usize {
    text.as_ref().map_or(0, String::len)
}

const MAX_COMMAND_BYTES: usize = 16 * 1024;
const PANE_COMMAND_BYTES: usize = 64 * 1024;

struct Pending {
    command: Command,
    started: Instant,
    sealed: Option<Seal>,
    zsh_marker: Option<Boundary>,
}

#[derive(Deserialize, Serialize)]
struct Finished<A = Pin> {
    command: Command<A>,
    id: u64,
    exit: i32,
    seal: Seal<A>,
}

#[derive(Deserialize, Serialize)]
struct Seal<A = Pin> {
    end: Boundary<A>,
    elapsed_ms: u64,
    /// Only the writable tail needs verification. Its first cell also reflows.
    #[serde(skip)]
    writable: Writable,
}

#[derive(Default)]
enum Writable {
    #[default]
    Unverified,
    Immutable,
    Tail(Pin, String),
}

fn locate(cell: &TrackedGridRef<'static>) -> Option<Coordinate> {
    cell.point(Space::Screen).ok().flatten()
}

fn cursor(terminal: &Terminal<'static>) -> Option<Coordinate> {
    Some(Coordinate {
        x: terminal.cursor_x().ok()?,
        y: terminal.cursor_y().ok()?.into(),
    })
}

fn track(terminal: &mut Terminal<'static>, at: Coordinate) -> Option<TrackedGridRef<'static>> {
    terminal.track_grid_ref(Point::Active(at)).ok()
}

impl Boundary {
    fn at_cursor(terminal: &mut Terminal<'static>) -> Option<Self> {
        let mut at = cursor(terminal)?;
        let margin = terminal.is_cursor_pending_wrap().ok()?;
        let after = margin || at.x > 0;
        if after && !margin {
            at.x -= 1;
        }
        Some(Self {
            cell: track(terminal, at)?,
            after,
        })
    }

    fn position(&self) -> Option<Coordinate> {
        let mut at = locate(&self.cell)?;
        at.x += u16::from(self.after);
        Some(at)
    }
}

impl VtEngine {
    pub(crate) fn enable_command_results(&mut self, key: String) {
        self.command_results.key = Some(key);
    }

    pub(super) fn command_input_start(&mut self) {
        if self.command_results.prompt.is_some()
            && matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary))
        {
            self.command_results.input =
                cursor(&self.terminal).and_then(|at| track(&mut self.terminal, at));
        }
    }

    pub(crate) fn command_report(&mut self, payload: &str, received_at: Instant) {
        let results = &mut self.command_results;
        if results.key.is_none()
            || !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary))
        {
            return;
        }
        match payload {
            "A" => {
                results.pending = None;
                results.input = None;
                results.prompt = cursor(&self.terminal)
                    .and_then(|at| track(&mut self.terminal, Coordinate { x: 0, ..at }));
            }
            _ if payload.starts_with("C;") => {
                let Some(start) = Boundary::at_cursor(&mut self.terminal) else {
                    return;
                };
                let text = command_text(&payload[2..]);
                results.reserve_text(text_len(&text));
                results.pending = Some(Pending {
                    command: Command {
                        prompt: results.prompt.take(),
                        input: results.input.take(),
                        text,
                        start: Some(start),
                    },
                    started: received_at,
                    sealed: None,
                    zsh_marker: None,
                });
            }
            _ if payload.starts_with("T;") => {
                // Bash names its command after the start mark. Only a command whose text is
                // still unreported takes it; a shell that sent its text with the start keeps it.
                let open = results.pending.as_ref().is_some_and(|p| {
                    p.sealed.is_none()
                        && matches!(p.command.text, Err(Omission::HistoryUnavailable))
                });
                if open {
                    let text = command_text(&payload[2..]);
                    results.reserve_text(text_len(&text));
                    if let Some(pending) = results.pending.as_mut() {
                        pending.command.text = text;
                    }
                }
            }
            "E" => {
                if let Some(pending) = results.pending.as_mut().filter(|p| p.sealed.is_none()) {
                    pending.sealed = pending.seal(&mut self.terminal, received_at);
                }
            }
            "zsh_marker_start" => {
                if let Some(pending) = results.pending.as_mut().filter(|p| p.sealed.is_none()) {
                    pending.zsh_marker = Boundary::at_cursor(&mut self.terminal);
                }
            }
            "zsh_marker_end" => {
                if let Some(pending) = results
                    .pending
                    .as_mut()
                    .filter(|p| p.sealed.is_none() && p.command.input.is_some())
                    && let Some(end) = pending.zsh_marker.take()
                {
                    pending.sealed = Some(pending.seal_at(&mut self.terminal, end, received_at));
                }
            }
            _ if payload.starts_with("D;") => {
                let status = &payload[2..];
                let early_end = status.strip_suffix(";E");
                let (Ok(exit), Some(mut pending)) = (
                    early_end.unwrap_or(status).parse::<i32>(),
                    results.pending.take(),
                ) else {
                    return;
                };
                let Some(seal) = pending.sealed.take().or_else(|| {
                    early_end
                        .is_none()
                        .then(|| pending.seal(&mut self.terminal, received_at))
                        .flatten()
                }) else {
                    return;
                };
                results.next_id += 1;
                results.finish(Finished {
                    command: pending.command,
                    id: results.next_id,
                    exit,
                    seal,
                });
            }
            _ => {}
        }
    }

    pub(super) fn validate_command_ranges(&mut self) {
        let results = &mut self.command_results;
        results.finished.retain(|item| {
            let keep = item.seal.unchanged(&self.terminal, &item.command);
            if !keep {
                results.retained_command_bytes -= text_len(&item.command.text);
            }
            keep
        });
        if let Some(pending) = self.command_results.pending.as_mut()
            && pending
                .sealed
                .as_ref()
                .is_some_and(|seal| !seal.unchanged(&self.terminal, &pending.command))
        {
            self.command_results.pending = None;
        }
    }

    pub(super) fn refresh_command_ranges(&mut self) {
        self.command_results.reflow_after_alternate = false;
        for item in &mut self.command_results.finished {
            item.seal
                .capture_writable(&mut self.terminal, &item.command);
        }
        if let Some(pending) = self.command_results.pending.as_mut()
            && let Some(sealed) = pending.sealed.as_mut()
        {
            sealed.capture_writable(&mut self.terminal, &pending.command);
        }
    }

    pub(crate) fn command_results(&self, query: Query) -> Reply {
        let available = self.command_results.pending.is_none()
            && matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary));
        let results = self
            .command_results
            .finished
            .iter()
            .rev()
            .filter(|_| available);
        match query {
            Query::List => Reply::List(
                results
                    .filter(|item| item.seal.unchanged(&self.terminal, &item.command))
                    .filter_map(|item| item.measure(&self.terminal).map(|(meta, _)| meta))
                    .collect(),
            ),
            Query::Copy { id, part } => results
                .filter(|item| id.is_none_or(|id| id == item.id))
                .find(|item| item.seal.unchanged(&self.terminal, &item.command))
                .and_then(|item| item.copy(&self.terminal, part))
                .map_or(Reply::Unavailable, |mut copy| {
                    if let Some(key) = &self.command_results.key
                        && copy.text.contains(key)
                    {
                        copy.text = copy.text.replace(key, "***");
                    }
                    Reply::Copy(Box::new(copy))
                }),
        }
    }
}

impl Results {
    pub(super) fn is_enrolled(&self) -> bool {
        self.key.is_some()
    }

    fn reserve_text(&mut self, incoming: usize) {
        if self.retained_command_bytes + incoming <= PANE_COMMAND_BYTES {
            return;
        }
        // Preserve output and metadata when old command text ages out.
        for item in &mut self.finished {
            let text = &mut item.command.text;
            if let Ok(exact) = text {
                self.retained_command_bytes -= exact.len();
                *text = Err(Omission::PaneBudget);
            }
            if self.retained_command_bytes + incoming <= PANE_COMMAND_BYTES {
                break;
            }
        }
    }

    fn finish(&mut self, item: Finished) {
        let bytes = text_len(&item.command.text);
        self.reserve_text(bytes);
        if self.finished.len() >= super::MAX_PROMPTS
            && let Some(old) = self.finished.pop_front()
        {
            self.retained_command_bytes -= text_len(&old.command.text);
        }
        self.retained_command_bytes += bytes;
        self.finished.push_back(item);
    }
}

impl Pending {
    fn seal(&self, terminal: &mut Terminal<'static>, received_at: Instant) -> Option<Seal> {
        let end = Boundary::at_cursor(terminal)?;
        Some(self.seal_at(terminal, end, received_at))
    }

    fn seal_at(
        &self,
        terminal: &mut Terminal<'static>,
        end: Boundary,
        received_at: Instant,
    ) -> Seal {
        let mut seal = Seal {
            end,
            elapsed_ms: received_at
                .saturating_duration_since(self.started)
                .as_millis() as u64,
            writable: Writable::Unverified,
        };
        seal.capture_writable(terminal, &self.command);
        seal
    }
}

struct OutputRange {
    start: Coordinate,
    last: Coordinate,
}

impl OutputRange {
    fn lines(&self, terminal: &Terminal<'static>) -> Option<usize> {
        // Visual rows joined by a soft wrap are one logical line, including blank hard lines.
        let mut lines = 1;
        for y in self.start.y..self.last.y {
            let at = Point::Screen(Coordinate { x: 0, y });
            let row = terminal.grid_ref(at).ok()?.row().ok()?;
            lines += usize::from(!row.is_wrapped().ok()?);
        }
        Some(lines)
    }

    fn full_text(&self, terminal: &Terminal<'static>, lines: usize) -> Option<String> {
        let mut text = self.text(terminal)?;
        let missing = lines.saturating_sub(text.lines().count());
        if missing != 0 {
            let terminator = usize::from(!text.is_empty() && !text.ends_with('\n'));
            text.extend(std::iter::repeat_n('\n', missing + terminator));
        }
        Some(text)
    }

    fn text(&self, terminal: &Terminal<'static>) -> Option<String> {
        let selection = Selection::new(
            terminal,
            terminal.grid_ref(Point::Screen(self.start)).ok()?,
            terminal.grid_ref(Point::Screen(self.last)).ok()?,
            false,
        );
        format_text(terminal, selection, Format::Plain, true).ok()
    }
}

impl Seal {
    fn bounds(
        &self,
        command: &Command,
        cols: u16,
    ) -> Option<(Option<Coordinate>, Coordinate, Option<OutputRange>)> {
        let end = self.end.position()?;
        let output_start = command
            .start
            .as_ref()
            .and_then(Boundary::position)
            .map(|at| {
                if at.x == cols && at.y < end.y {
                    Coordinate { x: 0, y: at.y + 1 }
                } else {
                    at
                }
            });
        let start = output_start.unwrap_or(Coordinate { x: 0, y: 0 });
        let last = if end.x == 0 && end.y > start.y {
            Coordinate {
                x: cols - 1,
                y: end.y - 1,
            }
        } else {
            Coordinate {
                x: end.x.saturating_sub(1),
                y: end.y,
            }
        };
        let output = ((start.y, start.x) < (end.y, end.x)).then_some(OutputRange { start, last });
        Some((output_start, end, output))
    }

    fn capture_writable(&mut self, terminal: &mut Terminal<'static>, command: &Command) {
        self.writable = (|| {
            let (_, _, range) = self.bounds(command, terminal.cols().ok()?)?;
            let Some(mut range) = range else {
                return Some(Writable::Immutable);
            };
            let top = active_top(terminal)?;
            if range.last.y < top {
                return Some(Writable::Immutable);
            }
            if range.start.y < top {
                range.start = Coordinate { x: 0, y: top };
            }
            let text = range.full_text(terminal, range.lines(terminal)?)?;
            let start = terminal.track_grid_ref(Point::Screen(range.start)).ok()?;
            Some(Writable::Tail(start, text))
        })()
        .unwrap_or_default();
    }

    fn unchanged(&self, terminal: &Terminal<'static>, command: &Command) -> bool {
        let Some((_, _, range)) = terminal
            .cols()
            .ok()
            .and_then(|cols| self.bounds(command, cols))
        else {
            return false;
        };
        let (pin, expected) = match &self.writable {
            Writable::Immutable => return true,
            Writable::Unverified => return false,
            Writable::Tail(pin, text) => (pin, text),
        };
        let Some(mut range) = range else {
            return false;
        };
        let start = locate(pin);
        if let Some(start) = start {
            if (start.y, start.x) > (range.last.y, range.last.x) {
                return false;
            }
            range.start = start;
        }
        range
            .lines(terminal)
            .and_then(|lines| range.full_text(terminal, lines))
            .is_some_and(|text| {
                if start.is_some() {
                    text == *expected
                } else {
                    expected.ends_with(&text)
                }
            })
    }
}

fn active_top(terminal: &Terminal<'static>) -> Option<u32> {
    Some(
        terminal
            .scrollbar()
            .ok()?
            .total
            .saturating_sub(u64::from(terminal.rows().ok()?)) as u32,
    )
}

impl Finished {
    fn measure(&self, terminal: &Terminal<'static>) -> Option<(ResultMeta, Option<OutputRange>)> {
        let cols = terminal.cols().ok()?;
        let (output_start, end, output) = self.seal.bounds(&self.command, cols)?;
        let row = self.command.input.as_ref().and_then(locate).map(|at| at.y);
        let output_lines = match &output {
            Some(range) => range.lines(terminal)?,
            None => 0,
        };
        let last_row = output.as_ref().map_or_else(
            || {
                row.map_or(end.y, |_| {
                    if end.x == 0 {
                        end.y.saturating_sub(1)
                    } else {
                        end.y
                    }
                })
            },
            |range| range.last.y,
        );
        let first_row = self.command.prompt.as_ref().and_then(locate).map(|at| at.y);
        let meta = ResultMeta {
            id: self.id,
            exit: self.exit,
            elapsed_ms: self.seal.elapsed_ms,
            first_row,
            last_row,
            command_row: row,
            free_from_col: row.and_then(|row| free_from(terminal, row, cols)),
            output_start: output_start.map(Position::from),
            output_end: end.into(),
            output_lines,
            command_lines: self
                .command
                .text
                .as_deref()
                .ok()
                .map(|s| s.split('\n').count()),
            command_unavailable: self.command.text.as_ref().err().copied(),
            beginning_gone: output_start.is_none(),
        };
        Some((meta, output))
    }

    fn copy(&self, terminal: &Terminal<'static>, part: Part) -> Option<Copied> {
        let (result, output) = self.measure(terminal)?;
        let output_text = || match &output {
            Some(range) => range.full_text(terminal, result.output_lines),
            None => Some(String::new()),
        };
        let command = self.command.text.as_deref().ok();
        let command_lines = result.command_lines.unwrap_or_default();
        let (text, lines) = match part {
            Part::Output => (output_text()?, result.output_lines),
            Part::Command => (command?.to_owned(), command_lines),
            Part::Both if result.output_lines == 0 => (command?.to_owned(), command_lines),
            Part::Both => (
                format!("{}\n{}", command?, output_text()?),
                command_lines + result.output_lines,
            ),
        };
        let beginning_gone = result.beginning_gone && !matches!(part, Part::Command);
        Some(Copied {
            result,
            text,
            lines,
            beginning_gone,
            untrusted_transcript: true,
        })
    }
}

/// Only the tail after the rightmost occupied/styled cell can take chrome. This checks current
/// terminal cells, so a right prompt, wide-cell tail, or later redraw reserves its own space.
fn free_from(terminal: &Terminal<'static>, row: u32, cols: u16) -> Option<u16> {
    for x in (0..cols).rev() {
        let cell = terminal
            .grid_ref(Point::Screen(Coordinate { x, y: row }))
            .ok()?
            .cell()
            .ok()?;
        if cell.has_text().ok()?
            || cell.has_styling().ok()?
            || cell.wide().ok()? != CellWide::Narrow
        {
            return Some(x + 1);
        }
    }
    Some(0)
}

// The private handoff redraws the viewport, so remember pins relative to that replay.
type CarriedPin = (u16, u32);

fn carried_pin(pin: &TrackedGridRef<'static>) -> Option<CarriedPin> {
    let at = pin.point(Space::Viewport).ok()??;
    Some((at.x, at.y))
}

#[derive(Default, Deserialize, Serialize)]
struct CarriedResults {
    next_id: u64,
    captured_ms: u64,
    prompt: Option<CarriedPin>,
    input: Option<CarriedPin>,
    pending: Option<(Command<CarriedPin>, u64, Option<Seal<CarriedPin>>)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    zsh_marker: Option<Boundary<CarriedPin>>,
    finished: Vec<Finished<CarriedPin>>,
}

fn restore_pin(terminal: &mut Terminal<'static>, &(x, y): &CarriedPin) -> Option<Pin> {
    track(terminal, Coordinate { x, y })
}

impl<A> Command<A> {
    fn with_pins<B>(&self, mut map: impl FnMut(&A) -> Option<B>) -> Command<B> {
        Command {
            prompt: self.prompt.as_ref().and_then(&mut map),
            input: self.input.as_ref().and_then(&mut map),
            text: self.text.clone(),
            start: self.start.as_ref().and_then(|b| b.with_pin(map)),
        }
    }
}

impl<A> Boundary<A> {
    fn with_pin<B>(&self, map: impl FnOnce(&A) -> Option<B>) -> Option<Boundary<B>> {
        Some(Boundary {
            cell: map(&self.cell)?,
            after: self.after,
        })
    }
}

impl<A> Seal<A> {
    fn with_pin<B>(&self, map: impl FnOnce(&A) -> Option<B>) -> Option<Seal<B>> {
        Some(Seal {
            end: self.end.with_pin(map)?,
            elapsed_ms: self.elapsed_ms,
            writable: Writable::Unverified,
        })
    }
}

impl Seal {
    fn carry(&self, terminal: &Terminal<'static>, command: &Command) -> Option<Seal<CarriedPin>> {
        self.unchanged(terminal, command).then_some(())?;
        self.with_pin(carried_pin)
    }
}

impl Seal<CarriedPin> {
    fn restore(&self, terminal: &mut Terminal<'static>, command: &Command) -> Option<Seal> {
        let mut seal = self.with_pin(|at| restore_pin(terminal, at))?;
        seal.capture_writable(terminal, command);
        Some(seal)
    }
}

fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl VtEngine {
    pub(crate) fn command_results_handoff(&self) -> serde_json::Value {
        let results = &self.command_results;
        if !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary)) {
            return serde_json::to_value(CarriedResults {
                next_id: results.next_id,
                ..Default::default()
            })
            .unwrap_or_default();
        }
        let captured_ms = wall_ms();
        let pending = results.pending.as_ref().and_then(|pending| {
            // The replay cannot locate a running command and cursor below a scrolled viewport.
            let bar = self.terminal.scrollbar().ok()?;
            (bar.offset + bar.len == bar.total).then_some(())?;
            let sealed = match &pending.sealed {
                Some(seal) => Some(seal.carry(&self.terminal, &pending.command)?),
                None => None,
            };
            Some((
                pending.command.with_pins(carried_pin),
                pending.started.elapsed().as_millis() as u64,
                sealed,
            ))
        });
        let finished = results
            .finished
            .iter()
            .filter_map(|item| {
                Some(Finished {
                    command: item.command.with_pins(carried_pin),
                    seal: item.seal.carry(&self.terminal, &item.command)?,
                    id: item.id,
                    exit: item.exit,
                })
            })
            .collect();
        serde_json::to_value(CarriedResults {
            next_id: results.next_id,
            captured_ms,
            prompt: results.prompt.as_ref().and_then(carried_pin),
            input: results.input.as_ref().and_then(carried_pin),
            pending,
            zsh_marker: results
                .pending
                .as_ref()
                .and_then(|p| p.zsh_marker.as_ref())
                .and_then(|mark| mark.with_pin(carried_pin)),
            finished,
        })
        .unwrap_or_default()
    }

    pub(crate) fn restore_command_results(&mut self, value: serde_json::Value) {
        let Ok(state) = serde_json::from_value::<CarriedResults>(value) else {
            return;
        };
        let results = &mut self.command_results;
        results.next_id = state.next_id;
        results.prompt = state
            .prompt
            .and_then(|at| restore_pin(&mut self.terminal, &at));
        results.input = state
            .input
            .and_then(|at| restore_pin(&mut self.terminal, &at));
        for Finished {
            command,
            seal,
            id,
            exit,
        } in state.finished
        {
            let command = command.with_pins(|at| restore_pin(&mut self.terminal, at));
            if let Some(seal) = seal.restore(&mut self.terminal, &command) {
                results.finish(Finished {
                    command,
                    seal,
                    id,
                    exit,
                });
            }
        }
        results.pending = state.pending.and_then(|(command, elapsed_ms, sealed)| {
            let command = command.with_pins(|at| restore_pin(&mut self.terminal, at));
            let sealed = match sealed {
                Some(seal) => Some(seal.restore(&mut self.terminal, &command)?),
                None => None,
            };
            let now = Instant::now();
            let elapsed_ms = elapsed_ms.saturating_add(wall_ms().saturating_sub(state.captured_ms));
            let started = now
                .checked_sub(Duration::from_millis(elapsed_ms))
                .unwrap_or(now);
            results.reserve_text(text_len(&command.text));
            Some(Pending {
                command,
                started,
                sealed,
                zsh_marker: state
                    .zsh_marker
                    .and_then(|mark| mark.with_pin(|at| restore_pin(&mut self.terminal, at))),
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::api::Engine;

    fn feed(engine: &mut VtEngine, bytes: &[u8]) {
        let mut input = std::str::from_utf8(bytes).unwrap();
        while let Some((before, rest)) = input.split_once("\x1b]7503;") {
            let (frame, after) = rest.split_once('\x07').unwrap();
            engine.feed(before.as_bytes());
            if let Some(payload) = frame.strip_prefix("fixture;") {
                engine.command_report(payload, Instant::now());
            }
            input = after;
        }
        engine.feed(input.as_bytes());
    }

    fn result(engine: &VtEngine) -> Copied {
        match engine.command_results(Query::Copy {
            id: None,
            part: Part::Output,
        }) {
            Reply::Copy(copy) => *copy,
            _ => panic!("command output unavailable"),
        }
    }

    #[test]
    fn command_results_keep_immutable_output_reexposed_by_an_alternate_resize() {
        let mut engine = VtEngine::new(40, 5).unwrap();
        engine.enable_command_results("fixture".into());
        feed(
            &mut engine,
            b"\x1b]7503;fixture;C;old\x07old output\r\n\x1b]7503;fixture;D;0\x07",
        );
        engine.feed("scroll past\r\n".repeat(12).as_bytes());
        engine.resize(40, 6).unwrap();
        assert_eq!(result(&engine).text, "old output");
        engine.feed(b"\x1b[?1049h");
        engine.resize(40, 20).unwrap();
        engine.feed(b"\x1b[?1049l");
        assert_eq!(result(&engine).text, "old output");
    }

    #[test]
    fn command_results_handoff_omits_running_range_below_the_replay() {
        let mut engine = VtEngine::new(40, 5).unwrap();
        engine.enable_command_results("fixture".into());
        engine.feed("old screen line\r\n".repeat(30).as_bytes());
        feed(&mut engine, b"\x1b]7503;fixture;C;command\x07");
        engine.scroll(crate::engine::api::Scroll::Top);
        assert!(engine.command_results_handoff()["pending"].is_null());
        engine.scroll(crate::engine::api::Scroll::Bottom);
        assert!(!engine.command_results_handoff()["pending"].is_null());
    }

    #[test]
    fn command_results_check_rows_exposed_by_an_alternate_resize_before_later_writes() {
        let mut engine = VtEngine::new(40, 5).unwrap();
        engine.enable_command_results("fixture".into());
        feed(&mut engine, b"\x1b]7503;fixture;C;command\x07");
        let expected: Vec<_> = (0..16).map(|i| format!("line {i}")).collect();
        feed(&mut engine, expected.join("\r\n").as_bytes());
        feed(&mut engine, b"\r\n\x1b]7503;fixture;D;0\x07");
        assert_eq!(result(&engine).text, expected.join("\n"));
        engine.feed(b"\x1b[?1049h");
        engine.resize(40, 17).unwrap();
        // Restore primary and change a row that was in scrollback before the resize.
        engine.feed(b"\x1b[?1049l\x1b[1;1Hchanged");
        assert!(matches!(
            engine.command_results(Query::Copy {
                id: None,
                part: Part::Output
            }),
            Reply::Unavailable
        ));
    }

    #[test]
    fn command_results_survive_resize_while_alternate_screen_is_active() {
        let mut engine = VtEngine::new(40, 12).unwrap();
        engine.enable_command_results("fixture".into());
        let text = format!("{}界TAIL", "x".repeat(39));
        feed(&mut engine, b"\x1b]7503;fixture;C;command\x07");
        feed(
            &mut engine,
            format!("{text}\r\n\x1b]7503;fixture;D;0\x07").as_bytes(),
        );
        assert_eq!(result(&engine).text, text);
        engine.feed(b"\x1b[?1049h");
        engine.resize(63, 18).unwrap();
        engine.resize(31, 10).unwrap();
        engine.feed(b"\x1b[?1049l");
        assert_eq!(result(&engine).text, text);
    }

    #[test]
    fn private_boundaries_supply_status_and_geometry_without_changing_screen_text() {
        let mut engine = VtEngine::new(50, 10).unwrap();
        engine.enable_command_results("fixture".into());
        feed(&mut engine,
            b"\x1b]7503;fixture;A\x07first\r\n$ \x1b]133;B\x07false\x1b[49G!\r\n\x1b]7503;fixture;C;false\x07",
        );
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
        feed(
            &mut engine,
            b"\x1b]133;D;0\x07\x1b]7503;other;D;0\x07red\r\n\r\nlast\r\n",
        );
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
        feed(&mut engine, b"\x1b]7503;fixture;D;1\x07");
        let copied = result(&engine);
        assert_eq!(copied.text, "red\n\nlast");
        assert_eq!(copied.result.exit, 1);
        assert_eq!(copied.result.first_row, Some(0));
        assert_eq!(copied.result.command_row, Some(1));
        assert_eq!(copied.result.free_from_col, Some(49));
        assert_eq!(copied.result.output_start.unwrap().row, 2);
        assert_eq!(copied.result.last_row, 4);
        assert_eq!(copied.result.output_lines, 3);
        assert_eq!(copied.result.command_lines, Some(1));
        assert!(
            engine
                .history_text(0, 10, false, true)
                .unwrap()
                .0
                .contains("red\n\nlast")
        );
        feed(&mut engine, b"\x1b[?1049h");
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
        feed(&mut engine, b"\x1b[?1049l");
        assert_eq!(result(&engine).text, "red\n\nlast");
    }

    #[test]
    fn command_results_zsh_withholds_output_without_a_prompt_end_mark() {
        let mut engine = VtEngine::new(50, 10).unwrap();
        engine.enable_command_results("fixture".into());
        feed(
            &mut engine,
            b"\x1b]7503;fixture;A\x07\x1b]7503;fixture;C;run\x07output\r\n\x1b]7503;fixture;zsh_marker_start\x07",
        );
        feed(
            &mut engine,
            b"%\r \r\x1b]7503;fixture;zsh_marker_end\x07\x1b]7503;fixture;D;0;E\x07",
        );
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
    }

    #[test]
    fn retained_result_keeps_all_lines_and_reports_a_pruned_prefix() {
        use std::fmt::Write as _;

        let mut output = String::new();
        for n in 1..=10_000 {
            write!(output, "line {n}\r\n").unwrap();
        }

        for (budget, pruned) in [(10_000_000, false), (100_000, true)] {
            let mut engine = VtEngine::with_scrollback(60, 10, budget).unwrap();
            engine.enable_command_results("fixture".into());
            feed(&mut engine, b"\x1b]7503;fixture;C;run\x07");
            for chunk in output.as_bytes().chunks(8192) {
                feed(&mut engine, chunk);
            }
            feed(&mut engine, b"\x1b]7503;fixture;D;0\x07");
            let copied = result(&engine);
            assert_eq!(copied.beginning_gone, pruned);
            assert_eq!(copied.lines, copied.text.lines().count());
            assert_eq!(copied.text.lines().last(), Some("line 10000"));
            if pruned {
                assert!(copied.lines < 10_000);
                assert_ne!(copied.text.lines().next(), Some("line 1"));
            } else {
                assert_eq!(copied.lines, 10_000);
                assert_eq!(copied.text.lines().next(), Some("line 1"));
            }
        }
    }

    #[test]
    fn overwritten_live_cells_do_not_become_an_earlier_commands_output() {
        let mut engine = VtEngine::new(80, 24).unwrap();
        engine.enable_command_results("fixture".into());
        feed(
            &mut engine,
            b"\x1b]7503;fixture;C;old\x07old output\r\n\x1b]7503;fixture;D;0\x07",
        );
        assert_eq!(result(&engine).text, "old output");
        feed(&mut engine, b"\x1b[1Anew output");
        assert!(matches!(
            engine.command_results(Query::Copy {
                id: Some(1),
                part: Part::Output
            }),
            Reply::Unavailable
        ));
    }

    #[test]
    fn pending_command_withholds_older_output() {
        let mut engine = VtEngine::new(80, 24).unwrap();
        engine.enable_command_results("fixture".into());
        feed(
            &mut engine,
            b"\x1b]7503;fixture;C;old\x07old output\r\n\x1b]7503;fixture;D;0\x07",
        );
        assert_eq!(result(&engine).text, "old output");
        feed(&mut engine, b"\x1b]7503;fixture;C;new\x07");
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
        feed(&mut engine, b"new output\r\n\x1b]7503;fixture;D;0\x07");
        assert_eq!(result(&engine).text, "new output");
        engine.resize(80, 26).unwrap();
        assert_eq!(result(&engine).text, "new output");
    }

    #[test]
    fn legacy_prompt_marks_keep_navigation_without_inventing_a_result() {
        let mut engine = VtEngine::new(80, 24).unwrap();
        engine.enable_command_results("fixture".into());
        feed(
            &mut engine,
            b"\x1b]133;A\x07$ \x1b]133;B\x07false\r\n\x1b]133;C\x07\x1b]133;D;1\x07",
        );
        let screen = engine.screen().unwrap();
        assert_eq!(screen.last_exit, Some(1));
        assert_eq!(screen.marks[0].exit, Some(1));
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
    }

    #[test]
    fn empty_result_and_exact_margin_output_are_distinct() {
        let mut engine = VtEngine::new(8, 10).unwrap();
        engine.enable_command_results("fixture".into());
        feed(
            &mut engine,
            b"\x1b]7503;fixture;C;%3A\x07\x1b]7503;fixture;D;0\x07",
        );
        assert_eq!(result(&engine).lines, 0);
        feed(
            &mut engine,
            b"\x1b]7503;fixture;C;%3A\x07abcdefgh\x1b]7503;fixture;D;0\x07",
        );
        assert_eq!(result(&engine).text, "abcdefgh");
        assert_eq!(result(&engine).lines, 1);
    }

    #[test]
    fn command_result_keeps_blank_rows_and_survives_reflow() {
        let mut engine = VtEngine::new(8, 10).unwrap();
        engine.enable_command_results("fixture".into());
        feed(
            &mut engine,
            b"\x1b]7503;fixture;C;test\x07\r\n\x1b]7503;fixture;D;0\x07",
        );
        assert_eq!(result(&engine).lines, 1);
        assert_eq!(result(&engine).text, "\n");
        feed(&mut engine, b"\x1b]7503;fixture;C;test\x07");
        feed(&mut engine, "abcdefg界界\r\n\r\n".as_bytes());
        engine.resize(13, 15).unwrap();
        feed(&mut engine, b"\x1b]7503;fixture;D;0\x07");
        for (cols, rows) in [(13, 15), (6, 8), (16, 16)] {
            engine.resize(cols, rows).unwrap();
            let copied = result(&engine);
            assert_eq!(copied.lines, 2);
            assert_eq!(copied.text, "abcdefg界界\n\n");
        }
    }

    #[test]
    fn command_result_seal_and_receive_time_survive_viewport_handoff() {
        let mut old = VtEngine::new(80, 24).unwrap();
        old.enable_command_results("fixture".into());
        let start = Instant::now();
        old.command_report("C;first", start);
        old.feed(b"previous\r\n");
        old.command_report("D;0", start);
        old.command_report("C;!history", start);
        old.feed(b"partial");
        old.command_report("E", start + Duration::from_millis(35));
        old.feed(b"%\r\nside effect\r\n");
        old.command_report("E", start + Duration::from_millis(45));

        let mut new = VtEngine::new(80, 24).unwrap();
        new.enable_command_results("fixture".into());
        new.feed(old.history_replay().unwrap().text.as_bytes());
        new.restore_command_results(old.command_results_handoff());
        new.command_report("D;10", start + Duration::from_millis(55));

        let copied = result(&new);
        assert_eq!(copied.result.id, 2);
        assert_eq!(copied.result.elapsed_ms, 35);
        assert_eq!(copied.result.exit, 10);
        assert_eq!(copied.text, "partial");
        assert_eq!(
            copied.result.command_unavailable,
            Some(Omission::HistoryUnavailable)
        );
        assert!(copied.untrusted_transcript);
        assert!(
            matches!(new.command_results(Query::Copy { id: Some(1), part: Part::Output }), Reply::Copy(c) if c.text == "previous")
        );
    }

    #[test]
    fn a_later_command_text_fills_an_unreported_one_but_never_replaces_a_reported_one() {
        let mut engine = VtEngine::new(80, 24).unwrap();
        engine.enable_command_results("fixture".into());
        let now = Instant::now();
        engine.command_report("C;!history", now);
        engine.command_report("T;echo%20hi", now);
        engine.command_report("T;other", now);
        engine.feed(b"hi\r\n");
        engine.command_report("D;0", now);
        engine.command_report("C;first", now);
        engine.command_report("T;second", now);
        engine.command_report("D;0", now);
        engine.command_report("T;late", now);
        let text = |id| match engine.command_results(Query::Copy {
            id: Some(id),
            part: Part::Command,
        }) {
            Reply::Copy(c) => c.text,
            _ => String::new(),
        };
        assert_eq!(text(1), "echo hi");
        assert_eq!(text(2), "first");
    }

    #[test]
    fn command_result_keeps_output_when_command_text_exceeds_the_budget() {
        let mut engine = VtEngine::new(80, 24).unwrap();
        engine.enable_command_results("fixture".into());
        let command = format!("C;{}", "x".repeat(MAX_COMMAND_BYTES));
        for _ in 0..(PANE_COMMAND_BYTES / MAX_COMMAND_BYTES + 1) {
            engine.command_report(&command, Instant::now());
            engine.feed(b"ok\r\n");
            engine.command_report("D;0", Instant::now());
        }
        assert_eq!(
            engine.command_results.retained_command_bytes,
            PANE_COMMAND_BYTES
        );
        assert!(
            matches!(engine.command_results(Query::Copy { id: Some(1), part: Part::Output }), Reply::Copy(c) if c.text == "ok" && c.result.command_unavailable == Some(Omission::PaneBudget))
        );
        engine.command_report(&(command + "x"), Instant::now());
        engine.command_report("D;0", Instant::now());
        assert_eq!(
            result(&engine).result.command_unavailable,
            Some(Omission::TooLong)
        );
    }
}
