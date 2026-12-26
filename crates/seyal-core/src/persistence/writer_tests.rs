//! ARCH-F19-07: the settings and work files are written outside their data locks, in order, with
//! every fault seam of the atomic writer and the write-failure signals intact.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc,
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    private::{Fault, Inject, Step},
    runtime::Runtime,
    store_writer::Writer,
};

/// Bounds a failure (a hang), never the assertion.
const DEADLINE: Duration = Duration::from_secs(60);

fn dir(name: &str) -> std::path::PathBuf {
    crate::test_support::unique_dir(name)
}

fn file_data(path: &std::path::Path) -> Value {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let v: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("{} is torn or invalid: {e}", path.display()));
    v["data"].clone()
}

fn tasks_on_disk(d: &std::path::Path) -> usize {
    file_data(&d.join("work").join("work.json"))["tasks"]
        .as_array()
        .unwrap()
        .len()
}

/// A fault at one step of the write of one store file.
struct At(Step, Fault);

impl Inject for At {
    fn at(&self, step: Step, _target: &std::path::Path) -> Option<Fault> {
        (step == self.0).then_some(self.1)
    }
}

/// Blocks inside the write (as a slow or stalled disk would) until released.
#[derive(Default)]
struct Slow {
    entered: AtomicBool,
    released: AtomicBool,
}

impl Slow {
    fn wait_entered(&self) {
        let t = Instant::now();
        while !self.entered.load(SeqCst) {
            assert!(t.elapsed() < DEADLINE, "the write never started");
            std::thread::yield_now();
        }
    }
    fn release(&self) {
        self.released.store(true, SeqCst);
    }
}

impl Inject for Slow {
    fn at(&self, step: Step, _target: &std::path::Path) -> Option<Fault> {
        if step == Step::Write {
            self.entered.store(true, SeqCst);
            let t = Instant::now();
            while !self.released.load(SeqCst) && t.elapsed() < DEADLINE {
                std::thread::yield_now();
            }
        }
        None
    }
}

/// Runs `f` on another thread and fails if it has not finished by the deadline.
fn finishes<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    let t = Instant::now();
    loop {
        if let Ok(v) = rx.try_recv() {
            return v;
        }
        assert!(
            t.elapsed() < DEADLINE,
            "blocked: a lock is held across the file write"
        );
        std::thread::yield_now();
    }
}

#[test]
fn a_slow_work_write_holds_no_data_lock_and_the_reply_waits_for_it() {
    let d = dir("f19-w-slow-work");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let slow = Arc::new(Slow::default());
    rt.work_w().set_inject(Some(slow.clone()));
    let first = {
        let rt = rt.clone();
        std::thread::spawn(move || _ = rt.call("task.create", json!({"title": "a"})).unwrap())
    };
    slow.wait_entered();
    // The file write is in progress: the store's lock is free for readers and writers, and the
    // change is in memory before it is on disk.
    let r = rt.clone();
    assert_eq!(finishes(move || r.work().locked().tasks.len()), 1);
    let second = {
        let rt = rt.clone();
        std::thread::spawn(move || _ = rt.call("task.create", json!({"title": "b"})).unwrap())
    };
    // The second change is in memory at once (readers see it) ...
    let t = Instant::now();
    loop {
        let r = rt.clone();
        let listed = finishes(move || r.call("task.list", json!({})).unwrap());
        if listed.as_array().map(Vec::len) == Some(2) {
            break;
        }
        assert!(t.elapsed() < DEADLINE, "the second change never appeared");
        std::thread::yield_now();
    }
    // ... but neither call has replied: a reply means the change is on disk.
    assert!(!first.is_finished() && !second.is_finished());
    slow.release();
    first.join().unwrap();
    second.join().unwrap();
    // Both replies returned, so both changes are on disk, with no flush by the test.
    assert_eq!(tasks_on_disk(&d), 2);
}

#[test]
fn a_slow_settings_write_holds_no_data_lock_and_the_reply_waits_for_it() {
    let d = dir("f19-w-slow-settings");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let slow = Arc::new(Slow::default());
    rt.settings_w.set_inject(Some(slow.clone()));
    let writer = {
        let rt = rt.clone();
        std::thread::spawn(move || {
            rt.call(
                "settings.set",
                json!({"key": "ui.sidebar_width", "value": 30}),
            )
            .map(|_| ())
        })
    };
    slow.wait_entered();
    let r = rt.clone();
    let got = finishes(move || {
        r.call("settings.get", json!({"key": "ui.sidebar_width"}))
            .unwrap()
    });
    assert_eq!(got["value"], 30, "{got}");
    assert!(!writer.is_finished(), "replied before the write finished");
    slow.release();
    writer.join().unwrap().unwrap();
    assert_eq!(file_data(&d.join("settings.json"))["ui.sidebar_width"], 30);
}

