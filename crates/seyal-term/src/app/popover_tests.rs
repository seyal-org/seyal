//! Popover drawing and hit-testing: real windows and overlays in, drawn text and hit rects out.

use super::*;
use crate::app::Toolbar;
use crate::app::ui_tests::app_with_real_tabs;
use serde_json::json;
use seyal_core::runtime::Runtime;
use winit::event::MouseScrollDelta;

fn drawn(app: &App, width: f32, height: f32) -> Vec<String> {
    let mut scene = UiScene::default();
    draw_overlay(app, &mut scene, width, height);
    scene.texts().iter().map(|t| t.text.clone()).collect()
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|t| t == wanted)
}

/// A key hint as the palette draws it on this platform ("\u{2318}D" on macOS, "Super+D" elsewhere
/// is whatever the one formatter produces), so the expectations hold on every platform.
fn chord(labels: &[&str]) -> String {
    let labels: Vec<String> = labels.iter().map(|l| (*l).to_owned()).collect();
    crate::app::kit::join_labels(&labels, crate::app::kit::MAC)
}

/// The quick-slot hint on a tab row, as the one chord formatter draws it on this platform.
fn slot_hint(n: u8) -> String {
    crate::app::kit::format_chord(&format!("cmd+{n}"), crate::app::kit::MAC)
}

fn bare_app() -> App {
    App::with_runtime(None, Runtime::new())
}

fn actions(names: &[&str]) -> Vec<Value> {
    names
        .iter()
        .map(|n| {
            json!({"name":n,"title":format!("Title {n}"),"description":format!("does {n}"),
                "section":"Panes","available":true,"chips":[]})
        })
        .collect()
}

#[test]
fn nothing_is_drawn_without_an_overlay_or_a_window() {
    let mut app = bare_app();
    assert!(drawn(&app, 900.0, 600.0).is_empty());
    app.overlay = Overlay::Find;
    assert!(drawn(&app, 900.0, 600.0).is_empty());
    app.overlay = Overlay::Palette;
    assert!(drawn(&app, 0.0, 600.0).is_empty());
    assert!(drawn(&app, 900.0, 0.0).is_empty());
}

/// The footer names the favorite key from the live `palette.favorite_key` while the selected row
/// can be a favorite, and says unfavorite on a row that already is one (#145).
#[test]
fn the_palette_footer_shows_the_favorite_key_from_the_setting() {
    let mut app = bare_app();
    app.overlay = Overlay::Palette;
    app.filtered = actions(&["pane.split", "tab.create"]);
    app.palette_favorite_key = "ctrl+shift+f".into();
    let cap = crate::app::kit::format_chord("ctrl+shift+f", crate::app::kit::MAC);
    app.selected = 0;
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, &cap) && has(&texts, "favorite"), "{texts:?}");
    app.palette_favorites = vec!["pane.split".into()];
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, "unfavorite"), "{texts:?}");
    // A row only the window runs cannot be a favorite: no hint.
    app.filtered = vec![crate::app::palette_rows::settings_row()];
    let texts = drawn(&app, 900.0, 600.0);
    assert!(!texts.iter().any(|t| t.contains("favorite")), "{texts:?}");
}

#[test]
fn the_palette_lists_titles_descriptions_chips_and_the_footer() {
    let mut app = bare_app();
    app.overlay = Overlay::Palette;
    app.filtered = actions(&["pane.split", "tab.create"]);
    app.filtered[0]["chips"] = json!(["\u{2318}", "D"]);
    app.filtered[1]["available"] = json!(false);
    app.filtered[1]["reason"] = json!("There is only one tab");
    let texts = drawn(&app, 900.0, 600.0);
    for wanted in [
        "Panes",
        "Title pane.split",
        "does pane.split",
        &chord(&["\u{2318}", "D"]),
        "Title tab.create",
        "Unavailable: There is only one tab.",
        "Every action is a typed Core action",
        "open",
        "move",
    ] {
        assert!(has(&texts, wanted), "{wanted} missing from {texts:?}");
    }
    assert!(
        !has(&texts, "does tab.create"),
        "an unavailable row shows its reason instead"
    );
    assert!(!has(&texts, "pane.split"), "no raw id is the primary text");
    for gone in ["tab", "Advanced", "Close"] {
        assert!(
            !has(&texts, gone),
            "no key hint for Tab or Esc ({gone}): {texts:?}"
        );
    }
    // With nothing to select or run, no hint for keys that would do nothing.
    app.filtered.clear();
    let texts = drawn(&app, 900.0, 600.0);
    assert!(!has(&texts, "open") && !has(&texts, "move"), "{texts:?}");
    assert!(has(&texts, "Every action is a typed Core action"));
}

