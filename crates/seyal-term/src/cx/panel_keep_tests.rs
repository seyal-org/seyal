//! What the person chose stays chosen, by identity: whatever happens to the list, nothing typed
//! or pressed for one host reaches another.

use serde_json::{Value, json};
use winit::keyboard::NamedKey;

use super::*;
use crate::app::cx::view::{Column, Hit, Page, tests::click_on};

/// What takes the chosen host off the page, or out of Core.
#[derive(Clone, Copy, Debug)]
enum Gone {
    /// Removed elsewhere.
    Removed,
    /// No longer a favorite, on Favorites.
    Unfavorited,
    /// Moved to another group, on its group's page.
    Regrouped,
    /// Its last pane closed, on Open Now.
    PaneClosed,
    /// Renamed so that the search no longer finds it.
    Renamed,
}

const GONE: [Gone; 5] = [
    Gone::Removed,
    Gone::Unfavorited,
    Gone::Regrouped,
    Gone::PaneClosed,
    Gone::Renamed,
];

/// Where the keyboard is when it happens.
const AT: [Stop; 4] = [
    Stop::Field(Field::Port),
    Stop::Field(Field::Group),
    Stop::Star,
    Stop::Primary,
];

fn listed() -> Vec<Value> {
    let mut all = fleet();
    for host in &mut all {
        host["favorite"] = json!(true);
    }
    all
}

/// The view on the page `gone` takes `h4` off, with `h4` chosen and another host listed.
fn before(gone: Gone) -> App {
    let mut app = opened_with(stub_with(listed()));
    let page = match gone {
        Gone::Unfavorited => Some(Page::Favorites),
        Gone::Regrouped => Some(Page::Group("build".into())),
        Gone::PaneClosed => Some(Page::Open),
        Gone::Removed | Gone::Renamed => None,
    };
    if matches!(gone, Gone::PaneClosed) {
        give_pane(&mut app, "h4", "build-1");
        app.panels
            .rows
            .append(&mut crate::app::panels::pane_rows(&json!({"rows": [
            {"pane": "p8", "session": "p8", "title": "t", "tab": "t1", "host": "ops@x",
             "saved_host": {"id": "h1", "label": "orders-db", "endpoint": "ops@x"}}]})));
    }
    if let Some(page) = page {
        if matches!(page, Page::Group(_)) {
            let mut hosts = listed();
            hosts.push(crate::app::cx::view::tests::host(
                "h7",
                "build-2",
                Some("Build"),
                json!({}),
            ));
            set_hosts(&mut app, hosts);
            app.cx_event(&json!({"kind": "host.added", "data": {"host_id": "h7"}}));
        }
        click_on(&mut app, &Hit::Rail(page), ModifiersState::empty());
    }
    if matches!(gone, Gone::Renamed) {
        app.cx_text("build");
    }
    select_host(&mut app, "h4");
    assert_eq!(app.cx_selected_host().as_deref(), Some("h4"), "{gone:?}");
    app
}

fn set_hosts(app: &mut App, hosts: Vec<Value>) {
    let stub = app.cx.view.stub.as_mut().expect("stub");
    stub.replies
        .insert("host.list".into(), Ok(Value::Array(hosts)));
}

fn happens(app: &mut App, gone: Gone) {
    let mut hosts = listed();
    match gone {
        Gone::Removed => {
            hosts.retain(|h| h["host_id"] != "h4");
        }
        Gone::Unfavorited => hosts[3]["favorite"] = json!(false),
        Gone::Regrouped => hosts[3]["group"] = json!("Staging"),
        Gone::PaneClosed => app.panels.rows.retain(|r| r.pane != "p9"),
        Gone::Renamed => hosts[3]["label"] = json!("renamed"),
    }
    set_hosts(app, hosts);
    app.cx_event(&json!({"kind": "host.changed", "data": {"host_id": "h4"}}));
}

/// Everything asked of Core that names another host than the chosen one.
fn elsewhere(app: &App) -> Vec<(String, Value)> {
    sent(app)
        .iter()
        .filter(|(name, params)| {
            name != "host.typed_list"
                && params["host_id"].as_str().is_some_and(|id| id != "h4")
                && name != "connections.status"
        })
        .cloned()
        .collect()
}

