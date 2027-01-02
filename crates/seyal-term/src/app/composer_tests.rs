//! The comment box against the window's own shortcuts: every editing key of the keymap through
//! `handle_key`, the input method, the clipboard and the real mouse handlers, in the side panel
//! and the wide view, with nothing reaching a terminal or running a pane command.

use super::*;
use crate::app::keyboard::KeyInput;
use crate::app::keys::{self, Key};
use crate::app::panels::{ChangedFile, Changes, panel_layout, review_model};
use crate::app::text_edit::TextEdit;
use crate::app::ui_tests::app_with_real_tabs;
use crate::clipboard::{Clipboard, RealClipboard};
use serde_json::json;

const REPO: &str = "/nonexistent/composer";
const DIFF: &str = "diff --git a/a.rs b/a.rs\n@@ -1,3 +1,4 @@\n one\n+two\n three\n four\n";
const TEXT: &str = "alpha beta gamma\ndelta epsilon zeta\neta theta";

fn app_with(view: bool) -> App {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1400, 900);
    app.set_panel("changes", true, true);
    app.panels.changes = Changes {
        repo: REPO.into(),
        files: vec![ChangedFile {
            path: "a.rs".into(),
            status: 'M',
        }],
        diff: DIFF.into(),
        ..Changes::default()
    };
    app.panels.review.reset(REPO);
    app.panels.review.tree = "ab".repeat(20);
    app.panels.review.base = "cd".repeat(20);
    if view {
        app.review_open_view();
    }
    open(&mut app);
    app
}

/// The box on line 2, asked for as a press on its number does.
fn open(app: &mut App) {
    let (lines, nos) = app.panels.review_rows();
    let target = crate::app::panels::review_target(&lines, &nos, 2, 2).expect("a line");
    app.open_comment_form(target);
}

fn boxed(app: &App) -> &crate::app::panels::review_composer::Composer {
    app.panels.review.composer.as_ref().expect("the box")
}

fn named(k: NamedKey) -> WinitKey {
    WinitKey::Named(k)
}

fn letter(c: &str) -> WinitKey {
    WinitKey::Character(c.into())
}

fn send(app: &mut App, key: WinitKey, mods: ModifiersState, text: Option<&str>, repeat: bool) {
    app.modifiers = mods;
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: text.map(str::to_owned),
        repeat,
    });
    app.modifiers = ModifiersState::empty();
}

fn every_key() -> Vec<WinitKey> {
    use NamedKey as N;
    let mut keys: Vec<WinitKey> = [
        N::ArrowLeft,
        N::ArrowRight,
        N::ArrowUp,
        N::ArrowDown,
        N::Home,
        N::End,
        N::PageUp,
        N::PageDown,
        N::Backspace,
        N::Delete,
        N::Enter,
        N::Escape,
        N::Tab,
        N::Space,
        N::F11,
    ]
    .map(named)
    .to_vec();
    keys.extend(
        "abcdefghijklmnopqrstuvwxyz0123456789,.[]\\=-/`;'"
            .chars()
            .map(|c| letter(&c.to_string())),
    );
    keys
}

fn every_mods() -> Vec<ModifiersState> {
    (0..16)
        .map(|bits| {
            let mut mods = ModifiersState::empty();
            for (bit, flag) in [
                ModifiersState::SHIFT,
                ModifiersState::CONTROL,
                ModifiersState::ALT,
                ModifiersState::SUPER,
            ]
            .into_iter()
            .enumerate()
            {
                if bits & (1 << bit) != 0 {
                    mods |= flag;
                }
            }
            mods
        })
        .collect()
}

/// What no key in the box may change.
fn outside(app: &App) -> (String, String, usize, bool, bool, String) {
    (
        app.tab.clone(),
        app.focused.clone(),
        app.views.len(),
        app.find.is_some(),
        app.panels.right_shown(),
        app.last_layout["model"].to_string(),
    )
}

fn screen_text(app: &App) -> String {
    let view = app.views.iter().find(|v| v.pane == app.focused);
    view.and_then(|v| app.rt.screen(&v.session))
        .map_or_else(String::new, |(screen, _)| {
            screen
                .rows
                .iter()
                .flat_map(|row| row.iter().map(|cell| cell.text.clone()))
                .collect::<String>()
                .trim()
                .to_owned()
        })
}

