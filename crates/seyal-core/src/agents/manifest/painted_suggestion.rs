//! A prompt suggestion whose first glyph is drawn as a block cursor (#670).

use seyal_protocol::screen::{FAINT, Screen};

use super::InputProfile;

/// Recognize the newest framed composer above its footer. The provider draws the first glyph
/// with the composer's colors swapped, and dims the rest with SGR faint or a profile color.
pub(super) fn find(screen: &Screen, profile: &InputProfile) -> Option<(usize, String)> {
    let hint = profile.painted_suggestion.as_ref()?;
    if screen.cursor.is_some() || screen.scroll.offset != 0 {
        return None;
    }
    let footer = screen
        .rows
        .iter()
        .rposition(|row| row.iter().any(|cell| !cell.text.trim().is_empty()))?;
    let row = footer.checked_sub(2)?;
    let before = row.checked_sub(1)?;
    if (before..=footer).any(|y| screen.wrapped.get(y).copied().unwrap_or(false)) {
        return None;
    }
    let mut encoded_border = [0; 4];
    let border: &str = hint.border.encode_utf8(&mut encoded_border);
    for y in [before, row + 1] {
        let rule = &screen.rows[y];
        if rule.len() != usize::from(screen.cols)
            || rule.len() < 8
            || rule
                .iter()
                .any(|cell| cell.text != border || cell.flags != 0)
        {
            return None;
        }
    }
    let cells = &screen.rows[row];
    let [mark, gap, first, remainder @ ..] = cells.as_slice() else {
        return None;
    };
    if mark.flags != 0
        || !profile.marks.contains(&mark.text)
        || gap.flags != 0
        || !gap.text.trim().is_empty()
        || gap.fg != mark.fg
        || gap.bg != mark.bg
        || first.flags != 0
        || first.text.trim().is_empty()
        || first.fg != mark.bg
        || first.bg != mark.fg
        || mark.fg == mark.bg
    {
        return None;
    }
    let last = remainder
        .iter()
        .rposition(|cell| !cell.text.trim().is_empty())?;
    let tail = &remainder[..=last];
    let style = &tail[0];
    let dimmed = style.flags == FAINT && style.fg == mark.fg;
    let dedicated_color =
        style.flags == 0 && hint.plain_foreground == Some(style.fg) && style.fg != mark.fg;
    if !(dimmed || dedicated_color)
        || style.bg != mark.bg
        || tail
            .iter()
            .any(|cell| cell.flags != style.flags || cell.bg != style.bg || cell.fg != style.fg)
    {
        return None;
    }
    let mut text = first.text.clone();
    for cell in tail {
        text.push_str(if cell.text.is_empty() {
            " "
        } else {
            &cell.text
        });
    }
    Some((row, text))
}
