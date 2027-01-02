use super::*;
use accesskit::Toggled;

fn accessible_test_pane(screen: Screen) -> AccessiblePane {
    AccessiblePane {
        id: "pane-1".into(),
        screen: Arc::new(screen),
        header: [10.0, 20.0, 350.0, 42.0],
        pop_out: None,
        zoomed: false,
        title: "Shell".into(),
        tab: "Terminal".into(),
        process_description: None,
        pager: None,
        place_menu: false,
    }
}

#[test]
fn accessibility_tree_has_window_pane_controls_and_visible_rows() {
    let screen = Screen {
        cols: 4,
        rows: vec![vec![Cell {
            text: "test".into(),
            ..Default::default()
        }]],
        ..Default::default()
    };
    let mut ids = AccessibilityIds::default();
    let update = accessibility_tree(
        &mut ids,
        &[accessible_test_pane(screen)],
        "pane-1",
        2.0,
        AccessibleOverlay::None,
        "",
        AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    assert_eq!(update.nodes[0].1.role(), Role::Window);
    assert_eq!(update.nodes[1].1.role(), Role::Pane);
    for (i, control) in PaneControl::ALL.into_iter().enumerate() {
        let (id, button) = &update.nodes[2 + i];
        assert_eq!(button.role(), Role::Button);
        assert_eq!(button.label(), Some(control.label(false)));
        assert!(button.supports_action(Action::Click));
        let bounds = button.bounds().unwrap();
        assert_eq!((bounds.width(), bounds.height()), (48.0, 48.0));
        assert_eq!(ids.pane_control(*id), Some(("pane-1", control)));
    }
    assert_eq!(update.nodes[6].1.role(), Role::TextRun);
    let taller = Screen {
        cols: 4,
        rows: vec![vec![Cell::default(); 4]; 80],
        ..Default::default()
    };
    let next = accessibility_tree(
        &mut ids,
        &[accessible_test_pane(taller)],
        "pane-1",
        2.0,
        AccessibleOverlay::None,
        "",
        AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    assert_eq!(next.nodes[1].0, update.nodes[1].0);
    assert_eq!(next.nodes.last().unwrap().0, update.nodes.last().unwrap().0);
    assert!(
        next.nodes[..next.nodes.len() - 1]
            .iter()
            .all(|node| node.0 != NodeId::from(1u64))
    );
}

#[test]
fn announcements_skip_trailing_blank_terminal_rows() {
    let screen = Screen {
        cols: 5,
        rows: vec![
            vec![Cell {
                text: "hello".into(),
                ..Default::default()
            }],
            vec![Cell::default()],
        ],
        ..Default::default()
    };
    assert_eq!(latest_nonempty_line(&screen).as_deref(), Some("hello"));
}

#[test]
fn pending_announcement_has_a_deadline_wake() {
    let last = Instant::now();
    assert_eq!(
        announcement_flush_deadline(last, true),
        Some(last + Duration::from_millis(500))
    );
    assert_eq!(announcement_flush_deadline(last, false), None);
}

#[test]
fn throttled_output_is_queued_until_deadline_then_published() {
    let last = Instant::now();
    let delayed = last + Duration::from_millis(100);
    let (current, pending, timestamp) =
        throttle_announcement("old", None, last, "new".into(), delayed);
    assert_eq!(current, "old");
    assert_eq!(pending.as_deref(), Some("new"));
    assert_eq!(timestamp, last);

    let ready = last + Duration::from_millis(500);
    let (current, pending, timestamp) =
        throttle_announcement(&current, pending, timestamp, "new".into(), ready);
    assert_eq!(current, "new");
    assert!(pending.is_none());
    assert_eq!(timestamp, ready);
}

#[test]
fn cursor_index_is_bounded_by_trimmed_text_and_skips_wide_spacer_cells() {
    let row = vec![
        Cell {
            text: "界".into(),
            ..Default::default()
        },
        Cell::default(),
        Cell {
            text: " ".into(),
            ..Default::default()
        },
        Cell {
            text: " ".into(),
            ..Default::default()
        },
    ];
    let visible = "界";
    assert_eq!(text_index_at_cell(&row, 4).min(visible.chars().count()), 1);
}

fn screen_with(text: &str) -> Screen {
    Screen {
        cols: 8,
        rows: vec![vec![Cell {
            text: text.into(),
            ..Default::default()
        }]],
        ..Default::default()
    }
}

#[test]
fn tabs_are_a_tab_list_with_selection_and_the_pane_states_its_place_focus_zoom_and_agent() {
    let mut pane = accessible_test_pane(screen_with("x"));
    pane.zoomed = true;
    pane.title = "build".into();
    pane.tab = "work".into();
    pane.process_description = Some("Process claude · Awaiting input (agent report)".into());
    let tabs = [
        AccessibleTab {
            key: "t1".into(),
            label: "work".into(),
            selected: true,
            status: Some("Needs you".into()),
        },
        AccessibleTab {
            key: "t2".into(),
            label: "notes".into(),
            selected: false,
            status: None,
        },
    ];
    let mut ids = AccessibilityIds::default();
    let update = accessibility_tree(
        &mut ids,
        &[pane],
        "pane-1",
        1.0,
        AccessibleOverlay::None,
        "",
        AccessibleLists {
            panels: &[],
            tabs: &tabs,
        },
    );
    let root = &update.nodes[0].1;
    let list_id = root.children()[0];
    let list = &update
        .nodes
        .iter()
        .find(|(id, _)| *id == list_id)
        .unwrap()
        .1;
    assert_eq!((list.role(), list.label()), (Role::TabList, Some("Tabs")));
    let found: Vec<_> = list
        .children()
        .iter()
        .map(|id| &update.nodes.iter().find(|(n, _)| n == id).unwrap().1)
        .map(|n| {
            (
                n.role(),
                n.label().unwrap(),
                n.is_selected(),
                n.description(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (Role::Tab, "work", Some(true), Some("Needs you")),
            (Role::Tab, "notes", Some(false), None)
        ]
    );
    assert!(list.children().iter().all(|id| {
        let n = &update.nodes.iter().find(|(x, _)| x == id).unwrap().1;
        n.supports_action(Action::Click) && ids.tab_of_node(*id).is_some()
    }));
    let pane = &update.nodes[1].1;
    assert_eq!(pane.role(), Role::Pane);
    assert_eq!(
        pane.description(),
        Some(
            "Title build. In tab work. Focused. Zoomed. Process claude · Awaiting input (agent report)"
        )
    );
    assert_eq!(update.focus, update.nodes[1].0);
}

#[test]
fn text_from_programs_reaches_the_reader_with_no_raw_bidi_zero_width_or_control_characters() {
    let hostile = "a\u{202e}b\u{200b}c\u{1b}d\u{2066}e\u{feff}f";
    let mut pane = accessible_test_pane(screen_with(hostile));
    pane.title = hostile.into();
    pane.tab = hostile.into();
    pane.process_description = Some(hostile.into());
    let tab = AccessibleTab {
        key: "t1".into(),
        label: hostile.into(),
        selected: true,
        status: None,
    };
    let panel = panels::AccessiblePanel {
        id: 900,
        label: hostile.into(),
        rows: vec![(901, hostile.into(), false)],
    };
    let mut ids = AccessibilityIds::default();
    let update = accessibility_tree(
        &mut ids,
        &[pane],
        "pane-1",
        1.0,
        AccessibleOverlay::Attention {
            approval_text: hostile,
            controls: &[],
            focus: super::request_layout::Target::Deny,
            question: false,
            focused: false,
        },
        hostile,
        AccessibleLists {
            panels: &[panel],
            tabs: &[tab],
        },
    );
    // A confirm card about a pane a program titled.
    let layout = json!({"model": {"panes": [
        {"id": "p1", "session": "s1", "title": "terminal", "title_override": hostile}],
        "workspaces": [{"id": "w1", "name": "W", "tabs": [
        {"id": "t1", "name": "main", "root": {"type": "pane", "pane": "p1"}}]}]}});
    let running = |_: &str| Some(hostile.to_owned());
    let card = confirm::describe(
        "pane.close",
        &json!({"pane": "p1"}),
        &layout,
        &running,
        &|_: &Value| None,
    );
    let confirm_update = accessibility_tree(
        &mut AccessibilityIds::default(),
        &[],
        "",
        1.0,
        AccessibleOverlay::Confirm(&card),
        "",
        AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    let bad = |s: &str| {
        s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{200b}' | '\u{202e}' | '\u{2066}' | '\u{feff}')
        })
    };
    let mut checked = 0;
    for (_, node) in update.nodes.iter().chain(&confirm_update.nodes) {
        for text in [node.label(), node.value(), node.description()]
            .into_iter()
            .flatten()
        {
            assert!(!bad(text), "raw character in {:?}: {text:?}", node.role());
            checked += usize::from(text.contains("<U+202E>"));
        }
    }
    // Pane description, tab, panel label, panel row, status, approval and the text row.
    assert!(checked >= 7, "only {checked} escaped strings found");
    assert_eq!(
        safe_text("plain \u{65e5}\u{672c} text", 64),
        "plain \u{65e5}\u{672c} text"
    );
    assert_eq!(safe_text("abcdef", 3), "abc\u{2026}");
}

#[test]
fn the_cursor_stays_on_its_character_when_an_earlier_one_is_escaped() {
    let mut screen = screen_with("\u{202e}");
    screen.rows[0].push(Cell {
        text: "z".into(),
        ..Default::default()
    });
    screen.cursor = Some(seyal_protocol::screen::Cursor { x: 1, y: 0 });
    let mut ids = AccessibilityIds::default();
    let update = accessibility_tree(
        &mut ids,
        &[accessible_test_pane(screen)],
        "pane-1",
        1.0,
        AccessibleOverlay::None,
        "",
        AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    let run = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::TextRun)
        .unwrap();
    assert_eq!(run.1.value(), Some("<U+202E>z"));
    assert_eq!(run.1.text_selection().unwrap().focus.character_index, 8);
}

#[test]
fn a_tab_keeps_its_node_when_an_earlier_tab_closes_and_a_click_names_the_tab_by_id() {
    let tab = |key: &str| AccessibleTab {
        key: key.into(),
        label: key.into(),
        selected: false,
        status: None,
    };
    let build = |ids: &mut AccessibilityIds, keys: &[&str]| {
        let tabs: Vec<_> = keys.iter().map(|k| tab(k)).collect();
        let update = accessibility_tree(
            ids,
            &[],
            "",
            1.0,
            AccessibleOverlay::None,
            "",
            AccessibleLists {
                panels: &[],
                tabs: &tabs,
            },
        );
        keys.iter()
            .map(|k| {
                update
                    .nodes
                    .iter()
                    .find(|(_, n)| n.role() == Role::Tab && n.label() == Some(*k))
                    .unwrap()
                    .0
            })
            .collect::<Vec<_>>()
    };
    let mut ids = AccessibilityIds::default();
    let before = build(&mut ids, &["a", "b", "c"]);
    let after = build(&mut ids, &["b", "c"]);
    assert_eq!(after, before[1..]);
    // A later tab does not take the closed tab's node; the others do not move.
    let again = build(&mut ids, &["b", "c", "d"]);
    assert_eq!(again[..2], before[1..]);
    assert_eq!(ids.tab_of_node(again[2]), Some("d"));
    assert_eq!(ids.tab_of_node(before[0]), None);
    assert_ne!(again[2], before[0]);
}

#[test]
fn safe_text_returns_plain_text_unchanged_and_bounds_the_work_for_huge_input() {
    assert_eq!(safe_text("plain \u{65e5}", 64), "plain \u{65e5}");
    let huge = "\u{202e}".repeat(1 << 20);
    let out = safe_text(&huge, 10);
    assert_eq!(out.chars().count(), 10 * "<U+202E>".len() + 1);
    assert!(out.capacity() < 1 << 10);
}

#[test]
fn navigation_keeps_stable_nodes_separate_from_the_tab_strip() {
    let mut state = panels::PanelsState::new();
    let mut layout = json!({"model":{"active_workspace":0,"panes":[{"id":"p1"},{"id":"p2"}],"workspaces":[
        {"id":"w1","name":"Build","tabs":[{"id":"t1","name":"Build jobs","root":{"type":"split","a":{"pane":"p1"},"b":{"pane":"p2"}}}]},
        {"id":"w2","name":"Deploy","tabs":[{"id":"t2","name":"Deployment"}]}
    ]}});
    state.navigator = panels::navigator_rows(
        &layout,
        &[],
        panels::TreeDepth::Panes,
        &mut Default::default(),
    );
    let mut ids = AccessibilityIds::default();
    let nav = ids.navigation_panel(&state, Appearance::default());
    assert!(
        !nav.rows
            .iter()
            .any(|(_, text, _)| text.starts_with("Workspace")),
        "workspaces are in the title-bar dropdown, not the sidebar"
    );
    let tab_node = NodeId(
        nav.rows
            .iter()
            .find(|(_, text, _)| text == "Tab Build jobs, expanded, 2 panes")
            .unwrap()
            .0,
    );
    let nav_pane_node = NodeId(
        nav.rows
            .iter()
            .find(|(_, text, _)| text == "Terminal, workspace Build")
            .unwrap()
            .0,
    );
    let tabs = [AccessibleTab {
        key: "t1".into(),
        label: "Build jobs".into(),
        selected: true,
        status: None,
    }];
    let tree = accessibility_tree(
        &mut ids,
        &[],
        "",
        1.0,
        AccessibleOverlay::None,
        "",
        AccessibleLists {
            panels: &[nav],
            tabs: &tabs,
        },
    );
    let unique_ids: HashSet<_> = tree.nodes.iter().map(|(id, _)| *id).collect();
    assert_eq!(unique_ids.len(), tree.nodes.len());
    let strip_tab = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Tab)
        .unwrap()
        .0;
    assert_eq!(ids.tab_of_node(strip_tab), Some("t1"));
    assert_eq!(ids.navigation_target(strip_tab), None);
    assert_eq!(
        ids.navigation_target(nav_pane_node),
        Some(NavigationTarget::Pane("p1".into()))
    );

    // Folding the tab keeps its node and drops the pane's.
    layout["model"]["workspaces"][0]["tabs"][0]["collapsed"] = json!(true);
    state.navigator = panels::navigator_rows(
        &layout,
        &[],
        panels::TreeDepth::Panes,
        &mut Default::default(),
    );
    let nav = ids.navigation_panel(&state, Appearance::default());
    assert!(nav.rows.iter().any(|(id, text, selected)| *id == tab_node.0
        && text == "Tab Build jobs, collapsed, 2 panes"
        && *selected));
    assert_eq!(ids.navigation_target(nav_pane_node), None);

    // The other workspace's tab replaces it when that workspace is shown.
    layout["model"]["active_workspace"] = json!(1);
    state.navigator = panels::navigator_rows(
        &layout,
        &[],
        panels::TreeDepth::Panes,
        &mut Default::default(),
    );
    let nav = ids.navigation_panel(&state, Appearance::default());
    assert!(
        nav.rows
            .iter()
            .any(|(_, text, selected)| text == "Tab Deployment" && *selected)
    );
    assert_eq!(ids.navigation_target(tab_node), None);
}

#[test]
fn a_tab_row_names_its_program_and_status_in_words() {
    let mut state = panels::PanelsState::new();
    let layout = json!({"model":{"active_workspace":0,"panes":[{"id":"p1"}],"workspaces":[
        {"id":"w1","name":"Build","tabs":[{"id":"t1","name":"Jobs","root":{"pane":"p1"},"focus":"p1"}]}
    ]}});
    let rows = panels::pane_rows(&json!({"rows":[{
        "pane":"p1","tab":"t1","workspace":"w1","process":"claude",
        "agent":{"agent":"a","state":"blocked"},
        "process_status":"awaiting_input","process_status_source":"agent_report"}]}));
    state.navigator = panels::navigator_rows(
        &layout,
        &rows,
        panels::TreeDepth::Tabs,
        &mut Default::default(),
    );
    let mut ids = AccessibilityIds::default();
    let nav = ids.navigation_panel(&state, Appearance::default());
    assert!(
        nav.rows
            .iter()
            .any(|(_, text, _)| text == "Tab Jobs, claude, Needs you"),
        "{:?}",
        nav.rows
    );
    // Hidden status hides it from the label too.
    let mut hidden = Appearance::default();
    hidden.show_status = false;
    let nav = ids.navigation_panel(&state, hidden);
    assert!(
        nav.rows
            .iter()
            .any(|(_, text, _)| text == "Tab Jobs, claude")
    );
}

#[test]
fn workspace_group_headers_and_their_tabs_are_named_and_target_core_rows() {
    let mut state = panels::PanelsState::new();
    state.tree_depth = panels::TreeDepth::Workspaces;
    let layout = json!({"model":{"active_workspace":1,"panes":[{"id":"p1"},{"id":"p2"}],"workspaces":[
        {"id":"w1","name":"Build","tabs":[{"id":"t1","name":"Jobs","root":{"pane":"p1"},"focus":"p1"}]},
        {"id":"w2","name":"Deploy","tabs":[{"id":"t2","name":"Release","root":{"pane":"p2"},"focus":"p2"}]}
    ]}});
    let rows = panels::pane_rows(&json!({"rows":[{
        "pane":"p1","tab":"t1","workspace":"w1","process":"claude",
        "agent":{"agent":"a","state":"blocked"},
        "process_status":"awaiting_input","process_status_source":"agent_report"}]}));
    state.workspace_names = [("w1", "Build"), ("w2", "Deploy")]
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .collect();
    state.navigator = panels::navigator_rows(
        &layout,
        &rows,
        panels::TreeDepth::Workspaces,
        &mut Default::default(),
    );
    let mut ids = AccessibilityIds::default();
    let nav = ids.navigation_panel(&state, Appearance::default());
    let texts: Vec<(&str, bool)> = nav
        .rows
        .iter()
        .map(|(_, text, selected)| (text.as_str(), *selected))
        .collect();
    assert_eq!(
        texts,
        [
            ("New tab", false),
            ("Workspace Build, collapsed, 1 tab, 1 need you", false),
            ("Workspace Deploy, expanded, 1 tab", true),
            ("Tab Release, in Deploy", true),
        ]
    );
    let header = NodeId(nav.rows[1].0);
    assert_eq!(
        ids.navigation_target(header),
        Some(NavigationTarget::Workspace("w1".into()))
    );
    assert_eq!(
        ids.navigation_target(NodeId(nav.rows[3].0)),
        Some(NavigationTarget::Tab("t2".into()))
    );
}

fn overlay_nodes(overlay: AccessibleOverlay<'_>) -> Vec<(NodeId, Node)> {
    let mut ids = AccessibilityIds::default();
    accessibility_tree(
        &mut ids,
        &[],
        "",
        1.0,
        overlay,
        "",
        AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    )
    .nodes
}

#[test]
fn a_pick_names_the_command_and_the_thing_chosen_and_reads_each_choice() {
    let rows = vec![
        json!({"name":"dev","title":"dev","badge":"Ready","description":"","available":true,"pick":0}),
        json!({"name":"old","title":"old","description":"","reason":"Not installed","available":false,"pick":1}),
    ];
    let nodes = overlay_nodes(AccessibleOverlay::Palette {
        query: "",
        actions: &rows,
        selected: 0,
        choosing: Some("Open Saved Layout, choosing a saved layout".into()),
    });
    let find = |role: Role| nodes.iter().map(|(_, n)| n).find(|n| n.role() == role);
    assert_eq!(
        find(Role::TextInput).unwrap().label(),
        Some("Open Saved Layout, choosing a saved layout")
    );
    assert!(find(Role::Switch).is_none());
    let option = |label: &str| {
        nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == Role::ListBoxOption && n.label() == Some(label))
            .unwrap()
    };
    assert!(option("dev").description().unwrap().starts_with("Ready"));
    assert!(option("old").is_disabled());
    assert!(
        option("old")
            .description()
            .unwrap()
            .contains("Not installed")
    );
}

#[test]
fn palette_options_say_title_description_shortcut_and_why_one_is_unavailable() {
    let rows = vec![
        json!({"name":"pane.split","title":"Split Pane","description":"Divide the pane.","chips":["\u{2318}","D"],"available":true}),
        json!({"name":"tab.close_others","title":"Close Other Tabs","description":"x","reason":"There is only one tab","available":false}),
    ];
    let nodes = overlay_nodes(AccessibleOverlay::Palette {
        query: "",
        actions: &rows,
        selected: 0,
        choosing: None,
    });
    let option = |label: &str| {
        nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == Role::ListBoxOption && n.label() == Some(label))
            .unwrap_or_else(|| panic!("no option {label}"))
    };
    let split = option("Split Pane");
    assert_eq!(split.is_selected(), Some(true));
    assert!(split.description().unwrap().contains("Divide the pane."));
    assert!(split.description().unwrap().contains("Shortcut"));
    let close = option("Close Other Tabs");
    assert!(close.is_disabled());
    assert!(
        close
            .description()
            .unwrap()
            .contains("There is only one tab")
    );
    assert!(
        nodes.iter().all(|(_, n)| n.role() != Role::Switch),
        "the palette has no advanced switch"
    );
}

