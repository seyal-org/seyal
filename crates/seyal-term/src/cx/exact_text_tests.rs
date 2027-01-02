//! Text for a field that connects, runs or saves is taken as it is or refused whole.

use serde_json::json;

use super::*;
use crate::app::cx::Show;

const WHY: &str = "It holds characters that cannot be shown";

/// A tab, an override, a zero-width space, a control, the same before a trailing newline.
const UNFIT: [&str; 5] = [
    "ssh\tdb.example",
    "db\u{202e}.example",
    "db\u{200b}.example",
    "db\u{7}.example",
    "ssh db\u{2066}.example\n",
];

fn quick() -> App {
    let mut app = opened_with(stub());
    app.cx_reset_for_test();
    app.cx_show(Show::parse(&json!({"view": "quick"})).unwrap());
    app
}

fn card_says(app: &App) -> bool {
    let mut scene = crate::app::gpu::UiScene::default();
    let size = app.geometry().viewport;
    app.cx_draw(&mut scene, size[2], size[3]);
    scene.texts().iter().any(|t| t.text.contains(WHY))
}

#[test]
fn quick_connect_takes_nothing_it_would_have_to_change() {
    for text in UNFIT {
        let mut app = quick();
        app.cx_text(text);
        assert_eq!(app.cx.quick.field, "", "{text:?}");
        assert!(card_says(&app), "{text:?}");
    }
    let mut app = quick();
    app.cx_text("db.\\\nexample\n");
    assert_eq!(app.cx.quick.field, "db.example");
}

#[test]
fn a_panel_field_takes_nothing_it_would_have_to_change() {
    for text in UNFIT {
        let mut app = on(stub(), "h1");
        retype(&mut app, Field::Address, "a");
        app.cx_text(text);
        assert_eq!(
            app.cx.panel.drafts.get("h1", Field::Address).unwrap().text,
            "a"
        );
        assert!(says(&app, WHY), "{text:?}");
    }
}

#[test]
fn new_host_takes_nothing_it_would_have_to_change() {
    for text in UNFIT {
        let mut app = opened_with(stub());
        app.cx_reset_for_test();
        let show = json!({"view": "manage", "new_host": true, "text": text});
        app.cx_show(Show::parse(&show).unwrap());
        assert!(says(&app, WHY), "prefill {text:?}");
        app.cx_text(text);
        assert!(says(&app, WHY), "typed {text:?}");
        assert!(!says(&app, "db.example"), "{text:?}");
    }
}

#[test]
fn a_prefill_is_taken_whole_or_not_at_all() {
    let long = "a".repeat(crate::app::cx::HOLD_MAX + 1);
    for text in UNFIT.into_iter().chain(["one\ntwo", long.as_str()]) {
        let mut app = opened_with(stub());
        app.cx_reset_for_test();
        app.cx_show(Show::parse(&json!({"view": "quick", "text": text})).unwrap());
        assert_eq!(app.cx.quick.field, "", "{text:?}");
    }
    let mut app = quick();
    app.cx_show(Show::parse(&json!({"view": "quick", "text": "db.example\n"})).unwrap());
    assert_eq!(app.cx.quick.field, "db.example");
}

#[test]
fn the_palette_refuses_a_line_that_would_run_and_a_search_alike() {
    let mut app = opened_with(stub());
    app.cx_reset_for_test();
    app.set_overlay(Overlay::Palette);
    for text in ["ssh db\u{202e}.example", "ssh\tdb.example", "spl\u{7}it"] {
        app.query.clear();
        app.push_palette_query(text);
        assert_eq!(app.query, "", "{text:?}");
    }
}

/// Even a line that got into a field some other way picks no host by itself.
#[test]
fn a_line_that_would_change_when_cleaned_has_no_default_row() {
    use crate::app::cx::hosts::hosts_from;
    use crate::app::cx::quick::{Decision, Held, Unread, decide};
    let hosts = hosts_from(&json!([{"host_id": "h1", "label": "db", "host": "db.example"}]));
    let held = Held {
        hosts: &hosts,
        typed: &[],
        config: &[],
        picks_config: true,
        kube: &[],
        context_names: &[],
        late: None,
        barred: Vec::new(),
        unread: Unread::default(),
    };
    for text in ["d\u{200b}b", "db\u{202e}", "db\t", "db\nx"] {
        assert_eq!(decide(&held, text, None), Decision::Nothing, "{text:?}");
    }
}

#[test]
fn a_connection_form_takes_nothing_it_would_have_to_change() {
    use crate::app::form::{Control, Field, Form, FormKey};
    for text in UNFIT {
        let mut form = Form::new(
            "host.add",
            "T",
            "Add",
            vec![Field::new("host", "Host", Control::Text)],
        );
        form.key(FormKey::Paste(text.to_owned()));
        assert_eq!(form.fields[0].text, "", "{text:?}");
        assert_eq!(form.fields[0].error.as_deref(), Some(WHY), "{text:?}");
    }
}

#[test]
fn the_connections_search_opens_nothing_for_a_name_with_another_space() {
    for text in ["orders-db\u{3000}", "\u{a0}orders-db"] {
        let mut app = opened_with(stub());
        app.cx_text(text);
        press_key(
            &mut app,
            ModifiersState::empty(),
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
            None,
        );
        assert!(
            sent_named(&app, "remote.open_session").is_empty(),
            "{text:?}"
        );
    }
}

#[test]
fn the_connections_search_lists_every_case_and_opens_no_look_alike() {
    let mut all = fleet_hosts();
    all[0]["label"] = json!("\u{c4}rger");
    all[1]["label"] = json!("\u{212a}iosk");
    for (typed, listed, opens) in [
        ("\u{e4}rger", "\u{c4}rger", true),
        ("kiosk", "\u{212a}iosk", false),
    ] {
        let mut app = opened_with(stub_with(all.clone()));
        app.cx_text(typed);
        let shown = spoken_rows(&app).iter().any(|r| r.starts_with(listed));
        assert_eq!(shown, opens, "{typed}");
        press_key(
            &mut app,
            ModifiersState::empty(),
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
            None,
        );
        let ran = !sent_named(&app, "remote.open_session").is_empty();
        assert_eq!(ran, opens, "{typed}");
    }
}
