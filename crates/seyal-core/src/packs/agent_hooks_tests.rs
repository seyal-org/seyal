//! The hooks core calls about one agent, and what Teamwork and Review keep now that their state is
//! theirs: a change of an agent is seen whole or not at all, and it reaches a pack that is off.

use std::{
    sync::{Arc, TryLockError},
    time::{Duration, Instant},
};

use serde_json::json;

use super::repair_tests::{off, repaired};
use crate::{
    agents::{
        ship::CheckpointSlot,
        team::{Queued, Task},
        workflow::Outgoing,
    },
    runtime::{Runtime, state::contain},
    sync::LockExt,
};

fn start(rt: &Arc<Runtime>, name: &str) -> String {
    let p = json!({"name": name, "kind": "fake", "argv": ["/bin/cat"]});
    rt.call("agent.start", p).unwrap();
    rt.x_session(name).unwrap()
}

/// Sends mail the way every sender ends up doing it, whether the pack is on or off.
fn mail(rt: &Arc<Runtime>, to: &str, body: &str) -> Result<(), String> {
    let m = Outgoing {
        to,
        expected_session: None,
        from: "client",
        verified: false,
        kind: "message",
        thread: "",
        subject: "",
        body,
    };
    rt.mail_deliver(m).map(|_| ()).map_err(|e| e.code)
}

fn bodies(rt: &Runtime, name: &str) -> Option<Vec<String>> {
    rt.x_team(|t| {
        let q = t.mail.get(name)?;
        Some(q.iter().map(|m| m.body.clone()).collect())
    })
}

fn task(rt: &Runtime, id: &str, parent: (&str, &str), child: (&str, &str)) {
    let t = Task {
        parent: parent.0.into(),
        child: child.0.into(),
        parent_session: parent.1.into(),
        child_session: child.1.into(),
        depth: 1,
        status: "running".into(),
        result: None,
        created_ms: 1,
        summary: String::new(),
        delivery: "delivered".into(),
        kind: "delegate",
        ext: None,
    };
    rt.x_team(|i| i.tasks.insert(id.into(), t));
}