#[test]
fn a_form_exposes_a_name_role_and_state_for_every_control() {
    use crate::app::form::{Choice, Control, Field, Form};
    let mut off = Choice::new("b", "Beta");
    off.disabled = true;
    off.badge = Some("Not installed".into());
    let mut fields = vec![
        Field::new("name", "Name", Control::Text),
        Field::new(
            "count",
            "Count",
            Control::Number {
                min: Some(1.0),
                max: Some(9.0),
                integer: true,
            },
        ),
        Field::new("flag", "Follow", Control::Toggle),
        Field::new(
            "where",
            "Where",
            Control::Choice(vec![Choice::new("a", "New tab"), Choice::new("c", "Split")]),
        ),
        Field::new(
            "kind",
            "Agent",
            Control::Pick(vec![Choice::new("a", "Alpha"), off]),
        ),
        Field::new("cwd", "Folder", Control::Folder),
    ];
    fields[0].optional = true;
    fields[1].text = "3".into();
    fields[2].on = true;
    fields[3].index = 1;
    fields[5].error = Some("Folder is required.".into());
    let mut form = Form::new("x.y", "Start Agent", "Start", fields);
    form.focus = 1;
    let nodes = overlay_nodes(AccessibleOverlay::Form(&form));
    let role = |r: Role| nodes.iter().map(|(_, n)| n).filter(move |n| n.role() == r);
    let labelled = |r: Role, label: &str| {
        role(r)
            .find(|n| n.label() == Some(label))
            .unwrap_or_else(|| panic!("no {r:?} {label}"))
    };
    assert_eq!(labelled(Role::Dialog, "Start Agent").children().len(), 8);
    assert!(!labelled(Role::TextInput, "Name").is_required());
    assert_eq!(
        labelled(Role::SpinButton, "Count").numeric_value(),
        Some(3.0)
    );
    assert_eq!(
        labelled(Role::Switch, "Follow").toggled(),
        Some(Toggled::True)
    );
    labelled(Role::RadioGroup, "Where");
    assert_eq!(
        labelled(Role::RadioButton, "Split").toggled(),
        Some(Toggled::True)
    );
    assert_eq!(
        labelled(Role::RadioButton, "New tab").toggled(),
        Some(Toggled::False)
    );
    labelled(Role::ListBox, "Agent");
    let beta = labelled(Role::ListBoxOption, "Beta");
    assert!(beta.is_disabled());
    assert_eq!(beta.description(), Some("Not installed"));
    let folder = labelled(Role::TextInput, "Folder");
    assert_eq!(folder.invalid(), Some(Invalid::True));
    assert_eq!(folder.description(), Some("Folder is required."));
    labelled(Role::Button, "Cancel");
    labelled(Role::Button, "Start");
    form.blocked = Some("No agent is installed.".into());
    let nodes = overlay_nodes(AccessibleOverlay::Form(&form));
    let run = nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.label() == Some("Start"))
        .unwrap();
    assert!(run.is_disabled());
}

