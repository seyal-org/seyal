//! Regression tests for what a review reproduced: a message typed although "sending" was not
//! written, erase that left removed text and let Undo bring it back, a rename during a send,
//! text left on disk with history off, and unsent rows lost at adoption.

use std::os::unix::fs::PermissionsExt;

use crate::sync::LockExt;
use serde_json::json;

use super::FILE;
use crate::agents::{now_ms, team::Queued, waiting_store::SendClaim};
use crate::runtime::Runtime;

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
    assert_eq!(
        typed(&out),
        "",
        "nothing, not even an empty line, was typed"
    );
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
    rt.call("settings.set", json!({"key":"runs.enabled","value":false}))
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
fn a_row_dropped_with_a_live_agent_comes_back_as_not_sent_after_a_restart() {
    let dir = crate::test_support::unique_dir("dropped");
    let out = crate::test_support::unique_dir("droppedout").join("got");
    let path = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
    let sid = start(&rt, "w", &out);
    push(&rt, "w", &sid, "kept words", "dropped");
    assert!(rt.persist_waiting());
    drop(rt);
    let rt = Runtime::try_with_state(Some(path)).unwrap();
    let rows = rt.unsent_of("w");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].text, "kept words");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn pp1_a_newer_file_does_not_stop_a_message_being_typed() {
    let dir = crate::test_support::unique_dir("pp1");
    let out = crate::test_support::unique_dir("pp1out").join("got");
    std::fs::write(
        dir.join(FILE),
        br#"{"store_schema": 99, "data": {"messages": []}}"#,
    )
    .unwrap();
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let sid = start(&rt, "w", &out);
    let id = push(&rt, "w", &sid, "hello", "queued");
    assert!(!rt.waiting_on_disk(), "a frozen store keeps nothing");
    for _ in 0..60 {
        rt.pump_queues();
        if typed(&out).contains("[hello]") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(typed(&out).matches("[hello]").count(), 1);
    let _ = id;
    assert_eq!(
        std::fs::read(dir.join(FILE)).unwrap(),
        br#"{"store_schema": 99, "data": {"messages": []}}"#,
        "the newer file is never written over"
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn announcing_is_kept_in_the_file_and_said_once() {
    let dir = crate::test_support::unique_dir("announce");
    let path = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
    for i in 0..2 {
        rt.x_team(|t| {
            t.waiting.add_unsent(
                "gone",
                "s",
                &Queued {
                    id: i,
                    grant: None,
                    text: format!("m{i}"),
                    queued_ms: now_ms() - 5000 + i,
                    delivered_ms: None,
                    status: "queued",
                },
            )
        });
    }
    assert!(rt.persist_waiting());
    let first = rt.call("agent.queue_messages", json!({})).unwrap();
    assert_eq!(first["new"], 2);
    let again = rt.call("agent.queue_messages", json!({})).unwrap();
    assert_eq!(again["new"], 0);
    // Taking the newest away does not make an older one new.
    let newest = first["items"][1]["id"].as_u64().unwrap();
    rt.call("agent.queue_remove", json!({"agent":"gone","id":newest}))
        .unwrap();
    assert_eq!(
        rt.call("agent.queue_messages", json!({})).unwrap()["new"],
        0
    );
    drop(rt);
    // Nor does a restart.
    let rt = Runtime::try_with_state(Some(path)).unwrap();
    assert_eq!(
        rt.call("agent.queue_messages", json!({})).unwrap()["new"],
        0
    );
    // A message written later is new.
    rt.x_team(|t| {
        t.waiting.add_unsent(
            "gone",
            "s",
            &Queued {
                id: 9,
                grant: None,
                text: "later".into(),
                queued_ms: now_ms(),
                delivered_ms: None,
                status: "queued",
            },
        )
    });
    assert_eq!(
        rt.call("agent.queue_messages", json!({})).unwrap()["new"],
        1
    );
    // Not a single one-time notice name was used.
    assert!(!dir.join("notices").exists());
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn undo_is_refused_when_the_limit_of_saved_messages_is_reached() {
    let dir = crate::test_support::unique_dir("pp3");
    let out = crate::test_support::unique_dir("pp3out").join("got");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let sid = start(&rt, "w", &out);
    rt.x_per("w", &sid, |p| p.holder = Some("t".into()));
    let a = push(&rt, "w", &sid, "the newest one", "queued");
    rt.call("agent.queue_remove", json!({"agent":"w","id":a}))
        .unwrap();
    rt.x_team(|t| {
        for i in 0..256u64 {
            t.waiting.add_unsent(
                "g",
                "s",
                &Queued {
                    id: i,
                    grant: None,
                    text: format!("m{i}"),
                    queued_ms: now_ms() - 10_000,
                    delivered_ms: None,
                    status: "queued",
                },
            )
        }
    });
    let e = rt
        .call(
            "agent.queue_remove",
            json!({"agent":"w","id":a,"undo":true}),
        )
        .unwrap_err();
    assert_eq!(e.code, "limit");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn closing_an_agent_with_waiting_messages_says_so_and_keeps_them_unsent() {
    let dir = crate::test_support::unique_dir("close");
    let out = crate::test_support::unique_dir("closeout").join("got");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let sid = start(&rt, "w", &out);
    rt.x_per("w", &sid, |p| p.holder = Some("t".into()));
    push(&rt, "w", &sid, "left behind", "queued");
    let before = rt
        .events_after(0, std::time::Duration::from_millis(1))
        .last()
        .map_or(0, |e| e.seq);
    rt.agents.locked().remove("w");
    rt.x_forget("w", &sid);
    let events = rt.events_after(before, std::time::Duration::from_millis(1));
    assert!(
        events
            .iter()
            .any(|e| e.kind == "agent.queue_changed" && e.data["agent"] == "w"),
        "the window hears of it at once"
    );
    assert_eq!(rt.unsent_of("w")[0].text, "left behind");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn history_off_reads_no_file_left_from_before() {
    let dir = crate::test_support::unique_dir("offload");
    let path = dir.join("state.json");
    let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
    rt.call("settings.set", json!({"key":"runs.enabled","value":false}))
        .unwrap();
    rt.flush_stores();
    drop(rt);
    let doc = json!({"store_schema":1,"data":{"messages":[{"agent":"w","text":"private","queued_ms":now_ms(),"status":"unsent"}]}});
    std::fs::write(dir.join(FILE), serde_json::to_vec(&doc).unwrap()).unwrap();
    let rt = Runtime::try_with_state(Some(path)).unwrap();
    assert!(rt.unsent_of("w").is_empty(), "nothing is read back");
    assert!(!dir.join(FILE).exists(), "and what was left is removed");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn try_again_checks_the_session_unless_the_task_came_back_from_a_restart() {
    let dir = crate::test_support::unique_dir("retrysession");
    let out = crate::test_support::unique_dir("retryout").join("got");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let _sid = start(&rt, "w", &out);
    let put = |id: &str, cold: bool| {
        rt.x_team(|i| {
            let ext = crate::agents::task::TaskExt {
                run_id: Some("run-1".into()),
                ask: "do it".into(),
                keep: Some(json!({})),
                cold_restored: cold,
                ..Default::default()
            };
            i.tasks.insert(
                id.into(),
                crate::agents::team::Task {
                    parent: "client".into(),
                    child: "w".into(),
                    parent_session: String::new(),
                    child_session: "an-older-session".into(),
                    depth: 1,
                    status: "failed".into(),
                    result: None,
                    created_ms: now_ms(),
                    summary: String::new(),
                    delivery: "restored".into(),
                    kind: "task",
                    ext: Some(Box::new(ext)),
                },
            );
        });
    };
    put("t1", false);
    let e = rt
        .call("agent.task_retry", json!({"task":"t1","run":"run-1"}))
        .unwrap_err();
    assert_eq!(e.code, "agent_replaced", "a handoff's task keeps the check");
    put("t2", true);
    let mut row = json!({});
    rt.add_task_choices("t2", "failed", &mut row);
    assert_eq!(
        row["retry"]["possible"], true,
        "a restart's task goes to the agent named now"
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn rv5b_a_rename_during_a_real_send_now_does_not_leave_it_sending() {
    let dir = crate::test_support::unique_dir("pp2");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let st = rt
        .call(
            "agent.start",
            json!({"name":"w","kind":"generic","argv":["/bin/sh","-c","i=0; while :; do i=$((i+1)); printf '%s\\n> ' $i; sleep 0.005; done"]}),
        )
        .unwrap();
    let sid = st["session"].as_str().unwrap().to_owned();
    std::thread::sleep(std::time::Duration::from_millis(800));
    let id = push(&rt, "w", &sid, "words", "queued");
    let r2 = rt.clone();
    let t = std::thread::spawn(move || {
        r2.call("agent.queue_send_now", json!({"agent":"w","id":id}))
            .map_err(|e| e.message)
    });
    let mut renamed = false;
    for _ in 0..4000 {
        if status(&rt, "w", &sid, id) == Some("sending") {
            rt.call("agent.rename", json!({"agent":"w","to":"v"}))
                .unwrap();
            renamed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_micros(200));
    }
    let _ = t.join().unwrap();
    let after = status(&rt, "v", &sid, id);
    assert!(!renamed || after != Some("sending"), "{after:?}");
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
    let before = std::fs::metadata(dir.join(FILE))
        .unwrap()
        .modified()
        .unwrap();
    for _ in 0..10 {
        rt.pump_queues();
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    assert_eq!(status(&rt, "w", &sid, id), Some("queued"));
    let after = std::fs::metadata(dir.join(FILE))
        .unwrap()
        .modified()
        .unwrap();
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
