//! Approval queue evidence below a menu and above the active composer. Rows are newest first.

use serde::{Deserialize, Serialize};
use seyal_protocol::screen::{Cell, FAINT, Row, Screen, WIDE};

use super::{
    InputProfile, Rule, collapse, cursor_detection::row_text, input::BoxedComposer, markers_hit,
    rule_hits, rule_last_hits,
};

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
    viewport: Option<Viewport<'_>>,
) -> Option<bool> {
    if let Some(footer) = &rule.footer_count {
        if footer.queue_rows.is_some() {
            return footer.match_queue(
                tail.0,
                input(),
                &rule.contains,
                viewport,
                rule_last_hits(rule, last),
            );
        }
        return rule_hits(rule, tail, last)
            .then(|| footer.match_tail(tail.0, viewport))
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
    fn match_tail(&self, tail: &str, viewport: Option<Viewport<'_>>) -> Option<bool> {
        let menu = self.menu_footer.to_lowercase();
        let prefix = self.prefix.to_lowercase();
        let suffix = self.suffix.to_lowercase();
        let count = |row: &str| positive_number(row.strip_prefix(&prefix)?.strip_suffix(&suffix)?);
        let rows: Vec<_> = tail.lines().collect();
        let first = rows.iter().position(|line| !line.trim().is_empty())?;
        let screen = Tail {
            rows: &rows[first..],
            viewport,
            skipped: first,
        };
        let at = usize::from(self.offset);
        (count(screen.text(at)?).is_some() && screen.text(at + 1)?.contains(&menu)).then_some(true)
    }

    fn match_queue(
        &self,
        tail: &str,
        input: &InputProfile,
        markers: &[String],
        viewport: Option<Viewport<'_>>,
        last_matches: bool,
    ) -> Option<bool> {
        let rows: Vec<_> = tail.lines().collect();
        let first = rows.iter().position(|line| !line.trim().is_empty())?;
        let screen = Tail {
            rows: &rows[first..],
            viewport,
            skipped: first,
        };
        let approval = viewport.is_some() && self.approval_above_composer(&screen, input, markers);
        let exact = last_matches
            .then(|| self.match_queued_menu(&screen, input, markers))
            .flatten();
        if viewport.is_some() {
            approval.then_some(exact == Some(true))
        } else {
            exact
        }
    }

    fn approval_above_composer(
        &self,
        screen: &Tail<'_>,
        input: &InputProfile,
        markers: &[String],
    ) -> bool {
        let Some(spec) = &input.rendered_cursor else {
            return false;
        };
        let Some(boxed) = &spec.boxed else {
            return false;
        };
        let (mut row, left) = screen.composer_anchor(boxed);
        let queue_column = left + usize::from(spec.column);
        let header = self.prefix.to_lowercase();
        let item_prefix = self
            .item_prefix
            .as_ref()
            .map(|prefix| prefix.to_lowercase());

        while let Some(line) = screen.text(row) {
            if line.is_empty() {
                row += 1;
                continue;
            }
            let head = screen.wrap_head(row);
            let Some(cells) = screen
                .cells(head)
                .and_then(|cells| cells.get(queue_column..))
            else {
                break;
            };
            // Read at the queue column so damage to the indentation does not hide a
            // dialog above the queue. Only an aligned item is evidence in its own right.
            let mut queue_line = row_text(cells).to_lowercase();
            for continuation in (row..head).rev() {
                if let Some(text) = screen.raw(continuation) {
                    queue_line.push_str(text);
                }
            }
            let queue_line = queue_line.trim_end();
            if queue_line.starts_with(&header) {
                row = head + 1;
                continue;
            }
            let item = queue_line
                .split_once(". ")
                .filter(|(number, _)| positive_number(number).is_some());
            if let Some((_, summary)) = item {
                if screen.indent(head) == Some(queue_column)
                    && item_prefix
                        .as_ref()
                        .is_some_and(|prefix| summary.trim_start().starts_with(prefix))
                {
                    return true;
                }
                row = head + 1;
                continue;
            }
            // A damaged ordinal is still part of the queue, but cannot prove an approval.
            if item_prefix
                .as_ref()
                .is_some_and(|prefix| damaged_ordinal(queue_line, prefix))
            {
                row = head + 1;
                continue;
            }
            break;
        }

        let menu = self.menu_footer.to_lowercase();
        if screen.indent(row) == Some(left)
            && screen.text(row).is_some_and(|line| line.contains(&menu))
        {
            return true;
        }
        // A worn or cut-off lower rail can precede the option rows.
        let [_, _, sw, se] = boxed.corners;
        let lower_rail = screen.cells(row).is_some_and(|cells| {
            cells
                .get(left)
                .is_some_and(|cell| cell.text.starts_with(sw))
                || (screen.text(row).is_some_and(|line| line.ends_with(se))
                    && cells
                        .get(left + 1)
                        .is_some_and(|cell| spec.separators.contains(&cell.text)))
        });
        if lower_rail {
            row += 1;
        }
        let options: Vec<_> = markers
            .iter()
            .filter_map(|marker| marker.strip_prefix(boxed.side))
            .map(|label| option_label(label).to_lowercase())
            .collect();
        let mut matched = None;
        let mut in_dialog = lower_rail;
        while let Some(line) = screen.text(row) {
            let aligned = (screen.indent(row) == Some(left))
                .then(|| line.strip_prefix(boxed.side))
                .flatten();
            if let Some(content) = aligned {
                in_dialog = true;
                let label = option_label(content.strip_suffix(boxed.side).unwrap_or(content));
                if let Some(option) = options.iter().find(|option| option.as_str() == label) {
                    if matched.is_some_and(|earlier| earlier != option) {
                        return true;
                    }
                    matched = Some(option);
                }
            } else if !in_dialog || !line.ends_with(boxed.side) {
                break;
            }
            row += 1;
        }
        false
    }

    fn match_queued_menu(
        &self,
        screen: &Tail<'_>,
        input: &InputProfile,
        markers: &[String],
    ) -> Option<bool> {
        let bound = self.queue_rows?;
        let menu = self.menu_footer.to_lowercase();
        let prefix = self.prefix.to_lowercase();
        let suffix = self.suffix.to_lowercase();
        let count = |row: &str| positive_number(row.strip_prefix(&prefix)?.strip_suffix(&suffix)?);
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
            && screen.rail_style(0, lower, &spec.separators, composer_style)
            && (1..top).all(|i| screen.sides(i, lower, boxed.side, composer_style));

        let mut at = top + 1;
        let mut items = 0;
        let mut nearest = None;
        let mut numbered = true;
        let mut native_queue = true;
        let mut queue_aligned = true;
        let mut summaries_match = true;
        let item_prefix = self
            .item_prefix
            .as_ref()
            .map(|prefix| prefix.to_lowercase());
        while let Some((ordinal, ordinal_width, summary)) = screen.text(at).and_then(|row| {
            let (number, summary) = row.split_once(". ")?;
            let ordinal = positive_number(number)?;
            (!summary.trim().is_empty()).then_some((
                ordinal,
                number.len() + 2,
                summary.trim_start(),
            ))
        }) {
            let highest = *nearest.get_or_insert(ordinal);
            numbered &= highest.checked_sub(items) == Some(ordinal) && ordinal >= 2;
            native_queue &= screen.faint_row(at, queue_column, composer_style, Some(ordinal_width));
            queue_aligned &= screen.indent(at) == Some(queue_column);
            summaries_match &= item_prefix.as_ref().is_none_or(|prefix| {
                starts_with_label(summary, prefix)
                    && screen.label_style(
                        at,
                        queue_column + ordinal_width,
                        prefix.chars().count(),
                        composer_style,
                    )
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
        if !screen.text(footer)?.contains(&menu) || screen.indent(footer) != Some(lower.left) {
            return None;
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
            return None;
        }
        if !menu_options_match(
            screen,
            footer,
            end,
            markers,
            boxed.side,
            lower,
            composer_style,
        ) {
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
            && summaries_match
            && (screen.viewport.is_none()
                || (native_queue && screen.faint_row(at, queue_column, composer_style, None)));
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
fn menu_options_match(
    screen: &Tail<'_>,
    footer: usize,
    end: usize,
    markers: &[String],
    side: char,
    span: Span,
    style: Option<&Cell>,
) -> bool {
    fn inner(row: &str, side: char) -> Option<&str> {
        Some(
            row.trim()
                .strip_prefix(side)?
                .strip_suffix(side)?
                .trim_end(),
        )
    }
    let mut rows = (footer + 1..=end).skip_while(|&i| {
        screen
            .text(i)
            .and_then(|row| inner(row, side))
            .is_some_and(|text| text.trim().is_empty())
    });
    markers
        .iter()
        .rev()
        .filter_map(|marker| marker.strip_prefix(side))
        .all(|expected| {
            rows.next().is_some_and(|i| {
                screen
                    .text(i)
                    .and_then(|row| inner(row, side))
                    .is_some_and(|text| text == expected.to_lowercase())
                    && screen.option_style(i, span, style)
            })
        })
}

fn option_label(text: &str) -> &str {
    text.trim_start_matches(|ch: char| !ch.is_alphanumeric())
        .trim_end()
}

fn damaged_ordinal(line: &str, label: &str) -> bool {
    let Some((lead, _)) = line.split_once(label) else {
        return false;
    };
    let Some(digits) = lead.len().checked_sub(2).filter(|&n| n > 0) else {
        return false;
    };
    let bytes = lead.as_bytes();
    bytes[..digits]
        .iter()
        .filter(|byte| !byte.is_ascii_digit())
        .count()
        + bytes[digits..]
            .iter()
            .zip(b". ")
            .filter(|(a, b)| a != b)
            .count()
        == 1
}

fn starts_with_label(text: &str, label: &str) -> bool {
    text.strip_prefix(label)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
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

/// The cell rows and soft-wrap flags for a bounded live viewport.
#[derive(Clone, Copy)]
pub(super) struct Viewport<'a> {
    rows: &'a [Row],
    wrapped: &'a [bool],
}

impl<'a> Viewport<'a> {
    pub(super) fn new(screen: &'a Screen, start: usize, end: usize) -> Self {
        Self {
            rows: &screen.rows[start..=end],
            wrapped: screen.wrapped.get(start..).unwrap_or_default(),
        }
    }
}

struct Tail<'a> {
    rows: &'a [&'a str],
    viewport: Option<Viewport<'a>>,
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
        let rows = self.viewport?.rows;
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

    /// Use frame geometry for the scan origin only. A damaged frame retains its
    /// nominal footprint at the bottom of the viewport and the native left column.
    fn composer_anchor(&self, boxed: &BoxedComposer) -> (usize, usize) {
        let [nw, ne, sw, se] = boxed.corners;
        if let Some(lower) = self.span(0, sw, se) {
            let sides = (1..self.rows.len())
                .take_while(|&i| self.span(i, boxed.side, boxed.side) == Some(lower))
                .count();
            if sides >= usize::from(boxed.rows) && self.span(sides + 1, nw, ne) == Some(lower) {
                return (sides + 2, lower.left);
            }
        }
        (usize::from(boxed.rows) + 2, 0)
    }

    fn wrap_head(&self, mut i: usize) -> usize {
        let Some(viewport) = self.viewport else {
            return i;
        };
        while i + 1 < self.rows.len() {
            let Some(older) = viewport.rows.len().checked_sub(i + self.skipped + 2) else {
                break;
            };
            if viewport.wrapped.get(older) != Some(&true) {
                break;
            }
            i += 1;
        }
        i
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
            && self.rail_style(i, span, separators, style)
    }

    fn rail_style(
        &self,
        i: usize,
        span: Span,
        separators: &[String],
        style: Option<&Cell>,
    ) -> bool {
        style.is_none_or(|style| {
            self.cells(i)
                .and_then(|row| row.get(span.left + 1..span.right))
                .is_some_and(|rail| {
                    let is_separator = |cell: &Cell| separators.contains(&cell.text);
                    rail.last().is_some_and(is_separator)
                        && !rail.windows(3).any(|run| {
                            is_separator(&run[0])
                                && run[1].text.trim().is_empty()
                                && is_separator(&run[2])
                        })
                        && rail.iter().enumerate().all(|(index, cell)| {
                            if cell.text.is_empty() {
                                index > 0 && rail[index - 1].flags & WIDE != 0
                            } else if is_separator(cell) {
                                same_style(cell, style)
                            } else {
                                cell.text.trim().is_empty() || !same_style(cell, style)
                            }
                        })
                })
        })
    }

    fn option_style(&self, i: usize, span: Span, style: Option<&Cell>) -> bool {
        style.is_none_or(|style| {
            self.cells(i)
                .and_then(|row| row.get(span.left + 1..span.right))
                .is_some_and(|row| {
                    let mut visible = row.iter().filter(|cell| !cell.text.trim().is_empty());
                    visible.next().is_some_and(|first| {
                        same_colors(first, style) && visible.all(|cell| same_style(cell, first))
                    })
                })
        })
    }

    fn label_style(&self, i: usize, start: usize, width: usize, style: Option<&Cell>) -> bool {
        style.is_none_or(|style| {
            self.cells(i)
                .and_then(|row| row.get(start..start + width))
                .is_some_and(|cells| {
                    cells
                        .iter()
                        .filter(|cell| !cell.text.trim().is_empty())
                        .all(|cell| matches!(cell.flags, 0 | FAINT) && same_colors(cell, style))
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
                self.cells(i).is_some_and(|row| {
                    let width = width.unwrap_or(row.len() - actual);
                    row.get(actual..actual + width).is_some_and(|cells| {
                        cells.iter().filter(|c| !c.text.trim().is_empty()).all(|c| {
                            c.flags & !WIDE == FAINT
                                && style.is_none_or(|style| same_colors(c, style))
                        })
                    })
                })
            })
    }
}

fn same_style(cell: &Cell, reference: &Cell) -> bool {
    cell.flags == reference.flags && same_colors(cell, reference)
}

fn same_colors(cell: &Cell, reference: &Cell) -> bool {
    cell.fg == reference.fg && cell.bg == reference.bg
}
