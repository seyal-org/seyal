//! The two cards other parts ask for by name: install a key on a host, and test the sign-in.
//!
//! A stub until the cards themselves exist: it opens the host's Details in the Connections view
//! and keeps what was asked. A test runs `host.check` once for that press and says the outcome in
//! one line; a key install only opens the Details.

use serde_json::{Value, json};

use super::{App, Overlay, panels};

/// What a card is asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Card {
    InstallKey {
        host_id: String,
        key: Option<String>,
    },
    Test {
        host_id: String,
    },
}

impl App {
    /// Only ever from a person's press: a test signs in once.
    pub(in crate::app) fn cx_card(&mut self, card: Card) {
        let (Card::InstallKey { host_id, .. } | Card::Test { host_id }) = &card;
        let host_id = host_id.clone();
        if self.overlay != Overlay::ConnectionsView {
            self.cx_ask(json!({"view": "manage", "host_id": host_id, "tab": "details"}));
        }
        let test = matches!(card, Card::Test { .. });
        self.cx.card = Some(card);
        if test {
            self.hook_launch("host.check", json!({"host_id": host_id}));
        }
    }

    /// The answer of the test this window asked for. False when it asked for none.
    pub(in crate::app) fn card_answered(&mut self, name: &str, value: &Value) -> bool {
        if name != "host.check" || !matches!(self.cx.card, Some(Card::Test { .. })) {
            return false;
        }
        self.cx.card = None;
        let line = |v: &Value| panels::plain(v.as_str().unwrap_or(""), 200);
        if let Some(error) = value.get("error") {
            self.failed(
                "Couldn\u{2019}t test the connection",
                line(&error["message"]),
            );
        } else if value["ok"] == true {
            self.confirm(format!("Reached {}", line(&value["reached"]["host"])));
        } else {
            let step = value["checks"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|c| c["ok"] == false)
                .map(|c| line(&c["detail"]))
                .unwrap_or_default();
            self.failed("The test failed", step);
        }
        true
    }
}
