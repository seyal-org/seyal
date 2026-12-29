use super::*;

/// A lower-cased name finds its capitals in any script, a look-alike never its plain letter.
#[test]
fn folding_keeps_letters_apart_and_cases_together() {
    for (typed, name) in [
        ("ärger", "Ärger"),
        ("москва", "Москва"),
        ("σοφος", "ΣΟΦΟΣ"),
        ("σοφοσ", "Σοφος"),
        ("İstanbul", "İSTANBUL"),
    ] {
        assert_eq!(super::fold(typed), super::fold(name), "{typed}");
    }
    for (typed, name) in [("\u{212a}iosk", "kiosk"), ("istanbul", "İstanbul")] {
        assert_ne!(super::fold(typed), super::fold(name), "{typed}");
    }
}

#[test]
fn a_long_command_can_be_reviewed_and_edited_at_either_end() {
    let mut command = Field::new("argv", "Command", Control::Text);
    let argument = format!("{} λ", "two  spaces ".repeat(15));
    command.text = json!(["/bin/sh", argument]).to_string();
    command.hint = Some("[".into());
    let mut form = Form::new("recovery", "Recovery", "Save", vec![command]);
    assert_eq!(form.key(FormKey::Home), Outcome::Changed);
    assert_eq!(form.fields[0].caret(), 0);
    assert_eq!(form.key(FormKey::Right), Outcome::Changed);
    assert_eq!(form.fields[0].caret(), 1);
    assert_eq!(form.key(FormKey::End), Outcome::Changed);
    assert_eq!(form.fields[0].caret(), form.fields[0].text.len());
    form.key(FormKey::Left);
    form.key(FormKey::Left);
    form.key(FormKey::Backspace);
    form.key(FormKey::Text("界".into()));
    assert_eq!(
        form.values()["argv"],
        json!(["/bin/sh", argument.replace('λ', "界")])
    );
}

fn text_field(key: &str, optional: bool) -> Field {
    let mut f = Field::new(key, &key.to_uppercase(), Control::Text);
    f.optional = optional;
    f
}

fn typed(form: &mut Form, text: &str) {
    form.key(FormKey::Text(text.into()));
}

#[test]
fn tab_walks_the_fields_then_cancel_and_run_and_wraps() {
    let mut form = Form::new(
        "x.y",
        "T",
        "Run",
        vec![text_field("a", false), text_field("b", true)],
    );
    let mut seen = vec![form.focus];
    for _ in 0..4 {
        form.key(FormKey::Tab);
        seen.push(form.focus);
    }
    assert_eq!(seen, [0, 1, 2, 3, 0]);
    form.key(FormKey::BackTab);
    assert_eq!(form.focus, form.submit_stop());
}

#[test]
fn a_required_text_field_blocks_run_with_an_inline_error_and_focus() {
    let mut form = Form::new(
        "x.y",
        "T",
        "Run",
        vec![text_field("a", true), text_field("b", false)],
    );
    assert_eq!(form.key(FormKey::Enter), Outcome::Changed);
    assert_eq!(form.fields[1].error.as_deref(), Some("B is required."));
    assert_eq!(form.focus, 1);
    typed(&mut form, "go");
    assert_eq!(form.key(FormKey::Enter), Outcome::Submit);
    assert_eq!(form.values()["b"], "go");
    assert!(
        !form.values().contains_key("a"),
        "an empty optional field sends nothing"
    );
}

#[test]
fn escape_cancels_and_enter_on_cancel_cancels() {
    let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
    assert_eq!(form.key(FormKey::Escape), Outcome::Cancel);
    form.focus = form.cancel_stop();
    assert_eq!(form.key(FormKey::Enter), Outcome::Cancel);
}

#[test]
fn a_toggle_flips_with_space_and_sends_a_boolean() {
    let mut form = Form::new(
        "x.y",
        "T",
        "Run",
        vec![Field::new("on", "On", Control::Toggle)],
    );
    assert_eq!(form.values()["on"], false);
    form.key(FormKey::Space);
    assert_eq!(form.values()["on"], true);
}

