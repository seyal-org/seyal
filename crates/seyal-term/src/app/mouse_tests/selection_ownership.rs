use super::*;

/// A window whose shell already has the size of its pane. The first frame resizes it, and lines
/// cleared before that can come back above the text a test then points at.
fn fitted_window() -> (App, String, String) {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    wait_for(&mut app, "the shell at the size of its pane", |a| {
        let size = a.rt.screen(&session).map(|(s, _)| (s.cols, s.rows.len()));
        let given = a.pane_sizes.get(&pane);
        given.is_some_and(|(cols, rows)| size == Some((*cols, usize::from(*rows))))
    });
    (app, pane, session)
}

#[test]
fn a_reporting_drag_clears_the_same_panes_terminal_selection() {
    let (mut app, pane, session) = fitted_window();
    let mut clipboard = crate::clipboard::FakeClipboard {
        text: None,
        image: None,
    };
    type_line(
        &mut app,
        "stty -icanon -echo; printf '\\033[?1049h\\033[?1002h\\033[?1006h\\033[2;1Hselection-fixture'; cat -v",
    );
    wait_for(&mut app, "the reporting program's alternate screen", |a| {
        a.rt.screen(&session)
            .is_some_and(|(screen, _)| screen.mouse && screen.alt_screen)
            && has_line(a, "selection-fixture")
    });

    app.modifiers = ModifiersState::SHIFT;
    mv!(app, cell_point(&app, &pane, 0, 1));
    press(&mut app);
    mv!(app, cell_point(&app, &pane, 8, 1));
    release(&mut app);
    app.modifiers = ModifiersState::empty();
    expect_selection(&mut app, &session, "selection");
    app.copy_selection(&mut clipboard);
    assert_eq!(clipboard.text.as_deref(), Some("selection"));
    assert!(!screen_text_of(&app).contains("[<"));

    mv!(app, cell_point(&app, &pane, 4, 3));
    press(&mut app);
    mv!(app, cell_point(&app, &pane, 8, 3));
    release(&mut app);
    wait_for(
        &mut app,
        "the program's press, motion and release reports",
        |a| {
            let text = screen_text_of(a);
            text.contains("[<0;5;4M") && text.contains("[<32;9;4M") && text.contains("[<0;9;4m")
        },
    );
    expect_selection(&mut app, &session, "");
    clipboard.text = Some("untouched".into());
    app.copy_selection(&mut clipboard);
    assert_eq!(clipboard.text.as_deref(), Some("untouched"));
}

/// #720: Shift is how text is selected while a program has the mouse, so a person holds it also
/// when the program has just let the mouse go. The drag selects then too.
#[test]
fn a_shift_drag_selects_when_there_is_nothing_to_extend() {
    let (mut app, pane, session) = fitted_window();
    type_line(
        &mut app,
        "stty -echo; printf '\\033[2J\\033[Hselection-fixture\\r\\n'; cat",
    );
    wait_for(&mut app, "the fixture", |a| {
        !a.rt.screen(&session).is_some_and(|(s, _)| s.mouse) && has_line(a, "selection-fixture")
    });
    app.modifiers = ModifiersState::SHIFT;
    mv!(app, cell_point(&app, &pane, 0, 0));
    press(&mut app);
    mv!(app, cell_point(&app, &pane, 8, 0));
    release(&mut app);
    app.modifiers = ModifiersState::empty();
    expect_selection(&mut app, &session, "selection");
}

#[test]
fn a_program_that_asked_for_the_mouse_gets_the_click_and_shift_keeps_it_local() {
    let runtime = Runtime::new();
    let workspace = runtime
        .call("workspace.create", json!({"name":"Mouse test"}))
        .unwrap()["workspace"]
        .clone();
    // Start the fixture directly so input cannot arrive before a login shell is ready.
    runtime
        .call(
            "tab.create",
            json!({"workspace": workspace, "argv": [
                "/bin/sh", "-c", "stty -icanon -echo && printf '\\033[?1000h\\033[?1006h' && exec cat -v"
            ]}),
        )
        .unwrap();
    let mut app = window_on(&serve_for_window_tests(runtime));
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    wait_for(&mut app, "mouse reporting on", |a| {
        a.rt.screen(&session)
            .is_some_and(|(screen, _)| screen.mouse)
    });
    mv!(app, cell_point(&app, &pane, 4, 3));
    press(&mut app);
    assert!(app.mouse_drag.is_some());
    assert!(app.selecting.is_none());
    release(&mut app);
    assert!(app.mouse_drag.is_none());
    // The program echoes the press and the release it was sent, at the clicked cell.
    wait_for(&mut app, "the press report", |a| {
        let text = screen_text_of(a);
        text.contains("[<0;5;4M") && text.contains("[<0;5;4m")
    });
    // With Shift held the terminal keeps the click for its own selection.
    app.modifiers = ModifiersState::SHIFT;
    mv!(app, cell_point(&app, &pane, 4, 1));
    press(&mut app);
    assert!(app.mouse_drag.is_none());
    assert!(app.selecting.is_some());
    release(&mut app);
    app.modifiers = ModifiersState::empty();
}
