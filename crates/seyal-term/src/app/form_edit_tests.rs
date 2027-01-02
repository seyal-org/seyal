//! The form's text fields edited as a person does it: real key events and pointer presses
//! through the window's own handlers.

use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey, SmolStr};

use super::popover::form_ui::{self, TextArea};
use super::*;
use crate::app::form::{Control, Field, Form, Kind};
use crate::app::keyboard::KeyInput;
use crate::app::ui_tests::app_with_real_tabs;
use crate::clipboard::RealClipboard;

const MAC: bool = cfg!(target_os = "macos");
/// The platform's shortcut key.
const CHORD: ModifiersState = if MAC {
    ModifiersState::SUPER
} else {
    ModifiersState::CONTROL
};
/// The key that makes an arrow go by words.
const WORD: ModifiersState = if MAC {
    ModifiersState::ALT
} else {
    ModifiersState::CONTROL
};

/// An app showing a form with a one-line name and a multiline note.
fn app_with_form(name: &str, note: &str) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.reduced_motion = true;
    app.window_focused = true;
    app.set_overlay(Overlay::Palette);
    let mut first = Field::new("name", "Name", Control::Text);
    first.text = name.to_owned();
    let mut second = Field::new(
        "note",
        "Note",
        Control::Multiline {
            max_bytes: 4096,
            rows: 3,
        },
    );
    second.text = note.to_owned();
    second.optional = true;
    app.form = Some(Form::new("x.y", "Title", "Run", vec![first, second]));
    RealClipboard::reset();
    app
}

fn press_key(app: &mut App, key: WinitKey, mods: ModifiersState) {
    app.modifiers = mods;
    let text = match &key {
        WinitKey::Character(c) => Some(c.to_string()),
        _ => None,
    };
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text,
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
}

fn named(app: &mut App, key: NamedKey, mods: ModifiersState) {
    press_key(app, WinitKey::Named(key), mods);
}

fn letter(app: &mut App, c: &str, mods: ModifiersState) {
    press_key(app, WinitKey::Character(SmolStr::new(c)), mods);
}

fn field(app: &App, at: usize) -> &Field {
    &app.form.as_ref().expect("form").fields[at]
}

fn selected(app: &App) -> Option<&str> {
    app.form.as_ref().expect("form").selected_text()
}

fn area(app: &App, at: usize) -> TextArea {
    let [_, _, w, h] = app.geometry().viewport;
    let form = app.form.as_ref().expect("form");
    form_ui::text_areas(form, w, h)
        .into_iter()
        .find(|(i, _)| *i == at)
        .expect("a text field")
        .1
}

/// The window point just right of byte `byte` of field `at` (which the layout resolves back to
/// that byte).
fn point_of(app: &App, at: usize, byte: usize) -> [f32; 2] {
    let area = area(app, at);
    let focused = app.form.as_ref().expect("form").focus == at;
    let (layout, first, scroll) = form_ui::view(field(app, at), area, focused, "");
    let [x, y, _, h] = layout.caret_rect(byte, false);
    [
        area.rect[0] + x - scroll + 0.2,
        area.rect[1] + y - first as f32 * area.line_height + h * 0.5,
    ]
}

fn move_to(app: &mut App, p: [f32; 2]) {
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from(p[0] * app.scale),
        f64::from(p[1] * app.scale),
    ));
}

fn press_at(app: &mut App, p: [f32; 2], mods: ModifiersState) {
    move_to(app, p);
    app.modifiers = mods;
    app.left_press();
    app.modifiers = ModifiersState::empty();
}

fn click(app: &mut App, p: [f32; 2]) {
    press_at(app, p, ModifiersState::empty());
    app.left_release();
}