fn load(app: &mut App, from: usize, to: usize) -> TextEdit {
    let composer = app.panels.review.composer.as_mut().expect("the box");
    composer.editor = TextEdit::new(TEXT, true, 2000);
    composer.editor.point(from, false, false);
    composer.editor.point(to, false, true);
    composer.editor.clone()
}

#[test]
fn every_editing_command_edits_the_box_and_nothing_else() {
    for view in [false, true] {
        let mut app = app_with(view);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (before, screen) = (outside(&app), screen_text(&app));
        let mut commands = 0;
        for key in every_key() {
            for mods in every_mods() {
                if matches!(
                    key,
                    WinitKey::Named(NamedKey::Enter | NamedKey::Escape | NamedKey::Tab)
                ) {
                    continue;
                }
                // Quitting is the window's on macOS, whatever has the keys.
                if cfg!(target_os = "macos") && mods.super_key() && key == letter("q") {
                    continue;
                }
                // Previous and next tab outside macOS, box or no box.
                if !cfg!(target_os = "macos")
                    && mods.control_key()
                    && matches!(key, WinitKey::Named(NamedKey::PageUp | NamedKey::PageDown))
                {
                    assert_eq!(
                        composer_takes(false, mods, &key, None, None, true),
                        Take::Pass
                    );
                    continue;
                }
                let Some(command) = edit_command(&key, mods, true, Platform::current()) else {
                    continue;
                };
                commands += 1;
                for (from, to) in [(22, 22), (19, 26)] {
                    let mut want = load(&mut app, from, to);
                    let layout = app.composer_layout().expect("on screen");
                    let selected = want.selected_text().map(str::to_owned);
                    RealClipboard.set_text("untouched").expect("fake");
                    app.fake_clipboard = Some("PASTED".into());
                    match command {
                        EditCommand::Paste => {
                            want.insert("PASTED");
                        }
                        EditCommand::Cut if selected.is_some() => {
                            want.apply_in(command, &layout);
                        }
                        EditCommand::Cut | EditCommand::Copy => {}
                        _ => {
                            want.apply_in(command, &layout);
                        }
                    }
                    send(&mut app, key.clone(), mods, None, false);
                    let got = &app
                        .panels
                        .review
                        .composer
                        .as_ref()
                        .expect("still up")
                        .editor;
                    let what = format!("{key:?} {mods:?} view={view} {command:?}");
                    assert_eq!(got.text(), want.text(), "{what}");
                    assert_eq!(
                        (got.caret(), got.anchor()),
                        (want.caret(), want.anchor()),
                        "{what}"
                    );
                    if matches!(command, EditCommand::Copy | EditCommand::Cut)
                        && let Some(selected) = selected
                    {
                        assert_eq!(RealClipboard::peek(), Some(selected), "{what}");
                    }
                    assert_eq!(outside(&app), before, "{what}");
                    assert!(app.overlay == Overlay::None || app.overlay == Overlay::ReviewView);
                }
            }
        }
        assert!(commands > 40, "{commands}");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(screen_text(&app), screen, "a key reached the terminal");
    }
}

