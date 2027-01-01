use super::*;

/// A key in the palette, before the palette's own. False leaves it to them.
pub(super) fn palette_key(app: &mut App, key: &WinitKey, leader: bool) -> bool {
    if app.pick.is_some() || app.form_prep.is_some() {
        return false;
    }
    if matches!(key, WinitKey::Named(NamedKey::Tab)) {
        app.scopes.held = None;
        app.scopes.waiting = None;
        app.cx.quick.return_for = None;
    }
    if !app.cx.quick.moved.key(key, app.modifiers) {
        return true;
    }
    if !app.scopes.pilled()
        && (space(key) || matches!(key, WinitKey::Named(NamedKey::Tab)))
        && make_pill(app)
    {
        return true;
    }
    let row = row_at(app, app.selected).cloned();
    let enter = matches!(key, WinitKey::Named(NamedKey::Enter));
    if matches!(
        key,
        WinitKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp | NamedKey::Escape)
    ) {
        app.scopes.held = None;
        app.scopes.waiting = None;
    }
    // The rows shown answer another query than the one typed: Return waits for its own.
    // (A pasted command line's rows are read at once, so they are never another query's.)
    if enter
        && app.palette_pending
        && app.scopes.listed != app.query
        && !app.scopes.pilled()
        && !scopes::is_command_line(&app.query)
    {
        app.scopes.held = Some((app.query.clone(), app.modifiers));
        return true;
    }
    let tab = matches!(key, WinitKey::Named(NamedKey::Tab));
    if ((tab && !app.modifiers.shift_key()) || app.is_actions_key(key))
        && let Some((id, label)) = selected_host(row.as_ref())
    {
        open_host_actions(app, &id, &label);
        return true;
    }
    if is_details_key(app, key) && row.is_some() {
        details(app, row.as_ref());
        return true;
    }
    // Before the chords are refused: `⌘⏎` and `⌥⏎` belong to these rows.
    if enter && let Some(row) = &row {
        let how = how(app);
        run_in_palette(app, &row.target.clone(), how);
        return true;
    }
    // Nothing is picked until the sources are read: the Return waits for them.
    if enter && !app.scopes.pilled() && super::super::waiting(app) {
        app.scopes.waiting = Some((app.query.clone(), app.modifiers));
        let text = app.query.clone();
        super::super::limit_context_wait(app, &text);
        refresh(app);
        return true;
    }
    // The text is still to be read by the busy service: the Return waits for it.
    if enter && (app.scopes.pilled() || scopes::is_command_line(&app.query)) && held(app) {
        return true;
    }
    if !app.scopes.pilled() {
        return false;
    }
    if app.chord_held() {
        if matches!(key, WinitKey::Character(c) if c.eq_ignore_ascii_case("v"))
            && let Some(text) = app.clipboard_text()
        {
            app.push_palette_query(&text);
            app.refilter();
        }
        return true;
    }
    if matches!(
        key,
        WinitKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp | NamedKey::Escape)
    ) {
        app.cx.quick.return_for = None;
    }
    match key {
        WinitKey::Named(NamedKey::Escape) => pop(app),
        WinitKey::Named(NamedKey::ArrowDown) if app.selected >= app.filtered.len() => {
            app.selected = crate::app::palette_rows::first_selectable(&app.filtered);
        }
        WinitKey::Named(NamedKey::ArrowDown) => {
            app.selected = crate::app::palette_rows::step_selection(&app.filtered, app.selected, 1);
        }
        WinitKey::Named(NamedKey::ArrowUp) => {
            app.selected =
                crate::app::palette_rows::step_selection(&app.filtered, app.selected, -1);
        }
        WinitKey::Named(NamedKey::Backspace) => {
            if app.query.pop().is_some() {
                app.refilter();
            } else {
                pop(app);
            }
        }
        WinitKey::Named(NamedKey::Space) => {
            app.push_palette_query(" ");
            app.refilter();
        }
        WinitKey::Character(t) if !leader => {
            app.push_palette_query(t);
            app.refilter();
        }
        _ => {}
    }
    true
}