#[test]
fn a_click_places_the_caret_and_focuses_the_field() {
    let mut app = app_with_form("héllo world", "first line\nsecond line");
    let at = point_of(&app, 1, 15);
    click(&mut app, at);
    assert_eq!(app.form.as_ref().unwrap().focus, 1);
    assert_eq!(field(&app, 1).caret(), 15);
    letter(&mut app, "X", ModifiersState::empty());
    assert_eq!(field(&app, 1).text, "first line\nsecoXnd line");
    let p = point_of(&app, 0, 3);
    click(&mut app, p);
    assert_eq!(app.form.as_ref().unwrap().focus, 0);
    assert_eq!(field(&app, 0).caret(), 3, "after é");
    // Past the end of a line, and below the last one.
    let line = point_of(&app, 1, 5);
    let edge = area(&app, 1).rect;
    click(&mut app, [edge[0] + edge[2] - 2.0, line[1]]);
    assert_eq!(field(&app, 1).caret(), 10);
    click(&mut app, [edge[0] + 2.0, edge[1] + edge[3] - 2.0]);
    assert_eq!(field(&app, 1).caret(), field(&app, 1).text.len());
    // The pointer is a text cursor over the text only.
    assert!(app.over_form_text([edge[0] + 2.0, edge[1] + 2.0]));
    assert!(!app.over_form_text([edge[0] - 60.0, edge[1]]));
}

#[test]
fn dragging_and_shift_click_select_and_typing_replaces() {
    let mut app = app_with_form("alpha beta gamma", "");
    let (from, to) = (point_of(&app, 0, 6), point_of(&app, 0, 10));
    press_at(&mut app, from, ModifiersState::empty());
    move_to(&mut app, to);
    app.left_release();
    assert_eq!(selected(&app), Some("beta"));
    // After the release the pointer moves freely.
    let at = point_of(&app, 0, 0);
    move_to(&mut app, at);
    assert_eq!(selected(&app), Some("beta"));
    let at = point_of(&app, 0, 16);
    press_at(&mut app, at, ModifiersState::SHIFT);
    app.left_release();
    assert_eq!(selected(&app), Some("beta gamma"));
    letter(&mut app, "z", ModifiersState::empty());
    assert_eq!(field(&app, 0).text, "alpha z");
    // A drag that goes past the left edge reaches the start.
    let at = point_of(&app, 0, 5);
    press_at(&mut app, at, ModifiersState::empty());
    let start = area(&app, 0).rect;
    move_to(&mut app, [start[0] - 40.0, start[1]]);
    app.left_release();
    assert_eq!(selected(&app), Some("alpha"));
}

#[test]
fn a_double_click_takes_a_word_and_a_triple_click_a_line() {
    let mut app = app_with_form("", "one two three\nfour five");
    let p = point_of(&app, 1, 5);
    click(&mut app, p);
    assert_eq!(selected(&app), None);
    click(&mut app, p);
    assert_eq!(selected(&app), Some("two"));
    click(&mut app, p);
    assert_eq!(selected(&app), Some("one two three"));
    // A double click, then a drag, selects by words.
    let q = point_of(&app, 1, 16);
    click(&mut app, q);
    press_at(&mut app, q, ModifiersState::empty());
    let at = point_of(&app, 1, 20);
    move_to(&mut app, at);
    app.left_release();
    assert_eq!(selected(&app), Some("four five"));
}

#[test]
fn keys_move_select_delete_and_undo_in_a_text_field() {
    let mut app = app_with_form("alpha beta gamma", "");
    named(&mut app, NamedKey::ArrowLeft, WORD);
    assert_eq!(field(&app, 0).caret(), 11);
    named(&mut app, NamedKey::ArrowLeft, WORD | ModifiersState::SHIFT);
    assert_eq!(selected(&app), Some("beta "));
    named(&mut app, NamedKey::Backspace, ModifiersState::empty());
    assert_eq!(field(&app, 0).text, "alpha gamma");
    named(&mut app, NamedKey::Backspace, WORD);
    assert_eq!(field(&app, 0).text, "gamma");
    letter(&mut app, "z", CHORD);
    assert_eq!(field(&app, 0).text, "alpha gamma");
    letter(&mut app, "Z", CHORD | ModifiersState::SHIFT);
    assert_eq!(field(&app, 0).text, "gamma", "redo, not the window's zoom");
    letter(&mut app, "z", CHORD);
    named(&mut app, NamedKey::End, ModifiersState::empty());
    named(&mut app, NamedKey::Home, ModifiersState::SHIFT);
    assert_eq!(selected(&app), Some("alpha gamma"));
    named(&mut app, NamedKey::Delete, ModifiersState::empty());
    assert_eq!(field(&app, 0).text, "");
}

