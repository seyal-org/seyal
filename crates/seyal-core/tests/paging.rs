//! ARCH-F19-02 / ARCH-F19-12: listings that can outgrow a reply are paged (offset/limit with
//! total/more), both boundaries answer an oversized reply with the same typed error, and an
//! action that declares no parameters rejects unknown ones.
mod common;

use std::{sync::Arc, thread};

use serde_json::{Value, json};
use seyal_client::Calls;
use seyal_core::{client::Client, embedded::Embedded, runtime::Runtime, server};

/// 2000 tasks with 200-character prompts: the task list is about 1.1 MB, over a 512 KiB listing.
fn big_runtime() -> Arc<Runtime> {
    let rt = Runtime::new();
    let prompt = "p".repeat(200);
    for i in 0..2000 {
        rt.call(
            "task.create",
            json!({"title": format!("task {i}"), "prompt": prompt}),
        )
        .unwrap();
    }
    rt
}

fn serve(rt: Arc<Runtime>) -> Client {
    let sock = common::unique_socket("paging");
    let s = sock.clone();
    thread::spawn(move || server::serve(rt, &s).unwrap());
    common::wait_ready(&sock);
    Client::connect(&sock).unwrap()
}

#[test]
fn a_task_list_over_the_class_is_too_large_on_both_boundaries_with_the_same_error() {
    let rt = big_runtime();
    let mut socket = serve(rt.clone());
    let over_socket = socket.call_checked("task.list", json!({})).unwrap();
    let embedded = Embedded(rt).call_checked("task.list", json!({})).unwrap();
    let (a, b) = (over_socket.unwrap_err(), embedded.unwrap_err());
    assert_eq!(
        (a.code.as_str(), b.code.as_str()),
        ("too_large", "too_large")
    );
    assert_eq!(a.message, b.message);
}

#[test]
fn offset_and_limit_walk_the_whole_listing_on_both_boundaries() {
    let rt = big_runtime();
    let mut socket = serve(rt.clone());
    let mut embedded = Embedded(rt);
    for which in 0..2 {
        let (mut ids, mut offset) = (std::collections::HashSet::new(), 0u64);
        loop {
            let params = json!({"offset": offset, "limit": 400});
            let page: Value = if which == 0 {
                socket.call("task.list", params).unwrap()
            } else {
                embedded.call("task.list", params).unwrap()
            };
            assert_eq!(page["total"], 2000);
            for t in page["items"].as_array().unwrap() {
                assert!(
                    ids.insert(t["id"].as_str().unwrap().to_string()),
                    "repeated"
                );
            }
            if page["more"] == false {
                break;
            }
            offset = page["next"].as_u64().unwrap();
        }
        assert_eq!(ids.len(), 2000);
    }
}

#[test]
fn without_paging_params_a_small_list_is_the_bare_array_as_before() {
    let rt = Runtime::new();
    rt.call("task.create", json!({"title": "a"})).unwrap();
    rt.call("work.create", json!({"objective": "o", "owner": "me"}))
        .unwrap();
    for m in [
        "task.list",
        "work.list",
        "receipt.list",
        "artifact.list",
        "attachment.list",
    ] {
        assert!(rt.call(m, json!({})).unwrap().is_array(), "{m}");
        let page = rt.call(m, json!({"limit": 1})).unwrap();
        assert!(
            page["items"].is_array() && page["total"].is_u64(),
            "{m}: {page}"
        );
    }
    let inbox = rt.call("inbox.list", json!({"limit": 1})).unwrap();
    assert!(
        inbox["total"].is_u64() && inbox["more"].is_boolean(),
        "{inbox}"
    );
}

