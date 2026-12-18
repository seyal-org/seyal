use super::*;
use serde_json::json;

#[test]
fn tab_rows_are_taller_than_the_pane_rows_nested_under_them() {
    let rect = [0.0, 0.0, 256.0, 600.0];
    let owner = |index: usize| (index > 0 && index < 3).then_some(0);
    let metrics = SidebarMetrics {
        spacing: 7.0,
        ..SidebarMetrics::default()
    };
    let layout = sidebar_layout_with(rect, 4, 0, false, metrics, &owner);
    let heights: Vec<f32> = layout.rows.iter().map(|(rect, _)| rect[3]).collect();
    assert_eq!(heights.len(), 4);
    assert!(heights[0] > heights[1] && heights[1] == heights[2] && heights[3] == heights[0]);
    // Nested rows follow their tab closely; the next tab keeps the usual gap.
    let gap =
        |a: usize, b: usize| layout.rows[b].0[1] - (layout.rows[a].0[1] + layout.rows[a].0[3]);
    assert!(gap(0, 1) < gap(2, 3));
}

#[test]
fn the_rail_stacks_one_item_per_tab_and_ends_with_a_centred_add_button() {
    let rect = [0.0, 0.0, RAIL_WIDTH, 400.0];
    let metrics = SidebarMetrics {
        rail: true,
        ..SidebarMetrics::default()
    };
    let layout = sidebar_layout_with(rect, 4, 0, true, metrics, &|_| None);
    assert_eq!(layout.rows.len(), 4, "the rail shows no activity cards");
    assert_eq!(layout.activity[3], 0.0);
    for (row, _) in &layout.rows {
        assert!(row[0] >= 0.0 && row[0] + row[2] <= RAIL_WIDTH);
        assert_eq!(row[3], sidebar_layout::RAIL_ITEM);
    }
    // The "+" ends the list: centred under the last item, not above the first.
    let add = layout.add;
    assert!((add[0] + add[2] * 0.5 - RAIL_WIDTH * 0.5).abs() < 0.01);
    let last = layout.rows[3].0;
    assert!(
        add[1] >= last[1] + last[3],
        "the add button is below the last item"
    );
    assert!(layout.rows[0].0[1] < add[1]);
    assert!(
        layout
            .rows
            .windows(2)
            .all(|pair| pair[0].0[1] < pair[1].0[1])
    );
}

#[test]
fn narrow_windows_have_no_sidebar_and_wide_ones_both_panels() {
    assert_eq!(plan(600.0, true, true, 174.0), PanelPlan::default());
    let p = plan(1200.0, true, true, 174.0);
    assert!(p.left == 174.0 && p.right >= 280.0);
    assert_eq!(plan(1200.0, false, false, 174.0), PanelPlan::default());
    assert_eq!(plan(800.0, true, true, 174.0).right, 0.0);
}

#[test]
fn the_right_panel_follows_its_preference_then_agents_and_changes() {
    assert!(!right_visible(RightPref::Auto, false, false));
    assert!(right_visible(RightPref::Auto, true, false));
    assert!(right_visible(RightPref::Auto, false, true));
    assert!(!right_visible(RightPref::Hidden, true, true));
    assert!(right_visible(RightPref::Files, false, false));
    assert_eq!(RightPref::parse("changes"), RightPref::Changes);
    assert_eq!(RightPref::parse("whatever"), RightPref::Auto);
}

#[test]
fn rows_carry_folder_branch_and_agent_evidence() {
    let state = json!({"rows":[
        {"pane":"p1","title":"zsh","folder":"seyal","branch":"main","focused":true,
         "agent":{"agent":"claude","state":"working","source":"observed","message":null}},
        {"pane":"p2","title":"vim\u{1b}[2J","folder":null,"focused":false,"agent":null}]});
    let rows = pane_rows(&state);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].folder, "seyal");
    assert_eq!(rows[0].agent.as_ref().unwrap().source, "observed");
    assert_eq!(evidence_text("claimed"), "Claimed");
    assert_eq!(rows[1].folder, "vim [2J", "controls become spaces");
    assert!(rows[0].focused && !rows[1].focused);
}

#[test]
fn diff_lines_pick_one_file_and_classify_lines() {
    let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n same\ndiff --git a/y b/y\n+other\n";
    let lines = diff_lines(diff, "x");
    let kinds: Vec<_> = lines.iter().map(|l| l.0).collect();
    assert_eq!(
        kinds,
        [
            DiffKind::Meta,
            DiffKind::Meta,
            DiffKind::Meta,
            DiffKind::Hunk,
            DiffKind::Del,
            DiffKind::Add,
            DiffKind::Context
        ]
    );
    assert!(diff_lines(diff, "z").is_empty());
    // A file path that is a suffix of another path is not confused with it.
    assert!(diff_lines("diff --git a/ax b/ax\n+1\n", "x").is_empty());
}

