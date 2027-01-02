//! Editing and navigation state for the Activity search.

use super::*;

/// The activity page searches as it is typed into; nothing is asked.
pub(super) fn searching(scope: &Scope) -> bool {
    matches!(scope, Scope::Page(Page::Activity))
}

/// The header search took focus away from a port in the page.
pub(in crate::app::cx) fn focus_search(app: &App) {
    if app.cx.view.page == Page::Forwards {
        inline::focus(app, None);
        let mut state = app.cx.pages.0.borrow_mut();
        state.row = 0;
        state.column = 0;
        state.held = None;
        state.ring = false;
    }
}

/// Typed, committed or pasted text. True when a page took it.
pub(in crate::app::cx) fn text(app: &mut App, page: Page, line: &str) -> bool {
    if page == Page::Forwards {
        return inline::text(app, line);
    }
    let scope = Scope::Page(page);
    if !searching(&scope) {
        return false;
    }
    show(app, &scope);
    if line.is_empty() {
        return true;
    }
    let changed = {
        let mut state = app.cx.pages.0.borrow_mut();
        let Inner {
            query, query_edit, ..
        } = &mut *state;
        query_edit.insert_chars(query, line, super::super::TEXT_MAX)
    };
    if !changed {
        app.failed(
            "Not added",
            format!(
                "Search takes at most {} characters. Nothing was added.",
                super::super::TEXT_MAX
            ),
        );
        return true;
    }
    reset_search_row(app);
    redraw(app);
    true
}

pub(super) fn activity_text(app: &mut App, value: &str) {
    match crate::app::form::connection_line(value) {
        Ok(line) => {
            text(app, Page::Activity, &line);
        }
        Err(why) => app.failed("Not added", why),
    }
}

pub(super) fn reset_search_row(app: &mut App) {
    let mut state = app.cx.pages.0.borrow_mut();
    (state.row, state.held) = (0, None);
    state.column = 0;
    state.scroll = 0.0;
}
