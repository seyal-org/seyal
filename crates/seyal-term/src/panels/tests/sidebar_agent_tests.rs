//! The agents section of the sidebar: agent rows, lineage, processes, icons and state words.
use super::sidebar_tests::{drawn_sidebar, plain_tab, words_of};
use super::*;
use crate::app::panels::agents::chip_word;

/// Four agents of several kinds in two tabs: one top-level, one started from a pane (it has a
/// `parent`), one observed with a generated name, one exited. Pane titles differ from the tabs'.
fn agents_across_tabs() -> PanelsState {
    let agent = |name: &str, kind: &str, state: &str, pane: &str, tab: &str, parent: Value| {
        json!({"agent": name, "kind": kind, "state": state, "pane": pane, "tab": tab,
            "workspace": "w1", "parent": parent, "subagents": []})
    };
    let mut state = PanelsState::new();
    state.activity = parse_activity(&json!({"activity":{
        "agents":[
            agent("claude-1111", "claude", "working", "p1", "t1", Value::Null),
            agent("claude-2222", "claude", "idle", "p2", "t1", json!("claude-1111")),
            agent("codex-3333", "codex", "unknown", "p3", "t2", Value::Null),
            agent("review-bot", "gemini", "done", "p4", "t2", json!("codex-3333")),
        ],
        "background":[
            {"kind":"process","label":"rust-analyzer","program":"rust-analyzer","foreground":false,
             "agent":"claude-1111","secs":90,"pane":"p1","tab":"t1","workspace":"w1"}],
        "active":{"workspace":"w1","tab":"t1"}}}));
    let row = |pane: &str, tab: &str, title: &str| PaneRow {
        pane: pane.into(),
        tab: tab.into(),
        workspace: "w1".into(),
        title: title.into(),
        titled: !title.is_empty(),
        title_from_template: false,
        folder: "f".into(),
        cwd: None,
        repo: None,
        project: None,
        branch: None,
        focused: false,
        agent: None,
        process: None,
        argv: Default::default(),
        tile: None,
        status: None,
        status_source: None,
        wait: None,
        host: None,
        saved_host: None,
        identity: Default::default(),
        attention: Default::default(),
        endpoint_unknown: false,
        environment: None,
        kube: None,
        kube_tool: false,
    };
    state.replace_pane_rows(vec![
        row("p1", "t1", "orch-374"),
        row("p2", "t1", "orch-approval"),
        row("p3", "t2", "orch-codex"),
        row("p4", "t2", "orch-gemini"),
    ]);
    state
}

#[test]
fn every_agent_is_listed_whatever_its_parent_and_state() {
    let state = agents_across_tabs();
    let rect = [0.0, 0.0, 308.0, 700.0];
    let layout = state.sidebar_view(rect).agents;
    let agents = layout
        .rows
        .iter()
        .filter(|(_, item)| matches!(item, super::agents::Item::Agent(_)))
        .count();
    assert_eq!(agents, 4, "a started or child agent is still an agent row");
    assert_eq!(state.agents_count(), 5, "four agents and one process");
    // The rail and the keyboard list see the same agents.
    assert_eq!(
        state
            .activity_items()
            .iter()
            .filter(|(key, _)| key.starts_with("agent:"))
            .count(),
        4
    );
}

#[test]
fn agent_rows_tell_sessions_apart_by_pane_title_not_the_shared_tab_title() {
    let state = agents_across_tabs();
    let titles: Vec<String> = state
        .activity
        .agents
        .iter()
        .map(|agent| state.agent_label(agent))
        .collect();
    assert_eq!(
        titles,
        ["orch-374", "orch-approval", "orch-codex", "review-bot"],
        "pane title for a generated name; an explicit agent name is kept"
    );
    let unique: std::collections::HashSet<_> = titles.iter().collect();
    assert_eq!(unique.len(), titles.len());
}