/// Counts the syncs of the file and holds the first write until released.
#[derive(Default)]
struct CountSyncs {
    syncs: std::sync::atomic::AtomicU64,
    slow: Slow,
}

impl Inject for CountSyncs {
    fn at(&self, step: Step, target: &std::path::Path) -> Option<Fault> {
        if step == Step::Sync {
            self.syncs.fetch_add(1, SeqCst);
        }
        self.slow.at(step, target)
    }
}

/// Callers that arrive while a write is in progress share the next one: 8 changes made while the
/// first write is held are covered by one more write, and every reply is durable.
#[test]
fn concurrent_callers_share_a_write() {
    let d = dir("f19-w-group");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let inj = Arc::new(CountSyncs::default());
    rt.work_w().set_inject(Some(inj.clone()));
    let mut threads = vec![];
    let first = {
        let rt = rt.clone();
        std::thread::spawn(move || rt.call("task.create", json!({"title": "first"})).unwrap())
    };
    inj.slow.wait_entered();
    for i in 0..8 {
        let rt = rt.clone();
        threads.push(std::thread::spawn(move || {
            rt.call("task.create", json!({"title": format!("t{i}")}))
                .unwrap()
        }));
    }
    // All eight are in memory (and so waiting on the write lock) before the first write ends.
    let t = Instant::now();
    while rt.work().locked().tasks.len() < 9 {
        assert!(t.elapsed() < DEADLINE, "the callers never arrived");
        std::thread::yield_now();
    }
    inj.slow.release();
    first.join().unwrap();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(tasks_on_disk(&d), 9);
    let syncs = inj.syncs.load(SeqCst);
    // One write for the first change, one for the eight that waited (two syncs each: the
    // temp file counts at `Sync`; the directory sync is a different step).
    assert_eq!(syncs, 2, "9 changes took {syncs} writes");
}

/// An older snapshot never replaces a newer one: with writers racing, the task count on disk
/// only ever grows, and the last write carries everything.
#[test]
fn racing_writers_never_put_an_older_snapshot_over_a_newer_one() {
    let d = dir("f19-w-order");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let done = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (d, done) = (d.clone(), done.clone());
        std::thread::spawn(move || {
            let mut seen = 0;
            while !done.load(SeqCst) {
                if let Ok(b) = std::fs::read(d.join("work").join("work.json")) {
                    let v: Value = serde_json::from_slice(&b).expect("a torn file was visible");
                    let n = v["data"]["tasks"].as_array().unwrap().len();
                    assert!(n >= seen, "the file went back from {seen} to {n} tasks");
                    seen = n;
                }
            }
        })
    };
    std::thread::scope(|sc| {
        for t in 0..6 {
            let rt = rt.clone();
            sc.spawn(move || {
                for i in 0..40 {
                    rt.call("task.create", json!({"title": format!("t{t}-{i}")}))
                        .unwrap();
                }
            });
        }
    });
    rt.flush_stores();
    done.store(true, SeqCst);
    watcher.join().unwrap();
    assert_eq!(tasks_on_disk(&d), 240);
}

