//! Match a selected menu option from cells of the live viewport.

use seyal_protocol::screen::{BOLD, Cell, Rgb, Row, SELECTED, Screen};

use super::{Detection, Loaded, Rule, SelectedRows, SelectionAxis, sha_hex};

impl Loaded {
    /// Add keys only when the plain approval rule still matches the same, unambiguous styled row.
    pub(in crate::agents) fn with_selection(
        &self,
        kind: &str,
        detection: &mut Detection,
        screen: &Screen,
    ) -> bool {
        let Some(found) = detection.rule.as_ref().filter(|r| r.selected.is_some()) else {
            return false;
        };
        let Some((_, rule)) = self
            .manifest
            .rules_for(kind)
            .find(|(scope, rule)| *scope == detection.scope && rule.id == found.id)
        else {
            return false;
        };
        let mut keyless = rule.clone();
        keyless.approve_keys.clear();
        keyless.deny_keys.clear();
        if &keyless != found || !selection_matches(rule, screen) {
            return false;
        }
        detection.fingerprint = sha_hex(&[&detection.fingerprint, &rule.digest()])[..16].to_owned();
        detection.rule = Some(rule.clone());
        true
    }
}

/// An option group is one marker with separate labels. All its labels must be visible on
/// one physical row before differences in their backgrounds can establish the active choice.
pub(super) fn option_group<'a>(markers: &'a [String], selected: &str) -> Option<&'a str> {
    let mut groups = markers
        .iter()
        .filter(|marker| marker.contains("  ") && labels(marker).any(|label| label == selected));
    let marker = groups.next()?;
    (groups.next().is_none() && labels(marker).count() >= 2).then_some(marker.as_str())
}

fn labels(marker: &str) -> impl Iterator<Item = &str> {
    marker
        .split("  ")
        .map(str::trim)
        .filter(|label| !label.is_empty())
}

fn selection_matches(rule: &Rule, screen: &Screen) -> bool {
    let Some(selected) = rule.selected.as_deref() else {
        return false;
    };
    if screen.scroll.offset != 0 {
        return false;
    }
    let Some(end) = screen
        .rows
        .iter()
        .rposition(|r| r.iter().any(|cell| !cell.text.trim().is_empty()))
    else {
        return false;
    };
    let start = (end + 1).saturating_sub(rule.tail);
    if let Some(rows) = &rule.selected_rows {
        return selected_row(screen, start..=end, rows, selected);
    }
    let Some(group) = option_group(&rule.contains, selected) else {
        return false;
    };
    let mut matching_rows = (start..=end).filter_map(|row| {
        option_backgrounds(&screen.rows[row], selected, group)
            .map(|matched| matched && !wrapped(screen, row))
    });
    matching_rows.next() == Some(true) && matching_rows.next().is_none()
}

fn wrapped(screen: &Screen, row: usize) -> bool {
    screen.wrapped.get(row) == Some(&true)
        || row
            .checked_sub(1)
            .is_some_and(|prior| screen.wrapped.get(prior) == Some(&true))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Appearance {
    Bold(bool),
    Color(Rgb),
}

fn appearance(cells: &[Cell], axis: SelectionAxis) -> Option<Appearance> {
    let style = |cell: &Cell| match axis {
        SelectionAxis::Bold => Appearance::Bold(cell.flags & BOLD != 0),
        SelectionAxis::Foreground => Appearance::Color(cell.fg),
        SelectionAxis::Background => Appearance::Color(cell.bg),
    };
    let first = style(cells.first()?);
    cells
        .iter()
        .all(|cell| cell.flags & SELECTED == 0 && style(cell) == first)
        .then_some(first)
}

fn selected_row(
    screen: &Screen,
    window: std::ops::RangeInclusive<usize>,
    spec: &SelectedRows,
    selected: &str,
) -> bool {
    let mut found = vec![];
    let border = |c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '║');
    for label in &spec.options {
        let label_text = label.to_lowercase();
        let candidates = window
            .clone()
            .filter_map(|row| {
                let cells = &screen.rows[row];
                let start = cells
                    .iter()
                    .position(|cell| !cell.text.chars().all(border))?;
                let mut text = String::new();
                let mut end = start;
                for cell in &cells[start..] {
                    if cell.text.is_empty() {
                        text.push(' ');
                    } else {
                        text.push_str(&cell.text.to_lowercase());
                    }
                    end += 1;
                    if text.len() >= label_text.len() {
                        break;
                    }
                }
                let after = cells.get(end);
                (text == label_text && after.is_none_or(|c| c.text.chars().all(border))).then(
                    || {
                        (
                            row,
                            start,
                            !wrapped(screen, row),
                            appearance(&cells[start..end], spec.style),
                        )
                    },
                )
            })
            .collect::<Vec<_>>();
        let [(row, start, true, Some(style))] = candidates.as_slice() else {
            return false;
        };
        found.push((*row, *start, label.as_str(), *style));
    }
    if !found
        .windows(2)
        .all(|pair| pair[0].0 < pair[1].0 && pair[0].1 == pair[1].1)
        || found
            .last()
            .zip(found.first())
            .is_none_or(|(last, first)| last.0 - first.0 > spec.options.len() + 1)
    {
        return false;
    }
    let Some((_, _, _, picked)) = found.iter().find(|entry| entry.2 == selected) else {
        return false;
    };
    if *picked == Appearance::Bold(false) {
        return false;
    }
    let mut peers = found
        .iter()
        .filter(|entry| entry.2 != selected)
        .map(|entry| entry.3);
    peers
        .next()
        .is_some_and(|base| base != *picked && peers.all(|peer| peer == base))
}

