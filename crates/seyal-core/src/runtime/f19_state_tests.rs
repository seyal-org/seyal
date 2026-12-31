//! F19 architecture review: session id reservation (ARCH-F19-06), layout id mark (-11), poisoned
//! stores (-08) and write-failure reporting (-10).

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use serde_json::{Value, json};

use super::Runtime;
use crate::sync::LockExt;

fn dir(name: &str) -> std::path::PathBuf {
    crate::test_support::unique_dir(name)
}

fn sleeper(rt: &Arc<Runtime>) -> Result<String, crate::proto::ErrorBody> {
    rt.call(
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    )
    .map(|v| v["session"].as_str().unwrap().to_string())
}

fn health(rt: &Arc<Runtime>) -> Value {
    rt.call("core.health", json!({})).unwrap()
}

#[test]
fn core_health_can_race_real_session_publication_with_rank_checks_enabled() {
    let rt = Runtime::new();
    let issued = rt
        .call(
            "token.issue",
            json!({"label": "race", "kind": "agent", "subject": "race", "scopes": ["read", "task", "control"], "ttl_secs": 600}),
        )
        .unwrap();
    let mut caller = crate::access::Caller::full();
    caller.scopes = vec!["read".into(), "task".into(), "control".into()];
    caller.token = Some(issued["token_id"].as_str().unwrap().to_string());
    let before = crate::lockrank::violations();
    let starter = {
        let rt = rt.clone();
        let caller = caller.clone();
        std::thread::spawn(move || {
            crate::access::with_caller(Some(caller), || {
                for _ in 0..8 {
                    let id = match sleeper(&rt) {
                        Ok(id) => id,
                        Err(error) => panic!("session start failed: {error}"),
                    };
                    assert!(rt.call("session.close", json!({"session": id})).is_ok());
                }
            });
        })
    };
    for _ in 0..32 {
        assert!(matches!(
            health(&rt)["status"].as_str(),
            Some("ok" | "degraded")
        ));
    }
    assert!(starter.join().is_ok());
    assert_eq!(crate::lockrank::violations(), before);
    let _report = rt.shutdown(std::time::Duration::from_secs(2));
}

