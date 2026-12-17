//! Popover drawing and hit-testing: real windows and overlays in, drawn text and hit rects out.

use super::*;
use crate::app::ui_tests::app_with_real_tabs;
use serde_json::json;
use seyal_core::runtime::Runtime;

fn drawn(app: &App, width: f32, height: f32) -> Vec<String> {
    let mut scene = UiScene::default();
    draw_overlay(app, &mut scene, width, height);
    scene.texts().iter().map(|t| t.text.clone()).collect()
}

/// The vertical centre of every drawn text equal to `wanted`.
fn centres(app: &App, wanted: &str) -> Vec<f32> {
    let mut scene = UiScene::default();
    draw_overlay(app, &mut scene, 900.0, 600.0);
    scene
        .texts()
        .iter()
        .filter(|t| t.text == wanted)
        .map(|t| t.rect[1] + t.rect[3] / 2.0)
        .collect()
}

/// Whether some `mark` is drawn on the same line as some `label`.
fn on_the_same_line(app: &App, label: &str, mark: &str) -> bool {
    let marks = centres(app, mark);
    centres(app, label)
        .iter()
        .any(|l| marks.iter().any(|m| (l - m).abs() < 4.0))
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|t| t == wanted)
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
    for overlay in [Overlay::Work, Overlay::Find] {
        app.overlay = overlay;
        assert!(drawn(&app, 900.0, 600.0).is_empty());
    }
    app.overlay = Overlay::Palette;
    assert!(drawn(&app, 0.0, 600.0).is_empty());
    assert!(drawn(&app, 900.0, 0.0).is_empty());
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
        "\u{2318}",
        "D",
        "Title tab.create",
        "Unavailable: There is only one tab.",
        "Show advanced",
        "Run",
        "Select",
    ] {
        assert!(has(&texts, wanted), "{wanted} missing from {texts:?}");
    }
    assert!(
        !has(&texts, "does tab.create"),
        "an unavailable row shows its reason instead"
    );
    assert!(!has(&texts, "pane.split"), "no raw id is the primary text");
    for gone in ["tab", "esc", "Advanced", "Close"] {
        assert!(
            !has(&texts, gone),
            "no key hint for Tab or Esc ({gone}): {texts:?}"
        );
    }
    // With nothing to select or run, no hint for keys that would do nothing.
    app.filtered.clear();
    let texts = drawn(&app, 900.0, 600.0);
    assert!(!has(&texts, "Run") && !has(&texts, "Select"), "{texts:?}");
    assert!(has(&texts, "Show advanced"));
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
fn the_session_switcher_hits_cover_each_tab_and_both_footer_buttons() {
    let (mut app, tabs) = app_with_real_tabs(3);
    assert!(session_switcher_hits(&app, 900.0, 600.0).is_empty());
    app.overlay = Overlay::Sessions;
    let hits = session_switcher_hits(&app, 900.0, 600.0);
    let targets: Vec<&SessionTarget> = hits.iter().map(|h| &h.target).collect();
    for tab in &tabs {
        assert!(targets.contains(&&SessionTarget::Session(tab.clone())));
    }
    assert!(targets.contains(&&SessionTarget::NewSession));
    assert!(targets.contains(&&SessionTarget::AddRemoteHost));
    assert_eq!(hits.len(), 5);
    // Rows are stacked in tab order and never overlap.
    let rows: Vec<UiRect> = hits.iter().take(3).map(|h| h.rect).collect();
    assert!(rows.windows(2).all(|w| w[0][1] + w[0][3] <= w[1][1]));
    // The two buttons sit side by side below the rows.
    let (new, host) = (hits[3].rect, hits[4].rect);
    assert!(new[0] + new[2] <= host[0]);
    assert!(new[1] >= rows[2][1] + rows[2][3]);
}

#[test]
fn the_session_switcher_filters_tabs_by_name_and_draws_them() {
    let (mut app, _) = app_with_real_tabs(3);
    app.overlay = Overlay::Sessions;
    let texts = drawn(&app, 900.0, 600.0);
    for want in [
        "Switch Session",
        "t0",
        "t1",
        "t2",
        "New Session",
        "Add Remote Host…",
    ] {
        assert!(has(&texts, want), "{want} missing from {texts:?}");
    }
    assert!(has(&texts, "⌘1") && has(&texts, "⌘3"));
    app.query = "T1".into();
    assert_eq!(filtered_session_tabs(&app).len(), 1);
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, "t1") && !has(&texts, "t0"));
    assert_eq!(session_switcher_hits(&app, 900.0, 600.0).len(), 3);
    app.query = "nothing-like-it".into();
    assert!(has(&drawn(&app, 900.0, 600.0), "No matching sessions"));
}