#[test]
fn agent_rows_keep_status_in_the_pill_and_preserve_manual_titles() {
    let mut state = agents_across_tabs();
    let index = state
        .activity
        .agents
        .iter()
        .position(|a| a.name == "claude-1111")
        .unwrap();
    for (source, title, expected) in [
        ("template", "⠏ Build recovery", "Build recovery"),
        ("template", "⠋ Build recovery", "Build recovery"),
        ("template", "✻ Build recovery", "Build recovery"),
        ("template", "⠏", "Claude"),
        ("template", "Build recovery ✻", "Build recovery ✻"),
        ("template", "⠏Build recovery", "⠏Build recovery"),
        ("manual", "⠏ Build recovery", "⠏ Build recovery"),
    ] {
        let rows = pane_rows(&json!({"rows":[
            {"pane":"p1","title":title,"title_source":source}
        ]}));
        state.replace_pane_rows(rows);
        assert_eq!(state.agent_labels()[index], expected);
        assert!(
            state
                .item_description(super::agents::Item::Agent(index))
                .unwrap()
                .starts_with(&format!("Agent {expected}, Working"))
        );
    }
}

#[test]
fn a_process_of_an_agent_names_the_agent_as_its_row_does() {
    let state = agents_across_tabs();
    let detail = state.process_detail(&state.activity.background[0]);
    assert!(
        detail.starts_with("orch-374"),
        "owner shown by pane title, not the generated name: {detail}"
    );
    // The pane that hosts an agent is never also a process row here.
    assert!(
        state
            .activity
            .background
            .iter()
            .all(|bg| !bg.foreground || bg.owner.is_none())
    );
}

#[test]
fn sixty_agents_and_sixty_processes_stay_bounded_and_reachable_in_every_tab_placement() {
    let rect = [0.0, 0.0, 308.0, 640.0];
    for placement in ["sidebar", "titlebar", "rail"] {
        let mut state = busy(60, 60);
        match placement {
            "titlebar" => state.tabs_titlebar = true,
            "rail" => state.rail = true,
            _ => {}
        }
        let rect = if placement == "rail" {
            [0.0, 0.0, RAIL_WIDTH, 640.0]
        } else {
            rect
        };
        let layout = state.sidebar_view(rect).agents;
        assert_eq!(state.agents_count(), 120, "{placement}: nothing is dropped");
        assert!(!layout.rows.is_empty(), "{placement}");
        assert!(
            layout.rows.len() < 120 && layout.more.is_some(),
            "{placement}: rows are bounded to the room and the rest is counted"
        );
        let [_, top, _, height] = layout.section;
        assert!(
            layout
                .rows
                .iter()
                .all(|(row, _)| row[1] >= top && row[1] + row[3] <= top + height + 0.01),
            "{placement}: every row sits inside the section"
        );
        // Scrolled to the end, the last process is reachable.
        state.agents_first = usize::MAX;
        let end = state.sidebar_view(rect).agents;
        assert!(
            end.rows
                .iter()
                .any(|(_, item)| *item == super::agents::Item::Process(59)),
            "{placement}: the last row can be scrolled to"
        );
    }
}

#[test]
fn a_child_agent_sits_under_its_parent_by_real_lineage_and_stays_a_row() {
    let state = agents_across_tabs();
    let order: Vec<(&str, usize)> = state
        .activity
        .tree
        .iter()
        .map(|i| {
            (
                state.activity.agents[*i].name.as_str(),
                state.activity.agents[*i].depth,
            )
        })
        .collect();
    assert_eq!(
        order,
        [
            ("claude-1111", 0),
            ("claude-2222", 1),
            ("codex-3333", 0),
            ("review-bot", 1)
        ],
        "children follow their parent, indented one level"
    );
    // A parent that is not a listed agent, a self-parent and a cycle never hide or loop.
    let odd = parse_activity(&json!({"activity":{"agents":[
        {"agent":"a","parent":"missing","state":"idle"},
        {"agent":"b","parent":"b","state":"idle"},
        {"agent":"c","parent":"d","state":"idle"},
        {"agent":"d","parent":"c","state":"idle"}]}}));
    assert_eq!(odd.agents.len(), 4);
    assert!(odd.agents.iter().all(|a| a.depth == 0));
    // Names that merely look related are not lineage.
    let guess = parse_activity(&json!({"activity":{"agents":[
        {"agent":"claude-1","state":"idle"},{"agent":"claude-1-child","state":"idle"}]}}));
    assert!(guess.agents.iter().all(|a| a.depth == 0));
    // A deep chain stays listed, indented no further than the cap.
    let chain: Vec<Value> = (0..8)
        .map(|i| {
            json!({"agent": format!("n{i}"), "parent": (i > 0).then(|| format!("n{}", i - 1)),
            "state": "idle"})
        })
        .collect();
    let deep = parse_activity(&json!({"activity":{"agents": chain}}));
    assert_eq!(deep.agents.len(), 8);
    assert_eq!(deep.agents.iter().map(|a| a.depth).max(), Some(MAX_DEPTH));
}

