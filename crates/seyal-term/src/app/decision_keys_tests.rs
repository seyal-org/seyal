//! #145: every decision card can be answered from the keyboard and still by click. For each card
//! the table checks the focus it opens with, that Esc cancels without a change, the key path that
//! accepts, that a click on its buttons works, and that no question is left open afterwards.
//! Cards whose keys an existing test already walks are listed in `COVERED_ELSEWHERE` instead of
//! being tested twice. `docs/design/palette-and-decisions.md` has a row for every name here.

use super::keyboard::KeyInput;
use super::quit_tests::app_with;
use super::restore_notice_tests::{poll, window_with_resume_record};
use super::ui_tests::{render_until, serve_for_window_tests, window_on};
use super::*;
use std::sync::atomic::Ordering;

fn named(app: &mut App, key: NamedKey) {
    app.handle_key(&KeyInput {
        logical: WinitKey::Named(key),
        bare: WinitKey::Named(key),
        text: None,
        repeat: false,
    });
}

fn typed(app: &mut App, word: &str) {
    for c in word.chars() {
        let key = WinitKey::Character(c.to_string().into());
        app.handle_key(&KeyInput {
            logical: key.clone(),
            bare: key,
            text: None,
            repeat: false,
        });
    }
}

/// Puts the pointer on the middle of `rect` (logical pixels) and clicks.
fn click(app: &mut App, rect: [f32; 4]) {
    let [x, y, w, h] = rect;
    app.move_pointer((
        f64::from(x + w / 2.0) * f64::from(app.scale),
        f64::from(y + h / 2.0) * f64::from(app.scale),
    ));
    app.left_press();
}

fn nothing_asking(app: &App) -> bool {
    app.confirm.is_none()
        && app.strip.is_none()
        && app.quit.is_none()
        && app.pending_paste.is_none()
        && matches!(app.overlay, Overlay::None)
}

/// The cards the table below tests, by the name the inventory uses.
pub(super) const CASES: &[&str] = &[
    "Confirm an action",
    "Resume a program after restart",
    "Remove a worktree with changes",
    "Paste that needs a check",
    "Stop all",
];

/// Cards whose keyboard path an existing test walks: (inventory name, test).
pub(super) const COVERED_ELSEWHERE: &[(&str, &str)] = &[
    (
        "Close pane",
        "cancel_audit_tests::every_question_that_could_end_something_has_a_cancel_that_changes_nothing",
    ),
    (
        "Close tab",
        "cancel_audit_tests::every_question_that_could_end_something_has_a_cancel_that_changes_nothing",
    ),
    (
        "Close workspace",
        "cancel_audit_tests::every_question_that_could_end_something_has_a_cancel_that_changes_nothing",
    ),
    (
        "Close window",
        "quit_tests::escape_cancels_and_tab_enter_stops_everything_with_confirm",
    ),
    (
        "Quit",
        "quit_tests::escape_cancels_and_tab_enter_stops_everything_with_confirm",
    ),
    (
        "Agent approval",
        "request_ui_tests (Esc sets aside, Enter on Deny, Y and N, click Allow and Deny)",
    ),
    (
        "Agent question",
        "request_ui_tests (Esc sets aside, Send, typed answers)",
    ),
    (
        "Delete stored data",
        "confirm_flow_tests (the word gates the button, Tab reaches it only then)",
    ),
];

// --- Confirm an action: the registry-derived card (`settings.reset` here) ---------------------

fn toasts(app: &mut App) -> Value {
    app.call("settings.get", json!({"key":"ui.toasts"}))["value"].clone()
}

fn generic_card() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1300, 820);
    app.animations = false;
    app.call("settings.set", json!({"key":"ui.toasts","value":"off"}));
    app.open_confirm("settings.reset", json!({"key":"ui.toasts"}));
    let card = app.confirm.as_ref().expect("the generic card opens");
    assert!(card.rich.as_ref().is_none_or(|r| r.typed.is_none()));
    assert_eq!(card.focus, 0, "Cancel has the focus first");
    assert_eq!(app.overlay, Overlay::Confirm);
    app
}

