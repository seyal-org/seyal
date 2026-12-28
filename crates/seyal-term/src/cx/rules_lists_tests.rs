//! Lists whose rows come and go by themselves: the palette, Sessions, the inbox, and Quick
//! Connect after a read that failed (`app::rules`).

use super::*;
use crate::app::filtered_session_tabs;
use crate::app::keyboard::KeyInput;

fn press(app: &mut App, key: NamedKey) {
    app.handle_key(&KeyInput {
        logical: WinitKey::Named(key),
        bare: WinitKey::Named(key),
        text: None,
        repeat: false,
    });
}

#[test]
fn a_session_that_left_is_not_replaced_under_return() {
    let (mut app, _) = app_with_real_tabs(3);
    app.animations = false;
    app.reduced_motion = true;
    app.set_overlay(Overlay::Sessions);
    app.selected = 0;
    app.list_is_mine();
    let lit = filtered_session_tabs(&app)[0].id.clone();
    let focused = app.tab.clone();
    app.rt
        .call("tab.close", json!({"tab": lit, "confirm": true}))
        .expect("closed elsewhere");
    app.refresh_layout();
    press(&mut app, NamedKey::Enter);
    assert!(app.overlay == Overlay::Sessions, "nothing was switched to");
    assert!(app.tab == focused || focused == lit);
    // Moving makes the row the person's own.
    press(&mut app, NamedKey::ArrowDown);
    let chosen = filtered_session_tabs(&app)[app.selected].id.clone();
    press(&mut app, NamedKey::Enter);
    assert_eq!(app.tab, chosen);
}

#[test]
fn a_new_inbox_entry_on_the_lit_row_waits() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    let notice = |id: u64, title: &str| {
        json!({"type": "notice", "notice_id": id, "error": true, "headline": title,
            "age_secs": 1})
    };
    app.panels.bell = vec![notice(1, "first")];
    app.set_overlay(Overlay::Bell);
    app.selected = 0;
    app.list_is_mine();
    app.panels.bell = vec![notice(2, "second")];
    assert_eq!(app.inbox_entries().len(), 1, "a row the inbox lists");
    press(&mut app, NamedKey::Enter);
    assert!(app.overlay == Overlay::Bell, "nothing was done");
    app.lit_list.moved.age();
    press(&mut app, NamedKey::Enter);
}

#[test]
fn a_search_listed_again_by_itself_waits_where_its_lit_row_changed() {
    let (mut app, _) = app_with_real_tabs(1);
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.settle_palette();
    let first = app.selected;
    press(&mut app, NamedKey::ArrowDown);
    assert_ne!(app.selected, first);
    // The same search again, as a late read asks for it: the lit row is the first once more.
    app.refilter();
    app.settle_palette();
    assert_eq!(app.selected, first);
    press(&mut app, NamedKey::Enter);
    assert!(app.overlay == Overlay::Palette, "nothing ran");
}

#[test]
fn a_host_read_made_again_that_takes_the_lit_row_away_holds_return() {
    let mut app = opened_with(Stub::default());
    answer(
        &mut app,
        "host.import_ssh_config",
        json!({"path": "/c", "dry_run": true, "candidates": [{"alias": "staging-web",
            "status": "new", "effective": {"hostname": "w", "user": "d", "port": 22}}]}),
    );
    let before = chosen(&app);
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies.insert(
        "host.list".into(),
        Ok(json!([host("h1", "alpha", json!({"last_opened_ms": 50}))])),
    );
    let now = std::time::Instant::now();
    app.cx.quick.retry = Some(now);
    super::tick(&mut app, now);
    assert_ne!(chosen(&app), before);
    enter(&mut app, ModifiersState::empty());
    assert!(acts(&app).is_empty(), "{:?}", acts(&app));
}