#[test]
fn processes_are_only_what_agents_started_grouped_by_agent_with_shells_folded() {
    let sh = |agent: &str, label: &str, program: &str, secs: u64| {
        json!({"kind":"process","label":label,"program":program,"foreground":false,
            "agent":agent,"secs":secs,"pane":"p1","tab":"t1","workspace":"w1"})
    };
    let state = {
        let mut state = agents_across_tabs();
        state.activity = parse_activity(&json!({"activity":{
            "agents":[
                {"agent":"claude-1111","kind":"claude","state":"working","pane":"p1","tab":"t1","workspace":"w1"},
                {"agent":"codex-3333","kind":"codex","state":"idle","pane":"p3","tab":"t2","workspace":"w1"}],
            "background":[
                sh("codex-3333", "zsh", "zsh", 5),
                sh("claude-1111", "zsh", "zsh", 30),
                sh("claude-1111", "rust-analyzer", "rust-analyzer", 600),
                sh("claude-1111", "zsh", "zsh", 12),
                sh("claude-1111", "zsh", "zsh", 7),
                // The person's own shell: no agent owns it, so it is not listed.
                {"kind":"process","label":"zsh","program":"zsh","foreground":true,"secs":9,
                    "pane":"p9","tab":"t9","workspace":"w1"},
                {"kind":"job","label":"cargo build","secs":3,"agent":"codex-3333","started_by":{"client":"c4"}},
                {"kind":"job","label":"make","secs":4,"started_by":{"client":"c5"}}]}}));
        state
    };
    assert_eq!(
        state.activity.background.len(),
        8,
        "Core's list stays complete"
    );
    let rows: Vec<(String, usize, Option<&str>)> = state
        .activity
        .owned
        .iter()
        .map(|b| (b.label.clone(), b.count, b.owner.as_deref()))
        .collect();
    assert_eq!(
        rows,
        [
            ("rust-analyzer".to_owned(), 1, Some("claude-1111")),
            ("3 shells".to_owned(), 3, Some("claude-1111")),
            ("zsh".to_owned(), 1, Some("codex-3333")),
            ("cargo build".to_owned(), 1, Some("codex-3333")),
        ],
        "grouped by agent in agent order; three shells are one counted row"
    );
    assert_eq!(state.activity.owned[1].secs, 30, "the oldest's age");
    assert!(!state.activity.owned.iter().any(|b| b.foreground));
}

#[test]
fn each_agent_kind_has_its_own_icon_from_data_and_unknown_kinds_share_one() {
    use crate::app::process_manifest::Manifest;
    let shipped = Manifest::shipped();
    let kinds = [
        "claude", "codex", "copilot", "opencode", "gemini", "amp", "droid", "pi",
    ];
    let glyph = |m: &Manifest, kind: &str| {
        m.lookup(&super::agents::kind_tile(m, kind).to_lowercase())
            .map(|icon| icon.glyph)
    };
    let glyphs: std::collections::HashSet<_> =
        kinds.iter().filter_map(|k| glyph(&shipped, k)).collect();
    assert_eq!(
        glyphs.len(),
        kinds.len(),
        "a distinct glyph per kind, not only a hue"
    );
    assert!(
        glyphs
            .iter()
            .all(|g| !["agent", "run"].contains(&g.as_str())),
        "none of them is the common glyph"
    );
    // Kinds in no line share the one common agent glyph: a name no entry has, and the names of
    // editors that are not Core agent kinds.
    for kind in ["someone-elses-agent", "custom", "cursor", "bob"] {
        assert_eq!(
            super::agents::kind_tile(&shipped, kind),
            format!("{}agent", crate::app::process_manifest::GLYPH_TOKEN),
            "{kind}"
        );
    }
    // A user line re-icons a kind or gives a new kind a mark: a local manifest, no global state.
    let user = Manifest::with_user("go #112233 claude; python #445566 mykind");
    assert_eq!(glyph(&user, "claude").as_deref(), Some("go"));
    assert_eq!(glyph(&user, "mykind").as_deref(), Some("python"));
}