/// Every action that declares no parameters refuses ones it does not know (a misspelt filter on
/// a mutating action such as `task.reap` used to be ignored silently).
#[test]
fn an_action_declaring_no_parameters_rejects_unknown_ones() {
    let rt = Runtime::new();
    let mut none: Vec<&str> = vec![];
    for a in seyal_core::runtime::ACTIONS
        .iter()
        .filter(|a| a.params == "{}")
    {
        none.push(a.name);
        let e = seyal_core::schema::validate(a, &json!({"definitely_not_a_param": 1}))
            .expect_err(a.name);
        assert!(e.contains("has no parameter"), "{}: {e}", a.name);
        // And the same through the runtime's own gate for the ones it can answer without setup.
        if a.name == "task.reap" {
            let r = rt.call("task.reap", json!({"older_than_ms": 1}));
            assert_eq!(common::code(r.unwrap_err()), "invalid_params");
        }
    }
    assert!(none.contains(&"pane.reopen") && none.contains(&"artifact.prune"));
    assert!(none.contains(&"attachment.gc") && none.contains(&"agent.manifest_rollback"));
    // Ambient keys still pass, and an empty object does.
    let spec = seyal_core::runtime::ACTIONS
        .iter()
        .find(|a| a.name == "task.reap")
        .unwrap();
    assert!(seyal_core::schema::validate(spec, &json!({})).is_ok());
    assert!(seyal_core::schema::validate(spec, &json!({"client": "x"})).is_ok());
}

/// The window's work overlay asks for 30 inbox rows: with a full 4096-task store that call stays
/// far under the listing class, where the unpaged call it used to make would not.
#[test]
fn the_overlays_inbox_call_stays_under_the_cap_with_a_full_task_store() {
    let rt = Runtime::new();
    let prompt = "p".repeat(200);
    for i in 0..4096 {
        let t = rt
            .call(
                "task.create",
                json!({"title": format!("t{i}"), "prompt": prompt}),
            )
            .unwrap();
        // Blocked tasks are inbox items (a person has to look at them).
        rt.call(
            "task.block",
            json!({"id": t["id"], "reason": "waiting", "actor": "me"}),
        )
        .unwrap();
    }
    let mut socket = serve(rt.clone());
    // 4096 blocked items overflow the listing class: the call the overlay used to make.
    let unpaged = socket
        .call_checked("inbox.list", json!({"include_hidden": false}))
        .unwrap();
    assert_eq!(unpaged.unwrap_err().code, "too_large");
    let walked = socket
        .call_listing("inbox.list", json!({"include_hidden": false}))
        .unwrap();
    assert_eq!(walked["items"].as_array().unwrap().len(), 4096);
    assert!(walked["counts"].is_object());
    assert!(walked["hosts"].is_array());
    let page = socket
        .call("inbox.list", json!({"include_hidden": false, "limit": 30}))
        .unwrap();
    assert_eq!(page["items"].as_array().unwrap().len(), 30);
    assert!(page["total"].as_u64().unwrap() >= 30 && page["more"] == true);
    assert!(
        page.to_string().len() < 64 * 1024,
        "{}",
        page.to_string().len()
    );
    // limit 0 is refused, not an endless empty page.
    let e = socket
        .call_checked("task.list", json!({"limit": 0}))
        .unwrap()
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
}

/// 100 pending requests with the largest allowed detail: the unpaged list is too large, the
/// pending query the window uses is not, and what it returns is whole (an approver sees the full
/// detail).
#[test]
fn many_large_pending_requests_stay_listable_and_keep_their_full_detail() {
    let rt = Runtime::new();
    let detail = "d".repeat(16_000);
    for i in 0..100 {
        rt.call(
            "request.create",
            json!({"kind": "approve", "title": format!("r{i}"), "detail": detail}),
        )
        .unwrap();
    }
    let mut socket = serve(rt);
    let e = socket
        .call_checked("request.list", json!({}))
        .unwrap()
        .unwrap_err();
    assert_eq!(e.code, "too_large");
    let page = socket
        .call("request.list", json!({"status": "pending", "limit": 20}))
        .unwrap();
    let items = page["items"].as_array().unwrap();
    assert!(
        !items.is_empty() && page["more"] == true,
        "{}",
        page["more"]
    );
    assert!(
        items
            .iter()
            .all(|r| r["detail"].as_str().unwrap().len() == 16_000)
    );
    assert_eq!(page["total"], 100);
    // And the whole queue is reachable by walking.
    let (mut seen, mut next) = (0, 0u64);
    loop {
        let p = socket
            .call(
                "request.list",
                json!({"status": "pending", "offset": next, "limit": 20}),
            )
            .unwrap();
        seen += p["items"].as_array().unwrap().len();
        if p["more"] == false {
            break;
        }
        next = p["next"].as_u64().unwrap();
    }
    assert_eq!(seen, 100);
}