#[test]
fn an_empty_palette_says_nothing_matches_and_offers_advanced() {
    let mut app = bare_app();
    app.overlay = Overlay::Palette;
    app.query = "zzz".into();
    let texts = drawn(&app, 900.0, 600.0);
    assert!(
        has(&texts, "No commands match \u{201c}zzz\u{201d}"),
        "{texts:?}"
    );
    assert!(has(&texts, "Include advanced commands"));
    app.palette_advanced = true;
    assert!(!has(
        &drawn(&app, 900.0, 600.0),
        "Include advanced commands"
    ));
}

#[test]
fn a_long_palette_scrolls_so_the_selected_row_stays_visible() {
    let mut app = bare_app();
    app.overlay = Overlay::Palette;
    let names: Vec<String> = (0..40).map(|i| format!("action.n{i:02}")).collect();
    app.filtered = actions(&names.iter().map(String::as_str).collect::<Vec<_>>());
    app.selected = 0;
    let top = drawn(&app, 900.0, 600.0);
    assert!(has(&top, "Title action.n00"));
    assert!(!has(&top, "Title action.n39"));
    app.selected = 39;
    let bottom = drawn(&app, 900.0, 600.0);
    assert!(has(&bottom, "Title action.n39"));
    assert!(!has(&bottom, "Title action.n00"));
    // A short window shows fewer rows than a tall one.
    app.selected = 0;
    let short = drawn(&app, 900.0, 260.0)
        .iter()
        .filter(|t| t.starts_with("Title action.n"))
        .count();
    let tall = top
        .iter()
        .filter(|t| t.starts_with("Title action.n"))
        .count();
    assert!(
        short < tall,
        "{short} rows in a short window, {tall} in a tall one"
    );
}

#[test]
fn the_parameter_prompt_names_the_field_and_marks_optional_ones() {
    let mut app = bare_app();
    app.overlay = Overlay::Palette;
    app.pending_action = Some("pane.split".into());
    app.param_fields = vec![
        crate::app::ParamField {
            name: "dir".into(),
            optional: false,
            hint: None,
        },
        crate::app::ParamField {
            name: "cwd".into(),
            optional: true,
            hint: Some("path".into()),
        },
    ];
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, "pane.split"));
    assert!(has(&texts, "dir"));
    assert!(has(&texts, "↵  Accept"));
    app.param_index = 1;
    assert!(has(&drawn(&app, 900.0, 600.0), "cwd (optional) [path]"));
    app.param_fields.clear();
    assert!(has(&drawn(&app, 900.0, 600.0), "Parameters"));
}

#[test]
fn the_session_switcher_hits_cover_each_tab_and_the_new_tab_footer() {
    let (mut app, tabs) = app_with_real_tabs(3);
    assert!(session_switcher_hits(&app, 900.0, 600.0).is_empty());
    app.overlay = Overlay::Sessions;
    let hits = session_switcher_hits(&app, 900.0, 600.0);
    let targets: Vec<&SessionTarget> = hits.iter().map(|h| &h.target).collect();
    for tab in &tabs {
        assert!(targets.contains(&&SessionTarget::Session(tab.clone())));
    }
    assert!(targets.contains(&&SessionTarget::NewSession));
    assert_eq!(hits.len(), 4, "three tabs and the footer");
    // Rows are stacked in tab order and never overlap; the footer is below them.
    let rows: Vec<UiRect> = hits.iter().take(3).map(|h| h.rect).collect();
    assert!(rows.windows(2).all(|w| w[0][1] + w[0][3] <= w[1][1]));
    assert!(
        rows.iter().all(|r| (r[3] - 46.0).abs() < 0.01),
        "two-line rows"
    );
    assert!(hits[3].rect[1] >= rows[2][1] + rows[2][3]);
}

#[test]
fn the_session_switcher_filters_tabs_by_name_and_draws_them() {
    let (mut app, _) = app_with_real_tabs(3);
    app.overlay = Overlay::Sessions;
    let texts = drawn(&app, 900.0, 600.0);
    for want in ["t0", "t1", "t2", "New Tab", "Filter tabs\u{2026}"] {
        assert!(has(&texts, want), "{want} missing from {texts:?}");
    }
    assert!(has(&texts, &slot_hint(1)) && has(&texts, &slot_hint(3)));
    assert!(
        !has(&texts, "Switch Session"),
        "no heading: a dropdown, not a dialog"
    );
    app.query = "T1".into();
    assert_eq!(filtered_session_tabs(&app).len(), 1);
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, "t1") && !has(&texts, "t0"));
    assert_eq!(session_switcher_hits(&app, 900.0, 600.0).len(), 2);
    app.query = "nothing-like-it".into();
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, "No matching tabs"), "{texts:?}");
}

