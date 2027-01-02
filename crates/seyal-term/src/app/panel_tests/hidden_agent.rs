use super::*;

/// An agent with no pane in the layout answers `pane: null` and names the id held for it.
fn hidden_blocked() -> Value {
    json!({"agent":"w","state":"blocked","pane":null,"held_pane":"p7","session":"s7",
        "run_id":"r7"})
}

#[test]
fn an_open_inbox_keeps_the_row_and_the_number_of_a_hidden_blocked_agent() {
    let (mut app, _) = app_with_real_tabs(1);
    app.overlay = Overlay::Bell;
    let row = hidden_blocked();
    app.agents = json!([row]);
    app.panels.bell = vec![row.clone()];
    assert_eq!(app.attention_count(), 1);
    app.refresh_open_bell_mail(&json!([row]));
    assert_eq!(app.panels.bell.len(), 1, "{:?}", app.panels.bell);
    assert_eq!(app.panels.bell[0]["state"], "blocked");
    assert_eq!(app.inbox_entries().len(), 1);
    assert_eq!(app.attention_count(), 1, "the bell number stays");
}

#[test]
fn a_hidden_agents_unread_mail_keeps_its_row_in_the_inbox() {
    let (app, _) = app_with_real_tabs(1);
    app.call(
        "agent.start",
        json!({"name":"quiet","kind":"shell","argv":["/bin/sh","-c","sleep 30"]}),
    );
    let listed = app.call("agent.list", json!({}));
    let quiet = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["agent"] == "quiet")
        .unwrap();
    assert!(quiet["pane"].is_null(), "no pane of the layout: {quiet}");
    let held = quiet["held_pane"].as_str().unwrap().to_owned();
    app.call(
        "agent.mail_send",
        json!({"to":"quiet","body":"hello","subject":"hi"}),
    );
    let rows = app.bell_items().unwrap();
    let mail = rows
        .iter()
        .find(|r| r["type"] == "mail" && r["agent"] == "quiet")
        .unwrap_or_else(|| panic!("the mail row is gone: {rows:?}"));
    assert_eq!(mail["pane"], held.as_str());
}