#[test]
fn confirm_an_action_cancels_with_esc_or_cancel_and_accepts_with_tab_enter_or_a_click() {
    // Esc: nothing changes.
    let mut app = generic_card();
    named(&mut app, NamedKey::Escape);
    assert!(nothing_asking(&app));
    assert_eq!(toasts(&mut app), "off");
    // Enter on the first focus is Cancel.
    let mut app = generic_card();
    named(&mut app, NamedKey::Enter);
    assert!(nothing_asking(&app));
    assert_eq!(toasts(&mut app), "off");
    // Tab, then Enter: the action runs.
    let mut app = generic_card();
    named(&mut app, NamedKey::Tab);
    assert_eq!(app.confirm.as_ref().unwrap().focus, 1);
    named(&mut app, NamedKey::Enter);
    assert!(nothing_asking(&app));
    assert_ne!(toasts(&mut app), "off", "the reset ran");
    // Clicks: Cancel changes nothing, the action button runs it.
    let mut app = generic_card();
    let cancel = app.confirm_layout().unwrap().cancel;
    click(&mut app, cancel);
    assert!(nothing_asking(&app));
    assert_eq!(toasts(&mut app), "off");
    let mut app = generic_card();
    let accept = app.confirm_layout().unwrap().accept;
    click(&mut app, accept);
    assert!(nothing_asking(&app));
    assert_ne!(toasts(&mut app), "off");
}

// --- Resume a program after restart --------------------------------------------------------

fn resume_card() -> (App, std::path::PathBuf) {
    let (mut app, _, ran) = window_with_resume_record();
    app.viewport_size = (1300, 820);
    app.animations = false;
    let data = poll(&mut app);
    app.offer_resume(&data);
    let card = app.confirm.as_ref().expect("the resume card opens");
    assert_eq!(card.action, "resume.run");
    assert_eq!(card.focus, 0, "Cancel has the focus first");
    (app, ran)
}

fn started(ran: &std::path::Path) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if ran.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn resume_after_restart_cancels_with_esc_and_accepts_with_tab_enter_or_a_click() {
    let (mut app, ran) = resume_card();
    named(&mut app, NamedKey::Escape);
    assert!(nothing_asking(&app) && app.restore_offer.is_none());
    std::thread::sleep(Duration::from_millis(200));
    assert!(!ran.exists(), "Esc started the program");

    let (mut app, ran) = resume_card();
    // The card appeared by itself: it has been up for a moment when the person answers it.
    app.confirm_arrived = app
        .confirm_arrived
        .and_then(|at| at.checked_sub(rules::SETTLED));
    named(&mut app, NamedKey::Tab);
    named(&mut app, NamedKey::Enter);
    assert!(nothing_asking(&app));
    assert!(started(&ran), "Tab then Enter resumes");

    let (mut app, ran) = resume_card();
    let cancel = app.confirm_layout().unwrap().cancel;
    click(&mut app, cancel);
    assert!(nothing_asking(&app) && app.restore_offer.is_none());
    std::thread::sleep(Duration::from_millis(200));
    assert!(!ran.exists(), "Cancel started the program");

    let (mut app, ran) = resume_card();
    let accept = app.confirm_layout().unwrap().accept;
    click(&mut app, accept);
    assert!(started(&ran), "a click on Resume resumes");
}

// --- Remove a worktree with changes: typed card -----------------------------------------------

fn worktree_card() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1300, 820);
    app.animations = false;
    app.worktree_retry = Some(json!({"repo":"/r","name":"api-fix"}));
    app.worktree_removed(&json!({"error":{"code":"git","message":
        "worktree has uncommitted or untracked changes (pass force to remove the checkout):\n M a.rs"}}));
    let card = app.confirm.as_ref().expect("the worktree card opens");
    assert_eq!(card.focus, 0, "Cancel has the focus first");
    assert!(!card.accept_enabled(), "nothing typed yet");
    app
}

/// The one card that asks for typed text: uncommitted work is lost for good, so the name of the
/// worktree is typed, and until it matches neither Tab, Enter nor a click can remove it. The
/// accepted removal through real git is `confirm_flow_tests::
/// removing_a_worktree_with_changes_through_real_git_asks_then_removes`.
#[test]
fn remove_a_worktree_with_changes_needs_its_name_before_any_key_or_click_accepts() {
    let mut app = worktree_card();
    named(&mut app, NamedKey::Escape);
    assert!(nothing_asking(&app));

    let mut app = worktree_card();
    named(&mut app, NamedKey::Tab);
    assert_eq!(
        app.confirm.as_ref().unwrap().focus,
        0,
        "Tab cannot reach Remove"
    );
    // Until the name matches, Enter does nothing at all: never a removal.
    named(&mut app, NamedKey::Enter);
    let card = app.confirm.as_ref().expect("still asking");
    assert!(!card.accept_enabled());
    named(&mut app, NamedKey::Escape);
    assert!(nothing_asking(&app));

    let mut app = worktree_card();
    let accept = app.confirm_layout().unwrap().accept;
    click(&mut app, accept);
    assert!(
        app.confirm.is_some(),
        "a click on the disabled button does nothing"
    );
    typed(&mut app, "api-fix");
    let card = app.confirm.as_ref().unwrap();
    assert!(card.accept_enabled());
    assert_eq!(card.focus, 1, "the matching name moves the focus to Remove");
    assert_eq!(card.accepted_params()["force"], true);
    let cancel = app.confirm_layout().unwrap().cancel;
    click(&mut app, cancel);
    assert!(nothing_asking(&app));
}