#[test]
fn an_agent_of_an_unknown_kind_keeps_the_common_glyph_whatever_its_pane_runs() {
    let mut state = agents_across_tabs();
    let mut rows = state.rows.clone();
    rows[0].tile = Some("node".into());
    rows[0].process = Some("node".into());
    state.replace_pane_rows(rows);
    let mut agent = state.activity.agents[0].clone();
    agent.kind = Some("mystery-kind".into());
    assert!(
        agent.place.is_some(),
        "the agent has a pane whose tile is node"
    );
    assert_eq!(super::agents::agent_tile(&state, &agent), ":agent");
}

#[test]
fn a_family_is_placed_by_its_most_urgent_member_and_siblings_keep_a_stable_order() {
    let activity = parse_activity(&json!({"activity":{"agents":[
        {"agent":"calm","state":"idle"},
        {"agent":"b-late","state":"idle","parent":"calm"},
        {"agent":"a-early","state":"idle","parent":"calm"},
        {"agent":"lone-worker","state":"working"},
        {"agent":"stuck-child","state":"blocked","parent":"quiet-parent"},
        {"agent":"quiet-parent","state":"idle"}]}}));
    let order: Vec<&str> = activity
        .tree
        .iter()
        .map(|i| activity.agents[*i].name.as_str())
        .collect();
    assert_eq!(
        order,
        [
            "quiet-parent",
            "stuck-child",
            "lone-worker",
            "calm",
            "a-early",
            "b-late"
        ],
        "the blocked child brings its family to the top; siblings sort by name"
    );
    // Core's own order of `agents` is untouched (the Activity view uses it).
    assert_eq!(activity.agents[0].name, "calm");
}

#[test]
fn the_sidebar_leaves_core_s_process_list_whole_for_the_activity_view_and_inbox() {
    let activity = parse_activity(&json!({"activity":{"agents":[
        {"agent":"a","state":"idle","pane":"p1"}],
        "background":[
            {"kind":"process","label":"npm","program":"npm","secs":9},
            {"kind":"process","label":"node","program":"node","agent":"a","secs":9},
            {"kind":"job","label":"x","secs":1,"started_by":{"client":"human"}}]}}));
    assert_eq!(
        activity.background.len(),
        3,
        "nothing is removed from Core's list"
    );
    assert_eq!(
        activity.owned.len(),
        1,
        "the sidebar lists what an agent started"
    );
}

#[test]
fn an_untitled_pane_names_nothing_and_equal_titles_are_told_apart_by_tab_then_folder() {
    let mut state = agents_across_tabs();
    // A pane with no title (Core's placeholder): the agent keeps its kind's name.
    let mut rows = state.rows.clone();
    rows[0].titled = false;
    rows[0].title = "Terminal".into();
    state.replace_pane_rows(rows);
    assert_eq!(state.agent_label(&state.activity.agents[0]), "Claude");
    // Two sessions whose program sets one constant title.
    let mut rows = state.rows.clone();
    for row in &mut rows[..2] {
        row.title = "Claude Code".into();
        row.titled = true;
    }
    rows[0].folder = "api".into();
    rows[1].folder = "api".into();
    state.replace_pane_rows(rows);
    state.navigator = vec![NavigatorRow::Tab(navigator::TabRow {
        id: "t1".into(),
        title: "orch".into(),
        ..plain_tab(2, None)
    })];
    let mut rows = state.rows.clone();
    rows[1].folder = "web".into();
    state.replace_pane_rows(rows);
    let (a, b) = (&state.activity.agents[0], &state.activity.agents[1]);
    assert_eq!(state.agent_label(a), "Claude Code \u{b7} orch \u{b7} api");
    assert_eq!(state.agent_label(b), "Claude Code \u{b7} orch \u{b7} web");
}

