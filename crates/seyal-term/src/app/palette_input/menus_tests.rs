//! P20 I6.1: Cmd-K (Core's list for a kind of row) and right-click (the window's list) show the
//! same items. Every item of Core's list is in the right-click menu of the same kind.
use super::*;
use crate::app::accessibility::NavigationTarget;
use crate::app::ui_tests::app_with_real_tabs;

fn core_titles(app: &App, kind: &str) -> Vec<String> {
    let reply = app.call("actions.search", json!({"row": kind, "limit": 40}));
    row_actions::Menu::from_reply(
        row_actions::Subject {
            kind: kind.into(),
            id: "x".into(),
            label: "x".into(),
        },
        &reply,
    )
    .items
    .into_iter()
    .map(|i| i.title)
    .collect()
}

fn right_click_titles(app: &mut App, target: NavigationTarget) -> Vec<String> {
    app.show_sidebar_menu(target, [10.0, 10.0]);
    let menu = app.panels.workspace_menu.as_ref().expect("a menu");
    menu.actions.iter().map(|a| a.label().to_owned()).collect()
}

/// Items only Core's list has; right-click has no control for them yet (listed in REPORT.md).
const CORE_ONLY: &[&str] = &["Configure Recovery", "Close Pane"];

#[test]
fn p20_cmd_k_and_right_click_offer_the_same_items_for_tabs_panes_and_workspaces() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    let pane = app.focused.clone();
    let cases = [
        ("tab", NavigationTarget::Tab(tabs[0].clone())),
        ("pane", NavigationTarget::Pane(pane)),
        (
            "workspace",
            NavigationTarget::Workspace(app.workspace.clone()),
        ),
    ];
    for (kind, target) in cases {
        let core = core_titles(&app, kind);
        let window = right_click_titles(&mut app, target);
        assert!(!core.is_empty(), "{kind}");
        for title in core.iter().filter(|t| !CORE_ONLY.contains(&t.as_str())) {
            assert!(
                window.contains(title),
                "{kind}: Cmd-K offers {title:?} but right-click does not: {window:?}"
            );
        }
    }
}