// --- Paste that needs a check ----------------------------------------------------------------

/// Esc, Enter on Cancel and a click on Cancel are `key_tests::
/// a_risky_paste_is_a_persistent_prompt_that_cancels_by_default_and_by_click`; this adds the key
/// path that accepts.
#[test]
fn a_paste_that_needs_a_check_is_sent_after_tab_then_enter() {
    let sock = serve_for_window_tests(Runtime::new());
    let mut app = window_on(&sock);
    app.animations = false;
    let session = app.active_session().expect("a focused pane").to_owned();
    let risky = json!({"sent":false,"needs_confirm":true,"reasons":["more than one line"]});
    app.finish_paste(session, Some("echo tab-$((2+3))\n".into()), Ok(risky));
    assert_eq!(app.overlay, Overlay::Paste);
    assert_eq!(app.paste_focus, super::request_layout::Target::NotNow);
    named(&mut app, NamedKey::Tab);
    assert_eq!(app.paste_focus, super::request_layout::Target::Send);
    named(&mut app, NamedKey::Enter);
    assert!(app.pending_paste.is_none() && app.paste_summary.is_none());
    assert!(nothing_asking(&app), "the focus is back on the pane");
    // The pasted line runs with the next Enter, which now reaches the shell.
    app.handle_key(&KeyInput {
        logical: WinitKey::Named(NamedKey::Enter),
        bare: WinitKey::Named(NamedKey::Enter),
        text: Some("\r".into()),
        repeat: false,
    });
    render_until(&mut app, "tab-5");
}

// --- Stop all ------------------------------------------------------------------------------

/// Stop all opens with Stop focused on purpose (ending everything is what was asked for), so its
/// key path is Enter; Esc and a click on Cancel stop nothing, and a click on Stop stops all.
#[test]
fn stop_all_accepts_with_enter_and_cancels_with_esc_or_a_click_on_cancel() {
    let (mut app, stops) = app_with(1, 0, None);
    app.animations = false;
    app.open_confirm("app.quit_all", json!({}));
    assert_eq!(app.quit.as_ref().map(|d| d.focus), Some(quit::Focus::Stop));
    named(&mut app, NamedKey::Escape);
    assert!(app.quit.is_none());
    assert_eq!(stops.load(Ordering::SeqCst), 0);

    app.open_confirm("app.quit_all", json!({}));
    let cancel = app.quit_layout().expect("layout").cancel;
    click(&mut app, cancel);
    assert!(app.quit.is_none());
    assert_eq!(stops.load(Ordering::SeqCst), 0);

    app.open_confirm("app.quit_all", json!({}));
    named(&mut app, NamedKey::Enter);
    assert_eq!(stops.load(Ordering::SeqCst), 1);
}

#[test]
fn stop_all_stops_everything_on_a_click_on_stop() {
    let (mut app, stops) = app_with(1, 0, None);
    app.animations = false;
    app.open_confirm("app.quit_all", json!({}));
    let stop = app.quit_layout().expect("layout").stop;
    click(&mut app, stop);
    assert_eq!(stops.load(Ordering::SeqCst), 1);
}

// --- The inventory --------------------------------------------------------------------------

const INVENTORY: &str = include_str!("../../../../docs/design/palette-and-decisions.md");

/// The written inventory and this file list the same decision cards: every card here or covered
/// elsewhere has a row, and every row is a card here or covered elsewhere.
#[test]
fn the_inventory_lists_exactly_the_decision_cards_this_file_knows() {
    let section = INVENTORY
        .split("## Decision surfaces")
        .nth(1)
        .expect("the inventory has a Decision surfaces section");
    let rows: Vec<&str> = section
        .lines()
        .filter_map(|l| l.strip_prefix("| ")?.split(" | ").next())
        .filter(|name| !matches!(*name, "Surface" | "---"))
        .collect();
    let known: Vec<&str> = CASES
        .iter()
        .copied()
        .chain(COVERED_ELSEWHERE.iter().map(|(name, _)| *name))
        .collect();
    let missing: Vec<&&str> = known.iter().filter(|n| !rows.contains(n)).collect();
    let unknown: Vec<&&str> = rows.iter().filter(|r| !known.contains(r)).collect();
    assert!(
        missing.is_empty() && unknown.is_empty(),
        "no inventory row for {missing:?}; rows with no test here: {unknown:?}"
    );
}