#[test]
fn a_choice_moves_with_arrows_and_skips_disabled_options() {
    let mut off = Choice::new("b", "B");
    off.disabled = true;
    let options = vec![Choice::new("a", "A"), off, Choice::new("c", "C")];
    let mut form = Form::new(
        "x.y",
        "T",
        "Run",
        vec![Field::new("k", "K", Control::Choice(options))],
    );
    form.key(FormKey::Right);
    assert_eq!(form.values()["k"], "c");
    assert_eq!(
        form.key(FormKey::Right),
        Outcome::Nothing,
        "stays at the end"
    );
    form.key(FormKey::Left);
    assert_eq!(form.values()["k"], "a");
    assert!(!form.select(0, 1), "a disabled option cannot be clicked");
}

#[test]
fn a_number_steps_within_its_bounds_and_validates_typing() {
    let control = Control::Number {
        min: Some(1.0),
        max: Some(5.0),
        integer: true,
    };
    let mut form = Form::new("x.y", "T", "Run", vec![Field::new("n", "Count", control)]);
    form.key(FormKey::Up);
    assert_eq!(form.fields[0].text, "1");
    for _ in 0..9 {
        form.key(FormKey::Up);
    }
    assert_eq!(form.fields[0].text, "5");
    form.key(FormKey::Down);
    assert_eq!(form.fields[0].text, "4");
    // Letters are not typed into a number.
    typed(&mut form, "x7");
    assert_eq!(form.fields[0].text, "47");
    assert_eq!(form.key(FormKey::Enter), Outcome::Changed);
    assert_eq!(form.fields[0].error.as_deref(), Some("Must be at most 5."));
    form.fields[0].text = "2.5".into();
    form.validate();
    assert_eq!(
        form.fields[0].error.as_deref(),
        Some("Enter a whole number.")
    );
    form.fields[0].text = "3".into();
    assert!(form.validate());
    assert_eq!(form.values()["n"], 3);
}

#[test]
fn a_folder_asks_the_window_to_choose_and_a_picker_must_have_a_choice() {
    let mut form = Form::new(
        "x.y",
        "T",
        "Run",
        vec![
            Field::new("cwd", "Folder", Control::Folder),
            Field::new("pane", "Pane", Control::Pick(vec![])),
        ],
    );
    form.key(FormKey::Tab);
    assert_eq!(form.key(FormKey::Enter), Outcome::ChooseFolder(0));
    form.fields[0].text = "/work/api".into();
    assert!(!form.validate());
    assert_eq!(form.fields[1].error.as_deref(), Some("Choose pane."));
    let mut picked = Field::new(
        "pane",
        "Pane",
        Control::Pick(vec![Choice::new("p1", "api")]),
    );
    picked.optional = false;
    form.fields[1] = picked;
    assert!(form.validate());
    assert_eq!(form.values()["pane"], "p1");
    assert_eq!(form.values()["cwd"], "/work/api");
}

#[test]
fn a_blocked_form_cannot_run() {
    let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
    form.blocked = Some("No agent is installed.".into());
    assert_eq!(form.key(FormKey::Enter), Outcome::Changed);
}

#[test]
fn escape_steps_back_only_when_the_form_came_from_the_list() {
    let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
    assert_eq!(form.key(FormKey::Escape), Outcome::Cancel);
    form.can_back = true;
    assert_eq!(form.key(FormKey::Escape), Outcome::Back);
}

