//! Approval queue evidence below a menu and above the active composer. Rows are newest first.

use serde::{Deserialize, Serialize};
use seyal_protocol::screen::{Cell, FAINT, Row, WIDE};

use super::{
    InputProfile, Rule, collapse, input::BoxedComposer, markers_hit, rule_hits, rule_last_hits,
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
    cells: Option<&[Row]>,
) -> Option<bool> {
    if let Some(footer) = &rule.footer_count {
        if footer.queue_rows.is_some() {
            return footer.match_queue(
                tail.0,
                input(),
                &rule.contains,
                cells,
                rule_last_hits(rule, last),
            );
        }
        return rule_hits(rule, tail, last)
            .then(|| footer.match_tail(tail.0, cells))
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
    fn match_tail(&self, tail: &str, cells: Option<&[Row]>) -> Option<bool> {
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
        let at = usize::from(self.offset);
        (count(screen.text(at)?).is_some() && screen.text(at + 1)?.contains(&menu)).then_some(true)
    }

    fn match_queue(
        &self,
        tail: &str,
        input: &InputProfile,
        markers: &[String],
        cells: Option<&[Row]>,
        last_matches: bool,
    ) -> Option<bool> {
        let rows: Vec<_> = tail.lines().collect();
        let first = rows.iter().position(|line| !line.trim().is_empty())?;
        let screen = Tail {
            rows: &rows[first..],
            cells,
            skipped: first,
        };
        // A native queue holds input even when repainting or clipping prevents
        // us from proving which key would answer the menu.
        let native = cells.is_some() && self.native_queue_visible(&screen, input);
        let exact = last_matches
            .then(|| self.match_queued_menu(&screen, input, markers))
            .flatten();
        if cells.is_some() {
            (native || exact == Some(true)).then_some(exact == Some(true))
        } else {
            exact
        }
    }

    fn native_queue_visible(&self, screen: &Tail<'_>, input: &InputProfile) -> bool {
        let spec = input.rendered_cursor.as_ref();
        let column = spec.map_or(0, |spec| usize::from(spec.column));
        let boxed = spec.and_then(|spec| spec.boxed.as_ref());
        let style = boxed.and_then(|boxed| screen.frame_style(boxed));
        let prefix = self.prefix.to_lowercase();
        let suffix = self.suffix.to_lowercase();
        let item_prefix = self
            .item_prefix
            .as_ref()
            .map(|prefix| prefix.to_lowercase());
        let is_item = |i| {
            let Some(line) = screen.text(i) else {
                return false;
            };
            if line
                .strip_prefix(&prefix)
                .and_then(|n| n.strip_suffix(&suffix))
                .and_then(positive_number)
                .is_some()
            {
                return screen.faint_row(i, column, style, None);
            }
            let Some((ordinal, summary)) = line.split_once(". ") else {
                return false;
            };
            positive_number(ordinal).is_some()
                && item_prefix.as_ref().is_some_and(|prefix| {
                    starts_with_label(summary.trim_start(), prefix)
                        && screen.label_colors_agree(
                            i,
                            line.chars().count() - summary.trim_start().chars().count(),
                            prefix.chars().count(),
                            style,
                        )
                })
                && screen.faint_row(i, column, style, Some(ordinal.len() + 2))
        };
        let menu = self.menu_footer.to_lowercase();
        (1..screen.rows.len()).any(|i| {
            is_item(i)
                && !boxed
                    .filter(|boxed| screen.has_left_frame(boxed))
                    .is_some_and(|boxed| {
                        let [_, _, sw, se] = boxed.corners;
                        let Some(indent) = screen.indent(i).filter(|&indent| indent > column)
                        else {
                            return false;
                        };
                        // A complete shifted copy of the menu has its queue shifted
                        // by the same amount. An indented row on its own is evidence.
                        let footer = (i + 1..screen.rows.len())
                            .find(|&j| screen.indent(j) != Some(indent) || !is_item(j));
                        footer.is_some_and(|j| {
                            screen
                                .span(j, sw, se)
                                .is_some_and(|span| span.left == indent - column)
                                && screen.text(j).is_some_and(|line| line.contains(&menu))
                        })
                    })
        })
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
            && (screen.cells.is_none()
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

    fn frame_style(&self, boxed: &BoxedComposer) -> Option<&Cell> {
        let candidates: Vec<_> = (0..usize::from(boxed.rows) + 2)
            .filter_map(|i| self.cells(i))
            .flat_map(|row| {
                [
                    row.first(),
                    row.iter().rfind(|cell| !cell.text.trim().is_empty()),
                ]
            })
            .flatten()
            .filter(|cell| frame_cell(cell, boxed))
            .collect();
        let votes = |reference: &Cell| {
            candidates
                .iter()
                .filter(|cell| same_style(cell, reference))
                .count()
        };
        candidates
            .iter()
            .copied()
            .max_by_key(|cell| votes(cell))
            .filter(|cell| votes(cell) >= 2)
    }

    fn has_left_frame(&self, boxed: &BoxedComposer) -> bool {
        (0..usize::from(boxed.rows) + 2).any(|i| {
            self.edge_style(i, 0)
                .is_some_and(|cell| frame_cell(cell, boxed))
        })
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

    fn label_colors_agree(
        &self,
        i: usize,
        offset: usize,
        width: usize,
        style: Option<&Cell>,
    ) -> bool {
        style.is_none_or(|style| {
            self.indent(i)
                .zip(self.cells(i))
                .and_then(|(indent, row)| row.get(indent + offset..indent + offset + width))
                .is_some_and(|label| {
                    let visible = label.iter().filter(|cell| !cell.text.trim().is_empty());
                    let total = visible.clone().count();
                    visible.filter(|cell| same_colors(cell, style)).count() > total / 2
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

fn frame_cell(cell: &Cell, boxed: &BoxedComposer) -> bool {
    let mut chars = cell.text.chars();
    cell.flags == 0
        && chars
            .next()
            .is_some_and(|ch| ch == boxed.side || boxed.corners.contains(&ch))
        && chars.next().is_none()
}