#[test]
fn copy_cut_and_paste_go_through_the_clipboard() {
    let mut app = app_with_form("alpha beta", "");
    named(&mut app, NamedKey::ArrowLeft, WORD | ModifiersState::SHIFT);
    letter(&mut app, "c", CHORD);
    assert_eq!(RealClipboard::peek().as_deref(), Some("beta"));
    assert_eq!(field(&app, 0).text, "alpha beta");
    letter(&mut app, "x", CHORD);
    assert_eq!(field(&app, 0).text, "alpha ");
    letter(&mut app, "a", CHORD);
    app.fake_clipboard = RealClipboard::peek();
    letter(&mut app, "v", CHORD);
    assert_eq!(field(&app, 0).text, "beta");
    // A clipboard that refuses keeps the text, and nothing selected copies nothing.
    letter(&mut app, "a", CHORD);
    RealClipboard::refuse_writes(true);
    letter(&mut app, "x", CHORD);
    assert_eq!(field(&app, 0).text, "beta");
    RealClipboard::reset();
    named(&mut app, NamedKey::End, ModifiersState::empty());
    letter(&mut app, "c", CHORD);
    assert_eq!(RealClipboard::peek(), None);
}

#[test]
fn multiline_arrows_stay_in_the_field_enter_breaks_and_the_chord_submits() {
    let mut app = app_with_form("n", "ab\ncdef");
    named(&mut app, NamedKey::Tab, ModifiersState::empty());
    assert_eq!(app.form.as_ref().unwrap().focus, 1);
    named(&mut app, NamedKey::ArrowUp, ModifiersState::empty());
    assert_eq!(app.form.as_ref().unwrap().focus, 1);
    assert_eq!(field(&app, 1).caret(), 2, "the line above, clamped");
    named(&mut app, NamedKey::Enter, ModifiersState::empty());
    assert_eq!(field(&app, 1).text, "ab\n\ncdef");
    named(&mut app, NamedKey::ArrowUp, ModifiersState::empty());
    named(&mut app, NamedKey::ArrowUp, ModifiersState::empty());
    named(&mut app, NamedKey::ArrowUp, ModifiersState::empty());
    assert_eq!(field(&app, 1).caret(), 0, "the top stays in the field");
    named(&mut app, NamedKey::Tab, ModifiersState::empty());
    assert_eq!(app.form.as_ref().unwrap().focus, 2, "Tab leaves");
    named(&mut app, NamedKey::Tab, ModifiersState::SHIFT);
    // The form runs from the multiline field: an emptied required name is reported there.
    app.form.as_mut().unwrap().fields[0].text.clear();
    named(&mut app, NamedKey::Enter, CHORD);
    assert!(field(&app, 0).error.is_some(), "the form was run");
    assert_eq!(field(&app, 1).text, "ab\n\ncdef", "no line was added");
}

#[test]
fn up_and_down_follow_wrapped_lines_and_a_long_text_scrolls_with_the_wheel() {
    let note = "word ".repeat(120);
    let mut app = app_with_form("", note.trim_end());
    named(&mut app, NamedKey::Tab, ModifiersState::empty());
    let a = area(&app, 1);
    let (layout, first, _) = form_ui::view(field(&app, 1), a, true, "");
    assert!(layout.line_count() > a.rows, "it wraps");
    assert_eq!(first, layout.line_count() - a.rows, "the caret is in view");
    named(&mut app, NamedKey::ArrowUp, ModifiersState::empty());
    let caret = field(&app, 1).caret();
    assert_eq!(
        layout.line_of(caret, field(&app, 1).upstream()),
        layout.line_count() - 2
    );
    named(&mut app, NamedKey::Home, ModifiersState::empty());
    assert_eq!(
        field(&app, 1).caret(),
        layout.line_range(layout.line_count() - 2).start,
        "the visual line's start"
    );
    // The wheel moves the view, not the caret; the next key brings the caret back.
    let held = field(&app, 1).caret();
    move_to(&mut app, [a.rect[0] + 10.0, a.rect[1] + 10.0]);
    app.wheel(winit::event::MouseScrollDelta::LineDelta(0.0, 100.0));
    assert_eq!(field(&app, 1).window.get(), 0);
    assert_eq!(field(&app, 1).caret(), held);
    assert_eq!(form_ui::view(field(&app, 1), a, true, "").1, 0);
    named(&mut app, NamedKey::ArrowLeft, ModifiersState::empty());
    assert!(form_ui::view(field(&app, 1), a, true, "").1 > 0);
}