#[test]
fn a_folder_has_a_choose_button_reached_by_tab_and_down_does_not_open_it() {
    let mut form = Form::new(
        "x.y",
        "T",
        "Run",
        vec![
            Field::new("cwd", "Folder", Control::Folder),
            text_field("a", true),
        ],
    );
    assert_ne!(form.key(FormKey::Down), Outcome::ChooseFolder(0));
    form.key(FormKey::Tab);
    assert!(
        form.on_choose && form.focus == 0,
        "Tab lands on Choose first"
    );
    assert_eq!(form.key(FormKey::Enter), Outcome::ChooseFolder(0));
    assert_eq!(form.key(FormKey::Space), Outcome::ChooseFolder(0));
    assert_eq!(
        form.key(FormKey::Text("x".into())),
        Outcome::Nothing,
        "no typing on the button"
    );
    form.key(FormKey::Tab);
    assert!(!form.on_choose && form.focus == 1);
    form.key(FormKey::BackTab);
    assert!(form.on_choose && form.focus == 0, "back lands on Choose");
    form.key(FormKey::BackTab);
    assert!(!form.on_choose && form.focus == 0);
}

#[test]
fn a_pasted_line_is_one_line_cleaned_and_bounded() {
    assert_eq!(clean_line("one\ntwo", 50), "one");
    assert_eq!(clean_line("a\u{202e}b\u{7}c\u{2066}d", 50), "abcd");
    assert_eq!(
        clean_line("\u{e9}\u{e9}\u{e9}", 2),
        "\u{e9}\u{e9}",
        "cut on a character"
    );
    let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
    form.key(FormKey::Paste("path/to\nsecond".into()));
    assert_eq!(form.fields[0].text, "", "never the first line alone");
    assert_eq!(form.fields[0].error.as_deref(), Some(PASTE_LINE));
    form.key(FormKey::Paste("path/\\\nto\n".into()));
    assert_eq!(form.fields[0].text, "path/to");
}

/// A field a form runs with is never given part of a paste.
#[test]
fn a_paste_past_the_limit_is_refused_whole() {
    let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
    form.key(FormKey::Paste("a".repeat(1024)));
    assert_eq!(form.fields[0].text.len(), 1024);
    form.key(FormKey::Paste("b".into()));
    assert_eq!(form.fields[0].text.len(), 1024);
    assert_eq!(form.fields[0].error.as_deref(), Some(TOO_LONG_PASTE));
    form.key(FormKey::SelectAll);
    form.key(FormKey::Paste("c".repeat(1025)));
    assert_eq!(
        form.fields[0].text,
        "a".repeat(1024),
        "nothing was replaced"
    );
}

#[test]
fn multiline_preserves_lines_and_whitespace_and_rejects_oversize_without_truncating() {
    let field = Field::new(
        "task",
        "Brief",
        Control::Multiline {
            max_bytes: 8,
            rows: 3,
        },
    );
    let mut form = Form::new("agent.handover", "Hand Off", "Review", vec![field]);
    form.key(FormKey::Paste("é\r\n x".into()));
    assert_eq!(form.fields[0].text, "é\n x");
    form.key(FormKey::SelectAll);
    assert_eq!(
        form.key(FormKey::Paste("ééxxxxxxxx".into())),
        Outcome::Changed
    );
    assert_eq!(
        form.fields[0].text, "é\n x",
        "rejected replacement keeps the reviewed value"
    );
    assert!(
        form.fields[0]
            .error
            .as_deref()
            .unwrap()
            .contains("8 UTF-8 bytes")
    );

    form.fields[0].control = Control::Multiline {
        max_bytes: 4,
        rows: 3,
    };
    form.fields[0].text = "é".into();
    form.fields[0].caret = Some(form.fields[0].text.len());
    form.fields[0].error = None;
    form.key(FormKey::Text("é".into()));
    assert_eq!(form.fields[0].text, "éé", "exact byte limit is accepted");
    form.key(FormKey::Text("x".into()));
    assert_eq!(
        form.fields[0].text, "éé",
        "over-limit typing is refused, not clipped"
    );
}

