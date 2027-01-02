//! The Agents list in a real window: held rows, clicks, and what a refresh redraws.

use super::*;

fn start_agent(app: &mut App, name: &str, parent: Option<&str>, state: &str) {
    let mut params =
        json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"});
    if let Some(parent) = parent {
        params["parent"] = json!(parent);
    }
    app.call("agent.start", params);
    app.call("agent.report", json!({"agent":name,"state":state}));
}

fn rest_pointer_on_list(app: &mut App) {
    app.window_focused = true;
    let sidebar = app.geometry().left_panel.expect("sidebar");
    let row = app.panels.sidebar_view(sidebar).agents.rows[0].0;
    app.cursor_moved(winit::dpi::PhysicalPosition::new(
        f64::from((row[0] + row[2] * 0.5) * app.scale),
        f64::from((row[1] + row[3] * 0.5) * app.scale),
    ));
}

fn agent_names(app: &App) -> Vec<String> {
    app.panels
        .agent_rows()
        .into_iter()
        .filter_map(|item| item.agent())
        .map(|i| app.panels.activity.agents[i].name.clone())
        .collect()
}

#[test]
fn a_state_change_while_the_pointer_rests_on_the_agents_list_moves_no_row() {
    let mut app = panel_app(0);
    for (lead, child) in [("lead-a", "child-a"), ("lead-b", "child-b")] {
        start_agent(&mut app, lead, None, "working");
        start_agent(&mut app, child, Some(lead), "working");
    }
    app.refresh_panels();
    let before = agent_names(&app);
    assert_eq!(before.len(), 4);
    rest_pointer_on_list(&mut app);
    assert!(app.agent_list_held());
    // The last agent asks a question: Core would put its request first.
    app.call("agent.report", json!({"agent":"child-b","state":"blocked"}));
    app.refresh_panels();
    assert_eq!(agent_names(&app), before, "no row moved under the pointer");
    let asking = app
        .panels
        .activity
        .agents
        .iter()
        .find(|a| a.name == "child-b")
        .unwrap();
    assert!(
        super::panels::PanelsState::agent_status(asking).is_some_and(|s| s.needs_you()),
        "the row says so"
    );
    // The pointer leaves: the rows settle at once.
    app.cursor_moved(winit::dpi::PhysicalPosition::new(900.0, 400.0));
    assert!(!app.agent_list_held());
    assert_eq!(
        agent_names(&app)[0],
        "lead-b",
        "the asking request comes first now"
    );
}

#[test]
fn a_question_asked_under_the_pointer_is_pinned_once_the_pointer_has_left() {
    let mut app = panel_app(0);
    start_agent(&mut app, "boss", None, "working");
    for i in 1..=8 {
        start_agent(&mut app, &format!("kid{i}"), Some("boss"), "working");
    }
    app.refresh_panels();
    app.viewport_size = (1280, 420);
    rest_pointer_on_list(&mut app);
    assert!(app.agent_list_held());
    app.call("agent.report", json!({"agent":"kid8","state":"blocked"}));
    app.refresh_panels();
    app.cursor_moved(winit::dpi::PhysicalPosition::new(900.0, 400.0));
    let sidebar = app.geometry().left_panel.expect("sidebar");
    let shown: Vec<String> = app
        .panels
        .sidebar_view(sidebar)
        .agents
        .rows
        .iter()
        .filter_map(|(_, item)| item.agent())
        .map(|i| app.panels.activity.agents[i].name.clone())
        .collect();
    assert!(shown.contains(&"kid8".to_string()), "{shown:?}");
    // And a later refresh with nothing new does not undo it.
    app.refresh_panels();
    assert!(
        app.panels.pinned_for_you(
            app.panels
                .activity
                .agents
                .iter()
                .find(|a| a.name == "kid8")
                .unwrap()
        )
    );
}

