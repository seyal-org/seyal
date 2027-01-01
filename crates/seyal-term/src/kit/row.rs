//! Shared single-line truncation for chrome rows; title and metadata have different cut rules.
use super::{
    ChromeColors, MarkSize, Status, UiRect, UiScene, UiText, Weight, fit_end, lifecycle_mark,
    state_mark_option, text_width_w,
};

/// End-cut a title at a whole-word boundary when a word and the ellipsis fit. A single
/// overlong word falls back to glyph-level cutting rather than disappearing entirely.
pub(in crate::app) fn fit_title(title: &str, size: f32, weight: Weight, width: f32) -> String {
    if text_width_w(title, size, weight) <= width {
        return title.to_owned();
    }
    for (index, _) in title.match_indices(char::is_whitespace).rev() {
        let prefix = title[..index].trim_end();
        if prefix.is_empty() {
            continue;
        }
        let candidate = format!("{prefix}…");
        if text_width_w(&candidate, size, weight) <= width {
            return candidate;
        }
    }
    fit_end(title, size, weight, width)
}

/// One chrome list row's first line: reserve the trailing state shape before end-cutting its
/// title. A missing report reserves nothing. Secondary metadata is drawn by the caller below it.
pub(in crate::app) fn state_row(
    scene: &mut UiScene,
    rect: UiRect,
    title: &str,
    status: Option<Status>,
    size: f32,
    selected: bool,
    colors: ChromeColors,
) -> f32 {
    let title_w = trailing_tab_mark(scene, rect, status, colors);
    scene.text(UiText {
        rect: [rect[0], rect[1], title_w, rect[3]],
        text: fit_title(
            title,
            size,
            if selected {
                Weight::Semibold
            } else {
                Weight::Medium
            },
            title_w,
        ),
        color: colors.sidebar_text,
        size,
        weight: selected,
        medium: !selected,
        ..UiText::default()
    });
    title_w
}

const MARK_GAP: f32 = 5.0;

/// The space a trailing mark needs at the end of the title, including its margin from the text.
pub(in crate::app) fn tab_mark_room(status: Option<Status>) -> f32 {
    if status.is_some_and(|status| lifecycle_mark(status).is_some() || ended(status)) {
        MarkSize::Tab.points() + MARK_GAP
    } else {
        0.0
    }
}

fn ended(status: Status) -> bool {
    matches!(status, Status::Exited | Status::Succeeded)
}

/// The same trailing geometry and shapes are used in the sidebar and title-bar tabs.
pub(in crate::app) fn trailing_tab_mark(
    scene: &mut UiScene,
    [x, y, w, h]: UiRect,
    status: Option<Status>,
    colors: ChromeColors,
) -> f32 {
    let width = w.max(0.0);
    let room = tab_mark_room(status);
    if room == 0.0 || room > width {
        return width;
    }
    if let Some(status) = status {
        let center = [x + width - MarkSize::Tab.points() * 0.5, y + h * 0.5];
        if let Some(mark) = lifecycle_mark(status) {
            state_mark_option(scene, center, Some(mark), MarkSize::Tab, colors);
        } else {
            super::fill_shape(
                scene,
                [center[0] - 3.0, center[1] - 3.0, 6.0, 6.0],
                3.0,
                colors.status_color(status),
            );
        }
    }
    width - room
}

/// Preserve the beginning and end of a directory or branch in `width` logical points.
pub(in crate::app) fn fit_middle(text: &str, size: f32, weight: Weight, width: f32) -> String {
    if text_width_w(text, size, weight) <= width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let dots = "…";
    if text_width_w(dots, size, weight) > width {
        return String::new();
    }
    let mut suffix = String::new();
    for c in chars.iter().rev() {
        let next = format!("{c}{suffix}");
        if text_width_w(&next, size, weight) + text_width_w(dots, size, weight) > width * 0.76 {
            break;
        }
        suffix = next;
    }
    let mut prefix = String::new();
    for c in &chars[..chars.len().saturating_sub(suffix.chars().count())] {
        let next = format!("{prefix}{c}");
        if text_width_w(&format!("{next}{dots}{suffix}"), size, weight) > width {
            break;
        }
        prefix = next;
    }
    if prefix.is_empty() && !suffix.is_empty() {
        return format!("{dots}{suffix}");
    }
    format!("{prefix}{dots}{suffix}")
}