#[test]
fn nothing_typed_or_pressed_for_one_host_reaches_another() {
    for gone in GONE {
        for stop in AT {
            let mut app = before(gone);
            crate::app::cx::view::set_focus(&mut app, Column::Panel);
            app.cx.panel.stop = stop;
            super::super::sync(&mut app);
            if stop == Stop::Field(Field::Port) {
                app.cx_text("2");
            }
            happens(&mut app, gone);
            let at = format!("{gone:?} at {stop:?}");
            if matches!(gone, Gone::Removed) {
                assert_eq!(app.cx_selected_host(), None, "{at}");
                assert_eq!(crate::app::cx::view::focus(&app), Column::List, "{at}");
                app.cx_text("2");
                named(&mut app, NamedKey::Tab);
                named(&mut app, NamedKey::Backspace);
                assert!(edits(&app).is_empty(), "{at}: {:?}", edits(&app));
            } else {
                assert_eq!(app.cx_selected_host().as_deref(), Some("h4"), "{at}");
                assert_eq!(app.cx.panel.stop, stop, "{at}");
                app.cx_text("2");
                named(&mut app, NamedKey::Enter);
                named(&mut app, NamedKey::Tab);
            }
            assert!(elsewhere(&app).is_empty(), "{at}: {:?}", elsewhere(&app));
            assert!(
                app.cx.panel.drafts.fields_of("h1").is_empty(),
                "{at}: typed for h1"
            );
        }
    }
}

#[test]
fn a_host_that_left_the_page_stays_listed_until_the_person_moves_on() {
    let mut app = before(Gone::Unfavorited);
    happens(&mut app, Gone::Unfavorited);
    assert!(says(&app, "build-1"), "it is still listed");
    named(&mut app, NamedKey::ArrowDown);
    assert_ne!(app.cx_selected_host().as_deref(), Some("h4"));
    assert!(!says(&app, "build-1"), "and gone once another is chosen");
}

#[test]
fn a_host_removed_elsewhere_leaves_nothing_chosen_until_the_person_chooses() {
    let mut app = before(Gone::Removed);
    happens(&mut app, Gone::Removed);
    named(&mut app, NamedKey::Enter);
    assert!(sent_named(&app, "remote.open_session").is_empty());
    // The first row is a group's heading, the next a host.
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::ArrowDown);
    assert!(app.cx_selected_host().is_some(), "an arrow chooses");
}

#[test]
fn esc_leaves_connect_through_as_it_was() {
    let mut app = on(stub(), "h1");
    press(&mut app, Stop::Field(Field::Through));
    named(&mut app, NamedKey::Escape);
    app.cx_text("orders");
    assert!(menu::rows(&app).len() > 1, "suggestions are up");
    named(&mut app, NamedKey::Escape);
    named(&mut app, NamedKey::Tab);
    assert!(edits(&app).is_empty(), "{:?}", edits(&app));
    assert!(app.cx.panel.drafts.fields_of("h1").is_empty());
}

/// A Backspace held down to empty a field goes no further: the jump hosts and tags stay.
#[test]
fn a_held_backspace_removes_no_tag_and_no_jump_host() {
    use crate::app::keyboard::KeyInput;
    for field in [Field::Tags, Field::Through] {
        let mut app = on(stub(), "h1");
        press(&mut app, Stop::Field(field));
        // Connect through opens its list on a press.
        if field == Field::Through {
            named(&mut app, NamedKey::Escape);
        }
        let key = winit::keyboard::Key::Named(NamedKey::Backspace);
        app.handle_key(&KeyInput {
            logical: key.clone(),
            bare: key.clone(),
            text: None,
            repeat: true,
        });
        assert!(edits(&app).is_empty(), "{field:?}: {:?}", edits(&app));
        app.handle_key(&KeyInput {
            logical: key.clone(),
            bare: key,
            text: None,
            repeat: false,
        });
        assert_eq!(edits(&app).len(), 1, "{field:?}: the person's own press");
    }
}
