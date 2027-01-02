//! Regression tests for what a review reproduced: a message typed although "sending" was not
//! written, erase that left removed text and let Undo bring it back, a rename during a send,
//! text left on disk with history off, and unsent rows lost at adoption.

use std::os::unix::fs::PermissionsExt;

use serde_json::json;

use super::FILE;
use crate::runtime::Runtime;
use crate::agents::{now_ms, team::Queued, waiting_store::SendClaim};

fn start(rt: &std::sync::Arc<Runtime>, name: &str, sink: &std::path::Path) -> String {
    let script = format!(
        "stty -echo; printf '> '; while IFS= read -r l; do printf '[%s]\\n' \"$l\" >> {}; printf '> '; done",
        sink.display()
    );
    let s = rt
        .call(
            "agent.start",
            json!({"name": name, "kind":"generic","argv":["/bin/sh","-c",script]}),
        )
        .unwrap();
    for _ in 0..200 {
        if let Ok(v) = rt.call("agent.get", json!({"agent":name}))
            && v["state"] == "idle"
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    s["session"].as_str().unwrap().to_owned()
}

fn push(rt: &Runtime, name: &str, sid: &str, text: &str, status: &'static str) -> u64 {
    rt.x_per(name, sid, |p| {
        let t = p.team();
        t.next_queue += 1;
        let id = t.next_queue;
        t.queue.push_back(Queued {
            id,
            grant: None,
            text: text.into(),
            queued_ms: now_ms(),
            delivered_ms: None,
            status,
        });
        id
    })
}

fn status(rt: &Runtime, name: &str, sid: &str, id: u64) -> Option<&'static str> {
    rt.x_per_of(name, sid, |p| {
        p.team().queue.iter().find(|q| q.id == id).map(|q| q.status)
    })
    .flatten()
}

fn typed(out: &std::path::Path) -> String {
    std::fs::read_to_string(out).unwrap_or_default()
}

fn not_root() -> bool {
    crate::platform::sys::uid() != 0
}

