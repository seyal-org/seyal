//! Tests of [`super`] (the undo queue of closed panes and tabs).

use super::*;

#[path = "closed_tabs_tests/joined_reopen_tests.rs"]
mod joined_reopen_tests;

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

#[test]
fn closed_list_reports_restore_metadata_without_terminal_text() {
    let (rt, pane) = rt_with_pane();
    rt.call(
        "pane.title",
        json!({"pane": pane["pane"], "title": "remember me"}),
    )
    .unwrap();
    let saved_folder = "/last-saved/folder";
    rt.model.locked().panes[0].cwd = Some(saved_folder.into());
    close_pane(&rt, &pane["pane"]);

    let listed = rt.call("closed.list", json!({})).unwrap();
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);
    let item = &listed["items"][0];
    assert_eq!(item["panes"][0]["id"], pane["pane"]);
    assert_eq!(item["kind"], "pane");
    assert_eq!(item["panes"][0]["cwd"], saved_folder);
    assert!(item["remaining_secs"].as_u64().unwrap() > 0);
    assert!(item.get("text").is_none());

    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn closed_list_groups_every_pane_of_a_tab_without_screen_contents() {
    let (rt, _first) = rt_with_pane();
    let tab = new_tab(&rt, "named tab");
    split(&rt, &tab["pane"]);
    close_tab(&rt, &tab["tab"]);

    let listed = rt.call("closed.list", json!({})).unwrap();
    let group = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["tab"] == tab["tab"])
        .collect::<Vec<_>>();
    assert_eq!(group.len(), 1);
    assert!(group.iter().all(|item| item["kind"] == "tab"));
    assert!(group.iter().all(|item| item["pane_count"] == 2));
    assert!(group.iter().all(|item| item["name"] == "named tab"));
    assert!(group.iter().all(|item| item.get("text").is_none()));

    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn closed_items_survive_a_service_restart_without_process_arguments_or_terminal_text() {
    let dir = crate::test_support::unique_dir("closed-restart");
    let state = dir.join("terminal-runtime.json");
    let marker = dir.join("started-once");
    let command = format!(
        "printf run >> {}; sleep 30",
        crate::remote::quote(marker.to_str().unwrap())
    );
    let rt = Runtime::with_state(Some(state.clone()));
    let pane = rt
        .call(
            "pane.new",
            json!({"argv":["/bin/sh", "-c", command], "title":"development"}),
        )
        .unwrap();
    for _ in 0..100 {
        if marker.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(marker.exists(), "initial command started");
    rt.call(
        "pane.title",
        json!({"pane": pane["pane"], "title": "development"}),
    )
    .unwrap();
    rt.call("pane.close", json!({"pane": pane["pane"], "confirm": true}))
        .unwrap();
    let before = rt.call("closed.list", json!({})).unwrap();
    assert_eq!(before["items"][0]["name"], "development");
    assert_eq!(before["items"][0]["restore"], "as it was");
    let _ = rt.shutdown(Duration::from_secs(5));

    let restarted = Runtime::with_state(Some(state.clone()));
    let after = restarted.call("closed.list", json!({})).unwrap();
    assert_eq!(after["items"].as_array().unwrap().len(), 1);
    assert_eq!(after["items"][0]["restore"], "a new shell");
    let bytes = std::fs::read_to_string(state.with_file_name("closed-items.json")).unwrap();
    assert!(!bytes.contains(marker.to_str().unwrap()));
    assert!(!bytes.contains("terminal text"));
    let reopened = restarted.call("closed.reopen_last", json!({})).unwrap();
    assert_eq!(reopened["restore"], "a new shell");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "run");
    let _ = restarted.shutdown(Duration::from_secs(5));
}