#[test]
fn select_all_makes_the_next_typing_replace_the_field() {
    let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
    typed(&mut form, "abc");
    form.key(FormKey::SelectAll);
    typed(&mut form, "x");
    assert_eq!(form.fields[0].text, "x");
    typed(&mut form, "yz");
    form.key(FormKey::SelectAll);
    form.key(FormKey::Backspace);
    assert_eq!(form.fields[0].text, "");
}

fn repositories() -> Field {
    let mut one = Choice::new("/work/one", "one");
    one.detail = Some("/work/one".into());
    let list = vec![one, Choice::new("/work/two", "two")];
    Field::new("repo", "Repository", Control::Repository(list))
}

#[test]
fn a_repository_is_chosen_with_the_arrows_or_typed_and_stays_text() {
    let mut form = Form::new("worktree.create", "T", "Run", vec![repositories()]);
    assert_eq!(form.key(FormKey::Enter), Outcome::Changed);
    assert!(
        form.fields[0]
            .error
            .as_deref()
            .unwrap()
            .contains("Choose a repository")
    );
    form.key(FormKey::Down);
    assert_eq!(form.fields[0].text, "/work/one");
    form.key(FormKey::Down);
    assert_eq!(form.fields[0].text, "/work/two");
    assert_eq!(
        form.key(FormKey::Down),
        Outcome::Nothing,
        "the end of the list"
    );
    form.key(FormKey::Up);
    assert_eq!(form.fields[0].repository_at(), Some(0));
    // Another folder is typed over it and is not in the list.
    form.key(FormKey::SelectAll);
    typed(&mut form, "/elsewhere");
    assert_eq!(form.fields[0].repository_at(), None);
    assert_eq!(form.values()["repo"], "/elsewhere");
    // A path that reads as a number or JSON is still the text typed.
    form.fields[0].text = "123".into();
    assert_eq!(form.values()["repo"], json!("123"));
}

#[test]
fn a_repository_box_has_two_tab_stops_like_a_folder_and_a_busy_form_ignores_keys() {
    let mut form = Form::new(
        "x.y",
        "T",
        "Run",
        vec![repositories(), text_field("name", false)],
    );
    let mut seen = vec![(form.focus, form.on_choose)];
    for _ in 0..2 {
        form.key(FormKey::Tab);
        seen.push((form.focus, form.on_choose));
    }
    assert_eq!(seen, [(0, false), (0, true), (1, false)]);
    form.busy = true;
    assert_eq!(form.key(FormKey::Text("x".into())), Outcome::Nothing);
    assert_eq!(form.key(FormKey::Enter), Outcome::Nothing);
    assert!(!form.select(0, 1), "a click is ignored too");
    assert_eq!(form.key(FormKey::Escape), Outcome::Cancel);
}

#[test]
fn remove_follows_the_repository_with_its_worktrees_and_keeps_a_choice_while_it_is_unchanged() {
    let mut name = Field::new("name", "Name", Control::Text);
    name.optional = false;
    let mut form = Form::new("worktree.remove", "T", "Remove", vec![repositories(), name]);
    form.kind = Kind::RemoveWorktree {
        by_repo: vec![
            (
                "/work/one".into(),
                vec![Choice::new("a", "a"), Choice::new("b", "b")],
            ),
            ("/work/two".into(), vec![]),
        ],
    };
    form.key(FormKey::Down);
    assert!(matches!(&form.fields[1].control, Control::Pick(o) if o.len() == 2));
    assert!(form.fields[1].unset, "the person chooses");
    form.fields[1].unset = false;
    form.fields[1].index = 1;
    form.field_changed(0);
    assert_eq!(form.fields[1].index, 1, "same repository: the choice stays");
    form.key(FormKey::Down);
    assert!(matches!(&form.fields[1].control, Control::Pick(o) if o.is_empty()));
    form.fields[0].text = "/elsewhere".into();
    form.field_changed(0);
    assert_eq!(form.fields[1].control, Control::Text);
}
