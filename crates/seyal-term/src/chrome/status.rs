use super::*;

/// The width of a pane's state chip for `status`.
pub(in crate::app) fn status_pill_width(status: Status) -> f32 {
    status_pill_width_for(&status.label())
}

/// The chip's text size, and the room before its words (edge, dot, gap) and after them.
const PILL_TEXT: f32 = 10.5;
const PILL_LEAD: f32 = 17.0;
const PILL_TRAIL: f32 = 7.0;

/// The width of a chip that says `word`: its words as shaped in the face they are drawn in, with
/// the same room after them as before the dot.
pub(in crate::app) fn status_pill_width_for(word: &str) -> f32 {
    let drawn = super::kit::text_width_w(word, PILL_TEXT, super::kit::Weight::Semibold);
    (PILL_LEAD + drawn + PILL_TRAIL).min(132.0)
}

/// A pane's state chip with words such as "Failed (exit 2)".
pub(in crate::app) fn status_pill_words(
    scene: &mut UiScene,
    [x, y, w, h]: Rect,
    status: Status,
    word: &str,
    colors: ChromeColors,
) -> f32 {
    paint_status_pill(
        scene,
        [x, y, w, h],
        status,
        word,
        PaneStatusStyle::Agent,
        colors,
    )
}

/// The origin of the pane's status distinguishes lifecycle reports from shell outcomes.
#[derive(Clone, Copy)]
pub(super) enum PaneStatusStyle {
    Agent,
    Process,
}

impl PaneStatusStyle {
    fn mark(self, status: Status) -> Option<Status> {
        match self {
            Self::Agent => super::super::kit::lifecycle_mark(status),
            Self::Process => None,
        }
    }

    pub(super) fn compact_width(self, status: Status) -> f32 {
        self.mark(status)
            .map_or(STATUS_DOT, |_| super::super::kit::MarkSize::Pane.points())
    }
}

pub(super) fn paint_status_pill(
    scene: &mut UiScene,
    [x, y, w, h]: Rect,
    status: Status,
    word: &str,
    style: PaneStatusStyle,
    colors: ChromeColors,
) -> f32 {
    let size = PILL_TEXT;
    let width = status_pill_width_for(word);
    if width > w {
        return 0.0;
    }
    let rect = [x + w - width, y + (h - 18.0) * 0.5, width, 18.0];
    let base = colors.status_color(status);
    let mut tint = base;
    tint[3] = if colors.dark { 40 } else { 36 };
    shape(scene, rect, 9.0, tint, NONE);
    if let Some(mark) = style.mark(status) {
        super::kit::state_mark(
            scene,
            [rect[0] + 7.5, rect[1] + 9.0],
            mark,
            super::kit::MarkSize::List,
            colors,
        );
    } else if matches!(style, PaneStatusStyle::Process)
        || matches!(status, Status::Running | Status::Exited | Status::Succeeded)
    {
        let ring = matches!(status, Status::Background(_));
        let diameter = if ring { 7.0 } else { 6.0 };
        let radius = diameter * 0.5;
        shape(
            scene,
            [
                rect[0] + 10.0 - radius,
                rect[1] + 9.0 - radius,
                diameter,
                diameter,
            ],
            radius,
            if ring { NONE } else { base },
            if ring { base } else { NONE },
        );
    }
    let text = colors.status_ink(status);
    label(
        scene,
        [
            rect[0] + PILL_LEAD,
            rect[1],
            width - PILL_LEAD - PILL_TRAIL,
            18.0,
        ],
        word,
        size,
        text,
        true,
    );
    width
}

/// The same mark as a full chip, for a header too narrow for its word.
pub(super) fn status_dot(
    scene: &mut UiScene,
    [x, y]: Point,
    status: Status,
    style: PaneStatusStyle,
    colors: ChromeColors,
) {
    if let Some(mark) = style.mark(status) {
        super::kit::state_mark(
            scene,
            [x + style.compact_width(status) * 0.5, y],
            mark,
            super::kit::MarkSize::Pane,
            colors,
        );
    } else if matches!(style, PaneStatusStyle::Process)
        || matches!(status, Status::Running | Status::Exited | Status::Succeeded)
    {
        let base = colors.status_color(status);
        let rect = [x, y - STATUS_DOT * 0.5, STATUS_DOT, STATUS_DOT];
        if matches!(status, Status::Background(_)) {
            shape(scene, rect, STATUS_DOT * 0.5, NONE, base);
        } else {
            shape(scene, rect, STATUS_DOT * 0.5, base, NONE);
        }
    }
}