#[test]
fn a_close_with_live_undo_disabled_still_persists_metadata_without_replaying_the_command() {
    let dir = crate::test_support::unique_dir("closed-no-live-undo");
    let state = dir.join("terminal-runtime.json");
    let marker = dir.join("started-once");
    let command = format!(
        "printf run >> {}; sleep 30",
        crate::remote::quote(marker.to_str().unwrap())
    );
    let rt = Runtime::with_state(Some(state.clone()));
    let pane = rt
        .call(
            "pane.new",
            json!({"argv":["/bin/sh", "-c", command], "title":"npm run dev"}),
        )
        .unwrap();
    for _ in 0..100 {
        if marker.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(marker.exists(), "initial command started");
    rt.call(
        "settings.set",
        json!({"key":"mux.undo_close_secs", "value":0}),
    )
    .unwrap();
    rt.call("pane.close", json!({"pane":pane["pane"], "confirm":true}))
        .unwrap();
    let listed = rt.call("closed.list", json!({})).unwrap();
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);
    assert_eq!(listed["items"][0]["restore"], "a new shell");
    let _ = rt.shutdown(Duration::from_secs(5));

    let restarted = Runtime::with_state(Some(state));
    assert_eq!(
        restarted.call("closed.list", json!({})).unwrap()["items"][0]["name"],
        "npm run dev"
    );
    restarted.call("closed.reopen_last", json!({})).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "run");
    let _ = restarted.shutdown(Duration::from_secs(5));
}

