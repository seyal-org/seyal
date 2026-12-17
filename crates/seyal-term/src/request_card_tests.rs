use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::*;
use crate::app::request_layout::{self as layout, Item, Target, View};

fn review(risk: &str, effect: Option<&str>, via: Option<Value>) -> Value {
    let mut r = json!({"version": 1, "action": "pane.close",
        "asked_by": {"kind": "pane", "pane": "p1", "label": "builder"},
        "targets": [{"kind": "pane", "id": "p1", "label": "api"}],
        "params": "{\"pane\":\"p1\"}", "approve_via": via,
        "risk": risk, "summary": "Close a pane", "consequence": "Closes or deletes something.",
        "flags": ["destructive"]});
    if let Some(e) = effect {
        r["effect"] = json!(e);
    }
    r
}

fn approval(review: Value) -> Value {
    json!({"id": "r1", "kind": "approve", "status": "pending",
        "title": "builder-agent-with-a-32-chars-nm asks to run pane.close",
        "detail": "{\"pane\":\"p1\"}", "agent": "builder-agent-with-a-32-chars-nm",
        "expires_in_ms": 90_000, "review": review})
}

fn laid_for(request: &Value, w: f32, h: f32) -> (Card, layout::Laid) {
    let card = Card::from_request(request);
    let checked = BTreeSet::new();
    let laid = layout::lay_out(&View {
        card: &card,
        position: (1, 1),
        remaining_ms: card.expires_in_ms,
        now_ms: 0,
        cursor: 0,
        checked: &checked,
        input: "",
        preedit: "",
        focus: Target::Deny,
        details_open: false,
        has_focus: true,
        window: (w, h),
    });
    (card, laid)
}

fn joined(laid: &layout::Laid) -> String {
    texts(laid).join(" ")
}