#[test]
fn the_session_switcher_marks_the_active_tab_with_a_check() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.overlay = Overlay::Sessions;
    app.tab = tabs[1].clone();
    assert_eq!(
        drawn(&app, 900.0, 600.0)
            .iter()
            .filter(|t| *t == "✓")
            .count(),
        1
    );
    assert!(on_the_same_line(&app, "t1", "✓"));
    assert!(!on_the_same_line(&app, "t0", "✓"));
    app.tab = "elsewhere".into();
    assert!(!has(&drawn(&app, 900.0, 600.0), "✓"));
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
        "CHOOSE ONE",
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
        "APPROVAL NEEDED",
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

#[test]
fn the_legacy_lists_show_their_rows_and_empty_states() {
    let mut app = bare_app();
    app.overlay = Overlay::Keymap;
    assert!(has(&drawn(&app, 900.0, 600.0), "No key bindings"));
    app.key_bindings = vec![
        json!({"chord":"cmd+t","action":"tab.create","default":true}),
        json!({"chord":"cmd+x","action":"pane.close","default":false}),
    ];
    app.key_conflicts = vec![json!({"action":"pane.close","shadows_global":"quit"})];
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, "cmd+t → tab.create · default"));
    assert!(has(&texts, "cmd+x → pane.close · custom"));
    assert!(has(&texts, "Conflict: pane.close shadows quit"));

    app.overlay = Overlay::Search;
    assert!(has(&drawn(&app, 900.0, 600.0), "No matching panes"));
    app.search_results = vec![
        json!({"kind":"pane","title":"build","pane":"p1","tab_name":"dev","workspace_name":"repo"}),
    ];
    let texts = drawn(&app, 900.0, 600.0);
    assert!(has(&texts, "Search Panes"));
    assert!(has(&texts, "build · dev · repo"));

    app.overlay = Overlay::Hints;
    assert!(has(
        &drawn(&app, 900.0, 600.0),
        "No visible URLs, paths or hashes"
    ));
    app.hint_results = vec![json!({"kind":"url","text":"https://example.com"})];
    assert!(has(&drawn(&app, 900.0, 600.0), "[url] https://example.com"));
}

#[test]
fn the_activity_sidebar_groups_agents_by_state_with_evidence() {
    let app = bare_app();
    let mut scene = UiScene::default();
    draw_activity_sidebar(&app, &mut scene, [0.0, 0.0, 0.0, 0.0], &json!([]));
    assert!(scene.texts().is_empty());

    draw_activity_sidebar(&app, &mut scene, [0.0, 0.0, 260.0, 700.0], &json!([]));
    let texts: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    assert!(has(&texts, "Activity") && has(&texts, "No agent activity"));

    let agents = json!([
        {"agent":"a-blocked","state":"blocked","source":"observed","state_secs":125},
        {"agent":"a-work","state":"working","source":"claimed","reported_message":"compiling","age_secs":7200},
        {"agent":"a-done","state":"done","source":"other","message":"all green","host":"box1","age_secs":200000}
    ]);
    let mut scene = UiScene::default();
    draw_activity_sidebar(&app, &mut scene, [0.0, 0.0, 260.0, 700.0], &agents);
    let texts: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    for want in [
        "Blocked",
        "Working",
        "Done",
        "a-blocked",
        "a-work",
        "a-done",
        "Observed",
        "Claimed",
        "other",
        "2m",
        "2h",
        "2d",
        "Waiting for input",
        "compiling",
        "all green",
        "box1",
    ] {
        assert!(has(&texts, want), "{want} missing from {texts:?}");
    }
    assert!(!has(&texts, "No agent activity"));
    // A claim marked stale does not supply its message.
    let stale = json!([{"agent":"s","state":"working","source":"claimed",
        "reported_message":"old news","report":{"stale":true}}]);
    let mut scene = UiScene::default();
    draw_activity_sidebar(&app, &mut scene, [0.0, 0.0, 260.0, 700.0], &stale);
    let texts: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    assert!(!has(&texts, "old news") && has(&texts, "Working"));
}

#[test]
fn activity_ages_round_down_to_the_largest_unit() {
    assert_eq!(activity_age(0), "now");
    assert_eq!(activity_age(59), "now");
    assert_eq!(activity_age(60), "1m");
    assert_eq!(activity_age(3599), "59m");
    assert_eq!(activity_age(3600), "1h");
    assert_eq!(activity_age(86399), "23h");
    assert_eq!(activity_age(86400), "1d");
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
    assert_eq!(row_capacity(100.0, 500.0, 9), 0);
    assert_eq!(row_capacity(10_000.0, 0.0, 9), 9);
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