#[test]
fn reopen_last_restores_a_tab_then_a_pane_and_reopen_by_id_selects_an_older_item() {
    let (rt, first) = rt_with_pane();
    close_pane(&rt, &first["pane"]);
    let pane_item = rt.call("closed.list", json!({})).unwrap()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let tab = new_tab(&rt, "last closed tab");
    close_tab(&rt, &tab["tab"]);
    let tab_item = rt.call("closed.list", json!({})).unwrap()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(pane_item, tab_item);

    let reopened_tab = rt.call("closed.reopen_last", json!({})).unwrap();
    assert_eq!(reopened_tab["closed_id"], tab_item);
    assert!(has_pane(&rt, &tab["pane"]));

    let reopened_pane = rt.call("closed.reopen", json!({"id": pane_item})).unwrap();
    assert_eq!(reopened_pane["closed_id"], pane_item);
    assert!(has_pane(&rt, &first["pane"]));
    assert!(rt.call("closed.reopen_last", json!({})).is_err());
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn closed_list_names_conversation_and_saved_host_restore_modes() {
    let rt = Runtime::new();
    let host = rt
        .call(
            "host.add",
            json!({"label":"orders-db","host":"orders-db.invalid"}),
        )
        .unwrap();
    for (title, provider_session, saved_host_id, saved_host_label) in [
        ("agent work", Some("provider-42"), None, None),
        (
            "orders-db",
            None,
            host["host_id"].as_str(),
            Some("orders-db"),
        ),
    ] {
        let now = crate::runtime::closed_store::timestamp_ms();
        rt.closed_store
            .add(crate::runtime::closed_store::Record {
                id: 0,
                closed_at_ms: now,
                expires_at_ms: now + 7 * 24 * 60 * 60 * 1000,
                kind: "pane".into(),
                workspace: Some("w1".into()),
                workspace_name: Some("work".into()),
                tab_index: None,
                tab: "t1".into(),
                tab_name: "main".into(),
                layout: None,
                closed_panes: vec![title.into()],
                panes: vec![crate::runtime::closed_store::PaneInfo {
                    id: title.into(),
                    session: None,
                    title: title.into(),
                    cwd: Some("/work".into()),
                    agent_name: Some("agent".into()),
                    agent_kind: Some("generic".into()),
                    provider_session: provider_session.map(str::to_owned),
                    saved_host_id: saved_host_id.map(str::to_owned),
                    saved_host_label: saved_host_label.map(str::to_owned),
                }],
            })
            .unwrap();
    }
    let listed = rt.call("closed.list", json!({})).unwrap();
    assert!(
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| { item["name"] == "agent work" && item["restore"] == "its conversation" })
    );
    assert!(
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| { item["name"] == "orders-db" && item["restore"] == "connects again" })
    );
    let orders = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "orders-db")
        .unwrap();
    let refused = rt
        .call("closed.reopen", json!({"id":orders["id"]}))
        .unwrap_err();
    assert_eq!(refused.code, "confirmation_required");
    assert_eq!(
        rt.call("closed.list", json!({})).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    rt.call("host.remove", json!({"host_id":host["host_id"]}))
        .unwrap();
    let list = rt.call("closed.list", json!({})).unwrap();
    assert_eq!(list["items"][0]["restore"], "a new shell");
    assert_eq!(list["items"][0]["reconnect_required"], false);
    let reopened = rt.call("closed.reopen_last", json!({})).unwrap();
    assert_eq!(reopened["restore"], "a new shell");
    assert!(
        reopened["notice"]
            .as_str()
            .unwrap()
            .contains("saved host is missing")
    );
    let reopened = rt.call("closed.reopen_last", json!({})).unwrap();
    assert_eq!(reopened["restore"], "a new shell");
    assert!(reopened["notice"].as_str().unwrap().contains("Opened"));
    let _ = rt.shutdown(Duration::from_secs(5));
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

#[test]
fn ended_pane_reopens_in_its_old_split_without_replacing_any_surviving_session() {
    let (rt, left) = rt_with_pane();
    let tab = only_tab(&rt);
    let right = split(&rt, &left["pane"]);
    rt.call("pane.title", json!({"pane":left["pane"],"title":"left"}))
        .unwrap();
    rt.call(
        "settings.set",
        json!({"key":"mux.undo_close_secs","value":0}),
    )
    .unwrap();
    close_pane(&rt, &left["pane"]);
    let result = rt.call("closed.reopen_last", json!({})).unwrap();
    assert_eq!(result["tab"], tab);
    let model = rt.model.locked();
    let root = model.workspaces[0].tabs[0].root.as_ref().unwrap();
    let mut panes = Vec::new();
    root.panes(&mut panes);
    assert_eq!(
        panes,
        [
            result["pane"].as_str().unwrap(),
            right["pane"].as_str().unwrap()
        ]
    );
    assert_eq!(model.panes.len(), 2);
    assert!(
        model
            .panes
            .iter()
            .any(|pane| pane.id == right["pane"] && pane.session == right["session"])
    );
    assert!(model.panes.iter().any(|pane| pane.id == result["pane"] && pane.title_override.as_deref() == Some("left")));
    drop(model);
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn ended_pane_gets_one_pane_in_its_own_tab_if_the_original_tab_is_gone() {
    let (rt, left) = rt_with_pane();
    let old_tab = only_tab(&rt);
    let right = split(&rt, &left["pane"]);
    new_tab(&rt, "keep");
    rt.call(
        "settings.set",
        json!({"key":"mux.undo_close_secs","value":0}),
    )
    .unwrap();
    close_pane(&rt, &left["pane"]);
    let saved_id = rt.call("closed.list", json!({})).unwrap()["items"][0]["id"].clone();
    close_tab(&rt, &old_tab);
    let restored = rt.call("closed.reopen", json!({"id":saved_id})).unwrap();
    assert_ne!(restored["tab"], old_tab);
    assert_eq!(restored["panes"].as_array().unwrap().len(), 1);
    assert!(!has_pane(&rt, &right["pane"]));
    assert_eq!(rt.model.locked().panes.len(), 2);
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn unwritable_history_reports_once_and_never_refuses_a_close() {
    let dir = crate::test_support::unique_dir("closed-write-failed");
    let state = dir.join("terminal-runtime.json");
    let rt = Runtime::with_state(Some(state.clone()));
    // Create the obstacle after the runtime loads, so this is a write failure.
    std::fs::create_dir(state.with_file_name("closed-items.json")).unwrap();
    for _ in 0..2 {
        let pane = rt.call("pane.new", json!({"argv": SLEEP})).unwrap();
        close_pane(&rt, &pane["pane"]);
        rt.maintain_closed_store();
    }
    let log = rt.log.locked();
    assert_eq!(
        log.events
            .iter()
            .filter(|event| event.kind == "closed.storage_warning")
            .count(),
        1
    );
    drop(log);
    assert_eq!(
        rt.call("closed.list", json!({})).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn a_restricted_caller_can_list_and_restore_only_its_held_pane() {
    let (rt, outside) = rt_with_pane();
    let owned = split(&rt, &outside["pane"]);
    let extra = split(&rt, &outside["pane"]);
    rt.call(
        "pane.title",
        json!({"pane":extra["pane"],"title":"other pane"}),
    )
    .unwrap();
    close_pane(&rt, &extra["pane"]);
    close_pane(&rt, &owned["pane"]);
    let mut caller = crate::access::Caller::full();
    caller.scopes = vec!["read".into(), "control".into()];
    caller.panes = Some(vec![owned["pane"].as_str().unwrap().to_owned()]);
    crate::access::with_caller(Some(caller), || {
        let list = rt.call("closed.list", json!({})).unwrap();
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
        assert_eq!(list["items"][0]["panes"][0]["id"], owned["pane"]);
        assert!(list["items"][0]["layout"].is_null());
        assert!(!list.to_string().contains("other pane"));
        let reopened = rt.call("closed.reopen_last", json!({})).unwrap();
        assert_eq!(reopened["session"], owned["session"]);
    });
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn removing_an_empty_tab_does_not_lose_its_individually_closed_live_processes() {
    let (rt, left) = rt_with_pane();
    let old_tab = only_tab(&rt);
    let right = split(&rt, &left["pane"]);
    new_tab(&rt, "keep");
    close_pane(&rt, &left["pane"]);
    close_pane(&rt, &right["pane"]);
    close_tab(&rt, &old_tab);

    let restored = rt.call("closed.reopen_last", json!({})).unwrap();
    assert_eq!(restored["tab"], old_tab);
    let panes = restored["panes"].as_array().unwrap();
    assert_eq!(panes.len(), 2);
    assert!(panes.contains(&left["pane"]) && panes.contains(&right["pane"]));
    assert_eq!(
        rt.call("closed.list", json!({})).unwrap()["items"],
        json!([])
    );
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn bulk_closes_record_every_removed_tab_or_pane() {
    let (rt, first) = rt_with_pane();
    let sibling = split(&rt, &first["pane"]);
    let tab = new_tab(&rt, "another tab");
    rt.call(
        "pane.close_others",
        json!({"pane":first["pane"],"confirm":true}),
    )
    .unwrap();
    rt.call("tab.close_others", json!({"tab":tab["tab"],"confirm":true}))
        .unwrap();
    rt.call("workspace.close", json!({"workspace":"w1","confirm":true}))
        .unwrap();
    let list = rt.call("closed.list", json!({})).unwrap();
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["panes"][0]["id"], tab["pane"]);
    assert_eq!(items[1]["panes"][0]["id"], first["pane"]);
    assert_eq!(items[2]["panes"][0]["id"], sibling["pane"]);
}

#[test]
fn an_incomplete_tab_record_still_restores_its_other_pane() {
    let (rt, first) = rt_with_pane();
    let tab = only_tab(&rt);
    split(&rt, &first["pane"]);
    new_tab(&rt, "keep");
    rt.call(
        "settings.set",
        json!({"key":"mux.undo_close_secs","value":0}),
    )
    .unwrap();
    close_tab(&rt, &tab);
    let mut record = rt.closed_store.list().pop().unwrap();
    rt.closed_store.take(record.id).unwrap();
    record.panes.pop();
    rt.closed_store.add(record).unwrap();
    let restored = rt.call("closed.reopen_last", json!({})).unwrap();
    assert_eq!(restored["panes"].as_array().unwrap().len(), 1);
    assert_eq!(
        restored["notice"],
        "Skipped 1 pane with missing recovery details."
    );
}

#[test]
fn a_disabled_remote_pack_restores_the_tab_with_local_shells() {
    let (rt, first) = rt_with_pane();
    let host = rt
        .call(
            "host.add",
            json!({"label":"fixture","host":"fixture.invalid"}),
        )
        .unwrap();
    let tab = only_tab(&rt);
    split(&rt, &first["pane"]);
    new_tab(&rt, "keep");
    rt.call(
        "settings.set",
        json!({"key":"mux.undo_close_secs","value":0}),
    )
    .unwrap();
    close_tab(&rt, &tab);
    let mut record = rt.closed_store.list().pop().unwrap();
    rt.closed_store.take(record.id).unwrap();
    record.panes[1].saved_host_id = host["host_id"].as_str().map(str::to_owned);
    rt.closed_store.add(record).unwrap();
    rt.call("settings.set", json!({"key":"packs.remote","value":"off"}))
        .unwrap();
    let list = rt.call("closed.list", json!({})).unwrap();
    assert_eq!(list["items"][0]["reconnect_required"], false);
    let restored = rt.call("closed.reopen_last", json!({})).unwrap();
    assert_eq!(restored["panes"].as_array().unwrap().len(), 2);
    assert!(
        restored["notice"]
            .as_str()
            .unwrap()
            .contains("The Remote pack is off.")
    );
}

#[test]
fn a_partly_ended_closed_tab_keeps_the_session_that_is_still_running() {
    let (rt, left) = rt_with_pane();
    let old_tab = only_tab(&rt);
    let right = split(&rt, &left["pane"]);
    new_tab(&rt, "keep");
    close_tab(&rt, &old_tab);
    let ended = rt.session(left["session"].as_str().unwrap()).unwrap();
    ended.kill_now();
    let until = Instant::now() + Duration::from_secs(5);
    // A nonblocking child probe can miss an exit while another thread holds the child
    // lock. Wait until the terminal records the exit before exercising the restore path.
    while !ended.exit_recorded() {
        assert!(
            Instant::now() < until,
            "the terminal did not record the old program's exit"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let returned = rt.call("closed.reopen_last", json!({})).unwrap();
    assert_ne!(returned["session"], left["session"]);
    assert_eq!(returned["panes"][1], right["pane"]);
    assert!(
        rt.model
            .locked()
            .panes
            .iter()
            .any(|pane| pane.id == right["pane"] && pane.session == right["session"])
    );
    rt.shutdown(Duration::from_secs(5));
}

/// `privacy.delete` of the layout also erases Recently Closed: names, folders and host labels of
/// closed items, its set-aside copies, and the edit history entries that hold them.
#[test]
fn privacy_delete_of_the_layout_erases_recently_closed_and_its_undo() {
    let dir = crate::test_support::unique_dir("closed-privacy");
    let state = dir.join("terminal-runtime.json");
    let rt = Runtime::with_state(Some(state.clone()));
    let pane = rt.call("pane.new", json!({"argv": SLEEP})).unwrap();
    rt.call(
        "pane.title",
        json!({"pane": pane["pane"], "title": "secret-project"}),
    )
    .unwrap();
    crate::access::with_caller(Some(crate::access::Caller::full()), || {
        close_pane(&rt, &pane["pane"])
    });
    let person = |m: &str| {
        crate::access::with_caller(Some(crate::access::Caller::full()), || {
            rt.call(m, json!({}))
        })
        .unwrap()
    };
    assert!(!person("edit.history")["undo"].is_null());
    rt.maintain_closed_store();
    let file = state.with_file_name("closed-items.json");
    let copy = state.with_file_name("closed-items.json.corrupt-1700000000");
    std::fs::write(&copy, "secret-project").unwrap();
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("secret-project")
    );
    assert_eq!(
        rt.call("closed.list", json!({})).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let reply = rt
        .call(
            "privacy.delete",
            json!({"what":["layout"],"confirm":"delete"}),
        )
        .unwrap();
    assert_eq!(reply["complete"], true, "{reply}");
    assert!(!file.exists() && !copy.exists());
    assert!(
        rt.call("closed.list", json!({})).unwrap()["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(person("edit.history")["undo"].is_null());
    rt.maintain_closed_store();
    assert!(!file.exists(), "nothing is written back after the erase");
    let _ = rt.shutdown(Duration::from_secs(5));
}
