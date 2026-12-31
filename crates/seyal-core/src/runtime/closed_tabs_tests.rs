//! Tests of [`super`] (the undo queue of closed panes and tabs).

use super::*;

const SLEEP: [&str; 3] = ["/bin/sh", "-c", "sleep 30"];

fn rt_with_pane() -> (Arc<Runtime>, Value) {
    let rt = Runtime::new();
    let first = rt.call("pane.new", json!({"argv": SLEEP})).unwrap();
    (rt, first)
}

fn new_tab(rt: &Arc<Runtime>, name: &str) -> Value {
    rt.call(
        "tab.create",
        json!({"workspace": "w1", "name": name, "argv": SLEEP}),
    )
    .unwrap()
}

fn split(rt: &Arc<Runtime>, pane: &Value) -> Value {
    rt.call(
        "pane.split",
        json!({"pane": pane, "dir": "right", "argv": SLEEP}),
    )
    .unwrap()
}

fn close_pane(rt: &Arc<Runtime>, pane: &Value) {
    rt.call("pane.close", json!({"pane": pane, "confirm": true}))
        .unwrap();
}

fn close_tab(rt: &Arc<Runtime>, tab: &Value) {
    rt.call("tab.close", json!({"tab": tab, "confirm": true}))
        .unwrap();
}

fn only_tab(rt: &Arc<Runtime>) -> Value {
    json!(rt.model.locked().workspaces[0].tabs[0].id)
}

/// Puts a pane into the kept-empty tab `tab` again, the way a later edit would.
fn refill(rt: &Arc<Runtime>, tab: &Value) -> Value {
    let ws = rt.call("workspace.create", json!({"name": "src"})).unwrap();
    let src = rt
        .call(
            "tab.create",
            json!({"workspace": ws["workspace"], "name": "src", "argv": SLEEP}),
        )
        .unwrap();
    let moved = split(rt, &src["pane"])["pane"].clone();
    rt.model
        .locked()
        .move_pane(moved.as_str().unwrap(), tab.as_str().unwrap())
        .unwrap();
    moved
}

fn has_pane(rt: &Arc<Runtime>, id: &Value) -> bool {
    rt.model.locked().panes.iter().any(|p| &p.id == id)
}

