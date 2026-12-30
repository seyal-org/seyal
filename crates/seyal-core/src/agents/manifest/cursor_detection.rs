use std::hash::{DefaultHasher, Hash, Hasher};

use super::{Draft, Loaded, Rule, cursor_line};
use seyal_protocol::screen::{Rgb, Screen, WIDE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ComposerBlock {
    pub(crate) upper: usize,
    pub(crate) fingerprint: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detection {
    pub state: &'static str,
    pub rule: Option<Rule>,
    pub scope: &'static str,
    pub evidence: Vec<String>,
    pub fingerprint: String,
    pub(crate) composer: Option<ComposerBlock>,
}

impl Detection {
    /// The lifecycle state this reads as: `Unknown` when no rule matched.
    pub fn observed(&self) -> crate::agent::State {
        use crate::agent::State;
        match self.state {
            "blocked" => State::Blocked,
            "working" => State::Working,
            "idle" => State::Idle,
            "failed" => State::Failed,
            _ => State::Unknown,
        }
    }
}

impl Loaded {
    /// Whether `screen` shows a person's unsent text on the input line of `kind`.
    pub fn draft(&self, kind: &str, screen: &Screen) -> Draft {
        super::read_draft(screen, &self.manifest.input_for(kind))
    }

    /// Detect from one bounded live viewport window. Blocked and working keep priority even
    /// without a usable cursor; idle needs an exact composer anchor.
    pub fn detect_live(&self, kind: &str, screen: &Screen) -> Detection {
        let unknown = || Detection {
            state: "unknown",
            rule: None,
            scope: "none",
            evidence: vec![],
            fingerprint: String::new(),
            composer: None,
        };
        let Some(last_content) = screen.rows.iter().rposition(row_has_content) else {
            return unknown();
        };
        let start = last_content.saturating_sub(199);
        let physical: Vec<String> = screen.rows[start..=last_content]
            .iter()
            .map(row_text)
            .collect();
        let window = physical
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        let mut detected = self.detect(kind, &window);
        if matches!(detected.state, "blocked" | "working") {
            return detected;
        }
        let cursor_status = screen.cursor.and_then(|cursor| {
            let y = cursor.y as usize;
            (y < screen.rows.len() && y != last_content).then(|| {
                let cursor_start = y.saturating_sub(199);
                if cursor_start >= start && y <= last_content {
                    self.detect(kind, &physical[cursor_start - start..=y - start].join("\n"))
                } else {
                    let rows = screen.rows[cursor_start..=y]
                        .iter()
                        .map(row_text)
                        .collect::<Vec<_>>();
                    self.detect(kind, &rows.join("\n"))
                }
            })
        });
        if let Some(status) =
            cursor_status.filter(|status| matches!(status.state, "blocked" | "working"))
        {
            return status;
        }
        if screen.scroll.offset != 0 {
            return unknown();
        }
        let profile = self.manifest.input_for(kind);
        if let Some(editor) = super::input::rendered_composer(screen, &profile) {
            if detected.state != "idle" || editor.draft.0 != Draft::Absent {
                return unknown();
            }
            if let Some(failure) = self.detect_failure(
                kind,
                screen,
                editor.upper_separator + usize::from(profile.failure.is_some()),
                profile.failure.as_ref(),
                40,
            ) {
                return failure;
            }
            if self.manifest.settles_on_composer(kind) {
                detected.composer = Some(ComposerBlock {
                    upper: editor.upper_separator,
                    fingerprint: composer_fingerprint(screen, editor.upper_separator),
                });
            }
            return detected;
        }
        if profile.rendered_cursor.as_ref().is_some_and(|spec| spec.boxed.is_some()) {
            return unknown();
        }
        let Some(cursor) = screen.cursor else {
            if let Some(rule) = &detected.rule
                && rule.state == "idle"
                && rule.last_line.is_empty()
                && !rule.contains.is_empty()
                && let Some((row, _)) = super::painted_suggestion::find(screen, &profile)
                && let Some(line) = row.checked_sub(start).and_then(|i| physical.get(i))
            {
                let line = line.to_lowercase();
                if rule
                    .contains
                    .iter()
                    .any(|s| line.contains(&s.to_lowercase()))
                {
                    return detected;
                }
            }
            return unknown();
        };
        let y = cursor.y as usize;
        let x = cursor.x as usize;
        if y >= screen.rows.len()
            || x >= screen.cols as usize
            || x >= screen.rows[y].len()
            || y < start
            || is_wide_spacer(&screen.rows[y], x)
        {
            return unknown();
        }
        let rows_below = screen.rows.iter().skip(y + 1).any(row_has_content);
        let (cursor_prefix, after_cursor_text) = row_text_at(&screen.rows[y], x);
        let after_cursor = after_cursor_text.chars().any(|ch| !ch.is_whitespace());
        let mut cursor_start = y;
        while cursor_start > 0
            && y - cursor_start < 7
            && screen
                .wrapped
                .get(cursor_start - 1)
                .copied()
                .unwrap_or(false)
        {
            cursor_start -= 1;
        }
        let logical_line = if cursor_start >= start && y <= last_content {
            physical[cursor_start - start..=y - start].join("")
        } else {
            screen.rows[cursor_start..=y]
                .iter()
                .map(row_text)
                .collect::<Vec<_>>()
                .join("")
        };
        let cursor_detection =
            if cursor_start == y && start == y && y == last_content && logical_line == window {
                detected.clone()
            } else {
                self.detect(kind, &logical_line)
            };
        let generic_anchor = !rows_below
            && !after_cursor
            && y == last_content
            && cursor_detection.rule.as_ref().is_some_and(|rule| {
                rule.state == "idle"
                    && (rule
                        .contains
                        .iter()
                        .any(|s| cursor_prefix.to_lowercase().contains(&s.to_lowercase()))
                        || rule
                            .last_line
                            .iter()
                            .any(|s| cursor_prefix.trim().eq_ignore_ascii_case(s)))
            });
        if generic_anchor {
            if profile.failure.is_some()
                && cursor_line(screen, &profile).is_some_and(|(draft, _)| draft == Draft::Absent)
            {
                return self
                    .detect_failure(
                        kind,
                        screen,
                        cursor_start,
                        profile.failure.as_ref(),
                        if profile.failure.is_some() { 40 } else { 12 },
                    )
                    .unwrap_or(cursor_detection);
            }
            return cursor_detection;
        }
        // A manifest-declared contains-only composer can keep its footer below the input row,
        // but the visible cursor input must be empty or a configured placeholder and a rule
        // fragment must touch the physical composer row.
        let composer_empty =
            cursor_line(screen, &profile).is_some_and(|(draft, _)| draft == Draft::Absent);
        let composer_rule = detected.rule.as_ref().is_some_and(|rule| {
            rule.state == "idle"
                && !rule.contains.is_empty()
                && rule.last_line.is_empty()
                && rule.contains.iter().any(|s| {
                    logical_line.to_lowercase().contains(&s.to_lowercase())
                        || cursor_prefix.to_lowercase().contains(&s.to_lowercase())
                })
        });
        if composer_empty && composer_rule {
            return self
                .detect_failure(
                    kind,
                    screen,
                    cursor_start,
                    profile.failure.as_ref(),
                    if profile.failure.is_some() { 40 } else { 12 },
                )
                .unwrap_or(detected);
        }
        unknown()
    }

    fn detect_failure(
        &self,
        kind: &str,
        screen: &Screen,
        above: usize,
        layout: Option<&super::input::FailureLayout>,
        lookback: usize,
    ) -> Option<Detection> {
        if !self
            .manifest
            .rules_for(kind)
            .any(|(_, rule)| rule.state == "failed")
        {
            return None;
        }
        let banner = error_banner(screen, above, layout, lookback)?;
        let failure = self.detect_states(kind, &banner, &["failed"]);
        failure.rule.as_ref()?;
        Some(Detection {
            evidence: vec![super::redact(&super::collapse(&banner)).0],
            ..failure
        })
    }
}

/// Hash the complete verified block, including status labels, styles and geometry.
fn composer_fingerprint(screen: &Screen, upper: usize) -> u64 {
    let mut hash = DefaultHasher::new();
    (screen.cols, screen.rows.len(), upper).hash(&mut hash);
    for (i, row) in screen.rows.iter().enumerate().skip(upper) {
        (row.len(), screen.wrapped.get(i).copied().unwrap_or(false)).hash(&mut hash);
        for cell in row {
            cell.text.hash(&mut hash);
            for seyal_protocol::screen::Rgb(r, g, b) in [cell.fg, cell.bg] {
                (r, g, b).hash(&mut hash);
            }
            cell.flags.hash(&mut hash);
        }
    }
    hash.finish()
}

/// Read a contiguous error-coloured banner above an empty editor. Only declared chrome and
/// notice rows, and vertical space adjacent to them, can precede the banner.
pub(super) fn error_banner(
    screen: &Screen,
    above: usize,
    layout: Option<&super::input::FailureLayout>,
    lookback: usize,
) -> Option<String> {
    let mut rows = (0..above).rev().take(lookback).peekable();
    let mut notice_color = None;
    if let Some(spec) = layout {
        for expected in spec.chrome.iter().rev() {
            let i = rows.next()?;
            let matches = if expected.chars().count() == 1 {
                super::input::full_separator(screen, i, expected)
            } else {
                row_text(&screen.rows[i]).trim() == expected
            };
            if !matches {
                return None;
            }
        }
        if rows.peek().is_some_and(|&row| {
            let text = row_text(&screen.rows[row]);
            spec.optional_chrome.iter().any(|part| part == text.trim())
        }) {
            rows.next();
        }
        if let Some(prefix) = &spec.notice_id_prefix {
            while rows.peek().is_some_and(|&i| !row_has_content(&screen.rows[i])) {
                rows.next();
            }
            let notice = &screen.rows[rows.next()?];
            let mut ink = notice.iter().filter(|c| !c.text.trim().is_empty());
            let color = ink.next()?.fg;
            if error_colored(color)
                || ink.any(|c| c.fg != color)
                || rows.peek().is_none_or(|&i| !row_has_content(&screen.rows[i]))
                || !row_text(notice)
                    .trim()
                    .strip_prefix(prefix)
                    .is_some_and(|id| numbered_uuid(id.trim_start()))
            {
                return None;
            }
            notice_color = Some(color);
        }
        if let Some(notice) = &spec.notice {
            while rows
                .peek()
                .is_some_and(|i| !row_has_content(&screen.rows[*i]))
            {
                rows.next();
            }
            let mut seen = String::new();
            loop {
                let row = &screen.rows[rows.next()?];
                let mut visible = row.iter().filter(|cell| !cell.text.trim().is_empty());
                let color = visible.next()?.fg;
                if notice_color
                    .replace(color)
                    .is_some_and(|previous| color != previous)
                    || visible.any(|cell| cell.fg != color)
                {
                    return None;
                }
                let text = super::collapse(&row_text(row));
                seen = if seen.is_empty() {
                    text
                } else {
                    format!("{text} {seen}")
                };
                if &seen == notice {
                    break;
                }
                if !notice
                    .strip_suffix(&seen)
                    .is_some_and(|prefix| prefix.ends_with(' '))
                {
                    return None;
                }
            }
        }
    }
    let mut banner = rows
        .map(|i| &screen.rows[i])
        .skip_while(|row| !row_has_content(row))
        .take_while(|row| {
            row_has_content(row)
                && row
                    .iter()
                    .filter(|cell| !cell.text.trim().is_empty())
                    .all(|cell| {
                        error_colored(cell.fg) && notice_color != Some(cell.fg)
                    })
        })
        .map(|row| row_text(row).trim().to_owned())
        .collect::<Vec<_>>();
    banner.reverse();
    (!banner.is_empty()).then(|| banner.join("\n"))
}

fn error_colored(Rgb(red, green, blue): Rgb) -> bool {
    red > green && red > blue
}

fn numbered_uuid(id: &str) -> bool {
    let mut parts = id.split('-');
    [8, 4, 4, 4, 12].into_iter().all(|len| {
        parts.next().is_some_and(|part| {
            part.len() == len && part.bytes().all(|b| b.is_ascii_hexdigit())
        })
    }) && parts.next().is_some_and(|part| {
        (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit())
    }) && parts.next().is_none()
}

fn row_text(row: &seyal_protocol::screen::Row) -> String {
    let mut text = String::new();
    let mut skip_spacer = false;
    for cell in row {
        if std::mem::take(&mut skip_spacer) && cell.text.is_empty() {
            continue;
        }
        skip_spacer = cell.flags & WIDE != 0;
        text.push_str(if cell.text.is_empty() {
            " "
        } else {
            &cell.text
        });
    }
    text
}

fn row_has_content(row: &seyal_protocol::screen::Row) -> bool {
    row.iter()
        .any(|cell| !cell.text.is_empty() && !cell.text.trim().is_empty())
}

fn is_wide_spacer(row: &seyal_protocol::screen::Row, x: usize) -> bool {
    x > 0 && row[x - 1].flags & WIDE != 0 && row[x].text.is_empty()
}

fn row_text_at(row: &seyal_protocol::screen::Row, cell_x: usize) -> (String, String) {
    let mut before = String::new();
    let mut after = String::new();
    let mut skip_spacer = false;
    for (index, cell) in row.iter().enumerate() {
        if std::mem::take(&mut skip_spacer) && cell.text.is_empty() {
            continue;
        }
        skip_spacer = cell.flags & WIDE != 0;
        let target = if index < cell_x {
            &mut before
        } else {
            &mut after
        };
        target.push_str(if cell.text.is_empty() {
            " "
        } else {
            &cell.text
        });
    }
    (before, after)
}