fn option_backgrounds(row: &Row, selected: &str, group: &str) -> Option<bool> {
    let mut text = String::new();
    let starts: Vec<usize> = row
        .iter()
        .map(|cell| {
            let start = text.len();
            if cell.text.is_empty() {
                text.push(' ');
            } else {
                text.push_str(&cell.text.to_lowercase());
            }
            start
        })
        .collect();
    let group = group.to_lowercase();
    let selected = selected.to_lowercase();
    let mut matches = text.match_indices(&group).filter(|(at, _)| {
        text[..*at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace)
            && text[at + group.len()..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace)
    });
    let (at, _) = matches.next()?;
    if matches.next().is_some() {
        return Some(false);
    }
    let mut next_label = 0;
    let colors: Option<Vec<(&str, Rgb)>> = labels(&group)
        .map(|label| {
            let offset = next_label + group[next_label..].find(label)?;
            next_label = offset + label.len();
            let start = starts.binary_search(&(at + offset)).ok()?;
            let end = starts
                .binary_search(&(at + offset + label.len()))
                .unwrap_or_else(|i| i);
            let cells = &row[start..end];
            let bg = cells.first()?.bg;
            cells
                .iter()
                .all(|c| c.bg == bg && c.flags & SELECTED == 0)
                .then_some((label, bg))
        })
        .collect();
    let Some(colors) = colors else {
        return Some(false);
    };
    let mut picks = colors.iter().filter(|(label, _)| *label == selected);
    let Some((_, picked)) = picks.next() else {
        return Some(false);
    };
    let mut peers = colors.iter().filter(|(label, _)| *label != selected);
    Some(
        picks.next().is_none()
            && peers
                .next()
                .is_some_and(|(_, base)| base != picked && peers.all(|(_, bg)| bg == base)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::manifest::Store;

    #[test]
    fn recorded_options_only_offer_keys_with_the_one_time_choice_highlighted() {
        const RECORDINGS: [(&str, bool); 3] = [
            (
                include_str!(
                    "../../../tests/fixtures/agents/opencode/2.5.1-selection-allow-once-80.cells.json"
                ),
                true,
            ),
            (
                include_str!(
                    "../../../tests/fixtures/agents/opencode/2.5.1-selection-always-allow-80.cells.json"
                ),
                false,
            ),
            (
                include_str!(
                    "../../../tests/fixtures/agents/opencode/2.5.1-selection-reject-80.cells.json"
                ),
                false,
            ),
        ];
        let active = Store::default().active;
        for (raw, selected) in RECORDINGS {
            type RecordedCell = (String, u8, u8, u8, u8, u8, u8, u8);
            #[derive(serde::Deserialize)]
            struct Recording {
                rows: Vec<Vec<RecordedCell>>,
            }
            let rows = serde_json::from_str::<Recording>(raw).unwrap().rows;
            let mut screen = Screen {
                cols: 80,
                rows: rows
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|(text, fr, fg, fb, br, bg, bb, flags)| Cell {
                                text,
                                fg: Rgb(fr, fg, fb),
                                bg: Rgb(br, bg, bb),
                                flags,
                            })
                            .collect()
                    })
                    .collect(),
                ..Default::default()
            };
            let text = screen
                .rows
                .iter()
                .map(|row| row.iter().map(|c| c.text.as_str()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            let plain = active.detect("opencode", &text);
            assert_eq!(plain.state, "blocked");
            assert!(plain.rule.as_ref().unwrap().approve_keys.is_empty());
            assert!(plain.rule.as_ref().unwrap().deny_keys.is_empty());
            let mut live = plain.clone();
            assert_eq!(
                active.with_selection("opencode", &mut live, &screen),
                selected
            );
            let rule = live.rule.unwrap();
            if selected {
                assert_eq!(rule.approve_keys, ["Enter"]);
                assert_eq!(rule.deny_keys, ["Escape"]);
                assert_ne!(live.fingerprint, plain.fingerprint);
            } else {
                assert!(rule.approve_keys.is_empty() && rule.deny_keys.is_empty());
                assert_eq!(live.fingerprint, plain.fingerprint);
            }
            screen.scroll.offset = 1;
            assert!(!active.with_selection("opencode", &mut plain.clone(), &screen));
            screen.scroll.offset = 0;
            for cell in screen.rows.iter_mut().flatten() {
                cell.bg = Rgb(0, 0, 0);
            }
            assert!(!active.with_selection("opencode", &mut plain.clone(), &screen));
        }
    }
}
