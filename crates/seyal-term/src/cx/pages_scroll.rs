//! What of a page's controls shows, so that neither the wheel nor a key acts on one that does
//! not.

use super::*;

/// Which of the lines with controls are wholly in view, in order.
fn rows_in_view(app: &App, scope: &Scope) -> Vec<bool> {
    let lines = lines(app, scope);
    let (area, scroll) = {
        let state = app.cx.pages.0.borrow();
        (state.area, state.scroll)
    };
    let placed = paint::place(&lines, area, 0.0);
    let end = placed.last().map_or(area[1], |p| p.rect[1] + p.rect[3]);
    // As the draw bounds it.
    let scroll = scroll.min((end - area[1] - area[3] + 8.0).max(0.0));
    placed
        .iter()
        .zip(&lines)
        .filter(|(_, l)| !l.controls.is_empty())
        .map(|(at, _)| {
            let top = at.rect[1] - area[1] - scroll;
            top >= -0.5 && top + at.rect[3] <= area[3] + 0.5
        })
        .collect()
}

/// Whether the `row`th line with controls shows; a line taller than the page counts.
pub(super) fn row_shows(app: &App, scope: &Scope, row: usize) -> bool {
    let area = app.cx.pages.0.borrow().area;
    // Nothing drawn yet hides nothing.
    area[3] <= 0.0 || rows_in_view(app, scope).get(row).is_none_or(|shows| *shows)
}

/// After the wheel the keyboard is on a line that shows, so Return acts on nothing out of sight.
pub(super) fn keep_row_in_view(app: &mut App) {
    let Some(scope) = app.cx.pages.0.borrow().shown.clone() else {
        return;
    };
    let shows = rows_in_view(app, &scope);
    let (row, column) = {
        let state = app.cx.pages.0.borrow();
        (state.row, state.column)
    };
    if shows.get(row).copied().unwrap_or(false) {
        return;
    }
    let near = shows
        .iter()
        .enumerate()
        .filter(|(_, shown)| **shown)
        .map(|(i, _)| i)
        .min_by_key(|i| i.abs_diff(row));
    let Some(near) = near else {
        return;
    };
    let rows = controls(app, &scope);
    {
        let mut state = app.cx.pages.0.borrow_mut();
        state.row = near;
        state.column = column.min(rows.get(near).map_or(0, |r| r.len().saturating_sub(1)));
    }
    hold(app, &rows);
}
