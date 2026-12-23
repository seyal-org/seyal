use super::*;

fn drawn_sidebar(state: &PanelsState, rect: Rect, pointer: Point) -> UiScene {
    let colors = super::super::super::appearance::Appearance::default().colors(false, false);
    let mut scene = UiScene::default();
    draw_sidebar_with(
        &mut scene,
        rect,
        state,
        pointer,
        colors,
        &super::super::super::appearance::Appearance::default(),
        None,
    );
    scene
}

fn words_of(scene: &UiScene) -> Vec<String> {
    scene.texts().iter().map(|t| t.text.clone()).collect()
}

#[test]
fn the_agents_section_is_pinned_under_the_tabs_and_the_tab_list_keeps_the_rest() {
    let rect = [0.0, 0.0, 240.0, 600.0];
    let mut state = busy(3, 2);
    state.agents_height = 420.0;
    let layout = state.sidebar_view(rect);
    let [_, sy, _, sh] = layout.agents.section;
    assert_eq!(
        sy + sh,
        600.0 - 44.0,
        "pinned to the bottom, above the host footer"
    );
    assert!(layout.rows.iter().all(|(row, _)| row[1] + row[3] <= sy));
    assert_eq!(
        layout.agents.rows.len(),
        5,
        "three agents and two processes"
    );
    let captions: Vec<_> = layout.agents.captions.iter().map(|(_, c)| *c).collect();
    assert_eq!(captions, ["Agents", "Processes"]);
    let words = words_of(&drawn_sidebar(&state, rect, [-1.0, -1.0]));
    for word in ["Agents & processes", "a0", "a2", "job0", "job1"] {
        assert!(words.iter().any(|w| w == word), "{word} in {words:?}");
    }
}

#[test]
fn the_agents_section_folds_to_its_header_and_never_disappears() {
    let rect = [0.0, 0.0, 240.0, 600.0];
    let mut state = busy(3, 2);
    let open = state.sidebar_view(rect).agents;
    state.agents_collapsed = true;
    let folded = state.sidebar_view(rect).agents;
    assert!(folded.rows.is_empty());
    assert!(
        folded.section[3] >= super::agents::AGENTS_HEADER && folded.section[3] < open.section[3]
    );
    assert!(folded.header[3] > 0.0, "the header stays");
    assert!(
        words_of(&drawn_sidebar(&state, rect, [-1.0, -1.0]))
            .contains(&"Agents & processes".to_owned())
    );
    // With nothing running it still says so.
    let empty = PanelsState::new();
    let words = words_of(&drawn_sidebar(&empty, rect, [-1.0, -1.0]));
    assert!(words.iter().any(|w| w == "Agents & processes"));
    assert!(
        words
            .iter()
            .any(|w| w.starts_with("No agents or processes"))
    );
}

#[test]
fn the_divider_resizes_the_section_within_limits() {
    let rect = [0.0, 0.0, 240.0, 600.0];
    let mut state = busy(2, 1);
    let before = state.sidebar_view(rect).agents.section[3];
    state.agents_height = before + 40.0;
    assert_eq!(state.sidebar_view(rect).agents.section[3], before + 40.0);
    state.agents_height = 5000.0;
    assert!(state.sidebar_view(rect).agents.section[3] <= 600.0 * 0.7 + 0.01);
    state.agents_height = 0.0;
    assert!(state.sidebar_view(rect).agents.section[3] >= super::agents::AGENTS_HEADER + 56.0);
    let layout = state.sidebar_view(rect);
    assert_eq!(
        sidebar_hit(&layout, [120.0, layout.agents.section[1]]),
        Some(SidebarHit::AgentsDivider)
    );
}

#[test]
fn with_the_tabs_in_the_title_bar_the_sidebar_is_only_the_agents_section_at_full_height() {
    let rect = [0.0, 0.0, 240.0, 600.0];
    let mut state = busy(2, 1);
    state.tabs_titlebar = true;
    let layout = state.sidebar_view(rect);
    // The whole sidebar above the host chip's footer.
    assert_eq!(layout.agents.section, [0.0, 0.0, 240.0, 556.0]);
    assert_eq!(layout.host, [8.0, 564.0, 224.0, 28.0]);
    assert!(layout.rows.is_empty());
    let words = words_of(&drawn_sidebar(&state, rect, [-1.0, -1.0]));
    assert!(
        !words.iter().any(|w| w == "Tabs" || w == "No tabs yet"),
        "{words:?}"
    );
    assert!(words.iter().any(|w| w == "a0"));
    assert_eq!(
        sidebar_hit(&layout, [10.0, 10.0]),
        Some(SidebarHit::AgentsHeader)
    );
}

#[test]
fn on_the_rail_agents_and_processes_are_small_tiles_below_the_tabs() {
    let rect = [0.0, 0.0, 80.0, 600.0];
    let mut state = busy(2, 1);
    state.rail = true;
    let layout = state.sidebar_view(rect);
    assert_eq!(
        layout.agents.rows.len(),
        3,
        "the agents, then the process, as small tiles"
    );
    assert!(layout.agents.rows.iter().all(|(r, _)| r[2] <= 80.0 - 16.0));
    assert!(layout.agents.captions.is_empty());
    state.activity = Activity::default();
    assert!(
        state.sidebar_view(rect).agents.empty.is_some(),
        "a placeholder tile stays"
    );
}

#[test]
fn clicking_an_agent_row_names_the_place_to_go_to() {
    let rect = [0.0, 0.0, 240.0, 600.0];
    let state = busy(1, 0);
    let layout = state.sidebar_view(rect);
    let (row, item) = layout.agents.rows[0];
    assert_eq!(
        sidebar_hit(&layout, [row[0] + 5.0, row[1] + 5.0]),
        Some(SidebarHit::Agent(item))
    );
    assert_eq!(state.item_place(item).unwrap().pane, "p0");
    assert!(
        state
            .item_description(item)
            .unwrap()
            .starts_with("Agent a0, Working")
    );
}

#[test]
fn the_hover_wash_matches_the_mockup_strength() {
    let rect = [0.0, 0.0, 240.0, 600.0];
    let mut state = PanelsState::new();
    state.navigator = vec![NavigatorRow::Tab(plain_tab(1, None))];
    let layout = state.sidebar_view(rect);
    let (row, _) = layout.rows[0];
    let hovered = drawn_sidebar(&state, rect, [row[0] + 4.0, row[1] + 4.0]);
    assert!(
        hovered
            .shapes()
            .iter()
            .any(|s| s.fill == crate::app::tokens::row_hover(false) && s.rect == row),
        "row hover wash"
    );
    assert!(crate::app::tokens::row_hover(false)[3] >= 2 * crate::app::tokens::hover(false)[3]);
}

#[test]
fn the_sidebar_has_no_full_height_divider_line() {
    let rect = [0.0, 0.0, 240.0, 600.0];
    let scene = drawn_sidebar(&PanelsState::new(), rect, [-1.0, -1.0]);
    assert!(
        !scene
            .shapes()
            .iter()
            .any(|s| s.rect[3] >= 599.0 && s.rect[2] <= 2.0),
        "no hairline down the edge"
    );
}

