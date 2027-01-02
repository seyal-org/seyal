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
    let rect = [0.0, 52.0, 210.0, 330.0];
    let layout = state.sidebar_view(rect).agents;
    let shown: Vec<String> = layout.rows.iter().map(|(_, i)| name(&state, *i)).collect();
    assert!(layout.more.is_some());
    // The two agents that ask come first, then the leads in their order.
    let asking: Vec<&str> = vec!["one-w8", "two-w3"];
    assert!(
        asking.contains(&shown[0].as_str()) && asking.contains(&shown[1].as_str()),
        "{shown:?}"
    );
    let order = ["one", "two", "three"];
    let mut last = None;
    for lead in shown
        .iter()
        .filter_map(|n| order.iter().position(|o| o == n))
    {
        assert!(last.is_none_or(|p| p < lead), "{shown:?}");
        last = Some(lead);
    }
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
    assert_eq!(
        state.agent_rows().len(),
        15 - 1 + 5 + 1,
        "five rows and a closing row"
    );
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

#[test]
fn the_agent_whose_pane_the_person_is_in_is_always_a_row() {
    let mut state = twenty();
    // A working agent in the middle of request three, which the list would otherwise scroll past.
    let rows = pane_rows(&json!({"rows":[
        {"pane":"p-three-w2","tab":"t1","workspace":"w1","title":"x","focused":true,"cwd":"/"}]}));
    state.replace_pane_rows(rows);
    let at = state
        .activity
        .agents
        .iter()
        .position(|a| a.name == "three-w2")
        .unwrap();
    for first in 0..=state.agent_rows().len() {
        state.agents_first = first;
        let layout = state.sidebar_view([0.0, 52.0, 260.0, 640.0]).agents;
        assert!(
            layout.rows.iter().any(|(_, i)| i.agent() == Some(at)),
            "first {first}: the focused agent is hidden"
        );
    }
}

#[test]
fn scrolling_reaches_every_row_also_when_the_leads_do_not_fit() {
    let state = twenty();
    for rect in [
        [0.0, 52.0, 260.0, 640.0],
        [0.0, 52.0, 210.0, 460.0],
        [0.0, 52.0, 210.0, 250.0],
    ] {
        let mut state = state.clone_for_layout();
        let total = state.agent_rows().len();
        let mut seen = std::collections::HashSet::new();
        for first in 0..=total {
            state.agents_first = first;
            let layout = state.sidebar_view(rect).agents;
            seen.extend(layout.rows.iter().map(|(_, i)| i.0));
        }
        assert_eq!(seen.len(), total, "{rect:?}: every row is reachable");
    }
}

#[test]
fn the_rail_keeps_leads_and_agents_that_need_you() {
    let mut state = twenty();
    state.rail = true;
    let rect = [0.0, 0.0, RAIL_WIDTH, 520.0];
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
    let total = state.activity.tree.len();
    for first in 0..=total {
        state.agents_first = first;
        let layout = state.sidebar_view(rect).agents;
        assert!(layout.more.is_some());
        let shown: Vec<usize> = layout.rows.iter().filter_map(|(_, i)| i.agent()).collect();
        for &m in &must {
            assert!(
                shown.contains(&m),
                "first {first}: {m} is hidden on the rail"
            );
        }
    }
}

#[test]
fn the_second_line_says_the_role_and_the_name_of_the_kind() {
    let rows = json!([
        {"agent":"add-refunds","kind":"claude","role":"lead","kind_label":"Claude Code","state_id":"working","state_word":"x"},
        {"agent":"docs","kind":"antigravity","kind_label":"Antigravity","parent":"add-refunds","state_id":"working","state_word":"x"},
        {"agent":"tests","kind":"custom","role":"tests","parent":"add-refunds","state_id":"working","state_word":"x"},
        {"agent":"refund-bot","kind":"custom","parent":"add-refunds","state_id":"working","state_word":"x"}]);
    let mut state = PanelsState::new();
    state.activity = parse_activity(&json!({"activity":{"agents": rows}}));
    state.fold_finished_requests();
    let line = |name: &str, title: &str| {
        let agent = state
            .activity
            .agents
            .iter()
            .find(|a| a.name == name)
            .unwrap();
        state.agent_second_line(agent, title)
    };
    assert_eq!(line("add-refunds", "Add refunds"), "lead, Claude Code");
    assert_eq!(line("docs", "Update refund guide"), "docs, Antigravity");
    assert_eq!(line("tests", "Write refund tests"), "tests");
    assert_eq!(
        line("refund-bot", "Refund bot"),
        "refund-bot",
        "no \"Custom\""
    );
}

