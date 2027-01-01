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
    let layout = sidebar_layout_with(rect, 4, 0, metrics, &owner);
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
    let layout = sidebar_layout_with(rect, 4, 0, metrics, &|_| None);
    assert_eq!(layout.rows.len(), 4);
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

fn ask(sidebar: bool, right: bool, right_first: bool) -> PanelAsk {
    PanelAsk {
        sidebar,
        rail: false,
        sidebar_width: 255.0,
        right,
        right_width: 310.0,
        right_min: 240.0,
        right_first,
        pad: PAD,
    }
}

const PAD: CardPad = CardPad {
    grid_gap: 10.0,
    edge: 5.0,
    right_gap: 13.0,
};

/// The terminal card's width: the window less the panels and their gaps and margins.
fn card_width(window: f32, p: PanelPlan) -> f32 {
    window - p.left - p.right - PAD.total(p.left > 0.0, p.right > 0.0)
}

#[test]
fn wide_windows_show_both_panels_at_their_wanted_widths() {
    let p = plan(1200.0, ask(true, true, false));
    assert_eq!((p.left, p.right, p.rail), (255.0, 310.0, false));
    assert_eq!(plan(1200.0, ask(false, false, false)), PanelPlan::default());
}

#[test]
fn an_asked_for_panel_is_never_dropped_for_a_narrow_window() {
    // Sidebar alone at the owner's width.
    let p = plan(595.0, ask(true, false, false));
    assert!(
        p.left > 0.0 && card_width(595.0, p) >= MIN_TERMINAL,
        "{p:?}"
    );
    // Right alone.
    let p = plan(595.0, ask(false, true, true));
    assert!(
        p.right > 0.0 && card_width(595.0, p) >= MIN_TERMINAL,
        "{p:?}"
    );
    for width in [400.0, 450.0, 600.0, 900.0] {
        for (s, r) in [(true, false), (false, true)] {
            let p = plan(width, ask(s, r, r));
            assert!(p.left > 0.0 || !s, "{width} {p:?}");
            assert!(p.right > 0.0 || !r, "{width} {p:?}");
        }
    }
}

#[test]
fn a_squeeze_shrinks_then_rails_then_the_last_asked_panel_wins() {
    // Shrink: both fit at their minimums.
    let p = plan(900.0, ask(true, true, false));
    assert!(
        !p.rail && p.left >= SIDEBAR_MIN_WIDTH && p.right >= 240.0,
        "{p:?}"
    );
    assert!(card_width(900.0, p) >= MIN_TERMINAL - 0.01);
    // Rail: the full sidebar falls back to the rail beside the right panel, when the rail, the
    // panel's minimum and the terminal all fit.
    let p = plan(720.0, ask(true, true, false));
    assert!(p.rail && p.left == RAIL_WIDTH && p.right >= 240.0, "{p:?}");
    assert!(card_width(720.0, p) >= MIN_TERMINAL - 0.01, "{p:?}");
    // Still short: the panel asked for last wins and the other yields.
    let p = plan(595.0, ask(true, true, true));
    assert!(p.left == 0.0 && p.right > 0.0, "{p:?}");
    let p = plan(595.0, ask(true, true, false));
    assert!(p.right == 0.0 && p.left > 0.0, "{p:?}");
}

