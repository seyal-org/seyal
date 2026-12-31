//! Approval queue evidence below a menu and above the active composer. Rows are newest first.

use serde::{Deserialize, Serialize};
use seyal_protocol::screen::{Cell, FAINT, Row, Screen, WIDE};

use super::{
    InputProfile, Rule, collapse, cursor_detection::row_text, input::BoxedComposer, markers_hit,
    rule_hits, rule_last_hits,
};

const MAX_EDITOR_ROWS: usize = 12;
const MAX_QUEUE_ROWS: u8 = 8;
const MAX_UNRECOGNISED_ROWS: usize = 12;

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
        let exact = || {
            last_matches
                .then(|| self.match_queued_menu(&screen, input, markers))
                .flatten()
        };
        let Some(viewport) = viewport else {
            return exact();
        };
        let approval = if viewport.rows.len() > rows.len() {
            let full: Vec<_> = viewport
                .rows
                .iter()
                .rev()
                .map(|row| row_text(row).to_lowercase())
                .collect();
            let full: Vec<_> = full.iter().map(String::as_str).collect();
            let live = Tail {
                rows: &full[first..],
                ..screen
            };
            self.approval_above_composer(&live, input, markers)
        } else {
            self.approval_above_composer(&screen, input, markers)
        };
        approval.then(|| exact() == Some(true))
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
        let Some((mut row, Span { left, right })) = screen.composer_anchor(boxed) else {
            return false;
        };
        let queue_column = left + usize::from(spec.column);
        let header = self.prefix.to_lowercase();
        let suffix = self.suffix.to_lowercase();
        let valid_header = |line: &str| {
            line.strip_prefix(&header)
                .and_then(|count| count.strip_suffix(&suffix))
                .and_then(positive_number)
                .is_some()
        };
        let menu = self.menu_footer.to_lowercase();
        let item_prefix = self
            .item_prefix
            .as_ref()
            .map(|prefix| prefix.to_lowercase());
        let proof = |head, line: &str| {
            let indent = screen.indent(head);
            (indent == Some(left) && line.contains(&menu))
                || (indent == Some(queue_column) && approval_item(line, item_prefix.as_deref()))
        };
        let [_, _, sw, se] = boxed.corners;
        let lower_rail = |i| {
            screen.cells(i).is_some_and(|cells| {
                cells
                    .get(left)
                    .is_some_and(|cell| cell.text.starts_with(sw))
                    || (screen
                        .edge_style(i, right)
                        .is_some_and(|cell| cell.text.starts_with(se))
                        && cells
                            .get(left + 1)
                            .is_some_and(|cell| spec.separators.contains(&cell.text)))
            })
        };
        let option_edge = |i| {
            screen.indent(i) == Some(left)
                && screen
                    .text(i)
                    .is_some_and(|line| line.starts_with(boxed.side))
        };
        let mut unknown = 0;
        let mut pending = 0;
        // Charge newer indented rows only if there is no numbered head for them.
        let mut continuation_start = row;
        while let Some(line) = screen.text(row) {
            let indent = screen.indent(row);
            if proof(row, line) {
                return indent == Some(queue_column) || unknown + pending <= MAX_UNRECOGNISED_ROWS;
            }
            if line.is_empty() {
                row += 1;
                continue;
            }
            if lower_rail(row) || option_edge(row) {
                break;
            }

            let numbered = number_head(line);
            let queue_item = indent == Some(queue_column) && numbered;
            let queue_header = indent == Some(queue_column) && line.starts_with(&header);
            if queue_item && continuation_start < row {
                let joined = screen.rows[continuation_start..=row]
                    .iter()
                    .rev()
                    .map(|line| line.trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                if approval_item(&joined, item_prefix.as_deref()) {
                    return true;
                }
            }

            let head = screen.wrap_head(row);
            let mut wrapped_queue = false;
            if head > row && !queue_item && !queue_header {
                let joined = screen.join_wrapped(row, head);
                let joined = joined.trim();
                let aligned = screen.indent(head) == Some(queue_column);
                if aligned && number_head(joined) {
                    if approval_item(joined, item_prefix.as_deref()) {
                        return true;
                    }
                    row += 1;
                    continue;
                }
                if unknown + pending + head - row <= MAX_UNRECOGNISED_ROWS {
                    if proof(head, joined) {
                        return true;
                    }
                    if option_edge(head) {
                        break;
                    }
                    wrapped_queue = aligned && valid_header(joined);
                }
            }

            let known_header = queue_header && valid_header(line);
            // The known queue can survive a stray cell in its left padding. Unrelated
            // rows starting to the left of the queue still end the scan.
            let damaged_padding = indent.is_some_and(|i| i < queue_column)
                && screen
                    .cells(row)
                    .and_then(|cells| cells.get(queue_column..))
                    .is_some_and(|cells| {
                        let text = row_text(cells).to_lowercase();
                        valid_header(text.trim_end())
                            || approval_item(text.trim_end(), item_prefix.as_deref())
                    });
            if !wrapped_queue && !damaged_padding && indent.is_none_or(|i| i < queue_column) {
                break;
            }
            if queue_item {
                pending = 0;
                continuation_start = row + 1;
            } else if numbered || queue_header || damaged_padding || wrapped_queue {
                unknown += pending + usize::from(!known_header);
                pending = 0;
                continuation_start = row + 1;
                if unknown > MAX_UNRECOGNISED_ROWS {
                    return false;
                }
            } else {
                pending += 1;
            }
            row += 1;
        }
        if unknown + pending > MAX_UNRECOGNISED_ROWS {
            return false;
        }

        let options: Vec<_> = markers
            .iter()
            .filter_map(|marker| marker.strip_prefix(boxed.side))
            .map(|label| option_label(label).to_lowercase())
            .collect();
        let mut matched = None;
        let mut in_dialog = false;
        while let Some(line) = screen.text(row) {
            if proof(row, line) {
                return true;
            }
            let physical = option_edge(row)
                .then(|| matching_option(line, boxed.side, &options))
                .flatten();
            let head = screen.wrap_head(row);
            let joined = (physical.is_none() && head > row).then(|| screen.join_wrapped(row, head));
            if joined.as_ref().is_some_and(|line| proof(head, line.trim())) {
                return true;
            }
            let mut wrapped_option = false;
            let option = physical.or_else(|| {
                if !option_edge(head) {
                    return None;
                }
                let joined = joined.as_ref()?;
                wrapped_option = true;
                matching_option(joined.trim(), boxed.side, &options)
            });
            if option.is_some_and(|option| matched.is_some_and(|earlier| earlier != option)) {
                return true;
            }
            matched = matched.or(option);
            if lower_rail(row) || option_edge(row) || wrapped_option {
                in_dialog = true;
            } else if !in_dialog
                || !screen
                    .edge_style(row, right)
                    .is_some_and(|cell| is_glyph(cell, boxed.side))
            {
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

fn is_glyph(cell: &Cell, glyph: char) -> bool {
    let mut text = cell.text.chars();
    text.next() == Some(glyph) && text.next().is_none()
}

fn matching_option<'a>(text: &str, side: char, options: &'a [String]) -> Option<&'a str> {
    let content = text.strip_prefix(side)?;
    let label = option_label(content.strip_suffix(side).unwrap_or(content));
    options
        .iter()
        .find(|option| option.as_str() == label)
        .map(String::as_str)
}

fn number_head(line: &str) -> bool {
    line.split_once('.').is_some_and(|(number, summary)| {
        positive_number(number).is_some()
            && (summary.is_empty() || summary.starts_with(char::is_whitespace))
    })
}

fn numbered_summary(line: &str) -> Option<&str> {
    let (number, summary) = line.split_once(". ")?;
    positive_number(number)?;
    Some(summary.trim_start())
}

fn approval_item(line: &str, prefix: Option<&str>) -> bool {
    numbered_summary(line)
        .zip(prefix)
        .is_some_and(|(summary, prefix)| summary.starts_with(prefix))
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

/// The visible cell rows and soft-wrap flags up to the last relevant row.
#[derive(Clone, Copy)]
pub(super) struct Viewport<'a> {
    rows: &'a [Row],
    wrapped: &'a [bool],
}

impl<'a> Viewport<'a> {
    pub(super) fn new(screen: &'a Screen, end: usize) -> Self {
        Self {
            rows: &screen.rows[..=end],
            wrapped: &screen.wrapped,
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

    /// Locate the bottom composer's top by either physical edge. This position
    /// is for the approval hold only; answer keys still require the whole frame.
    fn composer_anchor(&self, boxed: &BoxedComposer) -> Option<(usize, Span)> {
        let [nw, ne, sw, se] = boxed.corners;
        let span = self.span(0, sw, se).or_else(|| {
            Some(Span {
                left: 0,
                right: self.cells(0)?.len().checked_sub(1)?,
            })
        })?;
        let Span { left, right } = span;
        let edge_is = |i, x, glyph| {
            self.edge_style(i, x)
                .is_some_and(|cell| is_glyph(cell, glyph))
        };
        let mut tentative_top = None;
        for row in 0..self.rows.len() {
            let side = edge_is(row, left, boxed.side) || edge_is(row, right, boxed.side);
            if row > 0 && (edge_is(row, left, nw) || edge_is(row, right, ne)) {
                if !side {
                    return Some((row + 1, span));
                }
                // A side cell may have become a corner, or a corner a side
                // cell. Prefer the actual top if it still survives above.
                tentative_top = Some(row + 1);
            } else if !side && !(row == 0 && (edge_is(row, left, sw) || edge_is(row, right, se))) {
                break;
            }
        }
        Some((tentative_top.unwrap_or(usize::from(boxed.rows) + 2), span))
    }

    fn join_wrapped(&self, row: usize, head: usize) -> String {
        self.rows[row..=head].iter().rev().copied().collect()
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
