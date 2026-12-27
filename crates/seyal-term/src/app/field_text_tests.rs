//! No field whose Return can open or run something changes the text it is given: a line holding
//! hidden, control or direction characters, or several lines, is refused whole.

use serde_json::json;
use winit::keyboard::{Key as WinitKey, ModifiersState};

use super::*;
use crate::app::cx::Show;
use crate::app::form::{Control, Field, Form, FormKey, PASTE_ONE, UNSHOWN_TEXT};
use crate::app::keyboard::KeyInput;
use crate::app::ui_tests::app_with_real_tabs;

/// A tab, an override, a zero-width space, a control, and two lines.
const UNFIT: [&str; 5] = [
    "db\tone",
    "db\u{202e}one",
    "db\u{200b}one",
    "db\u{7}one",
    "db\none",
];
/// A family and a Persian word: their joiners are part of the text.
const JOINED: &str = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} \u{645}\u{6cc}\u{200c}\u{62e}";

fn app() -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.reduced_motion = true;
    app.window_focused = true;
    app
}

fn palette() -> App {
    let mut app = app();
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.settle_palette();
    app
}

fn key(app: &mut App, key: WinitKey, mods: ModifiersState) {
    app.modifiers = mods;
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
}

fn paste_chord(app: &mut App, text: &str) {
    app.fake_clipboard = Some(text.to_owned());
    let chord = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    key(app, WinitKey::Character("v".into()), chord);
}

#[test]
fn the_palette_search_takes_a_line_as_it_is_or_not_at_all() {
    for text in UNFIT {
        for way in ["typed", "composed", "pasted"] {
            let mut app = palette();
            app.push_palette_query("db");
            app.refilter_now();
            match way {
                "typed" => app.push_palette_query(text),
                "composed" => app.ime_commit(text.to_owned()),
                _ => paste_chord(&mut app, text),
            }
            assert_eq!(app.query, "db", "{way} {text:?}");
        }
    }
    let mut app = palette();
    app.push_palette_query(&format!("{JOINED}\n"));
    assert_eq!(app.query, JOINED);
}

#[test]
fn a_pane_and_tab_picker_takes_a_line_as_it_is_or_not_at_all() {
    for overlay in [Overlay::Search, Overlay::Sessions, Overlay::Workspaces] {
        for text in UNFIT {
            let mut app = app();
            app.set_overlay(overlay);
            app.ime_commit("db".into());
            app.ime_commit(text.to_owned());
            assert_eq!(app.query, "db", "{text:?}");
        }
        let mut app = app();
        app.set_overlay(overlay);
        app.ime_commit(format!("{JOINED}\n"));
        assert_eq!(app.query, JOINED);
    }
}

#[test]
fn an_answer_to_an_agent_takes_a_line_as_it_is_or_not_at_all() {
    for text in UNFIT {
        let mut app = app();
        app.pending_requests =
            vec![json!({"id": "r2", "kind": "prompt", "title": "Name it", "detail": "d"})];
        app.set_overlay(Overlay::Attention);
        app.attention_focused = true;
        app.ime_commit("db".into());
        app.ime_commit(text.to_owned());
        assert_eq!(app.attention_query, "db", "{text:?}");
    }
}

#[test]
fn the_word_that_allows_an_action_takes_nothing_it_would_have_to_change() {
    for text in UNFIT {
        let mut app = app();
        app.open_confirm("privacy.delete", json!({"what": ["history"]}));
        let taken = app.confirm.as_mut().expect("card").type_text(text);
        assert!(taken.is_err(), "{text:?}");
        let card = app.confirm.as_ref().expect("card");
        let typed = card.rich.as_ref().and_then(|r| r.typed.as_ref());
        assert_eq!(typed.expect("typed").input, "", "{text:?}");
    }
}

#[test]
fn a_rename_takes_a_line_as_it_is_or_not_at_all() {
    for text in UNFIT {
        let mut app = app();
        app.set_overlay(Overlay::Palette);
        app.pending_action = Some("tab.rename".into());
        app.query = "db".into();
        app.selected = 0;
        app.workspace_rename_text(text);
        assert_eq!(app.query, "db", "{text:?}");
    }
}

#[test]
fn settings_take_a_line_as_it_is_or_not_at_all() {
    for text in UNFIT {
        let mut app = app();
        app.open_settings(None);
        app.settings_text("db");
        app.settings_text(text);
        let sheet = app.settings_sheet.as_ref().expect("open");
        assert_eq!(sheet.query, "db", "{text:?}");
    }
}

#[test]
fn every_form_takes_a_line_as_it_is_or_not_at_all() {
    for text in UNFIT {
        let fields = vec![Field::new("name", "Name", Control::Text)];
        let mut form = Form::new("worktree.create", "T", "Run", fields);
        form.key(FormKey::Paste(text.to_owned()));
        assert_eq!(form.fields[0].text, "", "{text:?}");
        let why = form.fields[0].error.as_deref();
        assert!(
            why == Some(UNSHOWN_TEXT) || why == Some(PASTE_ONE),
            "{text:?}"
        );
    }
}

#[test]
fn the_connections_search_and_what_it_opens_with_take_a_line_as_it_is_or_not_at_all() {
    for text in UNFIT {
        let mut app = app();
        app.cx_show(Show::parse(&json!({"view": "manage"})).expect("view"));
        app.cx_text("db");
        app.cx_text(text);
        assert_eq!(app.cx_view_query(), "db", "typed {text:?}");
        app.cx_close();
        app.cx_show(Show::parse(&json!({"view": "manage", "text": text})).expect("view"));
        assert_eq!(app.cx_view_query(), "", "opened with {text:?}");
    }
}

/// Even a line that got into the search some other way picks no command by itself.
#[test]
fn a_command_is_not_the_default_for_a_line_that_would_change_when_cleaned() {
    let mut app = palette();
    app.query = "new\u{200b} tab".into();
    app.refilter_now();
    assert!(app.selected >= app.filtered.len(), "{}", app.selected);
}

/// Return saves an open field, so what is in it is never a cut value.
#[test]
fn an_open_setting_field_takes_all_of_a_paste_or_none() {
    use crate::app::settings_sheet::Target;
    let mut app = app();
    app.open_settings(None);
    app.settings_activate(Target::Text("shell.program".into()));
    app.settings_text("/bin/sh");
    app.settings_text(&"x".repeat(2000));
    let sheet = app.settings_sheet.as_ref().expect("open");
    assert_eq!(sheet.editing.as_ref().expect("editing").1, "/bin/sh");
}
