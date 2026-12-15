use super::*;

#[test]
fn tab_disclosure_is_workspace_scoped_and_survives_restart() {
    let state = tmp("tab-disclosure").join("layout.json");
    let tab_id;
    let workspace;
    {
        let rt = Runtime::with_state(Some(state.clone()));
        (workspace, _, _) = one_tab(&rt, &["/bin/cat"]);
        let other = rt
            .call("workspace.create", json!({"name": "Other"}))
            .unwrap()["workspace"]
            .clone();
        let tabs = rt
            .call("tab.list", json!({"workspace": workspace}))
            .unwrap();
        tab_id = tabs[0]["tab"].clone();
        assert_eq!(tabs[0].get("collapsed"), Some(&Value::Null));

        let rejected = rt.call(
            "workspace.collapse",
            json!({
                "workspace": other, "tab": tab_id, "collapsed": true
            }),
        );
        assert_eq!(rejected.unwrap_err().code, "not_found");
        let before = rt.call("layout.get", json!({})).unwrap();
        assert_ne!(before["model"]["workspaces"][1]["collapsed"], true);
        rt.call(
            "workspace.collapse",
            json!({
                "workspace": workspace, "tab": tab_id, "collapsed": true
            }),
        )
        .unwrap();
        let after = rt.call("layout.get", json!({})).unwrap();
        assert_eq!(
            after["model"]["workspaces"][0]["tabs"][0]["collapsed"],
            true
        );
        assert_eq!(after["model"]["workspaces"][0]["collapsed"], false);
        assert_eq!(
            after["model"]["active_workspace"],
            before["model"]["active_workspace"]
        );
        assert_eq!(after["rects"], before["rects"]);
        assert_eq!(after["model"]["panes"], before["model"]["panes"]);
    }
    let rt = Runtime::with_state(Some(state));
    let collapsed =
        || rt.call("tab.get", json!({"tab": tab_id})).unwrap()["tab"]["collapsed"].clone();
    assert_eq!(collapsed(), true);
    rt.call(
        "workspace.collapse",
        json!({
            "workspace": workspace, "tab": tab_id, "collapsed": false
        }),
    )
    .unwrap();
    assert_eq!(collapsed(), false);
}