/// Faults at every step of the atomic write, for both stores: the file is the old or the whole
/// new one, the failure shows in `core.health` (degraded), and the next flush heals it.
#[test]
fn a_fault_at_every_step_keeps_the_file_whole_and_is_reported_and_retried() {
    let faults = [
        Fault::Fail(std::io::ErrorKind::StorageFull),
        Fault::Fail(std::io::ErrorKind::PermissionDenied),
        Fault::Crash,
    ];
    let steps = [
        Step::Create,
        Step::Write,
        Step::Sync,
        Step::Rename,
        Step::DirSync,
    ];
    for store in ["work", "settings"] {
        for step in steps {
            for fault in faults {
                let name =
                    format!("f19-w-fault-{store}-{step:?}-{fault:?}").replace(['(', ')'], "");
                let d = dir(&name);
                let rt = Runtime::with_state(Some(d.join("layout.json")));
                fn w<'a>(rt: &'a Arc<Runtime>, store: &str) -> &'a Writer {
                    if store == "work" {
                        rt.work_w()
                    } else {
                        &rt.settings_w
                    }
                }
                let change = |rt: &Arc<Runtime>, n: u64| {
                    if store == "work" {
                        rt.call("task.create", json!({"title": format!("t{n}")}))
                            .unwrap();
                    } else {
                        rt.call(
                            "settings.set",
                            json!({"key": "ui.sidebar_width", "value": 20 + n}),
                        )
                        .unwrap();
                    }
                };
                let value = |d: &std::path::Path| -> u64 {
                    if store == "work" {
                        tasks_on_disk(d) as u64
                    } else {
                        file_data(&d.join("settings.json"))["ui.sidebar_width"]
                            .as_u64()
                            .unwrap()
                            - 20
                    }
                };
                change(&rt, 1);
                rt.flush_stores();
                let before = value(&d);
                assert_eq!(before, 1, "{name}");
                w(&rt, store).set_inject(Some(Arc::new(At(step, fault))));
                change(&rt, 2);
                // A fault leaves the old file, or after the rename the new one; never a torn one.
                let on_disk = value(&d);
                let expected = if step == Step::DirSync { 2 } else { 1 };
                eprintln!(
                    "F19-07 | {store} {step:?} {fault:?} | disk {expected} | observed {on_disk}"
                );
                assert_eq!(on_disk, expected, "{name}");
                let h = rt.call("core.health", json!({})).unwrap();
                assert_eq!(h["status"], "degraded", "{name}: {h}");
                assert!(
                    h["write_failures"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|f| f["store"] == store),
                    "{name}: {h}"
                );
                // A restart after the failure loads a whole store (the crash case: what is on disk).
                let again = Runtime::with_state(Some(d.join("layout.json")));
                let seen = if store == "work" {
                    again.work().locked().tasks.len() as u64
                } else {
                    again.settings.locked().values["ui.sidebar_width"]
                        .as_u64()
                        .unwrap()
                        - 20
                };
                assert_eq!(seen, on_disk, "{name}: a restart sees what is on disk");
                drop(again);
                // The disk comes back: the next flush writes the newest state and clears the signal.
                w(&rt, store).set_inject(None);
                rt.flush_stores();
                assert_eq!(value(&d), 2, "{name}: the retry wrote the newest state");
                let h = rt.call("core.health", json!({})).unwrap();
                assert!(
                    h["write_failures"].as_array().unwrap().is_empty(),
                    "{name}: {h}"
                );
            }
        }
    }
}

/// A freeze (rollback, newer file, poisoned lock, handoff) wins over a change that is waiting to
/// be written: nothing is written, and the dropped change is signalled.
#[test]
fn a_freeze_beats_a_pending_write() {
    let d = dir("f19-w-freeze");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("task.create", json!({"title": "a"})).unwrap();
    let file = d.join("work").join("work.json");
    let before = std::fs::read(&file).unwrap();
    // The disk refuses the next write, so change b is pending ...
    rt.work_w().set_inject(Some(Arc::new(At(
        Step::Rename,
        Fault::Fail(std::io::ErrorKind::PermissionDenied),
    ))));
    rt.call("task.create", json!({"title": "b"})).unwrap();
    assert!(rt.work_w().pending());
    // ... and a freeze lands before the retry (what `store.rollback` does: the write lock first).
    {
        let _writes = rt.work_w().hold();
        rt.work().locked().store.frozen = Some("rolled back".into());
    }
    rt.work_w().set_inject(None);
    rt.flush_stores();
    assert_eq!(
        std::fs::read(&file).unwrap(),
        before,
        "a frozen store was written"
    );
    assert!(
        rt.work().locked().store.change_dropped,
        "the change dropped by the freeze was not signalled"
    );
    assert!(
        !rt.work_w().pending(),
        "a dropped change is not retried forever"
    );
}

/// What a failed save left in memory is written by an orderly stop at once, not by the 5 s timer.
#[test]
fn shutdown_writes_what_a_failed_save_left_behind() {
    let d = dir("f19-w-shutdown");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("task.create", json!({"title": "a"})).unwrap();
    rt.work_w().set_inject(Some(Arc::new(At(
        Step::Create,
        Fault::Fail(std::io::ErrorKind::StorageFull),
    ))));
    rt.call("task.create", json!({"title": "b"})).unwrap();
    assert_eq!(tasks_on_disk(&d), 1);
    rt.work_w().set_inject(None);
    rt.shutdown(Duration::from_secs(5));
    assert_eq!(tasks_on_disk(&d), 2);
}