fn wait(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn agents_held(rt: &Runtime) -> bool {
    matches!(rt.agents.try_lock(), Err(TryLockError::WouldBlock))
}

/// The pump has chosen a reply and is about to type it when a person takes the agent over.
#[test]
fn a_reply_taken_over_in_mid_delivery_stays_queued_and_is_typed_after_the_release() {
    let rt = Runtime::new();
    let sid = start(&rt, "a");
    rt.x_per("a", &sid, |p| {
        p.team().queue.push_back(Queued {
            id: 1,
            grant: None,
            text: "typed-once".into(),
            queued_ms: 0,
            delivered_ms: None,
            status: "queued",
        });
    });
    let status = || rt.x_per("a", &sid, |p| p.team().queue[0].status);
    let screen = || {
        let p = json!({"session": sid});
        rt.call("session.read", p).unwrap().to_string()
    };
    let evidence = || {
        let mut found = None;
        wait("no evidence", || {
            found = rt.x_state_with_evidence("a", Some(&sid)).ok().map(|s| s.2);
            found.is_some()
        });
        found.unwrap()
    };
    // Choosing needs no `agents`, typing does: the delivery stops between the two.
    let seen = evidence();
    let agents = rt.agents.locked();
    std::thread::scope(|s| {
        let pump = s.spawn(|| rt.deliver_next("a", &sid, seen));
        std::thread::sleep(Duration::from_millis(100));
        rt.x_per("a", &sid, |p| p.holder = Some("person".into()));
        drop(agents);
        pump.join().unwrap();
    });
    assert_eq!(status(), "queued");
    assert!(!screen().contains("typed-once"), "{}", screen());
    rt.x_per("a", &sid, |p| p.holder = None);
    wait("not delivered after the release", || {
        rt.deliver_next("a", &sid, evidence());
        status() == "delivered"
    });
    wait("not on the screen", || screen().contains("typed-once"));
}

/// The rename stops inside the pack: until it is through, nobody can look the agent up, so mail to
/// the new name lands beside the mail that was moved.
#[test]
fn mail_racing_a_rename_is_never_lost() {
    let rt = Runtime::new();
    let sid = start(&rt, "a");
    mail(&rt, "a", "before").unwrap();
    task(&rt, "t1", ("a", &sid), ("b", "elsewhere"));
    rt.x_per("a", &sid, |p| p.team().wake_budget = 2);
    let team = rt.packs.teamwork().team.locked();
    std::thread::scope(|s| {
        let rename = s.spawn(|| rt.call("agent.rename", json!({"agent": "a", "to": "z"})));
        // The rename holds `agents` for as long as the pack has not moved its part.
        wait("the rename does not wait for the pack", || agents_held(&rt));
        std::thread::sleep(Duration::from_millis(50));
        assert!(agents_held(&rt), "the agent was renamed before its mail");
        let sent = s.spawn(|| mail(&rt, "z", "after"));
        std::thread::sleep(Duration::from_millis(50));
        drop(team);
        rename.join().unwrap().unwrap();
        // It asks for the agent either before the new name exists or after all has moved.
        if sent.join().unwrap().is_err() {
            mail(&rt, "z", "after").unwrap();
        }
    });
    assert_eq!(bodies(&rt, "a"), None);
    assert_eq!(
        bodies(&rt, "z"),
        Some(vec!["before".into(), "after".into()])
    );
    assert_eq!(rt.x_team(|t| t.tasks["t1"].parent.clone()), "z");
    let budget = rt.x_per_of("z", &sid, |p| p.team().wake_budget);
    assert_eq!(budget, Some(2), "the slot moves with the record");
}

/// Mail that was accepted while its recipient closed is not left for the next agent of that name,
/// and the close, which stops inside the pack, is over before there can be a next agent.
#[test]
fn mail_racing_a_close_never_reaches_a_successor_nor_is_the_successors_dropped() {
    let rt = Runtime::new();
    for round in 0..8 {
        let sid = start(&rt, "a");
        std::thread::scope(|s| {
            let sender = s.spawn(|| while mail(&rt, "a", "for the old one").is_ok() {});
            std::thread::sleep(Duration::from_millis(round));
            let team = rt.packs.teamwork().team.locked();
            let close = s.spawn(|| rt.finish_agent("a", &sid, "closed").map(|_| ()));
            // The sender may be the one holding it at first; the close holds it until it is done.
            std::thread::sleep(Duration::from_millis(30));
            wait("the close does not wait for the pack", || agents_held(&rt));
            drop(team);
            close.join().unwrap().unwrap();
            sender.join().unwrap();
        });
        assert_eq!(bodies(&rt, "a"), None, "round {round}");
        rt.end_session(&sid);
    }
    // With no sender about, only the close itself can be holding `agents`.
    let sid = start(&rt, "a");
    let team = rt.packs.teamwork().team.locked();
    std::thread::scope(|s| {
        let close = s.spawn(|| rt.finish_agent("a", &sid, "closed").map(|_| ()));
        wait("the close does not wait for the pack", || agents_held(&rt));
        std::thread::sleep(Duration::from_millis(50));
        assert!(agents_held(&rt), "the name was free before the pack let go");
        drop(team);
        close.join().unwrap().unwrap();
    });
}

#[test]
fn a_close_reaches_a_pack_that_is_off_and_marks_the_work_at_both_ends() {
    let rt = Runtime::new();
    let sid = start(&rt, "a");
    mail(&rt, "a", "x").unwrap();
    task(&rt, "given", ("boss", "s-boss"), ("a", &sid));
    task(&rt, "gave", ("a", &sid), ("w", "s-w"));
    task(&rt, "other", ("boss", "s-boss"), ("w", "s-w"));
    let was_off = rt.pack_state("teamwork") == crate::packs::PackState::Off;
    off(&rt, &["teamwork"]);
    // A confirmed shutdown suspends every outstanding turn while preserving the
    // endpoints for close cleanup. A closed endpoint cannot resume that turn.
    let status = |id: &str| rt.x_team(|t| t.tasks[id].status.clone());
    if was_off {
        // Under a device lock-off, no transition can occur in this fixture. Seed the state that
        // a completed suspension leaves behind, then exercise the same Core-owned close cleanup.
        rt.x_team(|t| {
            for id in ["given", "gave", "other"] {
                t.tasks.get_mut(id).unwrap().status = "suspended".into();
            }
        });
    }
    for id in ["given", "gave", "other"] {
        assert_eq!(status(id), "suspended");
    }
    let mut open = rt.packs.agent_facts(&rt, "a", &sid, None).open_tasks;
    open.sort();
    assert_eq!(open, ["gave", "given"]);
    let given = rt.packs.task_ends(&rt, "given");
    assert_eq!(given, Some(("s-boss".into(), sid.clone())));
    let (_, report) = rt.finish_agent("a", &sid, "closed").unwrap();
    assert_eq!(
        report["orphaned_tasks"],
        json!({"child_closed": [{"task": "given", "parent": "boss"}],
            "parent_closed": [{"task": "gave", "child": "w"}]})
    );
    assert_eq!(bodies(&rt, "a"), None);
    assert_eq!(status("given"), "orphaned");
    assert_eq!(status("gave"), "orphaned");
    assert_eq!(status("other"), "suspended");
}

#[test]
fn failed_close_receipt_writes_do_not_skip_other_tasks_or_agent_close_events() {
    let dir = crate::test_support::unique_dir("agent-close-receipt-failure");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let session = start(&rt, "a");
    rt.x_team(|team| {
        for id in ["task-a", "task-b"] {
            team.tasks.insert(
                id.into(),
                Task {
                    parent: "boss".into(),
                    child: "a".into(),
                    parent_session: "boss-session".into(),
                    child_session: session.clone(),
                    depth: 1,
                    status: "running".into(),
                    result: None,
                    created_ms: 1,
                    summary: id.into(),
                    delivery: "delivered".into(),
                    kind: "task",
                    ext: Some(Box::default()),
                },
            );
        }
    });
    let file = dir.join("runs").join("tasks.jsonl");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let target = dir.join("other.jsonl");
    std::fs::write(&target, "").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &file).unwrap();

    let (_, report) = rt.finish_agent("a", &session, "closed").unwrap();
    let debt = report["persistence_debt"].as_array().unwrap();
    assert_eq!(debt.len(), 2);
    rt.x_team(|team| {
        for id in ["task-a", "task-b"] {
            let task = &team.tasks[id];
            assert!(task.ext.as_ref().unwrap().close_pending.is_some());
            assert_eq!(task.status, "running");
        }
    });
    assert!(
        rt.events_after(0, Duration::ZERO)
            .iter()
            .any(|event| event.kind == "agent.closed" && event.data["session"] == session)
    );
    rt.end_session(&session);
    drop(rt);
    let _ = crate::test_support::remove_own(&dir);
}

