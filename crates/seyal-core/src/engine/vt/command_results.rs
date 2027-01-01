//! Keep shell-reported boundaries on the primary screen as it scrolls and reflows.

use std::{collections::VecDeque, time::Instant};

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{
    ActiveScreen, CellWide, Coordinate, Format, Point, Selection, Space, Terminal, TrackedGridRef,
    VtEngine, engine_impl::format_text,
};

#[derive(Clone, Copy, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Part {
    #[default]
    Output,
    Command,
    Both,
}

#[derive(Serialize)]
pub(crate) struct ResultMeta {
    id: u64,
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
    result: ResultMeta,
    pub text: String,
    lines: usize,
    beginning_gone: bool,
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
}

struct Boundary {
    cell: TrackedGridRef<'static>,
    after: bool,
}

struct Pending {
    prompt: Option<TrackedGridRef<'static>>,
    input: Option<TrackedGridRef<'static>>,
    text: Option<String>,
    start: Boundary,
    started: Instant,
}

struct Finished {
    command: Pending,
    id: u64,
    end: Boundary,
    exit: i32,
    elapsed_ms: u64,
    tail: Option<CompletedTail>,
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
        let at = cursor(terminal)?;
        let after = terminal.is_cursor_pending_wrap().ok()?;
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

    pub(super) fn command_report(&mut self, report: &str) {
        let results = &mut self.command_results;
        let Some((key, payload)) = report.split_once(';') else {
            return;
        };
        if !results
            .key
            .as_ref()
            .is_some_and(|want| crate::private::ct_eq(want.as_bytes(), key.as_bytes()))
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
                results.pending = Some(Pending {
                    prompt: results.prompt.take(),
                    input: results.input.take(),
                    text: super::marks::decode(&payload[2..]).filter(|text| !text.is_empty()),
                    start,
                    started: Instant::now(),
                });
            }
            _ if payload.starts_with("D;") => {
                let Ok(exit) = payload[2..].parse::<i32>() else {
                    return;
                };
                let (Some(command), Some(end)) = (
                    results.pending.take(),
                    Boundary::at_cursor(&mut self.terminal),
                ) else {
                    return;
                };
                results.next_id += 1;
                let elapsed_ms = command.started.elapsed().as_millis() as u64;
                results.finished.retain(|item| item.end.cell.has_value());
                if results.finished.len() >= super::MAX_PROMPTS {
                    results.finished.pop_front();
                }
                let mut item = Finished {
                    command,
                    id: results.next_id,
                    end,
                    exit,
                    elapsed_ms,
                    tail: None,
                };
                let Some(tail) = item.capture_tail(&mut self.terminal) else {
                    return;
                };
                item.tail = tail;
                results.finished.push_back(item);
            }
            _ => {}
        }
    }

    pub(super) fn command_result_grid_changed(&mut self) {
        // VT reflow or extra rows can move formerly immutable scrollback onto the writable
        // primary screen, beyond the portion verified at completion.
        self.command_results.finished.clear();
    }

    pub(crate) fn command_results(&self, query: Query) -> Reply {
        let primary = self.command_results.pending.is_none()
            && matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary));
        let results = self.command_results.finished.iter().rev().filter(|item| {
            primary && item.end.cell.has_value() && item.tail_unchanged(&self.terminal)
        });
        match query {
            Query::List => Reply::List(
                results
                    .filter_map(|item| item.measure(&self.terminal).map(|(meta, _)| meta))
                    .collect(),
            ),
            Query::Copy { id, part } => results
                .filter(|item| id.is_none_or(|id| id == item.id))
                .take(1)
                .find_map(|item| item.copy(&self.terminal, part))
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

/// Programs can rewrite cells on the active screen after a command completes. Verify that
/// portion before reading it again. Rows already in scrollback cannot be written by the PTY.
struct CompletedTail {
    start: Boundary,
    digest: [u8; 32],
}

impl Finished {
    fn bounds(&self, cols: u16) -> Option<(Option<Coordinate>, Coordinate, Option<OutputRange>)> {
        let end = self.end.position()?;
        let output_start = self.command.start.position().map(|at| {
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

    fn capture_tail(&self, terminal: &mut Terminal<'static>) -> Option<Option<CompletedTail>> {
        let (_, _, Some(mut range)) = self.bounds(terminal.cols().ok()?)? else {
            return Some(None);
        };
        let top = terminal
            .scrollbar()
            .ok()?
            .total
            .checked_sub(u64::from(terminal.rows().ok()?))?;
        let top = u32::try_from(top).ok()?;
        if range.last.y < top {
            return Some(None);
        }
        if range.start.y < top {
            range.start = Coordinate { x: 0, y: top };
        }
        let digest = Sha256::digest(range.text(terminal)?.as_bytes()).into();
        let start = Boundary {
            cell: track(
                terminal,
                Coordinate {
                    y: range.start.y - top,
                    ..range.start
                },
            )?,
            after: false,
        };
        Some(Some(CompletedTail { start, digest }))
    }

    fn tail_unchanged(&self, terminal: &Terminal<'static>) -> bool {
        let Some(tail) = &self.tail else { return true };
        let Some(start) = tail.start.position() else {
            return false;
        };
        let Some((_, _, Some(mut range))) = terminal.cols().ok().and_then(|cols| self.bounds(cols))
        else {
            return false;
        };
        range.start = start;
        range
            .text(terminal)
            .is_some_and(|text| <[u8; 32]>::from(Sha256::digest(text.as_bytes())) == tail.digest)
    }

    fn measure(&self, terminal: &Terminal<'static>) -> Option<(ResultMeta, Option<OutputRange>)> {
        let cols = terminal.cols().ok()?;
        let (output_start, end, output) = self.bounds(cols)?;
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
            elapsed_ms: self.elapsed_ms,
            first_row,
            last_row,
            command_row: row,
            free_from_col: row.and_then(|row| free_from(terminal, row, cols)),
            output_start: output_start.map(Position::from),
            output_end: end.into(),
            output_lines,
            command_lines: self.command.text.as_ref().map(|s| s.split('\n').count()),
            beginning_gone: output_start.is_none(),
        };
        Some((meta, output))
    }

    fn copy(&self, terminal: &Terminal<'static>, part: Part) -> Option<Copied> {
        let (result, output) = self.measure(terminal)?;
        let output_text = || match &output {
            Some(range) => range.text(terminal),
            None => Some(String::new()),
        };
        let command = self.command.text.as_deref();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::api::Engine;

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
    fn private_boundaries_supply_status_and_geometry_without_changing_screen_text() {
        let mut engine = VtEngine::new(50, 10).unwrap();
        engine.enable_command_results("fixture".into());
        engine.feed(
            b"\x1b]7503;fixture;A\x07first\r\n$ \x1b]133;B\x07false\x1b[49G!\r\n\x1b]7503;fixture;C;false\x07",
        );
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
        engine.feed(b"\x1b]133;D;0\x07\x1b]7503;other;D;0\x07red\r\n\r\nlast\r\n");
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
        engine.feed(b"\x1b]7503;fixture;D;1\x07");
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
        engine.feed(b"\x1b[?1049h");
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
        engine.feed(b"\x1b[?1049l");
        assert_eq!(result(&engine).text, "red\n\nlast");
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
            engine.feed(b"\x1b]7503;fixture;C;run\x07");
            for chunk in output.as_bytes().chunks(8192) {
                engine.feed(chunk);
            }
            engine.feed(b"\x1b]7503;fixture;D;0\x07");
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
        engine.feed(b"\x1b]7503;fixture;C;old\x07old output\r\n\x1b]7503;fixture;D;0\x07");
        assert_eq!(result(&engine).text, "old output");
        engine.feed(b"\x1b[1Anew output");
        assert!(matches!(
            engine.command_results(Query::Copy {
                id: Some(1),
                part: Part::Output
            }),
            Reply::Unavailable
        ));
    }

    #[test]
    fn pending_command_and_grid_changes_withhold_older_output() {
        let mut engine = VtEngine::new(80, 24).unwrap();
        engine.enable_command_results("fixture".into());
        engine.feed(b"\x1b]7503;fixture;C;old\x07old output\r\n\x1b]7503;fixture;D;0\x07");
        assert_eq!(result(&engine).text, "old output");
        engine.feed(b"\x1b]7503;fixture;C;new\x07");
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
        engine.feed(b"new output\r\n\x1b]7503;fixture;D;0\x07");
        assert_eq!(result(&engine).text, "new output");
        engine.resize(80, 26).unwrap();
        assert!(
            matches!(engine.command_results(Query::List), Reply::List(rows) if rows.is_empty())
        );
    }

    #[test]
    fn legacy_prompt_marks_keep_navigation_without_inventing_a_result() {
        let mut engine = VtEngine::new(80, 24).unwrap();
        engine.enable_command_results("fixture".into());
        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07false\r\n\x1b]133;C\x07\x1b]133;D;1\x07");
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
        engine.feed(b"\x1b]7503;fixture;C;%3A\x07\x1b]7503;fixture;D;0\x07");
        assert_eq!(result(&engine).lines, 0);
        engine.feed(b"\x1b]7503;fixture;C;%3A\x07abcdefgh\x1b]7503;fixture;D;0\x07");
        assert_eq!(result(&engine).text, "abcdefgh");
        assert_eq!(result(&engine).lines, 1);
    }
}