#[test]
fn the_session_switcher_marks_the_active_tab_with_a_check_stroke() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.overlay = Overlay::Sessions;
    app.tab = tabs[1].clone();
    // The check is a drawn mark now, not the text glyph.
    assert!(!has(&drawn(&app, 900.0, 600.0), "\u{2713}"));
    let strokes = |app: &App| {
        let mut scene = UiScene::default();
        draw_overlay(app, &mut scene, 900.0, 600.0);
        scene.shapes().len()
    };
    let with = strokes(&app);
    app.tab = "elsewhere".into();
    assert_eq!(strokes(&app) + 2, with, "two strokes make the check");
}

fn overflow_scene(app: &App, width: f32, height: f32) -> UiScene {
    let mut scene = UiScene::default();
    draw_overlay(app, &mut scene, width, height);
    scene
}

#[test]
fn the_overflow_dropdown_hangs_under_its_button_with_no_scrim() {
    let mut app = crate::app::ui_tests::app_with_tabs(20);
    app.overlay = Overlay::Sessions;
    let width = 1180.0;
    let button = Toolbar::new(&app, width)
        .sessions_button()
        .expect("the \u{22ef} button");
    let layout = overflow::layout(&app, width, 740.0);
    let panel = layout.panel;
    assert!(
        (panel[1] - (button[1] + button[3] - 0.0)).abs() <= 8.0,
        "6 pt under the button"
    );
    assert!(panel[1] >= button[1] + button[3]);
    assert!(
        panel[0] + panel[2] >= button[0] + button[2] - 0.01 && panel[0] <= button[0],
        "right-aligned with the button: {panel:?} {button:?}"
    );
    assert_eq!(panel[2], 340.0);
    let scene = overflow_scene(&app, width, 740.0);
    assert!(
        scene
            .shapes()
            .iter()
            .all(|s| !(s.rect[2] >= width && s.rect[3] >= 740.0)),
        "no scrim over the window"
    );
}

#[test]
fn the_overflow_list_shows_eight_rows_with_a_thumb_and_the_wheel_moves_one_row() {
    let mut app = crate::app::ui_tests::app_with_tabs(20);
    app.snapshot_mode = true;
    app.viewport_size = (1180, 740);
    app.overlay = Overlay::Sessions;
    let before = overflow::layout(&app, 1180.0, 740.0);
    assert_eq!(before.rows.len(), 8);
    assert_eq!(before.tabs.len(), 20);
    let scene = overflow_scene(&app, 1180.0, 740.0);
    let thumb = scene
        .shapes()
        .iter()
        .filter(|s| s.rect[2] == 3.0 && s.rect[3] >= 24.0)
        .count();
    assert_eq!(thumb, 1, "one scroll thumb");
    // The pointer must be over the dropdown for the wheel to move the list.
    let at = before.rows[2].1;
    app.pointer = (
        f64::from((at[0] + 20.0) * app.scale),
        f64::from((at[1] + 20.0) * app.scale),
    );
    assert!(app.scroll_overflow(MouseScrollDelta::LineDelta(0.0, -1.0)));
    let after = overflow::layout(&app, 1180.0, 740.0);
    assert_eq!(after.first, before.first + 1, "one whole row");
    assert!(app.selected >= after.first && app.selected < after.first + 8);
}

#[test]
fn overflow_rows_carry_the_path_and_the_program() {
    let (mut app, _) = app_with_real_tabs(2);
    app.overlay = Overlay::Sessions;
    let texts = drawn(&app, 900.0, 600.0);
    let tabs = crate::app::tab_jump::tabs(&app, false);
    assert_eq!(tabs.len(), 2);
    for tab in &tabs {
        let detail = tab.detail();
        assert!(!detail.is_empty(), "a real tab has a folder");
        assert!(has(&texts, &detail), "{detail} missing from {texts:?}");
    }
}

#[test]
fn hovering_a_row_moves_the_selection_in_the_overflow_dropdown() {
    let mut app = crate::app::ui_tests::app_with_tabs(5);
    app.snapshot_mode = true;
    app.viewport_size = (1180, 740);
    app.overlay = Overlay::Sessions;
    app.selected = 0;
    let rows = overflow::layout(&app, 1180.0, 740.0).rows;
    let target = rows[3].1;
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from((target[0] + 30.0) * app.scale),
        f64::from((target[1] + 10.0) * app.scale),
    ));
    assert_eq!(app.selected, 3);
}

