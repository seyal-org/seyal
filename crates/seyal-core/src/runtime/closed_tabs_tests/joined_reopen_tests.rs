use super::*;
use crate::access::{Caller, with_caller};

#[test]
fn a_held_pane_outlives_its_tab_and_reopens_by_itself() {
    for remove_by_move in [true, false] {
        let (rt, pane) = rt_with_pane();
        let old_tab = only_tab(&rt);
        let sibling = split(&rt, &pane["pane"]);
        let destination = new_tab(&rt, "Keep");
        close_pane(&rt, &pane["pane"]);

        if remove_by_move {
            rt.call(
                "layout.move",
                json!({"source":{"kind":"pane","pane":sibling["pane"]},
                       "destination":{"kind":"tab","tab":destination["tab"]}}),
            )
            .unwrap();
        } else {
            rt.call(
                "settings.set",
                json!({"key":"mux.undo_close_secs","value":0}),
            )
            .unwrap();
            close_tab(&rt, &old_tab);
        }
        assert!(
            rt.model
                .locked()
                .tab_ref(old_tab.as_str().unwrap())
                .is_err()
        );
        let items = rt.call("closed.list", json!({})).unwrap();
        let held = items["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "pane")
            .unwrap();
        assert_eq!(held["restore"], "as it was", "items: {items}");
        let reopened = rt.call("pane.reopen", json!({})).unwrap();
        assert_eq!(reopened["pane"], pane["pane"]);
        assert_eq!(reopened["session"], pane["session"]);
        let model = rt.model.locked();
        let id = model
            .tab_id_of_pane(pane["pane"].as_str().unwrap())
            .unwrap();
        assert_ne!(id, old_tab);
        assert_ne!(id, destination["tab"]);
        assert!(matches!(
            model.tab_ref(&id).unwrap().root,
            Some(crate::layout::Node::Pane { .. })
        ));
        drop(model);
        assert!(
            !rt.session(pane["session"].as_str().unwrap())
                .unwrap()
                .exited_now()
        );
        assert!(
            !rt.call("closed.list", json!({})).unwrap()["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == held["id"])
        );
        rt.shutdown(Duration::from_secs(5));
    }
}

#[test]
fn removing_an_empty_tab_keeps_panes_already_held_when_retention_is_disabled() {
    let (rt, pane) = rt_with_pane();
    let tab = only_tab(&rt);
    new_tab(&rt, "Keep");
    close_pane(&rt, &pane["pane"]);
    rt.call(
        "settings.set",
        json!({"key":"mux.undo_close_secs","value":0}),
    )
    .unwrap();
    close_tab(&rt, &tab);

    let reopened = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(reopened["session"], pane["session"]);
    let model = rt.model.locked();
    let restored_tab = model.tab_id_of_pane(pane["pane"].as_str().unwrap());
    assert!(restored_tab.is_some_and(|id| id != tab));
    drop(model);
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn failed_tab_id_reservation_leaves_an_orphaned_pane_available_for_retry() {
    let (rt, pane) = rt_with_pane();
    let sibling = split(&rt, &pane["pane"]);
    let destination = new_tab(&rt, "Destination");
    close_pane(&rt, &pane["pane"]);
    rt.call(
        "layout.move",
        json!({"source":{"kind":"pane","pane":sibling["pane"]},
               "destination":{"kind":"tab","tab":destination["tab"]}}),
    )
    .unwrap();
    rt.call("workspace.close", json!({"workspace":"w1","confirm":true}))
        .unwrap();
    {
        let mut model = rt.model.locked();
        assert!(model.workspaces.is_empty());
        let workspace_only = model.id_mark() + 1;
        model.limit_ids(Arc::new(move |need| {
            if need <= workspace_only {
                Ok(need)
            } else {
                Err(LayoutError::Unavailable(
                    "fixture reservation refused".into(),
                ))
            }
        }));
    }
    let revision = rt.layout_revision();
    assert!(
        rt.call("pane.reopen", json!({}))
            .unwrap_err()
            .message
            .contains("fixture reservation refused")
    );
    assert_eq!(rt.layout_revision(), revision);
    {
        let mut model = rt.model.locked();
        assert!(model.workspaces.is_empty());
        model.limit_ids(Arc::new(Ok));
    }
    let reopened = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(reopened["session"], pane["session"]);
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn scoped_reopen_checks_size_and_keeps_both_restore_records() {
    let (rt, left) = rt_with_pane();
    let right = split(&rt, &left["pane"]);
    close_pane(&rt, &right["pane"]);
    rt.call(
        "session.resize",
        json!({"session":left["session"],"cols":80,"rows":24}),
    )
    .unwrap();
    let before = rt.model.locked().clone();
    let revision = rt.layout_revision();

    let scoped = Caller {
        scopes: vec!["read".into(), "control".into()],
        panes: Some(vec![right["pane"].as_str().unwrap().to_owned()]),
        ..Caller::full()
    };
    let id = rt.call("closed.list", json!({})).unwrap()["items"][0]["id"].clone();
    let result = with_caller(Some(scoped), || rt.call("closed.reopen", json!({"id":id}))).unwrap();
    assert_eq!(result["placement"]["reason"], "minimum_size", "{result}");
    assert_eq!(
        result["placement"]["available"],
        json!({"columns":40,"lines":24})
    );
    assert_eq!(*rt.model.locked(), before);
    assert_eq!(rt.layout_revision(), revision);
    assert_eq!(
        rt.undo_closed.locked().back().unwrap().pane.session,
        right["session"]
    );
    let listed = rt.call("closed.list", json!({})).unwrap();
    assert_eq!(listed["items"][0]["id"], id);
    assert_eq!(listed["items"][0]["restore"], "as it was");

    let restored = rt.call("closed.reopen", json!({"id":id})).unwrap();
    assert_eq!(restored["session"], right["session"]);
    assert!(rt.undo_closed.locked().is_empty());
    assert!(rt.closed_store.list().is_empty());
    rt.shutdown(Duration::from_secs(5));
}
