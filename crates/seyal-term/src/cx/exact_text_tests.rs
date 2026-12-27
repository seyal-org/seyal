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
    app.cx_close();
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
        app.cx_close();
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
        app.cx_close();
        app.cx_show(Show::parse(&json!({"view": "quick", "text": text})).unwrap());
        assert_eq!(app.cx.quick.field, "", "{text:?}");
    }
    let mut app = quick();
    app.cx_show(Show::parse(&json!({"view": "quick", "text": "db.example\n"})).unwrap());
    assert_eq!(app.cx.quick.field, "db.example");
}

#[test]
fn the_palette_refuses_a_line_that_would_run_and_cleans_a_search() {
    let mut app = opened_with(stub());
    app.cx_close();
    app.set_overlay(Overlay::Palette);
    for text in ["ssh db\u{202e}.example", "ssh\tdb.example"] {
        app.query.clear();
        app.push_palette_query(text);
        assert_eq!(app.query, "", "{text:?}");
    }
    app.push_palette_query("spl\u{7}it");
    assert_eq!(app.query, "split");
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