#[test]
fn diff_text_is_made_printable_and_bounded() {
    let long = "+".to_owned() + &"a".repeat(2000);
    let diff = format!("diff --git a/x b/x\n@@ -0 +1 @@\n+bad\u{7}\u{1b}]0;t\u{7}\n{long}\n");
    let lines = diff_lines(&diff, "x");
    assert!(lines.iter().all(|(_, t)| !t.chars().any(char::is_control)));
    assert_eq!(lines[3].1.chars().count(), MAX_LINE_CHARS);
}

#[test]
fn changes_parse_status_letters_and_errors() {
    let c = parse_changes(
        "/r",
        &json!({"files":[{"path":"a","status":"M"},{"path":"b","status":"A"}],"diff":"d","truncated":true}),
    );
    assert_eq!(c.files.len(), 2);
    assert_eq!(c.files[1].status, 'A');
    assert!(c.truncated && c.error.is_none());
    let e = parse_changes("/r", &json!({"error":{"message":"not a repo"}}));
    assert_eq!(e.error.as_deref(), Some("not a repo"));
}

#[test]
fn entries_list_folders_first_and_hide_dot_git() {
    let entries = parse_entries(&json!({"entries":[
        {"name":"b.txt","kind":"file","size":3},
        {"name":".git","kind":"dir","size":null},
        {"name":"zed","kind":"dir","size":null},
        {"name":"Alpha","kind":"file","size":1},
        {"name":"core","kind":"dir","size":null}]}));
    let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["core", "zed", "Alpha", "b.txt"]);
}

#[test]
fn paths_navigate_and_shorten() {
    assert_eq!(parent_of("/a/b").as_deref(), Some("/a"));
    assert_eq!(parent_of("/a").as_deref(), Some("/"));
    assert_eq!(parent_of("/"), None);
    assert_eq!(join_path("/a", "b"), "/a/b");
    assert_eq!(join_path("/", "b"), "/b");
    assert_eq!(shorten_path("/a/very/long/path", 8), "…ng/path");
    assert_eq!(shorten_path("/a", 8), "/a");
    assert_eq!(folder_name("/x/seyal/"), "seyal");
    assert_eq!(folder_name("/"), "/");
}

#[test]
fn bell_rows_sit_inside_the_dropdown() {
    let (frame, rows) = bell_layout(1000.0, 12);
    assert_eq!(rows.len(), BELL_MAX_ROWS);
    for r in &rows {
        assert!(r[0] >= frame[0] && r[0] + r[2] <= frame[0] + frame[2]);
        assert!(r[1] + r[3] <= frame[1] + frame[3]);
    }
    assert!(bell_layout(1000.0, 0).1.is_empty());
    assert!(bell_layout(200.0, 2).0[0] >= 0.0);
    assert_eq!(age_text(5), "5s ago");
    assert_eq!(age_text(125), "2m ago");
}

#[test]
fn home_rows_use_a_readable_label_and_keep_custom_pane_names() {
    let split = json!({"type":"split","a":{"pane":"p1"},"b":{"pane":"p2"}});
    let mut layout = json!({"model":{"panes":[{"id":"p1","title":"~","cwd":"~"},{"id":"p2","cwd":"~"}],
        "workspaces":[{"id":"w1","name":"Personal","cwd":"~/","tabs":[{"id":"t1","root":split}]}]
    }});
    let rows = navigator_rows(&layout, &[], TreeDepth::Panes, &mut Default::default());
    assert!(matches!(&rows[0], NavigatorRow::Tab(t) if t.directory.as_deref() == Some("~")));
    assert!(matches!(&rows[1], NavigatorRow::Pane(p) if p.title == "Home"));
    layout["model"]["panes"][0]["title_override"] = json!("Notes");
    assert!(
        matches!(&navigator_rows(&layout, &[], TreeDepth::Panes, &mut Default::default())[1], NavigatorRow::Pane(p) if p.title == "Notes")
    );
    layout["model"]["panes"][0]["title_override"] = Value::Null;
    layout["model"]["panes"][0]["cwd"] = json!("/tmp/~");
    layout["model"]["workspaces"][0]["cwd"] = json!("/tmp/~");
    let rows = navigator_rows(&layout, &[], TreeDepth::Panes, &mut Default::default());
    assert!(matches!(&rows[0], NavigatorRow::Tab(t) if t.directory.as_deref() == Some("/tmp/~")));
    assert!(matches!(&rows[1], NavigatorRow::Pane(p) if p.title == "~"));
}