#[test]
fn the_right_panel_follows_its_preference_then_agents_and_changes() {
    assert!(!right_visible(RightPref::Auto, false, false));
    assert!(right_visible(RightPref::Auto, true, false));
    assert!(right_visible(RightPref::Auto, false, true));
    assert!(!right_visible(RightPref::Hidden, true, true));
    assert!(right_visible(RightPref::Files, false, false));
    assert_eq!(RightPref::parse("changes"), RightPref::Changes);
    assert_eq!(RightPref::parse("auto"), RightPref::Auto);
    assert_eq!(RightPref::parse("activity"), RightPref::Activity);
    assert_eq!(RightPref::parse("whatever"), RightPref::Hidden);
    assert_eq!(
        PanelsState::new().pref,
        RightPref::Hidden,
        "closed until opened"
    );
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
    assert_eq!(lines[2].1.chars().count(), MAX_LINE_CHARS);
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
    let layout = state.sidebar_view(rect);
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
fn a_pane_scrolled_into_view_from_above_brings_its_tab_row_with_it() {
    let mut state = PanelsState::new();
    let tabs: Vec<_> = (0..12)
        .map(|tab| {
            let a = format!("p{}", tab * 3);
            let b = format!("p{}", tab * 3 + 1);
            let c = format!("p{}", tab * 3 + 2);
            let root = json!({"type":"split","a":{"type":"split","a":{"type":"pane","pane":a},"b":{"type":"pane","pane":b}},"b":{"type":"pane","pane":c}});
            json!({"id":format!("t{tab}"),"name":format!("Tab {tab}"),"root":root})
        })
        .collect();
    let model_panes: Vec<_> = (0..36).map(|i| json!({"id":format!("p{i}")})).collect();
    let layout_model = json!({"model": {"active_workspace": 0, "panes":model_panes,"workspaces": [
        {"id": "w1", "name": "Development", "tabs": tabs}]}});
    let mut disclosure = (0..12).map(|i| (format!("t{i}"), i == 0)).collect();
    state.navigator = navigator_rows(&layout_model, &[], TreeDepth::Panes, &mut disclosure);
    // The list was scrolled to the end; the first tab (with 3 panes) is expanded again and its
    // last pane is selected: the tab row comes into view with it.
    state.sidebar_first = 8;
    let visible = 6;
    state.keep_sidebar_visible(3, visible);
    assert_eq!(state.sidebar_first, 0, "the tab row shows above its panes");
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
        for (_, index) in state.sidebar_view(rect).rows {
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
    let panels = accessible_panels(&state, true, &mut Default::default());
    assert_eq!(panels[0].rows[0].1, "Modified a.rs");
    assert!(accessible_panels(&state, false, &mut Default::default()).is_empty());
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
fn a_long_list_scrolls_with_a_cue_over_the_rows_and_a_short_one_does_not() {
    let rect = [8.0, 52.0, 220.0, 500.0];
    let owner = |_: usize| None;
    let long = sidebar_layout_with(rect, 16, 0, SidebarMetrics::default(), &owner);
    let [_, top, _, height] = long.scroll_area;
    assert!(height > 0.0, "a list that overflows shows its cue");
    assert_eq!((long.first, long.total), (0, 16));
    // The cue's area ends where the last whole row ends: no gap of unused room above the next
    // section beyond one row.
    let last = long.rows.last().unwrap().0;
    assert!((top + height - (last[1] + last[3])).abs() < 0.5);
    assert!(rect[1] + rect[3] - (last[1] + last[3]) < 46.0 + 8.0 + 6.0 + 1.0);
    let short = sidebar_layout_with(rect, 3, 0, SidebarMetrics::default(), &owner);
    assert_eq!(short.scroll_area[2], 0.0, "nothing scrolls, no cue");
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
    let layout = |first| sidebar_layout_with(rect, 30, first, SidebarMetrics::default(), &owner);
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
    for mode in [RightMode::Changes, RightMode::Files, RightMode::Activity] {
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
            right_hit(&l, [l.tabs[1].0[0] + 2.0, l.tabs[1].0[1] + 2.0], false),
            Some(RightHit::Tab(RightMode::Files))
        );
        assert_eq!(
            right_hit(&l, [l.close[0] + 2.0, l.close[1] + 2.0], false),
            Some(RightHit::Close)
        );
        assert_eq!(
            right_hit(&l, [l.list[0] + 2.0, l.list[1] + LIST_ROW * 1.5], false),
            Some(if mode == RightMode::Activity {
                RightHit::Activity
            } else {
                RightHit::Row(1)
            })
        );
    }
}

#[test]
fn run_detail_uses_full_activity_geometry_and_keeps_git_changes_drilldown() {
    let rect = [700.0, 52.0, 320.0, 560.0];
    let mut state = PanelsState::new();
    state.mode = RightMode::Changes;
    state.run_evidence = Some(RunEvidence {
        view: RunView::Reply,
        reply_text: Some("A retained reply".into()),
        reply_generation: Some(1),
        reply_availability: "complete".into(),
        ..Default::default()
    });
    assert_eq!(state.segment_mode(), RightMode::Activity);
    assert_eq!(state.content_mode(), RightMode::Activity);
    let layout = panel_layout(rect, &state);
    let old_changes = right_layout(rect, RightMode::Changes, state.list_len());
    assert!(layout.list[3] > old_changes.list[3]);
    assert!(layout.title[1] + layout.title[3] <= layout.list[1]);
    assert!(layout.list[1] > rect[1] + 44.0);
    assert_eq!(
        right_hit(
            &layout,
            [layout.list[0] + 2.0, layout.list[1] + LIST_ROW * 1.5],
            true
        ),
        Some(RightHit::Row(1))
    );

    let run = state.run_evidence.as_mut().unwrap();
    run.view = RunView::Changes;
    run.git_loaded = true;
    state.changes.files = vec![ChangedFile {
        path: "src/file.rs".into(),
        status: 'M',
    }];
    assert_eq!(state.segment_mode(), RightMode::Activity);
    assert_eq!(state.content_mode(), RightMode::Changes);
    let drilldown = right_layout(rect, state.content_mode(), state.list_len());
    assert!(drilldown.body[3] > 100.0);
}

fn texts_of(scene: &UiScene) -> Vec<String> {
    scene.texts().iter().map(|t| t.text.clone()).collect()
}

fn has(texts: &[String], want: &str) -> bool {
    texts.iter().any(|t| t == want)
}

fn colors(dark: bool) -> ChromeColors {
    crate::app::appearance::Appearance::default().colors(dark, false)
}

#[test]
fn the_header_has_three_equal_segments_a_close_button_and_a_hairline() {
    let rect = [700.0, 52.0, 308.0, 560.0];
    let l = right_layout(rect, RightMode::Files, 0);
    let widths: Vec<f32> = l.tabs.iter().map(|(r, _)| r[2]).collect();
    assert!(
        widths.iter().all(|w| (w - widths[0]).abs() < 0.01),
        "{widths:?}"
    );
    for (r, _) in &l.tabs {
        assert!(r[0] >= l.seg[0] && r[0] + r[2] <= l.seg[0] + l.seg[2] + 0.01);
    }
    assert!(
        l.seg[0] + l.seg[2] < l.close[0],
        "the close button has its own room"
    );
    assert_eq!(l.close[2], 26.0);
    assert_eq!(l.rule[1], rect[1] + 44.0);
    let modes: Vec<_> = l.tabs.iter().map(|(_, m)| *m).collect();
    assert_eq!(
        modes,
        [RightMode::Changes, RightMode::Files, RightMode::Activity]
    );
    for dark in [false, true] {
        let mut state = PanelsState::new();
        state.mode = RightMode::Activity;
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, &state, [0.0, 0.0], colors(dark));
        let texts = texts_of(&scene);
        for want in ["Changes", "Files", "Activity"] {
            assert!(has(&texts, want), "{want} missing from {texts:?}");
        }
    }
}

fn changes_state() -> PanelsState {
    let mut state = PanelsState::new();
    state.changes = parse_changes(
        "/r/seyal",
        &json!({"files":[{"path":"src/app/pane_header.rs","status":"M"},
            {"path":"tokens.rs","status":"A"}],
            "diff":"diff --git a/src/app/pane_header.rs b/src/app/pane_header.rs\nindex 1..2 100644\n--- a/src/app/pane_header.rs\n+++ b/src/app/pane_header.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n same\n"}),
    );
    state
}

#[test]
fn changes_show_file_tiles_and_a_diff_without_git_headers() {
    let rect = [700.0, 52.0, 308.0, 560.0];
    for dark in [false, true] {
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, &changes_state(), [0.0, 0.0], colors(dark));
        let texts = texts_of(&scene);
        // Two files: the list, under their folders, with their line counts.
        for want in [
            "2 changed files",
            "M",
            "A",
            "src",
            "/app",
            "pane_header.rs",
            "tokens.rs",
            "+1",
        ] {
            assert!(has(&texts, want), "{want} missing from {texts:?}");
        }
        let mut open = changes_state();
        open.file_open = true;
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, &open, [0.0, 0.0], colors(dark));
        let texts = texts_of(&scene);
        for want in [
            "\u{2039} All files",
            "2 of 2",
            "pane_header.rs",
            "src/app",
            "Lines 1\u{2013}2",
            "- old",
            "+ new",
            "O open in pane",
        ] {
            assert!(has(&texts, want), "{want} missing from {texts:?}");
        }
        for banned in ["diff --git", "index ", "---", "+++"] {
            assert!(
                !texts.iter().any(|t| t.starts_with(banned)),
                "{banned} shown in {texts:?}"
            );
        }
    }
}

