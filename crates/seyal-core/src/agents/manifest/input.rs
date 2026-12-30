//! Where an agent's input line is and what on it is a person's unsent draft (#374).
//!
//! The data is a kind's `input` profile (the shared `generic` one fills what a kind leaves
//! out). The input line is the row the cursor is on, followed upwards over soft-wrapped rows. It
//! counts only if it starts, after any box border, with one of the profile's marks. Faint (dim)
//! cells are never a draft: agent CLIs show a placeholder or a suggested prompt that way. Text
//! matching one of the profile's placeholders is not a draft either.

use serde::{Deserialize, Serialize};

use seyal_protocol::screen::{FAINT, Rgb, Screen, WIDE};

/// Cap on each list of an input profile and on every string in it.
pub(super) const MAX_ITEMS: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputProfile {
    /// The input line begins with one of these (after a border). Without any, the screen cannot
    /// say where the input is.
    #[serde(default)]
    pub marks: Vec<String>,
    /// Box-drawing characters trimmed from both ends of the line before the mark is looked for.
    #[serde(default)]
    pub borders: Vec<String>,
    /// Text the input line starts with (lower-case compare) while the cursor is at its start: a
    /// hint, not a draft. Dimmed text needs no entry here.
    #[serde(default)]
    pub placeholders: Vec<String>,
    /// Optional profile-specific, style-bound placeholder geometry. It can only classify one
    /// exact single-row hint; ordinary `placeholders` remain the text-only mechanism.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub styled: Option<StyledPlaceholder>,
    /// Delay after paste before sending Enter to the same PTY.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste_submit_delay_ms: Option<u16>,
    /// Evidence for an empty composer that draws an inverted blank instead of a VT cursor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendered_cursor: Option<RenderedCursor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<FailureLayout>,
    /// Style of a composer that paints a cursor over the first suggestion glyph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub painted_suggestion: Option<PaintedSuggestion>,
    /// Native lines that together confirm a cancelled tool approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_cancelled: Option<ApprovalCancelled>,
    /// A spinning turn above a ruled editor with an interrupt footer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_frame: Option<WorkingFrame>,
    /// Mode, spinner, and steering hint of an active boxed editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boxed_activity: Option<super::boxed_activity::BoxedActivity>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalCancelled {
    pub detail_prefix: String,
    pub summary: String,
    pub right_border: char,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingFrame {
    pub footer: String,
    pub separator: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaintedSuggestion {
    pub border: char,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_foreground: Option<Rgb>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedCursor {
    pub column: u8,
    /// This profile signals active work even when the rest of the viewport is moving.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settle_on_composer: bool,
    #[serde(default)]
    pub footer: String,
    pub footer_rows: u8,
    /// Inclusive upper bound on rows below the lower separator for a framed editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footer_rows_max: Option<u8>,
    /// Minimum leading blank cells on every nonblank row beneath a framed editor.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub footer_indent: u8,
    pub separators: Vec<String>,
    /// A markless editor with a blank row and full-width separators.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blank: bool,
    /// Footer rows between the lower separator and the row matched by `footer`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub footer_gap: u8,
    /// The cursor may cover the first glyph of a styled placeholder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inverted_hint: bool,
    /// Full-width enclosure with a fixed number of interior rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boxed: Option<BoxedComposer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxedComposer {
    /// Top left, top right, bottom left, bottom right.
    pub corners: [char; 4],
    pub side: char,
    pub rows: u8,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub markless: bool,
    /// The horizontal rails can contain inline status labels between their ends.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rail_labels: bool,
    /// An interrupt status replaces the fill at the start of the lower rail.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub resting_rail_fill: u8,
    /// An inverted first glyph followed by faint ink is a rotating suggestion.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub faint_hint: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureLayout {
    /// Rows above the composer, in screen order. A glyph denotes a full-width separator.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chrome: Vec<String>,
    /// Allowed spellings of one optional row immediately above the fixed chrome.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub optional_chrome: Vec<String>,
    /// An exact, possibly wrapped notice between the banner and the composer chrome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    /// A single muted notice with this prefix followed by a hexadecimal UUID and decimal suffix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_id_prefix: Option<String>,
    /// A hook summary immediately after an uncolored native failure banner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_before: Option<String>,
    /// A native uncolored notice ending immediately above the boxed composer's mode row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_notice: Option<PlainFailureNotice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plain_notices: Vec<PlainFailureNotice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlainFailureNotice {
    pub last_line: String,
    pub mode_prefix: String,
    /// Also require a left-edge native bullet followed by this prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_prefix: Option<String>,
    /// A heading inside the notice, without its surrounding blank rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_heading: Option<String>,
    /// Search this many rows upward from the tail (six if absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookback: Option<u8>,
    /// Restrict this detector rule to evidence from this particular notice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyledPlaceholder {
    pub mark: String,
    pub gap: u8,
    pub prefix: String,
    pub suffix: String,
    pub quote: String,
    pub mode_label: String,
    pub rule: String,
    pub rule_fill: String,
    pub rule_fill_cells: u8,
    pub footer_key: String,
    pub footer_caption: String,
    pub footer_right: u8,
    /// Use the composer rule's right edge as the footer origin.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub footer_from_rule: bool,
}

impl InputProfile {
    /// Fields this profile leaves empty come from `base`.
    pub(super) fn over(&self, base: &InputProfile) -> InputProfile {
        let pick = |own: &Vec<String>, other: &Vec<String>| {
            if own.is_empty() {
                other.clone()
            } else {
                own.clone()
            }
        };
        let rendered_cursor = self
            .rendered_cursor
            .clone()
            .or_else(|| base.rendered_cursor.clone());
        let boxed_activity = self.boxed_activity.clone().or_else(|| {
            // The inherited activity detector needs the effective composer's box.
            rendered_cursor.as_ref()?.boxed.as_ref()?;
            base.boxed_activity.clone()
        });
        InputProfile {
            marks: pick(&self.marks, &base.marks),
            borders: pick(&self.borders, &base.borders),
            placeholders: pick(&self.placeholders, &base.placeholders),
            styled: self.styled.clone().or_else(|| base.styled.clone()),
            paste_submit_delay_ms: self.paste_submit_delay_ms.or(base.paste_submit_delay_ms),
            rendered_cursor,
            failure: self.failure.clone().or_else(|| base.failure.clone()),
            approval_cancelled: self
                .approval_cancelled
                .clone()
                .or_else(|| base.approval_cancelled.clone()),
            working_frame: self
                .working_frame
                .clone()
                .or_else(|| base.working_frame.clone()),
            boxed_activity,
            painted_suggestion: self
                .painted_suggestion
                .clone()
                .or_else(|| base.painted_suggestion.clone()),
        }
    }

    pub(super) fn validate(&self) -> Result<(), &'static str> {
        if self.paste_submit_delay_ms.is_some_and(|delay| delay > 250) {
            return Err("paste submission delay exceeds 250 ms");
        }
        if self
            .painted_suggestion
            .as_ref()
            .is_some_and(|hint| hint.border.is_control() || hint.border.is_whitespace())
        {
            return Err("bad painted suggestion border");
        }
        if self.approval_cancelled.as_ref().is_some_and(|spec| {
            !valid_screen_text(&spec.detail_prefix, 100)
                || !valid_screen_text(&spec.summary, 100)
                || spec.right_border.is_control()
                || spec.right_border.is_whitespace()
        }) {
            return Err("bad approval cancellation layout");
        }
        if self.boxed_activity.as_ref().is_some_and(|frame| {
            self.rendered_cursor
                .as_ref()
                .is_none_or(|spec| spec.boxed.is_none())
                || [&frame.mode_prefix, &frame.interrupt_suffix, &frame.hint]
                    .into_iter()
                    .any(|text| !valid_screen_text(text, 128))
        }) {
            return Err("bad boxed activity frame");
        }
        if self.working_frame.as_ref().is_some_and(|frame| {
            !valid_screen_text(&frame.footer, 64)
                || frame.separator.chars().count() != 1
                || !valid_screen_text(&frame.separator, 4)
        }) {
            return Err("bad working frame");
        }
        for list in [&self.marks, &self.borders, &self.placeholders] {
            if list.len() > MAX_ITEMS
                || list
                    .iter()
                    .any(|s| s.len() > 64 || s.chars().any(char::is_control))
            {
                return Err("bad input profile");
            }
        }
        if self.styled.as_ref().is_some_and(|s| {
            s.mark.is_empty()
                || s.prefix.is_empty()
                || s.suffix.is_empty()
                || s.quote.is_empty()
                || s.mode_label.is_empty()
                || s.rule.is_empty()
                || s.rule_fill.is_empty()
                || s.footer_key.is_empty()
                || s.footer_caption.is_empty()
                || s.gap > 8
                || usize::from(s.footer_right)
                    < s.footer_key.chars().count() + s.footer_caption.chars().count()
                || [
                    &s.mark,
                    &s.prefix,
                    &s.suffix,
                    &s.quote,
                    &s.mode_label,
                    &s.rule,
                    &s.rule_fill,
                    &s.footer_key,
                    &s.footer_caption,
                ]
                .iter()
                .any(|v| v.len() > 64 || v.chars().any(char::is_control))
        }) {
            return Err("bad styled input profile");
        }
        if self.rendered_cursor.as_ref().is_some_and(|r| {
            r.column > 16
                || r.footer_gap > 4
                || r.footer_indent > 16
                || (r.footer_indent != 0 && r.footer_rows_max.is_none())
                || (!r.blank && r.footer_gap != 0)
                || (!r.blank && r.column < 2)
                || (r.blank && r.inverted_hint)
                || match r.footer_rows_max {
                    None => !(1..=4).contains(&r.footer_rows) || r.footer.is_empty(),
                    Some(max) => {
                        (!r.inverted_hint && r.boxed.is_none()) || max > 8 || max < r.footer_rows
                    }
                }
                || r.boxed.as_ref().is_some_and(|b| {
                    r.footer_rows_max.is_none()
                        || r.inverted_hint
                        || r.blank
                        || !(1..=8).contains(&b.rows)
                        || b.resting_rail_fill > 8
                        || (b.resting_rail_fill != 0 && !b.rail_labels)
                        || b.corners
                            .iter()
                            .chain([&b.side])
                            .any(|ch| ch.is_whitespace() || ch.is_control())
                })
                || r.footer.len() > 64
                || r.footer.chars().any(char::is_control)
                || r.separators.is_empty()
                || r.separators.len() > 4
                || r.separators.iter().any(|s| {
                    s.chars().count() != 1 || s.chars().any(|c| c.is_whitespace() || c.is_control())
                })
        }) {
            return Err("bad rendered cursor input profile");
        }
        if self.failure.as_ref().is_some_and(|layout| {
            layout
                .plain_before
                .as_ref()
                .is_some_and(|row| !valid_screen_text(row, 64))
                || layout.plain_notices.len() > 4
                || layout
                    .plain_notice
                    .iter()
                    .chain(&layout.plain_notices)
                    .any(|notice| {
                        !valid_screen_text(&notice.last_line, 128)
                            || !valid_screen_text(&notice.mode_prefix, 64)
                            || notice
                                .header_prefix
                                .as_ref()
                                .is_some_and(|s| !valid_screen_text(s, 64))
                            || notice
                                .section_heading
                                .as_ref()
                                .is_some_and(|s| !valid_screen_text(s, 128))
                            || notice
                                .lookback
                                .is_some_and(|rows| !(1..=24).contains(&rows))
                            || notice
                                .rule
                                .as_ref()
                                .is_some_and(|id| !valid_screen_text(id, 64))
                    })
                || layout.chrome.len() > 6
                || layout.optional_chrome.len() > 8
                || layout
                    .optional_chrome
                    .iter()
                    .any(|row| !valid_screen_text(row, 128))
                || layout.chrome.iter().any(|row| !valid_screen_text(row, 128))
                || layout
                    .notice
                    .as_ref()
                    .is_some_and(|notice| !valid_screen_text(notice, 256))
                || layout
                    .notice_id_prefix
                    .as_ref()
                    .is_some_and(|prefix| layout.notice.is_some() || !valid_screen_text(prefix, 64))
        }) {
            return Err("bad failure layout");
        }
        // A blank or one-character placeholder would turn every draft into a hint.
        if self
            .placeholders
            .iter()
            .any(|p| p.trim().chars().count() < 3)
            || self
                .marks
                .iter()
                .chain(&self.borders)
                .any(|s| s.trim().is_empty())
        {
            return Err("bad input profile");
        }
        Ok(())
    }
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

fn valid_screen_text(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max && !text.chars().any(char::is_control)
}

/// What the screen says about a person's unsent text on the input line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draft {
    /// Text a person typed is on the input line.
    Present,
    /// The input line is there and empty (or shows only a hint).
    Absent,
    /// The screen does not show an input line this profile knows.
    Unknown,
}

/// How far from the bottom the input line is looked for when the cursor does not show it.
const SCAN_ROWS: usize = 12;

/// Reads the input line of `screen` with `profile`.
pub fn read_draft(screen: &Screen, profile: &InputProfile) -> Draft {
    input_line(screen, profile).0
}

/// The verdict and the text on the input line (the draft, or the hint, without the mark).
///
/// The line is the row the cursor is on, followed upwards over soft-wrapped rows. When the cursor
/// is hidden, or is not on a row that starts with a mark, the newest row in view that starts
/// with one is the input line.
pub fn input_line(screen: &Screen, profile: &InputProfile) -> (Draft, String) {
    if screen.scroll.offset != 0 {
        return (Draft::Unknown, String::new());
    }
    if let Some(styled) = &profile.styled
        && let Some(found) = styled_placeholder(screen, styled)
    {
        return (Draft::Absent, found);
    }
    if let Some(editor) = rendered_composer(screen, profile) {
        return editor.draft;
    }
    if profile
        .rendered_cursor
        .as_ref()
        .is_some_and(|spec| spec.boxed.is_some())
    {
        return (Draft::Unknown, String::new());
    }
    if let Some((_, text)) = super::painted_suggestion::find(screen, profile) {
        return (Draft::Absent, text);
    }
    if let Some(cursor) = screen.cursor
        && let Some(found) = from_row(screen, profile, cursor.y as usize, Some(cursor.x as usize))
    {
        return found;
    }
    let last = screen.rows.len();
    for row in (last.saturating_sub(SCAN_ROWS)..last).rev() {
        if let Some(found) = from_row(screen, profile, row, None) {
            return found;
        }
    }
    (Draft::Unknown, String::new())
}

/// What the painted editor says about the draft and where its upper separator sits.
pub(super) struct RenderedComposer {
    pub upper_separator: usize,
    pub working: bool,
    pub draft: (Draft, String),
}

/// Read a software cursor only inside a bounded profile-declared editor.
pub(super) fn rendered_composer(
    screen: &Screen,
    profile: &InputProfile,
) -> Option<RenderedComposer> {
    let spec = profile.rendered_cursor.as_ref()?;
    if screen.scroll.offset != 0 || screen.cursor.is_some() {
        return None;
    }
    let last = screen
        .rows
        .iter()
        .rposition(|row| row.iter().any(|cell| !cell.text.trim().is_empty()))?;
    if let Some(max) = spec.footer_rows_max {
        return framed_composer(screen, profile, spec, last, max);
    }
    let footer_row = last.checked_sub(usize::from(spec.footer_rows.checked_sub(1)?))?;
    let footer = &screen.rows[footer_row];
    let label = footer.iter().position(|c| !c.text.trim().is_empty())?;
    let footer_text = row_text(footer);
    if spec.blank {
        if !footer_text.contains(&spec.footer) {
            return None;
        }
        return blank_composer(screen, spec, footer_row);
    }
    if spec.inverted_hint {
        if !footer_text.contains(&spec.footer) {
            return None;
        }
    } else if !footer_text.trim_start().starts_with(&spec.footer) {
        return None;
    }
    let row = footer_row.checked_sub(2)?;
    let above = row.checked_sub(1)?;
    if spec.inverted_hint {
        if ![above, row + 1].into_iter().all(|index| {
            spec.separators
                .iter()
                .any(|separator| full_separator(screen, index, separator))
        }) {
            return None;
        }
        return marked_composer(screen, profile, spec, above, row + 1);
    }
    let cells = &screen.rows[row];
    let x = usize::from(spec.column);
    let cursor = cells.get(x)?;
    let blank = cells.first()?;
    let mark = row_text(cells.get(..x)?).trim().to_owned();
    if !profile.marks.contains(&mark)
        || !inverted_cell(cursor, blank)
        || !cursor.text.trim().is_empty()
        || screen.wrapped.get(above) == Some(&true)
        || screen.wrapped.get(row) == Some(&true)
    {
        return None;
    }
    for border in [screen.rows.get(above)?, screen.rows.get(row + 1)?] {
        if !border.iter().any(|c| spec.separators.contains(&c.text))
            || border
                .iter()
                .any(|c| !c.text.trim().is_empty() && !spec.separators.contains(&c.text))
        {
            return None;
        }
    }
    let hint = cells.get(x + 1..)?;
    let text = row_text(hint).trim().to_owned();
    if !profile.placeholders.contains(&text)
        || hint
            .iter()
            .filter(|c| !c.text.trim().is_empty())
            .any(|c| c.fg != footer[label].fg || c.bg != blank.bg || c.flags != 0)
    {
        return None;
    }
    Some(RenderedComposer {
        upper_separator: above,
        working: false,
        draft: (Draft::Absent, String::new()),
    })
}

/// Find a complete editor frame at the live bottom. The finite footer range allows a
/// user-defined status line, but never authorizes a box higher in the viewport.
fn framed_composer(
    screen: &Screen,
    profile: &InputProfile,
    spec: &RenderedCursor,
    last: usize,
    max: u8,
) -> Option<RenderedComposer> {
    for count in spec.footer_rows..=max {
        let Some(lower) = last.checked_sub(usize::from(count)) else {
            break;
        };
        let footer = &screen.rows[lower + 1..last + 1];
        if footer.iter().any(|row| {
            row.iter()
                .take(usize::from(spec.footer_indent))
                .any(|cell| !cell.text.trim().is_empty())
        }) || (!spec.footer.is_empty()
            && !footer
                .last()
                .is_some_and(|row| row_text(row).contains(&spec.footer)))
        {
            continue;
        }
        if let Some(boxed) = &spec.boxed {
            if let Some(editor) = boxed_composer(screen, profile, spec, boxed, lower) {
                return Some(editor);
            }
            continue;
        }
        let Some(border) = screen.rows[lower].first() else {
            continue;
        };
        if !spec.separators.contains(&border.text) || !full_separator(screen, lower, &border.text) {
            continue;
        }
        let upper = (lower.saturating_sub(SCAN_ROWS)..lower.saturating_sub(1)).rfind(|row| {
            full_separator(screen, *row, &border.text) && screen.rows[*row].first() == Some(border)
        });
        if let Some(upper) = upper {
            // The last complete box wins. Do not read past its contents to an older composer.
            return marked_composer(screen, profile, spec, upper, lower);
        }
    }
    None
}

fn boxed_composer(
    screen: &Screen,
    profile: &InputProfile,
    spec: &RenderedCursor,
    boxed: &BoxedComposer,
    lower: usize,
) -> Option<RenderedComposer> {
    let upper = lower.checked_sub(usize::from(boxed.rows) + 1)?;
    let right = usize::from(screen.cols).checked_sub(1)?;
    let x = usize::from(spec.column);
    if right <= x + 1
        || (upper..=lower)
            .any(|i| screen.rows[i].len() != right + 1 || screen.wrapped.get(i) == Some(&true))
    {
        return None;
    }
    let [nw, ne, sw, se] = boxed.corners.map(|ch| ch.to_string());
    let style = &screen.rows[upper][0];
    let edge = |c: &seyal_protocol::screen::Cell, glyph: &str| {
        c.text == glyph && c.fg == style.fg && c.bg == style.bg && c.flags == 0
    };
    let rail = |row: usize, left: &str, end: &str, horizontal: &str| {
        let cells = &screen.rows[row];
        edge(&cells[0], left)
            && edge(&cells[right], end)
            && edge(&cells[1], horizontal)
            && edge(&cells[right - 1], horizontal)
            && (boxed.rail_labels || cells[1..right].iter().all(|c| edge(c, horizontal)))
    };
    let horizontal = spec
        .separators
        .iter()
        .find(|glyph| rail(upper, &nw, &ne, glyph))?;
    let lower_cells = &screen.rows[lower];
    if !edge(&lower_cells[0], &sw) || !edge(&lower_cells[right], &se) {
        return None;
    }
    let fill = usize::from(boxed.resting_rail_fill);
    let working = fill != 0
        && !lower_cells
            .get(1..=fill)
            .is_some_and(|cells| cells.iter().all(|cell| edge(cell, horizontal)));
    if !working && !rail(lower, &sw, &se, horizontal) {
        return None;
    }
    let side = boxed.side.to_string();
    let (first, continuation) = screen.rows[upper + 1..lower].split_first()?;
    if std::iter::once(first)
        .chain(continuation)
        .any(|row| !edge(&row[0], &side) || !edge(&row[right], &side))
    {
        return None;
    }
    let prefix = &first[1..x];
    let valid_prefix = if boxed.markless {
        prefix
            .iter()
            .all(|c| c.text.trim().is_empty() && c.flags == 0)
    } else {
        let text = row_text(prefix);
        profile.marks.iter().any(|mark| mark == text.trim())
    };
    if !valid_prefix {
        return None;
    }
    let tail = &first[x + 1..right];
    let faint_hint = boxed.faint_hint
        && inverted_style(&first[x], &first[x + 1])
        && tail.iter().any(|cell| !cell.text.trim().is_empty())
        && tail
            .iter()
            .filter(|cell| !cell.text.trim().is_empty())
            .all(|cell| {
                cell.flags == FAINT && cell.fg == first[x + 1].fg && cell.bg == first[x + 1].bg
            })
        && continuation
            .iter()
            .all(|row| row[1..right].iter().all(|cell| cell.text.trim().is_empty()));
    let body = std::iter::once(&first[x..right]).chain(continuation.iter().map(|r| &r[1..right]));
    let text = editor_text(body);
    let draft = if faint_hint {
        (Draft::Absent, String::new())
    } else if !text.trim().is_empty() {
        (Draft::Present, text)
    } else {
        let base = &first[x + 1];
        let cursor = &first[x];
        let plain_blank =
            |c: &seyal_protocol::screen::Cell| c.fg == base.fg && c.bg == base.bg && c.flags == 0;
        let plain_prefix = if boxed.markless {
            prefix.iter().all(plain_blank)
        } else {
            !prefix
                .iter()
                .any(|c| c.text.trim().is_empty() && inverted_cell(c, base))
        };
        if !inverted_cell(cursor, base)
            || !plain_prefix
            || std::iter::once(&first[x + 1..right])
                .chain(continuation.iter().map(|row| &row[1..right]))
                .flatten()
                .any(|c| !plain_blank(c))
        {
            return None;
        }
        (Draft::Absent, String::new())
    };
    Some(RenderedComposer {
        upper_separator: upper,
        working,
        draft,
    })
}

fn marked_composer(
    screen: &Screen,
    profile: &InputProfile,
    spec: &RenderedCursor,
    upper: usize,
    lower: usize,
) -> Option<RenderedComposer> {
    let rows = &screen.rows[upper + 1..lower];
    let (first, continuation) = rows.split_first()?;
    let x = usize::from(spec.column);
    let mark = row_text(first.get(..x)?);
    if !profile
        .marks
        .iter()
        .any(|candidate| candidate == mark.trim())
    {
        return None;
    }
    let text =
        editor_text(std::iter::once(first.get(x..)?).chain(continuation.iter().map(Vec::as_slice)));
    let base = first.get(x.checked_sub(1)?)?;
    let tail = first.get(x + 1..)?;
    let ideal_cursor = continuation.is_empty()
        && screen.wrapped.get(upper + 1) != Some(&true)
        && first.get(x).is_some_and(|cell| inverted_cell(cell, base));
    if ideal_cursor
        && let Some((painted, text)) = super::painted_suggestion::find(screen, profile)
        && painted == upper + 1
        // A red banner requires the exact retry placeholder, even for a dimmed line.
        && profile.failure.as_ref().is_none_or(|layout| {
            super::cursor_detection::error_banner(screen, upper + 1, Some(layout), 40, None).is_none()
        })
    {
        return Some(RenderedComposer {
            upper_separator: upper,
            working: false,
            draft: (Draft::Absent, text),
        });
    }
    let hint = ideal_cursor
        && profile.placeholders.iter().any(|p| p == &text)
        && tail
            .iter()
            .filter(|cell| !cell.text.trim().is_empty())
            .all(|cell| {
                cell.bg == base.bg
                    && ((cell.fg == base.fg && cell.flags == FAINT)
                        || (cell.flags == 0
                            && cell.fg != base.fg
                            && profile
                                .painted_suggestion
                                .as_ref()
                                .and_then(|hint| hint.plain_foreground)
                                == Some(cell.fg)))
            });
    let blank = text.trim().is_empty()
        && tail
            .iter()
            .all(|c| c.fg == base.fg && c.bg == base.bg && c.flags == 0);
    let draft = if ideal_cursor && (blank || hint) {
        Draft::Absent
    } else if !text.trim().is_empty() {
        Draft::Present
    } else {
        return None;
    };
    Some(RenderedComposer {
        upper_separator: upper,
        working: false,
        draft: (draft, text),
    })
}

fn editor_text<'a>(rows: impl Iterator<Item = &'a [seyal_protocol::screen::Cell]>) -> String {
    rows.map(|row| row_text_with_faint(row, true).trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

fn inverted_cell(
    cursor: &seyal_protocol::screen::Cell,
    blank: &seyal_protocol::screen::Cell,
) -> bool {
    blank.text.trim().is_empty() && inverted_style(cursor, blank)
}

fn inverted_style(
    cursor: &seyal_protocol::screen::Cell,
    base: &seyal_protocol::screen::Cell,
) -> bool {
    base.fg != base.bg && cursor.flags == 0 && cursor.fg == base.bg && cursor.bg == base.fg
}

fn blank_composer(
    screen: &Screen,
    spec: &RenderedCursor,
    footer: usize,
) -> Option<RenderedComposer> {
    let lower = footer.checked_sub(usize::from(spec.footer_gap) + 1)?;
    let separator = screen.rows[lower].first()?;
    if !spec.separators.contains(&separator.text) || !full_separator(screen, lower, &separator.text)
    {
        return None;
    }
    let upper = (lower.saturating_sub(SCAN_ROWS)..lower).rfind(|row| {
        full_separator(screen, *row, &separator.text)
            && screen.rows[*row].first() == Some(separator)
    })?;
    let rows = &screen.rows[upper + 1..lower];
    let text = rows
        .iter()
        .map(|row| row_text(row).trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n");
    let draft = if !text.trim().is_empty() {
        (Draft::Present, text)
    } else {
        let [row] = rows else { return None };
        let x = usize::from(spec.column);
        let cursor = row.get(x)?;
        let blank = row.get(if x == 0 { 1 } else { 0 })?;
        if !inverted_cell(cursor, blank)
            || row.iter().enumerate().any(|(index, cell)| {
                index != x && (cell.fg != blank.fg || cell.bg != blank.bg || cell.flags != 0)
            })
        {
            return None;
        }
        (Draft::Absent, String::new())
    };
    Some(RenderedComposer {
        upper_separator: upper,
        working: false,
        draft,
    })
}

pub(super) fn full_separator(screen: &Screen, row: usize, glyph: &str) -> bool {
    let cells = &screen.rows[row];
    screen.cols > 0
        && cells.len() == usize::from(screen.cols)
        && screen.wrapped.get(row) != Some(&true)
        && cells
            .first()
            .is_some_and(|first| first.text == glyph && cells.iter().all(|cell| cell == first))
}

pub(super) fn styled_placeholder(screen: &Screen, p: &StyledPlaceholder) -> Option<String> {
    let cursor = screen.cursor?;
    if screen.scroll.offset != 0 || cursor.y as usize >= screen.rows.len() {
        return None;
    }
    let row = cursor.y as usize;
    let cells = screen.rows.get(row)?;
    let marks: Vec<_> = cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.text == p.mark)
        .map(|(i, _)| i)
        .collect();
    if marks.len() != 1 {
        return None;
    }
    let anchor = marks[0];
    let start = anchor.checked_add(1 + p.gap as usize)?;
    if start >= cells.len() {
        return None;
    }
    if cells[..anchor].iter().any(|c| !c.text.trim().is_empty())
        || cells[anchor].flags != 0
        || cells[anchor + 1..start]
            .iter()
            .any(|c| !c.text.trim().is_empty() || c.flags != 0)
    {
        return None;
    }
    let (candidate, end) = candidate_cells(cells, start)?;
    if cursor.x as usize != start
        || candidate.is_empty()
        || !candidate.starts_with(&p.prefix)
        || !candidate.ends_with(&p.suffix)
    {
        return None;
    }
    if candidate.len() < p.prefix.len() + p.suffix.len()
        || candidate[p.prefix.len()..candidate.len() - p.suffix.len()].contains(&p.quote)
        || candidate[p.prefix.len()..candidate.len() - p.suffix.len()]
            .trim()
            .is_empty()
    {
        return None;
    }
    if cells[end..].iter().any(|c| !c.text.trim().is_empty()) {
        return None;
    }
    if cells
        .iter()
        .enumerate()
        .any(|(i, c)| i != anchor && i >= start && i < end && c.flags != 0)
    {
        return None;
    }
    let color = cells.get(start)?.fg;
    if cells[start..end]
        .iter()
        .any(|c| c.fg != color || c.flags != 0)
    {
        return None;
    }
    if screen
        .wrapped
        .get(row.wrapping_sub(1))
        .copied()
        .unwrap_or(false)
        || screen.wrapped.get(row).copied().unwrap_or(false)
    {
        return None;
    }
    for (offset, expected) in [
        (-1isize, p.mark.as_str()),
        (1, p.mark.as_str()),
        (2, p.mode_label.as_str()),
    ] {
        let target = row.checked_add_signed(offset)?;
        let target_cells = screen.rows.get(target)?;
        if offset == -1 || offset == 1 {
            if !exact_row(target_cells, anchor, &p.mark) {
                return None;
            }
        } else if !text_at(
            target_cells,
            anchor,
            &format!("{}{}{}", p.mark, " ".repeat(p.gap as usize), expected),
        ) {
            return None;
        }
        if screen.wrapped.get(target).copied().unwrap_or(false) {
            return None;
        }
    }
    let rule_row = screen.rows.get(row.checked_add(3)?)?;
    let rule_end = anchor
        .checked_add(p.rule.chars().count())?
        .checked_add(usize::from(p.rule_fill_cells))?;
    if rule_end > rule_row.len()
        || !text_at(
            rule_row,
            anchor,
            &format!(
                "{}{}",
                p.rule,
                p.rule_fill.repeat(usize::from(p.rule_fill_cells))
            ),
        )
        || rule_row[rule_end..]
            .iter()
            .any(|c| !c.text.trim().is_empty() || c.flags != 0)
        || screen.wrapped.get(row + 3).copied().unwrap_or(false)
    {
        return None;
    }
    let footer_row = screen.rows.get(row.checked_add(4)?)?;
    if screen.wrapped.get(row + 4).copied().unwrap_or(false) {
        return None;
    }
    let footer_origin = if p.footer_from_rule {
        rule_end
    } else {
        screen.cols as usize
    };
    let footer_start = footer_origin.checked_sub(usize::from(p.footer_right))?;
    let key_end = footer_start + p.footer_key.chars().count();
    let caption_start = key_end + 1;
    let caption_end = caption_start + p.footer_caption.chars().count();
    if caption_end > footer_row.len() {
        return None;
    }
    if read_cells(footer_row, footer_start)? != p.footer_key
        || read_cells(footer_row, caption_start)? != p.footer_caption
    {
        return None;
    }
    let key_color = footer_row.get(footer_start)?.fg;
    let caption_color = footer_row.get(caption_start)?.fg;
    if key_color == caption_color
        || caption_color != color
        || !footer_row
            .get(key_end)
            .is_some_and(|c| c.text.trim().is_empty() && c.flags == 0)
        || footer_row[footer_start..key_end]
            .iter()
            .any(|c| c.fg != key_color || c.flags != 0)
        || footer_row[caption_start..caption_end]
            .iter()
            .any(|c| c.fg != caption_color || c.flags != 0)
        || screen
            .rows
            .iter()
            .map(|row| row_text(row))
            .collect::<Vec<_>>()
            .join("\n")
            .matches(&format!("{} {}", p.footer_key, p.footer_caption))
            .count()
            != 1
    {
        return None;
    }
    Some(candidate)
}

fn read_cells(cells: &[seyal_protocol::screen::Cell], start: usize) -> Option<String> {
    let mut out = String::new();
    for c in cells.get(start..)? {
        if c.flags & WIDE != 0 || c.text.chars().count() > 1 {
            return None;
        }
        if c.text.trim().is_empty() {
            if out.is_empty() {
                return None;
            }
            break;
        }
        out.push_str(&c.text);
    }
    Some(out)
}

fn candidate_cells(
    cells: &[seyal_protocol::screen::Cell],
    start: usize,
) -> Option<(String, usize)> {
    let end = cells
        .get(start..)?
        .iter()
        .rposition(|c| !c.text.trim().is_empty())?
        + start
        + 1;
    let mut text = String::new();
    for cell in &cells[start..end] {
        if cell.flags & WIDE != 0 || cell.text.chars().count() > 1 || cell.flags != 0 {
            return None;
        }
        text.push_str(if cell.text.trim().is_empty() {
            " "
        } else {
            &cell.text
        });
    }
    Some((text, end))
}

fn text_at(cells: &[seyal_protocol::screen::Cell], start: usize, expected: &str) -> bool {
    let chars: Vec<_> = expected.chars().collect();
    let Some(range) = cells.get(start..start.saturating_add(chars.len())) else {
        return false;
    };
    range.iter().zip(chars).all(|(cell, ch)| {
        (if ch == ' ' {
            cell.text.trim().is_empty()
        } else {
            cell.text == ch.to_string()
        }) && cell.flags == 0
    })
}

fn exact_row(cells: &[seyal_protocol::screen::Cell], start: usize, expected: &str) -> bool {
    let chars: Vec<_> = expected.chars().collect();
    if start + chars.len() > cells.len()
        || cells.iter().take(start).any(|c| !c.text.trim().is_empty())
    {
        return false;
    }
    cells.iter().enumerate().all(|(i, c)| {
        if !(start..start + chars.len()).contains(&i) {
            return c.text.trim().is_empty() && c.flags == 0;
        }
        let want = chars[i - start];
        (if want == ' ' {
            c.text.is_empty() || c.text == " "
        } else {
            c.text == want.to_string()
        }) && c.flags == 0
    })
}

/// The input line only when the cursor itself is on it (a visible cursor on a row that starts
/// with a mark): the strongest reading, used where a wrong guess would refuse an answer.
pub fn cursor_line(screen: &Screen, profile: &InputProfile) -> Option<(Draft, String)> {
    if screen.scroll.offset != 0 {
        return None;
    }
    if let Some(styled) = &profile.styled
        && let Some(found) = styled_placeholder(screen, styled)
    {
        return Some((Draft::Absent, found));
    }
    let cursor = screen.cursor?;
    from_row(screen, profile, cursor.y as usize, Some(cursor.x as usize))
}

fn from_row(
    screen: &Screen,
    profile: &InputProfile,
    mut row: usize,
    cursor_x: Option<usize>,
) -> Option<(Draft, String)> {
    if row >= screen.rows.len() {
        return None;
    }
    loop {
        let cells = &screen.rows[row];
        let text = row_text(cells);
        let line = trim_borders(&text, &profile.borders);
        if let Some(rest) = profile
            .marks
            .iter()
            .find_map(|m| line.strip_prefix(m.as_str()))
        {
            let rest = rest.trim();
            let low = rest.to_lowercase();
            // A placeholder is shown with the cursor at the start of the box; text the person
            // typed has the cursor after it. Where the cursor is not known, the pattern decides.
            let at_start = cursor_x.is_none_or(|x| x <= lead_cells(cells, profile));
            let hint = at_start
                && profile.rendered_cursor.is_none()
                && profile
                    .placeholders
                    .iter()
                    .any(|p| low.starts_with(&p.to_lowercase()));
            let draft = if rest.is_empty() || hint {
                Draft::Absent
            } else {
                Draft::Present
            };
            return Some((draft, rest.to_string()));
        }
        // A long draft wraps: the mark is on the row the line began on.
        if row > 0 && screen.wrapped.get(row - 1).copied().unwrap_or(false) {
            row -= 1;
        } else {
            return None;
        }
    }
}

/// Cells before the text proper: blanks, borders and the mark.
fn lead_cells(row: &[seyal_protocol::screen::Cell], profile: &InputProfile) -> usize {
    let lead = |c: &str| {
        c.trim().is_empty()
            || profile
                .borders
                .iter()
                .chain(&profile.marks)
                .any(|m| m.contains(c))
    };
    row.iter().take_while(|c| lead(&c.text)).count()
}

/// The row's text without its faint cells.
fn row_text(row: &[seyal_protocol::screen::Cell]) -> String {
    row_text_with_faint(row, false)
}

fn row_text_with_faint(row: &[seyal_protocol::screen::Cell], include_faint: bool) -> String {
    let mut text = String::new();
    let mut skip_spacer = false;
    for cell in row {
        if std::mem::take(&mut skip_spacer) && cell.text.is_empty() {
            continue;
        }
        skip_spacer = cell.flags & WIDE != 0;
        if include_faint || cell.flags & FAINT == 0 {
            text.push_str(if cell.text.is_empty() {
                " "
            } else {
                &cell.text
            });
        }
    }
    text
}

fn trim_borders<'a>(line: &'a str, borders: &[String]) -> &'a str {
    let mut s = line.trim();
    loop {
        let before = s;
        for b in borders {
            s = s.strip_prefix(b.as_str()).unwrap_or(s).trim_start();
            s = s.strip_suffix(b.as_str()).unwrap_or(s).trim_end();
        }
        if s == before {
            return s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seyal_protocol::screen::{Cell, Cursor, Rgb};

    fn styled_profile() -> InputProfile {
        InputProfile {
            marks: vec!["┃".into()],
            styled: Some(StyledPlaceholder {
                mark: "┃".into(),
                gap: 2,
                prefix: "Ask anything… \"".into(),
                suffix: "\"".into(),
                quote: "\"".into(),
                mode_label: "Build".into(),
                rule: "╹".into(),
                rule_fill: "▀".into(),
                rule_fill_cells: 74,
                footer_key: "ctrl+p".into(),
                footer_caption: "commands".into(),
                footer_right: 17,
                footer_from_rule: false,
            }),
            ..Default::default()
        }
    }

    fn put(screen: &mut Screen, y: usize, x: usize, text: &str, fg: Rgb) {
        for (offset, ch) in text.chars().enumerate() {
            screen.rows[y][x + offset] = Cell {
                text: ch.to_string(),
                fg,
                ..Default::default()
            };
        }
    }

    fn styled_screen(question: &str, hint: Rgb, key: Rgb) -> Screen {
        let mut screen = Screen {
            cols: 80,
            rows: vec![
                vec![
                    Cell {
                        text: " ".into(),
                        ..Default::default()
                    };
                    80
                ];
                24
            ],
            wrapped: vec![false; 24],
            ..Default::default()
        };
        for y in [12, 13, 14, 15] {
            put(&mut screen, y, 3, "┃", Rgb(9, 9, 9));
        }
        put(
            &mut screen,
            13,
            6,
            &format!("Ask anything… \"{question}\""),
            hint,
        );
        put(&mut screen, 15, 6, "Build", Rgb(5, 5, 5));
        put(
            &mut screen,
            16,
            3,
            &format!("╹{}", "▀".repeat(74)),
            Rgb(5, 5, 5),
        );
        put(&mut screen, 15, 14, " · model", Rgb(5, 5, 5));
        put(&mut screen, 17, 63, "ctrl+p", key);
        put(&mut screen, 17, 70, "commands", hint);
        screen.cursor = Some(Cursor { x: 6, y: 13 });
        screen
    }

    #[test]
    fn styled_hint_requires_exact_shape_and_relative_foreground_relationships() {
        let profile = styled_profile();
        for (question, hint, key) in [
            ("random question", Rgb(1, 2, 3), Rgb(8, 8, 8)),
            ("another prompt", Rgb(30, 40, 50), Rgb(90, 80, 70)),
        ] {
            let screen = styled_screen(question, hint, key);
            assert_eq!(
                input_line(&screen, &profile),
                (Draft::Absent, format!("Ask anything… \"{question}\""))
            );
            assert_eq!(
                cursor_line(&screen, &profile),
                Some((Draft::Absent, format!("Ask anything… \"{question}\"")))
            );
        }
        let mut empty_blanks = styled_screen("random question", Rgb(1, 2, 3), Rgb(8, 8, 8));
        for cell in empty_blanks.rows.iter_mut().flatten() {
            if cell.text == " " {
                cell.text.clear();
            }
        }
        assert_eq!(read_draft(&empty_blanks, &profile), Draft::Absent);

        let mut screen = styled_screen("random question", Rgb(1, 2, 3), Rgb(8, 8, 8));
        screen.cursor = Some(Cursor { x: 7, y: 13 });
        assert_eq!(read_draft(&screen, &profile), Draft::Present);
        screen = styled_screen("random question", Rgb(1, 2, 3), Rgb(1, 2, 3));
        assert_eq!(read_draft(&screen, &profile), Draft::Present);
        screen = styled_screen("random question", Rgb(8, 8, 8), Rgb(8, 8, 8));
        for cell in &mut screen.rows[17][70..78] {
            cell.fg = Rgb(1, 2, 3);
        }
        assert_eq!(
            read_draft(&screen, &profile),
            Draft::Present,
            "typed text matching the shortcut color is not a hint"
        );
        screen = styled_screen("random question", Rgb(1, 2, 3), Rgb(8, 8, 8));
        screen.scroll.offset = 1;
        assert_eq!(read_draft(&screen, &profile), Draft::Unknown);
        screen = styled_screen("random question", Rgb(1, 2, 3), Rgb(8, 8, 8));
        put(&mut screen, 14, 6, "typed text", Rgb(1, 2, 3));
        assert_eq!(read_draft(&screen, &profile), Draft::Present);

        screen = styled_screen("random question", Rgb(1, 2, 3), Rgb(8, 8, 8));
        screen.rows[13][12].fg = Rgb(4, 4, 4);
        assert_eq!(
            read_draft(&screen, &profile),
            Draft::Present,
            "mixed candidate colors are not a hint"
        );
        screen = styled_screen("random question", Rgb(1, 2, 3), Rgb(8, 8, 8));
        screen.cursor = None;
        assert_eq!(
            read_draft(&screen, &profile),
            Draft::Present,
            "a hidden cursor cannot classify a hint"
        );
        screen = styled_screen("random question", Rgb(1, 2, 3), Rgb(8, 8, 8));
        screen.wrapped[12] = true;
        assert_eq!(
            read_draft(&screen, &profile),
            Draft::Present,
            "soft wrapping into the candidate is ambiguous"
        );
        screen = styled_screen("random question", Rgb(1, 2, 3), Rgb(8, 8, 8));
        put(&mut screen, 20, 63, "ctrl+p", Rgb(8, 8, 8));
        put(&mut screen, 20, 70, "commands", Rgb(1, 2, 3));
        assert_eq!(
            read_draft(&screen, &profile),
            Draft::Present,
            "a duplicate footer is ambiguous"
        );
        screen = styled_screen("random question", Rgb(1, 2, 3), Rgb(8, 8, 8));
        screen.rows[13][6].flags = 1;
        assert_eq!(
            read_draft(&screen, &profile),
            Draft::Present,
            "styled candidate cells are rejected"
        );
        screen = styled_screen("random question", Rgb(1, 2, 3), Rgb(8, 8, 8));
        screen.rows[13][6].flags = WIDE;
        assert_eq!(
            read_draft(&screen, &profile),
            Draft::Present,
            "wide candidate cells are rejected"
        );

        screen = styled_screen("my unsent text", Rgb(1, 2, 3), Rgb(8, 8, 8));
        screen.rows[13][6..].fill(Cell::default());
        put(&mut screen, 13, 6, "my unsent text", Rgb(1, 2, 3));
        assert_eq!(
            input_line(&screen, &profile).0,
            Draft::Present,
            "a failed hint check preserves local draft authority"
        );
    }

    #[test]
    fn row_text_keeps_plain_spaces_and_skips_wide_spacers_and_faint_cells() {
        let cell = |text: &str, flags| Cell {
            text: text.into(),
            flags,
            ..Default::default()
        };
        let row = vec![
            cell("❯", 0),
            cell("", 0),
            cell("界", WIDE),
            cell("", 0),
            cell("Try", FAINT),
            cell("", 0),
            cell("\"", 0),
        ];
        assert_eq!(row_text(&row), "❯ 界 \"");
    }
}