#[test]
fn a_repository_field_reads_as_a_folder_box_with_a_list_and_a_result_reads_as_labelled_lines() {
    use crate::app::form::{Choice, Control, Field, Form};
    let mut one = Choice::new("/work/one", "one");
    one.detail = Some("/work/one".into());
    one.badge = Some("This pane".into());
    let mut repo = Field::new(
        "repo",
        "Repository",
        Control::Repository(vec![one, Choice::new("/work/two", "two")]),
    );
    repo.text = "/work/one".into();
    let form = Form::new("worktree.create", "New Worktree", "Create", vec![repo]);
    let nodes = overlay_nodes(AccessibleOverlay::Form(&form));
    let find = |role: Role, label: &str| {
        nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == role && n.label() == Some(label))
            .unwrap_or_else(|| panic!("no {role:?} {label}"))
    };
    assert_eq!(
        find(Role::TextInput, "Repository").value(),
        Some("/work/one")
    );
    let list = find(Role::ListBox, "Known repositories");
    assert_eq!(list.children().len(), 2);
    let first = find(Role::ListBoxOption, "one, /work/one");
    assert_eq!(first.is_selected(), Some(true));
    assert_eq!(first.description(), Some("This pane"));
    // The created result: each line is a label with its value, and the buttons say what they do.
    let mut name = Field::new("name", "Name", Control::Value);
    name.text = "feat".into();
    let mut result = Form::new("worktree.created", "Worktree created", "Open", vec![name]);
    result.cancel = "Done".into();
    result.busy = false;
    let nodes = overlay_nodes(AccessibleOverlay::Form(&result));
    let line = nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.role() == Role::Label && n.label() == Some("Name"))
        .expect("the Name line");
    assert_eq!(line.value(), Some("feat"));
    assert!(nodes.iter().any(|(_, n)| n.label() == Some("Done")));
    assert!(nodes.iter().any(|(_, n)| n.label() == Some("Open")));
}