#[test]
fn every_other_key_stays_in_the_box_but_for_the_few_window_commands() {
    for view in [false, true] {
        let mut app = app_with(view);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (before, screen) = (outside(&app), screen_text(&app));
        for key in every_key() {
            for mods in every_mods() {
                let base = match &key {
                    WinitKey::Character(c) => c.chars().next().map(Key::Char),
                    other => crate::app::commands::base_key(other),
                };
                let quit = cfg!(target_os = "macos") && mods.super_key() && key == letter("q");
                load(&mut app, 3, 3);
                if let Some(c) = app.panels.review.composer.as_mut() {
                    c.control = Control::Text;
                    c.open = true;
                    c.focused = true;
                }
                let take = composer_takes(cfg!(target_os = "macos"), mods, &key, base, None, true);
                // Submit would call Core; the box's own tests cover it.
                if quit || matches!(take, Take::Pass | Take::Submit) {
                    continue;
                }
                send(&mut app, key.clone(), mods, None, false);
                assert_eq!(outside(&app), before, "{key:?} {mods:?} view={view}");
                if app.panels.review.composer.is_none() {
                    open(&mut app);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(screen_text(&app), screen, "a key reached the terminal");
    }
}

/// The macOS table, decided here: every window chord that is also an editing chord is the
/// box's, and every Mac editing key is taken as that edit.
#[test]
fn on_macos_the_box_wins_every_chord_it_shares_with_the_window() {
    let mut shared = Vec::new();
    for key in every_key() {
        for mods in every_mods() {
            let Some(command) = edit_command(&key, mods, true, Platform::Mac) else {
                continue;
            };
            let base = match &key {
                WinitKey::Character(c) => c.chars().next().map(Key::Char),
                other => crate::app::commands::base_key(other),
            };
            if matches!(
                key,
                WinitKey::Named(NamedKey::Enter | NamedKey::Escape | NamedKey::Tab)
            ) {
                continue;
            }
            assert_eq!(
                composer_takes(true, mods, &key, base, None, true),
                Take::Edit(command),
                "{key:?} {mods:?}"
            );
            let window =
                base.and_then(|b| keys::command(true, crate::app::commands::mods_of(mods), b));
            if let Some(window) = window {
                shared.push(format!("{window:?}"));
            }
        }
    }
    for name in [
        "ScrollLines(-1)",
        "ScrollLines(1)",
        "ScrollTop",
        "ScrollBottom",
    ] {
        assert!(shared.iter().any(|s| s == name), "{name}: {shared:?}");
    }
    assert!(matches!(
        composer_takes(
            true,
            ModifiersState::SUPER,
            &named(NamedKey::Enter),
            None,
            None,
            true
        ),
        Take::Submit
    ));
}

#[test]
fn typing_keys_repeat_menu_paste_copy_and_the_input_method_stay_in_the_box() {
    for view in [false, true] {
        let mut app = app_with(view);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let screen = screen_text(&app);
        for (c, repeat) in [("h", false), ("i", false), ("i", true)] {
            send(
                &mut app,
                letter(c),
                ModifiersState::empty(),
                Some(c),
                repeat,
            );
        }
        send(
            &mut app,
            named(NamedKey::Enter),
            ModifiersState::empty(),
            None,
            false,
        );
        app.fake_clipboard = Some("from the menu".into());
        app.handle_paste();
        app.ime_commit(" 変換".into());
        let text = app
            .panels
            .review
            .composer
            .as_ref()
            .unwrap()
            .editor
            .text()
            .to_owned();
        assert_eq!(text, "hii\nfrom the menu 変換", "view={view}");
        send(
            &mut app,
            named(NamedKey::ArrowLeft),
            ModifiersState::SHIFT,
            None,
            false,
        );
        app.copy_selection(&mut RealClipboard);
        assert_eq!(RealClipboard::peek().as_deref(), Some("換"));
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(screen_text(&app), screen);
    }
}

#[test]
fn the_pointer_places_the_caret_and_a_press_elsewhere_keeps_the_draft() {
    for view in [false, true] {
        let mut app = app_with(view);
        for c in ["h", "e", "l", "l", "o"] {
            send(&mut app, letter(c), ModifiersState::empty(), Some(c), false);
        }
        let parts = app.composer_parts().expect("the box");
        let at = [parts.text[0] + 0.5, parts.text[1] + 9.0];
        app.pointer = (f64::from(at[0] * app.scale), f64::from(at[1] * app.scale));
        // With the link modifier held too: the caret, never a link.
        app.press_with_modifier();
        app.left_release();
        let caret = |app: &App| app.panels.review.composer.as_ref().unwrap().editor.caret();
        assert_eq!(caret(&app), 0);
        // A drag selects.
        app.left_press();
        app.cursor_moved(winit::dpi::PhysicalPosition::new(
            f64::from((at[0] + 300.0) * app.scale),
            f64::from(at[1] * app.scale),
        ));
        app.left_release();
        let selected = app
            .panels
            .review
            .composer
            .as_ref()
            .unwrap()
            .editor
            .selected_text();
        assert_eq!(selected, Some("hello"));
        // Elsewhere: the keys leave the box, the text stays.
        app.pointer = (f64::from(400.0 * app.scale), f64::from(600.0 * app.scale));
        app.left_press();
        app.left_release();
        assert!(!app.composer_focused(), "view={view}");
        // The control for the other tests: without the box, a key does reach the terminal.
        if !view {
            send(
                &mut app,
                letter("z"),
                ModifiersState::empty(),
                Some("z"),
                false,
            );
            let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !screen_text(&app).contains('z') {
                assert!(std::time::Instant::now() < end, "no echo");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        assert_eq!(
            app.panels.review.composer.as_ref().unwrap().editor.text(),
            "hello"
        );
    }
}

#[test]
fn escape_keeps_a_draft_another_place_brings_it_back_and_cancel_drops_it() {
    let mut app = app_with(false);
    app.composer_text("keep me");
    send(
        &mut app,
        named(NamedKey::Escape),
        ModifiersState::empty(),
        None,
        false,
    );
    assert!(app.composer_parts().is_none(), "closed");
    assert!(app.panels.review.composer.is_some(), "kept");
    // Another line asked for: the draft comes back first.
    let (lines, nos) = app.panels.review_rows();
    let other = crate::app::panels::review_target(&lines, &nos, 4, 4).expect("a line");
    app.open_comment_form(other);
    let c = app.panels.review.composer.as_ref().unwrap();
    assert_eq!(
        (c.editor.text(), c.title().as_str()),
        ("keep me", "Comment on line 2")
    );
    assert!(c.open);
    // Another checkout and back, after going there on purpose.
    app.release_review_keys();
    app.review_reading("/elsewhere", &json!({"tree":"ee".repeat(20)}));
    assert!(app.panels.review.composer.is_none());
    app.review_reading(REPO, &json!({"tree":"ab".repeat(20)}));
    assert_eq!(
        app.panels.review.composer.as_ref().unwrap().editor.text(),
        "keep me"
    );
    open(&mut app);
    for _ in 0..2 {
        send(
            &mut app,
            named(NamedKey::Tab),
            ModifiersState::empty(),
            None,
            false,
        );
    }
    send(
        &mut app,
        named(NamedKey::Tab),
        ModifiersState::SHIFT,
        None,
        false,
    );
    assert_eq!(
        app.panels.review.composer.as_ref().unwrap().control,
        Control::Cancel
    );
    send(
        &mut app,
        named(NamedKey::Enter),
        ModifiersState::empty(),
        None,
        false,
    );
    assert!(app.panels.review.composer.is_none());
}

#[test]
fn an_empty_box_is_not_sent_and_the_row_grows_with_the_text() {
    let mut app = app_with(false);
    app.composer_submit();
    let c = app.panels.review.composer.as_ref().unwrap();
    assert_eq!(c.error.as_deref(), Some("Write a comment first"));
    let height = |app: &App| {
        let layout = panel_layout(app.geometry().right_panel.unwrap(), &app.panels);
        let (_, rows, strip) = app.panels.panel_rows(&layout);
        let at = rows
            .iter()
            .position(|r| *r == review_model::Row::Compose)
            .expect("the box's row");
        strip.height(at)
    };
    let small = height(&app);
    app.composer_text(&"line\n".repeat(6));
    assert!(height(&app) > small);
}

#[test]
fn the_sheet_has_the_keys_and_the_pointer_while_it_is_up() {
    for view in [false, true] {
        let mut app = app_with(view);
        app.composer_text("a comment");
        app.panels.review.comments = crate::app::panels::parse_comments(&json!({"comments":[
            {"id":7,"file":"a.rs","line":2,"text":"t","state":"current"}]}));
        app.open_send_sheet(&json!([{"agent":"fixer","run_id":"r1","cwd":REPO}]));
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (before, screen) = (outside(&app), screen_text(&app));
        let primary = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        };
        app.fake_clipboard = Some("pasted".into());
        // A screen reader meets every control of the sheet.
        let names: Vec<String> = if view {
            app.review_view_accessible()
                .rows
                .into_iter()
                .map(|r| r.1)
                .collect()
        } else {
            crate::app::panels::accessible_review(&app.panels)
                .into_iter()
                .flat_map(|p| p.rows.into_iter().map(|r| r.1))
                .collect()
        };
        for want in ["Send 1 comment. To: fixer", "Cancel", "Send"] {
            assert!(names.iter().any(|n| n == want), "{want}: {names:?}");
        }
        send(&mut app, letter("v"), primary, None, false);
        send(&mut app, letter("a"), primary, None, false);
        send(
            &mut app,
            letter("o"),
            ModifiersState::empty(),
            Some("o"),
            false,
        );
        let message = |app: &App| {
            app.panels
                .review
                .sheet
                .as_ref()
                .expect("the sheet")
                .message
                .text()
                .to_owned()
        };
        assert_eq!(message(&app), "o", "view={view}");
        assert_eq!(outside(&app), before);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(screen_text(&app), screen);
        send(
            &mut app,
            named(NamedKey::Escape),
            ModifiersState::empty(),
            None,
            false,
        );
        assert!(app.panels.review.sheet.is_none());
        assert_eq!(app.overlay == Overlay::ReviewView, view);
        // A press outside closes it and does nothing else.
        app.open_send_sheet(&json!([]));
        app.pointer = (2.0, 2.0);
        app.left_press();
        app.left_release();
        assert!(app.panels.review.sheet.is_none());
        assert_eq!(outside(&app), before);
    }
}

#[test]
fn a_held_key_types_breaks_undoes_and_deletes_in_the_box_and_submits_nothing() {
    let primary = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    let none = ModifiersState::empty();
    for view in [false, true] {
        let mut app = app_with(view);
        let held = |app: &mut App, key: WinitKey, mods, text: Option<&str>| {
            send(app, key, mods, text, true);
        };
        let text = |app: &App| boxed(app).editor.text().to_owned();
        held(&mut app, letter("a"), none, Some("a"));
        held(&mut app, named(NamedKey::Space), none, Some(" "));
        held(&mut app, letter("b"), none, Some("b"));
        held(&mut app, named(NamedKey::Enter), none, None);
        held(&mut app, named(NamedKey::Enter), none, None);
        assert_eq!(text(&app), "a b\n\n", "view={view}");
        held(&mut app, named(NamedKey::Backspace), none, None);
        assert_eq!(text(&app), "a b\n");
        held(&mut app, letter("z"), primary, None);
        assert_eq!(text(&app), "a b\n\n");
        held(&mut app, letter("z"), primary | ModifiersState::SHIFT, None);
        assert_eq!(text(&app), "a b\n");
        held(&mut app, named(NamedKey::ArrowLeft), none, None);
        assert_eq!(boxed(&app).editor.caret(), 3);
        // Submit and the buttons take one press at a time.
        held(&mut app, named(NamedKey::Enter), primary, None);
        assert!(!boxed(&app).busy && boxed(&app).error.is_none());
        send(&mut app, named(NamedKey::Tab), none, None, false);
        for key in [NamedKey::Enter, NamedKey::Space] {
            held(&mut app, named(key), none, None);
        }
        assert_eq!(text(&app), "a b\n", "Cancel was not pressed again");
    }
}

#[test]
fn a_held_key_edits_the_sheets_message_and_sends_nothing() {
    let none = ModifiersState::empty();
    let mut app = app_with(false);
    app.composer_text("a comment");
    app.panels.review.comments = crate::app::panels::parse_comments(&json!({"comments":[
        {"id":7,"file":"a.rs","line":2,"text":"t","state":"current"}]}));
    app.open_send_sheet(&json!([{"agent":"fixer","run_id":"r1","cwd":REPO}]));
    send(&mut app, letter("a"), none, Some("a"), true);
    send(&mut app, named(NamedKey::Enter), none, None, true);
    send(&mut app, named(NamedKey::Space), none, Some(" "), true);
    let message = |app: &App| {
        app.panels
            .review
            .sheet
            .as_ref()
            .map(|s| s.message.text().to_owned())
    };
    assert_eq!(message(&app).as_deref(), Some("a\n "));
    // Tab to Cancel: held Return does not press it.
    send(&mut app, named(NamedKey::Tab), none, None, false);
    send(&mut app, named(NamedKey::Enter), none, None, true);
    assert!(app.panels.review.sheet.is_some());
}

#[test]
fn alt_types_nothing_on_linux_and_option_and_altgr_still_do() {
    let take = |mac, mods, c: &str| composer_takes(mac, mods, &letter(c), None, Some(c), true);
    let alt = ModifiersState::ALT;
    let none = ModifiersState::empty();
    assert_eq!(take(false, alt, "x"), Take::Swallow);
    assert_eq!(take(false, alt | ModifiersState::SHIFT, "X"), Take::Swallow);
    let space = named(NamedKey::Space);
    assert_eq!(
        composer_takes(false, alt, &space, None, Some(" "), true),
        Take::Swallow
    );
    // Option makes characters; AltGr comes without Alt on Linux, or as Control with Alt.
    assert_eq!(take(true, alt, "å"), Take::Type("å".into()));
    assert_eq!(take(false, none, "@"), Take::Type("@".into()));
    assert_eq!(
        take(false, alt | ModifiersState::CONTROL, "@"),
        Take::Type("@".into())
    );
}

fn inside(area: [f64; 4], rect: [f32; 4], scale: f32) -> bool {
    let [x, y, w, h] = rect.map(|v| f64::from(v * scale));
    area[0] >= x - 0.5
        && area[1] >= y - 0.5
        && area[0] + area[2] <= x + w + 1.5
        && area[1] + area[3] <= y + h + 0.5
}

const CURSOR: [f64; 4] = [1.0, 2.0, 3.0, 4.0];

#[test]
fn the_input_methods_candidates_sit_at_the_boxs_caret_and_after_its_unfinished_text() {
    for view in [false, true] {
        let mut app = app_with(view);
        app.scale = 2.0;
        app.composer_text("ab");
        let text = app.composer_parts().expect("on screen").text;
        let area = app.ime_area(Some(CURSOR)).expect("somewhere");
        assert!(
            inside(area, text, app.scale),
            "view={view} {area:?} {text:?}"
        );
        app.panels.review.preedit = "にほん".into();
        let composing = app.ime_area(Some(CURSOR)).expect("somewhere");
        assert!(composing[0] > area[0], "{composing:?} {area:?}");
        let composer = app.panels.review.composer.as_mut().unwrap();
        composer
            .editor
            .apply(crate::app::text_edit::EditCommand::Extend(
                crate::app::text_edit::Motion::CharLeft,
            ));
        assert_eq!(
            composer.shown("にほん"),
            ("aにほん".into(), "aにほん".len())
        );
        app.panels.review.preedit.clear();
        app.composer_text("\n\n");
        assert!(app.ime_area(None).expect("also with no cursor")[1] > area[1]);
        // The keys go back to the terminal.
        app.composer_close();
        assert_eq!(app.ime_area(Some(CURSOR)), Some(CURSOR), "view={view}");
    }
}

#[test]
fn the_input_methods_candidates_sit_at_the_sheets_caret() {
    for view in [false, true] {
        let mut app = app_with(view);
        app.composer_text("a comment");
        app.panels.review.comments = crate::app::panels::parse_comments(&json!({"comments":[
            {"id":7,"file":"a.rs","line":2,"text":"t","state":"current"}]}));
        app.open_send_sheet(&json!([{"agent":"fixer","run_id":"r1","cwd":REPO}]));
        app.ime_commit("hello".into());
        let text = app.sheet_parts().expect("up").text;
        let area = app.ime_area(Some(CURSOR)).expect("somewhere");
        assert!(
            inside(area, text, app.scale),
            "view={view} {area:?} {text:?}"
        );
        assert!(area[0] > f64::from(text[0]), "after the text");
        let sheet = app.panels.review.sheet.as_mut().unwrap();
        sheet
            .message
            .apply(crate::app::text_edit::EditCommand::Extend(
                crate::app::text_edit::Motion::CharLeft,
            ));
        assert_eq!(sheet.shown("は"), ("hellは".into(), "hellは".len()));
    }
}

/// The node a screen reader is on, with its text runs' words.
fn focused_node(app: &App) -> (accesskit::Node, String) {
    let tree = app.accessible_tree(&mut Default::default(), &[], &app.geometry());
    let node = |id| tree.nodes.iter().find(|(at, _)| *at == id).map(|n| &n.1);
    let focus = node(tree.focus).expect("the focused node").clone();
    let runs = focus
        .children()
        .iter()
        .filter_map(|id| node(*id)?.value())
        .collect::<String>();
    (focus, runs)
}

#[test]
fn a_screen_reader_is_in_the_box_and_the_sheets_message_with_their_caret() {
    for view in [false, true] {
        let mut app = app_with(view);
        app.composer_text("first\nsecond");
        send(
            &mut app,
            named(NamedKey::ArrowLeft),
            ModifiersState::SHIFT,
            None,
            false,
        );
        let (node, runs) = focused_node(&app);
        assert_eq!(
            node.role(),
            accesskit::Role::MultilineTextInput,
            "view={view}"
        );
        assert_eq!(node.value(), Some("first\nsecond"));
        assert_eq!(node.label(), Some("Comment on line 2"));
        assert_eq!(runs, "first\nsecond");
        let selection = node.text_selection().expect("a selection");
        assert_eq!(selection.anchor.character_index, 6);
        assert_eq!(selection.focus.character_index, 5);
        // On a button the keys, and the reader, have left the text.
        send(
            &mut app,
            named(NamedKey::Tab),
            ModifiersState::empty(),
            None,
            false,
        );
        assert_ne!(
            focused_node(&app).0.role(),
            accesskit::Role::MultilineTextInput
        );
        app.panels.review.comments = crate::app::panels::parse_comments(&json!({"comments":[
            {"id":7,"file":"a.rs","line":2,"text":"t","state":"current"}]}));
        app.open_send_sheet(&json!([{"agent":"fixer","run_id":"r1","cwd":REPO}]));
        app.ime_commit("please".into());
        let (node, runs) = focused_node(&app);
        assert_eq!(
            node.role(),
            accesskit::Role::MultilineTextInput,
            "view={view}"
        );
        assert_eq!(node.label(), Some("Message (optional)"));
        assert_eq!(runs, "please");
        assert_eq!(
            node.text_selection()
                .expect("a caret")
                .focus
                .character_index,
            6
        );
    }
}

#[test]
fn the_wheel_scrolls_a_long_comment_and_the_view_stays_until_the_caret_moves() {
    use winit::event::MouseScrollDelta::LineDelta;
    for view in [false, true] {
        let mut app = app_with(view);
        app.composer_text(&"line\n".repeat(20));
        let first = |app: &App| {
            let parts = app.composer_parts().expect("on screen");
            boxed(app).layout(parts.text[2], "").1
        };
        let bottom = first(&app);
        assert!(bottom > 3, "it overflows: {bottom}");
        let parts = app.composer_parts().expect("on screen");
        app.cursor_moved(winit::dpi::PhysicalPosition::new(
            f64::from((parts.text[0] + 10.0) * app.scale),
            f64::from((parts.text[1] + 10.0) * app.scale),
        ));
        let diff = |app: &App| (app.panels.diff_first, app.panels.review.view.first);
        let still = diff(&app);
        let caret = boxed(&app).editor.caret();
        app.wheel(LineDelta(0.0, 3.0));
        assert_eq!(first(&app), bottom - 3, "view={view}");
        assert_eq!(first(&app), bottom - 3, "drawing again keeps it");
        assert_eq!((boxed(&app).editor.caret(), diff(&app)), (caret, still));
        // The caret moves: it is shown again.
        send(
            &mut app,
            named(NamedKey::ArrowLeft),
            ModifiersState::empty(),
            None,
            false,
        );
        // Only as far as its line, the last but one, needs.
        assert_eq!(first(&app), bottom - 1, "view={view}");
        // Past an end the box takes nothing, so the diff may scroll.
        app.wheel(LineDelta(0.0, -1.0));
        assert_eq!(first(&app), bottom);
        assert!(!app.composer_wheel(LineDelta(0.0, -1.0)));
        app.wheel(LineDelta(0.0, 1000.0));
        assert_eq!(first(&app), 0);
        assert!(!app.composer_wheel(LineDelta(0.0, 1.0)));
    }
}
