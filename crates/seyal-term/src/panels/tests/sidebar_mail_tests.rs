use super::*;

#[test]
fn unread_mail_is_a_metadata_only_needs_you_bell_entry() {
    let rows = [
        json!({"type":"mail","agent":"ask","pane":"p2","session":"s2","run_id":"r2",
        "mail":{"unread_count":2,"unwoken_count":2,"last_unwoken_reason":"hook_event_only"}}),
    ];
    let entries = inbox_entries(&rows, &std::collections::HashMap::new());
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].group, Group::NeedsYou);
    assert_eq!(entries[0].title, "ask");
    assert!(entries[0].detail.contains("2 unread"));
    assert!(entries[0].detail.contains("Hook only"));
    assert_eq!(entries[0].primary, Act::Show);
    assert!(entries[0].evidence.contains("metadata"));
    assert!(!entries[0].detail.contains("body"));
}

#[test]
fn an_unwoken_mail_row_names_its_recipient_reason_and_only_opens_the_agent() {
    let rows = vec![json!({
        "type":"mail", "agent":"exact-recipient", "pane":"p-mail", "kind":"codex",
        "mail":{"unread_count":2,"unwoken_count":1,"last_unwoken_reason":"hook_event_only"}
    })];
    let entries = inbox_entries(&rows, &Default::default());
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].title, "exact-recipient");
    assert_eq!(entries[0].group, Group::NeedsYou);
    assert!(entries[0].detail.contains("2 unread"));
    assert!(entries[0].detail.contains("Hook only"));
    assert_eq!(entries[0].acts, [Act::Show]);
    assert_eq!(rows[0]["agent"], "exact-recipient");
    assert!(rows[0].get("body").is_none());
    let active = inbox_entries(
        &[json!({
            "agent":"worker", "state":"working", "pane":"p-work", "source":"observed",
            "mail":{"unread_count":1,"unwoken_count":1,"last_unwoken_reason":"off"}
        })],
        &Default::default(),
    );
    assert_eq!(active[0].group, Group::NeedsYou);
    assert!(active[0].detail.contains("Wake disabled"));

    let failed = inbox_entries(
        &[json!({
            "agent":"worker", "state":"failed", "pane":"p-work", "source":"observed",
            "mail":{"unread_count":1,"unwoken_count":1,"last_unwoken_reason":"off"}
        })],
        &Default::default(),
    );
    assert_eq!(failed[0].group, Group::NeedsYou);
    assert_eq!(failed[0].state, "failed");
    assert!(failed[0].detail.starts_with("Failed"));
}