#[test]
fn the_sidebar_lists_the_active_workspaces_tabs_and_reaches_all_forty_panes() {
    let mut state = PanelsState::new();
    let tabs: Vec<_> = (0..10)
        .map(|tab| {
            let mut root = json!({"type":"pane", "pane":format!("p{}", tab * 4)});
            for pane in tab * 4 + 1..tab * 4 + 4 {
                root = json!({"type":"split", "a":root, "b":{"type":"pane", "pane":format!("p{pane}")}});
            }
            json!({"id":format!("t{tab}"),"name":format!("Tab {tab}"),"root":root,"focus":"p0"})
        })
        .collect();
    let model_panes: Vec<_> = (0..41).map(|i| json!({"id":format!("p{i}")})).collect();
    let layout_model = json!({"model": {"active_workspace": 1, "panes":model_panes,"workspaces": [
        {"id": "w1", "name": "Production", "tabs":[
            {"id":"other","name":"Other","root":{"type":"pane","pane":"p40"},"focus":"p40"}]},
        {"id": "w2", "name": "Development", "tabs": tabs},
    ]}});
    let rows = |depth, disclosure: &mut _| navigator_rows(&layout_model, &[], depth, disclosure);
    // Tabs only: one row per tab of the active workspace, none from the other workspace.
    let flat = rows(TreeDepth::Tabs, &mut Default::default());
    assert_eq!(flat.len(), 10);
    assert!(
        flat.iter()
            .all(|row| matches!(row, NavigatorRow::Tab(t) if t.workspace == "w2"))
    );
    // The active tab's panes are nested under it by default.
    let default = rows(TreeDepth::Panes, &mut Default::default());
    assert_eq!(default.len(), 14);
    assert!(matches!(&default[1], NavigatorRow::Pane(p) if p.id == "p0" && p.focused));
    assert!(matches!(&default[5], NavigatorRow::Tab(t) if t.id == "t1" && !t.expanded));
    // With every tab open all forty panes are rows, and the last one can be scrolled to.
    let mut disclosure = (0..10).map(|i| (format!("t{i}"), true)).collect();
    state.navigator = rows(TreeDepth::Panes, &mut disclosure);
    let panes = state
        .navigator
        .iter()
        .filter(|row| matches!(row, NavigatorRow::Pane(_)))
        .count();
    assert_eq!(panes, 40);
    assert!(matches!(&state.navigator[49], NavigatorRow::Pane(p) if p.id == "p39"));
    assert_eq!(state.navigator_focus(), 1);
    state.sidebar_first = usize::MAX;
    let rect = [8.0, 52.0, 220.0, 400.0];
    let layout = state.activity_view(rect).0;
    let (last, index) = layout.rows.last().unwrap();
    assert_eq!(*index, 49);
    assert_eq!(
        sidebar_hit(&layout, [last[0] + 2.0, last[1] + 2.0]),
        Some(SidebarHit::Row(49)),
    );
    assert_eq!(
        sidebar_hit(&layout, [layout.add[0] + 2.0, layout.add[1] + 2.0]),
        Some(SidebarHit::NewTab),
    );
}

#[test]
fn every_one_of_forty_panes_is_reachable_by_scrolling() {
    let mut state = PanelsState::new();
    let tabs: Vec<_> = (0..10)
        .map(|tab| {
            let mut root = json!({"type":"pane", "pane":format!("p{}", tab * 4)});
            for pane in tab * 4 + 1..tab * 4 + 4 {
                root = json!({"type":"split", "a":root, "b":{"type":"pane", "pane":format!("p{pane}")}});
            }
            json!({"id":format!("t{tab}"),"name":format!("Tab {tab}"),"root":root})
        })
        .collect();
    let model_panes: Vec<_> = (0..40).map(|i| json!({"id":format!("p{i}")})).collect();
    let layout_model = json!({"model": {"active_workspace": 0, "panes":model_panes,"workspaces": [
        {"id": "w1", "name": "Development", "tabs": tabs}]}});
    let mut disclosure = (0..10).map(|i| (format!("t{i}"), true)).collect();
    state.navigator = navigator_rows(&layout_model, &[], TreeDepth::Panes, &mut disclosure);
    let rect = [8.0, 52.0, 220.0, 400.0];
    let mut seen = vec![false; state.navigator.len()];
    for first in 0..state.navigator.len() {
        state.sidebar_first = first;
        for (_, index) in state.activity_view(rect).0.rows {
            seen[index] = true;
        }
    }
    assert!(seen.iter().all(|&shown| shown), "{seen:?}");
}

#[test]
fn screen_readers_get_changed_file_names() {
    let mut state = PanelsState::new();
    state.changes.files = vec![ChangedFile {
        path: "a.rs".into(),
        status: 'M',
    }];
    let panels = accessible_panels(&state, true, true);
    assert_eq!(panels[0].rows[0].1, "Modified a.rs");
    assert!(accessible_panels(&state, false, false).is_empty());
}

