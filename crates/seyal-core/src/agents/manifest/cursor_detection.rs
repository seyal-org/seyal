use super::{Detection, Draft, Loaded, cursor_line};
use seyal_protocol::screen::{Screen, WIDE};

impl Loaded {
    /// Detect from one bounded live viewport window. Blocked and working keep priority even
    /// without a usable cursor; idle needs an exact composer anchor.
    pub(crate) fn detect_live(&self, kind: &str, screen: &Screen) -> Detection {
        let unknown = || Detection {
            state: "unknown",
            rule: None,
            scope: "none",
            evidence: vec![],
            fingerprint: String::new(),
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
        let detected = self.detect(kind, &window);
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
        if detected.state == "idle"
            && super::input::rendered_placeholder(screen, &profile).is_some()
        {
            return detected;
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
            return detected;
        }
        unknown()
    }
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