fn mover() -> AgentNode {
    AgentNode {
        session: None,
        run_id: None,
        owned_tasks: None,
        name: "fix-login".into(),
        title: "Fix the login test".into(),
        named: true,
        kind: None,
        depth: 0,
        state_secs: None,
        message: None,
        dot: Dot::Working,
        has_projection: false,
        projection: None,
        parent: None,
        place: None,
        home: None,
        home_repo: None,
        home_branch: None,
        current_dir: None,
        repos: vec![],
        exited: false,
        subagents: vec![],
        unseen: false,
    }
}

/// Core's answer for an agent whose home is a worktree inside the repository it later entered.
fn agent_answer() -> Value {
    json!({"agent":"fix-login","repos_more":0,"repos":[
        {"repo":"/Users/me/work/api/worktrees/fix-login","home":true,
         "changes":{"files":[{"path":"src/auth/login.rs","status":"M"}],"diff":"x"}},
        {"repo":"/Users/me/work/api","home":false,
         "changes":{"files":[{"path":"src/api/client.ts","status":"M"}]}},
        {"repo":"/Users/me/work/web","home":false,"error":{"message":"not a repository"}}]})
}

fn agent_state() -> PanelsState {
    let mut view = AgentChanges::new(&mover(), None);
    view.apply(&agent_answer());
    let mut state = PanelsState::new();
    state.mode = RightMode::Changes;
    state.agent_changes = Some(view);
    state
}

#[test]
fn agent_row_keeps_its_recorded_home_after_moving_and_after_exit() {
    let mut state = PanelsState::new();
    state.activity = activity::parse_activity(&json!({"activity":{"agents":[{
        "agent":"worker","kind":"agent","state":"working","pane":"pane-1",
        "home":{"path":"/Users/me/api/worktrees/fix-login","repo":"/Users/me/api/worktrees/fix-login",
                "worktree":{"name":"fix-login","branch":"fix-login"}},
        "repos":["/Users/me/api/worktrees/fix-login","/Users/me/web"],
        "current_dir":"/Users/me/web",
        "process":{"exited":false}
    }]}}));
    let spoken = state.item_description(agents::Item(0)).unwrap();
    assert!(
        spoken.contains("/Users/me/api/worktrees/fix-login"),
        "{spoken}"
    );
    assert!(spoken.contains("fix-login"), "{spoken}");
    assert!(
        spoken.contains(&format!(
            "Working in {}",
            crate::app::tabstrip::tilde_path("/Users/me/web")
        )),
        "{spoken}"
    );
    state.activity.agents[0].current_dir = state.activity.agents[0].home.clone();
    let back = state.item_description(agents::Item(0)).unwrap();
    assert!(!back.contains("Working in"), "{back}");
    state.activity.agents[0].dot = Dot::Idle;
    state.activity.agents[0].exited = true;
    state.activity.agents[0].current_dir = None;
    let spoken = state.item_description(agents::Item(0)).unwrap();
    assert!(
        spoken.contains("/Users/me/api/worktrees/fix-login"),
        "{spoken}"
    );
    assert!(spoken.contains("also worked in"), "{spoken}");
}

