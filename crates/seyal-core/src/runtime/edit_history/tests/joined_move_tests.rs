use super::*;

#[test]
fn a_cross_workspace_move_never_reenables_broadcast_in_history() {
    let rt = Runtime::new();
    let (_, to, tab, _, pane) = move_fixture(&rt);
    call(&rt, "tab.activate", json!({"tab":tab}));
    call(&rt, "pane.multifocus", json!({"pane":pane,"selected":true}));
    call(
        &rt,
        "layout.move",
        json!({"source":{"kind":"pane","pane":pane},
               "destination":{"kind":"new_tab","workspace":to,"index":0}}),
    );
    for method in ["edit.undo", "edit.redo", "edit.undo"] {
        assert!(rt.model.locked().panes.iter().all(|p| !p.selected));
        call(&rt, method, json!({}));
    }
    assert!(rt.model.locked().panes.iter().all(|p| !p.selected));
}

#[test]
fn a_move_receipt_updates_the_matching_history_entry() {
    let rt = Runtime::new();
    let (_, to, tab, _, pane) = move_fixture(&rt);
    let moved = call(
        &rt,
        "layout.move",
        json!({"source":{"kind":"pane","pane":pane},
               "destination":{"kind":"new_tab","workspace":to,"index":0}}),
    );
    call(
        &rt,
        "settings.set",
        json!({"key":"term.font_size","value":18}),
    );
    let revision = history(&rt)["revision"].as_u64().unwrap();
    call(&rt, "layout.move", json!({"restore":moved["undo"]}));
    let state = history(&rt);
    assert_eq!(state["revision"], revision + 1);
    assert_eq!(state["undo"]["label"], "Undo Change Setting");
    assert_eq!(state["redo"]["label"], "Redo Move Pane");
    assert_eq!(rt.model.locked().tab_id_of_pane(&pane).unwrap(), tab);
    call(&rt, "edit.undo", json!({}));
    assert!(history(&rt)["undo"].is_null());
    call(&rt, "edit.redo", json!({}));
    call(&rt, "edit.redo", json!({}));
    assert_eq!(
        rt.model.locked().tab_id_of_pane(&pane).unwrap(),
        moved["tab"]
    );
}

#[test]
fn move_history_preserves_later_focus_and_zoom_in_an_untouched_tab() {
    let rt = Runtime::new();
    let (from, to, _, _, pane) = move_fixture(&rt);
    let (untouched, sibling) = {
        let mut model = rt.model.locked();
        let (tab, first) = model
            .create_tab_with_default(&from, None, "Untouched", "s3")
            .unwrap();
        let second = model
            .split(&first, crate::layout::Dir::Right, 0.5, "s4")
            .unwrap();
        model.focus(&second).unwrap();
        (tab, first)
    };
    call(
        &rt,
        "layout.move",
        json!({"source":{"kind":"pane","pane":pane},
               "destination":{"kind":"new_tab","workspace":to,"index":0}}),
    );
    call(&rt, "pane.focus", json!({"pane":sibling}));
    call(&rt, "pane.zoom", json!({"pane":sibling,"on":true}));
    let view = rt.model.locked().tab_ref(&untouched).unwrap().clone();
    assert_eq!(view.zoomed.as_deref(), Some(sibling.as_str()));
    for method in ["edit.undo", "edit.redo"] {
        call(&rt, method, json!({}));
        assert_eq!(*rt.model.locked().tab_ref(&untouched).unwrap(), view);
    }
}