#[test]
fn going_to_another_workspace_activates_it_then_the_tab_then_reveals_the_pane() {
    let there = Place {
        workspace: "w2".into(),
        tab: "t9".into(),
        pane: "p7".into(),
    };
    let names: Vec<&str> = goto_actions(&there, "w1", "t1")
        .iter()
        .map(|(n, _)| *n)
        .collect();
    assert_eq!(names, ["workspace.activate", "tab.activate", "pane.reveal"]);
    let same: Vec<&str> = goto_actions(&there, "w2", "t9")
        .iter()
        .map(|(n, _)| *n)
        .collect();
    assert_eq!(same, ["pane.reveal"]);
    assert_eq!(goto_actions(&there, "w2", "t9")[0].1, json!({"pane": "p7"}));
}

#[test]
fn only_agents_with_verified_lifecycle_signals_receive_status_dots() {
    let mut state = json!({"rows":[{
        "pane":"p1","process":"zsh","process_status":"approval",
        "process_status_source":"runtime_approval"
    }]});
    assert_eq!(pane_rows(&state)[0].agent_status(), None);
    state["rows"][0]["agent"] = json!({"agent":"assistant","state":"working"});
    state["rows"][0]["process_status_source"] = json!("shell_integration");
    assert_eq!(pane_rows(&state)[0].agent_status(), None);
    state["rows"][0]["process_status_source"] = json!("runtime_approval");
    assert_eq!(pane_rows(&state)[0].agent_status(), Some(Status::Approval));
}

#[test]
fn tab_rows_project_folder_process_and_verified_status() {
    let layout = json!({"model": {
        "panes": [{"id":"p2"}],
        "workspaces":[{"id":"w1","name":"Development",
            "tabs":[{"id":"t3","root":{"pane":"p2"},"focus":"p2"}]}]
    }});
    let panel = json!({"rows":[{
        "workspace":"w1","tab":"t3","pane":"p2","cwd":"/projects/app","branch":"topic",
        "process":"claude",
        "agent":{"agent":"reviewer","state":"blocked"},
        "process_status":"awaiting_input","process_status_source":"agent_report"
    }], "activity": {"agents":[{
        "agent":"assistant-49e5","kind":"assistant","state":"blocked",
        "message":"Review the layout","workspace":"w1","tab":"t3","pane":"p2"
    }]}});
    let mut state = PanelsState::new();
    state.tree_depth = TreeDepth::Tabs;
    state.replace_pane_rows(pane_rows(&panel));
    state.activity = parse_activity(&panel);
    state.navigator = navigator_rows(
        &layout,
        &state.rows,
        state.tree_depth,
        &mut Default::default(),
    );
    let [NavigatorRow::Tab(tab)] = &state.navigator[..] else {
        panic!("tabs-only mode exposed panes");
    };
    assert_eq!(tab.directory.as_deref(), Some("/projects/app"));
    assert_eq!(tab.process.as_deref(), Some("claude"));
    assert_eq!(tab.status, Some(Status::AwaitingInput));
    assert_eq!(state.tab_tile("t3"), Some("claude"));
    assert_eq!(state.activity.agents[0].title, "Assistant");
    assert_eq!(
        state.activity.agents[0].message.as_deref(),
        Some("Review the layout")
    );
}

#[test]
fn a_tab_row_draws_its_process_tile_with_a_status_dot_and_a_word() {
    use crate::app::appearance::Appearance;
    let colors = Appearance::default().colors(false, false);
    let appearance = Appearance::default();
    let tab = |process: Option<&str>, status| navigator::TabRow {
        id: "t".into(),
        workspace: "w".into(),
        title: "api".into(),
        active: false,
        expanded: false,
        pane_count: 1,
        status,
        persistent_disclosure: false,
        directory: Some("~/api".into()),
        process: process.map(str::to_owned),
        tile: None,
        branch: None,
        has_agent: false,
    };
    let text_of = |tab: &navigator::TabRow| {
        let mut scene = UiScene::default();
        draw::draw_tab_row_with(
            &mut scene,
            [0.0, 0.0, 256.0, 46.0],
            tab,
            false,
            [-1.0, -1.0],
            colors,
            &appearance,
            true,
        );
        scene
            .texts()
            .into_iter()
            .map(|t| t.text.clone())
            .collect::<Vec<_>>()
    };
    let words = text_of(&tab(Some("node"), Some(Status::AwaitingInput)));
    assert!(
        !words.contains(&"No".to_owned()),
        "a glyph, not the program's letters: {words:?}"
    );
    assert!(words.contains(&"api".to_owned()));
    assert!(words.iter().any(|t| t.contains("Needs input")), "{words:?}");
    assert!(words.iter().any(|t| t == "node \u{b7} api"), "{words:?}");
    let unknown = text_of(&tab(None, None));
    assert!(
        !unknown.iter().any(|t| t == ">_"),
        "no text monogram on the neutral tile: {unknown:?}"
    );
}

#[test]
fn the_tab_subtitle_is_the_program_then_the_branch_then_the_last_folder() {
    use crate::app::appearance::Appearance;
    let colors = Appearance::default().colors(false, false);
    let appearance = Appearance::default();
    let tab = navigator::TabRow {
        id: "t".into(),
        workspace: "w".into(),
        title: "build".into(),
        active: false,
        expanded: false,
        pane_count: 1,
        status: None,
        persistent_disclosure: false,
        directory: Some("~/code/a/very/deep/path/seyal".into()),
        process: Some("/usr/bin/cargo".into()),
        tile: None,
        branch: Some("main".into()),
        has_agent: false,
    };
    assert_eq!(
        draw::tab_subtitle(&tab, &appearance).as_deref(),
        Some("cargo \u{b7} main \u{b7} seyal")
    );
    let mut scene = UiScene::default();
    draw::draw_tab_row_with(
        &mut scene,
        [0.0, 0.0, 180.0, 46.0],
        &tab,
        false,
        [-1.0, -1.0],
        colors,
        &appearance,
        true,
    );
    let subtitle = scene
        .texts()
        .into_iter()
        .find(|t| t.text.contains("seyal"))
        .expect("a subtitle");
    // The line ends in an ellipsis, never starts in one, and stops short of the tag.
    assert!(!subtitle.ellipsize_start && !subtitle.ellipsize_middle);
}

/// The row's shapes and texts, drawn at 256 pt wide.
fn drawn_tab(tab: &navigator::TabRow, width: f32) -> UiScene {
    use crate::app::appearance::Appearance;
    let colors = Appearance::default().colors(false, false);
    let appearance = Appearance::default();
    let mut scene = UiScene::default();
    draw::draw_tab_row_with(
        &mut scene,
        [0.0, 0.0, width, 46.0],
        tab,
        false,
        [-1.0, -1.0],
        colors,
        &appearance,
        true,
    );
    scene
}

fn plain_tab(panes: usize, status: Option<Status>) -> navigator::TabRow {
    navigator::TabRow {
        id: "t".into(),
        workspace: "w".into(),
        title: "dev".into(),
        active: false,
        expanded: false,
        pane_count: panes,
        status,
        persistent_disclosure: false,
        directory: Some("~/api".into()),
        process: Some("cargo".into()),
        tile: None,
        branch: None,
        has_agent: false,
    }
}