/// The local backend of the window (`Runtime::call_within_class`) answers like the socket.
#[test]
fn the_local_call_path_applies_the_same_class() {
    let rt = big_runtime();
    let e = rt.call_within_class("task.list", json!({})).unwrap_err();
    assert_eq!(e.code, "too_large");
    assert!(
        rt.call_within_class("task.list", json!({"limit": 10}))
            .is_ok()
    );
}

/// `request.list` refuses a status it does not know (it used to answer `[]`) and filters the
/// real ones.
#[test]
fn request_list_filters_by_a_known_status_and_refuses_others() {
    let rt = Runtime::new();
    let mut ids = vec![];
    for i in 0..3 {
        let r = rt
            .call(
                "request.create",
                json!({"kind": "approve", "title": format!("r{i}"), "detail": "d"}),
            )
            .unwrap();
        ids.push(r["id"].clone());
    }
    rt.call("request.answer", json!({"id": ids[0], "approve": true}))
        .unwrap();
    let count = |status: &str| {
        rt.call("request.list", json!({"status": status}))
            .unwrap()
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!((count("pending"), count("answered")), (2, 1));
    assert_eq!((count("expired"), count("cancelled")), (0, 0));
    let e = rt
        .call("request.list", json!({"status": "bogus"}))
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
}

/// Tab and workspace names are at most 128 bytes without control characters wherever they enter,
/// so a listing of tabs cannot be made `too_large` by naming them.
#[test]
fn tab_and_workspace_names_are_capped_everywhere_they_enter() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let long = "n".repeat(129);
    let argv = json!(["/bin/sh", "-c", "sleep 30"]);
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "name": "ok", "argv": argv}),
        )
        .unwrap()["tab"]
        .as_str()
        .unwrap()
        .to_string();
    let code = |r: Result<Value, seyal_protocol::ErrorBody>| r.unwrap_err().code;
    assert_eq!(
        code(rt.call("tab.rename", json!({"tab": tab, "name": long}))),
        "invalid_params"
    );
    assert_eq!(
        code(rt.call(
            "tab.create",
            json!({"workspace": ws, "name": long, "argv": argv})
        )),
        "invalid_params"
    );
    assert_eq!(
        code(rt.call("workspace.create", json!({"name": long}))),
        "invalid_params"
    );
    assert_eq!(
        code(rt.call("tab.rename", json!({"tab": tab, "name": "bad\nname"}))),
        "invalid_params"
    );
    // The longest allowed name works, and the tab list and layout stay small.
    rt.call("tab.rename", json!({"tab": tab, "name": "n".repeat(128)}))
        .unwrap();
    assert!(rt.call("layout.get", json!({})).unwrap().to_string().len() < 64 * 1024);
}