#[test]
fn rv2_a_message_is_not_typed_when_sending_could_not_be_written() {
    if !not_root() {
        return;
    }
    let dir = crate::test_support::unique_dir("rv2");
    let out = crate::test_support::unique_dir("rv2out").join("got");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let sid = start(&rt, "w", &out);
    let id = push(&rt, "w", &sid, "deploy it", "queued");
    assert!(rt.persist_waiting());
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    // The pump and Send Now both refuse to type: the disk would not say "sending".
    for _ in 0..3 {
        rt.pump_queues();
    }
    let refused = rt
        .call("agent.queue_send_now", json!({"agent":"w","id":id}))
        .unwrap_err();
    assert_eq!(refused.code, "persistence_unavailable");
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(typed(&out), "", "nothing was typed");
    assert_eq!(status(&rt, "w", &sid, id), Some("queued"), "it still waits");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(rt.persist_waiting());
    let done = rt.call("agent.queue_send_now", json!({"agent":"w","id":id}));
    assert!(done.is_ok(), "{done:?}");
    for _ in 0..50 {
        if typed(&out).contains("[deploy it]") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(typed(&out).matches("[deploy it]").count(), 1);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn rv3_erase_leaves_no_removed_text_and_undo_finds_nothing() {
    let dir = crate::test_support::unique_dir("rv3");
    let out = crate::test_support::unique_dir("rv3out").join("got");
    let file = dir.join(FILE);
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let sid = start(&rt, "w", &out);
    rt.x_per("w", &sid, |p| p.holder = Some("test".into()));
    let a = push(&rt, "w", &sid, "secret removed text", "queued");
    rt.call("agent.queue_remove", json!({"agent":"w","id":a}))
        .unwrap();
    let b = push(&rt, "w", &sid, "secret waiting text", "queued");
    let r = rt
        .call(
            "privacy.delete",
            json!({"what":[],"agent_tasks":true,"confirm":"delete"}),
        )
        .unwrap();
    assert_eq!(r["complete"], true);
    let list = rt
        .call("agent.queue_messages", json!({"agent":"w"}))
        .unwrap();
    assert!(list["items"].as_array().unwrap().is_empty(), "{list}");
    for id in [a, b] {
        let e = rt
            .call(
                "agent.queue_remove",
                json!({"agent":"w","id":id,"undo":true}),
            )
            .unwrap_err();
        assert_eq!(e.code, "not_found");
    }
    assert!(!file.exists() || !std::fs::read_to_string(&file).unwrap().contains("secret"));
    rt.x_per("w", &sid, |p| p.holder = None);
    for _ in 0..10 {
        rt.pump_queues();
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(typed(&out), "", "nothing, not even an empty line, was typed");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn rv6_an_empty_message_is_never_typed() {
    let dir = crate::test_support::unique_dir("rv6");
    let out = crate::test_support::unique_dir("rv6out").join("got");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let sid = start(&rt, "w", &out);
    rt.x_per("w", &sid, |p| p.holder = Some("test".into()));
    let id = push(&rt, "w", &sid, "", "queued");
    rt.x_per("w", &sid, |p| p.holder = None);
    for _ in 0..10 {
        rt.pump_queues();
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(typed(&out), "");
    assert_eq!(status(&rt, "w", &sid, id), Some("removed"));
    let e = rt
        .call("agent.queue_send_now", json!({"agent":"w","id":id}))
        .unwrap_err();
    assert_ne!(e.code, "");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn rv4_turning_history_off_erases_at_once_loads_nothing_and_says_it_is_not_kept() {
    let dir = crate::test_support::unique_dir("rv4");
    let path = dir.join("state.json");
    let file = dir.join(FILE);
    let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
    rt.x_team(|t| {
        t.waiting.add_unsent(
            "w",
            "s",
            &Queued {
                id: 1,
                grant: None,
                text: "private words".into(),
                queued_ms: now_ms(),
                delivered_ms: None,
                status: "queued",
            },
        )
    });
    assert!(rt.persist_waiting());
    assert!(file.exists());
    rt.call(
        "settings.set",
        json!({"key":"runs.enabled","value":false}),
    )
    .unwrap();
    assert!(!file.exists(), "erased the moment the setting changed");
    assert!(!rt.persist_waiting(), "nothing is kept, and it says so");
    assert!(!file.exists());
    rt.flush_stores();
    drop(rt);
    let rt = Runtime::try_with_state(Some(path)).unwrap();
    assert!(rt.unsent_of("w").is_empty(), "nothing is read back");
    assert!(!file.exists());
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn rv5_a_rename_during_a_send_does_not_leave_the_message_sending() {
    let dir = crate::test_support::unique_dir("rv5");
    let out = crate::test_support::unique_dir("rv5out").join("got");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let sid = start(&rt, "w", &out);
    let id = push(&rt, "w", &sid, "words", "queued");
    // Claimed as a send does, then the agent is renamed before the claim ends.
    rt.x_per("w", &sid, |p| p.team().queue[0].status = "sending");
    let claim = SendClaim::new(&rt, &sid, id);
    rt.call("agent.rename", json!({"agent":"w","to":"v"}))
        .unwrap();
    drop(claim);
    assert_eq!(status(&rt, "v", &sid, id), Some("queued"));
    // A panic in the sender ends the same way.
    rt.x_per("v", &sid, |p| p.team().queue[0].status = "sending");
    let rt2 = rt.clone();
    let sid2 = sid.clone();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _claim = SendClaim::new(&rt2, &sid2, id);
        panic!("the sender died");
    }));
    assert_eq!(status(&rt, "v", &sid, id), Some("queued"));
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn rv1_an_unsent_message_is_not_dropped_because_its_session_was_adopted() {
    let dir = crate::test_support::unique_dir("rv1");
    let path = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
    rt.x_team(|t| {
        t.waiting.add_unsent(
            "w",
            "pane-session",
            &Queued {
                id: 1,
                grant: None,
                text: "precious words".into(),
                queued_ms: now_ms(),
                delivered_ms: None,
                status: "queued",
            },
        )
    });
    assert!(rt.persist_waiting());
    drop(rt);
    let rt = Runtime::try_with_state(Some(path)).unwrap();
    assert_eq!(rt.unsent_of("w").len(), 1);
    rt.note_adopted(&["pane-session".to_string()]);
    rt.persist_waiting();
    assert_eq!(rt.unsent_of("w").len(), 1, "an unsent row stays unsent");
    assert!(dir.join(FILE).exists());
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_held_agent_is_not_claimed_and_nothing_is_written_for_it() {
    let dir = crate::test_support::unique_dir("held");
    let out = crate::test_support::unique_dir("heldout").join("got");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let sid = start(&rt, "w", &out);
    rt.x_per("w", &sid, |p| p.holder = Some("test".into()));
    let id = push(&rt, "w", &sid, "waits", "queued");
    assert!(rt.persist_waiting());
    let before = std::fs::metadata(dir.join(FILE)).unwrap().modified().unwrap();
    for _ in 0..10 {
        rt.pump_queues();
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    assert_eq!(status(&rt, "w", &sid, id), Some("queued"));
    let after = std::fs::metadata(dir.join(FILE)).unwrap().modified().unwrap();
    assert_eq!(before, after, "no write for a held agent");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn an_aborted_handoff_keeps_a_newer_file_frozen_and_writes_again() {
    let dir = crate::test_support::unique_dir("thaw");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let pack = rt.packs.teamwork();
    {
        let mut io = pack.waiting_io.lock().unwrap();
        io.frozen = true; // a file from a newer build
    }
    rt.packs.freeze(&rt, crate::runtime::HANDED_OFF);
    assert!(pack.waiting_io.lock().unwrap().handed_off);
    rt.packs.thaw(&rt, crate::runtime::HANDED_OFF);
    let io = pack.waiting_io.lock().unwrap();
    assert!(!io.handed_off, "the handoff that did not happen is over");
    assert!(io.frozen, "a newer file is still never written over");
    drop(io);
    let _ = crate::test_support::remove_own(&dir);
}