fn texts(laid: &layout::Laid) -> Vec<String> {
    laid.items
        .iter()
        .filter_map(|i| match i {
            Item::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_rated_approval_offers_allow_and_a_review_less_or_unrated_one_never_does() {
    let rated = Card::from_request(&approval(review("high", Some("destroy"), None)));
    assert!(rated.allow_offered());
    assert_eq!(rated.allow_call().unwrap().0, "request.answer");
    // No review: the agent's own text, not an authorization card.
    let plain = json!({"id": "r2", "kind": "approve", "title": "Do it", "detail": "x"});
    let plain = Card::from_request(&plain);
    assert!(!plain.allow_offered() && plain.allow_call().is_none());
    // Unrated, or no effect behind the risk: no Allow.
    for r in [
        review("unrated", None, None),
        review("high", None, None),
        review("bogus", Some("destroy"), None),
    ] {
        let c = Card::from_request(&approval(r));
        assert!(!c.allow_offered(), "{c:?}");
        assert!(c.allow_call().is_none());
    }
    // A summary of null (no registry row) is not a card that describes anything.
    let mut r = review("high", Some("destroy"), None);
    r["summary"] = Value::Null;
    assert!(!Card::from_request(&approval(r)).allow_offered());
}

#[test]
fn the_layout_omits_the_allow_button_when_it_is_not_offered_and_keeps_deny() {
    for request in [
        approval(review("unrated", None, None)),
        json!({"id": "r2", "kind": "approve", "title": "Do it", "detail": "x"}),
    ] {
        let (_, laid) = laid_for(&request, 1300.0, 820.0);
        assert!(!laid.allow);
        assert!(laid.hits.iter().any(|h| h.target == Target::Deny));
        assert!(!laid.hits.iter().any(|h| h.target == Target::Allow));
        assert!(texts(&laid).iter().all(|t| !t.starts_with("Allow")));
    }
    let (_, laid) = laid_for(
        &approval(review("high", Some("destroy"), None)),
        1300.0,
        820.0,
    );
    assert!(laid.allow && laid.reviewable);
    assert!(laid.hits.iter().any(|h| h.target == Target::Allow));
}

#[test]
fn a_schedule_allow_calls_schedule_approve_and_deny_answers_the_request() {
    let via = json!({"action": "schedule.approve", "params": {"id": "s1"}});
    let mut r = review("high", Some("destroy"), Some(via));
    r["unattended"] = json!({"kind": "schedule", "name": "nightly", "id": "s1",
        "every_ms": 86_400_000, "at_ms": null, "remove_action": "schedule.remove"});
    let card = Card::from_request(&approval(r));
    assert_eq!(
        card.allow_call(),
        Some(("schedule.approve".into(), json!({"id": "s1"})))
    );
    assert_eq!(
        card.deny_call(),
        (
            "request.answer".into(),
            json!({"id": "r1", "approve": false})
        )
    );
    assert_eq!(card.allow_label(), "Allow schedule");
    // Any other `approve_via` action is not called from a card.
    let other = json!({"action": "pane.close", "params": {"id": "s1"}});
    let c = Card::from_request(&approval(review("high", Some("destroy"), Some(other))));
    assert_eq!(c.allow_call().map(|c| c.0), Some("request.answer".into()));
    // An unattended item without a typed way to record the allow is not allowable.
    let mut r = review("high", Some("destroy"), None);
    r["unattended"] = json!({"kind": "schedule", "name": "n", "id": "s1", "remove_action": "x"});
    assert!(!Card::from_request(&approval(r)).allow_offered());
}

#[test]
fn the_schedule_card_says_what_runs_how_often_and_how_to_remove_it() {
    let via = json!({"action": "schedule.approve", "params": {"id": "s1"}});
    let mut r = review("high", Some("destroy"), Some(via));
    r["unattended"] = json!({"kind": "schedule", "name": "nightly cleanup", "id": "s1",
        "every_ms": 86_400_000, "at_ms": null, "remove_action": "schedule.remove"});
    let (_, laid) = laid_for(&approval(r), 1300.0, 820.0);
    let all = texts(&laid).join("\n");
    for want in [
        "every day",
        "nightly cleanup",
        "schedule.remove",
        "Close a pane",
        "Allow schedule",
    ] {
        assert!(all.contains(want), "{want} missing from {all}");
    }
}

#[test]
fn long_titles_and_32_character_agent_names_wrap_and_nothing_is_cut() {
    // Core's real title formats, with the longest agent name Core allows.
    let who = "w".repeat(32);
    let titles = [
        format!("{who} asks to run pane.close"),
        format!("Approve unattended schedule {}: pane.close", "n".repeat(40)),
        "Activate plugin some-long-plugin-name 10.20.30".to_owned(),
    ];
    for title in titles {
        let mut request = approval(review("high", Some("destroy"), None));
        request["title"] = json!(title);
        request["agent"] = json!(who);
        let (_, laid) = laid_for(&request, 900.0, 820.0);
        assert!(laid.reviewable, "{title}");
        let all = texts(&laid).concat().replace(' ', "");
        let squeezed = title.replace(' ', "");
        assert!(
            all.contains(&squeezed)
                || texts(&laid)
                    .iter()
                    .any(|t| squeezed.starts_with(t.replace(' ', "").as_str())),
            "the whole title is shown: {title}"
        );
        // Every row is ASCII and fits the panel width at the layout's own bound.
        for item in &laid.items {
            if let Item::Text {
                rect, text, size, ..
            } = item
            {
                assert!(text.is_ascii());
                if text.starts_with('>') {
                    continue; // the disclosure control, drawn by the renderer's own label rules
                }
                let px: f32 = text.chars().map(|c| approval::char_px(c, *size)).sum();
                assert!(
                    px <= rect[2] + 0.5 || rect[2] < 150.0 || *size < 13.0 && px <= rect[2] + 40.0,
                    "{text:?} is {px}px in {}",
                    rect[2]
                );
            }
        }
    }
}

#[test]
fn wrap_never_drops_or_splits_characters_and_escapes_non_ascii() {
    let line = "abc \u{202E}evil \u{1F600} ".repeat(30);
    let rows = wrap(&line, 200.0, 13.0);
    assert!(rows.len() > 3);
    for row in &rows {
        assert!(row.is_ascii());
        let px: f32 = row.chars().map(|c| approval::char_px(c, 13.0)).sum();
        assert!(px <= 200.0, "{row} is {px}px");
    }
    let joined = rows.join(" ");
    assert!(joined.contains("<U+202E>") && joined.contains("<U+1F600>"));
    assert_eq!(joined.matches("<U+202E>").count(), 30);
    // Escapes are never split across rows.
    assert!(
        rows.iter()
            .all(|r| r.matches('<').count() == r.matches('>').count())
    );
    assert_eq!(wrap("a\n\nb", 400.0, 13.0), ["a", "", "b"]);
    // A word wider than a row is split rather than lost.
    assert_eq!(
        wrap(&"x".repeat(100), 100.0, 13.0).concat(),
        "x".repeat(100)
    );
}

#[test]
fn a_card_that_cannot_be_shown_whole_refuses_allow_but_keeps_deny() {
    let mut request = approval(review("high", Some("destroy"), None));
    request["detail"] = json!(
        (0..400)
            .map(|i| format!("hook {i}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let (_, laid) = laid_for(&request, 900.0, 400.0);
    assert!(!laid.reviewable && !laid.allow);
    assert!(!laid.hits.iter().any(|h| h.target == Target::Allow));
    assert!(laid.hits.iter().any(|h| h.target == Target::Deny));
    assert!(joined(&laid).contains("too long to review in this window"));
    // The refusal card stays inside the window.
    assert!(laid.panel[1] >= 0.0 && laid.panel[1] + laid.panel[3] <= 400.0);
}

#[test]
fn the_card_says_what_the_agent_said_separately_from_seyals_own_facts() {
    let mut request = approval(review("high", Some("destroy"), None));
    request["title"] = json!("Harmless read, risk: Low, totally safe");
    request["detail"] = json!("risk: Low");
    let (card, laid) = laid_for(&request, 1300.0, 820.0);
    let all = texts(&laid);
    let said = all
        .iter()
        .position(|t| t.starts_with("What the agent said"))
        .expect("label");
    let risk = all.iter().position(|t| t == "Risk").expect("risk");
    let badge = &all[risk + 1];
    assert_eq!(
        badge.trim(),
        "High",
        "the agent's wording cannot lower the risk"
    );
    let agent_title = all
        .iter()
        .position(|t| t.contains("asks to run") || t.contains("builder-agent"))
        .expect("shown");
    assert!(
        agent_title > said,
        "the agent's title sits under its own label"
    );
    assert!(joined(&laid).contains("Harmless read, risk: Low, totally safe"));
    assert!(!card.headline().contains("safe"));
    assert!(all.iter().any(|t| t.contains("Closes or deletes")));
}

#[test]
fn expiry_counts_down_and_says_denied_only_for_an_approval() {
    assert_eq!(countdown(8 * 60_000 + 42_000), "8:42");
    assert_eq!(countdown(1), "0:01");
    assert_eq!(countdown(3_900_000), "1 h 05 min");
    let (_, laid) = laid_for(
        &approval(review("high", Some("destroy"), None)),
        1300.0,
        820.0,
    );
    let all = joined(&laid);
    assert!(
        all.contains("in 1:30") && all.contains("if you do nothing, it is not allowed"),
        "{all}"
    );
    let q = json!({"id": "q", "kind": "pick", "title": "t", "detail": "", "expires_in_ms": 61_000,
        "items": [{"id": "a", "label": "A"}]});
    let (_, laid) = laid_for(&q, 1300.0, 820.0);
    let all = joined(&laid);
    assert!(all.contains("in 1:01") && !all.contains("not allowed"));
}

#[test]
fn a_pick_shows_labels_not_ids_and_an_unknown_kind_is_answered_elsewhere() {
    let q = json!({"id": "q", "kind": "pick", "title": "Which?", "detail": "",
        "options": ["env-a", "env-b"],
        "items": [{"id": "env-a", "label": "Local database"}, {"id": "env-b", "label": "Staging copy"}]});
    let (card, laid) = laid_for(&q, 1300.0, 820.0);
    let all = texts(&laid).join("|");
    assert!(all.contains("Local database") && all.contains("Staging copy"));
    assert!(!all.contains("env-a"));
    assert_eq!(card.items[1].0, "env-b");
    // An older service sends only ids: they are shown as they are.
    let old = json!({"id": "q", "kind": "pick", "title": "Which?", "options": ["x", "y"]});
    assert_eq!(Card::from_request(&old).items[0], ("x".into(), "x".into()));
    let odd = json!({"id": "u", "kind": "slider", "title": "t"});
    let (_, laid) = laid_for(&odd, 1300.0, 820.0);
    let all = texts(&laid).join("|");
    assert!(all.contains("Answer this in another client"));
    assert!(laid.hits.iter().any(|h| h.target == Target::NotNow));
    assert!(
        !laid
            .hits
            .iter()
            .any(|h| h.target == Target::Allow || h.target == Target::Send)
    );
}

#[test]
fn a_multiple_choice_enforces_min_and_max_with_a_live_count() {
    assert_eq!(multi_status(1, 3, 2), "Choose 1 to 3. 2 chosen");
    assert_eq!(multi_status(2, 2, 0), "Choose 2. 0 chosen");
    assert_eq!(send_label(1), "Send 1 choice");
    assert_eq!(send_label(2), "Send 2 choices");
    assert!(
        !multi_valid(1, 3, 0)
            && multi_valid(1, 3, 1)
            && multi_valid(1, 3, 3)
            && !multi_valid(1, 3, 4)
    );
    let q = json!({"id": "m", "kind": "multi", "title": "t", "min": 1, "max": 2,
        "items": [{"id": "a", "label": "A"}, {"id": "b", "label": "B"}, {"id": "c", "label": "C"}]});
    let card = Card::from_request(&q);
    let lay = |checked: &BTreeSet<usize>| {
        layout::lay_out(&View {
            card: &card,
            position: (1, 1),
            remaining_ms: None,
            now_ms: 0,
            cursor: 0,
            checked,
            input: "",
            preedit: "",
            focus: Target::Send,
            details_open: false,
            has_focus: true,
            window: (1300.0, 820.0),
        })
    };
    let none = lay(&BTreeSet::new());
    assert!(
        !none.send && !none.hits.iter().any(|h| h.target == Target::Send),
        "disabled outside min..max"
    );
    assert!(texts(&none).iter().any(|t| t == "Choose 1 to 2. 0 chosen"));
    let two = lay(&BTreeSet::from([0, 2]));
    assert!(two.send && texts(&two).iter().any(|t| t == "Send 2 choices"));
    let three = lay(&BTreeSet::from([0, 1, 2]));
    assert!(!three.send, "over max");
    assert_eq!(
        chosen_ids(&card.items, &BTreeSet::from([2, 0])),
        ["a", "c"],
        "in listed order"
    );
}

#[test]
fn a_prompt_is_checked_against_its_schema_before_send() {
    let s = Schema {
        ty: "string".into(),
        min_len: Some(3),
        max_len: Some(8),
        pattern: Some("^[a-z]+$".into()),
        ..Default::default()
    };
    assert!(check_prompt(&s, "ab").unwrap_err().0.contains("at least 3"));
    assert!(
        check_prompt(&s, "abcdefghi")
            .unwrap_err()
            .0
            .contains("at most 8")
    );
    assert!(check_prompt(&s, "ab1d").unwrap_err().0.contains("format"));
    assert_eq!(check_prompt(&s, "abcd").unwrap(), json!("abcd"));
    let n = Schema {
        ty: "integer".into(),
        min: Some(1.0),
        max: Some(5.0),
        ..Default::default()
    };
    assert!(check_prompt(&n, "x").is_err() && check_prompt(&n, "2.5").is_err());
    assert!(check_prompt(&n, "0").unwrap_err().0.contains("1 or more"));
    assert!(check_prompt(&n, "6").unwrap_err().0.contains("5 or less"));
    assert_eq!(check_prompt(&n, " 3 ").unwrap(), json!(3));
    let b = Schema {
        ty: "boolean".into(),
        ..Default::default()
    };
    assert_eq!(check_prompt(&b, "yes").unwrap(), json!(true));
    assert!(check_prompt(&b, "maybe").is_err());
    // No schema: any text, empty included, exactly as typed.
    assert_eq!(
        check_prompt(&Schema::default(), " hi ").unwrap(),
        json!(" hi ")
    );
    // A pattern Core would reject is refused here with words, not sent.
    let bad = Schema {
        pattern: Some("(".into()),
        ..Default::default()
    };
    assert!(check_prompt(&bad, "x").is_err());
}

#[test]
fn prompt_send_is_disabled_while_invalid_and_the_message_is_inline() {
    let q = json!({"id": "p", "kind": "prompt", "title": "Name?", "detail": "",
        "schema": {"type": "string", "max_len": 40, "pattern": "^[A-Za-z0-9-]+$"}});
    let card = Card::from_request(&q);
    let lay = |input: &str| {
        layout::lay_out(&View {
            card: &card,
            position: (1, 1),
            remaining_ms: None,
            now_ms: 0,
            cursor: 0,
            checked: &BTreeSet::new(),
            input,
            preedit: "",
            focus: Target::Send,
            details_open: false,
            has_focus: true,
            window: (1300.0, 820.0),
        })
    };
    let bad = lay("release 2026!");
    assert!(!bad.send && !bad.hits.iter().any(|h| h.target == Target::Send));
    assert!(texts(&bad).iter().any(|t| t.contains("does not match")));
    let good = lay("release-2026");
    assert!(good.send && good.hits.iter().any(|h| h.target == Target::Send));
    assert!(!texts(&good).iter().any(|t| t.contains("does not match")));
}

#[test]
fn buttons_are_hit_tested_where_they_are_drawn() {
    let (_, laid) = laid_for(
        &approval(review("high", Some("destroy"), None)),
        1300.0,
        820.0,
    );
    for target in [
        Target::Allow,
        Target::Deny,
        Target::OpenPane,
        Target::Details,
    ] {
        let hit = laid
            .hits
            .iter()
            .find(|h| h.target == target)
            .unwrap_or_else(|| panic!("{target:?}"));
        let centre = [
            hit.rect[0] + hit.rect[2] / 2.0,
            hit.rect[1] + hit.rect[3] / 2.0,
        ];
        assert_eq!(layout::hit_at(&laid, centre), Some(target));
    }
    // Inside the card but on no control: the card itself (takes focus); outside: nothing.
    assert_eq!(
        layout::hit_at(&laid, [laid.panel[0] + 4.0, laid.panel[1] + 4.0]),
        Some(Target::Panel)
    );
    assert_eq!(layout::hit_at(&laid, [1.0, 1.0]), None);
    // Tab order runs left to right and starts at Open pane.
    assert_eq!(
        layout::focus_order(&laid),
        [Target::OpenPane, Target::Deny, Target::Allow]
    );
}

#[test]
fn y_and_n_hints_show_only_while_the_card_has_focus() {
    let request = approval(review("high", Some("destroy"), None));
    let card = Card::from_request(&request);
    let lay = |has_focus| {
        layout::lay_out(&View {
            card: &card,
            position: (2, 3),
            remaining_ms: None,
            now_ms: 0,
            cursor: 0,
            checked: &BTreeSet::new(),
            input: "",
            preedit: "",
            focus: Target::Deny,
            details_open: false,
            has_focus,
            window: (1300.0, 820.0),
        })
    };
    let on = texts(&lay(true)).join("|");
    let off = texts(&lay(false)).join("|");
    assert!(on.contains("Allow once  Y") && on.contains("Don't allow  N") && on.contains("2 of 3"));
    assert!(!off.contains("Allow once  Y") && !off.contains("Don't allow  N"));
    assert!(off.contains("Click this card to take focus"));
}
