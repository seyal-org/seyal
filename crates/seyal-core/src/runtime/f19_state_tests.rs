//! F19 architecture review: session id reservation (ARCH-F19-06), layout id mark (-11), poisoned
//! stores (-08) and write-failure reporting (-10).

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::Runtime;
use crate::sync::LockExt;

const SESSION_START_TIMEOUT: Duration = Duration::from_secs(10);

type AttachCheckpoint = std::cell::RefCell<Option<Box<dyn FnOnce()>>>;

thread_local! {
    static BEFORE_PANE_ATTACH: AttachCheckpoint = const { std::cell::RefCell::new(None) };
}

pub(super) fn before_pane_attach() {
    if let Some(checkpoint) = BEFORE_PANE_ATTACH.with(|hook| hook.take()) {
        checkpoint();
    }
}

type SessionStartHook = std::cell::RefCell<Option<Box<dyn Fn(&str, &str)>>>;
thread_local! {
    static SESSION_START_HOOK: SessionStartHook = const { std::cell::RefCell::new(None) };
}

pub(super) fn session_start_checkpoint(phase: &str, session: &str) {
    SESSION_START_HOOK.with(|hook| {
        if let Some(checkpoint) = hook.borrow().as_ref() {
            checkpoint(phase, session);
        }
    });
}

struct PausedSessionStart {
    phase: &'static str,
    session: String,
    resume: std::sync::mpsc::Sender<()>,
}

fn observe_session_start(
    phases: &'static [&'static str],
    reached: std::sync::mpsc::Sender<PausedSessionStart>,
) {
    SESSION_START_HOOK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |phase, session| {
            if let Some(&phase) = phases.iter().find(|p| **p == phase) {
                let (resume, wait) = std::sync::mpsc::channel();
                reached
                    .send(PausedSessionStart {
                        phase,
                        session: session.into(),
                        resume,
                    })
                    .unwrap();
                wait.recv_timeout(SESSION_START_TIMEOUT).unwrap();
            }
        }));
    });
}

#[test]
fn revoking_a_grant_during_ssh_start_rolls_back_before_attachment() {
    use std::{net::TcpListener, sync::mpsc, time::Duration};

    let rt = Runtime::new();
    // A loopback listener without an SSH banner keeps the connecting process local to the test.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = rt.call("host.add", json!({"host": "127.0.0.1", "label": "local fixture", "port": listener.local_addr().unwrap().port(), "managed_control": false})).unwrap();
    let pane = rt.call("pane.new", json!({"argv": ["/bin/cat"]})).unwrap();
    let grant = rt.call("token.issue", json!({"label": "fixture", "kind": "agent", "subject": "ssh start", "scopes": ["control"], "ttl_secs": 60})).unwrap();
    let mut caller = crate::access::Caller::full();
    caller.scopes = vec!["control".into()];
    caller.token = grant["token_id"].as_str().map(str::to_owned);
    let (reached, waits) = mpsc::channel();
    let opening = rt.clone();
    let params = json!({"host": "127.0.0.1", "host_id": host["host_id"], "pane": pane["pane"]});
    let (finished, completed) = mpsc::channel();
    let action = std::thread::spawn(move || {
        observe_session_start(&["before ownership registration"], reached);
        let result = crate::access::with_caller(Some(caller), || {
            opening.call("remote.open_session", params)
        });
        let _ = finished.send(result);
    });
    let pause = waits.recv_timeout(SESSION_START_TIMEOUT).unwrap();
    assert!(
        rt.session(&pause.session).is_none(),
        "a session must remain invisible until grant ownership is recorded"
    );
    assert_eq!(
        rt.st.meta.locked()[&pause.session].host.as_deref(),
        Some("127.0.0.1")
    );
    assert!(matches!(rt.rx.reserve_handoff(), Err(e) if e.code == "busy"));
    rt.call("token.revoke", json!({"token_id": grant["token_id"]}))
        .unwrap();
    pause.resume.send(()).unwrap();
    let opened = completed
        .recv_timeout(SESSION_START_TIMEOUT)
        .expect("revoked session startup completed within its bound");
    action.join().unwrap();
    assert_eq!(opened.unwrap_err().code, "denied");
    assert!(rt.session(&pause.session).is_none());
    assert!(!rt.st.meta.locked().contains_key(&pause.session));
    assert!(
        !rt.model
            .locked()
            .panes
            .iter()
            .any(|p| p.session == pause.session)
    );
    assert!(!rt.events_after(0, Duration::ZERO).iter().any(|event| {
        event.kind == "session.created" && event.data["session"] == pause.session
    }));
}