#[test]
fn a_tab_row_has_no_chevron_gutter_and_a_22_point_tile_at_the_same_x() {
    for panes in [1, 3] {
        let scene = drawn_tab(&plain_tab(panes, None), 256.0);
        // No disclosure chevron: no round-capped strokes at the leading edge.
        assert_eq!(
            scene
                .shapes()
                .iter()
                .filter(|s| s.segment.is_some() && s.rect[0] < 15.0)
                .count(),
            0
        );
        let shapes = scene.shapes();
        let tile = shapes
            .iter()
            .find(|s| (s.rect[2] - 18.0).abs() < 0.01 && (s.rect[3] - 18.0).abs() < 0.01)
            .expect("an 18 pt tile");
        assert_eq!(
            tile.rect[0], 10.0,
            "tiles start at 10 whatever the pane count"
        );
    }
}

#[test]
fn a_tab_row_always_shows_its_state_word_and_never_a_tile_dot() {
    // Shapes on the tile (the leading 34 pt): a state dot adds some.
    let on_tile = |scene: &UiScene| scene.shapes().iter().filter(|s| s.rect[0] < 34.0).count();
    let words = |scene: &UiScene| scene.texts().iter().filter(|t| t.text == "Working").count();
    let wide = drawn_tab(&plain_tab(1, Some(Status::Working)), 256.0);
    let wide_plain = drawn_tab(&plain_tab(1, None), 256.0);
    let narrow = drawn_tab(&plain_tab(1, Some(Status::Working)), 210.0);
    let narrow_plain = drawn_tab(&plain_tab(1, None), 210.0);
    assert_eq!(words(&wide), 1, "a wide row shows the chip");
    assert_eq!(
        on_tile(&wide),
        on_tile(&wide_plain),
        "and the tile has no dot"
    );
    assert_eq!(words(&narrow), 1, "a narrow row still has the whole word");
    assert_eq!(
        on_tile(&narrow),
        on_tile(&narrow_plain),
        "and never a dot on the tile"
    );
}

#[test]
fn an_agents_tab_with_no_verified_status_still_shows_a_word() {
    let words = |tab: &navigator::TabRow| {
        let scene = drawn_tab(tab, 210.0);
        let found = |w: &str| scene.texts().iter().filter(|t| t.text == w).count();
        (found("Unknown"), found("Idle"))
    };
    let agent = navigator::TabRow {
        has_agent: true,
        ..plain_tab(1, None)
    };
    assert_eq!(
        words(&agent),
        (1, 0),
        "an agent with no stated status reads Unknown"
    );
    assert_eq!(
        words(&plain_tab(1, None)),
        (0, 0),
        "a plain shell tab has no tag"
    );
}

#[test]
fn a_tab_with_one_pane_lists_no_pane_rows_and_a_tab_with_two_lists_both() {
    let layout = json!({"model":{"panes":[
            {"id":"p1","cwd":"/tmp/a"},{"id":"p2","cwd":"/tmp/b"},{"id":"p3","cwd":"/tmp/c"}],
        "active_workspace":0,
        "workspaces":[{"id":"w1","name":"W","active_tab":0,"tabs":[
            {"id":"t1","name":"solo","root":{"pane":"p1"},"focus":"p1"},
            {"id":"t2","name":"pair","root":{"type":"split","a":{"pane":"p2"},"b":{"pane":"p3"}},"focus":"p2"}]}]
    }});
    // Even when every tab is asked to open, only the tab with several panes nests anything.
    let mut disclosure =
        std::collections::HashMap::from([("t1".to_owned(), true), ("t2".to_owned(), true)]);
    let rows = navigator_rows(&layout, &[], TreeDepth::Panes, &mut disclosure);
    let kinds: Vec<_> = rows
        .iter()
        .map(|row| match row {
            NavigatorRow::Tab(t) => format!("tab {} {}", t.id, t.expanded),
            NavigatorRow::Pane(p) => format!("pane {}", p.id),
            NavigatorRow::Workspace(w) => format!("workspace {}", w.id),
        })
        .collect();
    assert_eq!(
        kinds,
        ["tab t1 false", "tab t2 true", "pane p2", "pane p3"],
        "{kinds:?}"
    );
}

#[test]
fn panel_rows_read_approval_input_and_background_and_ignore_unknown_values() {
    let row = |status: &str, state: &str, wait: Value| {
        json!({"rows":[{"pane":"p1","process_status":status,
            "process_status_source":"agent_report",
            "agent":{"agent":"a","state":state,"wait":wait}}]})
    };
    let first = |state: Value| pane_rows(&state).remove(0);
    let ask = first(row(
        "approval",
        "blocked",
        json!({"kind":"approval","detail":"Bash"}),
    ));
    assert_eq!(ask.agent_status(), Some(Status::Approval));
    let question = first(row("awaiting_input", "blocked", json!({"kind":"input"})));
    assert_eq!(question.agent_status(), Some(Status::AwaitingInput));
    // Core keeps process_status "idle" for background work; the wait says why.
    let background = first(row(
        "idle",
        "idle",
        json!({"kind":"background","source":"reported","confidence":"medium",
            "background":{"count":2,"types":["bash"]},"since_ms":60000}),
    ));
    assert_eq!(background.agent_status(), Some(Status::Background(Some(2))));
    assert_eq!(
        background.process_description(false, true).unwrap()[..32].to_owned(),
        "Waiting on background (2) since "
    );
    // A literal "background" status is still accepted; a missing count leaves the word alone.
    let plain = first(row("background", "idle", Value::Null));
    assert_eq!(plain.agent_status(), Some(Status::Background(None)));
    assert_eq!(
        plain.process_description(false, true).as_deref(),
        Some("Waiting on background (agent report)")
    );
    // Idle without a background wait, or with a wait of another kind, stays idle.
    assert_eq!(
        first(row("idle", "idle", Value::Null)).agent_status(),
        Some(Status::Idle)
    );
    assert_eq!(
        first(row("idle", "idle", json!({"kind":"someday"}))).agent_status(),
        Some(Status::Idle)
    );
    // A background wait does not change a state that is not idle.
    let bg = json!({"kind":"background","background":{"count":3}});
    assert_eq!(
        first(row("working", "working", bg.clone())).agent_status(),
        Some(Status::Working)
    );
    assert_eq!(
        first(row("awaiting_input", "blocked", bg)).agent_status(),
        Some(Status::AwaitingInput)
    );
    // A status or wait kind from a newer Core shows nothing rather than a wrong state.
    assert_eq!(
        first(row("someday", "idle", Value::Null)).agent_status(),
        None
    );
    let newer = first(row("awaiting_input", "blocked", json!({"kind":"someday"})));
    assert_eq!(newer.wait, None);
    assert_eq!(newer.agent_status(), Some(Status::AwaitingInput));
}

#[test]
fn a_background_wait_reaches_the_pane_header_and_tab_dots() {
    let rows = pane_rows(&json!({"rows":[{"pane":"p1","tab":"t1","workspace":"w1",
        "process_status":"idle","process_status_source":"agent_report",
        "agent":{"agent":"a","state":"idle",
            "wait":{"kind":"background","background":{"count":2,"types":["bash"]}}}}]}));
    let mut state = PanelsState::new();
    state.replace_pane_rows(rows.clone());
    let background = Some(Status::Background(Some(2)));
    // The pane header and its edge read the row's status.
    assert_eq!(
        state.pane_metadata("p1").and_then(PaneRow::agent_status),
        background
    );
    // The tab dot.
    assert_eq!(state.tab_status("t1"), background);
    assert!(!Status::Background(Some(2)).needs_you());
}

