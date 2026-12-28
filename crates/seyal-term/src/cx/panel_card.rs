//! The card of a host that follows the SSH config: what it says and its buttons.

use super::*;

/// The card of a host that follows the SSH config; returns its height.
pub(super) fn config_card(
    app: &App,
    pen: &mut Pen<'_>,
    [x, y, w]: [f32; 3],
    record: &Record,
) -> f32 {
    let second = pen.second();
    let text = config_words(app, record);
    let lines = kit::wrap_lines(&text, w - 46.0, 12.0, 9);
    let box_h = lines.len() as f32 * HELP + 18.0;
    pen.fill([x, y, w, box_h], 9.0, tokens::tray(pen.colors.dark));
    pen.glyph([x + 18.0, y + box_h * 0.5], Glyph::Lines, second);
    let ink = pen.colors.text;
    for (i, line) in lines.iter().enumerate() {
        pen.text(
            [x + 35.0, y + 9.0 + i as f32 * HELP, w - 42.0, HELP],
            line,
            12.0,
            ink,
            Weight::Regular,
        );
    }
    let top = y + box_h + 10.0;
    let width = |label| kit::button_width(label, None, true);
    let open = [x, top, width(OPEN_FILE), 28.0];
    pen.button(
        Stop::CardOpen,
        open,
        OPEN_FILE,
        ButtonKind::Secondary,
        false,
    );
    let mut height = box_h + 38.0;
    if super::super::unasked(app, record) {
        let read = [x, top + 36.0, width(READ_SETTINGS), 28.0];
        pen.button(
            Stop::CardRead,
            read,
            READ_SETTINGS,
            ButtonKind::Secondary,
            false,
        );
        height += 36.0;
    }
    if read_only(app, record) {
        let edit = [open[0] + open[2] + 8.0, top, width(EDIT_HERE), 28.0];
        pen.button(
            Stop::CardEdit,
            edit,
            EDIT_HERE,
            ButtonKind::Secondary,
            false,
        );
        height += GAP;
        pen.text(
            [x, y + height, w, HELP],
            FROM_CONFIG,
            12.0,
            second,
            Weight::Regular,
        );
        height += HELP;
    }
    height
}

/// The path as a person writes it, with the home folder as `~`.
fn home_path(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home).filter(|_| !home.is_empty()) {
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// What the card of a host of the SSH config says.
pub(super) fn config_words(app: &App, record: &Record) -> String {
    let follows = follows(record);
    match app.cx.panel.effective.get(&record.id) {
        Some(None) => format!("{follows} {UNREAD}"),
        _ => follows,
    }
}

fn follows(record: &Record) -> String {
    let path = record
        .source
        .as_deref()
        .map_or_else(|| "your SSH config".to_owned(), home_path);
    format!("Follows {path}. Edit that file and this host changes too. A value you set here wins.")
}