/// `privacy.delete` leaves the data gone from disk before it replies.
#[test]
fn privacy_delete_is_on_disk_before_the_reply() {
    let d = dir("f19-w-privacy");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("task.create", json!({"title": "a"})).unwrap();
    rt.call(
        "settings.set",
        json!({"key": "ui.sidebar_width", "value": 33}),
    )
    .unwrap();
    assert_eq!(tasks_on_disk(&d), 1);
    rt.call(
        "privacy.delete",
        json!({"what": ["tasks", "settings"], "confirm": "delete"}),
    )
    .unwrap();
    assert_eq!(tasks_on_disk(&d), 0);
    assert!(
        file_data(&d.join("settings.json"))
            .get("ui.sidebar_width")
            .is_none()
    );
}

/// A blob is deleted only after the record that named it is gone from disk.
#[test]
fn a_gc_blob_is_deleted_only_after_its_record_removal_is_durable() {
    let d = dir("f19-w-gc");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let a = rt
        .call(
            "attachment.put",
            json!({"name": "n.txt", "media_type": "text/plain", "data": "aGVsbG8="}),
        )
        .unwrap();
    let blob = d
        .join("work")
        .join("blobs")
        .join(a["sha256"].as_str().unwrap());
    assert!(blob.exists());
    // The disk refuses the write that removes the record: the blob must stay.
    rt.work_w().set_inject(Some(Arc::new(At(
        Step::Rename,
        Fault::Fail(std::io::ErrorKind::PermissionDenied),
    ))));
    rt.call("attachment.gc", json!({})).unwrap();
    assert!(
        blob.exists(),
        "the blob was deleted before its record's removal was durable"
    );
    assert_eq!(
        file_data(&d.join("work").join("work.json"))["attachments"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    // The retry writes the removal, and only then is the blob deleted.
    rt.work_w().set_inject(None);
    rt.flush_stores();
    assert!(!blob.exists());
    assert_eq!(
        file_data(&d.join("work").join("work.json"))["attachments"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
}

/// After the state directory is handed to a successor, this runtime never writes the files again
/// and refuses changes; if the handoff does not happen the freeze is lifted and the files are
/// written again.
#[test]
fn a_handed_off_runtime_never_writes_over_its_successor() {
    let d = dir("f19-w-handoff");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("task.create", json!({"title": "a"})).unwrap();
    rt.release_state_lock();
    let successor = std::fs::read(d.join("work").join("work.json")).unwrap();
    // Settings were written at start (the approved record); the handoff must leave them be.
    let settings = std::fs::read(d.join("settings.json")).unwrap();
    for e in [
        rt.call("task.create", json!({"title": "b"})).unwrap_err(),
        rt.call(
            "settings.set",
            json!({"key": "ui.sidebar_width", "value": 31}),
        )
        .unwrap_err(),
    ] {
        assert_eq!(e.code, "unavailable", "{e:?}");
    }
    rt.flush_stores();
    assert_eq!(
        std::fs::read(d.join("work").join("work.json")).unwrap(),
        successor,
        "the old runtime wrote over the successor"
    );
    assert_eq!(
        std::fs::read(d.join("settings.json")).unwrap(),
        settings,
        "the old runtime wrote settings over its successor"
    );
    let h = rt.call("core.health", json!({})).unwrap();
    assert_eq!(h["status"], "degraded", "{h}");
    // The handoff did not happen.
    rt.retake_state_lock();
    rt.call("task.create", json!({"title": "c"})).unwrap();
    assert_eq!(tasks_on_disk(&d), 2);
}

/// A live handoff must seal the stores written outside the settings/work/`more` machinery too:
/// key bindings, privacy patterns and the usage ledger. The old daemon accepts changes in memory
/// but writes none of the successor's files; a handoff that does not happen writes them again.
#[test]
fn a_handoff_also_seals_keys_privacy_and_usage() {
    let d = dir("f19-w-handoff-seal");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call(
        "keys.bind",
        json!({"chord": "ctrl+g z", "action": "pane.zoom"}),
    )
    .unwrap();
    rt.call("privacy.config", json!({"redact": ["hunter2-token"]}))
        .unwrap();
    rt.call(
        "usage.record",
        json!({"agent": "claude", "source_label": "reported", "run": "r1",
            "model": "m1", "input_tokens": 100, "output_tokens": 50}),
    )
    .unwrap();
    let keys_file = d.join("keybindings.json");
    let privacy_file = d.join("privacy.json");
    let usage_file = d.join("usage.json");
    let read = |p: &std::path::Path| std::fs::read(p).unwrap();
    let (k0, p0, u0) = (read(&keys_file), read(&privacy_file), read(&usage_file));

    rt.release_state_lock();

    // The changes are taken in memory but written nowhere: the successor owns the files now.
    rt.call(
        "keys.bind",
        json!({"chord": "ctrl+g x", "action": "pane.zoom"}),
    )
    .unwrap();
    assert_eq!(
        rt.call("privacy.config", json!({"redact": ["other-secret"]}))
            .unwrap_err()
            .code,
        "store_frozen"
    );
    rt.call(
        "usage.record",
        json!({"agent": "claude", "source_label": "reported", "run": "r1",
            "model": "m1", "input_tokens": 7, "output_tokens": 7}),
    )
    .unwrap();

    assert_eq!(
        read(&keys_file),
        k0,
        "key bindings written over the successor"
    );
    assert_eq!(
        read(&privacy_file),
        p0,
        "privacy written over the successor"
    );
    assert_eq!(read(&usage_file), u0, "usage written over the successor");

    // The handoff did not happen: the stores are ours again and write what memory holds.
    rt.retake_state_lock();
    assert_ne!(
        read(&keys_file),
        k0,
        "the binding made while handed off must be written after retake"
    );
}

/// gc dooms a blob, its record removal cannot be written, the same content is put again (the
/// record is live, acknowledged), the disk heals: the live blob must survive the next write.
#[test]
fn a_blob_put_again_after_gc_is_never_deleted_by_the_pending_gc() {
    let d = dir("f19-w-gc-put");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let put = |rt: &Arc<Runtime>| {
        rt.call(
            "attachment.put",
            json!({"name": "n.txt", "media_type": "text/plain", "data": "aGVsbG8="}),
        )
        .unwrap()["sha256"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let h = put(&rt);
    let blob = d.join("work").join("blobs").join(&h);
    rt.work_w().set_inject(Some(Arc::new(At(
        Step::Rename,
        Fault::Fail(std::io::ErrorKind::PermissionDenied),
    ))));
    rt.call("attachment.gc", json!({})).unwrap();
    assert_eq!(put(&rt), h);
    rt.work_w().set_inject(None);
    rt.call("task.create", json!({"title": "heal"})).unwrap();
    assert!(blob.exists(), "the live attachment's blob was deleted");
    assert!(rt.call("attachment.get", json!({"sha256": h})).is_ok());
}

/// The same race with no failure: gc and put of the same content from two threads.
#[test]
fn gc_racing_a_put_of_the_same_content_never_leaves_a_record_without_its_blob() {
    let d = dir("f19-w-gc-race");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let put = |rt: &Arc<Runtime>| {
        rt.call(
            "attachment.put",
            json!({"name": "n.txt", "media_type": "text/plain", "data": "aGVsbG8="}),
        )
        .unwrap()["sha256"]
            .as_str()
            .unwrap()
            .to_string()
    };
    for round in 0..150 {
        put(&rt);
        let r2 = rt.clone();
        let t = std::thread::spawn(move || {
            r2.call("attachment.gc", json!({})).unwrap();
        });
        let h = put(&rt);
        t.join().unwrap();
        let listed = rt
            .call("attachment.list", json!({}))
            .unwrap()
            .to_string()
            .contains(&h);
        if listed {
            assert!(
                rt.call("attachment.get", json!({"sha256": h})).is_ok(),
                "round {round}: a listed attachment has no blob"
            );
        }
    }
}

/// `privacy.delete` does not claim a deletion the disk refused.
#[test]
fn privacy_delete_reports_a_write_the_disk_refused() {
    let d = dir("f19-w-privacy-fail");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let a = rt
        .call(
            "attachment.put",
            json!({"name": "n.txt", "media_type": "text/plain", "data": "aGVsbG8="}),
        )
        .unwrap();
    let blob = d
        .join("work")
        .join("blobs")
        .join(a["sha256"].as_str().unwrap());
    rt.work_w().set_inject(Some(Arc::new(At(
        Step::Rename,
        Fault::Fail(std::io::ErrorKind::PermissionDenied),
    ))));
    let r = rt
        .call(
            "privacy.delete",
            json!({"what": ["attachments"], "confirm": "delete"}),
        )
        .unwrap();
    assert_eq!(r["complete"], false, "{r}");
    assert!(
        r["failed"].to_string().contains("could not be written"),
        "{r}"
    );
    assert!(
        blob.exists(),
        "the blob went before its record's removal was durable"
    );
    // The retry succeeds and the data is gone.
    rt.work_w().set_inject(None);
    rt.flush_stores();
    assert!(!blob.exists());
}

/// A change is refused, never acknowledged, once the state has been handed off; every
/// acknowledged change is on disk when the successor reads it; and a runtime that cannot get the
/// directory back stays frozen.
#[test]
fn after_a_handoff_changes_are_refused_not_acknowledged() {
    let d = dir("f19-w-handoff-race");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let (rt, stop) = (rt.clone(), stop.clone());
        std::thread::spawn(move || {
            let (mut acked, mut refused, mut n) = (vec![], 0, 0);
            while !stop.load(SeqCst) {
                n += 1;
                match rt.call("task.create", json!({"title": format!("w{n}")})) {
                    Ok(v) => acked.push(v["id"].as_str().unwrap().to_string()),
                    Err(e) => {
                        assert!(
                            matches!(e.code.as_str(), "unavailable" | "outcome_uncertain"),
                            "{e:?}"
                        );
                        refused += 1;
                    }
                }
            }
            (acked, refused)
        })
    };
    while rt.work().locked().tasks.len() < 50 {
        assert!(
            !writer.is_finished(),
            "the writer gave up (its panic says why)"
        );
        std::thread::yield_now();
    }
    rt.release_state_lock();
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(100) {
        std::thread::yield_now();
    }
    stop.store(true, SeqCst);
    let (acked, refused) = writer.join().unwrap();
    assert!(refused > 0, "nothing was refused after the handoff");
    // What the successor would read: every acknowledged id, and nothing from after the release.
    let on_disk: Vec<String> = file_data(&d.join("work").join("work.json"))["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();
    for id in &acked {
        assert!(
            on_disk.contains(id),
            "{id} was acknowledged but is not on disk"
        );
    }
    // Another process takes the directory: the freeze stays and so does the refusal.
    let claim = crate::statelock::acquire(d.as_path()).unwrap();
    rt.retake_state_lock();
    let e = rt
        .call("task.create", json!({"title": "late"}))
        .unwrap_err();
    assert_eq!(e.code, "unavailable");
    drop(claim);
    // The directory is free again: this runtime takes it back and works.
    rt.retake_state_lock();
    rt.call("task.create", json!({"title": "back"})).unwrap();
    assert!(tasks_on_disk(&d) > on_disk.len());
}

/// A rollback waits for a write in progress: the restored file is not overwritten by it.
#[test]
fn a_work_rollback_waits_for_a_write_in_progress() {
    let d = dir("f19-w-rollback");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("task.create", json!({"title": "a"})).unwrap();
    let file = d.join("work").join("work.json");
    let restored = br#"{"tasks":[],"records":[]}"#.to_vec();
    std::fs::write(crate::store_schema::backup_path(&file, 0), &restored).unwrap();
    let slow = Arc::new(Slow::default());
    rt.work_w().set_inject(Some(slow.clone()));
    let writer = {
        let rt = rt.clone();
        std::thread::spawn(move || rt.call("task.create", json!({"title": "b"})).map(|_| ()))
    };
    slow.wait_entered();
    let roll = {
        let rt = rt.clone();
        std::thread::spawn(move || rt.call("state.rollback", json!({"store": "work"})))
    };
    // The rollback is waiting for the write lock: it has not restored anything yet.
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(200) {
        std::thread::yield_now();
    }
    assert!(
        !roll.is_finished(),
        "the rollback did not wait for the write"
    );
    slow.release();
    writer.join().unwrap().unwrap();
    roll.join().unwrap().unwrap();
    assert_eq!(
        std::fs::read(&file).unwrap(),
        restored,
        "the write overwrote the restore"
    );
}

/// A freeze of any kind landing while a change waits for the write lock drops the change: it is
/// never acknowledged (it is not on disk), and says so with `outcome_uncertain`.
#[test]
fn a_freeze_landing_while_a_change_waits_is_never_acknowledged() {
    for store in ["work", "settings"] {
        for freeze in ["poisoned", "handed off", "rolled back"] {
            let d = dir(&format!(
                "f19-w-freeze-wait-{store}-{}",
                freeze.replace(' ', "-")
            ));
            let rt = Runtime::with_state(Some(d.join("layout.json")));
            let change = |rt: &Arc<Runtime>, n: u64| {
                if store == "work" {
                    rt.call("task.create", json!({"title": format!("t{n}")}))
                } else {
                    rt.call(
                        "settings.set",
                        json!({"key": "ui.sidebar_width", "value": 20 + n}),
                    )
                }
            };
            let pending_in_memory = |rt: &Arc<Runtime>| {
                if store == "work" {
                    rt.work().locked().tasks.len() >= 2
                } else {
                    rt.settings.locked().values["ui.sidebar_width"] == json!(22)
                }
            };
            change(&rt, 1).unwrap();
            let writer = if store == "work" {
                rt.work_w()
            } else {
                &rt.settings_w
            };
            let gate = writer.hold();
            let b = {
                let rt = rt.clone();
                std::thread::spawn(move || {
                    if store == "work" {
                        rt.call("task.create", json!({"title": "t2"}))
                    } else {
                        rt.call(
                            "settings.set",
                            json!({"key": "ui.sidebar_width", "value": 22}),
                        )
                    }
                })
            };
            let t = Instant::now();
            while !pending_in_memory(&rt) {
                assert!(t.elapsed() < DEADLINE, "the change never arrived");
                std::thread::yield_now();
            }
            match freeze {
                "poisoned" => {
                    let rt = rt.clone();
                    let _ = std::thread::spawn(move || {
                        if store == "work" {
                            let _g = rt.work().locked();
                            panic!("poison the work lock");
                        } else {
                            let _g = rt.settings.locked();
                            panic!("poison the settings lock");
                        }
                    })
                    .join();
                }
                other => {
                    let why = if other == "handed off" {
                        crate::runtime::HANDED_OFF
                    } else {
                        "rolled back"
                    };
                    if store == "work" {
                        rt.work().locked().store.frozen = Some(why.into());
                    } else {
                        rt.settings.locked().store.frozen = Some(why.into());
                    }
                }
            }
            drop(gate);
            let r = b.join().unwrap();
            let e = r.expect_err(&format!(
                "{store}/{freeze}: acknowledged an unwritten change"
            ));
            assert_eq!(e.code, "outcome_uncertain", "{store}/{freeze}: {e:?}");
            if store == "work" {
                assert_eq!(tasks_on_disk(&d), 1, "{store}/{freeze}");
            } else {
                assert_eq!(
                    file_data(&d.join("settings.json"))["ui.sidebar_width"],
                    21,
                    "{store}/{freeze}"
                );
            }
        }
    }
}

/// A save the disk refused is written by the handoff before the successor reads the files.
#[test]
fn a_handoff_writes_a_failed_save_first() {
    let d = dir("f19-w-handoff-flush");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("task.create", json!({"title": "a"})).unwrap();
    rt.work_w().set_inject(Some(Arc::new(At(
        Step::Rename,
        Fault::Fail(std::io::ErrorKind::PermissionDenied),
    ))));
    rt.call("task.create", json!({"title": "b"})).unwrap();
    assert_eq!(tasks_on_disk(&d), 1);
    rt.work_w().set_inject(None);
    rt.release_state_lock();
    assert_eq!(tasks_on_disk(&d), 2);
}

/// The layout file and its id marks belong to the successor after a handoff: layout changes are
/// refused, the files stay as they are, and taking the state back makes them work again.
#[test]
fn a_handed_off_runtime_does_not_write_the_layout_or_its_marks() {
    let d = dir("f19-w-handoff-layout");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    rt.call("workspace.create", json!({"name": "one"})).unwrap();
    let layout = std::fs::read(d.join("layout.json")).unwrap();
    let mark = std::fs::read(d.join("layout-id-hwm")).unwrap();
    rt.release_state_lock();
    let e = rt
        .call("workspace.create", json!({"name": "two"}))
        .unwrap_err();
    assert_eq!(e.code, "unavailable");
    rt.save_layout();
    assert_eq!(std::fs::read(d.join("layout.json")).unwrap(), layout);
    assert_eq!(std::fs::read(d.join("layout-id-hwm")).unwrap(), mark);
    rt.retake_state_lock();
    rt.call("workspace.create", json!({"name": "two"})).unwrap();
    assert_ne!(std::fs::read(d.join("layout.json")).unwrap(), layout);
}

/// gc (its write refused), the same content put again (its write stalls), a second gc applied to
/// memory while it stalls: the put's write names the blob, so its reap must not delete it.
#[test]
fn a_blob_named_by_the_file_just_written_is_never_reaped() {
    let d = dir("f19-w-gc-put-stall");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let data = json!({"name": "n.txt", "media_type": "text/plain", "data": "aGVsbG8="});
    let h = rt.call("attachment.put", data.clone()).unwrap()["sha256"]
        .as_str()
        .unwrap()
        .to_string();
    let blob = d.join("work").join("blobs").join(&h);
    rt.work_w().set_inject(Some(Arc::new(At(
        Step::Rename,
        Fault::Fail(std::io::ErrorKind::PermissionDenied),
    ))));
    rt.call("attachment.gc", json!({})).unwrap();
    let slow = Arc::new(Slow::default());
    rt.work_w().set_inject(Some(slow.clone()));
    let put = {
        let (rt, data) = (rt.clone(), data.clone());
        std::thread::spawn(move || rt.call("attachment.put", data))
    };
    slow.wait_entered();
    {
        // A second gc, applied to memory while the put's write stalls (not yet written).
        let mut s = rt.work().locked();
        s.attachment_gc();
        s.save();
    }
    slow.release();
    put.join().unwrap().unwrap();
    assert!(blob.exists(), "the blob the written file names was deleted");
    assert!(
        std::fs::read_to_string(d.join("work").join("work.json"))
            .unwrap()
            .contains(&h)
    );
    // The second gc is written next, and only then may the blob go.
    rt.flush_stores();
    assert!(!blob.exists());
}

/// After a handoff no layout id is issued: every acknowledged layout change is in the successor's
/// view and none of its ids can be issued again.
#[test]
fn after_a_handoff_layout_changes_and_session_ids_are_refused() {
    let d = dir("f19-w-handoff-ids");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let (rt, stop) = (rt.clone(), stop.clone());
        std::thread::spawn(move || {
            let (mut acked, mut refused) = (vec![], 0);
            while !stop.load(SeqCst) {
                match rt.call("workspace.create", json!({"name": "w"})) {
                    Ok(v) => acked.push(v["workspace"].as_str().unwrap().to_string()),
                    Err(e) => {
                        assert!(
                            matches!(e.code.as_str(), "unavailable" | "outcome_uncertain"),
                            "{e:?}"
                        );
                        refused += 1;
                    }
                }
            }
            (acked, refused)
        })
    };
    let t0 = Instant::now();
    while rt.model.locked().workspaces.len() < 4 {
        assert!(t0.elapsed() < DEADLINE, "no workspace was created");
        std::thread::yield_now();
    }
    rt.release_state_lock();
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(100) {
        std::thread::yield_now();
    }
    stop.store(true, SeqCst);
    let (acked, refused) = writer.join().unwrap();
    assert!(
        refused > 0,
        "no layout change was refused after the handoff"
    );
    // What the successor starts from: the layout file (and mark) hold every acknowledged id.
    let successor = Runtime::with_state(Some(d.join("layout.json")));
    let seen = successor.model.locked().workspaces.len();
    // Every acknowledged workspace is there (a change refused as uncertain may be there too).
    assert!(
        seen >= acked.len(),
        "{seen} workspaces in the successor for {} acknowledged",
        acked.len()
    );
    let fresh = successor
        .call("workspace.create", json!({"name": "new"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        !acked.contains(&fresh),
        "{fresh} was acknowledged by the old daemon and issued again"
    );
    // A bare session create is refused too.
    assert_eq!(
        rt.call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 30"]})
        )
        .unwrap_err()
        .code,
        "unavailable"
    );
}

/// `acknowledge` replies Ok only for a change that is on disk, or whose write the disk refused
/// with the store still live; never for one a freeze dropped.
#[test]
fn acknowledge_tells_a_dropped_change_from_a_refused_write() {
    use std::cell::Cell;
    let rt = Runtime::new();
    let run = |covered_first: u64, covered_after: u64, frozen: [bool; 2]| {
        let cov = Cell::new(covered_first);
        let calls = Cell::new(0usize);
        let flushes = Cell::new(0usize);
        let r = rt.acknowledge(
            5,
            |_| {
                flushes.set(flushes.get() + 1);
                if flushes.get() == 2 {
                    cov.set(covered_after);
                }
            },
            || cov.get(),
            || 9,
            || {
                let i = calls.get().min(1);
                calls.set(calls.get() + 1);
                frozen[i]
            },
        );
        (r.is_ok(), flushes.get())
    };
    // On disk at once.
    assert_eq!(run(5, 5, [false, false]), (true, 1));
    // Dropped by a freeze that stays: refused.
    assert_eq!(run(0, 0, [true, true]), (false, 1));
    // Freeze lifted meanwhile, the second write covers it: acknowledged after that write.
    assert_eq!(run(0, 9, [false, false]), (true, 2));
    // Not frozen, then frozen again before the second write covered anything: refused.
    assert_eq!(run(0, 0, [false, true]), (false, 2));
    // Not frozen and the disk refused both: acknowledged (memory is the truth, health says so).
    assert_eq!(run(0, 0, [false, false]), (true, 2));
}
