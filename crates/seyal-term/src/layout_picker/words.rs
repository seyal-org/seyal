//! Wording of the layout pictures: what each one says, cut into whole lines that fit its width.

use crate::app::kit::{self, Weight};

/// The most lines a title or a description may take inside a picture.
pub(super) const MAX_LINES: usize = 2;

/// The sentence for a picture whose panes would be narrower than 50 letters. The same words are
/// drawn and said to a screen reader.
pub(super) fn too_narrow(columns: u64) -> String {
    format!("Panes would be {columns} letters wide")
}

/// `text` in at most `max` lines no wider than `width` at `size`, broken at spaces. A line that
/// is still too wide (one long word) is cut with an ellipsis.
pub(super) fn lines(text: &str, width: f32, size: f32, weight: Weight, max: usize) -> Vec<String> {
    let fits = |line: &str| kit::text_width_w(line, size, weight) <= width;
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    for word in text.split_whitespace() {
        let joined = if row.is_empty() {
            word.to_owned()
        } else {
            format!("{row} {word}")
        };
        if fits(&joined) || row.is_empty() {
            row = joined;
        } else {
            rows.push(std::mem::replace(&mut row, word.to_owned()));
        }
    }
    if !row.is_empty() {
        rows.push(row);
    }
    if rows.len() > max {
        rows.truncate(max);
        if let Some(last) = rows.last_mut() {
            last.push('\u{2026}');
        }
    }
    rows.into_iter()
        .map(|line| kit::fit_end(&line, size, weight, width))
        .collect()
}
