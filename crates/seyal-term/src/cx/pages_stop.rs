//! Stopping a grant's access from the Agent Access page: the card that asks first, and what is
//! said after about panes the grant left open.

use super::*;

const CLOSE_PANES: &str = "connections.revoke_close_panes";

/// Says which panes the revoked grant's end left open, when the reply names any.
pub(super) fn said_kept(app: &mut App, reply: &Value) {
    let kept = reply["panes_kept"].as_array().map_or(0, Vec::len);
    if kept == 0 {
        return;
    }
    let words = if kept == 1 {
        "Access stopped. 1 pane it opened on a host is still open.".to_owned()
    } else {
        format!("Access stopped. {kept} panes it opened on hosts are still open.")
    };
    app.announce(words.clone());
    app.confirm(&words);
}

/// Asks before a grant is revoked: the person's press on the card is what revokes.
pub(super) fn ask_stop(app: &mut App, token: &str, label: &str) {
    // CONN-012: panes on hosts stay unless this setting closes them; its forwards close either way.
    let close = call(app, "settings.get", json!({"key": CLOSE_PANES}))
        .is_ok_and(|reply| reply["value"] == true);
    let panes = if close {
        "Panes it opened on hosts close too."
    } else {
        "Panes it opened on hosts stay open."
    };
    // The lead is one line of the card; what follows it goes below, a line each.
    let lead = "Its token stops working at once and its forwards close.".to_owned();
    let note = format!("{panes}\nA command already running on a host is not stopped.");
    let detail = format!("{lead} {}", note.replace('\n', " "));
    app.cx_keep_under();
    app.confirm = Some(Confirm {
        title: format!("Stop access for {label}?"),
        subject: String::new(),
        detail,
        agents: None,
        action: "token.revoke".to_owned(),
        params: json!({"token_id": token}),
        label: STOP.to_owned(),
        focus: 0,
        remember: None,
        dont_ask: false,
        confirm_value: None,
        rich: Some(Rich {
            lead,
            rows: Vec::new(),
            note: Some(note),
            typed: None,
            review: None,
        }),
    });
    app.set_overlay(Overlay::Confirm);
}
