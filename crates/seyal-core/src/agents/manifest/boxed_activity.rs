//! A live spinner, mode row, and steering hint around a boxed editor.

use serde::{Deserialize, Serialize};
use seyal_protocol::screen::Screen;

use super::{Draft, InputProfile, input::RenderedComposer};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxedActivity {
    pub mode_prefix: String,
    pub interrupt_suffix: String,
    pub hint: String,
}

/// Display text cannot prove the terminal styling, but must still have the complete frame.
pub(super) fn frame(rows: &[&str], profile: &InputProfile) -> Option<(usize, usize)> {
    let activity = profile.boxed_activity.as_ref()?;
    let spec = profile.rendered_cursor.as_ref()?;
    let boxed = spec.boxed.as_ref()?;
    let end = rows.iter().rposition(|row| !row.trim().is_empty())?;
    if spec.footer.is_empty() || !rows[end].contains(&spec.footer) {
        return None;
    }
    let lower = end.checked_sub(usize::from(spec.footer_rows))?;
    let upper = lower.checked_sub(usize::from(boxed.rows) + 1)?;
    let [nw, ne, sw, se] = boxed.corners;
    let top = rows[upper].trim().strip_prefix(nw)?.strip_suffix(ne)?;
    let bottom = rows[lower].trim().strip_prefix(sw)?.strip_suffix(se)?;
    if !spec.separators.iter().any(|s| {
        top.starts_with(s) && top.ends_with(s) && bottom.starts_with(s) && bottom.ends_with(s)
    }) {
        return None;
    }
    let editor = rows[upper + 1]
        .trim()
        .strip_prefix(boxed.side)?
        .strip_suffix(boxed.side)?
        .trim();
    if !profile.marks.iter().any(|mark| {
        editor
            .strip_prefix(mark)
            .is_some_and(|text| text.trim_start() == activity.hint)
    }) {
        return None;
    }
    let spinner = upper.checked_sub(3)?;
    let text = rows[spinner].trim();
    if !rows[upper - 1]
        .trim_start()
        .starts_with(&activity.mode_prefix)
        || !rows[upper - 2].trim().is_empty()
        || !text.starts_with(|glyph| matches!(glyph, '\u{2801}'..='\u{28ff}'))
        || !text
            .strip_suffix(&activity.interrupt_suffix)
            .is_some_and(|label| label.chars().skip(1).any(|ch| !ch.is_whitespace()))
    {
        return None;
    }
    Some((spinner, upper))
}

pub(super) fn is_painted(
    screen: &Screen,
    start: usize,
    spinner: usize,
    upper: usize,
    profile: &InputProfile,
    editor: &RenderedComposer,
) -> bool {
    if editor.upper_separator != start + upper || editor.draft.0 != Draft::Absent {
        return false;
    }
    let spinner = screen.rows[start + spinner]
        .iter()
        .find(|cell| !cell.text.trim().is_empty());
    let mark = screen.rows[editor.upper_separator + 1]
        .iter()
        .find(|cell| profile.marks.contains(&cell.text));
    matches!((spinner, mark), (Some(spinner), Some(mark))
        if spinner.flags == 0 && spinner.fg == mark.fg && spinner.bg == mark.bg)
}