#[test]
fn only_approval_and_input_count_as_needing_you_in_the_agents_card() {
    let state = parse_activity(&json!({"activity": {"agents": [
        {"agent":"a","state":"blocked","wait":{"kind":"approval"}},
        {"agent":"b","state":"blocked","wait":{"kind":"input"}},
        {"agent":"c","state":"blocked"},
        {"agent":"d","state":"idle","wait":{"kind":"background","background":{"count":2}}},
        {"agent":"e","state":"working"},
    ]}}));
    assert_eq!(state.blocked, 3);
    let dots: Vec<_> = state.agents.iter().map(|a| a.dot).collect();
    assert_eq!(
        dots,
        [
            Dot::Approval,
            Dot::Blocked,
            Dot::Blocked,
            Dot::Background,
            Dot::Working
        ]
    );
}

#[test]
fn a_failed_agent_shows_a_failed_mark_that_is_not_a_need_for_you() {
    use super::super::super::agent_ui::Dot;
    assert_eq!(Dot::of("failed", false), Dot::Failed);
    assert_eq!(
        Dot::of("failed", true),
        Dot::Failed,
        "failure is not hidden by unseen"
    );
    assert!(Dot::Blocked > Dot::Failed && Dot::Failed > Dot::Unseen);
    // A state this window does not know is a quiet unknown, never a crash or an alarm.
    assert_eq!(Dot::of("exploded", false), Dot::Unknown);
    assert_eq!(state_text("failed"), "Failed");
    assert_eq!(state_text("exploded"), "Unknown");
    let mut state = PanelsState::new();
    state.activity = parse_activity(&json!({"activity": {"agents": [
        {"agent": "a", "state": "failed", "pane": "p1", "tab": "t", "workspace": "w", "subagents": []}]}}));
    assert_eq!(state.activity.agents[0].dot, Dot::Failed);
    assert_eq!(
        state.activity.blocked, 0,
        "failed does not count as needing you"
    );
}

#[test]
fn a_failed_row_status_reaches_the_pane_tab_and_workspace_marks() {
    let state = json!({"rows":[{
        "pane":"p1","tab":"t1","workspace":"w1","process":"claude",
        "agent":{"agent":"a","state":"failed"},
        "process_status":"failed","process_status_source":"agent_report"
    }]});
    let rows = pane_rows(&state);
    assert_eq!(rows[0].agent_status(), Some(Status::Failed));
    assert_eq!(
        rows[0].process_description(true, true).as_deref(),
        Some("Process claude · Failed (agent report)")
    );
    let mut panels = PanelsState::new();
    panels.replace_pane_rows(rows);
    assert_eq!(panels.tab_statuses.get("t1"), Some(&Status::Failed));
    // A status word from a newer Core that this window does not know shows no mark.
    let newer = json!({"rows":[{"pane":"p1","agent":{"agent":"a","state":"exploded"},
        "process_status":"exploded","process_status_source":"agent_report"}]});
    assert_eq!(pane_rows(&newer)[0].agent_status(), None);
}

// ------------------------------------------------------------------ the inbox

fn inbox_rows() -> Vec<Value> {
    vec![
        json!({"agent":"done-one","state":"done","source":"claimed","state_secs":200,"workspace":"w1"}),
        json!({"agent":"busy","state":"working","source":"observed","state_secs":12}),
        json!({"type":"background","bg":0,"label":"cargo test","agent":"busy","secs":3}),
        json!({"agent":"ask","state":"blocked","source":"observed","state_secs":4,
            "workspace":"w1","reported_message":"edit x"}),
        json!({"type":"request","request_id":"r1","kind":"Approval","headline":"Run it?",
            "pane":"p1","aside":false,"age_secs":5}),
        json!({"type":"notice","notice_id":1,"error":true,"headline":"Broke","age_secs":1}),
        json!({"agent":"bad","state":"failed","source":"observed","state_secs":9}),
        json!({"agent":"idle-one","state":"idle","source":"observed"}),
    ]
}

#[test]
fn the_inbox_groups_needs_you_then_working_then_done_and_failed() {
    let names: std::collections::HashMap<String, String> =
        [("w1".to_owned(), "api".to_owned())].into();
    let entries = inbox_entries(&inbox_rows(), &names);
    // The idle agent is none of the three groups.
    let sources: Vec<usize> = entries.iter().map(|e| e.source).collect();
    assert_eq!(sources, [3, 4, 5, 1, 2, 0, 6]);
    let groups: Vec<Group> = entries.iter().map(|e| e.group).collect();
    assert_eq!(
        groups,
        [
            Group::NeedsYou,
            Group::NeedsYou,
            Group::NeedsYou,
            Group::Working,
            Group::Working,
            Group::Done,
            Group::Done
        ]
    );
    assert_eq!(entries[0].title, "ask \u{b7} api");
    // The design's captions: the bare message for a question, "Finished: ..." and "Failed: ...".
    assert_eq!(entries[0].detail, "edit x");
    assert_eq!(entries[0].evidence, "observed", "not part of the subtitle");
    assert_eq!(entries[1].acts, [Act::Review, Act::Reject, Act::Show]);
    assert_eq!(entries[2].acts, [Act::Clear]);
    assert_eq!(entries[3].state, "working");
    assert_eq!(entries[4].title, "cargo test", "background work is working");
    assert_eq!(entries[6].state, "failed");
    assert!(
        entries[5].acts.is_empty(),
        "a finished agent is a link to its pane"
    );
    assert_eq!(entries[5].primary, Act::Show);
}

#[test]
fn a_question_is_answered_not_approved() {
    let rows = [
        json!({"type":"request","request_id":"q","kind":"Question","headline":"Which?",
        "aside":true,"age_secs":1}),
    ];
    let entries = inbox_entries(&rows, &Default::default());
    assert_eq!(entries[0].acts, [Act::Answer]);
    assert!(entries[0].detail.ends_with("(set aside)"));
}

#[test]
fn inbox_rows_and_buttons_sit_inside_the_popover_and_nothing_overflows_the_window() {
    let entries = inbox_entries(&inbox_rows(), &Default::default());
    let layout = inbox_layout(1000.0, 900.0, &entries, 0);
    let frame = layout.frame;
    assert_eq!(layout.heads.len(), 3);
    assert_eq!(layout.rows.len(), entries.len());
    assert_eq!(
        (layout.first, layout.shown, layout.total),
        (0, entries.len(), entries.len())
    );
    for row in &layout.rows {
        let r = row.rect;
        assert!(r[0] >= frame[0] && r[0] + r[2] <= frame[0] + frame[2]);
        assert!(r[1] + r[3] <= frame[1] + frame[3]);
        for (b, _) in &row.acts {
            assert!(b[0] + b[2] <= r[0] + r[2] && b[1] + b[3] <= r[1] + r[3]);
        }
    }
    // The request's three buttons do not overlap.
    let request = layout.rows.iter().find(|r| r.entry == 1).unwrap();
    assert!(request.acts[0].0[0] + request.acts[0].0[2] <= request.acts[1].0[0]);
    // A short window shows whole entries and scrolls the rest; nothing says "not shown".
    let short = inbox_layout(1000.0, 300.0, &entries, 0);
    assert!(short.shown < entries.len() && short.frame[1] + short.frame[3] <= 300.0);
    assert_eq!(short.total, entries.len());
    // The empty inbox has a frame to say so in; a narrow window keeps it on screen.
    assert!(inbox_layout(1000.0, 800.0, &[], 0).frame[3] > 0.0);
    assert!(inbox_layout(200.0, 800.0, &entries, 0).frame[0] >= 0.0);
    assert_eq!(age_text(1), "now");
    assert_eq!(age_text(5), "5s ago");
    assert_eq!(age_text(125), "2m ago");
    const { assert!(BELL_MAX_ROWS >= 8) };
}

