//! Approval queue evidence below a menu and above the active composer. Rows are newest first.

use serde::{Deserialize, Serialize};
use seyal_protocol::screen::{Cell, FAINT, Row, WIDE};

use super::{InputProfile, Rule, collapse, markers_hit, rule_hits, rule_last_hits};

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
    /// Maximum queued items for which the dialog can supply answer keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_rows: Option<u8>,
    /// Text at the beginning of a native numbered item, after its ordinal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_prefix: Option<String>,
}

pub(super) fn matching_rule_keys<'a>(
    rule: &Rule,
    tail: (&str, &str, &str),
    last: Option<&str>,
    input: impl FnOnce() -> &'a InputProfile,
    cells: Option<&[Row]>,
) -> Option<bool> {
    if let Some(footer) = &rule.footer_count {
        // A clipped queue can be current even when the dialog's text has left the viewport.
        let matches = if footer.queue_rows.is_some() {
            rule_last_hits(rule, last)
        } else {
            rule_hits(rule, tail, last)
        };
        return matches
            .then(|| footer.match_tail(tail.0, input(), &rule.contains, cells))
            .flatten();
    }
    rule_hits(rule, tail, last).then_some(true)
}

impl FooterCount {
    pub(super) fn valid_position(&self, tail: usize) -> bool {
        self.queue_rows
            .map_or(usize::from(self.offset) + 1 < tail, |rows| {
                (1..=MAX_QUEUE_ROWS).contains(&rows)
            })
    }

