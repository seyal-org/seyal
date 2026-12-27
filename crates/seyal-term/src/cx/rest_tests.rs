//! Lists that are longer than they show or hold look-alike rows, and fields come back to with
//! what was typed in them.

use serde_json::{Value, json};

use super::*;
use crate::app::cx::view;

fn imported() -> Vec<Value> {
    let mut all = fleet();
    all[0]["ssh_alias"] = json!("prod-db");
    all[0]["source"] = json!("/srv/cfg");
    all
}

/// Two saved hosts that make the same jump are two rows the arrows go through.
#[test]
fn look_alike_rows_of_a_menu_are_both_reached() {
    let mut all = fleet();
    for (i, label) in ["twin-a", "twin-b", "twin-c"].iter().enumerate() {
        let mut row = all[1].clone();
        row["host_id"] = json!(format!("t{i}"));
        row["label"] = json!(label);
        row["host"] = json!("same.example");
        row["user"] = json!("ops");
        all.push(row);
    }
    let mut app = on(stub_with(all), "h1");
    press(&mut app, Stop::Field(Field::Through));
    named(&mut app, NamedKey::Escape);
    app.cx_text("twin");
    let count = menu::rows(&app).len();
    assert!(count >= 4, "{count}");
    let mut seen = vec![menu::lit(&app).expect("lit")];
    for _ in 1..count {
        named(&mut app, NamedKey::ArrowDown);
        seen.push(menu::lit(&app).expect("lit"));
    }
    assert_eq!(seen, (0..count).collect::<Vec<_>>());
}

/// A refused draft of any field of an imported host is shown and takes keys again.
#[test]
fn every_refused_field_of_an_imported_host_is_edited_again() {
    for (field, typed) in [
        (Field::Tags, "no spaces"),
        (Field::Through, "a jump"),
        (Field::UploadDir, "relative"),
    ] {
        let mut app = on(stub_with(imported()), "h1");
        app.cx.panel.drafts.set("h1", field, typed.into());
        app.cx
            .panel
            .drafts
            .refuse("h1", field, "Refused. Not saved.".into());
        assert!(!crate::app::cx::panel::settle(&mut app, "h1"), "{field:?}");
        assert!(
            drawn(&app).iter().any(|t| t == typed),
            "{field:?}: {:?}",
            drawn(&app)
        );
        app.cx_text("x");
        let now = app.cx.panel.drafts.get("h1", field).expect("kept");
        assert!(now.text.contains('x'), "{field:?}: {}", now.text);
    }
}

fn tall(app: &mut App, height: u32) {
    app.viewport_size = (1488, height);
}

/// Every row of the open menu is reached by the arrows, and the lit one is always on screen.
fn every_row_is_reached(app: &mut App, what: &str) {
    let count = menu::rows(app).len();
    let enabled = menu::rows(app).iter().filter(|r| r.enabled).count();
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..count + 1 {
        named(app, NamedKey::ArrowDown);
        let at = menu::lit(app).expect("lit");
        let area = view::view_area(app);
        let (surface, rows) = menu::placed(app, area).expect("open");
        let (_, row) = rows
            .iter()
            .find(|(i, _)| *i == at)
            .unwrap_or_else(|| panic!("{what}: row {at} of {count} is not shown"));
        assert!(
            row[1] + row[3] <= surface[1] + surface[3] + 0.5 && row[1] >= surface[1],
            "{what}: row {at} {row:?} is outside {surface:?}"
        );
        seen.insert(at);
    }
    assert_eq!(seen.len(), enabled, "{what}");
}

fn many_groups() -> Vec<Value> {
    let mut all = fleet();
    for i in 0..30 {
        let mut row = all[1].clone();
        row["host_id"] = json!(format!("g{i}"));
        row["label"] = json!(format!("extra-{i:02}"));
        row["group"] = json!(format!("zz-{i:02}"));
        all.push(row);
    }
    all
}

#[test]
fn a_short_window_shows_every_row_of_a_panel_menu() {
    for height in [480, 560] {
        let actions = seyal_core::runtime::Runtime::new()
            .call("actions.search", json!({"row": "host", "limit": 20}))
            .expect("Core's host rows");
        let stub = stub_with(many_groups()).with("actions.search", actions);
        let mut app = on(stub, "h1");
        tall(&mut app, height);
        press(&mut app, Stop::Field(Field::Group));
        every_row_is_reached(&mut app, &format!("group {height}"));
        named(&mut app, NamedKey::Escape);
        menu::open_host_menu(&mut app, "h1", None);
        every_row_is_reached(&mut app, &format!("host menu {height}"));
    }
}

/// After the wheel, Return acts on a row that is on screen.
#[test]
fn the_wheel_leaves_the_lit_row_of_a_panel_menu_in_sight() {
    let mut app = on(stub_with(many_groups()), "h1");
    press(&mut app, Stop::Field(Field::Group));
    named(&mut app, NamedKey::ArrowDown);
    let shown = |app: &App| -> Vec<usize> {
        let (_, rows) = menu::placed(app, view::view_area(app)).expect("open");
        rows.into_iter().map(|(i, _)| i).collect()
    };
    for by in [-60.0, 60.0] {
        view::wheel(&mut app, winit::event::MouseScrollDelta::LineDelta(0.0, by));
        let at = menu::lit(&app).expect("lit");
        assert!(shown(&app).contains(&at), "{at}: {:?}", shown(&app));
    }
}

/// A comma typed in the middle of a line of tags leaves the caret where it was typed.
#[test]
fn a_comma_in_the_middle_of_tags_keeps_the_caret() {
    for (typed, back, want) in [("abcd", 2, "XYcd"), ("e u,cd", 2, "e u,XYcd")] {
        let mut app = on(stub(), "h1");
        press(&mut app, Stop::Field(Field::Tags));
        app.cx_text(typed);
        for _ in 0..back {
            named(&mut app, NamedKey::ArrowLeft);
        }
        if !typed.contains(',') {
            app.cx_text(",");
        }
        app.cx_text("X");
        app.cx_text("Y");
        let now = app.cx.panel.drafts.get("h1", Field::Tags).expect("draft");
        assert_eq!(now.text, want, "{typed}");
    }
}