#[test]
fn the_attention_popover_shows_each_kind_of_request() {
    let mut app = bare_app();
    app.overlay = Overlay::Attention;
    assert!(has(&drawn(&app, 900.0, 600.0), "No pending requests"));

    app.pending_requests = vec![json!({"id":"r1","kind":"pick","title":"Choose one",
        "detail":"which branch","options":["m","d"],
        "items":[{"id":"m","label":"main"},{"id":"d","label":"dev"}]})];
    app.selected = 1;
    let texts = drawn(&app, 900.0, 600.0);
    for want in [
        "Choose one",
        "Choose one",
        "which branch",
        "main",
        "dev",
        "Not now",
        "Choose",
    ] {
        assert!(has(&texts, want), "{want} missing from {texts:?}");
    }
    assert!(!has(&texts, "m"), "ids are not shown");

    app.pending_requests = vec![json!({"id":"r2","kind":"prompt","title":"Name it","detail":"d"})];
    app.attention_query = "typed-answer".into();
    assert!(has(&drawn(&app, 900.0, 600.0), "typed-answer"));

    let review = json!({"version":1,"action":"pane.close","asked_by":{"kind":"pane","pane":"p1","label":"builder"},
        "targets":[{"kind":"pane","id":"p1","label":"api"}],"params":"{}","approve_via":null,
        "risk":"high","effect":"destroy","summary":"Close a pane","consequence":"Closes or deletes something.","flags":[]});
    app.pending_requests = vec![json!({"id":"r3","kind":"approve","title":"Run tool",
        "detail":"first line\nsecond line","review":review})];
    let texts = drawn(&app, 900.0, 600.0);
    for want in [
        "Approval needed",
        "Close a pane?",
        "builder",
        "first line",
        "second line",
        "Don't allow",
        "Allow once",
        "Open pane",
        "High",
    ] {
        assert!(
            texts.iter().any(|t| t.contains(want)),
            "{want} missing from {texts:?}"
        );
    }
    // Drawing the request in full records it as shown, which starts the approval wait.
    assert_eq!(
        app.drawn_approval
            .borrow()
            .as_ref()
            .map(|(id, _)| id.as_str()),
        Some("r3")
    );
}

#[test]
fn an_approval_too_large_for_the_window_scrolls_and_waits_for_the_end() {
    let mut app = bare_app();
    app.overlay = Overlay::Attention;
    let detail = "x".repeat(20_000);
    let review = json!({"version":1,"action":"pane.close","asked_by":{"kind":"unknown"},"targets":[],
        "params":"{}","approve_via":null,"risk":"high","effect":"destroy","summary":"Close a pane",
        "consequence":"c","flags":[]});
    app.pending_requests =
        vec![json!({"id":"big","kind":"approve","title":"Big","detail":detail,"review":review})];
    let texts = drawn(&app, 900.0, 600.0);
    assert!(
        texts
            .iter()
            .any(|t| t.contains("Scroll or press Page Down"))
    );
    assert!(texts.iter().any(|t| t.starts_with("Don't allow")));
    // The Allow button is drawn but disabled until the end has been in view: not answerable.
    let request = app.pending_requests[0].clone();
    let (_, laid) = app.lay_out_card(&request, 900.0, 600.0);
    assert!(laid.reviewable && !laid.allow && laid.scroll_max > 0.0);
    // Scrolling to the end (as Page Down does) unlocks it.
    // As many steps as the card needs: its text width (so its height) depends on glyph metrics
    // that only GPU setup fills in, so a fixed count is order-dependent.
    for _ in 0..(laid.scroll_max / 200.0).ceil() as usize + 1 {
        app.scroll_card_in(200.0, 900.0, 600.0);
    }
    let (_, laid) = app.lay_out_card(&request, 900.0, 600.0);
    assert!(laid.at_end && laid.allow && app.card_seen_end);
    // A window too small for any of it refuses.
    let texts = drawn(&app, 900.0, 200.0);
    // The sentence wraps by the card's width, which depends on the glyph metrics.
    assert!(
        texts
            .join(" ")
            .contains("This request is too long to review in this window."),
        "{texts:?}"
    );
    assert!(!texts.iter().any(|t| t.starts_with("Allow")));
}

#[test]
fn the_confirm_card_shows_its_question_and_buttons() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.confirm_action("tab.close", "tab", &tabs[0]);
    assert!(app.overlay == Overlay::Confirm);
    let card = app.confirm.as_ref().expect("card").label.clone();
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, "Cancel"), "{texts:?}");
    assert!(has(&texts, &card));
    assert!(texts.iter().any(|t| t.contains("t0")));
}

