//! Where an agent's input line is and what on it is a person's unsent draft (#374).
//!
//! The data is a kind's `input` profile (the shared `generic` one fills what a kind leaves
//! out). The input line is the row the cursor is on, followed upwards over soft-wrapped rows. It
//! counts only if it starts, after any box border, with one of the profile's marks. Faint (dim)
//! cells are never a draft: agent CLIs show a placeholder or a suggested prompt that way. Text
//! matching one of the profile's placeholders is not a draft either.

use serde::{Deserialize, Serialize};

use seyal_protocol::screen::{FAINT, Screen, WIDE};

/// Cap on each list of an input profile and on every string in it.
pub(super) const MAX_ITEMS: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputProfile {
    /// The input line begins with one of these (after a border). Without any, the screen cannot
    /// say where the input is.
    #[serde(default)]
    pub marks: Vec<String>,
    /// Box-drawing characters trimmed from both ends of the line before the mark is looked for.
    #[serde(default)]
    pub borders: Vec<String>,
    /// Text the input line starts with (lower-case compare) while the cursor is at its start: a
    /// hint, not a draft. Dimmed text needs no entry here.
    #[serde(default)]
    pub placeholders: Vec<String>,
}

impl InputProfile {
    /// Fields this profile leaves empty come from `base`.
    pub(super) fn over(&self, base: &InputProfile) -> InputProfile {
        let pick = |own: &Vec<String>, other: &Vec<String>| {
            if own.is_empty() {
                other.clone()
            } else {
                own.clone()
            }
        };
        InputProfile {
            marks: pick(&self.marks, &base.marks),
            borders: pick(&self.borders, &base.borders),
            placeholders: pick(&self.placeholders, &base.placeholders),
        }
    }

    pub(super) fn validate(&self) -> Result<(), &'static str> {
        for list in [&self.marks, &self.borders, &self.placeholders] {
            if list.len() > MAX_ITEMS
                || list
                    .iter()
                    .any(|s| s.len() > 64 || s.chars().any(char::is_control))
            {
                return Err("bad input profile");
            }
        }
        // A blank or one-character placeholder would turn every draft into a hint.
        if self
            .placeholders
            .iter()
            .any(|p| p.trim().chars().count() < 3)
            || self
                .marks
                .iter()
                .chain(&self.borders)
                .any(|s| s.trim().is_empty())
        {
            return Err("bad input profile");
        }
        Ok(())
    }
}

/// What the screen says about a person's unsent text on the input line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draft {
    /// Text a person typed is on the input line.
    Present,
    /// The input line is there and empty (or shows only a hint).
    Absent,
    /// The screen does not show an input line this profile knows.
    Unknown,
}

/// How far from the bottom the input line is looked for when the cursor does not show it.
const SCAN_ROWS: usize = 12;

/// Reads the input line of `screen` with `profile`.
pub fn read_draft(screen: &Screen, profile: &InputProfile) -> Draft {
    input_line(screen, profile).0
}

/// The verdict and the text on the input line (the draft, or the hint, without the mark).
///
/// The line is the row the cursor is on, followed upwards over soft-wrapped rows. When the cursor
/// is hidden, or is not on a row that starts with a mark, the newest row in view that starts
/// with one is the input line.
pub fn input_line(screen: &Screen, profile: &InputProfile) -> (Draft, String) {
    if screen.scroll.offset != 0 {
        return (Draft::Unknown, String::new());
    }
    if let Some(cursor) = screen.cursor
        && let Some(found) = from_row(screen, profile, cursor.y as usize, Some(cursor.x as usize))
    {
        return found;
    }
    let last = screen.rows.len();
    for row in (last.saturating_sub(SCAN_ROWS)..last).rev() {
        if let Some(found) = from_row(screen, profile, row, None) {
            return found;
        }
    }
    (Draft::Unknown, String::new())
}

/// The input line only when the cursor itself is on it (a visible cursor on a row that starts
/// with a mark): the strongest reading, used where a wrong guess would refuse an answer.
pub fn cursor_line(screen: &Screen, profile: &InputProfile) -> Option<(Draft, String)> {
    if screen.scroll.offset != 0 {
        return None;
    }
    let cursor = screen.cursor?;
    from_row(screen, profile, cursor.y as usize, Some(cursor.x as usize))
}

fn from_row(
    screen: &Screen,
    profile: &InputProfile,
    mut row: usize,
    cursor_x: Option<usize>,
) -> Option<(Draft, String)> {
    if row >= screen.rows.len() {
        return None;
    }
    loop {
        let cells = &screen.rows[row];
        let text = row_text(cells);
        let line = trim_borders(&text, &profile.borders);
        if let Some(rest) = profile
            .marks
            .iter()
            .find_map(|m| line.strip_prefix(m.as_str()))
        {
            let rest = rest.trim();
            let low = rest.to_lowercase();
            // A placeholder is shown with the cursor at the start of the box; text the person
            // typed has the cursor after it. Where the cursor is not known, the pattern decides.
            let at_start = cursor_x.is_none_or(|x| x <= lead_cells(cells, profile));
            let hint = at_start
                && profile
                    .placeholders
                    .iter()
                    .any(|p| low.starts_with(&p.to_lowercase()));
            let draft = if rest.is_empty() || hint {
                Draft::Absent
            } else {
                Draft::Present
            };
            return Some((draft, rest.to_string()));
        }
        // A long draft wraps: the mark is on the row the line began on.
        if row > 0 && screen.wrapped.get(row - 1).copied().unwrap_or(false) {
            row -= 1;
        } else {
            return None;
        }
    }
}

/// Cells before the text proper: blanks, borders and the mark.
fn lead_cells(row: &[seyal_protocol::screen::Cell], profile: &InputProfile) -> usize {
    let lead = |c: &str| {
        c.trim().is_empty()
            || profile
                .borders
                .iter()
                .chain(&profile.marks)
                .any(|m| m.contains(c))
    };
    row.iter().take_while(|c| lead(&c.text)).count()
}

/// The row's text without its faint cells.
fn row_text(row: &[seyal_protocol::screen::Cell]) -> String {
    let mut text = String::new();
    let mut skip_spacer = false;
    for cell in row {
        if std::mem::take(&mut skip_spacer) && cell.text.is_empty() {
            continue;
        }
        skip_spacer = cell.flags & WIDE != 0;
        if cell.flags & FAINT == 0 {
            text.push_str(if cell.text.is_empty() {
                " "
            } else {
                &cell.text
            });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use seyal_protocol::screen::Cell;

    #[test]
    fn row_text_keeps_plain_spaces_and_skips_wide_spacers_and_faint_cells() {
        let cell = |text: &str, flags| Cell {
            text: text.into(),
            flags,
            ..Default::default()
        };
        let row = vec![
            cell("❯", 0),
            cell("", 0),
            cell("界", WIDE),
            cell("", 0),
            cell("Try", FAINT),
            cell("", 0),
            cell("\"", 0),
        ];
        assert_eq!(row_text(&row), "❯ 界 \"");
    }
}

fn trim_borders<'a>(line: &'a str, borders: &[String]) -> &'a str {
    let mut s = line.trim();
    loop {
        let before = s;
        for b in borders {
            s = s.strip_prefix(b.as_str()).unwrap_or(s).trim_start();
            s = s.strip_suffix(b.as_str()).unwrap_or(s).trim_end();
        }
        if s == before {
            return s;
        }
    }
}