/// Each id base has its own range, so no two kinds of node can share an id. Add new bases here.
#[test]
fn every_accessibility_id_base_is_distinct_and_leaves_room_for_its_rows() {
    // (name, base, rows it can use)
    let bases: &[(&str, u64, u64)] = &[
        ("tabs", A11Y_TABS, 0x4000),
        ("sidebar menu", A11Y_SIDEBAR_MENU_FIRST, 0x1_0000),
        ("navigation", A11Y_NAVIGATION, 0x100_0000),
        ("card", A11Y_CARD, 4096),
        ("settings", A11Y_SETTINGS_FIRST, 0x20_0000),
        ("popups", A11Y_POPUPS, 32),
        ("inbox", A11Y_INBOX, 4 * 64 + 8),
        ("confirmation body", A11Y_CONFIRM_BODY, 0x1000),
        ("palette form", A11Y_FORM, 0x1_0000),
        ("away card", super::away::A11Y_AWAY, 0x200),
    ];
    for (i, (a, base_a, room_a)) in bases.iter().enumerate() {
        for (b, base_b, room_b) in &bases[i + 1..] {
            assert!(
                base_a + room_a <= *base_b || base_b + room_b <= *base_a,
                "{a} ({base_a:#x}..+{room_a:#x}) overlaps {b} ({base_b:#x}..+{room_b:#x})"
            );
        }
    }
    let mut starts: Vec<u64> = bases.iter().map(|(_, b, _)| *b).collect();
    starts.sort_unstable();
    starts.dedup();
    assert_eq!(starts.len(), bases.len(), "two bases are equal");
}

