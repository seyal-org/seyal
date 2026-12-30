use super::*;

#[test]
fn a_program_that_asked_for_the_mouse_gets_the_click_and_escape() {
    let mut app = window();
    let pane = app.views[0].pane.clone();
    let session = view(&app, &pane).session;
    type_line(
        &mut app,
        "stty -icanon -echo; printf '\\033[?1000h\\033[?1006h'; cat -v",
    );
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
    let escape = WinitKey::Named(NamedKey::Escape);
    app.handle_key(&KeyInput {
        logical: escape.clone(),
        bare: escape,
        text: None,
        repeat: false,
    });
    wait_for(&mut app, "Escape after the plain click", |a| {
        screen_text_of(a).contains("[<0;5;4m^[")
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