#[test]
fn the_hold_ends_with_a_click_typing_a_lost_focus_and_five_seconds() {
    let mut app = panel_app(0);
    start_agent(&mut app, "solo", None, "working");
    app.refresh_panels();
    rest_pointer_on_list(&mut app);
    let now = Instant::now();
    assert!(app.agent_list_held());
    // Five seconds without the pointer moving over the list.
    assert!(!app.agent_list_held_at(now + Duration::from_secs(6)));
    // Typing in a pane after the pointer moved.
    app.last_typed_at = Some(Instant::now() + Duration::from_millis(5));
    assert!(!app.agent_list_held_at(now + Duration::from_millis(10)));
    app.last_typed_at = None;
    assert!(app.agent_list_held());
    // A click.
    app.panels.end_pointer_hold();
    assert!(!app.agent_list_held());
    // The window loses the focus.
    rest_pointer_on_list(&mut app);
    assert!(app.agent_list_held());
    app.window_focus_changed(false);
    assert!(!app.agent_list_held());
}

#[test]
fn an_unchanged_refresh_of_the_agents_does_not_redraw() {
    let mut app = panel_app(0);
    for (lead, child) in [("l1", "c1"), ("l2", "c2")] {
        start_agent(&mut app, lead, None, "working");
        start_agent(&mut app, child, Some(lead), "working");
    }
    // The shells are starting (titles, prompts); wait for three refreshes in a row that change
    // nothing, then count.
    let mut quiet = 0;
    for _ in 0..200 {
        app.force_dirty = false;
        app.refresh_panels();
        quiet = if app.force_dirty { 0 } else { quiet + 1 };
        if quiet == 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(quiet, 3, "the window came to rest");
    let mut redraws = 0;
    for _ in 0..10 {
        app.force_dirty = false;
        app.refresh_panels();
        redraws += usize::from(app.force_dirty);
    }
    assert_eq!(redraws, 0, "10 of 10 refreshes redrew");
}

#[test]
fn a_click_opens_the_agent_that_is_drawn_under_the_pointer_not_the_one_a_pending_reorder_puts_there()
 {
    let mut app = panel_app(0);
    for (lead, child) in [("lead-a", "child-a"), ("lead-b", "child-b")] {
        start_agent(&mut app, lead, None, "working");
        start_agent(&mut app, child, Some(lead), "working");
    }
    app.refresh_panels();
    rest_pointer_on_list(&mut app);
    let sidebar = app.geometry().left_panel.expect("sidebar");
    let (_, drawn) = app.panels.sidebar_view(sidebar).agents.rows[0];
    let drawn_name = app.panels.activity.agents[drawn.0].name.clone();
    // The last agent asks: Core would list its request first, the held list keeps its rows.
    app.call("agent.report", json!({"agent":"child-b","state":"blocked"}));
    app.refresh_panels();
    assert_eq!(agent_names(&app)[0], drawn_name, "still drawn first");
    let want = app.panels.activity.agents[drawn.0]
        .place
        .clone()
        .expect("a pane")
        .pane;
    app.left_press();
    app.left_release();
    assert_eq!(app.focused, want, "the click went to {drawn_name}");
}

#[test]
fn the_next_wake_for_the_hold_is_never_in_the_past_however_the_list_is_held() {
    let mut app = panel_app(0);
    start_agent(&mut app, "solo", None, "working");
    app.refresh_panels();
    let key_row = |app: &mut App, on: bool| {
        app.panels.agent_keyboard =
            on.then(|| super::super::panels::AgentSelection::new(&app.panels.activity.agents[0]));
        app.panels.focus = on.then_some(super::super::panels::PanelFocus::Sidebar);
    };
    for (keys, pointer_ago) in [(false, 0u64), (true, 0), (true, 6), (false, 6), (false, 0)] {
        rest_pointer_on_list(&mut app);
        app.panels
            .touch_list(Instant::now() - Duration::from_secs(pointer_ago));
        key_row(&mut app, keys);
        app.panels.set_list_held(true);
        // An agent changes while the list is held.
        app.call("agent.report", json!({"agent":"solo","state":"blocked"}));
        app.refresh_panels();
        // What about_to_wait does: settle a hold that ran out, then ask for the next wake.
        if app
            .agent_list_hold_due()
            .is_some_and(|due| due <= Instant::now())
        {
            app.settle_agent_list();
        }
        let due = app.agent_list_hold_due();
        assert!(
            due.is_none_or(|due| due > Instant::now()),
            "keys {keys}, pointer {pointer_ago}s ago: {due:?}"
        );
        app.call("agent.report", json!({"agent":"solo","state":"working"}));
    }
}

#[test]
fn a_click_on_a_row_whose_agent_ended_while_held_opens_nothing_else() {
    let mut app = panel_app(0);
    for (lead, child) in [("lead-a", "child-a"), ("lead-b", "child-b")] {
        start_agent(&mut app, lead, None, "working");
        start_agent(&mut app, child, Some(lead), "working");
    }
    app.refresh_panels();
    rest_pointer_on_list(&mut app);
    let sidebar = app.geometry().left_panel.expect("sidebar");
    let (_, first) = app.panels.sidebar_view(sidebar).agents.rows[0];
    let first_name = app.panels.activity.agents[first.0].name.clone();
    let focused_before = app.focused.clone();
    app.call("agent.close", json!({"agent": first_name, "confirm": true}));
    app.refresh_panels();
    // The ended agent keeps its place, and is still the row under the pointer.
    let (_, drawn) = app.panels.sidebar_view(sidebar).agents.rows[0];
    assert_eq!(app.panels.activity.agents[drawn.0].name, first_name);
    assert!(app.panels.item_has_ended(drawn));
    app.left_press();
    app.left_release();
    assert_eq!(
        app.focused, focused_before,
        "the click opened no other agent"
    );
}

#[derive(Clone, Copy, Debug)]
enum Hold {
    Pointer,
    Keys,
    Both,
}

/// What `about_to_wait` does about the Agents list on one pass: settle a hold that ended, then
/// plan the next wake.
fn hold_pass(app: &mut App) -> Option<Instant> {
    app.settle_agent_list();
    app.agent_list_hold_due()
}

fn kid8(app: &App) -> &super::super::panels::AgentNode {
    app.panels
        .activity
        .agents
        .iter()
        .find(|a| a.name == "kid8")
        .unwrap()
}

fn kid8_is_pinned(app: &App) -> bool {
    app.panels.pinned_for_you(kid8(app))
}

fn kid8_is_drawn(app: &App) -> bool {
    let sidebar = app.geometry().left_panel.expect("sidebar");
    app.panels
        .sidebar_view(sidebar)
        .agents
        .rows
        .iter()
        .filter_map(|(_, item)| item.agent())
        .any(|i| app.panels.activity.agents[i].name == "kid8")
}

/// A request of 8 children, the list held in the given way, and a question asked meanwhile.
fn held_with_a_question(hold: Hold) -> App {
    let mut app = panel_app(0);
    app.window_focused = true;
    start_agent(&mut app, "boss", None, "working");
    for i in 1..=8 {
        start_agent(&mut app, &format!("kid{i}"), Some("boss"), "working");
    }
    app.refresh_panels();
    app.viewport_size = (1280, 420);
    if matches!(hold, Hold::Pointer | Hold::Both) {
        rest_pointer_on_list(&mut app);
    }
    if matches!(hold, Hold::Keys | Hold::Both) {
        let selected = super::super::panels::AgentSelection::new(&app.panels.activity.agents[0]);
        app.panels.agent_keyboard = Some(selected);
        app.panels.focus = Some(super::super::panels::PanelFocus::Sidebar);
        app.panels.keyboard_focus = true;
    }
    match hold {
        // Nearly out: the pointer's five seconds end in a moment.
        Hold::Pointer => app
            .panels
            .touch_list(Instant::now() - Duration::from_millis(4850)),
        // The pointer's own time is over; only the keys hold the list.
        Hold::Keys | Hold::Both => app
            .panels
            .touch_list(Instant::now() - Duration::from_secs(6)),
    }
    assert!(app.agent_list_held(), "{hold:?}");
    app.call("agent.report", json!({"agent":"kid8","state":"blocked"}));
    app.refresh_panels();
    assert!(
        app.panels.list_is_held(),
        "{hold:?}: the refresh held the rows"
    );
    assert!(
        !kid8_is_pinned(&app),
        "{hold:?}: nothing was pinned while held"
    );
    app
}

#[test]
fn a_hold_that_ends_settles_by_itself_and_plans_no_wake_in_the_past() {
    for hold in [Hold::Pointer, Hold::Keys, Hold::Both] {
        let mut app = held_with_a_question(hold);
        // (a) While the hold is valid, no wake is in the past.
        let due = hold_pass(&mut app);
        assert!(due.is_none_or(|d| d > Instant::now()), "{hold:?}: {due:?}");
        match hold {
            Hold::Pointer => {
                // (b) At the expiry exactly one wake is planned.
                assert_eq!(due, app.panels.hold_until(), "{hold:?}");
                // (c) After it, with no other event, the rows are settled.
                std::thread::sleep(Duration::from_millis(250));
                assert_eq!(hold_pass(&mut app), None, "{hold:?}");
            }
            Hold::Keys | Hold::Both => {
                // The keys hold the list: no wake is planned for them.
                assert_eq!(due, None, "{hold:?}");
                let escape = matches!(hold, Hold::Keys);
                if escape {
                    app.panel_key(&WinitKey::Named(NamedKey::Escape));
                } else {
                    // Cmd-J goes to the agent in a pane that needs you.
                    app.call("agent.report", json!({"agent":"boss","state":"blocked"}));
                    app.run_command(crate::app::keys::Command::JumpToAttention);
                }
                // (c) The next pass settles whatever the keys left behind.
                hold_pass(&mut app);
            }
        }
        assert!(!app.panels.list_is_held(), "{hold:?}: settled");
        assert!(kid8_is_pinned(&app), "{hold:?}: the question is pinned");
        assert!(kid8_is_drawn(&app), "{hold:?}: and in the drawn list");
        // (d) Afterwards no wake is planned.
        assert_eq!(hold_pass(&mut app), None, "{hold:?}");
    }
}

fn keys_in_the_agent_list(app: &mut App) {
    app.window_focused = true;
    let selected = super::super::panels::AgentSelection::new(&app.panels.activity.agents[0]);
    app.panels.agent_keyboard = Some(selected);
    app.panels.focus = Some(super::super::panels::PanelFocus::Sidebar);
    app.panels.keyboard_focus = true;
}

#[test]
fn a_command_of_the_person_that_moves_the_focus_takes_the_keys_out_of_the_agent_list() {
    use crate::app::keys::Command;
    let commands = [
        Command::NextPane,
        Command::PreviousPane,
        Command::FocusPane("right"),
        Command::FocusPane("left"),
        Command::NextTab,
        Command::PreviousTab,
        Command::TabAt(1),
        Command::WorkspaceSlot(1),
    ];
    for command in commands {
        let mut app = panel_app(1);
        start_agent(&mut app, "solo", None, "working");
        app.refresh_panels();
        keys_in_the_agent_list(&mut app);
        app.run_command(command);
        assert!(
            app.panels.agent_keyboard.is_none(),
            "{command:?}: keys left the list"
        );
        assert_ne!(
            app.panels.focus,
            Some(super::super::panels::PanelFocus::Sidebar),
            "{command:?}"
        );
        // A letter now goes on to the pane, not to the list.
        assert!(
            !app.panel_key(&WinitKey::Character("x".into())),
            "{command:?}: the list took the letter"
        );
    }
}

#[test]
fn an_agent_that_focuses_a_pane_leaves_the_keys_where_they_are() {
    let mut app = panel_app(1);
    start_agent(&mut app, "solo", None, "working");
    app.refresh_panels();
    keys_in_the_agent_list(&mut app);
    // An agent starts in a new pane and takes the focus; Core moves it, the person did not.
    app.call(
        "agent.start",
        json!({"name":"taker","kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split","focus":true}),
    );
    app.refresh_layout();
    app.refresh_panels();
    assert!(
        app.panels.agent_keyboard.is_some(),
        "the keys stayed in the list"
    );
    assert_eq!(
        app.panels.focus,
        Some(super::super::panels::PanelFocus::Sidebar)
    );
}