/// Every place a name or title enters is held to its limit: break-out and workspace rename (the
/// two the first test did not reach) and pane titles; a refused tab name starts nothing.
#[test]
fn break_out_workspace_rename_and_pane_titles_are_limited_and_a_refused_tab_starts_nothing() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let argv = json!(["/bin/sh", "-c", "sleep 30"]);
    let t = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "name": "t", "argv": argv}),
        )
        .unwrap();
    let pane = t["pane"].as_str().unwrap().to_string();
    let second = rt
        .call(
            "pane.split",
            json!({"pane": pane, "dir": "right", "argv": argv}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_string();
    let code = |r: Result<Value, seyal_protocol::ErrorBody>| r.unwrap_err().code;
    // Break-out: a long name is refused while the same call with a good name works.
    assert_eq!(
        code(rt.call(
            "pane.break_out",
            json!({"pane": second, "name": "n".repeat(129)})
        )),
        "invalid_params"
    );
    rt.call("pane.break_out", json!({"pane": second, "name": "ok"}))
        .unwrap();
    assert_eq!(
        code(rt.call(
            "workspace.rename",
            json!({"workspace": ws, "name": "n".repeat(129)})
        )),
        "invalid_params"
    );
    // Pane titles: 256 bytes at most, no control characters.
    assert_eq!(
        code(rt.call(
            "pane.title",
            json!({"pane": pane, "title": "t".repeat(257)})
        )),
        "invalid_params"
    );
    assert_eq!(
        code(rt.call("pane.title", json!({"pane": pane, "title": "a\u{7}b"}))),
        "invalid_params"
    );
    rt.call(
        "pane.title",
        json!({"pane": pane, "title": "t".repeat(256)}),
    )
    .unwrap();
    // A tab refused for its name has not started its program.
    let before = rt
        .events_after(0, std::time::Duration::ZERO)
        .iter()
        .filter(|e| e.kind == "session.created")
        .count();
    assert_eq!(
        code(rt.call(
            "tab.create",
            json!({"workspace": ws, "name": "n".repeat(129), "argv": argv})
        )),
        "invalid_params"
    );
    let after = rt
        .events_after(0, std::time::Duration::ZERO)
        .iter()
        .filter(|e| e.kind == "session.created")
        .count();
    assert_eq!(before, after, "a session was started for a refused tab");
}

/// A layout written before the limits existed (or edited by hand) loads with its names and titles
/// shortened, so it is readable again.
#[test]
fn a_persisted_over_long_name_or_title_loads_shortened() {
    let d = common::unique_dir("paging-clamp");
    let file = d.join("layout.json");
    {
        let rt = Runtime::with_state(Some(file.clone()));
        let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
            .as_str()
            .unwrap()
            .to_string();
        let t = rt
            .call(
                "tab.create",
                json!({"workspace": ws, "name": "t", "argv": ["/bin/sh", "-c", "sleep 30"]}),
            )
            .unwrap();
        rt.call("pane.title", json!({"pane": t["pane"], "title": "short"}))
            .unwrap();
    }
    let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    v["model"]["workspaces"][0]["tabs"][0]["name"] = json!("x".repeat(300));
    v["model"]["workspaces"][0]["name"] = json!("é".repeat(200));
    v["model"]["panes"][0]["title_override"] = json!("y".repeat(400));
    std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    let rt = Runtime::with_state(Some(file));
    let m = rt.call("layout.get", json!({})).unwrap();
    let tab = m["model"]["workspaces"][0]["tabs"][0]["name"]
        .as_str()
        .unwrap();
    assert_eq!(tab.len(), 128);
    let ws = m["model"]["workspaces"][0]["name"].as_str().unwrap();
    assert!(
        ws.len() <= 128 && ws.chars().all(|c| c == 'é'),
        "{}",
        ws.len()
    );
    assert_eq!(
        m["model"]["panes"][0]["title_override"]
            .as_str()
            .unwrap()
            .len(),
        256
    );
}

/// NEW-5: `call_listing` (what a bare `seyalctl task.list` uses) returns the whole listing past
/// the size where the plain call is `too_large`, over the socket and in process, and leaves
/// explicit paging and actions that do not page alone.
#[test]
fn a_listing_too_large_for_one_reply_is_walked_page_by_page() {
    let rt = big_runtime();
    let mut socket = serve(rt.clone());
    let mut local = Embedded(rt);
    for c in [&mut socket as &mut dyn Calls, &mut local as &mut dyn Calls] {
        let e = c.call("task.list", json!({})).unwrap_err().to_string();
        assert!(e.contains("too_large"), "{e}");
        let all = c.call_listing("task.list", json!({})).unwrap();
        assert_eq!(all.as_array().map(Vec::len), Some(2000));
        // Explicit paging is passed through, as one page.
        let one = c.call_listing("task.list", json!({"limit": 3})).unwrap();
        assert_eq!(one["items"].as_array().map(Vec::len), Some(3));
        assert_eq!(one["more"], true);
        // An error that is not about size is untouched.
        let e = c
            .call_listing("task.get", json!({"id": "t99999"}))
            .unwrap_err()
            .to_string();
        assert!(e.contains("not_found"), "{e}");
    }
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// #58: git holds the checkpoints, so their number has no cap in Seyal; the listing pages like the
/// work listings, and without paging params it answers the bare array as before.
#[test]
fn checkpoint_list_pages_and_keeps_its_bare_array_without_paging_params() {
    let rt = Runtime::new();
    let d = common::unique_dir("cp-paging");
    git(&d, &["init", "-q", "--template=", "-b", "main"]);
    git(&d, &["config", "user.name", "t"]);
    git(&d, &["config", "user.email", "t@t"]);
    std::fs::write(d.join("a.txt"), "1\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-qm", "init"]);
    for i in 0..3 {
        std::fs::write(d.join("a.txt"), format!("{i}\n")).unwrap();
        rt.call(
            "checkpoint.create",
            json!({"path": d, "label": format!("c{i}")}),
        )
        .unwrap();
    }
    let all = rt.call("checkpoint.list", json!({"path": d})).unwrap();
    assert_eq!(all.as_array().map(Vec::len), Some(3), "{all}");
    let first = rt
        .call("checkpoint.list", json!({"path": d, "limit": 2}))
        .unwrap();
    assert_eq!(
        (&first["total"], &first["more"], &first["next"]),
        (&json!(3), &json!(true), &json!(2)),
        "{first}"
    );
    let rest = rt
        .call("checkpoint.list", json!({"path": d, "offset": 2}))
        .unwrap();
    assert_eq!(rest["more"], false, "{rest}");
    let mut walked: Vec<Value> = first["items"].as_array().unwrap().clone();
    walked.extend(rest["items"].as_array().unwrap().iter().cloned());
    assert_eq!(Value::Array(walked), all);
    // The client walks it whole when no page is asked for.
    let mut c = serve(rt);
    let collected = c
        .call_listing("checkpoint.list", json!({"path": d}))
        .unwrap();
    assert_eq!(collected, all);
}

/// #58: at most `MAX_STAGED` plugins are staged. One more is refused before its approval request
/// exists; a new revision of a staged one still replaces it; the listing pages.
#[test]
fn plugin_staging_is_capped_before_any_request_and_the_listing_pages() {
    use seyal_core::plugins::MAX_STAGED;
    let rt = Runtime::new();
    let stage = |name: &str, version: &str| {
        rt.call(
            "plugin.stage",
            json!({"manifest": {"name": name, "version": version,
                "actions": [{"name": "a", "description": "d", "argv": ["/bin/true"], "scope": "read"}]}}),
        )
    };
    for i in 0..MAX_STAGED {
        stage(&format!("p{i}"), "1").unwrap();
    }
    let pending = |rt: &Arc<Runtime>| {
        rt.call("request.list", json!({"limit": 1})).unwrap()["total"]
            .as_u64()
            .unwrap()
    };
    let before = pending(&rt);
    let e = stage("one-too-many", "1").unwrap_err();
    assert_eq!(e.code, "busy", "{e:?}");
    assert_eq!(pending(&rt), before, "a refused stage created no request");
    stage("p0", "2").unwrap();
    let all = rt.call("plugin.list", json!({})).unwrap();
    assert_eq!(all.as_array().map(Vec::len), Some(MAX_STAGED));
    let page = rt.call("plugin.list", json!({"limit": 10})).unwrap();
    assert_eq!(
        (&page["total"], &page["more"]),
        (&json!(MAX_STAGED), &json!(true)),
        "{page}"
    );
    // Removing one makes room again.
    rt.call("plugin.remove", json!({"name": "p1"})).unwrap();
    stage("one-too-many", "1").unwrap();
}