#[test]
fn the_cue_says_how_many_hidden_rows_are_leads_or_need_you() {
    let state = twenty();
    let layout = state.sidebar_view([0.0, 52.0, 210.0, 250.0]).agents;
    let (_, hidden) = layout.more.expect("a cue");
    assert!(hidden > 0);
    // Hidden rows are counted, and those that need the person among them are named in the cue.
    let hidden_asking = state
        .agent_rows()
        .iter()
        .filter(|i| !layout.rows.iter().any(|(_, shown)| shown == *i))
        .filter_map(|i| i.agent())
        .filter(|&i| {
            PanelsState::agent_status(&state.activity.agents[i]).is_some_and(Status::needs_you)
        })
        .count();
    assert_eq!(layout.more_asking, hidden_asking);
}

fn lead_and_seven_singles() -> serde_json::Value {
    let row = |name: &str, parent: Option<&str>, state: &str| json!({"agent": name, "parent": parent, "state_id": state, "state_word": state});
    let mut agents = vec![
        row("lead", None, "working"),
        row("lead-w1", Some("lead"), "working"),
        row("lead-w2", Some("lead"), "failed"),
    ];
    agents.extend((1..=7).map(|i| row(&format!("solo{i}"), None, "working")));
    json!({"activity": {"agents": agents}})
}

#[test]
fn an_agent_without_a_request_is_not_a_lead_and_every_row_can_be_scrolled_to() {
    let mut state = PanelsState::new();
    state.activity = parse_activity(&lead_and_seven_singles());
    state.fold_finished_requests();
    let lead = state
        .activity
        .agents
        .iter()
        .find(|a| a.name == "lead")
        .unwrap();
    let solo = state
        .activity
        .agents
        .iter()
        .find(|a| a.name == "solo1")
        .unwrap();
    assert!(state.is_lead(lead) && !state.is_lead(solo));
    for rect in [
        [0.0, 52.0, 260.0, 640.0],
        [0.0, 52.0, 260.0, 300.0],
        [0.0, 52.0, 210.0, 230.0],
    ] {
        let mut seen = std::collections::HashSet::new();
        for first in 0..=10 {
            state.agents_first = first;
            let layout = state.sidebar_view(rect).agents;
            seen.extend(layout.rows.iter().map(|(_, i)| i.0));
            // The lead never leaves while the leads fit.
            assert!(
                rect[3] < 250.0 || layout.rows.iter().any(|(_, i)| i.agent() == Some(0)),
                "{rect:?} first {first}"
            );
        }
        assert_eq!(
            seen.len(),
            10,
            "{rect:?}: working and failed children are reachable"
        );
    }
}

#[test]
fn an_opened_fold_closes_again_and_folds_when_the_request_worked_and_finished() {
    let mut state = twenty();
    let fold = state
        .agent_rows()
        .into_iter()
        .find(|i| i.folded_lead() == Some(0))
        .unwrap();
    assert!(state.open_folded_request(fold));
    assert_eq!(
        state.agent_rows().len(),
        15 - 1 + 5 + 1,
        "five rows and a closing row"
    );
    let closer = state
        .agent_rows()
        .into_iter()
        .find(|i| i.closing_lead() == Some(0))
        .expect("closing row");
    assert!(
        state
            .item_description(closer)
            .unwrap()
            .starts_with("Fold the 5")
    );
    assert!(state.open_folded_request(closer));
    assert!(
        state
            .agent_rows()
            .iter()
            .any(|i| i.folded_lead() == Some(0))
    );
    // Open again; the request takes up more work (an agent works again), then finishes: folded.
    let fold = state
        .agent_rows()
        .into_iter()
        .find(|i| i.folded_lead() == Some(0))
        .unwrap();
    assert!(state.open_folded_request(fold));
    let mut json = twenty_state();
    json["activity"]["agents"][1]["state_id"] = json!("working");
    state.activity = parse_activity(&json);
    state.fold_finished_requests();
    assert!(
        state
            .agent_rows()
            .iter()
            .any(|i| i.folded_lead() == Some(0)),
        "an opened request that took up more work is folded again"
    );
    state.activity = parse_activity(&twenty_state());
    state.fold_finished_requests();
    assert!(
        state
            .agent_rows()
            .iter()
            .any(|i| i.folded_lead() == Some(0))
    );
}