/// The Keymap marks every row a conflict touches, not only the first, counts them in the footer
/// and names the first binding a file asked for that was not applied (#145).
#[test]
fn the_keymap_marks_every_conflict_and_names_bindings_that_were_not_applied() {
    let mut app = bare_app();
    app.overlay = Overlay::Keymap;
    app.key_bindings = vec![
        json!({"context":"global","chord":"ctrl+shift+w","action":"pane.close","title":"Close Pane","detail":"","default":true}),
        json!({"context":"copymode","chord":"ctrl+shift+w","action":"pane.zoom","title":"Zoom Pane","detail":"","default":false}),
        json!({"context":"global","chord":"ctrl+shift+k","action":"tab.close","title":"Close Tab","detail":"","default":true}),
        json!({"context":"search","chord":"ctrl+shift+k","action":"session.find","title":"Find","detail":"","default":false}),
        json!({"context":"global","chord":"ctrl+shift+t","action":"tab.create","title":"New Tab","detail":"","default":true}),
    ];
    app.key_conflicts = vec![
        json!({"chord":"ctrl+shift+w","context":"copymode","action":"pane.zoom","shadows_global":"pane.close"}),
        json!({"chord":"ctrl+shift+k","context":"search","action":"session.find","shadows_global":"tab.close"}),
    ];
    app.key_problems = vec![
        json!({"source":"keybindings","context":"global","chord":"ctrl+alt+j","message":"the action no longer exists"}),
        json!({"source":"config","line":4,"field":"keys.bogus","message":"no such command"}),
    ];
    let texts = drawn(&app, 900.0, 800.0);
    let marked = |what: &str| texts.iter().filter(|t| t.contains(what)).count();
    assert_eq!(marked("conflict: does something else in"), 2, "{texts:?}");
    assert_eq!(
        marked("conflict: replaces the global key in"),
        2,
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t == "custom \u{b7} conflict: replaces the global key in copymode"),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|t| t
            == "2 conflicts (marked) \u{b7} Not applied: Saved shortcut ctrl+alt+j: the action no longer exists (+1 more)"),
        "{texts:?}"
    );
    // Nothing to report: no footer note and no marks.
    app.key_conflicts.clear();
    app.key_problems.clear();
    let texts = drawn(&app, 900.0, 800.0);
    assert!(
        !texts
            .iter()
            .any(|t| t.contains("conflict") || t.contains("Not applied"))
    );
}

#[test]
fn the_legacy_lists_show_their_rows_and_empty_states() {
    let mut app = bare_app();
    app.overlay = Overlay::Keymap;
    assert!(has(&drawn(&app, 900.0, 600.0), "No key bindings"));
    app.key_bindings = vec![
        json!({"chord":"cmd+t","action":"tab.create","title":"New Tab","detail":"","default":true}),
        json!({"chord":"cmd+x","action":"pane.close","title":"Close Pane","detail":"","default":false}),
    ];
    let texts = drawn(&app, 900.0, 600.0);
    // Each binding is named as the palette names it, never by its action id.
    assert!(has(&texts, "New Tab") && !has(&texts, "tab.create"));
    assert!(has(&texts, "Close Pane") && has(&texts, "custom"));
    assert!(!texts.iter().any(|t| t.contains("conflict")), "{texts:?}");

    app.overlay = Overlay::Search;
    // Nothing typed is not "no match": the overlay waits for panes to list.
    assert!(!has(&drawn(&app, 900.0, 600.0), "No matching panes"));
    app.query = "zzz".into();
    assert!(has(&drawn(&app, 900.0, 600.0), "No matching panes"));
    app.query.clear();
    app.search_results = vec![
        json!({"kind":"pane","title":"build","pane":"p1","tab_name":"dev","workspace_name":"repo"}),
    ];
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, "Search Panes"));
    assert!(has(&texts, "build") && has(&texts, "dev \u{b7} repo"));

    app.overlay = Overlay::Hints;
    assert!(has(
        &drawn(&app, 900.0, 600.0),
        "No visible URLs, paths or hashes"
    ));
    app.hint_results = vec![json!({"kind":"url","text":"https://example.com"})];
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, "https://example.com") && has(&texts, "url"));
}

#[test]
fn rects_helpers_stay_inside_their_parent_and_never_go_negative() {
    assert_eq!(
        inset([0.0, 0.0, 10.0, 10.0], 2.0, 3.0),
        [2.0, 3.0, 6.0, 4.0]
    );
    assert_eq!(inset([0.0, 0.0, 4.0, 4.0], 5.0, 5.0), [5.0, 5.0, 0.0, 0.0]);
    assert_eq!(
        column([10.0, 0.0, 50.0, 8.0], 20.0, 100.0),
        [30.0, 0.0, 30.0, 8.0]
    );
    assert_eq!(column([10.0, 0.0, 50.0, 8.0], 60.0, 5.0)[2], 0.0);
    assert!(nonempty([0.0, 0.0, 1.0, 1.0]) && !nonempty([0.0, 0.0, 0.0, 1.0]));
    assert_eq!(row_capacity(100.0, 500.0, ROW, 9), 0);
    assert_eq!(row_capacity(10_000.0, 0.0, ROW, 9), 9);
    let panel = Panel::centered(100.0, 100.0, 640.0, 900.0);
    assert!(panel.rect[0] >= 0.0 && panel.rect[2] <= 100.0 && panel.rect[3] <= 100.0);
    assert_eq!(panel.band(500.0, 30.0)[3], 0.0);
}

#[test]
fn palette_rows_read_as_titles_while_the_action_name_stays_searchable() {
    use super::action_title;
    assert_eq!(action_title("pane.split"), "Pane \u{b7} Split");
    assert_eq!(
        action_title("session.send_text"),
        "Session \u{b7} Send text"
    );
    assert_eq!(action_title("tab.create"), "Tab \u{b7} Create");
    // Names that are already words are untouched, including presets and punctuation.
    assert_eq!(action_title("Sidebar: Panes"), "Sidebar: Panes");
    assert_eq!(action_title("Settings"), "Settings");
    assert_eq!(action_title(""), "");
}