#[test]
fn radio_and_check_controls_can_be_pressed_and_say_whether_they_are_on() {
    use super::request_layout::{Control, ControlKind, Target};
    let control = |kind, target, checked, enabled| Control {
        target,
        kind,
        label: "x".into(),
        value: None,
        checked,
        enabled,
    };
    let controls = [
        control(ControlKind::Radio, Target::Option(0), true, true),
        control(ControlKind::Check, Target::Option(1), false, true),
        control(ControlKind::Check, Target::Option(2), false, false),
        control(ControlKind::Text, Target::Send, false, true),
    ];
    let update = accessibility_tree(
        &mut AccessibilityIds::default(),
        &[],
        "",
        1.0,
        AccessibleOverlay::Attention {
            approval_text: "pick",
            controls: &controls,
            focus: Target::Option(0),
            question: true,
            focused: true,
        },
        "",
        AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    let node = |role| {
        update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == role)
            .map(|(_, n)| n)
            .collect::<Vec<_>>()
    };
    let radios = node(Role::RadioButton);
    assert!(radios[0].supports_action(Action::Click), "Click selects it");
    assert_eq!(radios[0].toggled(), Some(Toggled::True));
    let checks = node(Role::CheckBox);
    // AccessKit has no separate Toggle action: Click on a check box toggles it.
    assert!(checks[0].supports_action(Action::Click));
    assert_eq!(checks[0].toggled(), Some(Toggled::False));
    assert!(
        !checks[1].supports_action(Action::Click) && checks[1].is_disabled(),
        "a disabled one cannot be pressed"
    );
    assert!(!node(Role::TextInput)[0].supports_action(Action::Click));
}

