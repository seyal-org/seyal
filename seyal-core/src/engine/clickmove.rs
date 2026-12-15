//! Click-to-move-cursor: how many cursor keys take the text cursor of the shell's command line to
//! a clicked cell. Pure over a screen, so it is tested without a shell.
//!
//! The command line is what the shell marked (OSC 133;B) up to the end of its text; it spans the
//! rows joined by soft wrap. Each unit the editor steps over is one grapheme cluster: a wide
//! character is one unit over two cells, and a run of blank cells made by a tab is one unit per
//! tab stop.

use super::api::{Cell, Row, Screen, WIDE};

/// Most keys one click sends.
pub const MAX_STEPS: i32 = 4096;
const TAB: u16 = 8;

/// Keys to send: negative is Left, positive Right. `None` when a click there is not on the command
/// line (a program has the screen or the mouse, no marked prompt, output rows, the prompt's own
/// text, other rows).
pub fn steps(screen: &Screen, x: u16, y: u16) -> Option<i32> {
    if screen.alt_screen || screen.mouse {
        return None;
    }
    let (start, cursor) = (screen.input_start?, screen.cursor?);
    let (r0, c0) = (usize::from(start.y), start.x);
    let (cx, cy) = (cursor.x, usize::from(cursor.y));
    let y = usize::from(y);
    if cy < r0 || (cy == r0 && cx < c0) || cy >= screen.rows.len() || x >= screen.cols {
        return None;
    }
    // Earlier rows must flow into the cursor's row: a real line break ends the command line.
    if (r0..cy).any(|r| !screen.wrapped.get(r).copied().unwrap_or(false)) {
        return None;
    }
    let mut last = cy;
    while screen.wrapped.get(last).copied().unwrap_or(false) && last + 1 < screen.rows.len() {
        last += 1;
    }
    if y < r0 || y > last || (y == r0 && x < c0) {
        return None;
    }
    let units = units(screen, r0, c0, last, cx, cy);
    let before = |p: (usize, u16)| units.iter().filter(|u| (u.row, u.end) <= p).count() as i32;
    let delta = before((y, x)) - before((cy, cx));
    Some(delta.clamp(-MAX_STEPS, MAX_STEPS))
}

struct Unit {
    row: usize,
    end: u16,
}

