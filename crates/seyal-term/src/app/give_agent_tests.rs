use super::*;

fn give() -> Give {
    Give {
        now: false,
        chosen: prepare("a\nb"),
        whole: None,
        new_kinds: vec!["generic".into()],
        repo: Some("/work".into()),
        origin: None,
        unsent: None,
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
    assert_eq!(c.last().unwrap().label, "New generic");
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

#[test]
fn from_a_pane_labelled_prod_the_card_names_the_server() {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(1);
    let pane = app.focused.clone();
    let rows = panels::pane_rows(&json!({"rows":[{
        "pane": pane, "tab": "t", "workspace": "w", "title": "orders",
        "host": "ops@db.example.com",
        "environment": {"name": "prod", "protected": true}
    }]}));
    app.panels.replace_pane_rows(rows);
    app.open_give(prepare("error: x"), None);
    let help = app.form.as_ref().unwrap().fields[0].help.clone().unwrap();
    assert!(
        help.contains("ops@db.example.com") && help.contains("prod"),
        "{help}"
    );
    assert!(help.contains("local agent"), "{help}");
}

#[test]
fn a_new_agent_starts_in_its_own_copy_of_a_real_repository() {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(1);
    app.call(
        "agent.manifest_load",
        json!({"json": r#"{"version":1,"kinds":{"standin":{"command":["/bin/cat"],"process_names":["cat"],"identify":["standin"]}}}"#}),
    );
    let dir = crate::test_support::root().join(format!("seyal-give-{}", std::process::id()));
    let _ = crate::test_support::remove_own(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .current_dir(&dir)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    git(&["init", "-q"]);
    std::fs::write(dir.join("f"), "x").unwrap();
    git(&["add", "f"]);
    git(&["commit", "-q", "-m", "init"]);
    let repo = dir.canonicalize().unwrap().to_string_lossy().into_owned();
    app.open_give(prepare("boom\nat line 3"), None);
    let mut form = app.form.clone().unwrap();
    // A stand-in agent kind: the generic kind with a program that only reads.
    let Kind::Give(give) = &mut form.kind else {
        panic!()
    };
    give.repo = Some(repo.clone());
    give.new_kinds = vec!["standin".into()];
    let choices = agent_choices(&json!([]), give);
    let at = form.fields.iter().position(|f| f.key == "agent").unwrap();
    let last = choices.len() - 1;
    assert_eq!(
        choices[last].label, "New standin",
        "the row names the agent"
    );
    form.fields[at].control = Control::Pick(choices);
    form.fields[at].index = last;
    app.form = Some(form.clone());
    app.give_run(form);
    let errors = app.form.as_ref().map(|f| {
        f.fields
            .iter()
            .filter_map(|f| f.error.clone())
            .collect::<Vec<_>>()
    });
    let listed = app.call("worktree.list", json!({"repo": repo}));
    let copies = listed["worktrees"].as_array().map_or(0, Vec::len);
    let _ = crate::test_support::remove_own(&dir);
    assert!(app.form.is_none(), "{errors:?}");
    assert!(copies >= 2, "its own copy exists: {listed}");
}

#[test]
fn every_invisible_character_of_core_is_removed() {
    let hidden = "a\u{00AD}b\u{061C}c\u{180E}d\u{2028}e\u{E0041}f\u{E0100}g\u{200B}h\u{202E}i";
    assert_eq!(prepare(hidden).kept, vec!["abcdefghi"]);
    assert_eq!(
        prepare("see https://user:pw@example.com/x").kept,
        vec!["see https://***@example.com/x"]
    );
}

#[test]
fn an_agent_that_changed_since_the_card_was_made_gets_nothing() {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(1);
    app.rt
        .call(
            "agent.start",
            json!({"name":"shifty","kind":"generic","placement":"tab","argv":["/bin/cat"]}),
        )
        .unwrap();
    app.open_give(prepare("one"), None);
    let mut form = app.form.clone().unwrap();
    let at = form.fields.iter().position(|f| f.key == "agent").unwrap();
    let Control::Pick(options) = &mut form.fields[at].control else {
        panic!()
    };
    let shifty = options.iter().position(|c| c.label == "shifty").unwrap();
    // The card was made for another run of that name.
    let mut stale: Value = serde_json::from_str(&options[shifty].value).unwrap();
    stale["run_id"] = json!("an-older-run");
    options[shifty].value = stale.to_string();
    form.fields[at].index = shifty;
    app.form = Some(form.clone());
    app.give_run(form);
    let open = app.form.as_ref().expect("the card stays");
    assert!(
        open.fields[at]
            .error
            .as_deref()
            .unwrap()
            .contains("changed")
    );
    let queued = app.call("agent.queue_list", json!({"agent":"shifty"}));
    assert_eq!(queued["items"].as_array().map_or(0, Vec::len), 0);
    let picked = open.fields[at].picked().unwrap();
    assert!(
        !picked.value.contains("an-older-run"),
        "refreshed to the live run"
    );
}

#[test]
fn working_agents_come_first_and_the_free_one_is_chosen_unless_the_lines_are_from_an_agent() {
    let agents = json!([
        {"agent":"free","state":"idle"},
        {"agent":"busy","state":"working"},
        {"agent":"asks","state":"blocked"},
        {"agent":"gone","state":"failed"},
    ]);
    let c = agent_choices(&agents, &give());
    let names: Vec<&str> = c.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(&names[..4], ["busy", "asks", "free", "gone"]);
    // The free one is chosen; the agent the lines come from is chosen instead when it can take them.
    assert_eq!(c[first_pick(&c, None)].label, "free");
    assert_eq!(c[first_pick(&c, Some("busy"))].label, "busy");
    assert_eq!(
        c[first_pick(&c, Some("gone"))].label,
        "free",
        "it cannot take them"
    );
}

#[test]
fn the_read_only_lines_field_has_no_optional_beside_it() {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(1);
    app.open_give(prepare("a\nb"), None);
    let form = app.form.as_ref().unwrap();
    let lines = form.fields.iter().find(|f| f.key == "lines").unwrap();
    assert!(lines.read_only && !lines.optional);
    let say = form.fields.iter().find(|f| f.key == "say").unwrap();
    assert!(say.optional);
}

#[test]
fn the_right_click_menu_of_the_terminal_offers_give_to_agent_beside_copy() {
    use panels::SidebarMenuAction::*;
    let (mut app, tabs) = super::ui_tests::app_with_real_tabs(1);
    let pane = super::ui_tests::pane_of_tab(&app, &tabs[0]).unwrap();
    app.refresh_panels();
    app.show_sidebar_menu_in_text_for_test(&pane);
    let actions = app.panels.workspace_menu.as_ref().unwrap().actions.clone();
    let copy = actions.iter().position(|a| *a == CopySelection).unwrap();
    assert_eq!(actions[copy + 1], GiveToAgent);
}

#[test]
fn a_message_that_was_not_sent_is_erased_only_when_all_of_it_reached_an_agent_that_was_there() {
    let whole = give();
    assert!(whole_kept(&whole, Timing::Now));
    assert!(whole_kept(&whole, Timing::Working));
    // A new agent is given its prompt later: nothing was typed yet.
    assert!(!whole_kept(&whole, Timing::New));
    // A long message is cut to fit the card: the rest is not sent, so the message stays.
    let long = Give {
        chosen: prepare(&"word ".repeat(1000)),
        ..give()
    };
    assert!(long.chosen.cut > 0);
    assert!(!whole_kept(&long, Timing::Now));
}
