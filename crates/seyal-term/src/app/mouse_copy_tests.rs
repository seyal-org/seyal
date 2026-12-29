//! Selection and copy on release through the real pointer path.

use super::*;

#[test]
fn a_drag_and_a_double_click_are_copied_on_release_only_when_the_setting_is_on() {
    use crate::clipboard::RealClipboard;
    RealClipboard::reset();
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(&mut app, "echo 0123456789abcdef");
    let (col, row) = settled_output(&mut app, &pane, "0123456789abcdef");
    // Off by default: the selection stays and nothing is handed to the system clipboard.
    mv!(app, cell_point(&app, &pane, col + 2, row));
    press(&mut app);
    mv!(app, cell_point(&app, &pane, col + 6, row));
    release(&mut app);
    expect_selection(&mut app, &session, "23456");
    app.deliver_core_clipboard(&mut RealClipboard);
    assert_eq!(RealClipboard::peek(), None);
    app.call(
        "settings.set",
        json!({"key":"term.copy_on_release","value":true}),
    );
    // A drag.
    mv!(app, cell_point(&app, &pane, col + 1, row));
    press(&mut app);
    mv!(app, cell_point(&app, &pane, col + 4, row));
    release(&mut app);
    expect_selection(&mut app, &session, "1234");
    app.deliver_core_clipboard(&mut RealClipboard);
    assert_eq!(RealClipboard::peek().as_deref(), Some("1234"));
    // A plain click selects nothing and must not replace what was copied.
    let (cc, cr) = settled_output(&mut app, &pane, "0123456789abcdef");
    let before = RealClipboard::peek();
    ck!(app, cell_point(&app, &pane, cc + 8, cr));
    std::thread::sleep(Duration::from_millis(200));
    app.deliver_core_clipboard(&mut RealClipboard);
    assert_eq!(RealClipboard::peek(), before);
    // A double click selects a word and copies it too, though it is no drag.
    type_line(&mut app, "echo one two");
    let (col, row) = settled_output(&mut app, &pane, "one two");
    ck!(app, cell_point(&app, &pane, col + 4, row));
    ck!(app, cell_point(&app, &pane, col + 4, row));
    expect_selection(&mut app, &session, "two");
    app.deliver_core_clipboard(&mut RealClipboard);
    assert_eq!(RealClipboard::peek().as_deref(), Some("two"));
}

#[test]
fn the_first_click_back_at_a_drag_anchor_clears_selection() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(&mut app, "echo 'alpha beta'; echo 'gamma delta'");
    let (start_col, start_row) = settled_output(&mut app, &pane, "alpha beta");
    let (end_col, end_row) = settled_output(&mut app, &pane, "gamma delta");
    let start = cell_point(&app, &pane, start_col + 6, start_row);

    mv!(app, start);
    press(&mut app);
    mv!(app, cell_point(&app, &pane, end_col + 4, end_row));
    release(&mut app);
    expect_selection(&mut app, &session, "beta\ngamma");

    // Keep the first press recent regardless of how long the PTY assertions took.
    if let Some((_, _, _, at, _)) = &mut app.last_mouse_click {
        *at = Instant::now();
    }
    ck!(app, start);
    expect_selection(&mut app, &session, "");
}
