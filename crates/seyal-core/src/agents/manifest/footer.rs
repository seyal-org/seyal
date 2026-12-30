//! Approval queue evidence below a menu and above the active composer. Rows are newest first.

use serde::{Deserialize, Serialize};

use super::{InputProfile, collapse, input::BoxedComposer, markers_hit};

const MAX_EDITOR_ROWS: usize = 12;
const MAX_QUEUE_ROWS: u8 = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FooterCount {
    /// Physical rows above the last nonblank line for a fixed footer.
    #[serde(default)]
    pub offset: u8,
    pub menu_footer: String,
    pub prefix: String,
    pub suffix: String,
    /// Scan up from the rendered box across at most this many queued items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_rows: Option<u8>,
}

impl FooterCount {
    pub(super) fn valid_position(&self, tail: usize) -> bool {
        self.queue_rows
            .map_or(usize::from(self.offset) + 1 < tail, |rows| {
                (1..=MAX_QUEUE_ROWS).contains(&rows)
            })
    }

    /// None is no current menu, false is a nearby menu with insufficient evidence for keys.
    pub(super) fn match_tail(
        &self,
        tail: &str,
        input: &InputProfile,
        markers: &[String],
    ) -> Option<bool> {
        let rows: Vec<_> = tail
            .lines()
            .map(str::trim)
            .skip_while(|row| row.is_empty())
            .collect();
        let menu = self.menu_footer.to_lowercase();
        let prefix = self.prefix.to_lowercase();
        let suffix = self.suffix.to_lowercase();
        let count = |row: &str| positive_number(row.strip_prefix(&prefix)?.strip_suffix(&suffix)?);
        let Some(queue_rows) = self.queue_rows else {
            let at = usize::from(self.offset);
            return (count(rows.get(at)?).is_some() && rows.get(at + 1)?.contains(&menu))
                .then_some(true);
        };
        let bound = usize::from(queue_rows);
        let upper = composer_top(&rows, input);
        let (from, through) = upper.map_or((1, MAX_EDITOR_ROWS + bound + 3), |top| {
            (top + 1, top + bound + 2)
        });
        let menu_row = (from..=through.min(rows.len().saturating_sub(1)))
            .find(|&row| rows[row].contains(&menu))?;
        let menu_rows = input
            .rendered_cursor
            .as_ref()
            .and_then(|spec| spec.boxed.as_ref())
            .and_then(|boxed| bounded_menu(&rows, menu_row, boxed));
        if let Some(menu_rows) = menu_rows {
            let fragments: Vec<_> = menu_rows.iter().rev().map(|row| collapse(row)).collect();
            if !markers_hit(
                markers,
                (
                    &menu_rows.join("\n"),
                    &fragments.join(""),
                    &fragments.join(" "),
                ),
            ) {
                return None;
            }
        }

        let exact = menu_rows.is_some()
            && upper.is_some_and(|top| {
                let Some(header) = menu_row.checked_sub(1).filter(|&row| row > top) else {
                    return false;
                };
                let items = &rows[top + 1..header];
                count(rows[header]) == Some(items.len())
                    && !items.is_empty()
                    && items.iter().rev().enumerate().all(|(i, row)| {
                        let Some((number, summary)) = row.split_once(". ") else {
                            return false;
                        };
                        positive_number(number) == Some(i + 2) && !summary.trim().is_empty()
                    })
            });
        Some(exact)
    }
}

/// Bound rule markers to the current dialog. An older menu must not supply its selected row.
fn bounded_menu<'a>(
    rows: &'a [&str],
    footer: usize,
    boxed: &BoxedComposer,
) -> Option<&'a [&'a str]> {
    let [nw, ne, sw, se] = boxed.corners;
    if !rows[footer].starts_with(sw) || !rows[footer].ends_with(se) {
        return None;
    }
    let header = (footer + 1..rows.len())
        .find(|&i| !rows[i].starts_with(boxed.side) || !rows[i].ends_with(boxed.side))?;
    (rows[header].starts_with(nw) && rows[header].ends_with(ne)).then_some(&rows[footer..=header])
}

fn positive_number(text: &str) -> Option<usize> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<usize>().ok().filter(|&count| count > 0)
}

/// Verify the visible frame by its corners, top rule and contiguous side rails. Text
/// recordings and live viewports share this check, including a box extended for a multiline draft.
fn composer_top(rows: &[&str], input: &InputProfile) -> Option<usize> {
    let spec = input.rendered_cursor.as_ref()?;
    let boxed = spec.boxed.as_ref()?;
    let [nw, ne, sw, se] = boxed.corners;
    let lower = rows.first()?;
    if !lower.starts_with(sw) || !lower.ends_with(se) {
        return None;
    }
    let sides = rows[1..]
        .iter()
        .take(MAX_EDITOR_ROWS + 1)
        .take_while(|row| row.starts_with(boxed.side) && row.ends_with(boxed.side))
        .count();
    if !(usize::from(boxed.rows)..=MAX_EDITOR_ROWS).contains(&sides) {
        return None;
    }
    let top = rows.get(sides + 1)?;
    let body = top.strip_prefix(nw)?.strip_suffix(ne)?;
    spec.separators
        .iter()
        .any(|separator| body.starts_with(separator) && body.ends_with(separator))
        .then_some(sides + 1)
}