fn drawn_inbox(entries: &[InboxEntry], selected: usize, act: usize, first: usize) -> UiScene {
    use crate::app::appearance::Appearance;
    let mut scene = UiScene::default();
    draw_inbox(
        &mut scene,
        (1180.0, 740.0),
        &InboxView {
            keyed: true,
            entries,
            selected,
            act,
            pointer: [-1.0, -1.0],
            first,
            leaving: None,
        },
        Appearance::default().colors(false, false),
    );
    scene
}

#[test]
fn the_empty_inbox_says_all_caught_up_and_the_old_words_are_gone() {
    let scene = drawn_inbox(&[], 0, 0, 0);
    let words: Vec<&str> = scene.texts().iter().map(|t| t.text.as_str()).collect();
    assert!(words.contains(&"You\u{2019}re all caught up"), "{words:?}");
    assert!(!words.iter().any(|w| w.contains("Nothing needs you")));
}

#[test]
fn error_notices_get_the_problem_tile_and_the_needs_you_head_hints_the_jump_key() {
    let rows =
        [json!({"type":"notice","notice_id":1,"error":true,"headline":"Broke","age_secs":1})];
    let entries = inbox_entries(&rows, &Default::default());
    assert_eq!(entries[0].tile, Tile::Problem);
    assert_eq!(entries[0].title, "Problem");
    let scene = drawn_inbox(&entries, 0, 0, 0);
    let words: Vec<&str> = scene.texts().iter().map(|t| t.text.as_str()).collect();
    assert!(
        words
            .iter()
            .any(|w| w.ends_with(" jumps") && w.contains('J')),
        "{words:?}"
    );
}

#[test]
fn a_primary_button_has_a_gradient_and_the_focused_one_the_accent_ring() {
    use crate::app::appearance::Appearance;
    let colors = Appearance::default().colors(false, false);
    let entries = inbox_entries(&inbox_rows(), &Default::default());
    let review = entries
        .iter()
        .position(|e| e.acts.first() == Some(&Act::Review))
        .unwrap();
    let scene = drawn_inbox(&entries, review, 0, 0);
    assert!(
        scene
            .shapes()
            .iter()
            .any(|s| s.fill_end.is_some() && s.fill[3] == 255),
        "Review is a Primary button"
    );
    assert!(
        scene
            .shapes()
            .iter()
            .any(|s| s.border == colors.accent && s.border_width == Some(2.0)),
        "the focused button has the accent ring"
    );
    // Not a black outline.
    assert!(
        !scene
            .shapes()
            .iter()
            .any(|s| s.border == colors.text && s.border_width.is_some_and(|w| w >= 1.5))
    );
}

#[test]
fn twenty_entries_scroll_by_whole_rows_with_no_more_not_shown_line() {
    let rows: Vec<Value> = (0..20)
        .map(|i| json!({"agent":format!("a{i}"),"state":"done","source":"observed","state_secs":5}))
        .collect();
    let entries = inbox_entries(&rows, &Default::default());
    let top = inbox_layout(1180.0, 740.0, &entries, 0);
    assert!(top.shown < 20 && top.shown > 3);
    assert_eq!(top.total, 20);
    let scene = drawn_inbox(&entries, 0, 0, 0);
    assert!(!scene.texts().iter().any(|t| t.text.contains("not shown")));
    // The thumb: a 3 pt wide shape at the list's right edge.
    assert!(
        scene
            .shapes()
            .iter()
            .any(|s| s.rect[2] == 3.0 && s.rect[3] >= 24.0)
    );
    // The wheel moves whole entries, and the last position still fills the window.
    let moved = inbox_wheel(740.0, &entries, 0, 3);
    assert_eq!(moved, 3);
    let end = inbox_wheel(740.0, &entries, 0, 100);
    let bottom = inbox_layout(1180.0, 740.0, &entries, end);
    assert_eq!(bottom.first + bottom.shown, 20, "the end is reachable");
    // Keyboard selection stays in view.
    let first = inbox_first(740.0, &entries, 15, 0);
    let seen = inbox_layout(1180.0, 740.0, &entries, first);
    assert!((seen.first..seen.first + seen.shown).contains(&15));
    assert_eq!(inbox_first(740.0, &entries, 0, first), 0);
}

#[test]
fn a_finished_turn_is_a_done_row_with_show_and_clear() {
    let rows = [
        json!({"type":"alert","alert_id":"n3","agent":"bot","pane":"p1",
        "program":"claude","workspace":"w1","age_secs":30}),
    ];
    let names = [("w1".to_owned(), "api".to_owned())].into();
    let entries = inbox_entries(&rows, &names);
    assert_eq!(entries[0].group, Group::Done);
    assert_eq!(entries[0].title, "bot \u{b7} api");
    assert_eq!(entries[0].detail, "Finished its turn");
    assert_eq!(entries[0].acts, [Act::Show, Act::Clear]);
}

#[test]
fn the_pane_header_the_tab_row_and_the_rail_card_agree_on_one_state() {
    let layout = json!({"model": {
        "panes": [{"id":"p2"}],
        "workspaces":[{"id":"w1","name":"Development",
            "tabs":[{"id":"t3","root":{"pane":"p2"},"focus":"p2"}]}]
    }});
    for (word, expected) in [
        ("awaiting_input", Status::AwaitingInput),
        ("approval", Status::Approval),
        ("working", Status::Working),
        ("failed", Status::Failed),
        ("completed", Status::Completed),
    ] {
        let panel = json!({"rows":[{
            "workspace":"w1","tab":"t3","pane":"p2","cwd":"/projects/app","process":"claude",
            "agent":{"agent":"reviewer","state":"blocked"},
            "process_status":word,"process_status_source":"agent_report"
        }]});
        let mut state = PanelsState::new();
        state.tree_depth = TreeDepth::Tabs;
        state.replace_pane_rows(pane_rows(&panel));
        state.navigator = navigator_rows(
            &layout,
            &state.rows,
            state.tree_depth,
            &mut Default::default(),
        );
        // The pane header's chip, the tab row (the sidebar and the rail card are the same row)
        // and the tab's dot all come from one value.
        let header = state.pane_metadata("p2").and_then(PaneRow::agent_status);
        let [NavigatorRow::Tab(tab)] = &state.navigator[..] else {
            panic!("one tab row");
        };
        assert_eq!(header, Some(expected), "{word}");
        assert_eq!(
            tab.status, header,
            "{word}: the tab row says what the header says"
        );
        assert_eq!(
            state.tab_status("t3"),
            header,
            "{word}: and so does its dot"
        );
    }
}

