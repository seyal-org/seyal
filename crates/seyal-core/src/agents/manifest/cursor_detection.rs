use std::hash::{DefaultHasher, Hash, Hasher};

use super::{
    Draft, Loaded, MAX_TAIL, Rule, collapse, cursor_line,
    footer::{Viewport, matching_rule_keys},
    redact, sha_hex, wrapped_rows,
};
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
    /// Detects state for `kind` from `text` with `rules_for(kind)`: blocked outranks working
    /// outranks idle, and within a state the kind's rules come first. Returns the matching rule so
    /// it can be explained.
    pub fn detect(&self, kind: &str, text: &str) -> Detection {
        let detected = self.detect_screen_rules(kind, text, None);
        if matches!(detected.state, "blocked" | "working") {
            return detected;
        }
        let profile = self.manifest.input_for(kind);
        if profile.boxed_activity.is_some() {
            let tail: Vec<_> = text.lines().rev().take(MAX_TAIL).collect();
            let rows: Vec<_> = tail.into_iter().rev().collect();
            if super::boxed_activity::frame(&rows, &profile).is_some() {
                return Detection {
                    state: "working",
                    rule: None,
                    scope: "composer",
                    evidence: vec![],
                    fingerprint: String::new(),
                    composer: None,
                };
            }
        }
        detected
    }

    fn detect_screen_rules(
        &self,
        kind: &str,
        text: &str,
        viewport: Option<Viewport<'_>>,
    ) -> Detection {
        self.detect_states_where(
            kind,
            text,
            &["blocked", "working", "idle"],
            |_| true,
            viewport,
        )
    }

    fn detect_cursor_rules(
        &self,
        kind: &str,
        text: &str,
        viewport: Option<Viewport<'_>>,
    ) -> Detection {
        self.detect_states_where(
            kind,
            text,
            &["blocked", "working", "idle"],
            |rule| {
                rule.footer_count
                    .as_ref()
                    .is_none_or(|footer| footer.queue_rows.is_none())
            },
            viewport,
        )
    }

    fn detect_states_where(
        &self,
        kind: &str,
        text: &str,
        states: &[&'static str],
        allowed: impl Fn(&Rule) -> bool,
        viewport: Option<Viewport<'_>>,
    ) -> Detection {
        // Newest line first, lower-cased once; each distinct tail is joined once.
        let lines: Vec<&str> = text.lines().rev().take(MAX_TAIL).collect();
        let low: Vec<String> = lines.iter().map(|l| l.to_lowercase()).collect();
        // The same tails in screen order with each row's spaces collapsed, joined at the row ends
        // with nothing and with a space: a narrow pane wraps a marker over rows.
        let mut joined: Vec<(usize, String, String, String)> = Vec::new();
        let input = std::cell::OnceCell::new();
        for &want in states {
            for (scope, rule) in self
                .manifest
                .rules_for(kind)
                .filter(|(_, r)| r.state == want && allowed(r))
            {
                let n = rule.tail.min(low.len());
                let at = match joined.iter().position(|(t, _, _, _)| *t == n) {
                    Some(i) => i,
                    None => {
                        let text = low[..n].join("\n");
                        let rows: Vec<String> =
                            low[..n].iter().rev().map(|l| collapse(l)).collect();
                        joined.push((n, text, rows.join(""), rows.join(" ")));
                        joined.len() - 1
                    }
                };
                let last_at = low[..n].iter().position(|l| !l.trim().is_empty());
                let last = last_at.map(|i| low[i].trim());
                let Some(has_keys) = matching_rule_keys(
                    rule,
                    (&joined[at].1, &joined[at].2, &joined[at].3),
                    last,
                    || input.get_or_init(|| self.manifest.input_for(kind)),
                    viewport,
                ) else {
                    continue;
                };
                // The rows the rule matched on; a marker wrapped over rows is on none alone, so
                // its rows are the ones it spans (the fingerprint then ignores what scrolls by).
                let mut show: Vec<usize> = (0..n)
                    .filter(|&i| {
                        rule.contains
                            .iter()
                            .any(|c| low[i].contains(&c.to_lowercase()))
                            || ((!rule.last_line.is_empty() || !rule.last_line_contains.is_empty())
                                && Some(i) == last_at)
                    })
                    .collect();
                for c in &rule.contains {
                    let c = c.to_lowercase();
                    if !low[..n].iter().any(|l| l.contains(&c))
                        && let Some(rows) = wrapped_rows(&low, n, &collapse(&c))
                    {
                        show.extend(rows);
                    }
                }
                show.sort_unstable_by(|a, b| b.cmp(a));
                show.dedup();
                let ev: Vec<String> = show
                    .into_iter()
                    .map(|i| redact(lines[i].trim()).0.chars().take(200).collect())
                    .collect();
                let fp = sha_hex(&[&rule.id, &ev.join("\n")])[..16].to_string();
                let mut rule = rule.clone();
                if !has_keys || rule.selected.is_some() {
                    rule.approve_keys.clear();
                    rule.deny_keys.clear();
                }
                return Detection {
                    state: want,
                    rule: Some(rule),
                    scope,
                    evidence: ev,
                    fingerprint: fp,
                    composer: None,
                };
            }
        }
        Detection {
            state: "unknown",
            rule: None,
            scope: "none",
            evidence: vec![],
            fingerprint: String::new(),
            composer: None,
        }
    }

    /// Whether `screen` shows a person's unsent text on the input line of `kind`.
    pub fn draft(&self, kind: &str, screen: &Screen) -> Draft {
        super::read_draft(screen, &self.manifest.input_for(kind))
    }

    /// Count native cancellation notices, optionally requiring the newest one to be
    /// beside the live empty editor. Keep older notices in the baseline for comparison.
    pub(crate) fn approval_cancel_notices(
        &self,
        kind: &str,
        screen: &Screen,
        beside_editor: bool,
    ) -> Option<u16> {
        let profile = self.manifest.input_for(kind);
        let spec = profile.approval_cancelled.as_ref()?;
        if screen.scroll.offset != 0 {
            return None;
        }
        let end = if beside_editor {
            if let Some(editor) = super::input::rendered_composer(screen, &profile) {
                if editor.working || editor.draft.0 != Draft::Absent {
                    return None;
                }
                editor.upper_separator
            } else {
                let (draft, _) = cursor_line(screen, &profile)?;
                if draft != Draft::Absent {
                    return None;
                }
                usize::from(screen.cursor?.y)
            }
        } else {
            screen.rows.len()
        };
        let mut count = 0_u16;
        let mut last = None;
        let mut detail = None;
        for (i, cells) in screen
            .rows
            .iter()
            .enumerate()
            .take(end)
            .skip(end.saturating_sub(200))
        {
            let row = row_text(cells);
            let text = row.trim_end().trim_end_matches(spec.right_border).trim();
            if text.is_empty() {
                continue;
            }
            if text == spec.summary && detail.is_some_and(|previous| i - previous <= 3) {
                count += 1;
                last = Some(i);
            }
            detail = text
                .strip_prefix(&spec.detail_prefix)
                .and_then(|label| label.strip_suffix(')'))
                .is_some_and(|label| !label.is_empty())
                .then_some(i);
        }
        if beside_editor && last.is_none_or(|i| end - i > 5) {
            return None;
        }
        Some(count)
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
            .map(|row| row_text(row))
            .collect();
        let window = physical
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        let detected = self.detect_screen_rules(
            kind,
            &window,
            Some(Viewport::new(screen, start, last_content)),
        );
        if matches!(detected.state, "blocked" | "working") {
            return detected;
        }
        let cursor_status = screen.cursor.and_then(|cursor| {
            let y = cursor.y as usize;
            (y < screen.rows.len() && y != last_content).then(|| {
                let cursor_start = y.saturating_sub(199);
                if cursor_start >= start && y <= last_content {
                    self.detect_cursor_rules(
                        kind,
                        &physical[cursor_start - start..=y - start].join("\n"),
                        Some(Viewport::new(screen, cursor_start, y)),
                    )
                } else {
                    let rows = screen.rows[cursor_start..=y]
                        .iter()
                        .map(|row| row_text(row))
                        .collect::<Vec<_>>();
                    self.detect_cursor_rules(
                        kind,
                        &rows.join("\n"),
                        Some(Viewport::new(screen, cursor_start, y)),
                    )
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
        let working = || Detection {
            state: "working",
            scope: "composer",
            ..unknown()
        };
        if working_frame(screen, &profile, last_content) {
            return working();
        }
        let idle_at = |detected: Detection, row: Option<usize>| {
            let allowed = |rule: &Rule| {
                rule.background_row.as_ref().is_none_or(|spec| {
                    row.is_some_and(|row| background_row(screen, row, last_content, spec).is_some())
                })
            };
            if detected.rule.as_ref().is_some_and(|rule| !allowed(rule)) {
                self.detect_states_where(kind, &window, &["idle"], allowed, None)
            } else {
                detected
            }
        };
        let observed_background = |detected: &Detection, composer: usize| {
            let spec = detected.rule.as_ref()?.background_row.as_ref()?;
            background_row(screen, composer, last_content, spec)
        };
        if let Some(editor) = super::input::rendered_composer(screen, &profile) {
            if editor.working
                || (profile.boxed_activity.is_some()
                    && super::boxed_activity::frame(
                        &physical.iter().map(String::as_str).collect::<Vec<_>>(),
                        &profile,
                    )
                    .is_some_and(|(spinner, upper)| {
                        super::boxed_activity::is_painted(
                            screen, start, spinner, upper, &profile, &editor,
                        )
                    }))
            {
                return working();
            }
            let mut detected = idle_at(detected, Some(editor.upper_separator + 1));
            if detected.state != "idle" || editor.draft.0 != Draft::Absent {
                return unknown();
            }
            if let Some(failure) = self.detect_failure(
                kind,
                screen,
                editor.upper_separator + usize::from(profile.failure.is_some()),
                profile.failure.as_ref(),
                40,
                observed_background(&detected, editor.upper_separator + 1).as_ref(),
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
        if profile
            .rendered_cursor
            .as_ref()
            .is_some_and(|spec| spec.boxed.is_some())
        {
            return unknown();
        }
        let Some(cursor) = screen.cursor else {
            let detected = idle_at(detected, None);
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
                .map(|row| row_text(row))
                .collect::<Vec<_>>()
                .join("")
        };
        let cursor_detection =
            if cursor_start == y && start == y && y == last_content && logical_line == window {
                detected.clone()
            } else {
                self.detect_cursor_rules(kind, &logical_line, None)
            };
        let cursor_detection = idle_at(cursor_detection, Some(cursor_start));
        let detected = idle_at(detected, Some(cursor_start));
        let detected = if detected.state == "unknown"
            && let Some(style) = &profile.styled
            && super::input::styled_placeholder(screen, style).is_some()
        {
            // Some frames are centered vertically, away from the screen's final version line.
            // A verified placeholder gives us the exact local bounds for the idle rule.
            let frame = screen.rows[y - 1..=y + 4]
                .iter()
                .map(|row| row_text(row))
                .collect::<Vec<_>>()
                .join("\n");
            self.detect_states_where(kind, &frame, &["idle"], |rule| rule.wait.is_none(), None)
        } else {
            detected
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
                        observed_background(&cursor_detection, cursor_start).as_ref(),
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
                    observed_background(&detected, cursor_start).as_ref(),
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
        background: Option<&VerifiedBackgroundRow>,
    ) -> Option<Detection> {
        if !self
            .manifest
            .rules_for(kind)
            .any(|(_, rule)| rule.state == "failed")
        {
            return None;
        }
        let observe = |banner: String, bound: Option<&str>| {
            let failure =
                self.detect_states_where(
                    kind,
                    &banner,
                    &["failed"],
                    |rule| {
                        bound.map_or_else(
                            || {
                                layout.is_none_or(|layout| {
                                    layout.plain_notice.iter().chain(&layout.plain_notices).all(
                                        |notice| notice.rule.as_deref() != Some(rule.id.as_str()),
                                    )
                                })
                            },
                            |id| rule.id == id,
                        )
                    },
                    None,
                );
            failure.rule.as_ref()?;
            Some(Detection {
                evidence: vec![super::redact(&super::collapse(&banner)).0],
                ..failure
            })
        };
        error_banner(screen, above, layout, lookback, background)
            .and_then(|banner| observe(banner, None))
            .or_else(|| {
                let (banner, bound) = plain_failure_banner(screen, above, layout?)?;
                observe(banner, bound)
            })
    }
}

fn plain_failure_banner<'a>(
    screen: &Screen,
    above: usize,
    layout: &'a super::input::FailureLayout,
) -> Option<(String, Option<&'a str>)> {
    for notice in layout.plain_notice.iter().chain(&layout.plain_notices) {
        // 'above' includes the upper separator of an already verified, empty box.
        let mode = above.checked_sub(2)?;
        if !row_text(&screen.rows[mode])
            .trim_start()
            .starts_with(&notice.mode_prefix)
        {
            continue;
        }
        let Some(end) =
            (mode.saturating_sub(6)..mode).rfind(|&row| row_has_content(&screen.rows[row]))
        else {
            continue;
        };
        if row_text(&screen.rows[end]).trim() != notice.last_line {
            continue;
        }
        let height = usize::from(notice.lookback.unwrap_or(6));
        if let Some(first) = (end.saturating_sub(height)..=end).rfind(|&row| {
            if !native_failure_bullet(&screen.rows[row], notice.header_prefix.is_some()) {
                return false;
            }
            notice.header_prefix.as_ref().is_none_or(|prefix| {
                row_text(&screen.rows[row])
                    .trim_start()
                    .strip_prefix('●')
                    .is_some_and(|text| text.trim_start().starts_with(prefix))
            })
        }) && notice.section_heading.as_ref().is_none_or(|heading| {
            screen.rows[first..=end]
                .iter()
                .any(|row| row_text(row).trim() == heading)
        }) {
            return Some((
                plain_notice_text(screen, first, end),
                notice.rule.as_deref(),
            ));
        }
    }

    let marker = layout.plain_before.as_ref()?;
    let hook = (above.saturating_sub(8)..above)
        .rfind(|&row| row_text(&screen.rows[row]).trim() == marker)?;
    let end = (hook.saturating_sub(3)..hook).rfind(|&row| row_has_content(&screen.rows[row]))?;
    let first = (end.saturating_sub(2)..=end)
        .rfind(|&row| native_failure_bullet(&screen.rows[row], false))?;
    Some((plain_notice_text(screen, first, end), None))
}

fn native_failure_bullet(row: &seyal_protocol::screen::Row, left_edge: bool) -> bool {
    let glyph = if left_edge {
        row.first()
    } else {
        row.iter().find(|cell| !cell.text.trim().is_empty())
    };
    glyph.is_some_and(|cell| cell.text == "●" && cell.flags == seyal_protocol::screen::BOLD)
}

fn plain_notice_text(screen: &Screen, first: usize, end: usize) -> String {
    screen.rows[first..=end]
        .iter()
        .map(|row| row_text(row))
        .collect::<Vec<_>>()
        .join("\n")
}

fn working_frame(screen: &Screen, profile: &super::InputProfile, footer: usize) -> bool {
    let Some(frame) = &profile.working_frame else {
        return false;
    };
    let Some(upper) = footer.checked_sub(3) else {
        return false;
    };
    row_text(&screen.rows[footer])
        .trim_start()
        .starts_with(&frame.footer)
        && super::input::full_separator(screen, upper, &frame.separator)
        && super::input::full_separator(screen, footer - 1, &frame.separator)
        && profile.marks.iter().any(|mark| {
            row_text(&screen.rows[footer - 2])
                .trim_start()
                .starts_with(mark)
        })
        && (upper.saturating_sub(2)..upper).any(|row| {
            row_text(&screen.rows[row])
                .trim_start()
                .starts_with(|ch| matches!(ch, '\u{2801}'..='\u{28ff}'))
        })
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
    background: Option<&VerifiedBackgroundRow>,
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
                    || background.is_some_and(|status| {
                        status.row == i && status.prefix.eq_ignore_ascii_case(expected)
                    })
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
            while rows
                .peek()
                .is_some_and(|&i| !row_has_content(&screen.rows[i]))
            {
                rows.next();
            }
            let notice = &screen.rows[rows.next()?];
            let mut ink = notice.iter().filter(|c| !c.text.trim().is_empty());
            let color = ink.next()?.fg;
            if error_colored(color)
                || ink.any(|c| c.fg != color)
                || rows
                    .peek()
                    .is_none_or(|&i| !row_has_content(&screen.rows[i]))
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
        .skip_while(|&i| {
            !row_has_content(&screen.rows[i])
                || background.is_some_and(|status| status.row == i && status.prefix.is_empty())
        })
        .map(|i| &screen.rows[i])
        .take_while(|row| {
            row_has_content(row)
                && row
                    .iter()
                    .filter(|cell| !cell.text.trim().is_empty())
                    .all(|cell| error_colored(cell.fg) && notice_color != Some(cell.fg))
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
        parts
            .next()
            .is_some_and(|part| part.len() == len && part.bytes().all(|b| b.is_ascii_hexdigit()))
    }) && parts.next().is_some_and(|part| {
        (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit())
    }) && parts.next().is_none()
}

pub(super) struct VerifiedBackgroundRow {
    row: usize,
    prefix: String,
}

fn background_row(
    screen: &Screen,
    composer: usize,
    last_content: usize,
    spec: &super::BackgroundRow,
) -> Option<VerifiedBackgroundRow> {
    let row = if spec.offset == 0 {
        last_content
    } else {
        composer.checked_add_signed(isize::from(spec.offset))?
    };
    let line = row_text(screen.rows.get(row)?).to_lowercase();
    let prefix = spec.before.to_lowercase();
    std::iter::once(&spec.after)
        .chain(&spec.alternate_after)
        .find_map(|suffix| {
            let head = line.trim_end().strip_suffix(&suffix.to_lowercase())?;
            if spec.text {
                let label = head.trim_start().strip_prefix(&prefix)?;
                return (!label.trim().is_empty()).then(|| VerifiedBackgroundRow {
                    row,
                    prefix: line.trim().to_owned(),
                });
            }
            let digits = head.trim_end_matches(|c: char| c.is_ascii_digit());
            let preceding = if prefix.is_empty() {
                (digits.is_empty() || digits.ends_with(char::is_whitespace)).then_some(digits)?
            } else {
                digits.strip_suffix(&prefix)?
            };
            head[digits.len()..]
                .parse::<u32>()
                .ok()
                .filter(|&n| n > 0)?;
            Some(VerifiedBackgroundRow {
                row,
                prefix: preceding.trim().to_owned(),
            })
        })
}

pub(super) fn row_text(row: &[seyal_protocol::screen::Cell]) -> String {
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
