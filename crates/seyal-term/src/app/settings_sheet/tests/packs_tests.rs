//! The pack switches of Settings and the palette with a pack off. They run against the real
//! in-process Core (hermetic state), except the held-for-approval note, whose input is a
//! stand-in shaped like Core's `config.issues` rows.

use super::*;
use crate::app::settings_sheet::{Commit, packs};

/// The setting key and title of every pack, as Core's `packs.list` reports them.
fn pack_rows(app: &App) -> Vec<(String, String)> {
    app.call("packs.list", json!({}))["packs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["setting"].as_str().unwrap().to_owned(),
                p["title"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn pack_state(app: &App, key: &str) -> String {
    app.call("packs.list", json!({}))["packs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["setting"] == key)
        .unwrap()["state"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_switch_for_each_pack_comes_from_core_and_no_pack_is_named_in_the_window() {
    let mut app = open();
    let rows = pack_rows(&app);
    assert!(!rows.is_empty());
    for (key, title) in &rows {
        let s = sheet(&app).model.get(key).expect("a row for the pack");
        assert_eq!(s.ctl, model::Ctl::Toggle, "{key} is a switch");
        assert_eq!(&s.label, title, "{key} is titled as Core titles it");
        assert_eq!(s.card, "Packs");
        assert!(s.consent, "{key} is a consent key");
        assert!(s.is_on(), "every pack is on by default");
    }
    let page = page_texts(&mut app);
    for (_, title) in &rows {
        assert!(page.iter().any(|t| t == title), "{title} is drawn");
    }
}

#[test]
fn a_switch_moves_only_when_core_confirms_and_turning_on_asks_first() {
    let mut app = open();
    let (key, _) = pack_rows(&app).remove(0);
    // Off: nothing live, so Core accepts at once and the switch shows Core's answer.
    app.settings_activate(Target::Toggle(key.clone()));
    assert!(sheet(&app).popup.is_none(), "turning off needs no card");
    assert_eq!(value(&app, &key), "off");
    assert_eq!(pack_state(&app, &key), "off");
    assert!(!sheet(&app).model.get(&key).unwrap().is_on());
    // On: the card says what it means, and nothing changes until it is accepted.
    app.settings_activate(Target::Toggle(key.clone()));
    assert!(matches!(
        sheet(&app).popup,
        Some(Popup::Consent { stop: None, .. })
    ));
    assert_eq!(value(&app, &key), "off", "not on before the answer");
    // The card only asks (the row under the switch says what it means); Core's text is kept.
    assert!(
        texts(&app)
            .iter()
            .any(|t| t.contains("What it means is written under the setting"))
    );
    assert!(
        sheet(&app)
            .model
            .get(&key)
            .unwrap()
            .consequence
            .contains("Nothing is deleted")
    );
    app.settings_activate(Target::ConsentCancel);
    assert_eq!(value(&app, &key), "off");
    app.settings_activate(Target::Toggle(key.clone()));
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(value(&app, &key), "on");
    assert_eq!(pack_state(&app, &key), "idle");
}

#[test]
fn an_off_pack_row_says_what_turning_it_on_means_and_an_on_row_does_not() {
    let mut app = open();
    let (key, _) = pack_rows(&app).remove(0);
    let means = |app: &mut App| {
        page_texts(app)
            .iter()
            .filter(|t| t.starts_with("If you turn it on: Its actions work again"))
            .count()
    };
    // (Other switches on the page may say it too; only this pack's changes.)
    let on = means(&mut app);
    app.settings_activate(Target::Toggle(key));
    assert!(means(&mut app) > on);
}

#[test]
fn turning_a_running_pack_off_names_what_it_stops_and_changes_nothing_until_confirmed() {
    let mut app = open();
    let started = app.call("job.start", json!({"argv": ["/bin/sleep", "60"]}));
    let job = started["job"].as_str().expect("a job id").to_owned();
    app.settings_reload();
    let key = "packs.automation".to_owned();
    // The row says it is running work (from `packs.list`), before anything is asked.
    assert!(
        sheet(&app)
            .pack_note(&key)
            .is_some_and(|n| n.starts_with("Running now: 1 live object"))
    );
    app.settings_activate(Target::Toggle(key.clone()));
    let Some(Popup::Consent {
        stop: Some(text), ..
    }) = sheet(&app).popup.clone()
    else {
        panic!("Core asked for confirm, so the card opens");
    };
    assert!(text.contains(&job), "the card names the job: {text}");
    assert_eq!(value(&app, &key), "on", "nothing changed yet");
    assert_eq!(pack_state(&app, &key), "running");
    // Cancel keeps it running.
    app.settings_activate(Target::ConsentCancel);
    assert_eq!(value(&app, &key), "on");
    // Confirm: Core stops it and only then does the switch read off.
    app.settings_activate(Target::Toggle(key.clone()));
    app.settings_activate(Target::ConsentAccept);
    assert_eq!(value(&app, &key), "off");
    assert_eq!(pack_state(&app, &key), "off");
    assert!(sheet(&app).pack_note(&key).is_none());
}

#[test]
fn a_refusal_from_core_leaves_the_switch_and_is_shown_in_words() {
    let mut app = open();
    let (key, _) = pack_rows(&app).remove(0);
    // A caller without approval is what Core refuses; stand in for it by asking for a value
    // Core rejects outright.
    let outcome = app.settings_set_confirmed(&key, json!("sideways"));
    assert!(matches!(outcome, Commit::Rejected(_)), "{outcome:?}");
    assert_eq!(value(&app, &key), "on");
    assert!(
        sheet(&app)
            .notice
            .as_deref()
            .is_some_and(|n| n.starts_with("Could not change"))
    );
}

#[test]
fn a_change_held_for_approval_is_said_to_be_held_and_never_shown_as_made() {
    // Stand-in: the shape of Core's `config.issues` rows for a held consent change.
    let list = json!({"packs": [
        {"setting": "packs.remote", "state": "idle", "live_objects": 0, "locked": false},
        {"setting": "packs.browser", "state": "idle", "live_objects": 0, "locked": true},
    ]});
    let issues = json!({"issues": [
        {"line": 3, "field": "packs.remote", "source": "config.toml", "held": "approval",
         "request": "r7",
         "message": "held for approval: the config file sets \u{201c}Remote\u{201d} to off; the current value stays until it is approved (request r7)"},
        {"line": 0, "field": "ui.theme", "held": "approval", "message": "not a pack"},
    ]});
    let notes = packs::notes(&list, &issues);
    let held = &notes["packs.remote"];
    assert!(held.starts_with("Held for approval"), "{held}");
    assert!(held.contains("the current value stays until it is approved"));
    assert!(notes["packs.browser"].starts_with("Locked by an administrator"));
    assert!(!notes.contains_key("ui.theme"));
}

#[test]
fn a_declined_change_is_reported_and_live_objects_are_listed_without_trusting_ids() {
    let issues = json!({"issues": [
        {"line": 0, "field": "packs.review", "source": "", "held": "declined",
         "message": "not applied: you kept the current Review; the config file says off"},
    ]});
    let notes = packs::notes(&json!({"packs": []}), &issues);
    assert!(notes["packs.review"].starts_with("Not applied"));
    let list = json!({"packs": [{"setting": "packs.remote", "live": [
        {"kind": "ssh_master", "id": "h1"},
        {"kind": "forward", "id": "f\u{202e}2"},
        {"kind": "forward"},
    ]}]});
    let lines = packs::live_lines(&list, "packs.remote");
    assert_eq!(lines[0], "ssh master h1");
    assert!(!lines[1].contains('\u{202e}'), "{:?}", lines[1]);
    assert_eq!(lines[2], "forward");
    let text = packs::stop_text(&lines, 9);
    assert!(text.starts_with("Turning it off stops what it is running: ssh master h1"));
    assert!(text.ends_with("Its saved data is kept."));
    let many: Vec<String> = (0..8).map(|i| format!("job j{i}")).collect();
    assert!(packs::stop_text(&many, 8).contains("and 3 more"));
    assert!(packs::stop_text(&[], 2).contains("2 live objects"));
}

#[test]
fn the_status_note_and_the_switch_do_not_overlap_in_the_drawn_row() {
    let mut app = open();
    app.settings_sheet.as_mut().unwrap().pack_notes.insert(
        "packs.remote".into(),
        "Held for approval: the config file sets \u{201c}Remote\u{201d} to off; the current value stays until it is approved (request r7)".into(),
    );
    goto(&mut app, "General");
    scroll_to_end(&mut app);
    let built = app.settings_built().expect("sheet");
    assert!(
        built
            .parts
            .iter()
            .any(|(_, name, r)| *name == "status_note" && r[3] > 0.0)
    );
    for (i, (ra, pa, a)) in built.parts.iter().enumerate() {
        for (rb, pb, b) in built.parts.iter().skip(i + 1) {
            assert!(
                ra != rb || !overlaps(*a, *b),
                "{pa} and {pb} of row {ra} overlap"
            );
        }
    }
}
