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
    let panels = accessible_panels(&state, true);
    assert_eq!(panels[0].rows[0].1, "Modified a.rs");
    assert!(accessible_panels(&state, false).is_empty());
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
            right_hit(&l, [l.tabs[1].0[0] + 2.0, l.tabs[1].0[1] + 2.0]),
            Some(RightHit::Tab(RightMode::Files))
        );
        assert_eq!(
            right_hit(&l, [l.close[0] + 2.0, l.close[1] + 2.0]),
            Some(RightHit::Close)
        );
        assert_eq!(
            right_hit(&l, [l.list[0] + 2.0, l.list[1] + LIST_ROW * 1.5]),
            Some(if mode == RightMode::Activity {
                RightHit::Activity
            } else {
                RightHit::Row(1)
            })
        );
    }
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
        for want in [
            "M",
            "A",
            "pane_header.rs",
            "src/app",
            "@@ -1,2 +1,2 @@",
            "-old",
            "+new",
        ] {
            assert!(has(&texts, want), "{want} missing from {texts:?}");
        }
        assert!(
            has(&texts, "\u{23ce} open in pane"),
            "the open hint is a key cap"
        );
        for banned in ["diff --git", "index ", "---", "+++"] {
            assert!(
                !texts.iter().any(|t| t.starts_with(banned)),
                "{banned} shown in {texts:?}"
            );
        }
    }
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
fn activity_lists_the_agents_of_the_old_column_grouped_by_state() {
    let agents = json!([
        {"agent":"a-blocked","state":"blocked","source":"observed","state_secs":125,"pane":"p1"},
        {"agent":"a-work","state":"working","source":"claimed","reported_message":"compiling","age_secs":7200},
        {"agent":"a-done","state":"done","source":"other","message":"all green","host":"box1","age_secs":200000},
        {"agent":"a-idle","state":"idle"}
    ]);
    let rows = act_agents(&agents);
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        ["a-blocked", "a-work", "a-done"],
        "blocked, working, done; idle is not listed"
    );
    assert_eq!(rows[0].sub, "Waiting for input");
    assert_eq!(rows[1].sub, "compiling");
    assert_eq!(rows[2].sub, "box1 · Done · all green");
    assert_eq!(rows[2].age.as_deref(), Some("2d"));
    assert_eq!(rows[0].place.as_ref().map(|p| p.pane.as_str()), Some("p1"));
    // A claim marked stale does not supply its message.
    let stale = json!([{"agent":"s","state":"working","source":"claimed",
        "reported_message":"old news","report":{"stale":true}}]);
    assert_eq!(act_agents(&stale)[0].sub, "Working");
    for (secs, want) in [
        (0, "now"),
        (59, "now"),
        (60, "1m"),
        (3599, "59m"),
        (3600, "1h"),
        (86399, "23h"),
        (86400, "1d"),
    ] {
        assert_eq!(super::right::activity_age(secs), want);
    }
}

#[test]
fn activity_draws_agent_and_background_rows_under_captions() {
    let rect = [700.0, 52.0, 308.0, 560.0];
    let mut state = PanelsState::new();
    state.mode = RightMode::Activity;
    state.act_agents = act_agents(&json!([
        {"agent":"release","state":"blocked","wait":{"kind":"approval"}},
        {"agent":"docs","state":"done","message":"review ready","age_secs":180}
    ]));
    state.activity = parse_activity(&json!({"activity":{"agents":[],"background":[
        {"label":"cargo test","agent":"dev","secs":540}]}}));
    for dark in [false, true] {
        let mut scene = UiScene::default();
        draw_right(&mut scene, rect, &state, [0.0, 0.0], colors(dark));
        let texts = texts_of(&scene);
        for want in [
            "Agents",
            "Background",
            "release",
            "Approval",
            "docs",
            "3m",
            "Done · review ready",
            "cargo test",
            "Running",
            "dev · 9m ago",
        ] {
            assert!(has(&texts, want), "{want} missing from {texts:?}");
        }
    }
    assert_eq!(state.list_len(), 3);
}

#[test]
fn the_activity_list_scrolls_in_whole_items_and_keeps_the_selection_in_view() {
    let items = act_items_for(20, 5);
    assert!(matches!(items[0], right::ActItem::Caption("Agents")));
    let height = 200.0;
    let window = right::act_window(&items, 0, height);
    assert!(window.len() < items.len());
    let (_, y, last) = *window.last().unwrap();
    assert!(
        y + if matches!(last, right::ActItem::Row(_)) {
            ACT_ROW
        } else {
            24.0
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

fn act_items_for(agents: usize, background: usize) -> Vec<right::ActItem> {
    right::act_items(agents, background)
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
        })
        .collect();
    state
}

fn drawn_sidebar(state: &PanelsState, rect: Rect, pointer: Point) -> UiScene {
    let colors = super::super::appearance::Appearance::default().colors(false, false);
    let mut scene = UiScene::default();
    draw_sidebar_with(
        &mut scene,
        rect,
        state,
        pointer,
        colors,
        &super::super::appearance::Appearance::default(),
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
    let mut state = busy(3, 2);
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
        tile: None,
    };
    assert_eq!(
        draw::tab_subtitle(&tab, &appearance).as_deref(),
        Some("~/code/a/very/deep/path/seyal \u{b7} cargo")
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
    // The path ends in an ellipsis, never starts in one, and stops short of the chip.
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
            .find(|s| (s.rect[2] - 22.0).abs() < 0.01 && (s.rect[3] - 22.0).abs() < 0.01)
            .expect("a 22 pt tile");
        assert_eq!(
            tile.rect[0], 10.0,
            "tiles start at 10 whatever the pane count"
        );
    }
}

#[test]
fn a_tab_shows_its_state_as_a_chip_or_a_tile_dot_never_both() {
    // Shapes on the tile (the leading 34 pt): a state dot adds some.
    let on_tile = |scene: &UiScene| scene.shapes().iter().filter(|s| s.rect[0] < 34.0).count();
    let words = |scene: &UiScene| scene.texts().iter().filter(|t| t.text == "Working").count();
    let wide = drawn_tab(&plain_tab(1, Some(Status::Working)), 256.0);
    let wide_plain = drawn_tab(&plain_tab(1, None), 256.0);
    let narrow = drawn_tab(&plain_tab(1, Some(Status::Working)), 112.0);
    let narrow_plain = drawn_tab(&plain_tab(1, None), 112.0);
    assert_eq!(words(&wide), 1, "a wide row shows the chip");
    assert_eq!(
        on_tile(&wide),
        on_tile(&wide_plain),
        "and the tile has no dot"
    );
    assert_eq!(words(&narrow), 0, "a narrow row has no chip");
    assert!(
        on_tile(&narrow) > on_tile(&narrow_plain),
        "so the tile carries the dot"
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
    use super::super::agent_ui::Dot;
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
        text.contains("~/work \u{b7} uv"),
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
    let appearance = super::super::appearance::Appearance::default();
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
    assert_eq!(state.agents_count(), 2);
    assert_eq!(
        state
            .item_description(crate::app::panels::agents::Item::Process(0))
            .as_deref(),
        Some("Process sleep, 7s ago")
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
