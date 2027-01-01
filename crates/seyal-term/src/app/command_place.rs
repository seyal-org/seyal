//! Where the time and the copy buttons of a finished command may sit. They are drawn over the
//! terminal, so they go only on cells that hold no text: on the command's own line when its right
//! side is free (a right prompt takes it), else on another line of that command's prompt, else on
//! the line just above the prompt. When no line has room, nothing is drawn.

use seyal_protocol::screen::Screen;

/// Rows to try, best first: the command's own line, then the lines of its prompt above it (a
/// two-line prompt has a free line on top), then the line above the prompt.
pub(super) fn candidates(first: i64, command: i64) -> Vec<i64> {
    let command = command.max(first);
    let mut rows: Vec<i64> = (first..=command).rev().collect();
    rows.push(first - 1);
    rows
}

/// A cell that shows nothing: no text, and the pane's own background.
fn blank(screen: &Screen, row: usize, col: usize) -> bool {
    !under_image(screen, row, col)
        && screen
            .rows
            .get(row)
            .and_then(|cells| cells.get(col))
            .is_some_and(|cell| cell.text.trim().is_empty() && cell.bg == screen.background)
}

/// An inline image covers the cell: the buttons never go over a picture.
fn under_image(screen: &Screen, row: usize, col: usize) -> bool {
    let (row, col) = (row as i64, col as i64);
    screen.images.iter().any(|i| {
        (i64::from(i.row)..i64::from(i.row) + i64::from(i.rows)).contains(&row)
            && (i64::from(i.col)..i64::from(i.col) + i64::from(i.cols)).contains(&col)
    })
}

/// The first row of `rows` (in the view) where the last `cells` columns and one more column
/// before them are blank, with that first column. The cursor's own row is never used.
pub(super) fn place(screen: &Screen, rows: &[i64], cells: usize) -> Option<(usize, usize)> {
    let cols = usize::from(screen.cols);
    // One blank column before the widget keeps it from touching text, and from sitting on the
    // spacer half of a wide glyph that starts just before it.
    let from = cols.checked_sub(cells + 1)?;
    let cursor_row = screen.cursor.map(|c| usize::from(c.y));
    rows.iter().find_map(|&row| {
        let row = usize::try_from(row)
            .ok()
            .filter(|r| *r < screen.rows.len())?;
        (Some(row) != cursor_row && (from..cols).all(|col| blank(screen, row, col)))
            .then_some((row, from + 1))
    })
}

/// Whether the whole rows `rows` (in the view) show nothing: every cell blank, no picture over
/// one, and neither the cursor nor the line being typed in among them. A full-screen program
/// repaints what it likes, so it never has a free band.
pub(super) fn band_free(screen: &Screen, rows: std::ops::Range<usize>) -> bool {
    if screen.alt_screen || screen.mouse || rows.is_empty() || rows.end > screen.rows.len() {
        return false;
    }
    let typing = [screen.cursor, screen.input_start]
        .into_iter()
        .flatten()
        .map(|c| usize::from(c.y));
    if typing.into_iter().any(|row| rows.contains(&row)) {
        return false;
    }
    rows.into_iter()
        .all(|row| (0..usize::from(screen.cols)).all(|col| blank(screen, row, col)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use seyal_protocol::screen::Cell;

    fn screen(lines: &[&str], cols: u16) -> Screen {
        let rows = lines
            .iter()
            .map(|line| {
                let mut cells: Vec<Cell> = line
                    .chars()
                    .map(|c| Cell {
                        text: c.to_string(),
                        ..Cell::default()
                    })
                    .collect();
                cells.resize(usize::from(cols), Cell::default());
                cells
            })
            .collect();
        Screen {
            cols,
            rows,
            ..Screen::default()
        }
    }

    #[test]
    fn a_free_right_side_of_the_command_line_is_used() {
        let s = screen(&["$ git pull", "Already up to date."], 40);
        assert_eq!(place(&s, &candidates(0, 0), 20), Some((0, 20)));
    }

    #[test]
    fn a_right_prompt_sends_the_widget_to_a_free_line_of_the_prompt() {
        let s = screen(
            &[
                "~/shop main                 ok 3s",
                "$ git pull          12:00",
                "out",
            ],
            40,
        );
        // Own line taken on the right; the line above it (first line of the prompt) is taken too.
        assert_eq!(place(&s, &candidates(0, 1), 20), None);
        // A line of the prompt that is free is taken.
        let s = screen(&["~/shop main", "$ git pull          12:00", "out"], 40);
        assert_eq!(place(&s, &candidates(0, 1), 20), Some((0, 20)));
    }

    #[test]
    fn the_line_above_the_prompt_is_the_last_resort_and_none_is_an_answer() {
        let s = screen(&["", "$ git pull          12:00"], 40);
        assert_eq!(place(&s, &candidates(1, 1), 20), Some((0, 20)));
        let s = screen(
            &["old output goes all the way across the line", "$ cmd"],
            44,
        );
        assert_eq!(place(&s, &candidates(1, 1), 24), Some((1, 20)));
        let s = screen(
            &[
                "old output goes all the way across the line",
                "$ cmd x ~~~~~~~~~~~~~~~~~~~",
            ],
            44,
        );
        assert_eq!(place(&s, &candidates(1, 1), 24), None);
        assert_eq!(place(&s, &candidates(1, 1), 60), None);
    }

    #[test]
    fn a_colour_filled_blank_cell_is_not_free_and_the_cursor_row_is_never_used() {
        let mut s = screen(&["$ x"], 30);
        s.rows[0][28].bg = seyal_protocol::screen::Rgb(9, 9, 9);
        assert_eq!(place(&s, &[0], 10), None);
        let mut s = screen(&["$ x"], 30);
        s.cursor = Some(seyal_protocol::screen::Cursor { x: 3, y: 0 });
        assert_eq!(place(&s, &[0], 10), None);
    }

    #[test]
    fn a_cell_under_an_inline_image_is_not_free() {
        let mut s = screen(&["$ x", "next"], 30);
        s.images.push(seyal_protocol::screen::ImagePlacement {
            id: 1,
            generation: 1,
            col: 24,
            row: 0,
            x_offset: 0,
            y_offset: 0,
            width: 60,
            height: 20,
            cols: 4,
            rows: 1,
            source: [0, 0, 60, 20],
            z: 0,
        });
        assert_eq!(place(&s, &[0], 10), None);
        assert_eq!(place(&s, &[0, 1], 10), Some((1, 20)));
    }

    #[test]
    fn a_band_is_free_only_when_every_cell_of_it_is_blank_and_nobody_types_in_it() {
        let mut s = screen(&["$ x", "text", "", "", ""], 20);
        assert!(band_free(&s, 2..5));
        assert!(!band_free(&s, 1..5));
        assert!(!band_free(&s, 3..6), "past the last row");
        s.cursor = Some(seyal_protocol::screen::Cursor { x: 0, y: 3 });
        assert!(!band_free(&s, 2..5), "the cursor's line");
        s.cursor = None;
        s.input_start = Some(seyal_protocol::screen::Cursor { x: 2, y: 4 });
        assert!(!band_free(&s, 2..5), "the line being typed in");
        s.input_start = None;
        s.alt_screen = true;
        assert!(!band_free(&s, 2..5), "a full-screen program");
    }

    #[test]
    fn rows_outside_the_view_are_skipped() {
        let s = screen(&["$ x"], 30);
        assert_eq!(place(&s, &[-3, 5], 10), None);
        assert_eq!(place(&s, &[-3, 0], 10), Some((0, 20)));
    }
}