/// What an agent opted into goes on with Review off, as it did when core held the directory.
#[test]
fn the_checkpoint_directory_is_asked_of_an_off_pack_and_ends_with_its_agent() {
    let rt = Runtime::new();
    rt.x_per("a", "s1", |p| {
        p.slots.get_mut::<CheckpointSlot>().dir = Some("/w".into());
    });
    off(&rt, &["review"]);
    let asked = |session: &str| rt.x_per("a", session, |p| rt.packs.checkpoint_dir(&rt, &p.slots));
    assert_eq!(asked("s1"), Some("/w".into()));
    assert_eq!(asked("s2"), None, "a successor starts with empty slots");
}

/// Core still reaches both locks with their packs off (an agent closes, a health check).
#[test]
fn a_poisoned_pack_lock_is_reported_and_repaired_with_its_pack_off() {
    let rt = Runtime::new();
    let sid = start(&rt, "a");
    off(&rt, &["review", "teamwork"]);
    let poison = |f: &(dyn Fn() + std::panic::RefUnwindSafe)| {
        assert!(std::panic::catch_unwind(f).is_err());
    };
    let shared = std::panic::AssertUnwindSafe(&rt);
    poison(&|| shared.x_team(|_| panic!("died holding the tables")));
    poison(&|| shared.x_drafts(|_| panic!("died holding the drafts")));
    poison(&|| shared.x_inner(|_| panic!("died holding the agents' state")));
    let all = ["teamwork", "review_drafts", "ext"];
    let health = rt.call("core.health", json!({})).unwrap();
    for n in all {
        let named = health["poisoned_locks"].as_array().unwrap();
        assert!(named.iter().any(|x| x == n), "{n}: {health}");
    }
    contain(&rt, "test", || panic!("any contained panic repairs"));
    let names = repaired(&rt);
    for n in all {
        assert!(names.iter().any(|x| x == n), "{n}: {names:?}");
    }
    let health = rt.call("core.health", json!({})).unwrap();
    assert_eq!(health["poisoned_locks"], json!([]));
    rt.finish_agent("a", &sid, "closed").unwrap();
}

/// Task ids go on after the ones on disk, with the pack off at the restart too; a runtime that does
/// not own the directory takes nothing for its own.
#[test]
fn tasks_are_read_back_at_boot_by_the_owner_of_the_directory_on_or_off() {
    let dir = crate::test_support::unique_dir("team-boot");
    let state = dir.join("layout.json");
    let runs = dir.join("runs");
    std::fs::create_dir_all(&runs).unwrap();
    let line = "{\"id\":\"t7\",\"status\":\"done\",\"parent\":\"p\",\"child\":\"c\"}\n";
    std::fs::write(runs.join("tasks.jsonl"), line).unwrap();
    let held = |rt: &Runtime| rt.x_team(|t| (t.next_task, t.tasks.contains_key("t7")));
    let guest = Runtime::with_state(Some(state.clone()));
    assert_eq!(held(&guest), (0, false));
    drop(guest);
    let owner = Runtime::try_with_state(Some(state.clone())).unwrap();
    assert_eq!(held(&owner), (7, true));
    off(&owner, &["teamwork"]);
    owner.shutdown(Duration::from_secs(5));
    drop(owner);
    let again = Runtime::try_with_state(Some(state)).unwrap();
    assert_eq!(
        again.pack_state("teamwork"),
        crate::packs::PackState::Off,
        "the switch was not kept"
    );
    assert_eq!(held(&again), (7, true));
    let kept = std::fs::read_to_string(runs.join("tasks.jsonl")).unwrap();
    assert_eq!(kept, line, "reading back writes nothing");
    drop(again);
    let _ = crate::test_support::remove_own(&dir);
}