#[test]
fn in_process_events_poll_hides_host_events_from_a_session_only_caller() {
    let rt = Runtime::new();
    let profile = rt
        .call(
            "host.add",
            json!({"host":"poll-filter.example","label":"poll filter"}),
        )
        .unwrap();
    let host_id = profile["host_id"].as_str().unwrap();
    rt.call(
        "host.edit",
        json!({"host_id":host_id,"label":"edited profile"}),
    )
    .unwrap();

    let mut restricted = crate::access::Caller::full();
    restricted.sessions = Some(vec!["s1".into()]);
    let reply = crate::access::with_caller(Some(restricted), || {
        rt.call("events.poll", json!({"after":0,"timeout_ms":0}))
    })
    .unwrap();
    assert!(
        reply.is_array(),
        "events.poll keeps its array response: {reply}"
    );
    assert!(
        reply
            .as_array()
            .unwrap()
            .iter()
            .all(|event| event["data"]["host_id"] != host_id),
        "restricted poll exposed the edited host: {reply}"
    );
}

#[test]
fn detached_ssh_session_is_not_attachable_before_grant_ownership_is_committed() {
    use std::{net::TcpListener, sync::mpsc, time::Duration};

    let rt = Runtime::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = rt
        .call(
            "host.add",
            json!({"host":"127.0.0.1","label":"detached fixture","port":port,"managed_control":false}),
        )
        .unwrap();
    let pane = rt.call("pane.new", json!({"argv":["/bin/cat"]})).unwrap();
    let grant = rt
        .call(
            "token.issue",
            json!({"label":"fixture","kind":"agent","subject":"detached start","scopes":["control"],"ttl_secs":60}),
        )
        .unwrap();
    let mut caller = crate::access::Caller::full();
    caller.scopes = vec!["control".into()];
    caller.token = grant["token_id"].as_str().map(str::to_owned);
    let (reached, waits) = mpsc::channel();
    let opening = rt.clone();
    let params = json!({"host":"127.0.0.1","host_id":host["host_id"]});
    let (finished, completed) = mpsc::channel();
    let action = std::thread::spawn(move || {
        observe_session_start(&["before ownership registration"], reached);
        let result = crate::access::with_caller(Some(caller), || {
            opening.call("remote.open_session", params)
        });
        let _ = finished.send(result);
    });
    let pause = waits.recv_timeout(SESSION_START_TIMEOUT).unwrap();
    assert!(rt.session(&pause.session).is_none());
    assert_eq!(
        rt.st.meta.locked()[&pause.session].host.as_deref(),
        Some("127.0.0.1")
    );
    assert!(matches!(rt.rx.reserve_handoff(), Err(e) if e.code == "busy"));
    let attaching = rt.clone();
    let session = pause.session.clone();
    let pane_id = pane["pane"].clone();
    let (attached, attaching_result) = mpsc::channel();
    let attach_thread = std::thread::spawn(move || {
        let _ = attached.send(attaching.call(
            "pane.attach",
            json!({"session":session,"pane":pane_id,"dir":"right"}),
        ));
    });
    let attach = attaching_result
        .recv_timeout(SESSION_START_TIMEOUT)
        .expect("attach to an unpublished detached session returns promptly");
    attach_thread.join().unwrap();
    rt.call("token.revoke", json!({"token_id":grant["token_id"]}))
        .unwrap();
    let events_before_resume = rt.events_after(0, Duration::ZERO).len();
    pause.resume.send(()).unwrap();
    let opened = completed
        .recv_timeout(SESSION_START_TIMEOUT)
        .expect("session publication completed within its bound");
    action.join().unwrap();
    assert_eq!(
        attach.unwrap_err().code,
        "not_found",
        "an uncommitted detached session must not be attachable"
    );
    assert_eq!(opened.unwrap_err().code, "denied");
    assert!(rt.session(&pause.session).is_none());
    assert!(!rt.st.meta.locked().contains_key(&pause.session));
    assert!(
        !rt.model
            .locked()
            .panes
            .iter()
            .any(|candidate| candidate.session == pause.session),
        "the rejected concurrent attach must leave no pane reference"
    );
    assert_eq!(
        rt.events_after(0, Duration::ZERO).len(),
        events_before_resume,
        "a revoked detached start emits no session lifecycle event"
    );
}

