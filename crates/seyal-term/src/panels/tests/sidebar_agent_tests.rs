//! The agents section of the sidebar: agent rows, lineage, icons and state words.
use super::sidebar_tests::{drawn_sidebar, plain_tab, words_of};
use super::*;
use crate::app::panels::agents::dot_word;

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
        agent_title: None,
        agent_title_task: false,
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
        typed_ssh: None,
        exited: false,
        ended: None,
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
    assert_eq!(
        layout.rows.len(),
        4,
        "a started or child agent is still an agent row"
    );
    assert_eq!(state.agents_count(), 4, "processes are not counted");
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
    for (title, agent_title, expected) in [
        ("⠏ Build recovery", Some("Build recovery"), "Build recovery"),
        ("⠏", Some(""), "Claude"),
        ("⠏ Build recovery", None, "⠏ Build recovery"),
    ] {
        let rows = pane_rows(&json!({"rows":[
            {"pane":"p1","title":title,"agent_title":agent_title,"cwd":"/"}
        ]}));
        state.replace_pane_rows(rows);
        assert_eq!(state.agent_labels()[index], expected);
        assert!(
            state
                .item_description(super::agents::Item(index))
                .unwrap()
                .starts_with(&format!("Agent {expected}, Working"))
        );
    }
}

#[test]
fn a_process_in_activity_uses_the_same_agent_name_as_the_sidebar() {
    let state = agents_across_tabs();
    let rows = state.act_rows();
    assert_eq!(rows[0].name, "rust-analyzer");
    assert!(rows[0].sub.contains("orch-374"), "{}", rows[0].sub);
    assert_eq!(rows[0].place.as_ref().unwrap().pane, "p1");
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
        assert_eq!(state.agents_count(), 60, "{placement}: nothing is dropped");
        assert!(!layout.rows.is_empty(), "{placement}");
        assert!(
            layout.rows.len() < 60 && layout.more.is_some(),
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
        // Scrolled to the end, the last agent is reachable.
        state.agents_first = usize::MAX;
        let end = state.sidebar_view(rect).agents;
        assert!(
            end.rows
                .iter()
                .any(|(_, item)| *item == super::agents::Item(*state.activity.tree.last().unwrap())),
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
fn each_agent_kind_has_its_own_icon_from_data_and_unknown_kinds_share_one() {
    use crate::app::process_manifest::Manifest;
    let shipped = Manifest::shipped();
    let kinds = [
        ("claude", "monogram-cl"),
        ("codex", "monogram-cx"),
        ("copilot", "monogram-cp"),
        ("opencode", "monogram-oc"),
        ("gemini", "monogram-gm"),
        ("amp", "monogram-am"),
        ("droid", "monogram-dr"),
        ("pi", "monogram-pi"),
    ];
    let glyph = |m: &Manifest, kind: &str| {
        m.lookup(&super::agents::kind_tile(m, kind).to_lowercase())
            .map(|icon| icon.glyph)
    };
    for (kind, expected) in kinds {
        assert_eq!(glyph(&shipped, kind).as_deref(), Some(expected));
    }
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
fn one_codex_agent_and_eight_processes_use_one_sidebar_row() {
    let processes: Vec<Value> = [
        "codex",
        "codex",
        "seyal-term",
        "python",
        "node_repl",
        "node_repl",
        "rust-analyzer",
        "codex-code-host",
    ]
    .into_iter()
    .map(|program| {
        json!({"kind":"process", "label":program,
            "program":program, "agent":"codex-1234", "pane":"p1"})
    })
    .collect();
    let mut state = PanelsState::new();
    state.tabs_titlebar = true;
    state.activity = parse_activity(&json!({"activity":{
        "agents":[{"agent":"codex-1234", "kind":"codex", "state":"working", "pane":"p1",
            "subagents":[{"kind":"reviewer"}]}],
        "background": processes
    }}));
    assert_eq!(state.agents_count(), 1);
    let rect = [0.0, 0.0, 260.0, 700.0];
    assert_eq!(state.sidebar_view(rect).agents.rows.len(), 1);
    let words = words_of(&drawn_sidebar(&state, rect, [-1.0, -1.0]));
    for word in ["Agents", "1", "Codex"] {
        assert!(words.iter().any(|text| text == word), "{word}: {words:?}");
    }
    let agent = &state.activity.agents[0];
    let details = state.agent_hover_details(agent, None, None, "Codex");
    assert!(details.iter().any(|text| text == "Subagents · 1"));
    assert!(
        words
            .iter()
            .all(|text| text != "rust-analyzer" && text != "seyal-term")
    );
    assert_eq!(state.act_rows().len(), 8);
    state.rail = true;
    let rail = state.sidebar_view([0.0, 0.0, RAIL_WIDTH, 700.0]).agents;
    assert_eq!(rail.rows.len(), 1);
    assert!(rail.more.is_none());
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
fn the_sidebar_stays_agent_only_in_both_tab_placements() {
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
        assert!(words.iter().any(|word| word == "a"));
        assert!(words.iter().any(|word| word == "Claude"));
        assert!(words.iter().all(|word| word != "a, Claude"));
        assert!(
            words
                .iter()
                .all(|w| !matches!(w.as_str(), "3 shells" | "zsh" | "rust-analyzer" | "npm")),
            "{titlebar}: {words:?}"
        );
    }
    let names: Vec<_> = state.act_rows().into_iter().map(|row| row.name).collect();
    assert_eq!(names, ["zsh", "zsh", "zsh", "rust-analyzer", "npm"]);
}

#[test]
fn agent_hover_qualifies_exited_and_inferred_remote_locations() {
    let mut state = agents_across_tabs();
    for (identity, keep, omit) in [
        (
            json!({"connection":"local", "stale":true}),
            vec![
                "Last known location",
                "/transport/folder",
                "Last known branch",
                "Process has exited",
            ],
            vec!["Program · ssh"],
        ),
        (
            json!({"connection":"remote", "connection_basis":"program_name",
                "typed":{"destination":"build-host"}}),
            vec!["SSH destination · build-host", "read from the ssh command"],
            vec!["/transport/folder", "topic-branch", "Program · ssh"],
        ),
    ] {
        state.replace_pane_rows(pane_rows(&json!({"rows":[{
            "pane":"p1", "identity":identity, "cwd":"/transport/folder",
            "process":"ssh", "branch":"topic-branch"
        }]})));
        let agent = &state.activity.agents[0];
        let details = state
            .agent_hover_details(agent, None, None, "Task")
            .join(" | ");
        for text in keep {
            assert!(details.contains(text), "{text}: {details}");
        }
        for text in omit {
            assert!(!details.contains(text), "{text}: {details}");
        }
    }
}

#[test]
fn an_agent_row_keeps_its_details_and_has_no_redundant_button_on_hover() {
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
    assert_eq!(row[3], 44.0, "two lines and room for the mark");
    let details = state.agent_hover_details(&state.activity.agents[0], None, None, "a");
    assert!(details.iter().any(|word| word.contains("code/project")));
    assert!(details.iter().any(|word| word.contains("feat/x")));
    for pointer in [[-1.0, -1.0], [row[0] + 40.0, row[1] + 20.0]] {
        let scene = drawn_sidebar(&state, rect, pointer);
        let texts: Vec<_> = scene
            .texts()
            .into_iter()
            .filter(|text| {
                let text_x = row[0] + 8.0 + crate::app::icon_metrics::TILE_ROW + 10.0;
                text.rect[0] >= text_x && (row[1]..row[1] + row[3]).contains(&text.rect[1])
            })
            .collect();
        assert_eq!(texts.len(), 2);
        assert!(texts[0].rect[1] + texts[0].rect[3] <= texts[1].rect[1]);
        assert_eq!(texts[0].text, "a");
        assert_eq!(
            texts[1].text, "Claude",
            "the name appears only in the first line"
        );
        let words = words_of(&scene);
        assert!(
            !words
                .iter()
                .any(|w| matches!(w.as_str(), "Needs you" | "Show"))
        );
    }
}

#[test]
fn agent_rows_have_an_accessible_state_and_a_trailing_shape_only_when_reported() {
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
        (Dot::Approval, "Approval"),
        (Dot::Blocked, "Needs you"),
        (Dot::Working, "Working"),
        (Dot::Background, "Waiting on background"),
        (Dot::Failed, "Failed"),
        (Dot::Unseen, "Done"),
        (Dot::Idle, "Idle"),
        (Dot::Unknown, ""),
    ];
    for (dot, word) in cases {
        for agent in &mut state.activity.agents {
            agent.dot = dot;
        }
        assert_eq!(state.activity.agents[3].depth, 3);
        let layout = state.sidebar_view(rect);
        let (deepest, item) = *layout
            .agents
            .rows
            .iter()
            .find(|(_, item)| *item == super::agents::Item(state.activity.tree[3]))
            .expect("the deepest agent is listed");
        let accessible = state.item_description(item).unwrap();
        if word.is_empty() {
            assert!(!accessible.contains("Unknown"), "{accessible:?}");
        } else {
            assert!(accessible.contains(word), "{accessible:?}");
        }
        for pointer in [[-1.0, -1.0], [deepest[0] + 60.0, deepest[1] + 10.0]] {
            let scene = drawn_sidebar(&state, rect, pointer);
            let [x, y, w, h] = deepest;
            assert!(
                word.is_empty()
                    || !scene
                        .texts()
                        .iter()
                        .any(|text| { (y..y + h).contains(&text.rect[1]) && text.text == word })
            );
            let title = scene
                .texts()
                .into_iter()
                .find(|text| text.rect[1] == y + 4.0)
                .expect("the agent title is shown");
            let reserved = if matches!(dot, Dot::Unknown | Dot::Idle) {
                0.0
            } else {
                15.0
            };
            assert_eq!(title.rect[0] + title.rect[2], x + w - 8.0 - reserved);
            let badge = [x + w - 8.0 - 22.0, y + 4.0, 22.0, 22.0];
            assert!(!scene.shapes().iter().any(|shape| shape.rect == badge));
        }
    }
}

/// A tab keeps its agent's reported state, but only the detail card draws the word.
#[test]
fn an_agents_tab_reads_the_same_word_as_its_agent_row() {
    let cases: [(&str, bool, Value, &str); 7] = [
        ("idle", false, Value::Null, "Idle"),
        ("unknown", false, Value::Null, "Unknown"),
        ("idle", true, Value::Null, "Done"),
        ("working", false, Value::Null, "Working"),
        ("idle", false, json!({"kind":"background"}), "Background"),
        ("blocked", false, json!({"kind":"approval"}), "Needs you"),
        ("blocked", false, json!({"kind":"input"}), "Needs you"),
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
        let row = state
            .activity
            .agents
            .first()
            .map(|agent| dot_word(agent.dot))
            .unwrap();
        let tab_word = state.tab_word(&tab);
        assert_eq!(row.0, word, "the agent row for {agent_state}");
        assert_eq!(
            tab_word.as_ref().map(|(_, w)| w.as_str()),
            (word != "Unknown").then_some(word)
        );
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
            None,
        );
        assert!(
            !words_of(&scene).iter().any(|text| text == word),
            "the tab row has only a mark, not the word {word}"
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
/// gets no fabricated state; a plain shell tab gets none. Failed still matches its row.
#[test]
fn a_live_agent_pane_missing_from_the_activity_list_has_no_state() {
    let mut state = agents_across_tabs();
    state.activity = parse_activity(&json!({"activity":{"agents":[],"background":[]}}));
    let tab = |has_agent| navigator::TabRow {
        id: "t1".into(),
        has_agent,
        ..plain_tab(1, None)
    };
    assert!(state.tab_word(&tab(true)).is_none());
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
                agent_title: None,
                agent_title_task: false,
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
    let item = crate::app::panels::agents::Item(7);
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
    assert_eq!(
        state.tab_spoken_word(&tab(Some(Status::AwaitingInput))),
        Some("Needs you".to_owned())
    );
    assert_eq!(Status::AwaitingInput.tag(), "Needs you");
    // The short tag is for the visible pill only.
    assert_eq!(Status::Background(Some(3)).tag(), "Background");
}

#[test]
fn the_agent_in_the_focused_pane_is_the_one_marked_in_the_list() {
    let mut state = agents_across_tabs();
    let marked = |state: &PanelsState| -> Vec<String> {
        state
            .activity
            .agents
            .iter()
            .filter(|a| state.agent_is_in_focused_pane(a))
            .map(|a| a.name.clone())
            .collect()
    };
    assert!(marked(&state).is_empty(), "no pane has focus");
    let mut rows = state.rows.clone();
    rows[2].focused = true;
    state.replace_pane_rows(rows);
    assert_eq!(marked(&state), ["codex-3333"]);
    let mut rows = state.rows.clone();
    rows[2].focused = false;
    rows[1].focused = true;
    state.replace_pane_rows(rows);
    assert_eq!(marked(&state), ["claude-2222"], "focus moves the mark");
}

#[test]
fn two_agents_in_one_focused_pane_mark_only_the_one_the_pane_names() {
    let mut state = agents_across_tabs();
    let agent = |name: &str| {
        json!({"agent": name, "kind": "claude", "state": "working", "pane": "p1", "tab": "t1",
            "workspace": "w1", "parent": Value::Null, "subagents": []})
    };
    state.activity = parse_activity(&json!({"activity":{
        "agents":[agent("lead"), agent("helper")], "background":[],
        "active":{"workspace":"w1","tab":"t1"}}}));
    let marked = |state: &PanelsState| -> Vec<String> {
        state
            .activity
            .agents
            .iter()
            .filter(|a| state.agent_is_in_focused_pane(a))
            .map(|a| a.name.clone())
            .collect()
    };
    let mut rows = state.rows.clone();
    rows[0].focused = true;
    state.replace_pane_rows(rows.clone());
    assert_eq!(
        marked(&state),
        ["lead", "helper"],
        "an unnamed pane marks the pane's agents"
    );
    rows[0].agent = Some(AgentChip {
        has_projection: false,
        projection: None,
        name: "helper".into(),
        kind: None,
        state: "working".into(),
        source: "claimed".into(),
        message: None,
        run_id: None,
        parent_run_id: None,
        root_run_id: None,
        driver: None,
        task_id: None,
        task_status: None,
        task_parent: None,
        task_thread: None,
    });
    state.replace_pane_rows(rows.clone());
    assert_eq!(marked(&state), ["helper"]);
    rows[0].agent.as_mut().unwrap().name = "not-listed".into();
    state.replace_pane_rows(rows);
    assert_eq!(
        marked(&state),
        ["lead", "helper"],
        "an unlisted name falls back to the pane"
    );
}

#[test]
fn p10_exact_run_evidence_puts_completion_count_on_the_lead_row() {
    let mut state = PanelsState::new();
    state.tabs_titlebar = true;
    let rows = json!({"rows":[
        {"pane":"p0","agent_title":"Add refunds","agent":{"agent":"lead","run_id":"lead-run"}},
        {"pane":"p1","agent_title":"Add refund endpoint","agent":{"agent":"api","run_id":"api-run"}},
        {"pane":"p2","agent_title":"Write refund tests","agent":{"agent":"tests","run_id":"tests-run"}},
        {"pane":"p3","agent_title":"Update refund guide","agent":{"agent":"docs","run_id":"docs-run"}}
    ],"activity":{"agents":[
        {"agent":"lead","kind":"codex","pane":"p0","tab":"t1","workspace":"w1","state":"working"},
        {"agent":"api","kind":"codex","pane":"p1","tab":"t1","workspace":"w1","parent":"lead","state":"done"},
        {"agent":"tests","kind":"codex","pane":"p2","tab":"t1","workspace":"w1","parent":"lead","state":"waiting"},
        {"agent":"docs","kind":"codex","pane":"p3","tab":"t1","workspace":"w1","parent":"lead","state":"working"}
    ]}});
    state.replace_pane_rows(pane_rows(&rows));
    state.activity = parse_activity(&rows);
    state.run_evidence = Some(RunEvidence {
        run_id: "lead-run".into(),
        task_count: Some(3),
        tasks: [
            ("api-run", "done"),
            ("tests-run", "waiting"),
            ("docs-run", "running"),
        ]
        .into_iter()
        .map(|(run, status)| RunTask {
            run_id: Some(run.into()),
            status: status.into(),
            ..RunTask::default()
        })
        .collect(),
        ..RunEvidence::default()
    });
    let rect = [0.0, 0.0, 260.0, 560.0];
    let agent_layout = state.sidebar_view(rect).agents;
    assert_eq!(agent_layout.rows.len(), 4);
    assert_eq!(state.activity.agents[agent_layout.rows[0].1.0].name, "lead");
    let draw = |state: &PanelsState| words_of(&drawn_sidebar(state, rect, [-1.0, -1.0]));
    assert_eq!(
        draw(&state)
            .iter()
            .filter(|text| text.contains("1 of 3 done"))
            .count(),
        1
    );
    state.run_evidence.as_mut().unwrap().tasks_truncated = true;
    assert!(!draw(&state).iter().any(|text| text.contains("of 3 done")));
}