fn mark(d: &std::path::Path) -> u64 {
    std::fs::read_to_string(d.join("session-hwm"))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

/// Panics on another thread while it holds the lock `hold` takes, which poisons it.
fn poison_with(hold: impl FnOnce() + Send) {
    std::thread::scope(|sc| {
        let _ = sc.spawn(hold).join();
    });
}

/// A mark written ahead covers the next few ids, and a restart (even without any cleanup)
/// resumes above everything that may have been issued.
#[test]
fn session_ids_are_reserved_in_blocks_and_never_reissued_after_a_crash() {
    let d = dir("f19-ids-block");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.next.locked().block = 4;
    let ids: Vec<String> = (0..5).map(|_| sleeper(&rt).unwrap()).collect();
    assert_eq!(ids, ["s1", "s2", "s3", "s4", "s5"]);
    // s1 reserved 1..=4 with one write; s5 reserved 5..=8.
    assert_eq!(mark(&d), 8);
    // A crash: no shutdown, no cleanup. The next run starts above the whole reserved block.
    drop(rt);
    let again = Runtime::with_state(Some(d.join("layout.json")));
    assert_eq!(sleeper(&again).unwrap(), "s9");
}

/// A full disk (here: a read-only directory) does not stop terminals while reserved ids remain;
/// creation fails closed only when the reservation cannot be extended.
#[test]
fn an_unwritable_state_directory_stops_creation_only_when_the_block_is_used_up() {
    let d = dir("f19-ids-ro");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.next.locked().block = 3;
    assert_eq!(sleeper(&rt).unwrap(), "s1"); // reserves s1..s3
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
    let second = sleeper(&rt);
    let third = sleeper(&rt);
    let fourth = sleeper(&rt);
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(second.unwrap(), "s2");
    assert_eq!(third.unwrap(), "s3");
    assert_eq!(fourth.unwrap_err().code, "unavailable");
    // Once writable again the reservation extends and the id was never skipped or reissued.
    assert_eq!(sleeper(&rt).unwrap(), "s4");
    assert_eq!(mark(&d), 6);
}

/// ARCH-F19-11 (#525): an id is not issued, nor its layout written, while its mark cannot be
/// written: the action is refused with `unavailable` and changes nothing.
#[test]
fn a_layout_id_is_not_issued_when_its_id_mark_could_not_be_written() {
    let d = dir("f19-layout-mark");
    let layout = d.join("layout.json");
    let rt = Runtime::with_state(Some(layout.clone()));
    // A directory where the mark file must go: the write fails, whatever the user.
    std::fs::create_dir(d.join("layout-id-hwm")).unwrap();
    let before = rt.call("layout.get", json!({})).unwrap()["model"].clone();
    let refused = rt
        .call("workspace.create", json!({"name": "one"}))
        .unwrap_err();
    assert_eq!(refused.code, "unavailable", "{}", refused.message);
    assert!(
        refused.message.contains("cannot record the layout id"),
        "{}",
        refused.message
    );
    assert_eq!(
        rt.call("layout.get", json!({})).unwrap()["model"],
        before,
        "a refused action changed the layout"
    );
    assert!(
        !layout.exists(),
        "the layout was written without a durable id mark"
    );
    // Repaired: the mark is written first, then the id issued and the layout saved.
    std::fs::remove_dir(d.join("layout-id-hwm")).unwrap();
    rt.call("workspace.create", json!({"name": "two"})).unwrap();
    let saved = std::fs::read_to_string(&layout).unwrap();
    assert!(
        !saved.contains("\"one\"") && saved.contains("\"two\""),
        "{saved}"
    );
    assert!(
        d.join("layout-id-hwm").is_file(),
        "the mark is written before the id is used"
    );
}

/// #525 baseline repro. On main (3a5111cf6) this run handed out w1, p2 and t3 while the mark could
/// not be written, crashed, and after the restart issued w1 again (a token limited to p2 could
/// then reach a different pane). Now no id is handed out without a durable mark: the creation is
/// refused, and the restarted service issues ids normally.
#[test]
fn a_layout_id_issued_while_its_mark_failed_is_never_reissued_after_restart() {
    let d = dir("f19-layout-reissue");
    let layout = d.join("layout.json");
    let rt = Runtime::with_state(Some(layout.clone()));
    // A directory where the mark file must go: every write of it fails.
    std::fs::create_dir(d.join("layout-id-hwm")).unwrap();
    let refused = rt
        .call("workspace.create", json!({"name": "one"}))
        .unwrap_err();
    assert_eq!(refused.code, "unavailable", "{}", refused.message);
    assert_eq!(
        rt.model.locked().id_mark(),
        0,
        "an id was issued without its mark"
    );
    // A crash: no shutdown. Repaired, the service starts again and ids start above any mark.
    drop(rt);
    std::fs::remove_dir(d.join("layout-id-hwm")).unwrap();
    let again = Runtime::with_state(Some(layout));
    let w = again
        .call("workspace.create", json!({"name": "two"}))
        .unwrap();
    let t = again
        .call(
            "tab.create",
            json!({"workspace": w["workspace"], "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    assert_eq!(
        (
            w["workspace"].as_str(),
            t["pane"].as_str(),
            t["tab"].as_str()
        ),
        (Some("w1"), Some("p2"), Some("t3")),
        "the first ids after the refusal (nothing was handed out before it)"
    );
}

fn frozen_stores(rt: &Arc<Runtime>) -> Vec<(String, String)> {
    health(rt)["frozen_stores"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["store"].as_str().unwrap().into(),
                f["reason"].as_str().unwrap().into(),
            )
        })
        .collect()
}

/// ARCH-F19-08: a lock a panic poisoned guards a possibly half-changed store. The tests poison
/// without calling `repair_poisoned_locks` (a panic outside `contain` never reaches it), then
/// make a change and check that the file did not move: the write side freezes on the poison.
#[test]
fn a_poisoned_settings_lock_is_never_written() {
    let d = dir("f19-poison-settings");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call(
        "settings.set",
        json!({"key": "activity.show_args", "value": true}),
    )
    .unwrap();
    let before = std::fs::read(d.join("settings.json")).unwrap();
    poison_with(|| {
        let _g = rt.settings.locked();
        panic!("interrupted mutation");
    });
    assert!(rt.settings.is_poisoned());
    rt.call(
        "settings.set",
        json!({"key": "activity.show_args", "value": false}),
    )
    .unwrap();
    assert_eq!(std::fs::read(d.join("settings.json")).unwrap(), before);
    assert!(
        frozen_stores(&rt).contains(&("settings".into(), "poisoned_lock".into())),
        "{}",
        health(&rt)
    );
    // Repair does not lift it: only a restart does.
    rt.repair_poisoned_locks();
    assert!(rt.settings.is_poisoned());
    rt.call(
        "settings.set",
        json!({"key": "activity.show_args", "value": true}),
    )
    .unwrap();
    assert_eq!(std::fs::read(d.join("settings.json")).unwrap(), before);
    assert_eq!(health(&rt)["status"], "degraded");
}

#[test]
fn poisoned_work_and_layout_are_never_written() {
    let d = dir("f19-poison-work");
    let layout = d.join("layout.json");
    let rt = Runtime::with_state(Some(layout.clone()));
    rt.call("task.create", json!({"title": "a"})).unwrap();
    rt.call("workspace.create", json!({"name": "w"})).unwrap();
    let work_before = std::fs::read(d.join("work/work.json")).unwrap();
    let layout_before = std::fs::read(&layout).unwrap();
    poison_with(|| {
        let _g = rt.work().locked();
        panic!("interrupted mutation");
    });
    poison_with(|| {
        let _g = rt.model.locked();
        panic!("interrupted mutation");
    });
    rt.call("task.create", json!({"title": "b"})).unwrap();
    rt.call("workspace.create", json!({"name": "x"})).unwrap();
    assert_eq!(
        std::fs::read(d.join("work/work.json")).unwrap(),
        work_before
    );
    assert_eq!(std::fs::read(&layout).unwrap(), layout_before);
    let frozen = frozen_stores(&rt);
    assert!(frozen.contains(&("work".into(), "poisoned_lock".into())));
    assert!(frozen.contains(&("layout".into(), "poisoned_lock".into())));
}

#[test]
fn a_poisoned_more_store_is_never_written() {
    let d = dir("f19-poison-more");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.more.save();
    let before = std::fs::read(d.join("more/core.json")).unwrap();
    poison_with(|| {
        let _g = rt.more.core.d.locked();
        panic!("interrupted mutation");
    });
    rt.more.save();
    assert_eq!(std::fs::read(d.join("more/core.json")).unwrap(), before);
    // The save itself froze the store (the data is the same here, so the flag is the evidence).
    assert!(rt.more.core.store.locked().frozen.is_some());
    assert!(frozen_stores(&rt).contains(&("more".into(), "poisoned_lock".into())));
}

#[test]
fn poisoned_hosts_and_keys_are_never_written() {
    let d = dir("f19-poison-hosts-keys");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    std::fs::create_dir_all(d.join("ext")).unwrap();
    // A sentinel a real save would replace (a save writes pretty JSON, `[]` here).
    std::fs::write(d.join("ext/hosts.json"), "[ ]\n").unwrap();
    rt.call(
        "keys.bind",
        json!({"chord": "cmd+shift+k", "action": "pane.zoom", "replace": true}),
    )
    .unwrap();
    let keys_before = std::fs::read(d.join("keybindings.json")).unwrap();
    poison_with(|| {
        let _g = rt.rx().hosts.locked();
        panic!("interrupted mutation");
    });
    poison_with(|| {
        let _g = rt.st.keys.locked();
        panic!("interrupted mutation");
    });
    rt.rx().save_hosts(&rt.rx().hosts.locked());
    assert_eq!(std::fs::read(d.join("ext/hosts.json")).unwrap(), b"[ ]\n");
    rt.call(
        "keys.bind",
        json!({"chord": "cmd+shift+j", "action": "pane.zoom", "replace": true}),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(d.join("keybindings.json")).unwrap(),
        keys_before
    );
    let frozen = frozen_stores(&rt);
    assert!(
        frozen.contains(&("hosts".into(), "poisoned_lock".into())),
        "{frozen:?}"
    );
    assert!(
        frozen.contains(&("keys".into(), "poisoned_lock".into())),
        "{frozen:?}"
    );
}

/// A thread that is half-way through changing `more` (holding its lock) while another saves: the
/// saver must not write what the first leaves behind when it panics.
#[test]
fn a_save_racing_a_panicking_change_to_more_writes_nothing() {
    use std::sync::mpsc::channel;
    let d = dir("f19-more-race");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.more.save();
    let before = std::fs::read(d.join("more/core.json")).unwrap();
    let (held_tx, held_rx) = channel::<()>();
    let (go_tx, go_rx) = channel::<()>();
    std::thread::scope(|sc| {
        let more = &rt.more;
        let a = sc.spawn(move || {
            let mut g = more.core.d.locked();
            let _ = held_tx.send(());
            let _ = go_rx.recv_timeout(std::time::Duration::from_secs(10));
            g.restore.next_record = 987_654_321;
            panic!("interrupted mutation");
        });
        held_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let b = sc.spawn(move || more.save());
        // B is on its way to (or waiting for) the lock A holds; let A change and panic.
        std::thread::sleep(std::time::Duration::from_millis(200));
        let _ = go_tx.send(());
        let _ = a.join();
        b.join().unwrap();
    });
    assert_eq!(std::fs::read(d.join("more/core.json")).unwrap(), before);
    assert!(rt.more.core.store.locked().frozen.is_some());
}

/// A save that failed earlier is retried by the timer; a store poisoned in between must not be
/// written by that retry.
#[test]
fn the_retry_does_not_write_a_work_store_poisoned_after_its_save_failed() {
    let d = dir("f19-retry-poison");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("task.create", json!({"title": "a"})).unwrap();
    let wf = d.join("work").join("work.json");
    std::fs::remove_file(&wf).unwrap();
    std::fs::create_dir(&wf).unwrap();
    rt.call("task.create", json!({"title": "b"})).unwrap(); // the save fails: memory is ahead
    assert!(rt.work().locked().store.write_error.is_some());
    poison_with(|| {
        let mut g = rt.work().locked();
        g.id("halfprefix");
        panic!("interrupted mutation");
    });
    std::fs::remove_dir(&wf).unwrap();
    rt.retry_failed_saves();
    assert!(
        !wf.exists(),
        "the retry wrote a possibly half-changed store"
    );
}

#[test]
fn privacy_delete_does_not_write_a_poisoned_work_store() {
    let d = dir("f19-privacy-poison");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("task.create", json!({"title": "a"})).unwrap();
    let wf = d.join("work").join("work.json");
    let before = std::fs::read(&wf).unwrap();
    poison_with(|| {
        let mut g = rt.work().locked();
        g.id("halfprefix");
        panic!("interrupted mutation");
    });
    let _ = rt.call(
        "privacy.delete",
        json!({"what": ["tasks"], "confirm": "delete"}),
    );
    assert_eq!(std::fs::read(&wf).unwrap(), before);
}

/// Repair clears the poison of the non-persisted tables only: for a persisted store the poison
/// is what keeps it frozen until a restart.
#[test]
fn repair_leaves_the_poison_of_every_persisted_store() {
    let d = dir("f19-repair-keeps");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    poison_with(|| {
        let _g = rt.settings.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.work().locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.model.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.more.core.d.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.rx().hosts.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.st.keys.locked();
        panic!("x");
    });
    rt.repair_poisoned_locks();
    assert!(rt.settings.is_poisoned() && rt.work().is_poisoned() && rt.model.is_poisoned());
    assert!(
        rt.more.core.d.is_poisoned() && rt.rx().hosts.is_poisoned() && rt.st.keys.is_poisoned()
    );
}

/// ARCH-F19-10: failed writes of the smaller files show in `core.health.write_failures`, and a
/// failed settings or work save is written again by the retry.
#[test]
fn failed_writes_of_hosts_keys_and_the_capture_index_are_reported() {
    let d = dir("f19-write-failures");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    // The remote state loads on first use: load it before the files are blocked.
    rt.rx();
    // Directories where the files must go make every write fail, whatever the user.
    std::fs::create_dir_all(d.join("ext").join("hosts.json")).unwrap();
    rt.rx().save_hosts(&rt.rx().hosts.locked());
    let h = health(&rt);
    let stores: Vec<&str> = h["write_failures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["store"].as_str().unwrap())
        .collect();
    assert!(stores.contains(&"hosts"), "{h}");
    assert_eq!(h["status"], "degraded");
    std::fs::remove_dir(d.join("ext").join("hosts.json")).unwrap();
    rt.rx().save_hosts(&rt.rx().hosts.locked());
    assert!(!health(&rt)["write_failures"].to_string().contains("hosts"));

    // The capture index and keys record through the same channel.
    let err = std::io::Error::from(std::io::ErrorKind::StorageFull);
    rt.st.note_side_write("capture_index", &Err(err));
    assert!(
        health(&rt)["write_failures"]
            .to_string()
            .contains("capture_index")
    );
    rt.st.note_side_write("capture_index", &Ok(()));
    assert!(
        !health(&rt)["write_failures"]
            .to_string()
            .contains("capture_index")
    );
    rt.st.keys.locked().write_error = Some("PermissionDenied".into());
    assert!(health(&rt)["write_failures"].to_string().contains("keys"));
}

#[test]
fn failed_settings_and_work_saves_are_retried() {
    let d = dir("f19-retry");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("task.create", json!({"title": "a"})).unwrap();
    // Make both saves fail: a directory in the place of the files.
    let (sf, wf) = (d.join("settings.json"), d.join("work").join("work.json"));
    let _ = std::fs::remove_file(&sf);
    let _ = std::fs::remove_file(&wf);
    std::fs::create_dir(&sf).unwrap();
    std::fs::create_dir(&wf).unwrap();
    rt.call(
        "settings.set",
        json!({"key": "activity.show_args", "value": true}),
    )
    .unwrap();
    rt.call("task.create", json!({"title": "b"})).unwrap();
    let h = health(&rt);
    let failing = h["write_failures"].to_string();
    assert!(
        failing.contains("settings") && failing.contains("work"),
        "{h}"
    );
    std::fs::remove_dir(&sf).unwrap();
    std::fs::remove_dir(&wf).unwrap();
    rt.retry_failed_saves();
    assert!(sf.is_file() && wf.is_file(), "the retry did not write");
    assert!(std::fs::read_to_string(&wf).unwrap().contains("\"b\""));
    assert_eq!(health(&rt)["write_failures"], json!([]));
}

fn told(rt: &Arc<Runtime>) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = rt
        .events_after(0, std::time::Duration::ZERO)
        .into_iter()
        .filter(|e| e.kind == "store.frozen_change_dropped")
        .map(|e| {
            (
                e.data["store"].as_str().unwrap_or("").to_string(),
                e.data["reason"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    v.sort();
    v
}

/// A poisoned (so frozen) store that drops a change raises the one-time event like any frozen
/// store: `more`, hosts and keys each had a path that froze without noting the drop.
#[test]
fn poisoned_more_hosts_and_keys_announce_their_dropped_changes() {
    let d = dir("f19-poison-events");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    // The saved hosts are the Remote pack's: they are loaded, and can be lost, once it is used.
    rt.call("host.list", json!({})).unwrap();
    poison_with(|| {
        let _g = rt.more.core.d.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.rx().hosts.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.st.keys.locked();
        panic!("x");
    });
    rt.more.save();
    rt.rx().save_hosts(&rt.rx().hosts.locked());
    rt.call(
        "keys.bind",
        json!({"chord": "cmd+shift+k", "action": "pane.zoom", "replace": true}),
    )
    .unwrap();
    rt.retry_failed_saves();
    rt.retry_failed_saves();
    let got = told(&rt);
    let stores: Vec<&str> = got.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(stores, ["hosts", "keys", "more"], "{got:?}");
    assert!(got.iter().all(|(_, why)| why == "poisoned_lock"), "{got:?}");
}

/// A layout frozen by a poisoned model whose id mark can no longer be written still announces
/// the change it dropped (a change that needs no new id: one that does is refused, #525).
#[test]
fn a_dropped_layout_change_is_announced_even_when_the_id_mark_fails() {
    let d = dir("f19-poison-layout-event");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"].clone();
    poison_with(|| {
        let _g = rt.model.locked();
        panic!("x");
    });
    std::fs::remove_file(d.join("layout-id-hwm")).unwrap();
    std::fs::create_dir(d.join("layout-id-hwm")).unwrap();
    rt.call(
        "workspace.collapse",
        json!({"workspace": ws, "collapsed": true}),
    )
    .unwrap();
    rt.retry_failed_saves();
    assert_eq!(
        told(&rt),
        [("layout".to_string(), "poisoned_lock".to_string())]
    );
}

/// `privacy.delete` must not claim data was deleted from a store that could not write: the
/// frozen stores are reported in `failed`, never in `deleted`.
#[test]
fn privacy_delete_reports_frozen_stores_as_failed() {
    let d = dir("f19-privacy-failed");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("task.create", json!({"title": "secret-title"}))
        .unwrap();
    rt.call(
        "settings.set",
        json!({"key": "activity.show_args", "value": true}),
    )
    .unwrap();
    let wf = d.join("work").join("work.json");
    poison_with(|| {
        let _g = rt.work().locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.settings.locked();
        panic!("x");
    });
    let r = rt
        .call(
            "privacy.delete",
            json!({"what": ["tasks", "settings"], "confirm": "delete"}),
        )
        .unwrap();
    assert_eq!(r["deleted"], json!([]), "{r}");
    assert_eq!(r["complete"], false);
    let failed = r["failed"].to_string();
    assert!(
        failed.contains("tasks") && failed.contains("settings"),
        "{r}"
    );
    assert!(failed.contains("unchanged until restart"), "{r}");
    assert!(
        std::fs::read_to_string(&wf)
            .unwrap()
            .contains("secret-title")
    );
}

/// A layout edit applied before a handoff froze the layout, whose write was dropped by it, is
/// not acknowledged: it replies `outcome_uncertain`.
#[test]
fn a_layout_edit_whose_write_a_handoff_dropped_is_not_acknowledged() {
    use std::sync::atomic::Ordering::SeqCst;
    let d = dir("f19-layout-handoff-race");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    // A layout write is in progress (held), so the edit below waits for the write lock.
    rt.save_hold.store(true, SeqCst);
    let holder = {
        let rt = rt.clone();
        std::thread::spawn(move || rt.save_layout())
    };
    let t = std::time::Instant::now();
    while !rt.save_entered.load(SeqCst) {
        assert!(
            t.elapsed() < std::time::Duration::from_secs(60),
            "no write started"
        );
        std::thread::yield_now();
    }
    let edit = {
        let rt = rt.clone();
        std::thread::spawn(move || rt.call("workspace.create", json!({"name": "w"})))
    };
    while rt.model.locked().workspaces.is_empty() {
        assert!(
            t.elapsed() < std::time::Duration::from_secs(60),
            "the edit never applied"
        );
        std::thread::yield_now();
    }
    // The handoff lands while the edit waits for its write.
    rt.st.persist.locked().frozen = Some(super::HANDED_OFF.into());
    rt.save_hold.store(false, SeqCst);
    holder.join().unwrap();
    let e = edit.join().unwrap().unwrap_err();
    assert_eq!(e.code, "outcome_uncertain", "{e:?}");
}

/// A session create that passed the entry check and then waited for the id lock does not write
/// a session id mark once the state has been handed off.
#[test]
fn a_session_create_waiting_for_the_id_lock_does_not_write_a_mark_after_a_handoff() {
    let d = dir("f19-session-mark-handoff");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let ids = rt.next.locked();
    let create = {
        let rt = rt.clone();
        std::thread::spawn(move || {
            rt.call(
                "session.create",
                json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
            )
        })
    };
    // Lets the thread get to the id lock (a lower bound; if it is slower the entry check
    // refuses it just the same).
    let t = std::time::Instant::now();
    while t.elapsed() < std::time::Duration::from_millis(300) {
        std::thread::yield_now();
    }
    let before = std::fs::read(d.join(super::SESSION_HWM)).ok();
    rt.release_state_lock();
    drop(ids);
    let e = create.join().unwrap().unwrap_err();
    assert_eq!(e.code, "unavailable", "{e:?}");
    assert_eq!(std::fs::read(d.join(super::SESSION_HWM)).ok(), before);
    assert!(rt.sessions.locked().is_empty());
}

/// A write the disk refuses (here a directory that cannot take a new file; a full disk fails the
/// same way) is not reported as saved: the reply says `persisted:false`, `core.health` lists the
/// failure, and the retry writes it once the disk takes it again.
#[cfg(unix)]
#[test]
fn a_refused_more_write_is_reported_and_retried() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("f19-more-refused");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.more.save();
    let more = d.join("more");
    let set = |p: &str| {
        rt.call(
            "clipboard.policy",
            json!({"set": {"default": {"read": p, "write": "deny"}}}),
        )
        .unwrap()
    };
    std::fs::set_permissions(&more, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::File::create(more.join("probe")).is_ok() {
        // Running as a user the mode does not bind (root): nothing to provoke.
        std::fs::set_permissions(&more, std::fs::Permissions::from_mode(0o700)).unwrap();
        return;
    }
    let r = set("allow");
    assert_eq!(r["persisted"], false, "{r}");
    let h = health(&rt);
    assert!(
        h["write_failures"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["store"] == "more"),
        "{h}"
    );
    std::fs::set_permissions(&more, std::fs::Permissions::from_mode(0o700)).unwrap();
    rt.retry_failed_saves();
    let on_disk: serde_json::Value =
        serde_json::from_slice(&std::fs::read(more.join("core.json")).unwrap()).unwrap();
    assert_eq!(
        on_disk["data"]["shared"]["clipboard"]["default"]["read"],
        "allow"
    );
    assert!(set("allow").get("persisted").is_none());
}

/// A change to the key bindings, the redaction patterns or an attachment that the disk refuses
/// (a full disk is simulated by a directory where the file must go) is reported as not saved, and
/// a good write afterwards clears the report.
#[test]
fn a_refused_write_of_keys_privacy_or_an_attachment_is_not_acknowledged() {
    let d = dir("f19-unsaved");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    // Key bindings: the reply says so and `core.health` shows it.
    std::fs::create_dir_all(d.join("keybindings.json")).unwrap();
    let r = rt
        .call(
            "keys.bind",
            json!({"chord": "ctrl+alt+9", "action": "pane.zoom"}),
        )
        .unwrap();
    assert_eq!(r["persisted"], false, "{r}");
    assert!(health(&rt)["write_failures"].to_string().contains("keys"));
    std::fs::remove_dir(d.join("keybindings.json")).unwrap();
    let r = rt
        .call(
            "keys.bind",
            json!({"chord": "ctrl+alt+8", "action": "pane.zoom"}),
        )
        .unwrap();
    assert!(r.get("persisted").is_none(), "{r}");
    assert!(!health(&rt)["write_failures"].to_string().contains("keys"));
    // Redaction patterns: refused, nothing applied, shown in the health report.
    std::fs::create_dir_all(d.join("privacy.json")).unwrap();
    let e = rt
        .call("privacy.config", json!({"redact": ["hunter2-secret"]}))
        .unwrap_err();
    assert_eq!(e.code, "internal", "{}", e.message);
    assert!(
        health(&rt)["write_failures"]
            .to_string()
            .contains("privacy")
    );
    std::fs::remove_dir(d.join("privacy.json")).unwrap();
    rt.call("privacy.config", json!({"redact": ["hunter2-secret"]}))
        .unwrap();
    assert!(
        !health(&rt)["write_failures"]
            .to_string()
            .contains("privacy")
    );
    assert!(
        std::fs::read_to_string(d.join("privacy.json"))
            .unwrap()
            .contains("hunter2-secret")
    );
    // An attachment blob: refused, no record.
    let hash = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"; // "hello"
    let blobs = d.join("work").join("blobs");
    std::fs::create_dir_all(blobs.join(hash)).unwrap();
    let e = rt
        .call(
            "attachment.put",
            json!({"name": "n.txt", "media_type": "text/plain", "data": "aGVsbG8="}),
        )
        .unwrap_err();
    assert_eq!(e.code, "io_failed", "{}", e.message);
    assert!(
        !rt.call("attachment.list", json!({}))
            .unwrap()
            .to_string()
            .contains(hash)
    );
}

/// FLT-01: a layout, saved-host or key-binding change the disk refused says `persisted:false`
/// and is written again by the retry, without another change.
#[test]
fn layout_hosts_and_keys_changes_the_disk_refused_are_reported_and_retried() {
    let d = dir("flt01-retry");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("workspace.create", json!({"name": "first"}))
        .unwrap();
    rt.rx(); // load the remote state before its file is blocked
    let (lf, hf, kf) = (
        d.join("layout.json"),
        d.join("ext").join("hosts.json"),
        d.join("keybindings.json"),
    );
    for f in [&lf, &hf, &kf] {
        let _ = std::fs::remove_file(f);
        std::fs::create_dir_all(f).unwrap();
    }
    let w = rt
        .call("workspace.create", json!({"name": "second"}))
        .unwrap();
    assert_eq!(w["persisted"], false, "layout: {w}");
    let h = rt
        .call("host.add", json!({"label": "a", "host": "a.example"}))
        .unwrap();
    assert_eq!(h["persisted"], false, "hosts: {h}");
    let k = rt
        .call(
            "keys.bind",
            json!({"chord": "ctrl+alt+7", "action": "pane.zoom"}),
        )
        .unwrap();
    assert_eq!(k["persisted"], false, "keys: {k}");
    for f in [&lf, &hf, &kf] {
        std::fs::remove_dir(f).unwrap();
    }
    rt.retry_failed_saves();
    assert!(
        std::fs::read_to_string(&lf).unwrap().contains("second"),
        "layout not rewritten"
    );
    assert!(std::fs::read_to_string(&hf).unwrap().contains("a.example"));
    assert!(std::fs::read_to_string(&kf).unwrap().contains("ctrl+alt+7"));
    assert_eq!(health(&rt)["write_failures"], json!([]));
}

/// FXR-04: `privacy.delete` also removes the backups, set-aside files and the last-good snapshot
/// kept beside a store, and leaves unrelated files alone.
#[test]
fn privacy_delete_removes_backups_and_set_aside_copies() {
    let d = dir("fxr04-delete");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let copies = [
        "settings.json.v0.bak",
        "settings.json.corrupt-1-0",
        "keybindings.json.v0.bak",
        "layout.json.v1.bak",
        "layout.json.prev",
        "layout.json.corrupt-2-0",
    ];
    for c in copies {
        std::fs::write(d.join(c), "old secret").unwrap();
    }
    std::fs::write(d.join("layout.json.vx.bak"), "not ours").unwrap();
    let r = rt
        .call(
            "privacy.delete",
            json!({"what": ["settings", "layout", "keybindings"], "confirm": "delete"}),
        )
        .unwrap();
    assert_eq!(r["complete"], true, "{r}");
    for c in copies {
        assert!(!d.join(c).exists(), "{c} was left behind");
    }
    assert!(d.join("layout.json.vx.bak").exists());
}

fn aside_names(d: &std::path::Path, stem: &str) -> Vec<String> {
    std::fs::read_dir(d)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(stem) && n.contains(".corrupt-"))
        .collect()
}

/// REL-03: `privacy.json` and `keybindings.json` use the versioned, durable store. A file from
/// before the envelope loads and is kept as `.v0.bak`; a save writes the envelope.
#[test]
fn privacy_and_keys_read_the_legacy_format_and_save_the_envelope() {
    let d = dir("rel03-legacy");
    std::fs::write(d.join("privacy.json"), r#"["hunter2-secret"]"#).unwrap();
    let legacy_key = json!([{"context": "global", "chord": "ctrl+alt+z",
        "binding": {"action": "pane.zoom", "params": null, "repeat": false}}]);
    std::fs::write(d.join("keybindings.json"), legacy_key.to_string()).unwrap();
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    assert_eq!(rt.redactions(), vec!["hunter2-secret".to_string()]);
    assert!(d.join("privacy.json.v0.bak").exists());
    assert!(d.join("keybindings.json.v0.bak").exists());
    assert!(
        rt.st.keys.locked().user.len() == 1,
        "the legacy binding loads"
    );
    rt.call(
        "privacy.config",
        json!({"redact": ["hunter2-secret", "other-one"]}),
    )
    .unwrap();
    rt.call(
        "keys.bind",
        json!({"chord": "cmd+shift+j", "action": "pane.zoom", "replace": true}),
    )
    .unwrap();
    for (f, n) in [("privacy.json", 2), ("keybindings.json", 2)] {
        let v: Value = serde_json::from_slice(&std::fs::read(d.join(f)).unwrap()).unwrap();
        assert_eq!(v["store_schema"], 1, "{f}");
        assert_eq!(v["data"].as_array().unwrap().len(), n, "{f}");
    }
    // A fresh start reads the envelope back.
    drop(rt);
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    assert_eq!(rt.redactions().len(), 2);
    assert_eq!(rt.st.keys.locked().user.len(), 2);
    assert_eq!(health(&rt)["status"], "ok", "{}", health(&rt));
}

/// REL-03: a truncated file is set aside whole, reported by `core.health`, and the empty start
/// does not overwrite it; a file from a newer build freezes the store instead.
#[test]
fn damaged_privacy_and_keys_files_are_set_aside_and_reported() {
    let d = dir("rel03-damaged");
    std::fs::write(d.join("privacy.json"), r#"{"store_schema":1,"data":["abc"#).unwrap();
    std::fs::write(d.join("keybindings.json"), r#"[{"context":"glo"#).unwrap();
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    assert!(rt.redactions().is_empty());
    assert!(!d.join("privacy.json").exists() && !d.join("keybindings.json").exists());
    assert_eq!(aside_names(&d, "privacy.json").len(), 1);
    assert_eq!(aside_names(&d, "keybindings.json").len(), 1);
    let h = health(&rt);
    assert_eq!(h["status"], "degraded");
    let q = h["quarantined"].to_string();
    assert!(
        q.contains("privacy.json") && q.contains("keybindings.json"),
        "{q}"
    );

    // A successful `privacy.config` makes the patterns active again: the note goes.
    rt.call("privacy.config", json!({"redact": ["fresh-pattern"]}))
        .unwrap();
    assert!(health(&rt)["privacy_note"].is_null());

    let d = dir("rel03-newer");
    let newer = r#"{"store_schema":99,"saved_by":"x","data":["abcd"]}"#;
    std::fs::write(d.join("privacy.json"), newer).unwrap();
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let e = rt
        .call("privacy.config", json!({"redact": ["wxyz-new"]}))
        .unwrap_err();
    assert_eq!(e.code, "store_frozen");
    assert_eq!(
        std::fs::read_to_string(d.join("privacy.json")).unwrap(),
        newer
    );
    assert!(frozen_stores(&rt).contains(&("privacy".into(), "newer_format".into())));
}

/// REL-03: `state.rollback` puts the bare v0 file back for an older build and freezes saving, so
/// neither store replaces it again before the restart.
#[test]
fn privacy_and_keys_roll_back_to_the_bare_file() {
    let d = dir("rel03-rollback");
    let legacy_privacy = r#"["hunter2-secret"]"#;
    let legacy_keys = json!([{"context": "global", "chord": "ctrl+alt+z",
        "binding": {"action": "pane.zoom", "params": null, "repeat": false}}])
    .to_string();
    std::fs::write(d.join("privacy.json"), legacy_privacy).unwrap();
    std::fs::write(d.join("keybindings.json"), &legacy_keys).unwrap();
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call(
        "privacy.config",
        json!({"redact": ["hunter2-secret", "other-one"]}),
    )
    .unwrap();
    rt.call(
        "keys.bind",
        json!({"chord": "ctrl+alt+y", "action": "pane.zoom", "replace": true}),
    )
    .unwrap();
    for store in ["privacy", "keys"] {
        let r = rt.call("state.rollback", json!({"store": store})).unwrap();
        assert_eq!(r["restart_required"], true, "{store}");
    }
    assert_eq!(
        std::fs::read_to_string(d.join("privacy.json")).unwrap(),
        legacy_privacy
    );
    assert_eq!(
        std::fs::read_to_string(d.join("keybindings.json")).unwrap(),
        legacy_keys
    );
    // Frozen until restart: nothing replaces the restored files.
    let e = rt
        .call("privacy.config", json!({"redact": ["third-one"]}))
        .unwrap_err();
    assert_eq!(e.code, "store_frozen");
    rt.call(
        "keys.bind",
        json!({"chord": "ctrl+alt+x", "action": "pane.zoom", "replace": true}),
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("keybindings.json")).unwrap(),
        legacy_keys
    );
    let frozen = frozen_stores(&rt);
    assert!(
        frozen.contains(&("privacy".into(), "rolled_back".into())),
        "{frozen:?}"
    );
    assert!(
        frozen.contains(&("keys".into(), "rolled_back".into())),
        "{frozen:?}"
    );
    // The patterns in memory are still applied after a rollback: no "inactive" note.
    assert!(health(&rt)["privacy_note"].is_null());
    let info = rt.call("state.info", json!({})).unwrap();
    assert!(info["stores"]["keys"]["frozen"].is_string(), "{info}");
}

/// Directories are resolved with no lock held. What is saved from them never replaces a layout
/// change made afterwards.
#[test]
fn a_cwd_snapshot_never_overwrites_a_later_layout_change() {
    let d = dir("f19-cwd-order");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("pane.new", json!({})).unwrap();
    let pane = rt.model.locked().panes[0].clone();
    let session = rt.sessions.locked()[&pane.session].clone();
    let (snap, ticket) = rt
        .apply_cwds(&[(pane.id, session, "/moved".into())])
        .expect("the directory changed");
    rt.call("workspace.create", json!({"name": "made-later"}))
        .unwrap();
    rt.write_layout(snap, ticket);
    let saved = std::fs::read_to_string(d.join("layout.json")).unwrap();
    assert!(saved.contains("made-later"), "{saved}");
}

/// A pane given another session while its directory was being resolved does not get the old one's.
#[test]
fn a_cwd_is_not_applied_to_a_pane_whose_session_changed() {
    let d = dir("f19-cwd-session");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("pane.new", json!({})).unwrap();
    let pane = rt.model.locked().panes[0].clone();
    let old = rt.sessions.locked()[&pane.session].clone();
    rt.model.locked().panes[0].session = "s-replaced".into();
    assert!(
        rt.apply_cwds(&[(pane.id.clone(), old.clone(), "/old".into())])
            .is_none()
    );
    // The same id, now naming another session.
    let other = sleeper(&rt).unwrap();
    let new = rt.sessions.locked()[&other].clone();
    rt.sessions.locked().insert(pane.session.clone(), new);
    rt.model.locked().panes[0].session = pane.session;
    assert!(rt.apply_cwds(&[(pane.id, old, "/old".into())]).is_none());
    assert_ne!(rt.model.locked().panes[0].cwd.as_deref(), Some("/old"));
}
