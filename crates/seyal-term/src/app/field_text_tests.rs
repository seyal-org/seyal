//! No field whose Return can open or run something changes the text it is given: a line holding
//! hidden, control or direction characters, or several lines, is refused whole.

use serde_json::json;
use winit::keyboard::{Key as WinitKey, ModifiersState};

use super::*;
use crate::app::cx::Show;
use crate::app::form::{Control, Field, Form, FormKey, PASTE_LINE, PASTE_ONE, UNSHOWN_TEXT};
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
fn palette_search_edits_at_the_caret_and_keeps_spaces() {
    let mut app = palette();
    app.push_palette_query("one two");
    app.refilter_now();
    let word = if cfg!(target_os = "macos") {
        ModifiersState::ALT
    } else {
        ModifiersState::CONTROL
    };
    key(&mut app, WinitKey::Named(NamedKey::ArrowLeft), word);
    key(
        &mut app,
        WinitKey::Character("x".into()),
        ModifiersState::empty(),
    );
    assert_eq!(app.query, "one xtwo");
    let undo = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    app.modifiers = undo;
    assert!(app.palette_edit_key(&WinitKey::Character("z".into())));
    app.modifiers = ModifiersState::empty();
    assert_eq!(app.query, "one two");
    let line = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    key(&mut app, WinitKey::Named(NamedKey::End), line);
    key(
        &mut app,
        WinitKey::Named(NamedKey::ArrowLeft),
        word | ModifiersState::SHIFT,
    );
    let cut = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    key(&mut app, WinitKey::Character("x".into()), cut);
    assert_eq!(app.query, "one ");
    key(&mut app, WinitKey::Named(NamedKey::End), line);
    app.push_palette_query(" ");
    assert_eq!(app.query, "one  ");
}

#[test]
fn field_history_and_window_zoom_use_separate_shortcuts() {
    let chord = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    for overlay in [
        Overlay::Palette,
        Overlay::Search,
        Overlay::Sessions,
        Overlay::Workspaces,
    ] {
        let mut app = if overlay == Overlay::Palette {
            palette()
        } else {
            app()
        };
        app.set_overlay(overlay);
        app.ime_commit("one two".into());
        key(
            &mut app,
            WinitKey::Named(NamedKey::ArrowLeft),
            ModifiersState::SHIFT,
        );
        app.ime_commit("X".into());
        assert_eq!(app.query, "one twX", "{overlay:?}");
        key(&mut app, WinitKey::Character("z".into()), chord);
        assert_eq!(app.query, "one two", "{overlay:?}");
        assert!(!app.zoomed(&app.focused));
        key(
            &mut app,
            WinitKey::Character("Z".into()),
            chord | ModifiersState::SHIFT,
        );
        assert_eq!(app.query, "one twX", "{overlay:?}");
        assert!(!app.zoomed(&app.focused));
    }

    let (mut terminal, tabs) = app_with_real_tabs(1);
    super::ui_tests::split_tabs(&mut terminal, &tabs);
    let zoom = |app: &mut App| {
        if cfg!(target_os = "macos") {
            key(
                app,
                WinitKey::Named(NamedKey::Enter),
                ModifiersState::SUPER | ModifiersState::SHIFT,
            );
        } else {
            app.run_command(keys::Command::ZoomPane);
        }
    };
    zoom(&mut terminal);
    assert!(terminal.zoomed(&terminal.focused));
    zoom(&mut terminal);
    assert!(!terminal.zoomed(&terminal.focused));
}

#[path = "editor_guard_tests.rs"]
mod editor_guard_tests;

#[test]
fn local_history_stays_with_its_field_when_the_rows_or_overlay_change() {
    let chord = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    let mut app = palette();
    app.ime_commit("split pane".into());
    app.cx.quick.moved.by_itself(Some("old"), Some("new"));
    key(&mut app, WinitKey::Character("z".into()), chord);
    assert!(app.query.is_empty());
    key(
        &mut app,
        WinitKey::Character("z".into()),
        chord | ModifiersState::SHIFT,
    );
    assert_eq!(app.query, "split pane");
    key(&mut app, WinitKey::Character("a".into()), chord);
    key(
        &mut app,
        WinitKey::Named(NamedKey::Backspace),
        ModifiersState::empty(),
    );
    app.open_pane_search();
    key(&mut app, WinitKey::Character("z".into()), chord);
    assert!(
        app.query.is_empty(),
        "the previous field's text must stay there"
    );

    app.set_overlay(Overlay::QuickConnect);
    app.ime_commit("staging look-up".into());
    assert_eq!(app.cx.quick.field, "staging look-up");
    app.cx.quick.moved.by_itself(Some("old"), Some("new"));
    key(&mut app, WinitKey::Character("z".into()), chord);
    assert!(app.cx.quick.field.is_empty());
}