#[test]
fn approval_buttons_can_be_pressed_and_name_their_keyboard_shortcut() {
    use super::request_layout::{Control, ControlKind, Target};
    let button = |target, label: &str, enabled| Control {
        target,
        kind: ControlKind::Button,
        label: label.into(),
        value: None,
        checked: false,
        enabled,
    };
    let controls = [
        button(Target::Allow, "Allow", true),
        button(Target::Deny, "Deny", true),
        button(Target::NotNow, "Not now", true),
        button(Target::Allow, "Allow once", false),
    ];
    let update = accessibility_tree(
        &mut AccessibilityIds::default(),
        &[],
        "",
        1.0,
        AccessibleOverlay::Attention {
            approval_text: "Allow the agent to run `make`?",
            controls: &controls,
            focus: Target::Deny,
            question: false,
            focused: true,
        },
        "",
        AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    let buttons: Vec<_> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Button)
        .map(|(_, n)| n)
        .collect();
    assert_eq!(buttons.len(), 4);
    let shortcuts: Vec<_> = buttons[..3]
        .iter()
        .map(|n| {
            assert!(n.supports_action(Action::Click), "{:?}", n.label());
            n.keyboard_shortcut().unwrap()
        })
        .collect();
    assert_eq!(shortcuts, ["Y", "N", "Escape"]);
    assert!(buttons[3].is_disabled() && !buttons[3].supports_action(Action::Click));
}