#[test]
fn the_drawn_process_rows_are_the_folded_ones_in_every_placement() {
    let mut state = agents_across_tabs();
    state.activity = parse_activity(&json!({"activity":{
        "agents":[{"agent":"a","kind":"claude","state":"working","pane":"p1","tab":"t1","workspace":"w1"}],
        "background":[
            {"kind":"process","label":"zsh","program":"zsh","foreground":false,"agent":"a","secs":3},
            {"kind":"process","label":"zsh","program":"zsh","foreground":false,"agent":"a","secs":4},
            {"kind":"process","label":"zsh","program":"zsh","foreground":false,"agent":"a","secs":5},
            {"kind":"process","label":"rust-analyzer","program":"rust-analyzer","foreground":false,"agent":"a","secs":9},
            {"kind":"process","label":"npm","program":"npm","foreground":false,"secs":9}]}}));
    for titlebar in [false, true] {
        state.tabs_titlebar = titlebar;
        let words = words_of(&drawn_sidebar(
            &state,
            [0.0, 0.0, 308.0, 700.0],
            [-1.0, -1.0],
        ));
        assert!(
            words.iter().any(|w| w == "3 shells"),
            "{titlebar}: {words:?}"
        );
        assert!(
            words.iter().any(|w| w == "rust-analyzer"),
            "{titlebar}: {words:?}"
        );
        assert!(
            !words.iter().any(|w| w == "npm"),
            "a person's own program is not listed"
        );
        assert_eq!(words.iter().filter(|w| *w == "zsh").count(), 0, "{words:?}");
    }
}

#[test]
fn an_agent_row_has_three_lines_and_its_state_word_stays_when_hovered() {
    let mut state = agents_across_tabs();
    state
        .workspace_names
        .insert("w1".into(), "Alpha workspace".into());
    let mut rows = state.rows.clone();
    for row in &mut rows {
        row.branch = Some("feat/x".into());
        row.cwd = Some("/Users/someone/code/project/crates/deep/er".into());
    }
    state.replace_pane_rows(rows);
    state.activity = parse_activity(&json!({"activity":{"agents":[
        {"agent":"a","kind":"claude","state":"blocked","pane":"p1","tab":"t1","workspace":"w1"}],
        "background":[]}}));
    let rect = [0.0, 0.0, 308.0, 700.0];
    let layout = state.sidebar_view(rect);
    let (row, _) = layout.agents.rows[0];
    assert_eq!(row[3], 62.0, "an agent row is three lines tall");
    for pointer in [[-1.0, -1.0], [row[0] + 40.0, row[1] + 20.0]] {
        let words = words_of(&drawn_sidebar(&state, rect, pointer));
        assert!(
            words
                .iter()
                .any(|w| w == "Alpha workspace \u{b7} claude \u{b7} feat/x"),
            "{pointer:?}: {words:?}"
        );
        assert!(
            words.iter().any(|w| w.contains("code/project")),
            "{words:?}"
        );
        assert!(
            words.iter().any(|w| w == "Needs input"),
            "the state word stays on a hovered row: {words:?}"
        );
    }
}