#[test]
fn agent_changes_keep_home_first_and_admit_their_unattributed_limit() {
    let state = agent_state();
    let view = state.agent_changes.as_ref().unwrap();
    assert!(view.sections[0].home);
    assert_eq!(view.sections[1].repo, "/Users/me/work/api");
    assert!(right::agent_changes::LIMIT_NOTE.contains("may include work that is not this agent's"));
}

#[test]
fn ended_agent_names_the_parent_repo_as_other_work_after_a_worktree_home() {
    let mut state = PanelsState::new();
    state.activity = activity::parse_activity(&json!({"activity":{"agents":[{
        "agent":"worker", "state":"done", "pane":"pane-1", "exited":true,
        "home":{"path":"/project/worktrees/fix","repo":"/project/worktrees/fix"},
        "repos":["/project/worktrees/fix","/project"]
    }]}}));
    let spoken = state.item_description(agents::Item(0)).unwrap();
    assert!(spoken.contains("also worked in /project"), "{spoken}");
}

#[test]
fn an_away_row_is_taller_and_the_rows_after_it_follow_its_real_height() {
    let mut state = PanelsState::new();
    state.activity = activity::parse_activity(&json!({"activity":{"agents":[
        {"agent":"a","state":"working","pane":"p1","home":{"path":"/p/a"},
         "current_dir":"/p/elsewhere","repos":[],"exited":false},
        {"agent":"b","state":"working","pane":"p2","home":{"path":"/p/b"},
         "current_dir":"/p/b","repos":[],"exited":false}
    ]}}));
    let layout = state.agents_layout([0.0, 0.0, 250.0, 300.0]);
    let heights: Vec<f32> = layout.rows.iter().map(|(r, _)| r[3]).collect();
    assert_eq!(heights.len(), 2);
    assert!(heights.contains(&60.0) && heights.contains(&44.0));
    let (first, second) = (layout.rows[0].0, layout.rows[1].0);
    assert_eq!(first[1] + first[3], second[1]);
}

#[test]
fn away_agent_row_is_legible_in_light_and_dark_at_sidebar_width() {
    let mut state = PanelsState::new();
    state.activity = activity::parse_activity(&json!({"activity":{"agents":[{
        "agent":"worker", "state":"working", "pane":"pane-1",
        "home":{"path":"/Users/me/really-long-project/worktrees/fix-login",
                "worktree":{"branch":"fix-login"}},
        "current_dir":"/Users/me/web", "repos":[], "exited":false
    }]}}));
    for dark in [false, true] {
        let layout = state.agents_layout([0.0, 0.0, 250.0, 220.0]);
        let mut scene = UiScene::default();
        agents::draw_agents(
            &mut scene,
            &layout,
            &state,
            [-1.0, -1.0],
            colors(dark),
            &crate::app::appearance::Appearance::default(),
        );
        let texts = texts_of(&scene);
        assert!(
            has(
                &texts,
                &format!(
                    "Working in {}",
                    crate::app::tabstrip::tilde_path("/Users/me/web")
                )
            ),
            "{dark}: {texts:?}"
        );
        // The row keeps its two lines and adds the away line; the home folder and branch
        // are in the hover card and the spoken row.
        let spoken = state.item_description(agents::Item(0)).unwrap();
        assert!(spoken.contains("fix-login"), "{spoken}");
        assert!(spoken.contains("really-long-project"), "{spoken}");
        assert_eq!(layout.rows[0].0[3], 60.0);
    }
}

#[test]
fn an_agents_changes_name_the_home_repository_core_names_and_cut_paths_in_the_middle() {
    let state = agent_state();
    assert_eq!(
        state.list_len(),
        3 + 1 + 1 + 1,
        "three headers, a file, a file, a note"
    );
    let view = state.agent_changes.as_ref().unwrap();
    let homes: Vec<_> = view.sections.iter().map(|s| s.home).collect();
    assert_eq!(
        homes,
        [true, false, false],
        "Core's flag, not a path prefix, picks the home"
    );
    assert!(
        view.sections[0].changes.diff.is_empty(),
        "no diff text is kept"
    );
    let mut scene = UiScene::default();
    draw_right(
        &mut scene,
        [700.0, 52.0, 308.0, 560.0],
        &state,
        [0.0, 0.0],
        colors(false),
    );
    let texts = texts_of(&scene);
    for want in [
        "Home",
        "Also worked in",
        "login.rs",
        "client.ts",
        "Changes unavailable",
    ] {
        assert!(has(&texts, want), "{want} missing from {texts:?}");
    }
    assert!(
        texts
            .iter()
            .any(|t| t.contains('\u{2026}') && t.ends_with("/fix-login")),
        "the last folder of the worktree shows, the middle is cut: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("Changes made by path outside")),
        "the limit is stated: {texts:?}"
    );
}