#[test]
fn remote_split_validates_its_target_before_spawning_a_session() {
    use std::{net::TcpListener, sync::mpsc, time::Duration};

    let rt = Runtime::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = rt
        .call(
            "host.add",
            json!({"host":"127.0.0.1","label":"invalid split fixture","port":port,"managed_control":false}),
        )
        .unwrap();
    let (reached, waits) = mpsc::channel();
    let opening = rt.clone();
    let params = json!({"host":"127.0.0.1","host_id":host["host_id"],"pane":"p-does-not-exist"});
    let action = std::thread::spawn(move || {
        observe_session_start(&["before child setup"], reached);
        opening.call("remote.open_session", params)
    });
    match waits.recv_timeout(Duration::from_secs(10)) {
        Ok(pause) => {
            pause.resume.send(()).unwrap();
            let result = action.join().unwrap();
            assert_eq!(result.unwrap_err().code, "not_found");
            panic!("SSH session spawned before validating the split target");
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            assert_eq!(action.join().unwrap().unwrap_err().code, "not_found");
        }
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("split validation did not finish"),
    }
}

#[test]
fn admitted_pane_creation_cannot_publish_after_shutdown_cleanup() {
    use std::{sync::mpsc, time::Duration};

    let cases: [&'static [&'static str]; 2] = [
        &["before child setup", "before session publication"],
        &["before session publication"],
    ];
    for phases in cases {
        let rt = Runtime::new();
        let (reached, waits) = mpsc::channel();
        let opening = rt.clone();
        let action = std::thread::spawn(move || {
            observe_session_start(phases, reached);
            opening.call("pane.new", json!({"argv": ["/bin/cat"]}))
        });
        let pause = waits.recv_timeout(Duration::from_secs(10)).unwrap();
        let subject = format!("{}{}", crate::pane_env::SUBJECT, pause.session);
        let has_token = || rt.tokens().items.iter().any(|g| g.subject == subject);
        assert_eq!(has_token(), pause.phase == "before session publication");
        assert_eq!(rt.shutdown(Duration::ZERO).sessions_closed, 0);
        pause.resume.send(()).unwrap();
        assert!(matches!(
            waits.recv_timeout(Duration::from_secs(10)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        assert_eq!(action.join().unwrap().unwrap_err().code, "shutting_down");
        assert!(!has_token());
        assert!(rt.session(&pause.session).is_none());
        assert!(
            !rt.model
                .locked()
                .panes
                .iter()
                .any(|p| p.session == pause.session)
        );
    }
}

#[test]
fn attachment_holds_the_session_until_the_pane_is_committed() {
    use std::sync::mpsc;
    use std::time::Duration;

    let rt = Runtime::new();
    let workspace = rt
        .call("workspace.create", json!({"name": "attachment"}))
        .unwrap();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace": workspace["workspace"], "argv": ["/bin/cat"]}),
        )
        .unwrap();
    // Use the same attach handler as SSH Open Pane, with a local child.
    let session = rt.new_session(&["/bin/cat".into()], None, None).unwrap();
    let params = json!({"session": session, "pane": tab["pane"], "dir": "right"});
    let (validated, ready) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let attaching = rt.clone();
    let attach_params = params.clone();
    let thread = std::thread::spawn(move || {
        BEFORE_PANE_ATTACH.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                validated.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(10)).unwrap();
            }));
        });
        attaching.call("pane.attach", attach_params)
    });

    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    // Close removes the session through this lock. Probe it after validation, before the split.
    let close_would_block = matches!(
        rt.sessions.try_lock(),
        Err(std::sync::TryLockError::WouldBlock)
    );
    resume.send(()).unwrap();
    rt.call("session.close", json!({"session": session}))
        .unwrap();
    let attached = thread.join().unwrap().unwrap();
    assert!(close_would_block);
    assert!(rt.session(&session).is_none());
    let pane_id = attached["pane"].as_str().unwrap();
    assert!(
        rt.model
            .locked()
            .panes
            .iter()
            .any(|pane| { pane.session == session && pane.id == pane_id })
    );
    assert_eq!(
        rt.call("pane.attach", params).unwrap_err().code,
        "not_found"
    );
}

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

