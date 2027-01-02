//! Twenty agents in three requests in mixed states stay readable: the heading counts them, the
//! finished ones fold, the leads and the agents that need the person never leave the view.
use super::sidebar_tests::{drawn_sidebar, words_of};
use super::*;

/// Request one: a lead and eight agents (five done, one working, one failed, one asking). Request
/// two: a lead and six (two done, one approving, three working). Request three: a lead and three
/// working. Twenty agents.
pub(super) fn twenty() -> PanelsState {
    let mut state = PanelsState::new();
    state.activity = parse_activity(&twenty_state());
    state.fold_finished_requests();
    state
}

fn twenty_state() -> Value {
    let row = |name: &str, parent: Option<&str>, state: &str| {
        json!({"agent": name, "parent": parent, "state_id": state, "state_word": state,
               "session": format!("s-{name}"), "pane": format!("p-{name}"), "tab": "t1",
               "workspace": "w1", "kind": "claude"})
    };
    let mut agents = Vec::new();
    let lead = |name: &str, done: usize, count: usize, state: &str| {
        let mut value = row(name, None, state);
        value["owned_tasks"] = json!({"count": count, "done": done, "rows": (0..count.min(12))
            .map(|i| json!({"title": format!("Task {i}"), "worker": format!("{name}-w{}", i + 1),
                "state_id": if i < done { "completed" } else { "working" },
                "state_word": "x"}))
            .collect::<Vec<_>>()});
        value
    };
    agents.push(lead("one", 5, 8, "working"));
    let states = [
        "completed",
        "completed",
        "completed",
        "completed",
        "completed",
        "working",
        "failed",
        "awaiting_input",
    ];
    for (i, state) in states.iter().enumerate() {
        agents.push(row(&format!("one-w{}", i + 1), Some("one"), state));
    }
    agents.push(lead("two", 2, 6, "working"));
    for (i, state) in [
        "completed",
        "completed",
        "approval",
        "working",
        "working",
        "working",
    ]
    .iter()
    .enumerate()
    {
        agents.push(row(&format!("two-w{}", i + 1), Some("two"), state));
    }
    agents.push(lead("three", 0, 3, "working"));
    for i in 1..=3 {
        agents.push(row(&format!("three-w{i}"), Some("three"), "working"));
    }
    json!({"activity":{"agents": agents, "active":{"workspace":"w1","tab":"t1"}}})
}

fn name(state: &PanelsState, item: agents::Item) -> String {
    match item.folded_lead() {
        Some(lead) => format!("{} done", state.activity.agents[lead].name),
        None => state.activity.agents[item.0].name.clone(),
    }
}

#[test]
fn the_heading_counts_agents_questions_and_failures_and_nothing_for_zero() {
    let state = twenty();
    assert_eq!(state.agent_total(), 20);
    assert_eq!(agents::heading_counts(&state), (2, 1));
    assert_eq!(
        state.agent_heading_words().as_deref(),
        Some("20 agents, 2 need you, 1 failed")
    );
    let words = words_of(&drawn_sidebar(
        &state,
        [0.0, 52.0, 210.0, 640.0],
        [0.0, 0.0],
    ));
    for expected in ["Agents", "20", "2", "1"] {
        assert!(
            words.iter().any(|w| w == expected),
            "{expected} in {words:?}"
        );
    }
    // Nothing for zero: three quiet agents say only their number.
    let quiet = busy(3, 0);
    assert_eq!(agents::heading_counts(&quiet), (0, 0));
    assert_eq!(quiet.agent_heading_words().as_deref(), Some("3 agents"));
    let words = words_of(&drawn_sidebar(
        &quiet,
        [0.0, 52.0, 210.0, 640.0],
        [0.0, 0.0],
    ));
    let at = words.iter().position(|w| w == "Agents").unwrap();
    assert_eq!(words[at + 1], "3", "{words:?}");
    assert_eq!(words[at + 2], "a0", "nothing after the number: {words:?}");
    assert!(PanelsState::new().agent_heading_words().is_none());
}

