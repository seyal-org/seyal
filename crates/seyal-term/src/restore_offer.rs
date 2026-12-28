//! The one-time question after a restart (#147): "Restored 4 tabs. 2 programs can be resumed."
//! Each program that ended with the restart and has a valid resume record gets its own card, one
//! after the other, so the choice is made per program. Resume runs only the explicit
//! `resume.run {record, session, confirm: true}` the person accepted; Cancel on any card ends the
//! sequence and nothing else runs (the pane keeps its fresh shell). No program is ever started
//! because of what its terminal output said.
//!
//! Pure decisions and words, built from Core's replies; the window shows the cards.

use serde_json::{Value, json};

use super::confirm::{Confirm, Rich};
use super::confirm_generic::clean;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub record: String,
    pub session: String,
    /// The program's name (the last part of its path), for the card's words.
    pub program: String,
    pub folder: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Offer {
    pub tabs: usize,
    pub items: Vec<Item>,
}

/// Reads the offer from `session.list` (continuity), `resume.list` and `restore.summary`.
/// `still_unavailable` says whether the window still shows a restored strip for the session: a
/// pane the person already typed into is not offered again. None when there is nothing to decide.
pub(crate) fn build(
    summary: &Value,
    sessions: &Value,
    records: &Value,
    still_unavailable: &dyn Fn(&str) -> bool,
) -> Option<Offer> {
    let mut items = vec![];
    let mut seen = std::collections::HashSet::new();
    for r in records.as_array().into_iter().flatten() {
        let (Some(record), Some(session)) = (r["record"].as_str(), r["session"].as_str()) else {
            continue;
        };
        let unavailable = sessions
            .as_array()
            .into_iter()
            .flatten()
            .any(|s| s["session"] == session && s["continuity"] == "agent_unavailable");
        if r["expired"] == true || !unavailable || !still_unavailable(session) {
            continue;
        }
        // One offer per pane: the first valid record, never two programs into one shell.
        if !seen.insert(session.to_owned()) {
            continue;
        }
        let program = r["argv"][0]
            .as_str()
            .map(|a| a.rsplit('/').next().unwrap_or(a))
            .unwrap_or("program");
        items.push(Item {
            record: record.to_owned(),
            session: session.to_owned(),
            program: clean(program),
            folder: clean(r["cwd"].as_str().unwrap_or("")),
        });
    }
    (!items.is_empty()).then(|| Offer {
        tabs: summary["tabs"].as_u64().unwrap_or(0) as usize,
        items,
    })
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The sentence that opens the first card.
pub(crate) fn headline(offer: &Offer) -> String {
    format!(
        "Restored {}. {} can be resumed.",
        plural(offer.tabs, "tab", "tabs"),
        plural(offer.items.len(), "program", "programs")
    )
}

/// The card for the `index`th program. Accepting is `resume.run`; Cancel runs nothing.
pub(crate) fn card(offer: &Offer, index: usize) -> Option<Confirm> {
    let item = offer.items.get(index)?;
    let n = offer.items.len();
    let explanation =
        "This pane opened a fresh shell. Resume starts the saved program in its original folder.";
    let lead = if index == 0 {
        format!("{} {explanation}", headline(offer))
    } else {
        explanation.to_owned()
    };
    let mut rows = vec![("Program".to_owned(), item.program.clone())];
    if !item.folder.is_empty() {
        rows.push(("Folder".to_owned(), item.folder.clone()));
    }
    rows.push(("Item".to_owned(), format!("{} of {n}", index + 1)));
    Some(Confirm {
        title: format!("Resume {}?", item.program),
        subject: item.program.clone(),
        detail: lead.clone(),
        agents: None,
        action: "resume.run".to_owned(),
        params: json!({"record": item.record, "session": item.session}),
        label: "Resume".to_owned(),
        focus: 0,
        remember: None,
        dont_ask: false,
        confirm_value: Some(json!(true)),
        rich: Some(Rich {
            lead,
            rows,
            note: Some(
                "Resume replaces the shell now in that pane with the program, so anything running in it ends. Cancel leaves the pane as it is and stops these questions."
                    .to_owned(),
            ),
            typed: None,
            review: None,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn records() -> Value {
        json!([
            {"record": "r1", "session": "s1", "argv": ["/usr/bin/tool", "--x"], "cwd": "/work/a", "expired": false},
            {"record": "r2", "session": "s2", "argv": ["/usr/bin/old"], "cwd": "/work/b", "expired": true},
            {"record": "r3", "session": "s3", "argv": ["/usr/bin/live"], "cwd": "/work/c", "expired": false},
            {"record": "r4", "session": "s1", "argv": ["/usr/bin/second"], "cwd": "/work/a", "expired": false},
            {"record": "r5", "session": "s4", "argv": ["/usr/bin/typed"], "cwd": "/work/d", "expired": false}
        ])
    }

    fn sessions() -> Value {
        json!([
            {"session": "s1", "continuity": "agent_unavailable"},
            {"session": "s2", "continuity": "agent_unavailable"},
            {"session": "s3", "continuity": "live"},
            {"session": "s4", "continuity": "agent_unavailable"}
        ])
    }

    #[test]
    fn only_unexpired_records_for_panes_still_unavailable_are_offered_once_per_pane() {
        let summary = json!({"tabs": 4});
        let offer = build(&summary, &sessions(), &records(), &|s| s != "s4").unwrap();
        assert_eq!(offer.tabs, 4);
        assert_eq!(offer.items.len(), 1, "{offer:?}");
        assert_eq!(offer.items[0].record, "r1");
        assert_eq!(offer.items[0].program, "tool");
    }

    #[test]
    fn nothing_to_resume_means_no_card() {
        assert!(build(&json!({"tabs": 2}), &json!([]), &json!([]), &|_| true).is_none());
        let live = json!([{"session": "s1", "continuity": "live"}]);
        assert!(build(&json!({"tabs": 2}), &live, &records(), &|_| true).is_none());
    }

    #[test]
    fn the_card_says_what_happened_and_resume_is_explicit_and_cancel_runs_nothing() {
        let two = Offer {
            tabs: 4,
            items: vec![
                Item {
                    record: "r1".into(),
                    session: "s1".into(),
                    program: "tool".into(),
                    folder: "/work/a".into(),
                },
                Item {
                    record: "r5".into(),
                    session: "s5".into(),
                    program: "other".into(),
                    folder: String::new(),
                },
            ],
        };
        assert_eq!(
            headline(&two),
            "Restored 4 tabs. 2 programs can be resumed."
        );
        let first = card(&two, 0).unwrap();
        assert_eq!(first.action, "resume.run");
        assert_eq!(
            first.accepted_params(),
            json!({"record": "r1", "session": "s1", "confirm": true})
        );
        // Cancel is the card's default focus, so a stray Enter never starts anything.
        assert_eq!(first.focus, 0);
        let lead = first.rich.as_ref().unwrap().lead.clone();
        assert!(
            lead.contains("This pane opened a fresh shell") && lead.contains("saved program"),
            "{lead}"
        );
        assert!(
            first
                .rich
                .as_ref()
                .unwrap()
                .note
                .as_ref()
                .unwrap()
                .contains("Cancel")
        );
        let second = card(&two, 1).unwrap();
        assert!(
            second
                .rich
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .any(|(k, v)| k == "Item" && v == "2 of 2")
        );
        assert!(card(&two, 2).is_none());
    }

    #[test]
    fn program_names_from_records_are_cleaned_of_control_characters() {
        let records = json!([{"record": "r", "session": "s1", "argv": ["/bin/ev\u{202e}il\u{1b}[31m"], "cwd": "/w", "expired": false}]);
        let offer = build(&json!({"tabs": 1}), &sessions(), &records, &|_| true).unwrap();
        assert!(
            !offer.items[0].program.contains(['\u{202e}', '\u{1b}']),
            "{:?}",
            offer.items[0].program
        );
    }
}
