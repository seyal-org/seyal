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
    rename.workspace_name_caret = 2;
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
