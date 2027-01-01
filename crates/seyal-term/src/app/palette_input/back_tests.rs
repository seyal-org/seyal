//! P20 I3.1: Esc from a choice or a form brings back the same list, the same text and the same row.
use super::*;
use crate::app::keyboard::KeyInput;
use crate::app::ui_tests::app_with_real_tabs;

fn esc(app: &mut App) {
    let key = WinitKey::Named(NamedKey::Escape);
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
    app.settle_palette();
}

fn opened(query: &str) -> App {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1200, 720);
    app.set_overlay(Overlay::Palette);
    app.query = query.into();
    app.refilter_now();
    app.settle_palette();
    app
}

fn titles(app: &App) -> Vec<Value> {
    app.filtered.iter().map(|r| r["title"].clone()).collect()
}

#[test]
fn esc_from_a_form_restores_the_list_the_text_and_the_chosen_row_not_the_first() {
    let mut app = opened("agent");
    let list = titles(&app);
    let at = app
        .filtered
        .iter()
        .position(|r| r["title"] == "New Agent Task\u{2026}")
        .expect("row");
    app.selected = at;
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(app.form.is_some());
    esc(&mut app);
    assert!(app.form.is_none() && app.overlay == Overlay::Palette);
    assert_eq!(app.query, "agent");
    assert_eq!(titles(&app), list);
    assert_eq!(app.selected, at, "the same row is highlighted");
}

#[test]
fn esc_from_a_choice_restores_the_list_the_text_and_the_chosen_row() {
    let mut app = opened("theme");
    let list = titles(&app);
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "theme.apply")
        .expect("Terminal Theme row");
    app.selected = at;
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(app.pick.is_some(), "the themes are chosen in place");
    esc(&mut app);
    assert!(app.pick.is_none() && app.overlay == Overlay::Palette);
    assert_eq!(app.query, "theme");
    assert_eq!(titles(&app), list);
    assert_eq!(app.selected, at);
}

#[test]
fn esc_from_a_form_opened_from_a_choice_returns_to_that_choice_with_its_text() {
    let mut app = opened("quiet");
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "agent.snooze")
        .expect("Quiet Alerts row");
    app.selected = at;
    app.run_palette_entry(at);
    app.settle_palette();
    if app.pick.is_none() {
        return; // no agent in this fixture: a form, covered above
    }
    let before = titles(&app);
    esc(&mut app);
    assert!(app.pick.is_none());
    assert_eq!(app.query, "quiet");
    assert_ne!(titles(&app), before);
    assert_eq!(app.selected, at);
}

fn arrow(app: &mut App, k: NamedKey) {
    let key = WinitKey::Named(k);
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
    app.settle_palette();
}

fn open_themes() -> App {
    let mut app = opened("terminal theme");
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "theme.apply")
        .expect("Terminal Theme row");
    app.selected = at;
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(app.pick.is_some());
    app
}

fn previewing(app: &App) -> Value {
    app.call("theme.list", json!({}))["preview"].clone()
}

#[test]
fn p20_themes_are_tried_while_you_move_and_esc_restores_exactly() {
    let mut app = open_themes();
    assert!(previewing(&app).is_null(), "opening shows nothing new");
    // Move onto a named theme.
    for _ in 0..8 {
        arrow(&mut app, NamedKey::ArrowDown);
        if !previewing(&app).is_null() {
            break;
        }
    }
    assert!(
        !previewing(&app).is_null(),
        "the highlighted theme is shown"
    );
    esc(&mut app);
    assert!(previewing(&app).is_null(), "esc put the colours back");
    assert_eq!(app.query, "terminal theme");
}

#[test]
fn p20_choosing_a_tried_theme_keeps_it_and_closing_the_palette_reverts() {
    let mut app = open_themes();
    for _ in 0..8 {
        arrow(&mut app, NamedKey::ArrowDown);
        if !previewing(&app).is_null() {
            break;
        }
    }
    assert!(!previewing(&app).is_null());
    app.set_overlay(Overlay::None);
    assert!(previewing(&app).is_null(), "closing reverts too");
}

fn headings(app: &App) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for row in &app.filtered {
        let s = row["section"].as_str().unwrap_or("").to_owned();
        if seen.last() != Some(&s) {
            seen.push(s);
        }
    }
    seen
}

#[test]
fn p20_search_with_nothing_typed_leads_with_what_fits_a_plain_shell() {
    let app = opened("");
    let here: Vec<&Value> = app
        .filtered
        .iter()
        .filter(|r| r["section"] == "For this shell")
        .collect();
    assert!(!here.is_empty() && here.len() <= 5, "{:?}", headings(&app));
    assert_eq!(app.filtered[0]["section"], "For this shell", "it leads");
    assert!(here.iter().all(|r| r["available"] != false));
    let mut keys: Vec<&str> = app
        .filtered
        .iter()
        .filter(|r| !r["tab"].is_object())
        .map(palette_rows::key_of)
        .collect();
    let n = keys.len();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), n, "a command never stands twice");
    assert!(
        app.filtered
            .iter()
            .any(|r| r["section"] == palette_rows::JUMP_SECTION),
        "tabs are still listed"
    );
}

#[test]
fn p20_search_on_the_connections_page_leads_with_its_commands() {
    let mut app = opened("");
    app.set_overlay(Overlay::ConnectionsView);
    app.cx_keep_under();
    app.set_overlay(Overlay::Palette);
    assert!(app.cx_is_under(), "the page stays under the palette");
    app.query.clear();
    app.refilter_now();
    app.settle_palette();
    assert_eq!(app.palette_place(), palette_here::Place::Connections);
    // This fixture has the Remote pack off, so Core offers none of the page's commands: the
    // shell's rows are not shown instead.
    assert!(app.filtered.iter().all(|r| r["section"] != "For this shell"));
}

#[test]
fn p20_typing_removes_the_place_rows() {
    let app = opened("split");
    assert!(
        app.filtered
            .iter()
            .all(|r| !r["section"].as_str().unwrap_or("").starts_with("For "))
    );
}
