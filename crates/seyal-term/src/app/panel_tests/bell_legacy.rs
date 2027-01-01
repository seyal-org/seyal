use super::*;

#[test]
fn showing_an_agent_without_exact_pane_identity_keeps_the_inbox_open() {
    use crate::app::panels::Act;
    let (mut app, _) = app_with_real_tabs(1);
    let focused = app.focused.clone();
    app.overlay = Overlay::Bell;
    app.panels.bell = vec![json!({"agent":"worker","state":"working","pane":"old-pane"})];
    assert!(
        app.inbox_entries().is_empty(),
        "the working agent stays in the sidebar"
    );
    app.inbox_act(0, Act::Show);
    assert_eq!(app.overlay, Overlay::Bell);
    assert_eq!(app.focused, focused);
    assert_eq!(app.notices.open_errors(), 0);

    app.panels.bell[0]["state"] = json!("blocked");
    assert_eq!(
        app.inbox_entries().len(),
        1,
        "legacy input still needs attention"
    );
    app.inbox_act(0, Act::Show);
    assert_eq!(app.overlay, Overlay::Bell);
    assert_eq!(app.focused, focused);
    assert_eq!(app.notices.open_errors(), 1);
}

#[test]
fn bell_refresh_clears_mail_from_a_same_name_row_when_its_pane_changed() {
    let (mut app, _) = app_with_real_tabs(1);
    app.overlay = Overlay::Bell;
    app.panels.bell = vec![json!({
        "agent":"worker", "pane":"old-pane", "session":"s1", "run_id":"r1",
        "mail":{"unread_count":1,"unwoken_count":1}
    })];
    app.refresh_open_bell_mail(&json!([{
        "agent":"worker", "state":"working", "pane":"new-pane", "session":"s1", "run_id":"r1",
        "mail":{"unread_count":2,"unwoken_count":1,"last_unwoken_reason":"off"}
    }]));
    assert!(app.panels.bell[0]["mail"].is_null());
    let current = app
        .panels
        .bell
        .iter()
        .find(|row| row["type"] == "mail")
        .expect("the current pane gets a distinct mail row");
    assert_eq!(current["pane"], "new-pane");
    assert_eq!(current["mail"]["unread_count"], 2);
}

#[test]
fn a_failed_agent_counts_for_the_bell_after_the_blocked_ones() {
    let (mut app, _) = app_with_real_tabs(1);
    for name in ["broken", "waiting"] {
        app.call(
            "agent.start",
            json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
        );
    }
    app.call("agent.report", json!({"agent":"broken","state":"failed"}));
    app.call("agent.report", json!({"agent":"waiting","state":"blocked"}));
    app.refresh_agent_status();
    assert_eq!(
        app.attention_count(),
        1,
        "a failed agent is Done or Failed, not Needs you"
    );
    let names: Vec<String> = app
        .bell_items()
        .unwrap()
        .iter()
        .map(|a| a["agent"].as_str().unwrap_or("").to_owned())
        .collect();
    assert_eq!(names, ["waiting", "broken"]);
}
