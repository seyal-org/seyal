//! Where an agent's input line is and what on it is a person's unsent draft (#374).
//!
//! The data is a kind's `input` profile (the shared `generic` one fills what a kind leaves
//! out). The input line is the row the cursor is on, followed upwards over soft-wrapped rows. It
//! counts only if it starts, after any box border, with one of the profile's marks. Faint (dim)
//! cells are never a draft: agent CLIs show a placeholder or a suggested prompt that way. Text
//! matching one of the profile's placeholders is not a draft either.

use serde::{Deserialize, Serialize};

use seyal_protocol::screen::{FAINT, Screen};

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
    /// Text on the input line (lower-case compare, contains) that is a hint, not a draft.
    #[serde(default)]
    pub placeholders: Vec<String>,
}

impl InputProfile {
    /// Fields this profile leaves empty come from `base`.
    pub(super) fn over(&self, base: &InputProfile) -> InputProfile {
        let pick = |own: &Vec<String>, other: &Vec<String>| {
            if own.is_empty() { other.clone() } else { own.clone() }
        };
        InputProfile {
            marks: pick(&self.marks, &base.marks),
            borders: pick(&self.borders, &base.borders),
            placeholders: pick(&self.placeholders, &base.placeholders),
        }
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        for list in [&self.marks, &self.borders, &self.placeholders] {
            if list.len() > MAX_ITEMS
                || list
                    .iter()
                    .any(|s| s.is_empty() || s.len() > 64 || s.chars().any(char::is_control))
            {
                return Err("bad input profile".into());
            }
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

/// Reads the input line of `screen` with `profile`.
pub fn read_draft(screen: &Screen, profile: &InputProfile) -> Draft {
    if screen.scroll.offset != 0 {
        return Draft::Unknown;
    }
    let Some(cursor) = screen.cursor else {
        return Draft::Unknown;
    };
    let mut row = cursor.y as usize;
    if row >= screen.rows.len() {
        return Draft::Unknown;
    }
    loop {
        let text = row_text(&screen.rows[row]);
        let line = trim_borders(&text, &profile.borders);
        if let Some(rest) = profile
            .marks
            .iter()
            .find_map(|m| line.strip_prefix(m.as_str()))
        {
            let rest = rest.trim();
            let low = rest.to_lowercase();
            let hint = profile
                .placeholders
                .iter()
                .any(|p| low.contains(&p.to_lowercase()));
            return if rest.is_empty() || hint {
                Draft::Absent
            } else {
                Draft::Present
            };
        }
        // A long draft wraps: the mark is on the row the line began on.
        if row > 0 && screen.wrapped.get(row - 1).copied().unwrap_or(false) {
            row -= 1;
        } else {
            return Draft::Unknown;
        }
    }
}

/// The row's text without its faint cells.
fn row_text(row: &[seyal_protocol::screen::Cell]) -> String {
    row.iter()
        .filter(|c| c.flags & FAINT == 0)
        .map(|c| c.text.as_str())
        .collect()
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
