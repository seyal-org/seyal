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
    let end = paint::page_bottom(&placed, area);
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
    let column = column.min(rows.get(near).map_or(0, |r| r.len().saturating_sub(1)));
    {
        let mut state = app.cx.pages.0.borrow_mut();
        (state.row, state.column) = (near, column);
    }
    hold(app, &rows);
    inline::focus(
        app,
        rows.get(near).and_then(|r| r.get(column)).map(|c| &c.cmd),
    );
}

pub(super) fn key_in(app: &mut App, scope: &Scope, key: &WinitKey) -> bool {
    if app.cx.pages.0.borrow().popup.is_some() {
        popup_key(app, key);
        return true;
    }
    let rows = controls(app, scope);
    let kept = keep_focus(app, &rows);
    let last = |row: usize| rows.get(row).map_or(0, |r| r.len().saturating_sub(1));
    let (row, column) = {
        let state = app.cx.pages.0.borrow();
        let row = state.row.min(rows.len().saturating_sub(1));
        (row, state.column.min(last(row)))
    };
    if searching(scope)
        && rows
            .get(row)
            .and_then(|r| r.get(column))
            .is_some_and(|control| matches!(control.look, Look::Search))
    {
        use crate::app::field_editor::{Line, LineKey};
        let selected = {
            let state = app.cx.pages.0.borrow();
            Line {
                text: &state.query,
                edit: &state.query_edit,
                preedit: None,
            }
            .selected()
        };
        if let Some(edit) = app.line_key(key, selected) {
            match edit {
                LineKey::Paste(text) => activity_text(app, &text),
                LineKey::Edit(command) => {
                    let changed = {
                        let mut state = app.cx.pages.0.borrow_mut();
                        let Inner {
                            query, query_edit, ..
                        } = &mut *state;
                        query_edit.with_editor(query, false, 4 * super::super::TEXT_MAX, |editor| {
                            let before = editor.text().to_owned();
                            editor.apply(command);
                            editor.text() != before
                        })
                    };
                    if changed {
                        reset_search_row(app);
                    }
                }
                LineKey::Consumed => {}
            }
            redraw(app);
            return true;
        }
    }
    let mut to = (row, column);
    match key {
        WinitKey::Named(NamedKey::Tab)
            if searching(scope) && row == 0
                || rows
                    .get(row)
                    .and_then(|r| r.first())
                    .is_some_and(|c| c.look == Look::Inline) =>
        {
            let next = if app.modifiers.shift_key() {
                column.checked_sub(1)
            } else {
                Some(column + 1).filter(|next| *next <= last(row))
            };
            let Some(next) = next else {
                inline::focus(app, None);
                return false;
            };
            to.1 = next;
        }
        WinitKey::Named(NamedKey::ArrowDown) => {
            to = ((row + 1).min(rows.len().saturating_sub(1)), 0);
        }
        WinitKey::Named(NamedKey::ArrowUp) => to = (row.saturating_sub(1), 0),
        WinitKey::Named(NamedKey::ArrowRight) => to.1 = (column + 1).min(last(row)),
        WinitKey::Named(NamedKey::ArrowLeft) => to.1 = column.saturating_sub(1),
        WinitKey::Named(NamedKey::Enter | NamedKey::Space) => {
            if *scope == Scope::Page(Page::Keys) && !app.cx.pages.0.borrow().keys_moved.settled() {
                return true;
            }
            // Out of sight it is brought back, and nothing is pressed.
            if !scrolling::row_shows(app, scope, row) {
                reveal(app, scope);
                redraw(app);
                return true;
            }
            // What had the keyboard is gone: its neighbour is not acted on in its place.
            let cmd = rows.get(row).filter(|_| kept).and_then(|r| r.get(column));
            if let Some(cmd) = cmd.map(|c| c.cmd.clone()) {
                let area = app.cx.pages.0.borrow().area;
                let from = control_rect(app, scope, row, column).unwrap_or(area);
                run(app, cmd, from);
                app.cx.pages.0.borrow_mut().ring = true;
                redraw(app);
                return true;
            }
        }
        WinitKey::Named(NamedKey::Escape) => {
            if app.cx.pages.0.borrow().query.is_empty() {
                return false;
            }
            app.cx.pages.0.borrow_mut().query.clear();
            redraw(app);
            return true;
        }
        _ => return false,
    }
    {
        let mut state = app.cx.pages.0.borrow_mut();
        (state.row, state.column) = to;
        state.ring = true;
    }
    if !matches!(key, WinitKey::Named(NamedKey::Enter | NamedKey::Space)) {
        hold(app, &rows);
        inline::focus(
            app,
            rows.get(to.0).and_then(|r| r.get(to.1)).map(|c| &c.cmd),
        );
    }
    if to.0 != row {
        key_page::follow(app, &rows, to.0);
        reveal(app, scope);
    }
    redraw(app);
    true
}

/// Scrolls so the line with the keyboard is in view.
pub(super) fn reveal(app: &mut App, scope: &Scope) {
    let lines = lines(app, scope);
    let (area, row, scroll) = {
        let state = app.cx.pages.0.borrow();
        (state.area, state.row, state.scroll)
    };
    let placed = paint::place(&lines, area, 0.0);
    let found = placed
        .iter()
        .zip(&lines)
        .filter(|(_, l)| !l.controls.is_empty())
        .nth(row);
    if let Some((at, _)) = found {
        let top = at.rect[1] - area[1];
        let bottom = top + at.rect[3];
        // The first line shows the top of the page, unless it is itself below the fold.
        let next = if row == 0 && bottom <= area[3] {
            0.0
        } else if top < scroll {
            top
        } else if bottom > scroll + area[3] {
            bottom - area[3]
        } else {
            scroll
        };
        app.cx.pages.0.borrow_mut().scroll = next.max(0.0);
    }
}

/// Move to a particular control when a row opens a detail pane or a field takes focus.
pub(super) fn go(app: &mut App, scope: &Scope, matches: impl Fn(&Control) -> bool) {
    let rows = controls(app, scope);
    if let Some((row, column)) = rows
        .iter()
        .enumerate()
        .find_map(|(i, row)| row.iter().position(&matches).map(|j| (i, j)))
    {
        {
            let mut state = app.cx.pages.0.borrow_mut();
            (state.row, state.column) = (row, column);
            state.ring = true;
        }
        hold(app, &rows);
        reveal(app, scope);
    }
}

fn control_rect(app: &App, scope: &Scope, row: usize, column: usize) -> Option<UiRect> {
    let lines = lines(app, scope);
    let state = app.cx.pages.0.borrow();
    paint::place(&lines, state.area, state.scroll)
        .iter()
        .zip(&lines)
        .filter(|(_, l)| !l.controls.is_empty())
        .nth(row)?
        .0
        .controls
        .get(column)
        .copied()
}