#[test]
fn a_held_list_keeps_an_ended_agent_in_its_place_and_never_folds_unfinished_work() {
    let mut state = twenty();
    let was: Vec<String> = state
        .agent_rows()
        .into_iter()
        .map(|i| name(&state, i))
        .collect();
    state.set_list_held(true);
    let mut json = twenty_state();
    // A working agent of request one ends (gone), a folded one starts working again.
    let agents = json["activity"]["agents"].as_array_mut().unwrap();
    agents.retain(|a| a["agent"] != "one-w6");
    for a in agents.iter_mut() {
        if a["agent"] == "one-w1" {
            a["state_id"] = json!("working");
        }
    }
    state.activity = parse_activity(&json);
    state.fold_finished_requests();
    let names: Vec<String> = state
        .agent_rows()
        .into_iter()
        .map(|i| name(&state, i))
        .collect();
    assert!(
        names.contains(&"one-w6".to_string()),
        "the ended agent keeps its place: {names:?}"
    );
    assert!(
        names.contains(&"one-w1".to_string()),
        "work that started again is not in a fold"
    );
    // Every other row is where it was.
    let rest = |v: &[String]| {
        v.iter()
            .filter(|n| *n != "one-w1")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(rest(&names)[..3], rest(&was)[..3]);
    let ghost = state
        .activity
        .agents
        .iter()
        .find(|a| a.name == "one-w6")
        .unwrap();
    assert_eq!(
        PanelsState::agent_status(ghost),
        None,
        "no state mark on an ended agent"
    );
    // Let go: it is gone.
    assert!(state.settle_list());
    assert!(state.activity.agents.iter().all(|a| a.name != "one-w6"));
}

#[test]
fn a_role_that_is_one_of_seyals_words_is_not_shown_as_a_role() {
    let rows = json!([
        {"agent":"boss","kind":"claude","kind_label":"Claude Code","state_id":"working","state_word":"x"},
        {"agent":"w1","kind":"claude","role":"working","kind_label":"Claude Code","parent":"boss","state_id":"working","state_word":"x"},
        {"agent":"w2","kind":"claude","role":"lead","kind_label":"Claude Code","parent":"boss","state_id":"working","state_word":"x"},
        {"agent":"w3","kind":"claude","role":"Needs you","kind_label":"Claude Code","parent":"boss","state_id":"working","state_word":"x"}]);
    let mut state = PanelsState::new();
    state.activity = parse_activity(&json!({"activity":{"agents": rows}}));
    state.fold_finished_requests();
    let line = |name: &str| {
        let agent = state
            .activity
            .agents
            .iter()
            .find(|a| a.name == name)
            .unwrap();
        state.agent_second_line(agent, "Some task")
    };
    assert_eq!(
        line("boss"),
        "lead, Claude Code",
        "an agent that leads says so itself"
    );
    for worker in ["w1", "w2", "w3"] {
        assert_eq!(line(worker), format!("{worker}, Claude Code"), "{worker}");
    }
}

#[test]
fn the_pane_rows_arriving_after_the_list_bring_a_finished_agent_back_as_a_row() {
    let mut state = PanelsState::new();
    let mut agents =
        vec![json!({"agent":"lead","state_id":"working","state_word":"x","pane":"p-lead"})];
    agents.extend((1..=7).map(|i| {
        json!({"agent":format!("w{i}"),"parent":"lead","state_id":"completed","state_word":"x",
               "pane":format!("p-w{i}")})
    }));
    state.activity = parse_activity(&json!({"activity":{"agents": agents}}));
    state.fold_finished_requests();
    assert!(
        state
            .agent_rows()
            .iter()
            .any(|i| i.folded_lead() == Some(0))
    );
    let rows = pane_rows(&json!({"rows":[
        {"pane":"p-w3","tab":"t1","workspace":"w1","title":"x","focused":true,"cwd":"/"}]}));
    state.replace_pane_rows(rows);
    assert!(state.refold_for_selection());
    let names: Vec<String> = state
        .agent_rows()
        .into_iter()
        .map(|i| name(&state, i))
        .collect();
    assert!(names.contains(&"w3".to_string()), "{names:?}");
    assert!(!state.refold_for_selection(), "nothing more to do");
}

#[test]
fn a_list_in_which_only_the_clock_moved_stores_the_new_times_and_asks_for_no_redraw() {
    let at = |secs: u64| {
        parse_activity(&json!({"activity":{"agents":[
            {"agent":"a","state_id":"working","state_word":"x","state_secs":secs}],
            "background":[{"kind":"process","label":"job","program":"p","secs":secs,"agent":"a"}]}}))
    };
    let mut state = PanelsState::new();
    assert_eq!(state.receive_activity(at(5), false), (true, false));
    assert_eq!(state.receive_activity(at(9), false), (false, true));
    assert_eq!(state.activity.agents[0].state_secs, Some(9));
    assert_eq!(state.activity.background[0].secs, 9);
    let details = state.agent_hover_details(&state.activity.agents[0], None, None, "a");
    assert!(
        details.iter().any(|d| d == "In this state for 9 sec"),
        "{details:?}"
    );
    assert_eq!(state.receive_activity(at(9), false), (false, true));
}

#[test]
fn settling_reports_a_change_of_pins_even_when_no_row_moved() {
    let mut state = PanelsState::new();
    let state_of = |last: &str| {
        let mut agents = vec![json!({"agent":"boss","state_id":"working","state_word":"x"})];
        agents.extend((1..=8).map(|i| {
            let st = if i == 8 { last } else { "working" };
            json!({"agent":format!("k{i}"),"parent":"boss","state_id":st,"state_word":"x"})
        }));
        parse_activity(&json!({"activity":{"agents": agents}}))
    };
    state.receive_activity(state_of("working"), false);
    let rows = state.agent_rows();
    state.receive_activity(state_of("awaiting_input"), true);
    assert_eq!(state.agent_rows(), rows, "held: no row moved");
    assert!(state.settle_list(), "the new pin is a change");
}