#[test]
fn selection_stays_inside_the_visible_window() {
    assert_eq!(keep_visible(0, 0, 5, 20), 0);
    assert_eq!(keep_visible(0, 7, 5, 20), 3);
    assert_eq!(keep_visible(10, 2, 5, 20), 2);
    assert_eq!(keep_visible(30, 19, 5, 20), 15);
    assert_eq!(keep_visible(3, 1, 0, 20), 0);
}

#[test]
fn sidebar_rows_fit_and_hit_test() {
    let rect = [8.0, 52.0, 220.0, 500.0];
    let layout = sidebar_layout(rect, 30, 0);
    assert!(layout.visible >= 5 && layout.visible < 30);
    // One slot is held back for the pinned tab row once the list scrolls.
    assert!(layout.rows.len() >= layout.visible);
    for (r, _) in &layout.rows {
        assert!(r[0] >= rect[0] && r[0] + r[2] <= rect[0] + rect[2]);
        assert!(
            r[1] + r[3] <= rect[1] + rect[3],
            "rows end inside the sidebar"
        );
    }
    let (second, _) = layout.rows[1];
    assert_eq!(
        sidebar_hit(&layout, [second[0] + 4.0, second[1] + 4.0]),
        Some(SidebarHit::Row(1))
    );
    assert_eq!(sidebar_hit(&layout, [0.0, 0.0]), None);
    let scrolled = sidebar_layout(rect, 30, 10);
    assert_eq!(scrolled.rows[0].1, 10);
    assert!(
        sidebar_layout([0.0, 0.0, 200.0, 70.0], 3, 0)
            .rows
            .is_empty()
    );
}

#[test]
fn a_scrolled_list_keeps_its_tab_row_pinned_and_every_row_reachable() {
    let rect = [8.0, 52.0, 220.0, 500.0];
    // Row 0 is a tab; rows 1..12 are its panes. Row 12 is a second tab with the rest.
    let owner = |index: usize| match index {
        0 | 12 => None,
        i if i < 12 => Some(0),
        _ => Some(12),
    };
    let layout =
        |first| sidebar_layout_with(rect, 30, first, false, SidebarMetrics::default(), &owner);
    // At the top nothing is pinned: the list starts at its first row.
    assert_eq!(layout(0).rows[0].1, 0);
    // Scrolled into the first workspace's rows, that workspace stays in the first slot and
    // the next slot is the first scrolled row.
    let scrolled = layout(5);
    assert_eq!(scrolled.rows[0].1, 0);
    assert_eq!(scrolled.rows[1].1, 5);
    // The pinned row is hit-testable at its own rectangle.
    let (pinned, _) = scrolled.rows[0];
    assert_eq!(
        sidebar_hit(&scrolled, [pinned[0] + 4.0, pinned[1] + 4.0]),
        Some(SidebarHit::Row(0))
    );
    // Rows of the second workspace pin that workspace instead.
    assert_eq!(layout(15).rows[0].1, 12);
    // Scrolled to the end, the last row is on screen and still has its workspace above it.
    let end = layout(usize::MAX);
    assert_eq!(end.rows[0].1, 12);
    assert_eq!(end.rows.last().unwrap().1, 29);
    // Every row is on screen in some scroll position, so none is unreachable.
    let mut seen = [false; 30];
    for first in 0..30 {
        for (_, index) in layout(first).rows {
            seen[index] = true;
        }
    }
    assert!(seen.iter().all(|&shown| shown), "{seen:?}");
}

#[test]
fn right_panel_regions_do_not_overlap_and_hit_test() {
    let rect = [700.0, 52.0, 320.0, 560.0];
    for mode in [RightMode::Changes, RightMode::Files] {
        let l = right_layout(rect, mode, 40);
        assert!(l.list[1] + l.list[3] <= rect[1] + rect[3]);
        if mode == RightMode::Changes {
            assert!(l.body[1] >= l.list[1] + l.list[3]);
            assert!(l.body[1] + l.body[3] <= rect[1] + rect[3]);
            assert!(l.list_rows() >= 2 && l.diff_rows() > 5);
        } else {
            assert_eq!(l.body[3], 0.0);
        }
        assert_eq!(
            right_hit(&l, [l.tabs[1].0[0] + 2.0, l.tabs[1].0[1] + 2.0]),
            Some(RightHit::Tab(RightMode::Files))
        );
        assert_eq!(
            right_hit(&l, [l.close[0] + 2.0, l.close[1] + 2.0]),
            Some(RightHit::Close)
        );
        assert_eq!(
            right_hit(&l, [l.list[0] + 2.0, l.list[1] + LIST_ROW * 1.5]),
            Some(RightHit::Row(1))
        );
    }
}

