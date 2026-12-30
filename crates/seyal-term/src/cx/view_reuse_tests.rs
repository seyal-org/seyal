//! The Connections view's Recent page goes to an unsaved host that is already open, too.

use super::*;

fn view(opened: Value) -> App {
    let stub = stub()
        .with("host.typed_list", typed())
        .with("remote.open_typed", opened);
    app_at(1488, stub, recent())
}

#[test]
fn return_on_a_remembered_host_goes_to_its_open_pane() {
    let mut app = view(json!({"existing": ["p7"]}));
    named(&mut app, NamedKey::Enter);
    let asked = sent_named(&app, "remote.open_typed");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["reuse"], json!(true));
    assert_eq!(sent_named(&app, "pane.focus")[0]["pane"], json!("p7"));
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn a_chord_opens_a_remembered_host_anew() {
    for mods in [primary_mod(), ModifiersState::ALT] {
        let mut app = view(json!({"pane": "p2"}));
        press_key(&mut app, mods, WinitKey::Named(NamedKey::Enter), None);
        let asked = sent_named(&app, "remote.open_typed");
        assert_eq!(asked.len(), 1, "{mods:?}");
        assert!(asked[0].get("reuse").is_none());
    }
}
