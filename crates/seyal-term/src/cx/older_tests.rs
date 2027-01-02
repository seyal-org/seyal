//! A running service older than this window: the view still opens, saved hosts work, and what
//! it lacks says why once, without asking again and again.

use serde_json::json;
use seyal_protocol::ErrorBody;
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::*;
use crate::app::cx::OLDER_SERVICE;

fn lacks(name: &str) -> ErrorBody {
    ErrorBody::new("unknown_method", format!("no action {name}"))
}

fn older() -> Stub {
    let mut stub = stub();
    for name in ["host.typed_list", "host.read_address", "remote.open_typed"] {
        stub.replies.insert(name.into(), Err(lacks(name)));
    }
    stub
}

#[test]
fn the_view_opens_anyway_and_says_one_quiet_line() {
    let mut app = opened_with(older());
    app.cx_reset_for_test();
    app.cx_asked(json!({"view": "manage"}), Err(lacks("connections.show")));
    assert!(app.connections_front());
    assert!(app.result.is_none(), "{:?}", app.result);
    let said = spoken_rows(&app);
    assert_eq!(said.iter().filter(|r| *r == OLDER_SERVICE).count(), 1);
    // What it lacks is answered at once: nothing is said to be unread or read again.
    assert!(!said.iter().any(|r| r.contains("no action")), "{said:#?}");
    // Once each time the view opened: nothing reads it again.
    assert_eq!(sent_named(&app, "host.typed_list").len(), 2);
    // Saved hosts work.
    select_host(&mut app, "h1");
    press_key(
        &mut app,
        primary_mod(),
        WinitKey::Named(NamedKey::Enter),
        None,
    );
    assert_eq!(sent_named(&app, "remote.open_session")[0]["host_id"], "h1");
}

#[test]
fn another_refusal_still_opens_nothing() {
    let mut app = opened_with(older());
    app.cx_reset_for_test();
    let refused = ErrorBody::new("busy", "the service is busy");
    app.cx_asked(json!({"view": "manage"}), Err(refused));
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn a_search_it_cannot_read_and_an_action_it_lacks_say_why() {
    let mut app = opened_with(older());
    app.cx_text("ops@new.example");
    assert!(!spoken_rows(&app).iter().any(|r| r.contains("no action")));
    app.fail(
        "host.typed_remove",
        "unknown_method",
        "no action host.typed_remove",
    );
    assert!(app.announcement_now().contains("older than this window"));
}