#[test]
fn a_closed_tabs_group_shares_one_expiry_and_expires_whole() {
    let (rt, _first) = rt_with_pane();
    let tab = new_tab(&rt, "pair");
    let second = split(&rt, &tab["pane"]);
    close_tab(&rt, &tab["tab"]);
    let sessions: Vec<String> = rt
        .undo_closed
        .locked()
        .iter()
        .map(|c| c.pane.session.clone())
        .collect();
    assert_eq!(sessions.len(), 2);
    {
        let q = rt.undo_closed.locked();
        assert_eq!(q[0].expires, q[1].expires, "one expiry for the group");
        assert_eq!(q[0].group(), q[1].group());
    }
    // One entry past its time takes the whole group with it.
    rt.undo_closed.locked()[0].expires = Instant::now() - Duration::from_secs(1);
    rt.expire_closed();
    assert!(rt.undo_closed.locked().is_empty());
    assert!(rt.call("pane.reopen", json!({})).is_err());
    assert!(!has_pane(&rt, &second["pane"]));
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn pane_closes_evict_a_closed_tab_group_whole() {
    let (rt, _first) = rt_with_pane();
    let tab = new_tab(&rt, "pair");
    split(&rt, &tab["pane"]);
    close_tab(&rt, &tab["tab"]);
    let group_sessions: Vec<String> = rt
        .undo_closed
        .locked()
        .iter()
        .map(|c| c.pane.session.clone())
        .collect();
    assert_eq!(group_sessions.len(), 2);
    for i in 0..=MAX_UNDO_CLOSED {
        let t = new_tab(&rt, &format!("t{i}"));
        close_pane(&rt, &t["pane"]);
    }
    let q = rt.undo_closed.locked();
    assert!(q.len() <= MAX_UNDO_CLOSED);
    let left = q
        .iter()
        .filter(|c| group_sessions.contains(&c.pane.session))
        .count();
    assert_eq!(left, 0, "the oldest group went whole");
    drop(q);
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn a_tab_that_would_come_back_with_a_pane_missing_is_refused() {
    let (rt, _first) = rt_with_pane();
    let tab = new_tab(&rt, "pair");
    split(&rt, &tab["pane"]);
    close_tab(&rt, &tab["tab"]);
    // A pane of the group is gone (for example its session was closed on its own).
    let (info, mut entries) = {
        let mut q = rt.undo_closed.locked();
        let all: Vec<ClosedPane> = q.drain(..).collect();
        (all[0].tab_info.clone().unwrap(), all)
    };
    let only = entries.remove(0);
    let result = rt.model.locked().restore_closed_tab(
        &info.workspace,
        info.index,
        only.before.clone(),
        None,
        vec![only.pane.clone()],
    );
    assert!(
        result.is_err(),
        "a layout naming a missing pane must not be restored"
    );
    assert!(!rt.model.locked().panes.iter().any(|p| p.id == only.pane.id));
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn closing_the_same_kept_empty_tab_twice_keeps_two_groups() {
    let (rt, first) = rt_with_pane();
    let tab = only_tab(&rt);
    close_tab(&rt, &tab);
    let again = json!({"pane": refill(&rt, &tab)});
    close_tab(&rt, &tab);
    {
        let q = rt.undo_closed.locked();
        assert_eq!(q.len(), 2);
        assert_ne!(q[0].group(), q[1].group());
    }
    let back = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(back["panes"], json!([again["pane"]]));
    assert!(has_pane(&rt, &again["pane"]));
    assert!(
        !has_pane(&rt, &first["pane"]),
        "the older close is a group of its own"
    );
    assert_eq!(rt.undo_closed.locked().len(), 1);
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn a_tab_whose_panes_changed_before_it_closed_still_offers_its_last_pane() {
    let (rt, _first) = rt_with_pane();
    let tab = new_tab(&rt, "t");
    let a = tab["pane"].clone();
    let b = split(&rt, &a)["pane"].clone();
    close_pane(&rt, &a);
    let c = split(&rt, &b)["pane"].clone();
    close_pane(&rt, &c);
    close_pane(&rt, &b);
    // The window removes the tab the last close left empty.
    close_tab(&rt, &tab["tab"]);
    let back = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(back["tab"], tab["tab"]);
    assert_eq!(back["panes"], json!([b]));
    assert!(has_pane(&rt, &b));
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn an_unrestorable_group_is_dropped_and_does_not_block_older_entries() {
    let (rt, _first) = rt_with_pane();
    let older = new_tab(&rt, "older");
    close_pane(&rt, &older["pane"]);
    // A kept-empty tab is closed, then refilled: its close can no longer be undone.
    let (rt2, _) = rt_with_pane();
    close_tab(&rt2, &only_tab(&rt2));
    let session = rt2.undo_closed.locked()[0].pane.session.clone();
    refill(&rt2, &only_tab(&rt2));
    let err = rt2.call("pane.reopen", json!({})).unwrap_err();
    assert_eq!(err.code, "not_found");
    assert!(rt2.undo_closed.locked().is_empty(), "the group was dropped");
    assert!(!rt2.sessions.locked().contains_key(&session));
    let _ = rt2.shutdown(Duration::from_secs(5));

    // And an older pane entry behind such a group is still reachable.
    let tab = new_tab(&rt, "gone");
    close_tab(&rt, &tab["tab"]);
    rt.undo_closed
        .locked()
        .back_mut()
        .unwrap()
        .tab_info
        .as_mut()
        .unwrap()
        .workspace = "no-such-workspace".into();
    let back = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(back["pane"], older["pane"]);
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn closing_a_workspace_forgets_the_closed_tabs_that_sat_in_it() {
    let (rt, _first) = rt_with_pane();
    let ws = rt.call("workspace.create", json!({"name": "two"})).unwrap();
    let w2 = ws["workspace"].clone();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": w2, "name": "x", "argv": SLEEP}),
        )
        .unwrap();
    let keep = rt
        .call(
            "tab.create",
            json!({"workspace": w2, "name": "y", "argv": SLEEP}),
        )
        .unwrap();
    close_tab(&rt, &tab["tab"]);
    let session = rt.undo_closed.locked()[0].pane.session.clone();
    rt.call("workspace.close", json!({"workspace": w2, "confirm": true}))
        .unwrap();
    assert!(rt.undo_closed.locked().is_empty());
    assert!(!rt.sessions.locked().contains_key(&session));
    let _ = keep;
    let _ = rt.shutdown(Duration::from_secs(5));
}