#[test]
fn the_wheel_moves_an_approval_card_the_way_the_fingers_move() {
    use winit::dpi::PhysicalPosition;
    use winit::event::{MouseScrollDelta, TouchPhase};
    let mut app = bare_app();
    app.overlay = Overlay::Attention;
    app.viewport_size = (900, 600);
    app.setup_layout();
    let detail = "x".repeat(20_000);
    let review = json!({"version":1,"action":"pane.close","asked_by":{"kind":"unknown"},"targets":[],
        "params":"{}","approve_via":null,"risk":"high","effect":"destroy","summary":"Close a pane",
        "consequence":"c","flags":[]});
    app.pending_requests =
        vec![json!({"id":"big","kind":"approve","title":"Big","detail":detail,"review":review})];
    let request = app.pending_requests[0].clone();
    let [_, _, w, h] = app.geometry().viewport;
    let (_, laid) = app.lay_out_card(&request, w, h);
    assert!(laid.scroll_max > 100.0);
    app.pointer = (
        f64::from((laid.panel[0] + laid.panel[2] / 2.0) * app.scale),
        f64::from((laid.panel[1] + laid.panel[3] / 2.0) * app.scale),
    );
    let at = |app: &App| app.lay_out_card(&request, w, h).1.scroll;
    assert_eq!(at(&app), 0.0);
    let finger = |app: &mut App, dy: f64| {
        app.wheel_phased(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, dy)),
            TouchPhase::Moved,
        );
    };
    // Fingers up (a negative delta under natural scrolling) show later text, as in the settings
    // window, by exactly the distance the fingers moved.
    let scale = f64::from(app.scale);
    finger(&mut app, -40.0 * scale);
    assert!((at(&app) - 40.0).abs() < 0.01);
    finger(&mut app, 15.0 * scale);
    assert!((at(&app) - 25.0).abs() < 0.01);
    finger(&mut app, 1e9);
    assert_eq!(at(&app), 0.0);
}

// ---- the palette on the kit (C3) and as a jump list (W6) ----

fn palette_scene(app: &App) -> UiScene {
    let mut scene = UiScene::default();
    draw_overlay(app, &mut scene, 1180.0, 740.0);
    scene
}

fn palette_with(rows: Vec<Value>) -> App {
    let mut app = bare_app();
    app.snapshot_mode = true;
    app.viewport_size = (1180, 740);
    app.overlay = Overlay::Palette;
    app.filtered = rows;
    app.selected = 0;
    app
}

fn chorded(name: &str, chips: &[&str]) -> Value {
    json!({"name":name,"title":format!("Title {name}"),"description":format!("does {name}"),
        "section":"Panes","available":true,"chips":chips})
}

#[test]
fn palette_rows_are_forty_points_tall_and_lead_with_a_tile() {
    let app = palette_with(actions(&["a", "b", "c"]));
    let layout = palette_ui::layout(&app, 1180.0, 740.0);
    assert_eq!(layout.rows.len(), 3);
    assert!(layout.rows.iter().all(|(_, r)| (r[3] - 40.0).abs() < 0.01));
    let scene = palette_scene(&app);
    // An 18 pt tile per row, left of the title. Keycaps are 18 pt tall but not square tiles.
    let tiles = scene
        .shapes()
        .iter()
        .filter(|s| {
            s.fill_end.is_some()
                && (s.rect[2] - 18.0).abs() < 0.01
                && (s.rect[3] - 18.0).abs() < 0.01
        })
        .count();
    assert_eq!(tiles, 3);
    // 54 pt header, 18 pt panel radius.
    assert_eq!(layout.head[3], 54.0);
    assert!(scene.shapes().iter().any(|s| s.radii == [18.0; 4]));
}

#[test]
fn a_hint_on_the_lens_row_is_plain_text_at_94_percent_white_with_no_cap() {
    let app = palette_with(vec![
        chorded("a", &["\u{21e7}", "\u{2318}", "D"]),
        chorded("b", &["\u{2318}", "F"]),
    ]);
    let scene = palette_scene(&app);
    let all_texts = scene.texts();
    let on_lens = all_texts
        .iter()
        .find(|t| t.text == chord(&["\u{21e7}", "\u{2318}", "D"]))
        .expect("the hint");
    assert_eq!(on_lens.color, crate::app::tokens::ON_LENS_MUTED);
    assert_eq!(on_lens.color[3], 240);
    // No cap is drawn behind a hint: the only cap fills are the plain header and footer ones.
    assert!(
        scene
            .shapes()
            .iter()
            .all(|s| s.fill != crate::app::tokens::ON_ACCENT_CAP),
        "no white cap on the lens"
    );
    let plain = all_texts
        .iter()
        .find(|t| t.text == chord(&["\u{2318}", "F"]))
        .expect("the other hint");
    assert_eq!(
        plain.color,
        crate::app::tokens::text_tertiary(app.chrome_colors().dark)
    );
}