#[test]
fn an_agents_view_says_so_while_it_reads_and_when_core_fails() {
    let rect = [700.0, 52.0, 308.0, 560.0];
    let mut state = PanelsState::new();
    state.mode = RightMode::Changes;
    state.agent_changes = Some(AgentChanges::new(&mover(), None));
    let draw = |state: &PanelsState| {
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, state, [0.0, 0.0], colors(false));
        texts_of(&scene)
    };
    assert!(has(&draw(&state), "Reading changes"));
    state
        .agent_changes
        .as_mut()
        .unwrap()
        .apply(&json!({"error":{"message":"no agent x"}}));
    assert!(has(&draw(&state), "Changes unavailable"));
}

#[test]
fn each_empty_state_names_what_is_missing() {
    let rect = [700.0, 52.0, 308.0, 560.0];
    let draw = |state: &PanelsState| {
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, state, [0.0, 0.0], colors(false));
        texts_of(&scene)
    };
    let mut state = PanelsState::new();
    assert!(has(&draw(&state), "No repository"));
    state.changes.repo = "/r".into();
    assert!(has(&draw(&state), "No changes"));
    state.mode = RightMode::Files;
    assert!(has(&draw(&state), "No folder"));
    state.mode = RightMode::Activity;
    assert!(has(&draw(&state), "No agent activity"));
}

#[test]
fn activity_lists_background_work_but_not_agents() {
    let rect = [700.0, 52.0, 308.0, 560.0];
    let mut state = PanelsState::new();
    state.mode = RightMode::Activity;
    state.activity = parse_activity(&json!({"activity":{"agents":[
        {"name":"release","state":"blocked","wait":{"kind":"approval"}}],
        "background":[{"label":"cargo test","agent":"dev","secs":540}]}}));
    for dark in [false, true] {
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, &state, [0.0, 0.0], colors(dark));
        let texts = texts_of(&scene);
        for want in ["Running without an agent", "cargo test", "dev, 9 min"] {
            assert!(has(&texts, want), "{want} missing from {texts:?}");
        }
        for absent in ["Agents", "release", "Approval"] {
            assert!(
                !has(&texts, absent),
                "{absent} must not be listed: {texts:?}"
            );
        }
    }
    assert_eq!(state.list_len(), 1);
    assert_eq!(
        state.act_items(),
        [
            right::ActItem::Caption(right::ActGroup::Background, 1),
            right::ActItem::Row(0)
        ]
    );
}

/// One workflow run, one background job and one agent run: the count, the rows drawn and the
/// rows a click finds are the same three, in the same order.
#[test]
fn a_workflow_run_is_one_row_of_activity_and_count_drawing_and_hits_agree() {
    let rect = [700.0, 52.0, 308.0, 560.0];
    let mut state = PanelsState::new();
    state.mode = RightMode::Activity;
    state.sidebar_on = false;
    state.activity = parse_activity(&json!({"activity":{"agents":[],
        "background":[{"label":"cargo test","agent":"dev","secs":540}]}}));
    state.activity.runs = super::activity::parse_runs(&json!({"items":[
        {"run_id":"a","agent":"fixer","state":"done","disposition":"closed",
         "started_ms":1_000,"ended_ms":2_000}]}));
    state.workflow_rows.push(ActRow {
        key: Some("workflow:r1".into()),
        run_id: None,
        name: "Release".into(),
        tile: Some("command".into()),
        chip: Some(("Failed".into(), ChipTone::Bad)),
        age: None,
        sub: "Stopped at step 2".into(),
        place: None,
    });
    let now = 2_000 + 60_000;
    let rows = state.act_rows_at(now);
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    // The workflow run sits after the job, in its own group.
    assert_eq!(names, ["cargo test", "Release", "fixer"]);
    assert_eq!(state.act_row_count(), 3, "the count is the rows");
    let items = state.act_items_at(now);
    let listed = items
        .iter()
        .filter(|i| matches!(i, right::ActItem::Row(_)))
        .count();
    assert_eq!(listed, state.act_row_count());
    assert_eq!(
        items[0],
        right::ActItem::Caption(right::ActGroup::Background, 1)
    );
    assert!(items.contains(&right::ActItem::Caption(right::ActGroup::Workflows, 1)));
    // Drawn: every row's name, and the chip of the workflow run.
    for dark in [false, true] {
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, &state, [0.0, 0.0], colors(dark));
        let texts = texts_of(&scene);
        for want in [
            "cargo test",
            "Workflows",
            "Release",
            "Failed",
            "Stopped at step 2",
            "fixer",
        ] {
            assert!(has(&texts, want), "{want} missing from {texts:?}");
        }
    }
    // Hit: the middle of each drawn row finds that row's number, and only that.
    let layout = right_layout(rect, RightMode::Activity, 0);
    assert_eq!(
        right_hit(
            &layout,
            [layout.list[0] + 20.0, layout.list[1] + 20.0],
            false
        ),
        Some(RightHit::Activity)
    );
    let window = right::act_window(&items, 0, layout.list[3]);
    assert_eq!(window.len(), items.len(), "all of it is on screen");
    let mut found = Vec::new();
    for (_, y, item) in &window {
        let mid = [layout.list[0] + 30.0, layout.list[1] + y + ACT_ROW * 0.5];
        let hit = act_hit(&items, 0, layout.list, mid);
        match item {
            right::ActItem::Row(n) => {
                assert_eq!(hit, Some(*n));
                found.push(*n);
            }
            right::ActItem::Caption(..) => assert_eq!(hit, None),
        }
    }
    assert_eq!(found, [0, 1, 2]);
    // Selection stays inside the three rows.
    assert_eq!(state.act_row_count().saturating_sub(1), 2);
}