#[test]
fn activity_nests_children_and_subagents_and_cuts_with_a_tail() {
    let state = json!({"activity": {
        "agents": [
            {"agent": "lead", "state": "working", "pane": "p1", "tab": "t1", "workspace": "w1", "subagents": [{"kind": "explore"}]},
            {"agent": "kid", "state": "idle", "parent": "lead", "pane": "p2", "tab": "t1", "workspace": "w1", "subagents": []},
            {"agent": "solo", "state": "blocked", "pane": "p3", "tab": "t2", "workspace": "w2", "subagents": []}],
        "background": [{"kind": "process", "label": "npm run dev", "agent": "lead", "secs": 90,
            "pane": "p1", "tab": "t1", "workspace": "w1"}],
        "active": {"workspace": "w1", "tab": "t1"}}});
    let act = parse_activity(&state);
    assert_eq!(
        (
            act.agents.len(),
            act.subagent_total,
            act.background.len(),
            act.blocked
        ),
        (3, 1, 1, 1)
    );
    let lines = activity_window(&act, true, true, 20, [0, 0]).0;
    let names: Vec<String> = lines
        .iter()
        .filter_map(|l| match l {
            ActLine::Agent { name, depth, .. } => Some(format!("{name}@{depth}")),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["lead@0", "kid@1", "solo@0"]);
    assert!(
        matches!(lines[2], ActLine::Sub { .. }),
        "subagent sits under its agent"
    );
    assert!(
        matches!(lines[0], ActLine::Header { alert: 1, .. }),
        "the header counts who needs you"
    );
    let (compact, max) = activity_window(&act, true, true, 4, [0, 0]);
    assert_eq!(compact.len(), 4);
    assert!(matches!(&compact[1], ActLine::Agent { name, .. } if name == "lead"));
    let scrolled = activity_window(&act, true, true, 4, [max[0], 0]).0;
    assert!(matches!(&scrolled[1], ActLine::Agent { name, .. } if name == "solo"));
    let cut = activity_window(&act, true, true, 5, [0, 0]).0;
    assert_eq!(cut.len(), 5);
    assert!(
        cut.iter()
            .filter(|l| matches!(l, ActLine::Header { .. }))
            .count()
            == 2,
        "both headers stay reachable"
    );
    assert!(
        cut.iter()
            .any(|l| matches!(l, ActLine::More { rest, .. } if *rest > 0))
    );
    let closed = activity_window(&act, false, false, 20, [0, 0]).0;
    assert_eq!(closed.len(), 2, "closed sections keep only their headers");
}

#[test]
fn clicks_go_to_the_right_place() {
    let state = json!({"activity": {
        "agents": [{"agent": "a", "state": "blocked", "pane": "p3", "tab": "t2", "workspace": "w2",
            "subagents": [{"kind": "explore"}]}],
        "background": [
            {"kind": "process", "label": "srv", "agent": "a", "secs": 1, "pane": "p3", "tab": "t2", "workspace": "w2"},
            {"kind": "job", "label": "build", "secs": 1}]}});
    let act = parse_activity(&state);
    let lines = activity_window(&act, true, true, 20, [0, 0]).0;
    let here = Place {
        workspace: "w2".into(),
        tab: "t2".into(),
        pane: "p3".into(),
    };
    let clicks: Vec<Option<ActClick>> = lines.iter().map(ActLine::click).collect();
    assert_eq!(clicks[0], Some(ActClick::Toggle(true)));
    assert_eq!(clicks[1], Some(ActClick::Goto(here.clone())), "agent");
    assert_eq!(
        clicks[2],
        Some(ActClick::Goto(here.clone())),
        "subagent goes to its agent"
    );
    assert_eq!(clicks[3], Some(ActClick::Toggle(false)));
    assert_eq!(
        clicks[4],
        Some(ActClick::Goto(here)),
        "process goes to its terminal"
    );
    assert_eq!(clicks[5], None, "a job has no pane");
}

#[test]
fn dots_say_what_state_means() {
    use super::super::agent_ui::Dot;
    assert_eq!(Dot::of("idle", false), Dot::Idle);
    assert_eq!(Dot::of("working", false), Dot::Working);
    assert_eq!(
        Dot::of("blocked", true),
        Dot::Blocked,
        "needing you beats unseen"
    );
    assert_eq!(Dot::of("idle", true), Dot::Unseen);
    assert_eq!(Dot::of("done", true), Dot::Unseen);
    assert_eq!(Dot::of("???", false), Dot::Unknown);
    assert!(Dot::Blocked > Dot::Unseen && Dot::Unseen > Dot::Working && Dot::Working > Dot::Idle);
}

#[test]
fn workspace_and_activity_viewports_share_height_independently_of_content() {
    let rect = [0.0, 0.0, 240.0, 600.0];
    let sparse = sidebar_layout_with(rect, 1, 0, true, SidebarMetrics::default(), &|_| None);
    let crowded = sidebar_layout_with(rect, 500, 499, true, SidebarMetrics::default(), &|_| None);
    assert_eq!(sparse.activity, crowded.activity);
    assert!(crowded.visible >= 2);
    assert_eq!(crowded.rows.last().unwrap().1, 499);
    assert!(
        crowded
            .rows
            .iter()
            .all(|(row, _)| row[1] + row[3] < crowded.activity[1])
    );

    let mut state = busy(30, 0);
    let (_, start, max) = state.activity_view_full(rect);
    assert!(max[0] > 0);
    state.act_first[0] = max[0];
    let (layout, end, _) = state.activity_view_full(rect);
    assert_eq!(layout.activity, sparse.activity);
    assert!(matches!(
        start.first(),
        Some(ActLine::Header { agents: true, .. })
    ));
    assert!(matches!(
        end.first(),
        Some(ActLine::Header { agents: true, .. })
    ));
    assert!(
        end.iter()
            .any(|line| matches!(line, ActLine::Agent { name, .. } if name == "a29"))
    );
}

fn busy(agents: usize, bg: usize) -> PanelsState {
    let agents: Vec<Value> = (0..agents)
        .map(|i| {
            json!({"agent": format!("a{i}"), "state": "working", "pane": format!("p{i}"),
            "tab": "t1", "workspace": "w1", "subagents": []})
        })
        .collect();
    let background: Vec<Value> = (0..bg)
        .map(|i| {
            json!({"kind": "process", "label": format!("job{i}"), "secs": 5, "pane": "p0",
            "tab": "t1", "workspace": "w1"})
        })
        .collect();
    let mut state = PanelsState::new();
    state.activity = parse_activity(
        &json!({"activity": {"agents": agents, "background": background,
        "active": {"workspace": "w1", "tab": "t1"}}}),
    );
    state.rows = (0..8)
        .map(|i| PaneRow {
            pane: format!("p{i}"),
            tab: "t1".into(),
            workspace: "w1".into(),
            title: "t".into(),
            folder: "f".into(),
            cwd: None,
            repo: None,
            branch: None,
            focused: i == 0,
            agent: None,
            process: None,
            status: None,
            status_source: None,
            wait: None,
        })
        .collect();
    state
}

#[test]
fn a_block_without_height_has_no_hit_lines() {
    // So short that the activity block gets no room at all.
    let rect = [0.0, 0.0, 240.0, 115.0];
    let state = busy(3, 0);
    let (layout, lines) = state.activity_view(rect);
    assert_eq!(layout.activity[3], 0.0);
    assert!(lines.is_empty());
    let at = [layout.add[0] + 2.0, layout.add[1] + 2.0];
    assert_eq!(activity_hit(&layout, &lines, at), None);
    assert_eq!(sidebar_hit(&layout, at), Some(SidebarHit::NewTab));
    // Whatever lines are passed, none can be hit outside the block.
    let many = activity_window(&state.activity, true, true, 50, [0, 0]).0;
    assert_eq!(activity_hit(&layout, &many, at), None);
}

#[test]
fn overflow_keeps_both_headers_and_more_scrolls_through_the_rest() {
    let state = busy(30, 4);
    let (lines, max) = activity_window(&state.activity, true, true, 8, [0, 0]);
    assert_eq!(lines.len(), 8);
    let headers: Vec<bool> = lines
        .iter()
        .filter_map(|l| match l {
            ActLine::Header { agents, .. } => Some(*agents),
            _ => None,
        })
        .collect();
    assert_eq!(headers, [true, false], "Background stays reachable");
    assert!(max[0] > 0);
    let more = lines
        .iter()
        .find_map(|l| match l {
            ActLine::More { agents: true, .. } => l.click(),
            _ => None,
        })
        .expect("the agents tail is clickable");
    let ActClick::Scroll { page, wrap, .. } = more else {
        panic!("scrolls")
    };
    assert!(!wrap && page > 0);
    // Scrolled to the end, the tail turns into "back to top".
    let (end, _) = activity_window(&state.activity, true, true, 8, [max[0], 0]);
    assert!(end.iter().any(|l| matches!(
        l,
        ActLine::More {
            agents: true,
            rest: 0,
            ..
        }
    )));
    let last = end.iter().rev().find_map(|l| match l {
        ActLine::Agent { name, .. } => Some(name.clone()),
        _ => None,
    });
    assert_eq!(last.as_deref(), Some("a29"), "the last agent is reachable");
    assert_eq!(section_of(&lines, 0), 0);
    assert_eq!(section_of(&lines, lines.len() - 1), 1);
}

#[test]
fn the_pane_list_scrolls_by_the_drawn_viewport_not_the_plain_one() {
    let rect = [0.0, 0.0, 240.0, 600.0];
    let state = busy(10, 10);
    let plain = sidebar_layout(rect, state.rows.len(), 0).visible;
    let drawn = state.activity_view(rect).0.visible;
    assert!(drawn < plain, "activity takes room from the pane list");
    // Selecting the last pane scrolls it into the drawn window.
    let last = state.rows.len() - 1;
    let first = keep_visible(0, last, drawn, state.rows.len());
    assert!(first + drawn > last);
    assert!(!(first + plain > last && first + drawn <= last));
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
fn live_state_wins_over_the_cached_dot_but_keeps_the_unseen_flag() {
    use super::super::agent_ui::Dot;
    let mut state = PanelsState::new();
    state.activity = parse_activity(&json!({"activity": {"agents": [
        {"agent": "a", "state": "working", "pane": "p1", "tab": "t", "workspace": "w", "subagents": []},
        {"agent": "b", "state": "idle", "unseen": true, "pane": "p2", "tab": "t", "workspace": "w", "subagents": []}]}}));
    assert_eq!(state.dot_for("p1"), Some(Dot::Working));
    state.live.insert("p1".into(), "blocked".into());
    assert_eq!(
        state.dot_for("p1"),
        Some(Dot::Blocked),
        "no stale working dot"
    );
    state.live.insert("p2".into(), "idle".into());
    assert_eq!(state.dot_for("p2"), Some(Dot::Unseen));
}

#[test]
fn activity_rows_have_spoken_names() {
    let state = busy(1, 1);
    let rows = accessible_activity(&state.activity);
    assert_eq!(rows[0].0, "Agents: a0, working");
    assert_eq!(rows[1].0, "Background: job0, running 5 seconds");
    assert_eq!(spoken_duration(120), "2 minutes");
    assert_eq!(spoken_duration(60), "1 minute");
    let panels = accessible_panels(&state, true, false);
    assert_eq!(panels[0].label, "Activity");
    assert_eq!(activity_row_of(panels[0].rows[1].0), Some(1));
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
    assert_eq!(state.tab_process("t3"), Some("claude"));
    let accessible = accessible_activity(&state.activity);
    assert!(accessible[0].0.contains("Assistant"));
    assert!(accessible[0].0.contains("Review the layout"));
    assert!(!accessible[0].0.contains("49e5"));
}

#[test]
fn agent_context_never_repeats_a_part() {
    use super::draw::agent_context;
    assert_eq!(
        agent_context(Some("Work"), Some("api")).as_deref(),
        Some("Work \u{b7} api")
    );
    assert_eq!(
        agent_context(Some("api"), Some("api")).as_deref(),
        Some("api")
    );
    assert_eq!(agent_context(None, Some("api")).as_deref(), Some("api"));
    assert_eq!(agent_context(None, None), None);
}

#[test]
fn activity_sections_become_one_card_each_with_a_gap_between() {
    let header = |agents| ActLine::Header {
        agents,
        count: 1,
        open: true,
        alert: 0,
    };
    let agent = || ActLine::Agent {
        name: "a".into(),
        message: None,
        dot: Dot::Working,
        depth: 0,
        place: None,
    };
    let lines = [header(true), agent(), header(false), agent()];
    let spans: Vec<(usize, Rect)> = (0..4)
        .map(|i| (i, [0.0, i as f32 * 32.0, 100.0, 30.0]))
        .collect();
    let cards = draw::act_cards(&lines, &spans);
    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0], [0.0, 0.0, 100.0, 62.0 - 4.0]);
    assert_eq!(cards[1], [0.0, 64.0, 100.0, 62.0 + 3.0]);
    assert!(cards[0][1] + cards[0][3] < cards[1][1]);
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
    };
    let state = PanelsState::new();
    let text_of = |tab: &navigator::TabRow| {
        let mut scene = UiScene::default();
        draw::draw_tab_row(
            &mut scene,
            [0.0, 0.0, 256.0, 46.0],
            tab,
            false,
            &state,
            [-1.0, -1.0],
            colors,
            &appearance,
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
    assert!(words.iter().any(|t| t == "~/api \u{b7} node"), "{words:?}");
    let unknown = text_of(&tab(None, None));
    assert!(
        !unknown.iter().any(|t| t == ">_"),
        "no text monogram on the neutral tile: {unknown:?}"
    );
}

#[test]
fn the_tab_subtitle_is_the_tilde_path_elided_from_the_start_then_the_program() {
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
    };
    assert_eq!(
        draw::tab_subtitle(&tab, &appearance).as_deref(),
        Some("~/code/a/very/deep/path/seyal \u{b7} cargo")
    );
    let mut scene = UiScene::default();
    draw::draw_tab_row(
        &mut scene,
        [0.0, 0.0, 180.0, 46.0],
        &tab,
        false,
        &PanelsState::new(),
        [-1.0, -1.0],
        colors,
        &appearance,
    );
    let subtitle = scene
        .texts()
        .into_iter()
        .find(|t| t.text.contains("seyal"))
        .expect("a subtitle");
    assert!(subtitle.ellipsize_start && !subtitle.ellipsize_middle);
}