/// ARCH-F19-11: a layout is not written with ids its mark does not cover (same rule as sessions).
#[test]
fn a_layout_is_not_written_when_its_id_mark_could_not_be_written() {
    let d = dir("f19-layout-mark");
    let layout = d.join("layout.json");
    let rt = Runtime::with_state(Some(layout.clone()));
    // A directory where the mark file must go: the write fails, whatever the user.
    std::fs::create_dir(d.join("layout-id-hwm")).unwrap();
    rt.call("workspace.create", json!({"name": "one"})).unwrap();
    assert!(
        !layout.exists(),
        "the layout was written without a durable id mark"
    );
    let h = health(&rt);
    assert!(
        h["write_failures"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["store"] == "layout"),
        "{h}"
    );
    // Repaired: the next save writes the mark and then the layout, with both workspaces.
    std::fs::remove_dir(d.join("layout-id-hwm")).unwrap();
    rt.call("workspace.create", json!({"name": "two"})).unwrap();
    let saved = std::fs::read_to_string(&layout).unwrap();
    assert!(
        saved.contains("\"one\"") && saved.contains("\"two\""),
        "{saved}"
    );
    assert!(
        d.join("layout-id-hwm").is_file(),
        "the mark is written before the layout"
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
        let _g = rt.work.locked();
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
    let before = std::fs::read(d.join("more/more.json")).unwrap();
    poison_with(|| {
        let _g = rt.more.d.locked();
        panic!("interrupted mutation");
    });
    rt.more.save();
    assert_eq!(std::fs::read(d.join("more/more.json")).unwrap(), before);
    // The save itself froze the store (the data is the same here, so the flag is the evidence).
    assert!(rt.more.store.locked().frozen.is_some());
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
        let _g = rt.rx.hosts.locked();
        panic!("interrupted mutation");
    });
    poison_with(|| {
        let _g = rt.st.keys.locked();
        panic!("interrupted mutation");
    });
    rt.rx.save_hosts(&rt.rx.hosts.locked());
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
    let before = std::fs::read(d.join("more/more.json")).unwrap();
    let (held_tx, held_rx) = channel::<()>();
    let (go_tx, go_rx) = channel::<()>();
    std::thread::scope(|sc| {
        let more = &rt.more;
        let a = sc.spawn(move || {
            let mut g = more.d.locked();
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
    assert_eq!(std::fs::read(d.join("more/more.json")).unwrap(), before);
    assert!(rt.more.store.locked().frozen.is_some());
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
    assert!(rt.work.locked().store.write_error.is_some());
    poison_with(|| {
        let mut g = rt.work.locked();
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
        let mut g = rt.work.locked();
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
        let _g = rt.work.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.model.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.more.d.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.rx.hosts.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.st.keys.locked();
        panic!("x");
    });
    rt.repair_poisoned_locks();
    assert!(rt.settings.is_poisoned() && rt.work.is_poisoned() && rt.model.is_poisoned());
    assert!(rt.more.d.is_poisoned() && rt.rx.hosts.is_poisoned() && rt.st.keys.is_poisoned());
}

/// ARCH-F19-10: failed writes of the smaller files show in `core.health.write_failures`, and a
/// failed settings or work save is written again by the retry.
#[test]
fn failed_writes_of_hosts_keys_and_the_capture_index_are_reported() {
    let d = dir("f19-write-failures");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    // Directories where the files must go make every write fail, whatever the user.
    std::fs::create_dir_all(d.join("ext").join("hosts.json")).unwrap();
    rt.rx.save_hosts(&rt.rx.hosts.locked());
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
    rt.rx.save_hosts(&rt.rx.hosts.locked());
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
    poison_with(|| {
        let _g = rt.more.d.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.rx.hosts.locked();
        panic!("x");
    });
    poison_with(|| {
        let _g = rt.st.keys.locked();
        panic!("x");
    });
    rt.more.save();
    rt.rx.save_hosts(&rt.rx.hosts.locked());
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

/// A layout frozen by a poisoned model that also cannot write its id mark still announces the
/// change it dropped.
#[test]
fn a_dropped_layout_change_is_announced_even_when_the_id_mark_fails() {
    let d = dir("f19-poison-layout-event");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    poison_with(|| {
        let _g = rt.model.locked();
        panic!("x");
    });
    std::fs::create_dir(d.join("layout-id-hwm")).unwrap();
    rt.call("workspace.create", json!({"name": "w"})).unwrap();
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
        let _g = rt.work.locked();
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