#[test]
fn every_agent_state_word_is_drawn_whole_at_the_minimum_width_nested_and_hovered() {
    use crate::app::agent_ui::Dot;
    let mut state = agents_across_tabs();
    state.activity = parse_activity(&json!({"activity":{"agents":[
        {"agent":"a","kind":"claude","state":"idle","pane":"p1","tab":"t1","workspace":"w1"},
        {"agent":"b","kind":"claude","state":"idle","parent":"a","pane":"p2","tab":"t1","workspace":"w1"},
        {"agent":"c","kind":"claude","state":"idle","parent":"b","pane":"p3","tab":"t2","workspace":"w1"},
        {"agent":"d","kind":"claude","state":"idle","parent":"c","pane":"p4","tab":"t2","workspace":"w1"}],
        "background":[]}}));
    let rect = [0.0, 0.0, 210.0, 700.0];
    let cases = [
        (Dot::Approval, "Needs you"),
        (Dot::Blocked, "Needs input"),
        (Dot::Working, "Working"),
        (Dot::Background, "Background"),
        (Dot::Failed, "Failed"),
        (Dot::Unseen, "Done"),
        (Dot::Idle, "Idle"),
        (Dot::Unknown, "Unknown"),
    ];
    for (dot, word) in cases {
        for agent in &mut state.activity.agents {
            agent.dot = dot;
        }
        assert_eq!(state.activity.agents[3].depth, 3);
        let layout = state.sidebar_view(rect);
        let deepest = layout
            .agents
            .rows
            .iter()
            .find(|(_, item)| *item == super::agents::Item::Agent(state.activity.tree[3]))
            .expect("the deepest agent is listed")
            .0;
        for pointer in [[-1.0, -1.0], [deepest[0] + 60.0, deepest[1] + 10.0]] {
            let scene = drawn_sidebar(&state, rect, pointer);
            let drawn = words_of(&scene).iter().filter(|w| *w == word).count();
            assert_eq!(drawn, 4, "{word} on all four rows at 210 pt, {pointer:?}");
            // The whole capsule fits inside the row it is drawn on.
            for text in scene.texts().iter().filter(|t| t.text == word) {
                assert!(
                    text.rect[0] + text.rect[2] <= rect[2] + 0.01,
                    "{word} is cut off"
                );
            }
        }
    }
}

/// A tab's word is its agent row's word, from the same data, in every state Core can report.
#[test]
fn an_agents_tab_reads_the_same_word_as_its_agent_row() {
    let cases: [(&str, bool, Value, &str); 7] = [
        ("idle", false, Value::Null, "Idle"),
        ("unknown", false, Value::Null, "Unknown"),
        ("idle", true, Value::Null, "Done"),
        ("working", false, Value::Null, "Working"),
        ("idle", false, json!({"kind":"background"}), "Background"),
        ("blocked", false, json!({"kind":"approval"}), "Needs you"),
        ("blocked", false, json!({"kind":"input"}), "Needs input"),
    ];
    for (agent_state, unseen, wait, word) in cases {
        let mut state = agents_across_tabs();
        state.activity = parse_activity(&json!({"activity":{"agents":[
            {"agent":"solo","kind":"claude","state":agent_state,"unseen":unseen,"wait":wait,
             "pane":"p1","tab":"t1","workspace":"w1","session":"s1"}],"background":[]}}));
        let tab = navigator::TabRow {
            id: "t1".into(),
            ..plain_tab(1, None)
        };
        let row = state.activity.agents.first().map(chip_word).unwrap();
        let (_, tab_word) = state.tab_word(&tab).expect("an agent's tab has a word");
        assert_eq!(row.0, word, "the agent row for {agent_state}");
        assert_eq!(tab_word, row.0, "the tab for {agent_state}");
        let mut scene = UiScene::default();
        draw::draw_tab_row_with(
            &mut scene,
            [0.0, 0.0, 210.0, 46.0],
            &tab,
            state.tab_word(&tab),
            false,
            [-1.0, -1.0],
            crate::app::appearance::Appearance::default().colors(false, false),
            &crate::app::appearance::Appearance::default(),
            true,
        );
        assert!(
            words_of(&scene).iter().any(|text| text == word),
            "the tab row draws {word}"
        );
    }
    // A tab holding several agents reads the most urgent one's word, and a plain tab has none.
    let mut state = agents_across_tabs();
    state.activity = parse_activity(&json!({"activity":{"agents":[
        {"agent":"calm","kind":"claude","state":"idle","pane":"p1","tab":"t1"},
        {"agent":"stuck","kind":"claude","state":"blocked","wait":{"kind":"approval"},
         "pane":"p2","tab":"t1"}],"background":[]}}));
    let tab = navigator::TabRow {
        id: "t1".into(),
        ..plain_tab(2, None)
    };
    assert_eq!(state.tab_word(&tab).unwrap().1, "Needs you");
    assert!(
        state
            .tab_word(&navigator::TabRow {
                id: "t9".into(),
                ..plain_tab(1, None)
            })
            .is_none()
    );
}