fn units(screen: &Screen, r0: usize, c0: u16, last: usize, cx: u16, cy: usize) -> Vec<Unit> {
    let mut out = Vec::new();
    for r in r0..=last {
        let row: &Row = &screen.rows[r];
        let from = if r == r0 { c0 } else { 0 };
        let to = if r < last {
            screen.cols
        } else {
            let text_end = row
                .iter()
                .rposition(|c| !c.text.is_empty())
                .map_or(0, |i| i + 1) as u16;
            // The cursor may sit just past the text.
            text_end.max(if r == cy { cx } else { 0 }).max(from)
        };
        let to = to.min(row.len() as u16);
        let mut col = from;
        while col < to {
            let cell: &Cell = &row[usize::from(col)];
            if !cell.text.is_empty() {
                col += if cell.flags & WIDE != 0 { 2 } else { 1 };
                out.push(Unit { row: r, end: col });
                continue;
            }
            // A blank run: tabs skip cells without writing them.
            let run = col;
            let mut stop = col;
            while stop < to && row[usize::from(stop)].text.is_empty() {
                stop += 1;
            }
            let skipped_head = r < last
                && stop == screen.cols
                && screen
                    .rows
                    .get(r + 1)
                    .and_then(|n| n.first())
                    .is_some_and(|c| c.flags & WIDE != 0);
            if skipped_head {
                stop -= 1;
            }
            let mut at = run;
            while at < stop {
                let next = ((at / TAB + 1) * TAB).min(stop);
                // A run that is not a whole tab (cursor movement) is stepped cell by cell.
                let step = if next - at == TAB || next == stop && stop % TAB == 0 {
                    next
                } else {
                    at + 1
                };
                at = step;
                out.push(Unit { row: r, end: at });
            }
            col = stop.max(col + 1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::api::{Cell, Cursor};

    fn cell(t: &str) -> Cell {
        Cell {
            text: t.into(),
            ..Default::default()
        }
    }

    fn row(cols: usize, text: &str) -> Row {
        let mut r: Row = Vec::new();
        for ch in text.chars() {
            let mut c = cell(&ch.to_string());
            if ch.len_utf8() > 2 {
                c.flags = WIDE;
                r.push(c);
                r.push(cell(""));
            } else {
                r.push(c);
            }
        }
        r.resize(cols, cell(""));
        r
    }

    fn screen(rows: &[&str], wrapped: &[bool], start: (u16, u16), cursor: (u16, u16)) -> Screen {
        Screen {
            cols: 10,
            rows: rows.iter().map(|t| row(10, t)).collect(),
            wrapped: wrapped.to_vec(),
            cursor: Some(Cursor {
                x: cursor.0,
                y: cursor.1,
            }),
            input_start: Some(Cursor {
                x: start.0,
                y: start.1,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn counts_cells_left_and_right_of_the_cursor() {
        // "$ hello" with the cursor after the text.
        let s = screen(&["$ hello"], &[false], (2, 0), (7, 0));
        assert_eq!(steps(&s, 4, 0), Some(-3));
        assert_eq!(steps(&s, 2, 0), Some(-5));
        assert_eq!(steps(&s, 9, 0), Some(0), "past the end is the end");
        // After an edit the cursor is in the middle.
        let s = screen(&["$ hello"], &[false], (2, 0), (4, 0));
        assert_eq!(steps(&s, 6, 0), Some(2));
        assert_eq!(steps(&s, 9, 0), Some(3));
        assert_eq!(steps(&s, 3, 0), Some(-1));
    }

    #[test]
    fn prompt_text_output_and_programs_are_left_alone() {
        let s = screen(&["out", "$ hello"], &[false, false], (2, 1), (7, 1));
        assert_eq!(steps(&s, 1, 0), None, "output row");
        assert_eq!(steps(&s, 1, 1), None, "prompt text");
        let mut alt = s.clone();
        alt.alt_screen = true;
        assert_eq!(steps(&alt, 4, 1), None);
        let mut mouse = s.clone();
        mouse.mouse = true;
        assert_eq!(steps(&mouse, 4, 1), None);
        let mut unmarked = s;
        unmarked.input_start = None;
        assert_eq!(steps(&unmarked, 4, 1), None);
    }

    #[test]
    fn wide_characters_are_one_step_and_wrapped_rows_continue() {
        // "$ a漢b" : the wide character covers two cells.
        let s = screen(&["$ a漢b"], &[false], (2, 0), (6, 0));
        assert_eq!(steps(&s, 2, 0), Some(-3), "a");
        assert_eq!(steps(&s, 3, 0), Some(-2), "left cell of the wide glyph");
        assert_eq!(steps(&s, 4, 0), Some(-2), "right cell of the wide glyph");
        assert_eq!(steps(&s, 5, 0), Some(-1), "b");
        // A command wrapping over three rows; the cursor is at its end.
        let s = screen(
            &["$ abcdefgh", "ijklmnopqr", "stu"],
            &[true, true, false],
            (2, 0),
            (3, 2),
        );
        assert_eq!(steps(&s, 0, 1), Some(-13), "row 1 col 0");
        assert_eq!(steps(&s, 5, 0), Some(-18));
        assert_eq!(steps(&s, 0, 2), Some(-3));
        let s = screen(
            &["$ abcdefgh", "ijklmnopqr", "stu"],
            &[true, true, false],
            (2, 0),
            (0, 1),
        );
        assert_eq!(
            steps(&s, 1, 2),
            Some(11),
            "cursor on an earlier row, click later"
        );
    }

    #[test]
    fn a_tab_is_one_step_not_one_per_cell() {
        // "$ a<tab>b": a at col 2, blank cells 3..8, b at col 8.
        let mut r = row(12, "$ a");
        r[8] = cell("b");
        let mut s = screen(&["x"], &[false], (2, 0), (9, 0));
        s.cols = 12;
        s.rows = vec![r];
        assert_eq!(steps(&s, 8, 0), Some(-1), "b");
        assert_eq!(steps(&s, 5, 0), Some(-2), "inside the tab");
        assert_eq!(steps(&s, 2, 0), Some(-3));
    }

    #[test]
    fn a_line_break_inside_the_command_ends_it() {
        let s = screen(&["$ ab", "> cd"], &[false, false], (2, 0), (4, 1));
        assert_eq!(steps(&s, 3, 0), None);
    }
}