#[test]
fn a_process_row_names_its_owner_before_where_it_runs() {
    let mut state = PanelsState::new();
    state.mode = RightMode::Activity;
    state.activity = parse_activity(&json!({"activity":{"agents":[],"background":[
        {"label":"npm run dev","agent":"dev","secs":120,"pane":"p1","workspace":"w1","tab":"t1"}]}}));
    let sub = &state.act_rows()[0].sub;
    assert!(sub.starts_with("dev"), "owner leads the subtitle: {sub}");
    assert!(sub.ends_with("2 min"), "age closes it: {sub}");
}

#[test]
fn the_activity_list_scrolls_in_whole_items_and_keeps_the_selection_in_view() {
    let items = act_items_for(20, 5);
    assert!(matches!(
        items[0],
        right::ActItem::Caption(right::ActGroup::Background, 20)
    ));
    let height = 200.0;
    let window = right::act_window(&items, 0, height);
    assert!(window.len() < items.len());
    let (_, y, last) = *window.last().unwrap();
    assert!(
        y + if matches!(last, right::ActItem::Row(_)) {
            ACT_ROW
        } else {
            crate::app::kit::GROUP_HEIGHT
        } <= height
    );
    let first = act_keep_visible(&items, 0, 12, height);
    assert!(
        right::act_window(&items, first, height)
            .iter()
            .any(|(_, _, it)| *it == right::ActItem::Row(12))
    );
    assert_eq!(
        act_keep_visible(&items, first, 0, height),
        0,
        "back to the top shows the caption"
    );
}

fn act_items_for(background: usize, runs: usize) -> Vec<right::ActItem> {
    right::act_items(&[
        (right::ActGroup::Background, background),
        (right::ActGroup::Today, runs),
    ])
}

#[test]
fn agent_runs_use_plain_words_and_hide_raw_ids_and_state_tokens() {
    let mut state = PanelsState::new();
    state.mode = RightMode::Activity;
    state.activity.runs = super::activity::parse_runs(&serde_json::json!({"items":[
        {"run_id":"run-live","agent":"alpha","state":"working","disposition":"live","started_ms":4},
        {"run_id":"run-done","agent":"beta","state":"done","disposition":"closed","started_ms":3,
         "root_run_id":"root-secret-1234"},
        {"run_id":"run-open","agent":"gamma","state":"failed","disposition":"orphaned","started_ms":2},
        {"run_id":"run-odd","agent":"delta","state":"mystery","disposition":"live","started_ms":1}
    ]}));
    let rows = state.act_rows();
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["alpha", "delta", "beta", "gamma"]);
    let chips: Vec<_> = rows
        .iter()
        .map(|r| r.chip.as_ref().map(|(label, _)| label.as_str()))
        .collect();
    assert_eq!(
        chips,
        [Some("Running"), Some("Unknown"), None, Some("Failed")]
    );
    for row in &rows {
        for raw in ["run-", "root-", "closed", "orphaned", "mystery"] {
            assert!(!row.name.contains(raw) && !row.sub.contains(raw));
            assert!(
                row.chip
                    .as_ref()
                    .is_none_or(|(label, _)| !label.contains(raw))
            );
        }
    }
    assert_eq!(
        state.act_items()[0],
        right::ActItem::Caption(right::ActGroup::Live, 2)
    );
}

#[test]
fn closed_runs_say_failed_for_a_failed_outcome_and_ended_for_any_other() {
    let mut state = PanelsState::new();
    state.mode = RightMode::Activity;
    state.activity.runs = super::activity::parse_runs(&serde_json::json!({"items":[
        {"run_id":"run-f","agent":"alpha","state":"failed","disposition":"closed","started_ms":3},
        {"run_id":"run-o","agent":"beta","state":"mystery","disposition":"closed","started_ms":2},
        {"run_id":"run-i","agent":"gamma","state":"idle","disposition":"closed","started_ms":1}
    ]}));
    let rows = state.act_rows();
    let words: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.name.as_str(),
                r.chip.as_ref().map(|(word, _)| word.as_str()),
            )
        })
        .collect();
    assert_eq!(
        words,
        [
            ("alpha", Some("Failed")),
            ("beta", Some("Ended")),
            ("gamma", Some("Ended"))
        ]
    );
}