#[test]
fn the_footer_and_header_use_plain_keycaps_and_a_caption_replaces_the_advanced_switch() {
    let mut app = palette_with(actions(&["a"]));
    let colors = app.chrome_colors();
    let scene = palette_scene(&app);
    let all_texts = scene.texts();
    // The selected row is a Core command, so the favorite key is a footer cap too (#145).
    let fav = crate::app::kit::format_chord(&app.palette_favorite_key, crate::app::kit::MAC);
    for want in ["esc", "\u{2191}\u{2193}", "\u{21b5}", fav.as_str()] {
        let text = all_texts.iter().find(|t| t.text == want).expect(want);
        assert_eq!(
            text.color,
            crate::app::tokens::text_secondary(colors.dark),
            "{want}"
        );
    }
    let tray = crate::app::tokens::tray(colors.dark);
    let caps = scene
        .shapes()
        .iter()
        .filter(|s| s.fill == tray && (s.rect[3] - 18.0).abs() < 0.01)
        .count();
    assert_eq!(
        caps, 4,
        "esc plus the three footer caps (move, open, favorite)"
    );
    // The footer has a caption where the design has one, and no switch.
    let drawn: Vec<String> = all_texts.iter().map(|t| t.text.clone()).collect();
    assert!(has(&drawn, "Every action is a typed Core action"));
    assert!(!has(&drawn, "Show advanced"));
    assert!(
        scene
            .shapes()
            .iter()
            .all(|s| s.fill_end != Some(colors.accent)),
        "no switch"
    );
    // Advanced commands stay one key away (Tab) and in the accessibility tree.
    app.palette_advanced = true;
    assert!(!has(
        &palette_scene(&app)
            .texts()
            .iter()
            .map(|t| t.text.clone())
            .collect::<Vec<_>>(),
        "Show advanced"
    ));
}

#[test]
fn hovering_a_palette_row_moves_the_selection() {
    let mut app = palette_with(actions(&["a", "b", "c", "d"]));
    let rows = palette_ui::layout(&app, 1180.0, 740.0).rows;
    let at = rows[2].1;
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from((at[0] + 80.0) * app.scale),
        f64::from((at[1] + 10.0) * app.scale),
    ));
    assert_eq!(app.selected, 2);
}

#[test]
fn an_empty_query_lists_every_tab_first_with_tile_location_and_slot() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.viewport_size = (1180, 740);
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.settle_palette();
    let jump: Vec<&Value> = app
        .filtered
        .iter()
        .take_while(|r| r["tab"].is_object())
        .collect();
    assert_eq!(jump.len(), 2, "{:?}", app.filtered);
    assert!(app.filtered.iter().skip(2).all(|r| !r["tab"].is_object()));
    let texts = drawn(&app, 1180.0, 740.0);
    assert!(has(&texts, "Tabs"), "{texts:?}");
    for tab in crate::app::tab_jump::tabs(&app, true) {
        assert!(has(&texts, &tab.title), "{}", tab.title);
        assert!(has(&texts, &tab.located()), "{}", tab.located());
    }
    assert!(has(&texts, &slot_hint(1)) && has(&texts, &slot_hint(2)));
    // Choosing one switches to it.
    app.animations = false;
    app.run_palette_entry(1);
    assert!(app.overlay == Overlay::None);
}

