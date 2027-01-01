use super::*;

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
    let sidebar = [0.0, 52.0, 256.0, 640.0];
    let layout = state.sidebar_view(sidebar);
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
        draw::lens_target(&state, sidebar, &layout.rows),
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

#[test]
fn every_pair_of_core_reported_states_selects_the_higher_priority_tab_mark() {
    let states = [
        ("needs_you", "Needs you", 7, Status::AwaitingInput),
        ("failed", "Failed", 6, Status::Failed),
        ("on_hold", "On hold", 5, Status::OnHold),
        ("working", "Working", 4, Status::Working),
        ("waiting", "Waiting", 3, Status::Waiting),
        ("done", "Done", 2, Status::Completed),
        ("lost", "Lost", 1, Status::Lost),
    ];
    for &(a_id, a_word, a_rank, a_status) in &states {
        for &(b_id, b_word, b_rank, b_status) in &states {
            let panel = json!({"rows":[
                {"workspace":"w","tab":"t","pane":"p1","agent":{
                    "agent":"one","state":"idle","state_id":a_id,
                    "state_word":a_word,"state_priority":a_rank}},
                {"workspace":"w","tab":"t","pane":"p2","agent":{
                    "agent":"two","state":"idle","state_id":b_id,
                    "state_word":b_word,"state_priority":b_rank}}
            ]});
            let mut state = PanelsState::new();
            state.replace_pane_rows(pane_rows(&panel));
            assert_eq!(
                state.tab_status("t"),
                Some(if a_rank > b_rank { a_status } else { b_status }),
                "{a_id} / {b_id}"
            );
        }
    }
}

#[test]
fn projected_agent_states_feed_headers_tabs_rail_and_quiet_workspace_dots() {
    let mut panel = json!({
        "rows": [
            {"workspace":"w1","tab":"t1","pane":"p1","agent":{"agent":"one","state":"idle",
                "state_id":"waiting","state_word":"Waiting","state_priority":2},
                "process_status":"idle","process_status_source":"agent_report"},
            {"workspace":"w1","tab":"t1","pane":"p2","agent":{"agent":"two","state":"done",
                "state_id":"done","state_word":"Done","state_priority":1},
                "process_status":"completed","process_status_source":"agent_report"}
        ],
        "activity":{"agents":[
            {"agent":"one","workspace":"w1","tab":"t1","pane":"p1","state":"idle",
                "state_id":"waiting","state_word":"Waiting","state_priority":2},
            {"agent":"two","workspace":"w1","tab":"t1","pane":"p2","state":"done","unseen":true,
                "state_id":"done","state_word":"Done","state_priority":1}
        ]}
    });
    let layout = json!({"model": {
        "panes":[{"id":"p1"},{"id":"p2"}],
        "workspaces":[{"id":"w1","name":"Work","tabs":[
            {"id":"t1","root":{"type":"split","dir":"horizontal","a":{"pane":"p1"},"b":{"pane":"p2"}}}
        ]}]
    }});
    let mut state = PanelsState::new();
    state.activity = parse_activity(&panel);
    state.replace_pane_rows(pane_rows(&panel));
    state.navigator = navigator_rows(
        &layout,
        &state.rows,
        TreeDepth::Workspaces,
        &mut Default::default(),
    );
    assert_eq!(
        state.pane_metadata("p1").unwrap().header_status(),
        Some((Status::Waiting, "Waiting".into()))
    );
    assert_eq!(state.pane_agent_status("p1"), Some(Status::Waiting));
    assert_eq!(state.tab_status("t1"), Some(Status::Waiting));
    let [NavigatorRow::Workspace(workspace), NavigatorRow::Tab(tab)] = &state.navigator[..] else {
        panic!("expanded workspace and its tab: {:?}", state.navigator);
    };
    assert_eq!(
        state.tab_word(tab),
        Some((Status::Waiting, "Waiting".into()))
    );
    assert_eq!(workspace.status, Some(Status::Waiting));
    assert!(
        !workspace.status.unwrap().is_prominent(),
        "Waiting stays off the workspace dot"
    );
    panel["rows"][0]["agent"]["wait"] = json!({"kind":"background","background":{"count":3}});
    state.replace_pane_rows(pane_rows(&panel));
    assert_eq!(
        state.pane_metadata("p1").unwrap().header_status(),
        Some((Status::Waiting, "Waiting".into()))
    );
    assert_eq!(
        state.agent_state_words(&state.activity.agents[0]),
        ("Waiting on background (3)".into(), Status::Waiting)
    );

    // Change only the wire priorities to verify that both aggregators use the ranking Core
    // supplies even when the terminal's compatibility order would choose a different state.
    panel["rows"][1]["agent"]["state_priority"] = json!(3);
    state.replace_pane_rows(pane_rows(&panel));
    state.navigator = navigator_rows(
        &layout,
        &state.rows,
        TreeDepth::Workspaces,
        &mut Default::default(),
    );
    let [NavigatorRow::Workspace(workspace), NavigatorRow::Tab(tab)] = &state.navigator[..] else {
        panic!("expanded workspace and its tab");
    };
    assert_eq!(state.tab_status("t1"), Some(Status::Completed));
    assert_eq!(
        state.tab_word(tab),
        Some((Status::Completed, "Done".into()))
    );
    assert_eq!(workspace.status, Some(Status::Completed));
    for field in ["state_id", "state_word", "state_priority"] {
        panel["rows"][0]["agent"][field] = Value::Null;
        panel["activity"]["agents"][0][field] = Value::Null;
    }
    state.activity = parse_activity(&panel);
    state.replace_pane_rows(pane_rows(&panel));
    assert_eq!(state.pane_metadata("p1").unwrap().header_status(), None);
    assert_eq!(state.pane_agent_status("p1"), None);
}