    /// None is no current menu, false is a nearby menu with insufficient evidence for keys.
    fn match_tail(
        &self,
        tail: &str,
        input: &InputProfile,
        markers: &[String],
        cells: Option<&[Row]>,
    ) -> Option<bool> {
        let menu = self.menu_footer.to_lowercase();
        let prefix = self.prefix.to_lowercase();
        let suffix = self.suffix.to_lowercase();
        let count = |row: &str| positive_number(row.strip_prefix(&prefix)?.strip_suffix(&suffix)?);
        let rows: Vec<_> = tail.lines().collect();
        let first = rows.iter().position(|line| !line.trim().is_empty())?;
        let screen = Tail {
            rows: &rows[first..],
            cells,
            skipped: first,
        };
        let Some(bound) = self.queue_rows else {
            let at = usize::from(self.offset);
            return (count(screen.text(at)?).is_some() && screen.text(at + 1)?.contains(&menu))
                .then_some(true);
        };
        let spec = input.rendered_cursor.as_ref()?;
        let boxed = spec.boxed.as_ref()?;
        let [nw, ne, sw, se] = boxed.corners;
        let lower = screen.span(0, sw, se)?;
        let sides = (1..screen.rows.len())
            .take_while(|&i| screen.span(i, boxed.side, boxed.side).is_some())
            .count();
        if sides < usize::from(boxed.rows) {
            return None;
        }
        let top = sides + 1;
        let upper = screen.span(top, nw, ne)?;
        let queue_column = lower.left + usize::from(spec.column);
        let composer_style = screen.edge_style(top, upper.left);
        let composer_exact = lower == upper
            && screen.rail(top, upper, &spec.separators, composer_style)
            && screen.edge_pair(0, lower, composer_style)
            && (1..top).all(|i| screen.sides(i, lower, boxed.side, composer_style));

        let mut at = top + 1;
        let mut items = 0;
        let mut nearest = None;
        let mut numbered = true;
        let mut unwrapped = true;
        let mut native_queue = true;
        let mut queue_aligned = true;
        let mut summaries_match = true;
        let item_prefix = self
            .item_prefix
            .as_ref()
            .map(|prefix| prefix.to_lowercase());
        // The native ordinal is faint. The label and command preview can use
        // different styles.
        let faint_queue_row = |i| {
            let width = screen.text(i).and_then(|line| {
                let (ordinal, _) = line.split_once(". ")?;
                positive_number(ordinal)?;
                Some(ordinal.len() + 2)
            });
            screen.faint_row(i, queue_column, composer_style, width)
        };
        while let Some(row) = screen.text(at) {
            let item = row.split_once(". ").and_then(|(number, summary)| {
                let ordinal = positive_number(number)?;
                (!summary.trim().is_empty()).then_some((ordinal, summary.trim_start()))
            });
            let faint = faint_queue_row(at);
            let Some((ordinal, summary)) = item else {
                // A native summary may wrap. Keep scanning but never authorize its keys.
                if faint && !row.starts_with(&prefix) && !row.contains(&menu) {
                    unwrapped = false;
                    at += 1;
                    continue;
                }
                break;
            };
            let highest = *nearest.get_or_insert(ordinal);
            numbered &= highest.checked_sub(items) == Some(ordinal) && ordinal >= 2;
            native_queue &= faint;
            queue_aligned &= screen.indent(at) == Some(queue_column);
            summaries_match &= item_prefix.as_ref().is_none_or(|prefix| {
                summary
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
            });
            items += 1;
            at += 1;
        }
        let header = screen.text(at).filter(|row| row.starts_with(&prefix));
        let footer = at + usize::from(header.is_some());
        let queue_complete = numbered
            && queue_aligned
            && items > 0
            && nearest == Some(items + 1)
            && header.and_then(count) == Some(items)
            && screen.indent(at) == Some(queue_column);
        let native_header =
            queue_complete && screen.faint_row(at, queue_column, composer_style, None);
        let clipped_queue = footer == screen.rows.len()
            && composer_exact
            && native_queue
            && numbered
            && queue_aligned
            && summaries_match
            && (native_header || (header.is_none() && items >= 2 && item_prefix.is_some()));
        if clipped_queue {
            return Some(false);
        }
        let adjacent = screen.text(footer).is_some_and(|line| line.contains(&menu));
        let footer = if adjacent {
            footer
        } else {
            // A blank or reflowed queue row can interrupt the ordinal scan. Search only
            // through blank or queue-styled rows for its native header and the menu above it.
            (at..screen.rows.len()).find_map(|i| {
                let line = screen.text(i)?;
                (line.starts_with(&prefix)
                    && screen.faint_row(i, queue_column, composer_style, None)
                    && screen.text(i + 1).is_some_and(|line| line.contains(&menu))
                    && (at..i).all(|j| screen.text(j) == Some("") || faint_queue_row(j)))
                .then_some(i + 1)
            })?
        };
        // A quoted frame begins at a different column. A nearby frame with a damaged rail
        // can hold the pane, but can never provide answer keys.
        if screen.indent(footer) != Some(lower.left) {
            return (composer_exact && queue_complete && native_queue).then_some(false);
        }
        let menu_top = (footer + 1..screen.rows.len()).find(|&i| {
            screen
                .raw(i)
                .is_some_and(|row| row.trim_start().starts_with(nw))
        });
        let end = menu_top.unwrap_or(screen.rows.len() - 1);
        let body = &screen.rows[footer..=end];
        let fragments: Vec<_> = body.iter().rev().map(|row| collapse(row)).collect();
        if !markers_hit(
            markers,
            (&body.join("\n"), &fragments.join(""), &fragments.join(" ")),
        ) {
            return (native_queue && queue_complete && menu_top.is_none()).then_some(false);
        }
        if !menu_options_match(body, markers, boxed.side) {
            return Some(false);
        }
        let menu_exact = screen.span(footer, sw, se) == Some(lower)
            && screen.rail(footer, lower, &spec.separators, composer_style)
            && menu_top.is_some_and(|i| {
                screen.span(i, nw, ne) == Some(lower)
                    && screen.rail(i, lower, &spec.separators, composer_style)
                    && (footer + 1..i).all(|j| screen.sides(j, lower, boxed.side, composer_style))
            });
        let queue_exact = queue_complete
            && adjacent
            && unwrapped
            && summaries_match
            && (screen.cells.is_none() || (native_queue && native_header));
        Some(
            composer_exact
                && sides <= MAX_EDITOR_ROWS
                && menu_exact
                && queue_exact
                && items <= usize::from(bound),
        )
    }
}