#[test]
fn a_tab_row_shows_the_resolved_tile_and_never_a_command_line() {
    use crate::app::appearance::Appearance;
    let colors = Appearance::default().colors(false, false);
    let appearance = Appearance::default();
    // Core named the program (`uv`); argv, with a token in it, never gets as far as a row.
    let tab = |tile: Option<&str>| navigator::TabRow {
        id: "t".into(),
        workspace: "w".into(),
        title: "work".into(),
        active: false,
        expanded: false,
        pane_count: 1,
        status: None,
        persistent_disclosure: false,
        directory: Some("~/work".into()),
        process: Some("uv".into()),
        tile: tile.map(str::to_owned),
        branch: None,
        has_agent: false,
    };
    let draw_with = |tab: &navigator::TabRow| {
        let mut scene = UiScene::default();
        draw::draw_tab_row_with(
            &mut scene,
            [0.0, 0.0, 260.0, 44.0],
            tab,
            false,
            [0.0, 0.0],
            colors,
            &appearance,
            true,
        );
        scene
    };
    let scene = draw_with(&tab(Some("pytest")));
    let text = scene
        .texts()
        .iter()
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join("|");
    assert!(
        text.contains("uv \u{b7} work"),
        "the subtitle is the process: {text}"
    );
    for secret in ["hunter2", "--token", "pytest"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    // The tile is the resolved program's (pytest: test), not the launcher's (uv: python).
    let fills = |tab: &navigator::TabRow| -> Vec<_> {
        draw_with(tab).shapes().iter().map(|s| s.fill).collect()
    };
    assert_ne!(fills(&tab(Some("pytest"))), fills(&tab(None)));
    assert_eq!(
        fills(&tab(Some("uv"))),
        fills(&tab(None)),
        "no tile: the process draws"
    );
}

#[test]
fn the_sidebar_lens_is_asked_for_once_and_follows_the_rect_it_is_given() {
    let rect = [0.0, 0.0, 240.0, 600.0];
    let state = busy(3, 0);
    let appearance = super::super::super::appearance::Appearance::default();
    let colors = appearance.colors(false, false);
    let mut asked = Vec::new();
    let mut scene = UiScene::default();
    let mut glide = |target: Option<[f32; 4]>| {
        asked.push(target);
        target.map(|[x, y, w, h]| [x, y + 30.0, w, h])
    };
    draw_sidebar_with(
        &mut scene,
        rect,
        &state,
        [-1.0, -1.0],
        colors,
        &appearance,
        Some(&mut glide),
    );
    assert_eq!(asked.len(), 1, "one lens for the whole list");
    assert_eq!(
        words_of(&scene),
        words_of(&drawn_sidebar(&state, rect, [-1.0, -1.0]))
    );
}

#[test]
fn a_program_in_front_of_a_pane_is_a_running_process_row() {
    let activity = parse_activity(&json!({"activity":{"agents":[],"background":[
        {"kind":"process","label":"sleep","program":"sleep","foreground":true,"secs":7,
         "pane":"p1","workspace":"w1","tab":"t1"},
        {"kind":"process","label":"node","program":"node","foreground":false,"secs":9}]}}));
    assert_eq!(activity.background.len(), 2);
    assert!(activity.background[0].foreground);
    assert_eq!(activity.background[0].program, "sleep");
    assert!(!activity.background[1].foreground);
    let mut state = PanelsState::new();
    state.activity = activity;
    // Nobody owns them: the Activity view and inbox list both, the sidebar's Processes neither.
    assert_eq!(state.agents_count(), 0);
    assert!(state.activity.owned.is_empty());
    state.activity.background[0].owner = Some("helper".into());
    state.activity.owned = vec![state.activity.background[0].clone()];
    assert_eq!(
        state
            .item_description(crate::app::panels::agents::Item::Process(0))
            .as_deref(),
        Some("Process sleep, Running, helper \u{b7} 7s ago")
    );
    let rows = right::act_background(&state.activity);
    assert_eq!(rows[0].tile.as_deref(), Some("sleep"));
    let entries = inbox_entries(
        &[
            json!({"type":"background","bg":0,"label":"sleep","program":"sleep",
            "foreground":true,"secs":7}),
        ],
        &Default::default(),
    );
    // A plain process stays out of the inbox; work an agent started is listed.
    assert!(entries.is_empty());
    let entries = inbox_entries(
        &[
            json!({"type":"background","bg":0,"label":"sleep","program":"sleep",
            "foreground":true,"agent":"helper","secs":7}),
        ],
        &Default::default(),
    );
    assert_eq!(entries[0].detail, "Running for helper");
    assert_eq!(entries[0].program, "sleep");
}

#[test]
fn an_agent_on_an_unknown_program_gets_the_agent_glyph_not_the_run_tile() {
    let mut state = PanelsState::new();
    state.activity = parse_activity(&json!({"activity":{"agents":[
        {"agent":"helper","state":"working","subagents":[]},
        {"agent":"claude","state":"working","subagents":[]}],"background":[]}}));
    let tile = |i: usize| agents::agent_tile(&state, &state.activity.agents[i]);
    // Unknown: still an agent. A program the icon list names keeps its own tile.
    assert_eq!(tile(0), ":agent");
    assert_eq!(tile(1), "claude");
    assert_eq!(
        crate::app::process_manifest::icon_for(&tile(0)).glyph,
        "agent"
    );
}

#[test]
fn the_terminal_card_keeps_its_minimum_after_gaps_and_margins() {
    for width in (500..1400).step_by(7).map(|w| w as f32) {
        for (sidebar, right, first) in [
            (true, true, false),
            (true, true, true),
            (true, false, false),
            (false, true, true),
        ] {
            let p = plan(width, ask(sidebar, right, first));
            // Only a panel that cannot shrink any further may take the card under the minimum,
            // and then it is the one panel left.
            let shrinkable = p.left > RAIL_WIDTH || p.right > 240.0;
            if shrinkable || (p.left > 0.0 && p.right > 0.0) {
                assert!(card_width(width, p) >= MIN_TERMINAL - 0.01, "{width} {p:?}");
            }
        }
    }
    // The case from the review: 610 pt wide, right panel asked for last.
    let p = plan(610.0, ask(true, true, true));
    assert!(card_width(610.0, p) >= MIN_TERMINAL - 0.01, "{p:?}");
    assert!(p.right > 0.0);
    // Wide enough for the rail beside the panel: the rail stays.
    let p = plan(670.0, ask(true, true, true));
    assert!(p.rail && p.left == RAIL_WIDTH && p.right >= 240.0, "{p:?}");
    // Not enough for the rail, the panel and the terminal: the panel asked for last wins.
    let p = plan(610.0, ask(true, true, true));
    assert!(p.left == 0.0 && !p.rail, "{p:?}");
}

#[test]
fn the_agents_section_follows_its_content_and_the_room_the_tabs_leave() {
    let rect = [0.0, 0.0, 240.0, 700.0];
    // Few things and few tabs: as tall as the content, not a fixed 224.
    let small = busy(1, 0);
    let small_h = small.sidebar_view(rect).agents.section[3];
    assert!((super::agents::AGENTS_HEADER + 56.0..224.0).contains(&small_h));
    // A lot of things and an empty workspace: it takes the room, and shows every row.
    let many = busy(3, 7);
    let layout = many.sidebar_view(rect).agents;
    assert!(layout.section[3] > 224.0, "{}", layout.section[3]);
    assert!(layout.more.is_none() || layout.section[3] >= 700.0 * 0.7);
    // Many tabs: the section keeps its default height and scrolls, with a count of the rest.
    let mut crowded = busy(3, 7);
    crowded.navigator = (0..12)
        .map(|_| NavigatorRow::Tab(plain_tab(1, None)))
        .collect();
    let layout = crowded.sidebar_view(rect).agents;
    assert!(layout.section[3] >= 224.0);
    let (cue, hidden) = layout.more.expect("an overflow cue");
    let rows_shown = layout.rows.len();
    assert_eq!(
        hidden,
        10 - rows_shown,
        "the cue counts the rows out of view"
    );
    assert!(cue[3] > 0.0);
    assert!(
        layout
            .rows
            .iter()
            .all(|(row, _)| row[1] + row[3] <= cue[1] + 0.01),
        "rows stop above the cue"
    );
    assert!(
        words_of(&drawn_sidebar(&crowded, rect, [-1.0, -1.0]))
            .iter()
            .any(|w| w == &format!("{hidden} more"))
    );
    // Processes are listed with the agents.
    let roomy = busy(2, 3);
    let rows = roomy.sidebar_view(rect).agents.rows;
    assert!(
        rows.iter()
            .any(|(_, item)| matches!(item, super::agents::Item::Process(_)))
    );
    assert_eq!(rows.len(), 5, "every row fits when there is room");
}

#[test]
fn the_rail_lists_agents_and_processes_and_counts_what_does_not_fit() {
    let rect = [0.0, 0.0, RAIL_WIDTH, 560.0];
    let mut state = busy(3, 7);
    state.rail = true;
    let layout = state.sidebar_view(rect).agents;
    assert!(layout.rail);
    let processes = layout
        .rows
        .iter()
        .filter(|(_, item)| matches!(item, super::agents::Item::Process(_)))
        .count();
    let (tile, hidden) = layout.more.expect("a +N tile");
    assert_eq!(layout.rows.len() + hidden, 10);
    assert!(hidden > 0 && processes + 3 >= layout.rows.len().min(3));
    assert!(
        layout
            .rows
            .iter()
            .all(|(row, _)| row[1] + row[3] <= tile[1] + 0.01),
        "the tile is the last slot"
    );
    assert!(
        words_of(&drawn_sidebar(&state, rect, [-1.0, -1.0]))
            .iter()
            .any(|w| w == &format!("+{hidden}"))
    );
    // With room for all of them there is no tile, and processes show after the agents.
    let mut few = busy(2, 2);
    few.rail = true;
    let layout = few.sidebar_view([0.0, 0.0, RAIL_WIDTH, 700.0]).agents;
    assert!(layout.more.is_none());
    assert_eq!(layout.rows.len(), 4);
}

#[test]
fn a_full_sidebar_never_shows_narrower_than_its_readable_minimum() {
    // The header ("Agents & processes" with its count and chevron), a row with its chip and
    // the host footer need this much; below it the rail takes over.
    const { assert!(SIDEBAR_MIN_WIDTH >= 200.0) };
    assert_eq!(RAIL_SNAP, SIDEBAR_MIN_WIDTH);
    for window in (560..1500).step_by(10) {
        let window = window as f32;
        for right in [false, true] {
            let p = plan(window, ask(true, right, right));
            if p.left > 0.0 && !p.rail {
                assert!(p.left >= SIDEBAR_MIN_WIDTH, "{window}: {p:?}");
            }
        }
    }
    // About 760 pt wide with the right panel open: the rail, not a squeezed sidebar.
    let p = plan(760.0, ask(true, true, false));
    assert!(p.rail && p.left == RAIL_WIDTH && p.right >= 240.0, "{p:?}");
    assert!(card_width(760.0, p) >= MIN_TERMINAL - 0.01, "{p:?}");
}

#[test]
fn the_agents_header_fits_the_narrowest_full_sidebar() {
    use crate::app::kit::{Weight, text_width_w};
    // Left pad 14, title, 10 gap, a two digit count, then the chevron centred 20 in from the
    // right edge (about 4 pt either side).
    let title = text_width_w("Agents & processes", 11.5, Weight::Semibold);
    let count = text_width_w("10", 11.5, Weight::Regular);
    let end_of_count = 14.0 + title + 10.0 + count;
    let chevron_left = SIDEBAR_MIN_WIDTH - 20.0 - 6.0;
    assert!(
        end_of_count + 4.0 <= chevron_left,
        "{end_of_count} vs {chevron_left}"
    );
}

#[test]
fn a_rail_tab_list_that_overflows_ends_in_a_counted_tile_and_keeps_every_tab_reachable() {
    let rect = [0.0, 0.0, RAIL_WIDTH, 330.0];
    let metrics = SidebarMetrics {
        rail: true,
        ..SidebarMetrics::default()
    };
    let layout = sidebar_layout_with(rect, 7, 0, metrics, &|_| None);
    let (more, hidden) = layout.more.expect("a counted tile");
    assert_eq!(hidden, 7 - layout.rows.len());
    assert!(hidden > 0 && layout.rows.len() >= 2, "{layout:?}");
    let last = layout.rows.last().unwrap().0;
    assert!(more[1] >= last[1] + last[3], "under the last item");
    assert!(
        layout.add[1] >= more[1] + more[3],
        "the + stays under the tile"
    );
    assert!(
        layout.add[1] + layout.add[3] <= rect[3],
        "inside the sidebar"
    );
    // Scrolling moves the window: the last tab can be brought into view.
    let end = sidebar_layout_with(rect, 7, 99, metrics, &|_| None);
    assert_eq!(end.rows.last().map(|(_, i)| *i), Some(6));
    // A list that fits has no tile.
    let few = sidebar_layout_with([0.0, 0.0, RAIL_WIDTH, 600.0], 4, 0, metrics, &|_| None);
    assert!(few.more.is_none() && few.rows.len() == 4);
}

#[test]
fn the_scroll_thumb_sits_in_the_margin_beside_the_rows() {
    let rect = [0.0, 52.0, 256.0, 300.0];
    let layout = sidebar_layout_with(rect, 16, 0, SidebarMetrics::default(), &|_| None);
    let area = layout.scroll_area;
    assert_eq!((area[0], area[2]), (rect[0], rect[2]), "spans the sidebar");
    let rows_right = layout
        .rows
        .iter()
        .map(|(r, _)| r[0] + r[2])
        .fold(0.0, f32::max);
    // The thumb is 3 pt wide, 3 pt in from the area's right edge (kit::scroll_affordance).
    let thumb_left = area[0] + area[2] - 3.0 - crate::app::kit::THUMB_WIDTH;
    assert!(
        thumb_left >= rows_right,
        "{thumb_left} vs rows end {rows_right}"
    );
}

#[test]
fn the_rail_shares_its_height_between_tabs_and_agents_with_a_cue_on_each() {
    let mut state = busy(5, 6);
    state.sidebar_on = true;
    state.rail = true;
    let rect = [0.0, 0.0, RAIL_WIDTH, 560.0];
    let layout = state.sidebar_view(rect);
    assert!(state.rail_shown());
    assert!(layout.agents.rows.len() >= 2, "agents get a share");
    assert!(layout.agents.more.is_some(), "and say what is out of view");
    if layout.total > layout.rows.len() {
        assert!(layout.more.is_some(), "tabs out of view are counted");
    }
}

#[test]
fn activity_background_rows_say_where_they_run_and_show_no_selection_until_the_keyboard() {
    let rect = [700.0, 52.0, 308.0, 560.0];
    let mut state = PanelsState::new();
    state.mode = RightMode::Activity;
    state
        .workspace_names
        .insert("w1".to_owned(), "seyal".to_owned());
    state.activity = parse_activity(&json!({"activity":{"agents":[],"background":[
        {"label":"cargo test","secs":1,"pane":"p0","tab":"t1","workspace":"w1"},
        {"label":"cargo build","secs":540,"pane":"p0","tab":"t1","workspace":"w1"},
        {"label":"orphan","secs":1}]}}));
    let rows = state.act_rows();
    assert_eq!(rows[0].sub, "seyal", "where, and no age for a new job");
    assert_eq!(rows[1].sub, "seyal \u{b7} 9m ago");
    assert_eq!(rows[2].sub, "Just started");
    assert!(rows.iter().all(|row| row.sub != "now"));
    // The first row is not filled in on open; the keyboard selects it.
    let drawn = |state: &PanelsState| {
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, state, [0.0, 0.0], colors(false));
        scene.len()
    };
    state.act_sel = 0;
    let quiet = drawn(&state);
    state.act_sel = 99;
    assert_eq!(drawn(&state), quiet, "no wash on the first row");
    state.act_sel = 0;
    state.focus = Some(PanelFocus::Right);
    state.keyboard_focus = true;
    assert!(drawn(&state) > quiet, "the keyboard shows the selection");
}