#[test]
fn every_overlay_names_its_controls_and_puts_the_reader_focus_inside_it() {
    use super::request_layout::{Control, ControlKind, Target};
    let layout = json!({"model": {"panes": [
        {"id": "p1", "session": "s1", "title": "terminal"}],
        "workspaces": [{"id": "w1", "name": "W", "tabs": [
        {"id": "t1", "name": "main", "root": {"type": "pane", "pane": "p1"}}]}]}});
    let confirm_card = confirm::describe(
        "pane.close",
        &json!({"pane": "p1"}),
        &layout,
        &|_: &str| None,
        &|_: &Value| None,
    );
    let quit_dialog = quit::describe(quit::Verb::Quit, &json!({}), &layout, &json!({}));
    let actions = [json!({"name": "pane.split", "description": "Split the pane"})];
    let controls = [
        Control {
            target: Target::Allow,
            kind: ControlKind::Button,
            label: "Allow".into(),
            value: None,
            checked: false,
            enabled: true,
        },
        Control {
            target: Target::Deny,
            kind: ControlKind::Button,
            label: "Deny".into(),
            value: None,
            checked: false,
            enabled: true,
        },
    ];
    // A question card with a choice and a check box, so those roles are audited too.
    let question_controls = [
        Control {
            target: Target::Option(0),
            kind: ControlKind::Radio,
            label: "main".into(),
            value: None,
            checked: true,
            enabled: true,
        },
        Control {
            target: Target::Option(1),
            kind: ControlKind::Check,
            label: "Remember this answer".into(),
            value: None,
            checked: false,
            enabled: true,
        },
        Control {
            target: Target::Send,
            kind: ControlKind::Button,
            label: "Send".into(),
            value: None,
            checked: false,
            enabled: true,
        },
    ];
    let make = |name: &str| match name {
        "palette" => AccessibleOverlay::Palette {
            query: "",
            actions: &actions,
            selected: 0,
            choosing: None,
        },
        "approval" => AccessibleOverlay::Attention {
            approval_text: "Allow the agent to run `make`?",
            controls: &controls,
            focus: Target::Deny,
            question: false,
            focused: true,
        },
        "question" => AccessibleOverlay::Attention {
            approval_text: "Which branch should the agent use?",
            controls: &question_controls,
            focus: Target::Option(0),
            question: true,
            focused: true,
        },
        "confirm" => AccessibleOverlay::Confirm(&confirm_card),
        "quit" => AccessibleOverlay::Quit(&quit_dialog),
        _ => AccessibleOverlay::WorkspaceRename {
            labels: ("Rename workspace", "Name"),
            name: "main",
            selected: 0,
            action: "Rename",
            enabled: true,
        },
    };
    // The container each overlay is announced as. The palette is a search field driving a list:
    // only its options sit inside the list, and the search field (which has the focus) is its
    // sibling.
    let expected = [
        ("palette", Role::ListBox),
        ("approval", Role::AlertDialog),
        ("question", Role::Dialog),
        ("confirm", Role::AlertDialog),
        ("quit", Role::AlertDialog),
        ("rename", Role::Dialog),
    ];
    let interactive = |role: Role| {
        matches!(
            role,
            Role::Button
                | Role::TextInput
                | Role::ListBoxOption
                | Role::RadioButton
                | Role::CheckBox
                | Role::Switch
                | Role::Link
        )
    };
    for (name, container_role) in expected {
        let nodes = overlay_nodes(make(name));
        let ids: std::collections::HashSet<_> = nodes.iter().map(|(id, _)| *id).collect();
        assert!(
            nodes.iter().any(|(_, n)| interactive(n.role())),
            "{name}: nothing to operate"
        );
        for (id, node) in &nodes {
            if interactive(node.role()) {
                assert!(
                    node.label()
                        .or_else(|| node.value())
                        .is_some_and(|t| !t.trim().is_empty()),
                    "{name}: {:?} {id:?} has no text name",
                    node.role()
                );
            }
        }
        // Exactly one container of the expected role, and everything to operate is inside it.
        let containers: Vec<_> = nodes
            .iter()
            .filter(|(_, n)| {
                matches!(
                    n.role(),
                    Role::Dialog | Role::AlertDialog | Role::ListBox | Role::ComboBox
                )
            })
            .collect();
        assert_eq!(
            containers.iter().map(|(_, n)| n.role()).collect::<Vec<_>>(),
            [container_role],
            "{name}: container role"
        );
        let by_id: std::collections::HashMap<_, _> = nodes.iter().map(|(id, n)| (*id, n)).collect();
        let mut inside = std::collections::HashSet::new();
        let mut stack = vec![containers[0].0];
        while let Some(id) = stack.pop() {
            let node = by_id
                .get(&id)
                .unwrap_or_else(|| panic!("{name}: child {id:?} is not a node"));
            for child in node.children() {
                assert!(inside.insert(*child), "{name}: {child:?} listed twice");
                stack.push(*child);
            }
        }
        let outside_by_design =
            |role: Role| name == "palette" && matches!(role, Role::TextInput | Role::Switch);
        for (id, node) in &nodes {
            if interactive(node.role()) && !outside_by_design(node.role()) {
                assert!(
                    inside.contains(id),
                    "{name}: {:?} {id:?} is outside the {container_role:?}",
                    node.role()
                );
            }
        }
        if name == "question" {
            let roles: Vec<_> = nodes
                .iter()
                .filter(|(id, _)| inside.contains(id))
                .map(|(_, n)| n.role())
                .collect();
            assert!(
                roles.contains(&Role::RadioButton) && roles.contains(&Role::CheckBox),
                "question: {roles:?}"
            );
        }
        let update = accessibility_tree(
            &mut AccessibilityIds::default(),
            &[],
            "",
            1.0,
            make(name),
            "",
            AccessibleLists {
                panels: &[],
                tabs: &[],
            },
        );
        assert!(
            update.focus != NodeId::from(0u64) && ids.contains(&update.focus),
            "{name}: focus {:?} is not a node of the overlay",
            update.focus
        );
        let focus_role = by_id[&update.focus].role();
        assert!(
            inside.contains(&update.focus) || outside_by_design(focus_role),
            "{name}: focus {:?} ({focus_role:?}) is outside the {container_role:?}",
            update.focus
        );
    }
}

#[test]
fn a_long_picker_exposes_every_option_and_the_selected_one() {
    use crate::app::form::{Choice, Control, Field, Form};
    let rows = (0..30)
        .map(|i| Choice::new(format!("w{i:02}"), format!("worktree-{i:02}")))
        .collect();
    let mut field = Field::new("name", "Name", Control::Pick(rows));
    field.index = 23;
    let form = Form::new("worktree.remove", "Remove Worktree", "Run", vec![field]);
    let nodes = overlay_nodes(AccessibleOverlay::Form(&form));
    let options: Vec<_> = nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.role() == Role::ListBoxOption)
        .collect();
    assert_eq!(
        options.len(),
        30,
        "rows outside the drawn window are exposed too"
    );
    let selected: Vec<_> = options
        .iter()
        .filter(|n| n.is_selected() == Some(true))
        .map(|n| n.label())
        .collect();
    assert_eq!(selected, [Some("worktree-23")]);
}

#[test]
fn the_agents_heading_and_the_fold_row_are_in_the_accessibility_tree() {
    let row = |name: &str, parent: Option<&str>, state: &str| {
        json!({"agent":name,"parent":parent,"state_id":state,"state_word":state,
               "session":format!("s-{name}"),"pane":format!("p-{name}")})
    };
    let mut agents = vec![row("lead", None, "working")];
    agents.extend((1..=5).map(|i| row(&format!("d{i}"), Some("lead"), "completed")));
    agents.push(row("asks", Some("lead"), "awaiting_input"));
    agents.push(row("broke", Some("lead"), "failed"));
    let mut state = panels::PanelsState::new();
    state.activity = panels::parse_activity(&json!({"activity":{"agents":agents}}));
    state.fold_finished_requests();
    let nav = AccessibilityIds::default().navigation_panel(&state, Appearance::default());
    let texts: Vec<&str> = nav.rows.iter().map(|(_, t, _)| t.as_str()).collect();
    assert!(
        texts.contains(&"8 agents, 1 need you, 1 failed"),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.starts_with("5 agents done")),
        "{texts:?}"
    );
    // Activating the fold row opens it, and the folded agents are rows of the tree then.
    let mut ids = AccessibilityIds::default();
    let _ = ids.navigation_panel(&state, Appearance::default());
    let fold = state
        .activity_items()
        .into_iter()
        .find(|(key, _)| key.starts_with("agent-done:"))
        .expect("a fold row");
    assert!(state.open_folded_request(fold.1));
    let nav = ids.navigation_panel(&state, Appearance::default());
    assert_eq!(
        nav.rows
            .iter()
            .filter(|(_, t, _)| t.starts_with("Agent "))
            .count(),
        8
    );
}