#[test]
fn a_tab_in_another_workspace_is_listed_without_a_quick_slot() {
    let (mut app, _) = app_with_real_tabs(1);
    let other = app.call("workspace.create", json!({"name":"Other"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":other,"name":"far","argv":["/bin/sh","-c","sleep 30"]}),
    );
    app.call(
        "workspace.activate",
        json!({"workspace": app.workspace.clone()}),
    );
    app.refresh_layout();
    let tabs = crate::app::tab_jump::tabs(&app, true);
    let far = tabs
        .iter()
        .find(|t| t.title == "far")
        .expect("the other tab");
    assert_eq!(far.workspace, "Other");
    assert!(far.quick_slot().is_none() || far.in_active_workspace);
    let row = crate::app::palette_rows::jump_row(far);
    assert_eq!(row["run"]["action"], "tab.activate");
}

#[test]
fn a_query_finds_a_tab_by_its_workspace_folder_or_program() {
    let (mut app, _) = app_with_real_tabs(2);
    let first = crate::app::tab_jump::tabs(&app, true)
        .into_iter()
        .next()
        .expect("a tab");
    app.set_overlay(Overlay::Palette);
    app.query = first.workspace.to_lowercase();
    app.refilter_now();
    assert!(
        app.filtered
            .iter()
            .any(|r| r["tab"]["id"] == first.id.as_str()),
        "found by workspace name"
    );
}

#[test]
fn the_workspace_dropdown_is_a_kit_popover_with_icons_and_hover_selection() {
    let mut app = bare_app();
    app.snapshot_mode = true;
    app.viewport_size = (1180, 740);
    app.last_layout = json!({"model":{"active_workspace":0,"workspaces":[
        {"id":"w1","name":"seyal","tabs":[]},{"id":"w2","name":"shy","tabs":[]}],"panes":[]}});
    app.overlay = Overlay::Workspaces;
    let colors = app.chrome_colors();
    let scene = palette_scene(&app);
    let shapes = scene.shapes();
    let panel = shapes
        .iter()
        .find(|s| s.radii == [16.0; 4] && s.border_width == Some(0.5))
        .expect("the K1 surface: radius 16, 0.5 pt ring");
    assert_eq!(panel.fill, crate::app::kit::surface_fill(colors));
    let texts: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    assert!(!has(&texts, "\u{2713}"), "the check is a drawn mark");
    // Adding a host lives in the connections popover and the palette, as in the design.
    assert!(!has(&texts, "Add Remote Host\u{2026}"));
    assert!(has(&texts, "New Workspace"));
    let d = crate::app::workspaces::Dropdown::new(&app, 1180.0, 740.0);
    assert_eq!(d.panel[2], 300.0);
    let at = d.rows[1].0;
    app.selected = 0;
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from((at[0] + 60.0) * app.scale),
        f64::from((at[1] + 10.0) * app.scale),
    ));
    assert_eq!(app.selected, 1);
}

/// Every shape fill, border and shadow tint of a scene, as RGB.
fn scene_colors(scene: &UiScene) -> Vec<[u8; 3]> {
    scene
        .shapes()
        .iter()
        .flat_map(|s| {
            [s.fill, s.border]
                .into_iter()
                .chain(s.shadows.iter().map(|sh| sh.color))
        })
        .map(|c| [c[0], c[1], c[2]])
        .collect()
}

#[test]
fn dialogs_and_cards_carry_no_fixed_blue_and_sit_on_a_radius_18_surface() {
    const OLD_BLUES: [[u8; 3]; 2] = [[29, 94, 195], [125, 177, 250]];
    for dark in [false, true] {
        let (mut app, tabs) = app_with_real_tabs(2);
        app.os_dark = dark;
        let mut scenes = vec![];
        app.confirm_action("tab.close", "tab", &tabs[0]);
        let mut scene = UiScene::default();
        draw_overlay(&app, &mut scene, 900.0, 600.0);
        scenes.push(("confirm", scene));
        app.confirm = None;
        app.overlay = Overlay::Attention;
        app.pending_requests = vec![json!({"id":"r1","kind":"pick","title":"Choose one",
            "detail":"which branch","options":["m","d"],
            "items":[{"id":"m","label":"main"},{"id":"d","label":"dev"}]})];
        let mut scene = UiScene::default();
        draw_overlay(&app, &mut scene, 900.0, 600.0);
        scenes.push(("request", scene));
        app.overlay = Overlay::Palette;
        app.pending_requests.clear();
        app.pending_action = Some("pane.split".into());
        let mut scene = UiScene::default();
        draw_overlay(&app, &mut scene, 900.0, 600.0);
        scenes.push(("parameters", scene));
        for (name, scene) in &scenes {
            for color in scene_colors(scene) {
                assert!(
                    !OLD_BLUES.contains(&color),
                    "{name} (dark {dark}) draws a fixed blue {color:?}"
                );
            }
            assert!(
                scene
                    .shapes()
                    .iter()
                    .any(|s| (s.radii[0] - 18.0).abs() < 0.01 && s.rect[2] > 200.0),
                "{name} (dark {dark}) has no radius 18 surface"
            );
        }
    }
}

#[test]
fn the_confirm_dialog_rings_cancel_first_in_the_accent() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.confirm_action("tab.close", "tab", &tabs[0]);
    assert_eq!(app.confirm.as_ref().expect("card").focus, 0);
    let mut scene = UiScene::default();
    draw_overlay(&app, &mut scene, 900.0, 600.0);
    let accent = app.chrome_colors().accent;
    let layout = ConfirmLayout::of(app.confirm.as_ref().expect("card"), 900.0, 600.0);
    let ring = |rect: [f32; 4]| {
        scene.shapes().iter().any(|s| {
            s.border == accent
                && s.border_width == Some(2.0)
                && (s.rect[0] - (rect[0] - 4.0)).abs() < 0.5
                && (s.rect[1] - (rect[1] - 4.0)).abs() < 0.5
        })
    };
    assert!(ring(layout.cancel), "Cancel wears the accent focus ring");
    assert!(!ring(layout.accept), "the destructive button does not");
}