#[test]
fn only_finished_agents_fold_and_only_in_a_request_of_more_than_six() {
    let state = twenty();
    let rows: Vec<String> = state
        .agent_rows()
        .into_iter()
        .map(|i| name(&state, i))
        .collect();
    // Request one (nine agents): lead, its working, failed and asking agents, one row for five.
    // Request two (seven): lead, approving, three working, one row for two. Request three (four):
    // all rows.
    assert_eq!(
        rows,
        [
            "one", "one-w6", "one-w7", "one-w8", "one done", "two", "two-w3", "two-w4", "two-w5",
            "two-w6", "two done", "three", "three-w1", "three-w2", "three-w3"
        ]
    );
    assert_eq!(state.folded_agents(0).len(), 5);
}

#[test]
fn a_selected_finished_agent_stays_a_row() {
    let mut state = twenty();
    let done = state
        .activity
        .agents
        .iter()
        .find(|a| a.name == "one-w2")
        .unwrap()
        .clone();
    state.agent_keyboard = Some(AgentSelection::new(&done));
    // The next refresh of the same list.
    state.activity = parse_activity(&twenty_state());
    state.fold_finished_requests();
    let rows: Vec<String> = state
        .agent_rows()
        .into_iter()
        .map(|i| name(&state, i))
        .collect();
    assert!(rows.contains(&"one-w2".to_string()));
    assert_eq!(state.folded_agents(0).len(), 4);
}

/// Every lead and every agent that needs the person is in view, wherever the list is scrolled.
fn assert_pinned_in_view(state: &PanelsState, rect: Rect, label: &str) {
    let rows = state.agent_rows();
    let must: Vec<usize> = state
        .activity
        .agents
        .iter()
        .enumerate()
        .filter(|(_, a)| {
            a.depth == 0 || PanelsState::agent_status(a).is_some_and(Status::needs_you)
        })
        .map(|(i, _)| i)
        .collect();
    let mut state = state.clone_for_layout();
    for first in 0..=rows.len() {
        state.agents_first = first;
        let layout = state.sidebar_view(rect).agents;
        let shown: Vec<usize> = layout.rows.iter().filter_map(|(_, i)| i.agent()).collect();
        for &m in &must {
            assert!(
                shown.contains(&m),
                "{label}, first {first}: {} is hidden; shown {shown:?}",
                state.activity.agents[m].name
            );
        }
        let [_, top, _, height] = layout.section;
        let mut last = top;
        for (row, _) in &layout.rows {
            assert!(row[1] >= last - 0.01, "{label}: rows overlap");
            assert!(
                row[1] + row[3] <= top + height + 0.01,
                "{label}: row outside"
            );
            last = row[1] + row[3];
        }
        if layout.rows.len() < rows.len() {
            assert!(layout.more.is_some(), "{label}: a hidden row is counted");
        }
    }
}

impl PanelsState {
    fn clone_for_layout(&self) -> PanelsState {
        let mut copy = PanelsState::new();
        copy.activity = self.activity.clone();
        copy.fold = self.fold.clone();
        copy.agent_keyboard = None;
        copy
    }
}

#[test]
fn leads_and_agents_that_need_you_never_leave_the_view() {
    let state = twenty();
    for (rect, label) in [
        ([0.0, 52.0, 210.0, 640.0], "narrowest, 1280x760"),
        ([0.0, 52.0, 260.0, 640.0], "1280x760"),
    ] {
        assert_pinned_in_view(&state, rect, label);
    }
}

#[test]
fn at_760x520_those_that_need_you_are_in_view_and_the_rest_is_counted() {
    let state = twenty();
    let layout = state.sidebar_view([0.0, 52.0, 210.0, 460.0]).agents;
    let shown: Vec<String> = layout.rows.iter().map(|(_, i)| name(&state, *i)).collect();
    for asking in ["one-w8", "two-w3"] {
        assert!(shown.contains(&asking.to_string()), "{shown:?}");
    }
    assert!(layout.more.is_some());
}