#[test]
fn the_caret_and_selection_are_drawn_where_the_pointer_finds_them() {
    let mut app = app_with_form("alpha beta", "");
    let at = point_of(&app, 0, 0);
    press_at(&mut app, at, ModifiersState::empty());
    let at = point_of(&app, 0, 5);
    move_to(&mut app, at);
    app.left_release();
    let [_, _, w, h] = app.geometry().viewport;
    let mut scene = crate::app::gpu::UiScene::default();
    draw_overlay(&app, &mut scene, w, h);
    let drawn = scene
        .texts()
        .into_iter()
        .find(|t| t.text == "alpha beta")
        .expect("the value");
    assert!(drawn.caret && drawn.caret_index == Some(5));
    let a = area(&app, 0);
    let end = form_ui::view(field(&app, 0), a, true, "").0.x_of(0, 5);
    assert!(
        scene
            .shapes()
            .iter()
            .any(|s| { (s.rect[0] - a.rect[0]).abs() < 0.01 && (s.rect[2] - end).abs() < 0.01 }),
        "the selection wash"
    );
}

#[test]
fn a_long_single_line_scrolls_to_keep_the_caret_and_clicks_land_in_it() {
    let text = "abcdefghij".repeat(30);
    let mut app = app_with_form(&text, "");
    let a = area(&app, 0);
    let (layout, _, scroll) = form_ui::view(field(&app, 0), a, true, "");
    assert!(scroll > 0.0 && layout.line_count() == 1);
    // A click near the left edge lands in what shows there, not at the start of the text.
    click(&mut app, [a.rect[0] + 1.0, a.rect[1] + 4.0]);
    let caret = field(&app, 0).caret();
    assert!(caret > 0 && caret < text.len(), "{caret}");
    assert_eq!(
        form_ui::view(field(&app, 0), a, true, "").2,
        scroll,
        "no jump"
    );
}

#[test]
fn number_and_picker_keys_and_the_forward_sheet_fields_keep_working() {
    let (mut app, _) = app_with_real_tabs(1);
    app.reduced_motion = true;
    app.set_overlay(Overlay::Palette);
    let number = Field::new(
        "n",
        "Count",
        Control::Number {
            min: Some(1.0),
            max: None,
            integer: true,
        },
    );
    app.form = Some(Form::new("x.y", "T", "Run", vec![number]));
    named(&mut app, NamedKey::ArrowUp, ModifiersState::empty());
    named(&mut app, NamedKey::ArrowUp, ModifiersState::empty());
    assert_eq!(field(&app, 0).text, "2", "Up steps");
    let mut form = crate::app::cx::forward_form::new_form("h1", "host");
    assert!(matches!(form.kind, Kind::Forward(_)));
    let at = form
        .fields
        .iter()
        .position(|f| f.key == "listen_port")
        .expect("a port field");
    form.fields[at].text = "8080".into();
    app.form = Some(form);
    let p = point_of(&app, at, 2);
    click(&mut app, p);
    assert_eq!(app.form.as_ref().unwrap().focus, at);
    assert_eq!(field(&app, at).caret(), 2);
}

#[test]
fn an_input_method_text_replaces_the_selection() {
    let mut app = app_with_form("alpha beta", "");
    named(&mut app, NamedKey::ArrowLeft, WORD | ModifiersState::SHIFT);
    app.ime_commit("日本".into());
    assert_eq!(field(&app, 0).text, "alpha 日本");
}

fn held(app: &mut App, key: WinitKey, mods: ModifiersState) {
    app.modifiers = mods;
    let text = match &key {
        WinitKey::Character(c) => Some(c.to_string()),
        _ => None,
    };
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text,
        repeat: true,
    });
    app.modifiers = ModifiersState::empty();
}

