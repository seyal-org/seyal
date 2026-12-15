use super::{
    gpu::{UiColor, UiScene},
    scene::Rect,
};
use seyal_protocol::screen::PromptMark;

/// Red bar at a pane's left edge beside the lines of each command that failed.
const FAILED: UiColor = [224, 82, 82, 235];
const BAR_WIDTH: f32 = 2.5;
/// Gap between the bar and the first text column, inside the pane's padding.
const BAR_GAP: f32 = 2.0;

/// Rows (start, end exclusive) covered by commands that ended with a non-zero status: from a
/// prompt to the next prompt, or to the bottom of the view.
fn failed_spans(marks: &[PromptMark], rows: usize) -> Vec<(usize, usize)> {
    marks
        .iter()
        .enumerate()
        .filter(|(_, m)| m.exit.is_some_and(|code| code != 0))
        .map(|(i, m)| {
            let end = marks.get(i + 1).map_or(rows, |n| usize::from(n.row));
            (usize::from(m.row).min(rows), end.min(rows))
        })
        .filter(|(start, end)| start < end)
        .collect()
}

/// Draws the bars for `marks` (the pane's prompts in view) beside `content`, which holds
/// `rows` text rows.
pub(super) fn draw(scene: &mut UiScene, content: Rect, rows: usize, marks: &[PromptMark]) {
    if rows == 0 {
        return;
    }
    let cell_h = content[3] / rows as f32;
    for (start, end) in failed_spans(marks, rows) {
        let rect = [
            content[0] - BAR_GAP - BAR_WIDTH,
            content[1] + start as f32 * cell_h,
            BAR_WIDTH,
            (end - start) as f32 * cell_h,
        ];
        super::chrome::shape(scene, rect, BAR_WIDTH / 2.0, FAILED, [0; 4]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(row: u16, exit: Option<i32>) -> PromptMark {
        PromptMark { row, exit }
    }

    #[test]
    fn only_non_zero_exits_get_a_bar_up_to_the_next_prompt() {
        let marks = [
            mark(0, Some(0)),
            mark(3, Some(2)),
            mark(7, None),
            mark(9, Some(1)),
        ];
        assert_eq!(failed_spans(&marks, 12), vec![(3, 7), (9, 12)]);
        assert_eq!(failed_spans(&marks, 5), vec![(3, 5)]);
        assert!(failed_spans(&[], 5).is_empty());
    }
}
