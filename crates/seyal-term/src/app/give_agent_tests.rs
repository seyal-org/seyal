use super::*;

fn give() -> Give {
    Give {
        now: false,
        chosen: prepare("a\nb"),
        whole: None,
        new_kind: Some("generic".into()),
        repo: Some("/work".into()),
        origin: None,
    }
}

#[test]
fn control_and_hidden_characters_are_removed_and_tabs_become_spaces() {
    let l = prepare("ok\x1b[31m red\u{202E}x\u{200B}y\tz\r\nnext\x07");
    assert_eq!(l.kept, vec!["ok[31m redxy    z", "next"]);
    assert_eq!(l.cut, 0);
}

#[test]
fn text_over_the_budget_is_cut_at_a_line_and_the_cut_is_counted() {
    let text = (0..1000)
        .map(|i| format!("line {i:04}"))
        .collect::<Vec<_>>()
        .join("\n");
    let l = prepare(&text);
    assert_eq!(l.total, 1000);
    assert!(l.cut > 0 && l.kept.len() + l.cut == 1000);
    assert!(l.text(false).len() <= BUDGET);
    assert!(prepare("x".repeat(9000).as_str()).text(false).len() <= BUDGET);
}

#[test]
fn a_waiting_message_is_one_line() {
    let l = prepare("a\n\nb");
    assert_eq!(l.text(true), format!("a{BREAK}b"));
    assert_eq!(l.text(false), "a\n\nb");
}

#[test]
fn agents_offer_the_timing_their_state_allows() {
    let agents = json!([
        {"agent":"w","state":"working","kind":"k"},
        {"agent":"f","state":"idle"},
        {"agent":"u","state":"unknown"},
        {"agent":"q","state":"blocked"},
        {"agent":"x","state":"failed"},
    ]);
    let c = agent_choices(&agents, &give());
    let t = |n: &str| {
        let c = c.iter().find(|c| c.label == n).unwrap();
        (
            serde_json::from_str::<Value>(&c.value).unwrap()["t"]
                .as_str()
                .unwrap()
                .to_owned(),
            c.disabled,
        )
    };
    assert_eq!(t("w"), ("working".into(), false));
    assert_eq!(t("f"), ("now".into(), false));
    assert_eq!(t("u"), ("now".into(), false));
    assert_eq!(t("q"), ("asking".into(), false));
    assert!(t("x").1);
    assert_eq!(c.last().unwrap().label, "New agent");
    assert!(!c.last().unwrap().disabled);
}

#[test]
fn new_agent_needs_a_repository() {
    let mut g = give();
    g.repo = None;
    assert!(agent_choices(&json!([]), &g).last().unwrap().disabled);
}

fn card(agents: Value, g: Give) -> Form {
    let choices = agent_choices(&agents, &g);
    let mut lines = Field::new(
        "lines",
        "Lines",
        Control::Multiline {
            max_bytes: 6000,
            rows: 5,
        },
    );
    lines.read_only = true;
    let mut agent = Field::new("agent", "Give it to", Control::Pick(choices));
    agent.index = 0;
    let mut f = Form::new("agent.queue_reply", "t", "s", vec![lines, agent]);
    f.kind = Kind::Give(Box::new(g));
    changed(&mut f);
    f
}

#[test]
fn the_card_shows_the_text_that_is_sent_and_the_buttons_follow_the_agent() {
    let mut f = card(json!([{"agent":"w","state":"working"}]), give());
    assert_eq!(f.fields[0].text, format!("a{BREAK}b"));
    assert_eq!(f.submit, "Send When Done");
    assert_eq!(f.also.as_deref(), Some("Send Now"));
    let mut f2 = card(json!([{"agent":"i","state":"idle"}]), give());
    assert_eq!(f2.fields[0].text, "a\nb");
    assert_eq!((f2.submit.as_str(), f2.also.is_none()), ("Send Now", true));
    f2.fields[0].text.clear();
    assert!(!f2.fields[0].accepts_text(), "read only");
    f.fields[1].index = 1;
    changed(&mut f);
    assert_eq!(f.submit, "Start Agent");
}

#[test]
fn a_marked_pane_names_its_server() {
    let mut g = give();
    g.origin = Some("These lines come from orders-db (marked prod) and go to a local agent".into());
    let f = card(json!([]), g);
    assert!(f.fields[0].help.as_deref().unwrap().contains("orders-db"));
}

#[test]
fn the_card_gives_to_a_real_agent_through_the_typed_actions() {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(0);
    app.rt
        .call(
            "agent.start",
            json!({"name":"taker","kind":"generic","placement":"tab","argv":["/bin/cat"]}),
        )
        .unwrap();
    app.open_give(prepare("one\ntwo\x1b[2J"), None);
    let mut form = app.form.clone().expect("the card is open");
    assert_eq!(app.overlay, Overlay::Palette);
    assert!(!form.fields[0].text.contains('\x1b'));
    let at = form.fields.iter().position(|f| f.key == "agent").unwrap();
    let taker = form.fields[at]
        .options()
        .iter()
        .position(|c| c.label == "taker")
        .expect("listed");
    form.fields[at].index = taker;
    app.form = Some(form.clone());
    app.give_run(form);
    assert!(
        app.form.is_none(),
        "{:?}",
        app.form
            .as_ref()
            .map(|f| f.fields.iter().map(|f| f.error.clone()).collect::<Vec<_>>())
    );
}