#[test]
fn a_held_key_types_breaks_and_undoes_in_a_text_field_and_never_runs_the_form() {
    let none = ModifiersState::empty();
    let mut app = app_with_form("n", "ab");
    named(&mut app, NamedKey::Tab, none);
    held(&mut app, WinitKey::Named(NamedKey::Enter), none);
    held(&mut app, WinitKey::Named(NamedKey::Space), none);
    held(&mut app, WinitKey::Character("c".into()), none);
    assert_eq!(field(&app, 1).text, "ab\n c");
    held(&mut app, WinitKey::Character("z".into()), CHORD);
    assert_eq!(field(&app, 1).text, "ab\n ");
    app.form.as_mut().unwrap().fields[0].text.clear();
    held(&mut app, WinitKey::Named(NamedKey::Enter), CHORD);
    assert!(field(&app, 0).error.is_none(), "the form was not run");
    // Return in a one-line field runs the form: once per press.
    named(&mut app, NamedKey::Tab, ModifiersState::SHIFT);
    held(&mut app, WinitKey::Named(NamedKey::Enter), none);
    assert!(field(&app, 0).error.is_none());
}

#[test]
fn alt_with_a_letter_types_it_only_where_it_is_how_characters_are_made() {
    let mut app = app_with_form("", "");
    letter(&mut app, "x", ModifiersState::ALT);
    assert_eq!(field(&app, 0).text, if MAC { "x" } else { "" });
}

#[test]
fn the_input_methods_candidates_sit_at_the_focused_fields_caret() {
    let cursor = [1.0, 2.0, 3.0, 4.0];
    let mut app = app_with_form("name", "one\ntwo");
    app.scale = 2.0;
    for at in [0, 1] {
        app.form.as_mut().unwrap().focus = at;
        let hit = area(&app, at).hit.map(|v| f64::from(v * app.scale));
        let got = app.ime_area(Some(cursor)).expect("somewhere");
        assert!(
            got[0] > hit[0]
                && got[0] < hit[0] + hit[2]
                && got[1] >= hit[1]
                && got[1] < hit[1] + hit[3],
            "field {at}: {got:?} {hit:?}"
        );
        app.preedit = "にほん".into();
        assert!(app.ime_area(Some(cursor)).expect("somewhere")[0] > got[0]);
        app.preedit.clear();
    }
    // Not on a button, and not with the form closed.
    app.form.as_mut().unwrap().focus = 2;
    assert_eq!(app.ime_area(Some(cursor)), Some(cursor));
    app.form = None;
    app.set_overlay(Overlay::None);
    assert_eq!(app.ime_area(Some(cursor)), Some(cursor));
}

#[test]
fn long_single_line_form_uses_original_offsets_for_mouse_ime_and_home_end() {
    let _ = crate::app::gpu::text_measure::install_system_ui_for_tests();
    let text = format!("{}界e\u{301}終tail", "a".repeat(3_000));
    let mut app = app_with_form(&text, "");
    let words = text.find('終').unwrap();
    let caret = point_of(&app, 0, words);
    click(&mut app, caret);
    assert_eq!(field(&app, 0).caret(), words);
    let [_, _, w, h] = app.geometry().viewport;
    let mut scene = crate::app::gpu::UiScene::default();
    draw_overlay(&app, &mut scene, w, h);
    let value = scene.texts().into_iter().find(|t| t.caret).unwrap();
    assert!(value.text.contains("界e\u{301}終tail") && value.text.len() < 2048);
    assert!(app.ime_area(None).is_some());
    assert_ne!(value.caret_index, Some(words));
    app.preedit = "語".into();
    let mut scene = crate::app::gpu::UiScene::default();
    draw_overlay(&app, &mut scene, w, h);
    assert!(
        scene
            .texts()
            .iter()
            .any(|t| t.text.contains("界e\u{301}語終tail"))
    );
    app.preedit.clear();
    app.form_edit_key(&WinitKey::Named(NamedKey::Home));
    assert_eq!(field(&app, 0).caret(), 0);
    app.form_edit_key(&WinitKey::Named(NamedKey::End));
    assert_eq!(field(&app, 0).caret(), text.len());
}