#[test]
fn a_focused_non_text_attention_card_does_not_send_commits_to_the_pane() {
    let mut app = app();
    app.pending_requests =
        vec![json!({"id": "r3", "kind": "approve", "title": "Run it", "detail": "d"})];
    app.set_overlay(Overlay::Attention);
    app.attention_focused = true;
    app.last_typed_at = None;
    app.ime_commit("é".into());
    assert!(app.last_typed_at.is_none());
    assert!(app.attention_query.is_empty());
    app.attention_focused = false;
    app.ime_commit("é".into());
    assert!(app.last_typed_at.is_some());
}

#[test]
fn pending_parameter_and_attention_answers_keep_local_history() {
    let chord = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    let mut prompt = palette();
    prompt.pending_action = Some("tab.rename".into());
    let mut attention = app();
    attention.pending_requests =
        vec![json!({"id": "r2", "kind": "prompt", "title": "Name it", "detail": "d"})];
    attention.set_overlay(Overlay::Attention);
    attention.attention_focused = true;
    for app in [&mut prompt, &mut attention] {
        let value = |app: &App| {
            if app.overlay == Overlay::Attention {
                app.attention_query.clone()
            } else {
                app.query.clone()
            }
        };
        app.ime_commit("ab".into());
        key(
            app,
            WinitKey::Named(NamedKey::ArrowLeft),
            ModifiersState::empty(),
        );
        app.ime_commit("日本".into());
        assert_eq!(value(app), "a日本b");
        key(app, WinitKey::Character("z".into()), chord);
        assert_eq!(value(app), "ab");
        key(
            app,
            WinitKey::Character("z".into()),
            chord | ModifiersState::SHIFT,
        );
        assert_eq!(value(app), "a日本b");
    }
}

#[test]
fn find_can_replace_a_selection_at_the_character_limit() {
    let mut app = app();
    app.open_find();
    app.ime_commit("a".repeat(256));
    key(
        &mut app,
        WinitKey::Character("a".into()),
        if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        },
    );
    app.ime_commit("日本".into());
    assert_eq!(&*app.find.as_ref().unwrap().query, "日本");
}

#[test]
fn composed_search_text_keeps_combining_marks_and_non_latin_scripts() {
    let mut app = palette();
    let composed = "e\u{301} 日本 العربية";
    app.ime_commit(composed.to_owned());
    assert_eq!(app.query, composed);
    key(
        &mut app,
        WinitKey::Named(NamedKey::Backspace),
        ModifiersState::empty(),
    );
    assert_eq!(app.query, "e\u{301} 日本 العربي");
}