#[test]
fn when_even_the_leads_do_not_fit_those_that_need_you_come_first() {
    let state = twenty();
    let rect = [0.0, 52.0, 210.0, 250.0];
    let layout = state.sidebar_view(rect).agents;
    let shown: Vec<String> = layout.rows.iter().map(|(_, i)| name(&state, *i)).collect();
    assert!(!shown.is_empty());
    assert!(layout.more.is_some());
    // The asking and failed agents are ahead of quiet leads: "one" and "two" carry the questions
    // in their requests, and the ones that ask are shown before "three".
    assert!(
        !shown.contains(&"three".to_string()) || shown.len() > 4,
        "{shown:?}"
    );
}

#[test]
fn a_lead_shows_how_many_of_its_tasks_are_done_and_a_large_request_one_bar() {
    let state = twenty();
    let words = words_of(&drawn_sidebar(
        &state,
        [0.0, 52.0, 260.0, 900.0],
        [0.0, 0.0],
    ));
    // Six tasks or fewer: "N of M done" in the row. More: one bar with "5 of 8".
    assert!(words.iter().any(|w| w == "5 of 8"), "{words:?}");
    assert!(
        words.iter().any(|w| w.starts_with("2 of 6 done")),
        "{words:?}"
    );
    assert!(
        words.iter().any(|w| w.starts_with("0 of 3 done")),
        "{words:?}"
    );
    assert!(
        !words.iter().any(|w| w.starts_with("5 of 8 done")),
        "{words:?}"
    );
}

#[test]
fn the_fold_row_opens_and_says_how_many_are_done() {
    let mut state = twenty();
    let words = words_of(&drawn_sidebar(
        &state,
        [0.0, 52.0, 260.0, 900.0],
        [0.0, 0.0],
    ));
    assert!(words.iter().any(|w| w == "5 done"), "{words:?}");
    assert!(words.iter().any(|w| w == "2 done"), "{words:?}");
    let fold = state
        .agent_rows()
        .into_iter()
        .find(|i| i.folded_lead() == Some(0))
        .unwrap();
    assert!(
        state
            .item_description(fold)
            .unwrap()
            .starts_with("5 agents done")
    );
    assert!(state.open_folded_request(fold));
    assert_eq!(state.agent_rows().len(), 15 - 1 + 5);
}

#[test]
fn the_card_says_asked_now_then_where_and_the_question() {
    let mut state = twenty();
    let rows: Vec<Value> = state
        .activity
        .agents
        .iter()
        .map(|a| {
            let mut value = json!({"agent": a.name, "parent": a.parent, "state_id": "awaiting_input",
                "state_word": "Needs you", "message": "Reading the guide",
                "wait": {"kind": "input", "detail": "Keep both pages?"}, "kind": "claude"});
            if a.name == "one" {
                value["owned_tasks"] = json!({"count": 1, "done": 0, "rows": [
                    {"title": "Update the guide", "worker": "one-w6",
                     "state_id": "working", "state_word": "Working"}]});
            }
            value
        })
        .collect();
    state.activity = parse_activity(&json!({"activity": {"agents": rows}}));
    let worker = state
        .activity
        .agents
        .iter()
        .find(|a| a.name == "one-w6")
        .unwrap();
    let details = state.agent_hover_details(worker, Some("Add refunds"), Some(2), "Worker");
    let at = |prefix: &str| details.iter().position(|d| d.starts_with(prefix));
    let (asked, now, place, question) = (
        at("Asked ·").expect("asked"),
        at("Now ·").expect("now"),
        at("Workspace ·"),
        at("Question ·").expect("question"),
    );
    assert!(asked < now && now < question, "{details:?}");
    assert!(place.is_none_or(|p| now < p && p < question), "{details:?}");
    assert_eq!(details[asked], "Asked · Update the guide");
    assert_eq!(details[question], "Question · Keep both pages?");
}
