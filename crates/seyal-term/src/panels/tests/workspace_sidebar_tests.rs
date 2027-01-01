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