#[test]
fn recent_runs_are_bounded_and_keep_attention_source() {
    let value = serde_json::json!({"items":[
        {"run_id":"run-a","agent":"worker","state":"working","disposition":"live","source":"observed","activity":"Waiting","wait":{"kind":"approval"},"pinned":true},
        {"run_id":"run-b","state":"done","disposition":"closed","source":"claimed","parent_run_id":"run-a","root_run_id":"run-a"}
    ]});
    let runs = super::activity::parse_runs(&value);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].run_id, "run-a");
    assert!(runs[0].needs_attention);
    assert!(runs[0].pinned);
    assert_eq!(runs[0].state, super::activity::RunState::Running);
    assert_eq!(runs[1].source, "claimed");
    assert_eq!(runs[1].depth, 1);

    let idle = super::activity::parse_runs(&serde_json::json!({"items":[
        {"run_id":"run-idle","state":"idle","disposition":"live"}
    ]}));
    assert_eq!(idle[0].state, super::activity::RunState::Idle);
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

fn busy(agents: usize, bg: usize) -> PanelsState {
    let agents: Vec<Value> = (0..agents)
        .map(|i| {
            json!({"agent": format!("a{i}"), "state": "working", "pane": format!("p{i}"),
            "tab": "t1", "workspace": "w1", "subagents": []})
        })
        .collect();
    let background: Vec<Value> = (0..bg)
        .map(|i| {
            json!({"kind": "process", "label": format!("job{i}"), "secs": 5, "pane": "p0", "agent": "a0",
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
            titled: true,
            agent_title: None,
            folder: "f".into(),
            cwd: None,
            repo: None,
            project: None,
            branch: None,
            focused: i == 0,
            agent: None,
            process: None,
            argv: Default::default(),
            tile: None,
            status: None,
            status_source: None,
            wait: None,
            host: None,
            saved_host: None,
            endpoint_unknown: false,
            environment: None,
            kube: None,
            kube_tool: false,
            identity: Default::default(),
            attention: Default::default(),
            typed_ssh: None,
            exited: false,
            ended: None,
        })
        .collect();
    state
}

#[path = "tests/sidebar_agent_tests.rs"]
mod sidebar_agent_tests;
#[path = "tests/sidebar_mail_tests.rs"]
mod sidebar_mail_tests;
#[path = "tests/sidebar_tests.rs"]
mod sidebar_tests;

#[test]
fn a_pane_row_carries_core_identity_and_keeps_unknown_unknown() {
    use super::{Connection, pane_rows};
    let rows = pane_rows(&json!({"rows": [
        {"pane": "p1", "identity": {"connection": "remote", "connection_basis": "program_name",
            "cwd_source": "process", "stale": false}},
        {"pane": "p2", "identity": {"connection": "local", "connection_basis": "shell_prompt",
            "cwd_source": "shell_report", "stale": true}},
        {"pane": "p3", "identity": {"connection": "unknown", "connection_basis": null}},
        {"pane": "p4"},
        {"pane": "p5", "identity": {"connection": "elsewhere"}},
        {"pane": "p6", "identity": {"connection": "remote", "connection_basis": "session_host",
            "cwd_source": "shell_report"}},
    ]}));
    assert_eq!(rows[0].identity.connection, Connection::Remote);
    assert!(rows[0].identity.likely_remote());
    assert!(
        rows[0]
            .identity
            .note()
            .unwrap()
            .contains("Likely working on another machine")
    );
    assert_eq!(rows[1].identity.connection, Connection::Local);
    let note = rows[1].identity.note().unwrap();
    assert!(
        note.contains("exited") && note.contains("not verified"),
        "{note}"
    );
    for unknown in [&rows[2], &rows[3], &rows[4]] {
        assert_eq!(unknown.identity.connection, Connection::Unknown);
        assert!(unknown.identity.note().is_none());
    }
    // A pane opened over ssh is remote for certain: no "likely", no folder caveat.
    assert!(!rows[5].identity.likely_remote());
    assert!(rows[5].identity.note().is_none());
}

#[test]
fn attention_gives_an_ended_or_lapsed_agent_a_word_and_never_shows_a_guess_as_a_state() {
    use super::pane_rows;
    let agent = json!({"agent": "a", "state": "unknown", "source": "observed"});
    let rows = pane_rows(&json!({"rows": [
        {"pane": "p1", "agent": agent, "attention": {"class": "exited", "inferred": false}},
        {"pane": "p2", "agent": agent, "attention": {"class": "stale", "inferred": true}},
        {"pane": "p3", "agent": agent, "attention": {"class": "needs_input", "inferred": true}},
        {"pane": "p4", "attention": {"class": "exited", "inferred": false}},
        {"pane": "p5", "agent": agent},
    ]}));
    assert_eq!(rows[0].agent_status(), Some(Status::Exited));
    assert_eq!(rows[1].agent_status(), Some(Status::Stale));
    // A guess at a question gets no status chip (it could pull attention wrongly) but is said
    // in words in the tooltip and the spoken label.
    assert_eq!(rows[2].agent_status(), None);
    assert!(rows[2].inference_note().unwrap().contains("guessed"));
    // A plain shell has no agent status; an older Core without `attention` changes nothing.
    assert_eq!(rows[3].agent_status(), None);
    assert_eq!(rows[4].agent_status(), None);
    assert!(rows[4].inference_note().is_none());
    // Each word differs from the others, so the state never rests on colour.
    let words: std::collections::HashSet<_> = [
        Status::Exited,
        Status::Stale,
        Status::Failed,
        Status::Completed,
        Status::Working,
    ]
    .iter()
    .map(|s| s.label())
    .collect();
    assert_eq!(words.len(), 5);
}

#[test]
fn an_agent_whose_process_exited_zero_is_exited_not_succeeded() {
    use super::pane_rows;
    let agent = json!({"agent": "a", "state": "done", "source": "observed"});
    let rows = pane_rows(&json!({"rows": [
        {"pane": "p1", "agent": agent, "process_status": "succeeded",
            "process_status_source": "session_exit",
            "attention": {"class": "exited", "inferred": false}},
        {"pane": "p2", "agent": agent, "process_status": "failed",
            "process_status_source": "session_exit",
            "attention": {"class": "failed", "inferred": false}},
    ]}));
    assert_eq!(rows[0].agent_status(), Some(Status::Exited));
    assert_eq!(rows[1].agent_status(), Some(Status::Failed));
}

#[test]
fn a_plain_pane_says_failed_or_exited_in_words_only_for_a_stated_outcome() {
    use super::pane_rows;
    let shell = |class: &str, source: &str, extra: serde_json::Value| {
        let mut a = json!({"class": class, "inferred": false, "code": 2,
            "key": "pane:s1:failed:mark:1", "hidden": null});
        if let Some(o) = extra.as_object() {
            for (k, v) in o {
                a[k] = v.clone();
            }
        }
        json!({"pane": "p", "process_status": class, "process_status_source": source,
            "attention": a})
    };
    let rows = pane_rows(&json!({"rows": [
        shell("failed", "shell_integration", json!({})),
        shell("failed", "session_exit", json!({"code": null})),
        shell("exited", "session_exit", json!({"code": 0})),
        shell("running", "shell_integration", json!({})),
        shell("idle", "shell_integration", json!({})),
        shell("failed", "shell_integration", json!({"hidden": {"until_ms": null}})),
        shell("failed", "screen_observation", json!({})),
    ]}));
    let said: Vec<Option<String>> = rows
        .iter()
        .map(|r| r.header_status().map(|(_, words)| words))
        .collect();
    assert_eq!(
        said,
        [
            Some("Failed (exit 2)".to_owned()),
            Some("Failed".to_owned()),
            Some("Exited".to_owned()),
            None,
            None,
            None,
            None,
        ],
        "running and idle plain panes, cleared outcomes and guesses get no words"
    );
    assert_eq!(rows[0].header_status().unwrap().0, Status::Failed);
    // The spoken label and tooltip say the same words, with how Core knows.
    assert_eq!(
        rows[0].process_description(false, true).as_deref(),
        Some("Failed (exit 2) (shell integration)")
    );
    assert_eq!(
        rows[2].process_description(false, true).as_deref(),
        Some("Exited (session exit)")
    );
    assert_eq!(rows[0].process_description(false, false), None);
    assert_eq!(rows[3].process_description(false, true), None);
}

#[test]
fn a_typed_ssh_row_is_named_and_a_protected_destination_shows_as_protected() {
    use super::pane_rows;
    let prod = json!({"name": "prod", "display": "prod", "color": "#c0392f", "protected": true});
    let typed = |label: Value, env: &Value| {
        json!({"connection": "remote",
        "connection_basis": "program_name",
        "typed": {"destination": "10.0.0.4", "saved_label": label, "environment": env}})
    };
    let rows = pane_rows(&json!({"rows": [
        {"pane": "p1", "identity": typed(json!("prod-db"), &prod)},
        {"pane": "p2", "identity": typed(Value::Null, &Value::Null)},
        {"pane": "p3", "identity": typed(Value::Null, &prod),
            "environment": {"name": "prod", "protected": true}},
        {"pane": "p4", "identity": typed(Value::Null, &prod),
            "environment": {"name": "staging", "protected": false}},
    ]}));
    assert_eq!(rows[0].identity.typed.as_deref(), Some("prod-db"));
    let tag = rows[0].environment.as_ref().unwrap();
    assert_eq!((tag.name.as_str(), tag.protected), ("prod", true));
    assert_eq!(rows[1].identity.typed.as_deref(), Some("10.0.0.4"));
    assert!(rows[1].environment.is_none());
    assert!(rows[1].identity.note().unwrap().contains("ssh command"));
    // The pane's own label wins, unless only the typed destination is protected.
    assert!(rows[2].environment.as_ref().unwrap().protected);
    assert_eq!(rows[3].environment.as_ref().unwrap().name, "prod");
}
