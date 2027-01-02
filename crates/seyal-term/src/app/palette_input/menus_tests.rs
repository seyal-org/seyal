//! P20 I6.1: Cmd-K and right-click show the same items for every kind of row: Core's list for the
//! kind plus the window's (`panel_ctl/row_menu.rs`), which is also the whole right-click menu.
use super::*;
use crate::app::accessibility::NavigationTarget;
use crate::app::ui_tests::app_with_real_tabs;

/// What ⌘K lists for a row: Core's list and the window's items, as the palette builds it.
fn cmd_k_titles(app: &App, kind: &str, id: &str) -> Vec<String> {
    let reply = app.call("actions.search", json!({"row": kind, "limit": 40}));
    let mut menu = row_actions::Menu::from_reply(
        row_actions::Subject {
            kind: kind.into(),
            id: id.into(),
            label: id.into(),
        },
        &reply,
    );
    app.add_window_items(&mut menu);
    let mut titles: Vec<String> = menu.items.into_iter().map(|i| i.title).collect();
    titles.sort();
    titles
}

fn right_click_titles(app: &mut App, target: NavigationTarget) -> Vec<String> {
    app.show_sidebar_menu(target, [10.0, 10.0]);
    let menu = app.panels.workspace_menu.as_ref().expect("a menu");
    let mut titles: Vec<String> = menu.actions.iter().map(|a| a.label().to_owned()).collect();
    titles.sort();
    titles
}

#[test]
fn p20_cmd_k_and_right_click_offer_the_same_items_for_every_kind_of_row() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    let pane = app.focused.clone();
    let workspace = app.workspace.clone();
    let cases = [
        (
            "tab",
            tabs[0].clone(),
            NavigationTarget::Tab(tabs[0].clone()),
        ),
        ("pane", pane.clone(), NavigationTarget::Pane(pane)),
        (
            "workspace",
            workspace.clone(),
            NavigationTarget::Workspace(workspace),
        ),
        (
            "agent",
            "x".into(),
            NavigationTarget::Agent("agent:x".into()),
        ),
    ];
    for (kind, id, target) in cases {
        let core = cmd_k_titles(&app, kind, &id);
        let window = right_click_titles(&mut app, target);
        assert!(!core.is_empty(), "{kind}");
        assert_eq!(core, window, "{kind}: ⌘K and right-click differ");
    }
}

#[test]
fn p20_the_window_items_of_cmd_k_do_what_right_click_does() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    let workspace = app.workspace.clone();
    let reply = app.call("actions.search", json!({"row": "workspace", "limit": 40}));
    let mut menu = row_actions::Menu::from_reply(
        row_actions::Subject {
            kind: "workspace".into(),
            id: workspace.clone(),
            label: "w".into(),
        },
        &reply,
    );
    app.add_window_items(&mut menu);
    let at = menu
        .items
        .iter()
        .position(|i| i.title == "Color Teal")
        .expect("a colour item");
    app.run_row_item(&menu, at);
    let layout = app.call("layout.get", json!({}));
    let color = layout["model"]["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == workspace.as_str())
        .map(|w| w["color"].clone());
    assert!(color.as_ref().is_some_and(|c| c.is_string()), "{color:?}");
}

#[test]
fn p20_a_run_menu_lists_show_run_and_go_to_pane_only_when_there_is_a_pane() {
    let titles = |place| -> Vec<String> {
        crate::app::panel_ctl::row_menu::run_menu("r1", "a run", place)
            .items
            .into_iter()
            .map(|i| i.title)
            .collect()
    };
    assert_eq!(titles(true), ["Show Run", "Export Run", "Go to Pane"]);
    assert_eq!(titles(false), ["Show Run", "Export Run"]);
}

#[test]
fn p20_a_saved_layout_opens_in_a_new_tab_from_its_menu_with_one_two_or_three_panes() {
    for panes in [1usize, 2, 3] {
        let (mut app, _) = app_with_real_tabs(1);
        app.snapshot_mode = true;
        for _ in 1..panes {
            let focused = app.focused.clone();
            app.call("pane.split", json!({"pane": focused, "dir": "right"}));
        }
        app.refresh_layout();
        let tab = app.tab.clone();
        app.call(
            "layout.template.save",
            json!({"name": "review", "tab": tab}),
        );
        let reply = app.call("actions.search", json!({"row": "layout", "limit": 20}));
        let mut menu = row_actions::Menu::from_reply(
            row_actions::Subject {
                kind: "layout".into(),
                id: "review".into(),
                label: "review".into(),
            },
            &reply,
        );
        crate::app::panel_ctl::row_menu::add_layout_items(&mut menu);
        let titles: Vec<&str> = menu.items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Open in a New Tab", "Replace This Tab", "Delete Layout"]
        );
        let count = |app: &App| {
            app.call("tab.list", json!({}))
                .as_array()
                .map_or(0, Vec::len)
        };
        let before = count(&app);
        app.run_row_item(&menu, 0);
        assert_eq!(
            count(&app),
            before + 1,
            "{panes} panes: one tab more, none left over"
        );
        fn leaves(node: &Value) -> usize {
            if node["pane"].is_string() {
                1
            } else {
                leaves(&node["a"]) + leaves(&node["b"])
            }
        }
        let layout = app.call("layout.get", json!({}));
        let workspace = app.workspace.clone();
        let panes_in_newest = layout["model"]["workspaces"]
            .as_array()
            .and_then(|all| all.iter().find(|w| w["id"] == workspace.as_str()))
            .and_then(|w| w["tabs"].as_array())
            .and_then(|tabs| tabs.last())
            .map(|tab| leaves(&tab["root"]));
        assert_eq!(panes_in_newest, Some(panes), "the whole layout opened");
    }
}