/// Three workspaces of two tabs each; the second is active and its second tab is selected.
fn three_workspaces(collapsed_active: bool) -> serde_json::Value {
    let tab = |id: &str, pane: &str| json!({"id":id,"name":id,"root":{"type":"split","a":{"type":"pane","pane":pane},"b":{"type":"pane","pane":format!("{pane}b")}},"focus":pane});
    let panes: Vec<_> = ["a1", "a2", "b1", "b2", "c1", "c2"]
        .iter()
        .flat_map(|p| [json!({"id":p}), json!({"id":format!("{p}b")})])
        .collect();
    json!({"model": {"active_workspace": 1, "panes": panes, "workspaces": [
        {"id":"wa","name":"api","active_tab":0,"tabs":[tab("ta1","a1"),tab("ta2","a2")]},
        {"id":"wb","name":"web","color":"#336699","active_tab":1,"collapsed":collapsed_active,
         "quick_slot":2,"tabs":[tab("tb1","b1"),tab("tb2","b2")]},
        {"id":"wc","name":"docs","active_tab":0,"collapsed":false,"disclosure_set":true,
         "tabs":[tab("tc1","c1"),tab("tc2","c2")]},
    ]}})
}

#[test]
fn the_workspaces_depth_lists_every_workspace_with_its_tabs_nested_and_no_panes() {
    let layout = three_workspaces(false);
    let rows = navigator_rows(&layout, &[], TreeDepth::Workspaces, &mut Default::default());
    let shape: Vec<String> = rows
        .iter()
        .map(|row| match row {
            NavigatorRow::Workspace(w) => format!("ws {} {} {}", w.id, w.active, w.expanded),
            NavigatorRow::Tab(t) => format!("tab {} {}", t.id, t.active),
            NavigatorRow::Pane(p) => format!("pane {}", p.id),
        })
        .collect();
    // The inactive "api" group is closed; the active "web" one is open with its active tab
    // highlighted; "docs" was opened and stays open. Panes are never nested at this depth.
    assert_eq!(
        shape,
        [
            "ws wa false false",
            "ws wb true true",
            "tab tb1 false",
            "tab tb2 true",
            "ws wc false true",
            "tab tc1 false",
            "tab tc2 false",
        ]
    );
    let NavigatorRow::Workspace(web) = &rows[1] else {
        unreachable!()
    };
    assert_eq!(web.color, Some([0x33, 0x66, 0x99, 255]));
    assert_eq!((web.tab_count, web.quick_slot), (2, Some(2)));
    // A folded active workspace lists only its header.
    let folded = navigator_rows(
        &three_workspaces(true),
        &[],
        TreeDepth::Workspaces,
        &mut Default::default(),
    );
    assert!(matches!(&folded[1], NavigatorRow::Workspace(w) if w.active && !w.expanded));
    assert!(matches!(&folded[2], NavigatorRow::Workspace(w) if w.id == "wc"));
    // The older depths list the active workspace's tabs only, as before.
    let tabs = navigator_rows(&layout, &[], TreeDepth::Tabs, &mut Default::default());
    assert_eq!(tabs.len(), 2);
    assert_eq!(TreeDepth::parse("workspaces"), TreeDepth::Workspaces);
    assert_eq!(TreeDepth::parse("tabs"), TreeDepth::Tabs);
    assert_eq!(TreeDepth::parse("panes"), TreeDepth::Panes);
}