fn chevron_dots(tab: &navigator::TabRow, others: Vec<NavigatorRow>) -> usize {
    use crate::app::appearance::Appearance;
    let colors = Appearance::default().colors(false, false);
    let appearance = Appearance::default();
    let mut state = PanelsState::new();
    state.navigator = others;
    let mut scene = UiScene::default();
    draw::draw_tab_row(
        &mut scene,
        [0.0, 0.0, 256.0, 46.0],
        tab,
        false,
        &state,
        [-1.0, -1.0],
        colors,
        &appearance,
    );
    // The disclosure chevron is a chain of tiny dots at the row's leading edge.
    scene
        .shapes()
        .iter()
        .filter(|s| s.rect[2] <= 2.0 && s.rect[0] < 15.0)
        .count()
}

#[test]
fn only_a_tab_with_several_panes_has_a_disclosure_chevron() {
    let tab = |panes| navigator::TabRow {
        id: "t".into(),
        workspace: "w".into(),
        title: "dev".into(),
        active: false,
        expanded: false,
        pane_count: panes,
        status: None,
        persistent_disclosure: false,
        directory: None,
        process: None,
    };
    assert_eq!(chevron_dots(&tab(1), vec![]), 0, "one pane: no chevron");
    assert!(chevron_dots(&tab(2), vec![]) > 0, "two panes: a chevron");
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
        })
        .collect();
    assert_eq!(
        kinds,
        ["tab t1 false", "tab t2 true", "pane p2", "pane p3"],
        "{kinds:?}"
    );
}