/// A pane with an agent that the activity list does not hold (not read yet, or past its cap)
/// still gets the row's Unknown word; a plain shell tab gets none. Failed also matches its row.
#[test]
fn a_live_agent_pane_missing_from_the_activity_list_reads_unknown() {
    let mut state = agents_across_tabs();
    state.activity = parse_activity(&json!({"activity":{"agents":[],"background":[]}}));
    let tab = |has_agent| navigator::TabRow {
        id: "t1".into(),
        has_agent,
        ..plain_tab(1, None)
    };
    assert_eq!(state.tab_word(&tab(true)).unwrap().1, "Unknown");
    assert!(state.tab_word(&tab(false)).is_none());
    state.activity = parse_activity(&json!({"activity":{"agents":[
        {"agent":"x","kind":"claude","state":"failed","pane":"p1","tab":"t1"}],"background":[]}}));
    assert_eq!(state.tab_word(&tab(true)).unwrap().1, "Failed");
}

#[test]
fn a_thousand_agents_with_one_title_are_told_apart_in_one_pass() {
    let mut state = agents_across_tabs();
    let base = state.rows[0].clone();
    let agents: Vec<Value> = (0..1000)
        .map(|i| {
            json!({"agent": format!("claude-{i}"), "kind": "claude", "state": "idle",
                "pane": format!("p{i}"), "tab": "t1", "workspace": "w1"})
        })
        .collect();
    state.activity = parse_activity(&json!({"activity":{"agents": agents,"background":[]}}));
    state.replace_pane_rows(
        (0..1000)
            .map(|i| PaneRow {
                pane: format!("p{i}"),
                title: "Claude Code".into(),
                titled: true,
                title_from_template: false,
                folder: format!("dir{i}"),
                ..base.clone()
            })
            .collect(),
    );
    state.navigator = vec![NavigatorRow::Tab(navigator::TabRow {
        id: "t1".into(),
        title: "orch".into(),
        ..plain_tab(1, None)
    })];
    let labels = state.agent_labels();
    assert_eq!(labels.len(), 1000);
    assert_eq!(labels[7], "Claude Code \u{b7} orch \u{b7} dir7");
    let unique: std::collections::HashSet<_> = labels.iter().collect();
    assert_eq!(unique.len(), 1000, "equal titles are still told apart");
    // The one set of labels serves every row description.
    let item = crate::app::panels::agents::Item::Agent(7);
    assert_eq!(
        state.item_description_with(item, &labels),
        state.item_description(item)
    );
}

#[test]
fn a_tab_is_spoken_with_its_full_background_wording_and_count() {
    let mut state = agents_across_tabs();
    state.activity = parse_activity(&json!({"activity":{"agents":[],"background":[]}}));
    let tab = |status| navigator::TabRow {
        id: "t1".into(),
        status,
        ..plain_tab(1, None)
    };
    assert_eq!(
        state.tab_spoken_word(&tab(Some(Status::Background(Some(3))))),
        Some("Waiting on background (3)".to_owned())
    );
    assert_eq!(
        state.tab_spoken_word(&tab(Some(Status::Failed))),
        Some("Failed".to_owned())
    );
    // An approval is spoken as "Approval", as a workspace is; the pill says "Needs you".
    assert_eq!(
        state.tab_spoken_word(&tab(Some(Status::Approval))),
        Some("Approval".to_owned())
    );
    assert_eq!(Status::Approval.tag(), "Needs you");
    // The short tag is for the visible pill only.
    assert_eq!(Status::Background(Some(3)).tag(), "Background");
}