#[test]
fn a_full_palette_query_can_be_replaced_over_its_selection() {
    let mut app = palette();
    app.push_palette_query(&"a".repeat(200));
    let select_all = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    key(&mut app, WinitKey::Character("a".into()), select_all);
    key(
        &mut app,
        WinitKey::Character("b".into()),
        ModifiersState::empty(),
    );
    assert_eq!(app.query, "b");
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
fn moving_the_caret_does_not_refocus_a_destructive_confirmation_on_accept() {
    use winit::keyboard::NamedKey;
    let mut app = app();
    app.open_confirm("privacy.delete", json!({"what": ["history"]}));
    let card = app.confirm.as_mut().expect("confirmation");
    let word = card
        .rich
        .as_ref()
        .unwrap()
        .typed
        .as_ref()
        .unwrap()
        .word
        .clone();
    card.type_text(&word).unwrap();
    assert_eq!(card.focus, 1);
    card.key(&WinitKey::Named(NamedKey::Tab), false);
    card.key(&WinitKey::Named(NamedKey::ArrowLeft), false);
    card.edit_typed(text_edit::EditCommand::SelectAll);
    assert_eq!(
        card.key(&WinitKey::Named(NamedKey::Enter), false),
        confirm::Outcome::Cancel
    );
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
            why == Some(UNSHOWN_TEXT) || why == Some(PASTE_LINE),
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
        app.cx_reset_for_test();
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

/// Other space characters, and letters that lowercasing turns into plain ones.
#[test]
fn a_query_that_only_looks_like_a_command_selects_none() {
    for text in ["new tab\u{3000}", "\u{a0}new tab", "new tab\u{2003}"] {
        let mut app = palette();
        app.query = text.into();
        app.refilter_now();
        assert!(
            app.selected >= app.filtered.len(),
            "{text:?}: {}",
            app.selected
        );
        assert_eq!(app.query, text, "it keeps what was typed");
    }
}

#[test]
fn a_pane_search_with_another_space_selects_nothing_by_itself() {
    let mut app = app();
    app.set_overlay(Overlay::Search);
    app.ime_commit("\u{3000}".into());
    assert_eq!(app.query, "\u{3000}");
    assert!(app.selected >= app.search_results.len(), "{}", app.selected);
}

#[test]
fn a_pick_filter_that_was_cut_selects_nothing() {
    let mut app = app();
    app.snapshot_mode = true;
    app.call(
        "agent.start",
        json!({"name": "bot", "kind": "shell", "argv": ["/bin/sh", "-c", "sleep 30"],
            "placement": "split"}),
    );
    app.set_overlay(Overlay::Palette);
    app.push_palette_query("stop agent");
    app.refilter_now();
    let at = app
        .filtered
        .iter()
        .position(|r| r["title"] == "Stop Agent")
        .expect("the command");
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(app.pick.is_some());
    // Every word of it is the agent's name, so what is left after the cut still matches.
    app.pick_text(&"bot ".repeat(80));
    assert!(!app.filtered.is_empty(), "the rows are still listed");
    assert!(app.selected >= app.filtered.len(), "{}", app.selected);
}

/// A field that runs or saves on Return takes a text whole or not at all, and says why.
#[test]
fn a_field_that_has_no_room_takes_none_of_the_text() {
    let long = "a".repeat(2000);
    let mut confirm = app();
    confirm.open_confirm("privacy.delete", json!({"what": ["history"]}));
    let taken = confirm.confirm.as_mut().expect("card").type_text(&long);
    assert!(taken.is_err());
    let card = confirm.confirm.as_ref().expect("card");
    let typed = card.rich.as_ref().and_then(|r| r.typed.as_ref());
    assert_eq!(typed.expect("typed").input, "");

    let mut rename = app();
    rename.set_overlay(Overlay::Palette);
    rename.pending_action = Some("tab.rename".into());
    rename.query = "db".into();
    rename.selected = 0;
    rename.workspace_rename_text(&long);
    assert_eq!(rename.query, "db");

    let mut settings = app();
    settings.open_settings(None);
    settings.settings_text(&long);
    assert_eq!(settings.settings_sheet.as_ref().expect("open").query, "");
    use crate::app::settings_sheet::{Popup, Target};
    settings.settings_activate(Target::Swatch("ui.workspace_colors".into(), 0));
    let hex = |app: &App| match &app.settings_sheet.as_ref().expect("open").popup {
        Some(Popup::Color { hex, .. }) => hex.clone(),
        _ => panic!("colour popup"),
    };
    let before = hex(&settings);
    settings.settings_text("#123456789");
    assert_eq!(hex(&settings), before);
}

/// The words fit the field: only a connection field speaks of commands.
#[test]
fn several_lines_outside_a_connection_field_speak_of_lines() {
    let fields = vec![Field::new("name", "Name", Control::Text)];
    let mut form = Form::new("worktree.create", "T", "Run", fields);
    form.key(FormKey::Paste("one\ntwo".into()));
    assert_eq!(
        form.fields[0].error.as_deref(),
        Some("Paste one line at a time")
    );
    let fields = vec![Field::new("host", "Host", Control::Text)];
    let mut form = Form::new("host.add", "T", "Add", fields);
    form.key(FormKey::Paste("one\ntwo".into()));
    assert_eq!(form.fields[0].error.as_deref(), Some(PASTE_ONE));
}

/// Listing folds case in every script, as before.
const CASED: [(&str, &str); 2] = [
    ("\u{e4}rger", "\u{c4}rger"),
    (
        "\u{43c}\u{43e}\u{441}\u{43a}\u{432}\u{430}",
        "\u{41c}\u{43e}\u{441}\u{43a}\u{432}\u{430}",
    ),
];
/// A Kelvin sign where a `k` is read.
const LOOK_ALIKE: &str = "\u{212a}iosk";

#[test]
fn commands_and_choices_are_listed_whatever_the_case() {
    for (typed, name) in CASED {
        let row = json!({"name": "x.y", "title": name, "description": name});
        let query = palette::normalize(typed);
        assert!(palette::action_matches(&row, &query), "{typed}");
        assert_eq!(palette::title_rank(&row, typed), 0, "{typed}");
        assert!(
            palette::normalize(name).contains(&query),
            "{typed}: a pick list"
        );
    }
}

#[test]
fn a_tab_and_a_workspace_are_listed_whatever_the_case() {
    for (typed, name) in CASED.into_iter().chain([("kiosk", LOOK_ALIKE)]) {
        let mut app = app();
        let tab = crate::app::tab_jump::tabs(&app, false)[0].id.clone();
        app.call("tab.rename", json!({"tab": tab, "name": name}));
        app.refresh_layout();
        app.set_overlay(Overlay::Sessions);
        app.ime_commit(typed.into());
        let tabs = filtered_session_tabs(&app);
        assert_eq!(tabs.len(), usize::from(name != LOOK_ALIKE), "{typed}");

        app.last_layout["model"]["workspaces"][0]["name"] = json!(name);
        app.set_overlay(Overlay::None);
        app.set_overlay(Overlay::Workspaces);
        app.query.clear();
        app.ime_commit(typed.into());
        assert!(app.workspace_row_count() >= 1, "{typed}");
        let target = app.selected_workspace_target();
        let listed = matches!(target, Some(crate::app::workspaces::Target::Workspace(_)));
        assert_eq!(listed, name != LOOK_ALIKE, "{typed}");
    }
}

/// Both directions: the Kelvin sign is never `k`, in the query or in the row.
#[test]
fn the_tab_and_workspace_pickers_choose_nothing_for_a_look_alike_query() {
    let mut app = app();
    let tab = crate::app::tab_jump::tabs(&app, false)[0].id.clone();
    app.call("tab.rename", json!({"tab": tab, "name": "kiosk"}));
    app.refresh_layout();
    app.set_overlay(Overlay::Sessions);
    app.ime_commit(LOOK_ALIKE.into());
    assert!(filtered_session_tabs(&app).is_empty());

    app.last_layout["model"]["workspaces"][0]["name"] = json!("kiosk");
    app.set_overlay(Overlay::None);
    app.set_overlay(Overlay::Workspaces);
    app.query.clear();
    app.ime_commit(LOOK_ALIKE.into());
    let target = app.selected_workspace_target();
    let create = crate::app::workspaces::Target::Create(LOOK_ALIKE.into());
    assert_eq!(
        target,
        Some(create),
        "only the typed name itself is offered"
    );
}

#[test]
fn a_settings_option_list_is_not_narrowed_to_a_look_alike() {
    use crate::app::settings_sheet::{Popup, Target, filtered_options};
    let mut app = app();
    app.open_settings(None);
    app.settings_activate(Target::Select("term.theme_mode".into()));
    let options = |app: &App, typed: &str| {
        let sheet = app.settings_sheet.as_ref().expect("open");
        let setting = sheet.model.get("term.theme_mode").expect("setting");
        filtered_options(sheet, setting, typed).len()
    };
    assert!(matches!(
        app.settings_sheet.as_ref().expect("open").popup,
        Some(Popup::Select { .. })
    ));
    assert_eq!(options(&app, "DARK"), 1);
    assert_eq!(options(&app, "dar\u{212a}"), 0);
}

/// Words are parted by plain spaces only: any other space is a character like any other.
#[test]
fn a_command_search_with_another_space_between_words_finds_no_command() {
    for space in ["\u{3000}", "\u{a0}"] {
        let mut app = palette();
        app.push_palette_query(&format!("new{space}tab"));
        app.refilter_now();
        let commands: Vec<_> = app.filtered.iter().filter(|r| r["name"] != "").collect();
        assert!(commands.is_empty(), "{space:?}: {commands:?}");
    }
    let mut app = palette();
    app.push_palette_query("new tab");
    app.refilter_now();
    assert!(app.filtered.iter().any(|r| r["title"] == "New Tab"));
}

/// A number field takes a pasted number whole, or refuses the line: never its digits alone.
#[test]
fn a_number_field_takes_a_pasted_number_or_nothing() {
    let number = Control::Number {
        min: Some(1.0),
        max: Some(65535.0),
        integer: true,
    };
    for (text, want) in [
        ("80:80", ""),
        ("22 22", ""),
        ("8O80", ""),
        (" 8080 ", "8080"),
    ] {
        let fields = vec![Field::new("listen_port", "Port", number.clone())];
        let mut form = Form::new("forward.rule_add", "T", "Run", fields);
        form.key(FormKey::Paste(text.to_owned()));
        assert_eq!(form.fields[0].text, want, "{text:?}");
        assert_eq!(form.fields[0].error.is_some(), want.is_empty(), "{text:?}");
    }
}

/// An open setting field's refusal names the unit its limit is in.
#[test]
fn an_open_setting_fields_limit_is_said_in_its_own_unit() {
    use crate::app::settings_sheet::Target;
    let mut app = app();
    app.open_settings(None);
    app.settings_activate(Target::Text("shell.program".into()));
    app.settings_text(&"é".repeat(600));
    let said = app.notices.latest().expect("refused").text.clone();
    assert!(said.contains("1024 bytes"), "{said}");
}

#[test]
fn shared_field_draws_and_hits_the_scrolled_caret_and_selection_at_twenty_points() {
    use crate::app::field_editor::Line;
    use crate::app::text_edit::{EditCommand, Motion, TextEditState};

    let app = app();
    let mut colors = app.chrome_colors();
    let rect = [12.0, 8.0, 75.0, 28.0];
    let mut text = "abcdefghijklmnopqrstu".repeat(5);
    let mut edit = TextEditState::default();
    edit.apply(&mut text, EditCommand::Extend(Motion::CharLeft), 512);
    for dark in [true, false] {
        colors.dark = dark;
        let mut scene = gpu::UiScene::default();
        let line = Line {
            text: &text,
            edit: &edit,
            preedit: Some(""),
        };
        line.draw(&mut scene, rect, 20.0, "", colors);
        let caret = scene.field_caret.expect("visible caret");
        assert!(caret[0] > rect[0] && caret[0] + caret[2] <= rect[0] + rect[2]);
        assert_eq!(line.hit(rect, 20.0, caret[0]), text.len() - 1);
        let drawn = scene.texts().into_iter().find(|t| t.caret).unwrap();
        assert_eq!(drawn.size, 20.0);
        assert_eq!(drawn.clip, Some(rect));
        assert_eq!(drawn.caret_index, Some(text.len() - 1));
        let wash = tokens::field_selection(colors.accent, dark);
        assert!(
            scene
                .shapes()
                .into_iter()
                .any(|s| s.fill == wash && s.rect[2] > 0.0)
        );

        edit.apply(&mut text, EditCommand::Move(Motion::LineStart), 512);
        let mut start = gpu::UiScene::default();
        Line {
            text: &text,
            edit: &edit,
            preedit: Some(""),
        }
        .draw(&mut start, rect, 20.0, "", colors);
        assert_eq!(start.field_caret.unwrap()[0], rect[0]);
        edit.apply(&mut text, EditCommand::Move(Motion::LineEnd), 512);
        edit.apply(&mut text, EditCommand::Extend(Motion::CharLeft), 512);
    }
}

#[test]
fn settings_click_preedit_cancel_and_commit_follow_the_real_caret() {
    use crate::app::settings_sheet::Target;
    use winit::keyboard::NamedKey;

    let mut app = app();
    app.viewport_size = (640, 500);
    app.scale = 1.0;
    app.open_settings(None);
    app.settings_text("ab");
    let search = app
        .settings_hits()
        .into_iter()
        .find(|h| h.target == Target::Search)
        .unwrap();
    // A click at the start must place the caret before both letters.
    app.pointer = (
        f64::from(search.rect[0] + 28.0),
        f64::from(search.rect[1] + 12.0),
    );
    app.settings_click();
    let draw = |app: &mut App| {
        let mut scene = gpu::UiScene::default();
        app.draw_settings(&mut scene);
        let t = scene
            .texts()
            .into_iter()
            .find(|item| item.caret)
            .expect("Settings search caret");
        let value = (t.text.clone(), t.caret_index);
        app.chrome = scene;
        (value, app.ime_area(None).unwrap())
    };
    let (value, start) = draw(&mut app);
    assert_eq!(value, ("ab".into(), Some(0)));

    // WindowEvent::Ime::Preedit stores the unfinished text here, including empty on cancellation.
    app.preedit = "日本".into();
    let (value, composing) = draw(&mut app);
    assert_eq!(value, ("日本ab".into(), Some("日本".len())));
    assert!(composing[0] > start[0]);
    assert_eq!(composing[1], start[1]);
    assert_eq!(app.settings_sheet.as_ref().unwrap().query, "ab");
    app.preedit.clear();
    assert_eq!(draw(&mut app), (("ab".into(), Some(0)), start));

    app.modifiers = ModifiersState::SHIFT;
    app.settings_key(&WinitKey::Named(NamedKey::ArrowRight), None, true);
    app.modifiers = ModifiersState::empty();
    app.preedit = "日".into();
    assert_eq!(draw(&mut app).0, ("日b".into(), Some("日".len())));
    app.ime_commit("e\u{301}".into());
    assert_eq!(app.settings_sheet.as_ref().unwrap().query, "e\u{301}b");
    assert!(app.preedit.is_empty());
    assert_eq!(
        draw(&mut app).0,
        ("e\u{301}b".into(), Some("e\u{301}".len()))
    );
    app.settings_key(&WinitKey::Named(NamedKey::Backspace), None, false);
    assert_eq!(app.settings_sheet.as_ref().unwrap().query, "b");
}

#[test]
fn terminal_find_replaces_a_selection_with_composed_text_and_keeps_spaces() {
    use winit::keyboard::NamedKey;
    let mut app = app();
    app.open_find();
    key(
        &mut app,
        WinitKey::Character("ab".into()),
        ModifiersState::empty(),
    );
    key(
        &mut app,
        WinitKey::Named(NamedKey::Space),
        ModifiersState::empty(),
    );
    key(
        &mut app,
        WinitKey::Named(NamedKey::ArrowLeft),
        ModifiersState::SHIFT,
    );
    app.ime_commit("日本".into());
    assert_eq!(&*app.find.as_ref().unwrap().query, "ab日本");
    key(
        &mut app,
        WinitKey::Named(NamedKey::Space),
        ModifiersState::empty(),
    );
    assert_eq!(&*app.find.as_ref().unwrap().query, "ab日本 ");
}

#[test]
fn shared_field_long_text_draws_and_hits_original_graphemes() {
    use crate::app::field_editor::Line;
    use crate::app::text_edit::{EditCommand, Motion, TextEditState};

    let _ = gpu::text_measure::install_system_ui_for_tests();
    let colors = app().chrome_colors();
    let rect = [12.0, 8.0, 180.0, 28.0];
    for count in [1_500, 3_000, 60_000] {
        let mut text = format!("{}界e\u{301}終tail", "a".repeat(count - 8));
        assert_eq!(text.chars().count(), count);
        let at = text.find('終').unwrap();
        let mut edit = TextEditState::default();
        edit.apply(&mut text, EditCommand::SetCaret(at), 65_536);
        edit.apply(&mut text, EditCommand::Extend(Motion::CharLeft), 65_536);
        let selected_edge = text.find('e').unwrap();
        for preedit in ["", "語"] {
            let line = Line {
                text: &text,
                edit: &edit,
                preedit: Some(preedit),
            };
            let mut scene = gpu::UiScene::default();
            line.draw(&mut scene, rect, 16.0, "", colors);
            let caret = scene.field_caret.expect("visible caret");
            assert!(caret[0] > rect[0] && caret[0] + caret[2] <= rect[0] + rect[2]);
            let drawn = scene.texts().into_iter().find(|t| t.caret).unwrap();
            assert!(drawn.text.chars().count() <= 2048, "{count}");
            assert!(drawn.text.contains(if preedit.is_empty() {
                "界e\u{301}終"
            } else {
                "界語終"
            }));
            assert_eq!(
                line.hit(rect, 16.0, caret[0]),
                selected_edge,
                "{count} {preedit}"
            );
            if preedit.is_empty() {
                assert!(
                    scene
                        .shapes()
                        .iter()
                        .any(|s| s.rect[3] > 16.0 && s.rect[3] < rect[3] && s.radii[0] > 0.0)
                );
            }
        }
    }
}

#[test]
fn find_keeps_the_current_match_while_editing_only_the_selection() {
    let mut app = app();
    app.open_find();
    app.find_text("search me");
    let find = app.find.as_mut().unwrap();
    find.index = Some(4);
    find.matches = 9;
    let chord = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    key(
        &mut app,
        WinitKey::Named(NamedKey::ArrowLeft),
        ModifiersState::SHIFT,
    );
    key(&mut app, WinitKey::Character("c".into()), chord);
    app.find_text("");
    assert_eq!(app.find.as_ref().unwrap().index, Some(4));
    app.find_text("new");
    assert_ne!(app.find.as_ref().unwrap().index, Some(4));
}

#[test]
fn focused_single_line_editors_report_value_and_selection_to_accesskit() {
    use accesskit::Role;

    for overlay in ["palette", "rename", "confirm", "settings", "find"] {
        let mut app = app();
        app.viewport_size = (1280, 760);
        match overlay {
            "palette" => app.set_overlay(Overlay::Palette),
            "rename" => app.rename_tab_at(&app.tab.clone()),
            "confirm" => app.open_confirm("privacy.delete", json!({"what":["history"]})),
            "settings" => app.open_settings(None),
            "find" => app.open_find(),
            _ => unreachable!(),
        }
        let text = "ae\u{301}界";
        let chord = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        };
        key(&mut app, WinitKey::Character("a".into()), chord);
        app.ime_commit(text.into());
        key(
            &mut app,
            WinitKey::Named(NamedKey::ArrowLeft),
            ModifiersState::SHIFT,
        );
        let tree = app.accessible_tree(
            &mut accessibility::AccessibilityIds::default(),
            &[],
            &app.geometry(),
        );
        let field = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
        assert_eq!(field.1.role(), Role::TextInput, "{overlay}");
        assert_eq!(field.1.value(), Some(text), "{overlay}");
        let range = field
            .1
            .text_selection()
            .unwrap_or_else(|| panic!("{overlay}: no selection"));
        assert_eq!(range.anchor.character_index, 3, "{overlay}");
        assert_eq!(range.focus.character_index, 2, "{overlay}");
        assert_eq!(field.1.children(), &[range.focus.node], "{overlay}");
    }
}

#[test]
fn shared_field_draws_a_right_to_left_selection() {
    use crate::app::field_editor::Line;
    use crate::app::text_edit::{EditCommand, Motion, TextEditState};
    if !gpu::text_measure::install_system_ui_for_tests() {
        return;
    }

    let mut text = "שלום".to_owned();
    let mut edit = TextEditState::default();
    edit.apply(&mut text, EditCommand::Extend(Motion::CharLeft), 64);
    let mut scene = gpu::UiScene::default();
    let colors = app().chrome_colors();
    Line {
        text: &text,
        edit: &edit,
        preedit: Some(""),
    }
    .draw(&mut scene, [10.0, 8.0, 140.0, 30.0], 16.0, "", colors);
    assert!(
        scene
            .shapes()
            .iter()
            .any(|s| s.fill == tokens::field_selection(colors.accent, colors.dark))
    );

    let layout = crate::app::text_edit::EditLayout::field_line(
        &text,
        Some(text.len()),
        30.0,
        crate::app::text_edit::Face {
            size: 16.0,
            mono: false,
        },
    );
    assert_eq!(
        layout.field_caret_rect(text.len()),
        layout.caret_rect(text.len(), false)
    );
}

#[test]
fn settings_option_filter_reports_the_selection_to_accesskit() {
    use crate::app::settings_sheet::Target;
    let mut app = app();
    app.viewport_size = (1280, 760);
    app.open_settings_page("terminal");
    app.settings_activate(Target::Select("term.font_family".into()));
    app.settings_text("mon");
    key(
        &mut app,
        WinitKey::Named(NamedKey::ArrowLeft),
        ModifiersState::SHIFT,
    );
    let tree = app.accessible_tree(
        &mut accessibility::AccessibilityIds::default(),
        &[],
        &app.geometry(),
    );
    let node = &tree
        .nodes
        .iter()
        .find(|(id, _)| *id == tree.focus)
        .unwrap()
        .1;
    assert_eq!(node.label(), Some("Search options"));
    assert_eq!(node.value(), Some("mon"));
    let selection = node.text_selection().expect("the option search selection");
    assert_eq!(selection.anchor.character_index, 3);
    assert_eq!(selection.focus.character_index, 2);
}