#[test]
fn workspace_headers_are_short_their_tabs_keep_full_rows_and_the_lens_is_on_the_active_tab() {
    let mut state = PanelsState::new();
    state.tree_depth = TreeDepth::Workspaces;
    state.navigator = navigator_rows(
        &three_workspaces(false),
        &[],
        TreeDepth::Workspaces,
        &mut Default::default(),
    );
    let layout = state.sidebar_view([0.0, 52.0, 256.0, 640.0]);
    assert_eq!(layout.rows.len(), 7);
    let height = |i: usize| layout.rows[i].0[3];
    assert_eq!(height(0), sidebar_layout::GROUP_ROW);
    assert!(height(2) > height(1), "a nested tab keeps the full tab row");
    assert_eq!(height(2), height(3));
    assert_eq!(
        layout.rows[2].0[0] - layout.rows[1].0[0],
        sidebar_layout::GROUP_INSET,
        "a nested tab sits in from its header"
    );
    // Groups are set apart: more room above a header than between a group's tabs.
    let gap =
        |a: usize, b: usize| layout.rows[b].0[1] - (layout.rows[a].0[1] + layout.rows[a].0[3]);
    assert!(gap(3, 4) > gap(2, 3));
    // The selection lens marks the active workspace's active tab, never a header.
    assert_eq!(state.navigator_focus(), 3);
    assert_eq!(
        draw::lens_target(&state, &layout.rows),
        Some(layout.rows[3].0)
    );
    // A nested tab's owner is its header, so a scrolled list pins the header above it.
    assert_eq!(state.owning_row(3), Some(1));
    assert_eq!(state.owning_row(1), None);
    let owner = |i: usize| state.owning_row(i);
    let group = |i: usize| state.is_group(i);
    let shape = sidebar_layout::RowShape {
        owner: &owner,
        group: &group,
    };
    let short = sidebar_layout::sidebar_layout_shaped(
        [0.0, 0.0, 256.0, 200.0],
        7,
        3,
        SidebarMetrics::default(),
        &shape,
    );
    assert_eq!(short.first, 3);
    assert_eq!(
        short.rows[0].1, 1,
        "the header is pinned over its scrolled tabs"
    );
    assert_eq!(short.rows[0].0[3], sidebar_layout::GROUP_ROW);
}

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