/// Side-prefixed markers are consecutive option rows nearest the footer. A copy of
/// a selected label elsewhere in the dialog's output cannot authorize that option.
fn menu_options_match(body: &[&str], markers: &[String], side: char) -> bool {
    fn inner(row: &str, side: char) -> Option<&str> {
        Some(
            row.trim()
                .strip_prefix(side)?
                .strip_suffix(side)?
                .trim_end(),
        )
    }
    let mut rows = body
        .iter()
        .skip(1)
        .skip_while(|row| inner(row, side).is_some_and(|text| text.trim().is_empty()));
    markers
        .iter()
        .rev()
        .filter_map(|marker| marker.strip_prefix(side))
        .all(|expected| {
            rows.next()
                .and_then(|row| inner(row, side))
                .is_some_and(|text| text == expected.to_lowercase())
        })
}

fn positive_number(text: &str) -> Option<usize> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<usize>().ok().filter(|&count| count > 0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Span {
    left: usize,
    right: usize,
}

struct Tail<'a> {
    rows: &'a [&'a str],
    cells: Option<&'a [Row]>,
    skipped: usize,
}

impl Tail<'_> {
    fn raw(&self, i: usize) -> Option<&str> {
        self.rows.get(i).copied()
    }

    fn text(&self, i: usize) -> Option<&str> {
        self.raw(i).map(str::trim)
    }

    fn cells(&self, i: usize) -> Option<&[Cell]> {
        let rows = self.cells?;
        let row = rows.len().checked_sub(i + self.skipped + 1)?;
        Some(&rows[row])
    }

    fn indent(&self, i: usize) -> Option<usize> {
        if let Some(cells) = self.cells(i) {
            return cells.iter().position(|cell| !cell.text.trim().is_empty());
        }
        self.raw(i)
            .map(|row| row.chars().take_while(|c| c.is_whitespace()).count())
    }

    fn span(&self, i: usize, left: char, right: char) -> Option<Span> {
        let text = self.text(i)?;
        if !text.starts_with(left) || !text.ends_with(right) {
            return None;
        }
        let left = self.indent(i)?;
        let right = self.cells(i).map_or_else(
            || Some(left + text.chars().count() - 1),
            |row| row.iter().rposition(|c| !c.text.trim().is_empty()),
        )?;
        (left < right).then_some(Span { left, right })
    }

    fn edge_style(&self, row: usize, col: usize) -> Option<&Cell> {
        self.cells(row)?.get(col)
    }

    fn edge_pair(&self, row: usize, span: Span, style: Option<&Cell>) -> bool {
        style.is_none_or(|style| {
            [span.left, span.right].iter().all(|&col| {
                self.edge_style(row, col)
                    .is_some_and(|cell| same_style(cell, style))
            })
        })
    }

    fn sides(&self, row: usize, span: Span, side: char, style: Option<&Cell>) -> bool {
        self.span(row, side, side) == Some(span) && self.edge_pair(row, span, style)
    }

    fn rail(&self, i: usize, span: Span, separators: &[String], style: Option<&Cell>) -> bool {
        self.edge_pair(i, span, style)
            && self.text(i).is_some_and(|text| {
                let mut chars = text.chars();
                chars.next();
                chars.next_back();
                let body = chars.as_str();
                separators
                    .iter()
                    .any(|s| body.starts_with(s) && body.ends_with(s))
            })
            && style.is_none_or(|style| {
                self.cells(i).is_some_and(|row| {
                    [span.left + 1, span.right - 1]
                        .iter()
                        .all(|&col| row.get(col).is_some_and(|cell| same_style(cell, style)))
                })
            })
    }

    fn faint_row(
        &self,
        i: usize,
        indent: usize,
        style: Option<&Cell>,
        width: Option<usize>,
    ) -> bool {
        self.indent(i)
            .filter(|&actual| actual >= indent)
            .is_some_and(|actual| {
                style.zip(self.cells(i)).is_some_and(|(style, row)| {
                    let width = width.unwrap_or(row.len() - actual);
                    row.get(actual..actual + width).is_some_and(|cells| {
                        cells.iter().filter(|c| !c.text.trim().is_empty()).all(|c| {
                            c.flags & !WIDE == FAINT && c.fg == style.fg && c.bg == style.bg
                        })
                    })
                })
            })
    }
}

fn same_style(cell: &Cell, reference: &Cell) -> bool {
    cell.flags == reference.flags && cell.fg == reference.fg && cell.bg == reference.bg
}
