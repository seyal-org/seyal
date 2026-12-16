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

#[test]
fn cold_restart_makes_new_shells_never_replays_and_labels_panes() {
    let dir = tmp("cold");
    let state = dir.join("layout.json");
    let marker = dir.join("ran");
    let script = format!("echo ran >> {}; sleep 30", marker.display());
    let session;
    {
        let rt = Runtime::with_state(Some(state.clone()));
        let (_, _, s) = one_tab(&rt, &["/bin/sh", "-c", &script]);
        session = s;
        wait_for("original command", 5, || marker.exists());
    }
    let rt = Runtime::with_state(Some(state));
    assert!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    let r = rt.cold_restore();
    assert_eq!(r["restored"], json!([session]), "{r}");
    let list = rt.call("session.list", json!({})).unwrap();
    assert_eq!(list[0]["origin"], "restored");
    assert_eq!(list[0]["note"], "restored; original process ended");
    let layout = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(
        layout["model"]["panes"][0]["note"],
        "restored; original process ended"
    );
    // A new login shell, not the old command: the marker was written exactly once.
    thread::sleep(Duration::from_millis(500));
    assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 1);
    // No PID continuity is claimed: the new process answers for itself.
    rt.call(
        "session.send_text",
        json!({"session": session, "text": "echo alive-$((6*7))\n"}),
    )
    .unwrap();
    wait_for("new shell", 10, || text(&rt, &session).contains("alive-42"));
}