#[test]
fn the_sidebar_accessibility_tree_has_no_activity_link() {
    let state = panels::PanelsState::new();
    let nav = AccessibilityIds::default().navigation_panel(&state, Appearance::default());
    assert!(nav.rows.iter().all(|(_, text, _)| text != "View activity"));
}

fn heard(form: &crate::app::form::Form) -> String {
    let nodes = overlay_nodes(AccessibleOverlay::Form(form));
    let said = nodes.iter().flat_map(|(_, n)| [n.label(), n.description()]);
    said.flatten().collect::<Vec<_>>().join("\n")
}

#[test]
fn the_line_under_a_forwards_sentence_is_spoken() {
    use crate::app::cx::forward_form;
    let new = forward_form::new_form("h1", "orders-db");
    let said = heard(&new);
    assert!(
        said.contains(&forward_form::help("local", "orders-db")),
        "{said}"
    );
    let rules = serde_json::json!([{"rule_id": "r1", "kind": "local", "listen_port": 8080,
        "target_host": "127.0.0.1", "target_port": 80, "expose": true, "state": "closed"}]);
    let rows = crate::app::connections_forwards::parse_rows(&rules, &serde_json::json!([]));
    let edit = forward_form::edit("h1", "orders-db", &rows[0]).unwrap();
    let said = heard(&edit);
    assert!(said.contains("Saved for all interfaces"), "{said}");
}

#[test]
fn what_a_form_draws_beside_its_fields_is_spoken() {
    use crate::app::form::{Choice, Control, Field, Form};
    let mut choice = Choice::new("tab", "New tab");
    choice.detail = Some("Opens beside your other tabs.".into());
    let fields = vec![
        Field::new("where", "Where", Control::Choice(vec![choice])),
        Field::new("key", "Key", Control::Pick(Vec::new())),
    ];
    let mut form = Form::new("x.y", "Forward", "Open", fields);
    form.description = Some("The port closes with the pane.".into());
    let said = heard(&form);
    for drawn in [
        "The port closes with the pane.",
        "Opens beside your other tabs.",
        "Nothing to choose from.",
    ] {
        assert!(said.contains(drawn), "{drawn}: {said}");
    }
}

#[test]
fn the_agent_pager_arrows_are_labelled_buttons_that_map_back_to_their_pane() {
    let mut pane = accessible_test_pane(Screen::default());
    pane.pager = Some([[200.0, 24.0, 18.0, 18.0], [260.0, 24.0, 18.0, 18.0]]);
    let mut ids = AccessibilityIds::default();
    let update = accessibility_tree(
        &mut ids,
        &[pane],
        "pane-1",
        2.0,
        AccessibleOverlay::None,
        "",
        AccessibleLists {
            panels: &[],
            tabs: &[],
        },
    );
    let arrows: Vec<_> = update
        .nodes
        .iter()
        .filter(|(id, _)| ids.pager_control(*id).is_some())
        .collect();
    assert_eq!(arrows.len(), 2);
    for (id, button) in arrows {
        assert_eq!(button.role(), Role::Button);
        assert!(button.supports_action(Action::Click));
        let (pane, forward) = ids.pager_control(*id).unwrap();
        assert_eq!(pane, "pane-1");
        let label = button.label().unwrap();
        assert_eq!(
            label,
            if forward {
                "Show next agent"
            } else {
                "Show previous agent"
            }
        );
    }
}

#[test]
fn a_panes_place_is_a_button_a_screen_reader_can_press_to_open_its_menu() {
    let mut ids = AccessibilityIds::default();
    let mut pane = accessible_test_pane(Screen::default());
    let build = |ids: &mut AccessibilityIds, pane: AccessiblePane| {
        accessibility_tree(
            ids,
            &[pane],
            "pane-1",
            2.0,
            AccessibleOverlay::None,
            "",
            AccessibleLists {
                panels: &[],
                tabs: &[],
            },
        )
    };
    let none = build(&mut ids, accessible_test_pane(Screen::default()));
    assert!(
        none.nodes
            .iter()
            .all(|(id, _)| ids.pane_place(*id).is_none()),
        "a pane without a place menu has no such button"
    );
    pane.place_menu = true;
    let tree = build(&mut ids, pane);
    let (id, button) = tree
        .nodes
        .iter()
        .find(|(id, _)| ids.pane_place(*id).is_some())
        .expect("the place button");
    assert_eq!(ids.pane_place(*id), Some("pane-1"));
    assert_eq!(button.role(), Role::Button);
    assert_eq!(button.label(), Some("Change cluster or namespace"));
    assert!(button.supports_action(Action::Click));
    // It is not taken for one of the header's controls, and is a child of its pane.
    assert_eq!(ids.pane_control(*id), None);
    assert!(tree.nodes[1].1.children().contains(id));
}