#[test]
fn a_short_activity_list_sits_on_the_bottom_edge() {
    let mut layout = sidebar_layout([0.0, 0.0, 200.0, 600.0], 1, 0);
    layout.activity = [7.0, 400.0, 186.0, 4.0 * ACT_LINE];
    let bottom = layout.activity[1] + layout.activity[3];
    let short = layout.clone().pinned(2);
    assert_eq!(short.activity[3], 2.0 * ACT_LINE);
    assert_eq!(short.activity[1] + short.activity[3], bottom);
    assert_eq!(layout.pinned(9).activity[3], 4.0 * ACT_LINE);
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
    use super::super::agent_ui::{Dot, dot_status, draw_dot};
    assert_eq!(Dot::of("failed", false), Dot::Failed);
    assert_eq!(
        Dot::of("failed", true),
        Dot::Failed,
        "failure is not hidden by unseen"
    );
    assert_eq!(Dot::Failed.word(), "failed");
    assert!(Dot::Blocked > Dot::Failed && Dot::Failed > Dot::Unseen);
    // A state this window does not know is a quiet unknown, never a crash or an alarm.
    assert_eq!(Dot::of("exploded", false), Dot::Unknown);
    assert_eq!(state_text("failed"), "Failed");
    assert_eq!(state_text("exploded"), "Unknown");
    // Rendered: the Agents card draws the pane header's failed mark, a cross, not the "needs you" mark.
    assert_eq!(dot_status(Dot::Failed), Some(Status::Failed));
    let colors = super::super::appearance::Appearance::default().colors(true, false);
    let glyphs = |dot| {
        let mut scene = super::super::gpu::UiScene::default();
        draw_dot(&mut scene, [0.0, 0.0, 14.0, 14.0], dot, colors);
        scene
            .texts()
            .iter()
            .map(|t| t.text.clone())
            .collect::<Vec<_>>()
    };
    assert!(glyphs(Dot::Failed).iter().any(|t| t == "\u{2715}"));
    assert_ne!(glyphs(Dot::Failed), glyphs(Dot::Blocked));
    // Activity words carry it for a screen reader.
    let mut state = PanelsState::new();
    state.activity = parse_activity(&json!({"activity": {"agents": [
        {"agent": "a", "state": "failed", "pane": "p1", "tab": "t", "workspace": "w", "subagents": []}]}}));
    assert_eq!(state.dot_for("p1"), Some(Dot::Failed));
    assert_eq!(
        state.activity.blocked, 0,
        "failed does not count as needing you"
    );
    assert!(accessible_activity(&state.activity)[0].0.contains("failed"));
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
