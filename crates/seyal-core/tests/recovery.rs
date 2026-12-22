//! F11: recovery from crashes and persistence failures. Every test runs under its own directory
//! inside the private test root (`mod common`), injects faults through `private::Inject` or with
//! real permission errors, and polls with deadlines (no fixed sleeps). The `F11 |` lines record,
//! per case, the injected fault point, the expected on-disk state and the observed one.
mod common;

use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde_json::{Value, json};
use seyal_core::{
    layout::Model,
    persistence::persist,
    private::{self, Fault, Inject, Step},
    runtime::Runtime,
    store_schema,
};

/// Faults to inject, by step; optionally a forced temp suffix for the first attempt.
#[derive(Default)]
struct Plan {
    faults: Vec<(Step, Fault)>,
    first_suffix: Option<String>,
    seen: Mutex<Vec<Step>>,
}

impl Plan {
    fn at(step: Step, fault: Fault) -> Plan {
        Plan {
            faults: vec![(step, fault)],
            ..Default::default()
        }
    }
}

impl Inject for Plan {
    fn at(&self, step: Step, _target: &Path) -> Option<Fault> {
        self.seen.lock().unwrap().push(step);
        self.faults
            .iter()
            .find(|(s, _)| *s == step)
            .map(|(_, f)| *f)
    }
    fn temp_suffix(&self, attempt: u32) -> Option<String> {
        self.first_suffix.clone().filter(|_| attempt == 0)
    }
}

fn dir(name: &str) -> PathBuf {
    common::unique_dir(name)
}

fn names(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn temps(d: &Path) -> Vec<String> {
    names(d)
        .into_iter()
        .filter(|n| n.contains(".tmp-"))
        .collect()
}

/// A directory the test cannot write to (restored on drop so the private root can be removed).
struct ReadOnly(PathBuf);
impl ReadOnly {
    fn new(d: &Path) -> ReadOnly {
        fs::set_permissions(d, fs::Permissions::from_mode(0o500)).unwrap();
        ReadOnly(d.to_path_buf())
    }
}
impl Drop for ReadOnly {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
}

const OLD: &[u8] = b"old-complete-content";
const NEW: &[u8] = b"new-complete-content-that-is-longer";

// ---------------------------------------------------------------- crash / fault matrix

/// What the target holds after a failed write and what the directory still contains.
struct Expect {
    target: &'static [u8],
    temp_left: bool,
    error: bool,
}

#[test]
fn a_fault_at_every_write_step_leaves_the_old_or_the_whole_new_file() {
    use Fault::{Crash, Fail};
    let enospc = Fail(ErrorKind::StorageFull);
    let eacces = Fail(ErrorKind::PermissionDenied);
    let eio = Fail(ErrorKind::Other);
    #[rustfmt::skip]
    let cases: Vec<(Step, Fault, Expect)> = vec![
        (Step::Create,  enospc, Expect { target: OLD, temp_left: false, error: true }),
        (Step::Create,  eacces, Expect { target: OLD, temp_left: false, error: true }),
        (Step::Create,  Crash,  Expect { target: OLD, temp_left: false, error: true }),
        (Step::Write,   enospc, Expect { target: OLD, temp_left: false, error: true }),
        (Step::Write,   eio,    Expect { target: OLD, temp_left: false, error: true }),
        (Step::Write,   Crash,  Expect { target: OLD, temp_left: true,  error: true }),
        (Step::Sync,    eio,    Expect { target: OLD, temp_left: false, error: true }),
        (Step::Sync,    Crash,  Expect { target: OLD, temp_left: true,  error: true }),
        (Step::Rename,  eio,    Expect { target: OLD, temp_left: false, error: true }),
        (Step::Rename,  eacces, Expect { target: OLD, temp_left: false, error: true }),
        (Step::Rename,  Crash,  Expect { target: OLD, temp_left: true,  error: true }),
        // The rename happened: the new content is complete and in place, durability unknown.
        (Step::DirSync, eio,    Expect { target: NEW, temp_left: false, error: true }),
        (Step::DirSync, Crash,  Expect { target: NEW, temp_left: false, error: true }),
    ];
    for (step, fault, want) in cases {
        let d = dir("matrix");
        let f = d.join("state.json");
        private::write_durable(&f, OLD).unwrap();
        let r = private::write_injected(&f, NEW, true, &Plan::at(step, fault));
        let on_disk = fs::read(&f).unwrap();
        let left = temps(&d);
        eprintln!(
            "F11 | {step:?} {fault:?} | expected target={} temp_left={} error={} | observed target={} temp_left={left:?} error={}",
            String::from_utf8_lossy(want.target),
            want.temp_left,
            want.error,
            String::from_utf8_lossy(&on_disk),
            r.is_err()
        );
        assert_eq!(r.is_err(), want.error, "{step:?} {fault:?}");
        assert_eq!(on_disk, want.target, "{step:?} {fault:?}: target");
        assert_eq!(
            !left.is_empty(),
            want.temp_left,
            "{step:?} {fault:?}: {left:?}"
        );
        // Whatever a crash left behind is a stranger's temp file: never the target, and the next
        // start removes it.
        if want.temp_left {
            assert_eq!(private::sweep_temps(&f), 1, "{step:?}");
            assert!(temps(&d).is_empty());
        }
        assert_eq!(
            names(&d).len(),
            1,
            "only the state file remains: {:?}",
            names(&d)
        );
        // The write after a failure works (nothing is stuck).
        private::write_durable(&f, NEW).unwrap();
        assert_eq!(fs::read(&f).unwrap(), NEW);
    }
}

#[test]
fn a_first_write_that_fails_leaves_no_file_not_a_partial_one() {
    for step in [Step::Create, Step::Write, Step::Sync, Step::Rename] {
        let d = dir("first");
        let f = d.join("state.json");
        let r = private::write_injected(
            &f,
            NEW,
            true,
            &Plan::at(step, Fault::Fail(ErrorKind::StorageFull)),
        );
        eprintln!(
            "F11 | {step:?} disk full, no prior file | expected no file | observed exists={}",
            f.exists()
        );
        assert!(r.is_err());
        assert!(!f.exists(), "{step:?}");
        assert!(temps(&d).is_empty(), "{step:?}: {:?}", names(&d));
    }
}

#[test]
fn a_failed_cleanup_leaves_only_a_temp_file_that_the_next_start_removes() {
    let d = dir("cleanup");
    let f = d.join("state.json");
    private::write_durable(&f, OLD).unwrap();
    let plan = Plan {
        faults: vec![
            (Step::Write, Fault::Fail(ErrorKind::StorageFull)),
            (Step::Cleanup, Fault::Fail(ErrorKind::PermissionDenied)),
        ],
        ..Default::default()
    };
    assert!(private::write_injected(&f, NEW, true, &plan).is_err());
    eprintln!(
        "F11 | Write fails then Cleanup fails | expected old target + 1 stray temp | observed {:?}",
        names(&d)
    );
    assert_eq!(fs::read(&f).unwrap(), OLD);
    assert_eq!(temps(&d).len(), 1);
    assert_eq!(private::sweep_temps(&f), 1);
    assert_eq!(names(&d), ["state.json"]);
}

#[test]
fn success_leaves_no_temp_and_the_file_is_owner_only() {
    let d = dir("ok");
    let f = d.join("state.json");
    private::write_durable(&f, NEW).unwrap();
    assert_eq!(names(&d), ["state.json"]);
    assert_eq!(
        fs::metadata(&f).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

// ---------------------------------------------------------------- symlinks and temp names

#[test]
fn a_planted_symlink_at_the_temp_name_is_never_followed() {
    let d = dir("plant");
    let outside = dir("outside").join("victim");
    fs::write(&outside, "SECRET").unwrap();
    let f = d.join("state.json");
    let plan = Plan {
        first_suffix: Some("planted".into()),
        ..Default::default()
    };
    symlink(&outside, d.join(".state.json.tmp-planted")).unwrap();
    private::write_injected(&f, NEW, true, &plan).unwrap();
    eprintln!(
        "F11 | temp name collides with a symlink | expected outside file untouched, write succeeds | observed outside={:?}",
        fs::read(&outside).unwrap()
    );
    assert_eq!(fs::read(&outside).unwrap(), b"SECRET");
    assert_eq!(fs::read(&f).unwrap(), NEW);
    // The planted link is still there, untouched (the write used another name).
    assert!(
        fs::symlink_metadata(d.join(".state.json.tmp-planted"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn a_symlink_at_the_target_is_replaced_not_followed() {
    let d = dir("target-link");
    let outside = dir("outside2").join("victim");
    fs::write(&outside, "SECRET").unwrap();
    let f = d.join("state.json");
    symlink(&outside, &f).unwrap();
    private::write_durable(&f, NEW).unwrap();
    assert_eq!(
        fs::read(&outside).unwrap(),
        b"SECRET",
        "the file the link pointed to is untouched"
    );
    assert!(!fs::symlink_metadata(&f).unwrap().file_type().is_symlink());
    assert_eq!(fs::read(&f).unwrap(), NEW);
}

#[test]
fn temp_files_are_private_and_unique_per_writer() {
    let d = dir("tempmode");
    let f = d.join("state.json");
    // A crash at rename leaves the temp file as it was: owner-only, with its own name.
    let _ = private::write_injected(&f, NEW, true, &Plan::at(Step::Rename, Fault::Crash));
    let _ = private::write_injected(&f, NEW, true, &Plan::at(Step::Rename, Fault::Crash));
    let t = temps(&d);
    assert_eq!(t.len(), 2, "two writers never share a temp name: {t:?}");
    for n in t {
        let m = fs::metadata(d.join(&n)).unwrap().permissions().mode() & 0o777;
        assert_eq!(m, 0o600, "{n}");
    }
}

#[test]
fn concurrent_writers_never_mix_content() {
    let d = dir("concurrent");
    let f = Arc::new(d.join("state.json"));
    let hs: Vec<_> = (0..8u8)
        .map(|i| {
            let f = f.clone();
            std::thread::spawn(move || {
                for _ in 0..25 {
                    private::write_durable(&f, &vec![b'a' + i; 4096]).unwrap();
                }
            })
        })
        .collect();
    for h in hs {
        h.join().unwrap();
    }
    let got = fs::read(&*f).unwrap();
    assert_eq!(got.len(), 4096);
    assert!(
        got.iter().all(|b| *b == got[0]),
        "the file is one writer's whole payload"
    );
    assert_eq!(names(&d), ["state.json"], "no temp files left");
}

#[test]
fn the_sweep_spares_a_live_processes_temp_file_and_other_files() {
    let d = dir("sweep");
    let f = d.join("state.json");
    // pid 1 is alive; its temp file may be mid-write. A dead pid's is removed.
    fs::write(d.join(".state.json.tmp-1-0-0"), "x").unwrap();
    fs::write(d.join(".state.json.tmp-999999999-0-0"), "x").unwrap();
    fs::write(d.join("state.json.keep"), "x").unwrap();
    fs::write(d.join(".other.json.tmp-999999999-0-0"), "x").unwrap();
    assert_eq!(private::sweep_temps(&f), 1);
    assert_eq!(
        names(&d),
        [
            ".other.json.tmp-999999999-0-0",
            ".state.json.tmp-1-0-0",
            "state.json.keep"
        ]
    );
}

// ---------------------------------------------------------------- bad input and bounded errors

#[test]
fn a_file_over_the_cap_is_never_read_whole() {
    let d = dir("cap");
    let f = d.join("big");
    fs::write(&f, vec![b'x'; 1000]).unwrap();
    let e = private::read_bounded(&f, 999).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidData);
    assert_eq!(private::read_bounded(&f, 1000).unwrap().len(), 1000);
}

#[test]
fn a_truncated_store_is_set_aside_whole_and_the_store_starts_empty() {
    let d = dir("truncated");
    let f = d.join("settings.json");
    let whole = serde_json::to_vec(&json!({"store_schema": 1, "data": {"a": "b"}})).unwrap();
    let cut = &whole[..whole.len() - 7];
    fs::write(&f, cut).unwrap();
    let (payload, st) = store_schema::open(&f, 1, &|_, p| Some(p));
    let q = st.quarantined.clone().expect("quarantined");
    eprintln!(
        "F11 | truncated file at open | expected set aside intact, nothing loaded | observed payload={payload:?} aside={}",
        q.display()
    );
    assert!(payload.is_none() && st.frozen.is_none());
    assert_eq!(
        fs::read(&q).unwrap(),
        cut,
        "the original bytes are preserved"
    );
    assert!(!f.exists());
    // Two bad files in a row never overwrite each other's copy.
    fs::write(&f, b"{ also bad").unwrap();
    let (_, st2) = store_schema::open(&f, 1, &|_, p| Some(p));
    assert_ne!(st2.quarantined.unwrap(), q);
    assert_eq!(fs::read(&q).unwrap(), cut);
}

#[test]
fn json_that_is_not_the_stores_shape_is_set_aside_not_overwritten() {
    let d = dir("shape");
    let f = d.join("tokens.json");
    let body = serde_json::to_vec(&json!({"store_schema": 1, "data": {"not": "a list"}})).unwrap();
    fs::write(&f, &body).unwrap();
    let (v, st) = store_schema::open_as::<Vec<String>>(&f, 1, &|_, p| Some(p));
    assert!(v.is_none());
    let q = st.quarantined.expect("set aside");
    assert_eq!(fs::read(q).unwrap(), body);
    assert!(!f.exists(), "an empty store will not overwrite it");
}

#[test]
fn a_newer_file_is_frozen_and_left_byte_for_byte() {
    let d = dir("newer");
    let f = d.join("settings.json");
    let body = serde_json::to_vec(&json!({"store_schema": 99, "data": {"x": 1}})).unwrap();
    fs::write(&f, &body).unwrap();
    let (v, st) = store_schema::open(&f, 1, &|_, p| Some(p));
    assert!(v.is_none());
    assert!(st.frozen.as_deref().unwrap().contains("newer"));
    assert_eq!(fs::read(&f).unwrap(), body);
    assert_eq!(names(&d), ["settings.json"], "no backup, no quarantine");
}

#[test]
fn an_unreadable_file_freezes_the_store_instead_of_looking_empty() {
    let d = dir("unreadable");
    let f = d.join("settings.json");
    let body = serde_json::to_vec(&json!({"store_schema": 1, "data": {"x": 1}})).unwrap();
    fs::write(&f, &body).unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o000)).unwrap();
    let (v, st) = store_schema::open(&f, 1, &|_, p| Some(p));
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(v.is_none());
    assert!(
        st.frozen.as_deref().unwrap().contains("unreadable"),
        "{st:?}"
    );
    assert_eq!(fs::read(&f).unwrap(), body, "left untouched");
}

#[test]
fn an_oversized_file_freezes_the_store_untouched() {
    let d = dir("oversize");
    let f = d.join("settings.json");
    let h = fs::File::create(&f).unwrap();
    h.set_len(private::MAX_STATE_BYTES + 1).unwrap(); // sparse: no real disk use
    drop(h);
    let (v, st) = store_schema::open(&f, 1, &|_, p| Some(p));
    assert!(v.is_none());
    assert!(st.frozen.is_some() && st.quarantined.is_none(), "{st:?}");
    assert_eq!(
        fs::metadata(&f).unwrap().len(),
        private::MAX_STATE_BYTES + 1
    );
}

#[test]
fn a_write_the_disk_refuses_is_a_bounded_error_and_the_old_file_stays() {
    let d = dir("denied");
    let f = d.join("settings.json");
    store_schema::write(&f, 1, &json!({"v": 1})).unwrap();
    let before = fs::read(&f).unwrap();
    {
        let _ro = ReadOnly::new(&d);
        let e = store_schema::write(&f, 1, &json!({"v": 2})).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::PermissionDenied);
        assert!(e.to_string().len() < 200, "bounded: {e}");
    }
    assert_eq!(fs::read(&f).unwrap(), before);
    assert_eq!(names(&d), ["settings.json"]);
    // Disk full during the store's own write: same guarantee.
    let e = store_schema::write_with(
        &f,
        1,
        &json!({"v": 3}),
        &Plan::at(Step::Write, Fault::Fail(ErrorKind::StorageFull)),
    )
    .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::StorageFull);
    assert_eq!(fs::read(&f).unwrap(), before);
    assert_eq!(names(&d), ["settings.json"]);
}

// ---------------------------------------------------------------- migration rollback

fn v0_file(f: &Path) -> Vec<u8> {
    let body = serde_json::to_vec(&json!({"legacy": [1, 2, 3]})).unwrap();
    fs::write(f, &body).unwrap();
    body
}

#[test]
fn a_failed_backup_stops_the_migration_and_keeps_the_original() {
    let d = dir("mig-backup");
    let f = d.join("settings.json");
    let orig = v0_file(&f);
    let (v, st) = store_schema::open_with(
        &f,
        1,
        &|_, p| Some(p),
        &Plan::at(Step::Rename, Fault::Fail(ErrorKind::StorageFull)),
    );
    eprintln!(
        "F11 | backup write fails during migration | expected frozen, original intact, no backup | observed frozen={:?} files={:?}",
        st.frozen,
        names(&d)
    );
    assert!(v.is_none() && st.frozen.as_deref().unwrap().contains("back up"));
    assert_eq!(fs::read(&f).unwrap(), orig);
    assert_eq!(names(&d), ["settings.json"]);
}

#[test]
fn a_migration_that_validation_rejects_leaves_the_original_recoverable() {
    let d = dir("mig-reject");
    let f = d.join("settings.json");
    let orig = v0_file(&f);
    let (v, st) = store_schema::open(&f, 1, &|_, _| None);
    assert!(v.is_none());
    let q = st.quarantined.expect("original set aside");
    assert_eq!(fs::read(q).unwrap(), orig);
    assert_eq!(
        fs::read(store_schema::backup_path(&f, 0)).unwrap(),
        orig,
        "and the v0 backup is whole"
    );
}

#[test]
fn a_migrated_payload_that_does_not_decode_is_not_adopted() {
    let d = dir("mig-decode");
    let f = d.join("tokens.json");
    let orig = v0_file(&f);
    let (v, st) = store_schema::open_as::<Vec<String>>(&f, 1, &|_, p| Some(p)); // object, not a list
    assert!(v.is_none() && st.migrated_from.is_none());
    assert_eq!(fs::read(st.quarantined.unwrap()).unwrap(), orig);
    assert_eq!(fs::read(store_schema::backup_path(&f, 0)).unwrap(), orig);
}

#[test]
fn a_commit_that_fails_after_migration_leaves_the_old_file_and_a_working_backup() {
    let d = dir("mig-commit");
    let f = d.join("settings.json");
    let orig = v0_file(&f);
    let (v, st) = store_schema::open(&f, 1, &|_, p| Some(json!({"migrated": p})));
    assert!(v.is_some() && st.migrated_from == Some(0));
    for fault in [Fault::Fail(ErrorKind::StorageFull), Fault::Crash] {
        let r =
            store_schema::write_with(&f, 1, &v.clone().unwrap(), &Plan::at(Step::Rename, fault));
        assert!(r.is_err());
        eprintln!(
            "F11 | commit of migrated store, Rename {fault:?} | expected old file intact + v0 backup | observed ok={}",
            fs::read(&f).unwrap() == orig
        );
        assert_eq!(fs::read(&f).unwrap(), orig);
        assert_eq!(fs::read(store_schema::backup_path(&f, 0)).unwrap(), orig);
    }
    // The next start migrates again from the untouched file; rollback puts the backup back.
    let (again, _) = store_schema::open(&f, 1, &|_, p| Some(json!({"migrated": p})));
    assert_eq!(again, v);
    store_schema::write(&f, 1, &json!({"later": true})).unwrap();
    store_schema::rollback(&f).unwrap();
    assert_eq!(fs::read(&f).unwrap(), orig);
}

#[test]
fn a_torn_backup_from_an_older_build_is_replaced_by_a_whole_one() {
    let d = dir("mig-torn-bak");
    let f = d.join("settings.json");
    let orig = v0_file(&f);
    fs::write(store_schema::backup_path(&f, 0), b"{\"legacy\": [1,").unwrap();
    let (v, _) = store_schema::open(&f, 1, &|_, p| Some(p));
    assert!(v.is_some());
    assert_eq!(fs::read(store_schema::backup_path(&f, 0)).unwrap(), orig);
}

fn layout_v2(f: &Path) -> Vec<u8> {
    let body = serde_json::to_vec(&json!({"schema": 2, "revision": 7, "model": Model::default()}))
        .unwrap();
    fs::write(f, &body).unwrap();
    body
}

#[test]
fn the_layout_migration_keeps_the_old_file_until_a_save_commits() {
    let d = dir("layout-mig");
    let f = d.join("layout.json");
    let orig = layout_v2(&f);
    let l = persist::load(Some(&f));
    assert_eq!((l.status.migrated_from, l.revision), (Some(2), 7));
    assert_eq!(fs::read(persist::backup_path(&f, 2)).unwrap(), orig);
    assert_eq!(
        fs::read(&f).unwrap(),
        orig,
        "loading never rewrites the file"
    );
    let r = persist::write_with(&f, &l.model, 8, &Plan::at(Step::Rename, Fault::Crash));
    assert!(r.is_err());
    eprintln!(
        "F11 | layout save after migration, Rename crash | expected old v2 file + backup | observed same={}",
        fs::read(&f).unwrap() == orig
    );
    assert_eq!(fs::read(&f).unwrap(), orig);
    // A restart finds the same state, removes the dead writer's temp, and migrates again.
    let again = persist::load(Some(&f));
    assert_eq!(again.status.migrated_from, Some(2));
    assert!(temps(&d).is_empty(), "{:?}", names(&d));
}

#[test]
fn a_crash_during_a_layout_save_keeps_the_last_good_state_and_a_snapshot() {
    let d = dir("layout-crash");
    let f = d.join("layout.json");
    let m = Model::default();
    persist::write(&f, &m, 1).unwrap();
    persist::write(&f, &m, 2).unwrap(); // rotates revision 1 into .prev
    for step in [Step::Create, Step::Write, Step::Sync, Step::Rename] {
        let _ = persist::write_with(&f, &m, 3, &Plan::at(step, Fault::Crash));
        let l = persist::load(Some(&f));
        eprintln!(
            "F11 | layout save, crash at {step:?} | expected revision 2 | observed revision {}",
            l.revision
        );
        assert_eq!(l.revision, 2, "{step:?}");
        assert!(l.status.quarantined.is_none() && l.status.frozen.is_none());
        assert!(temps(&d).is_empty());
    }
    // The main file damaged by something else: the last good snapshot is used and the damaged
    // file is kept aside.
    fs::write(&f, b"{\"schema\": 3, \"mod").unwrap();
    let l = persist::load(Some(&f));
    assert_eq!(l.revision, 2, "recovered from .prev (the last good state)");
    assert!(l.status.quarantined.is_some() && l.status.recovered_from.is_some());
}

#[test]
fn a_damaged_layout_never_replaces_the_last_good_snapshot() {
    let d = dir("layout-prev");
    let f = d.join("layout.json");
    let m = Model::default();
    persist::write(&f, &m, 1).unwrap();
    persist::write(&f, &m, 2).unwrap();
    let good_prev = fs::read(persist::prev_path(&f)).unwrap();
    fs::write(&f, b"garbage").unwrap(); // damaged while running
    persist::write(&f, &m, 3).unwrap();
    assert_eq!(fs::read(persist::prev_path(&f)).unwrap(), good_prev);
}

#[test]
fn an_unreadable_or_newer_layout_is_frozen_and_untouched() {
    let d = dir("layout-frozen");
    let f = d.join("layout.json");
    let body = serde_json::to_vec(&json!({"schema": 99, "model": {}})).unwrap();
    fs::write(&f, &body).unwrap();
    let l = persist::load(Some(&f));
    assert!(l.status.frozen.as_deref().unwrap().contains("newer"));
    assert_eq!(fs::read(&f).unwrap(), body);
    fs::set_permissions(&f, fs::Permissions::from_mode(0o000)).unwrap();
    let l = persist::load(Some(&f));
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        l.status.frozen.as_deref().unwrap().contains("unreadable"),
        "{:?}",
        l.status
    );
    assert_eq!(fs::read(&f).unwrap(), body);
}

// ---------------------------------------------------------------- runtime level

fn rt_in(d: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(d.join("layout.json")))
}

fn health(rt: &Arc<Runtime>) -> Value {
    rt.call("core.health", json!({})).unwrap()
}

fn issue(rt: &Arc<Runtime>) -> Result<Value, seyal_core::proto::ErrorBody> {
    rt.call(
        "token.issue",
        json!({"label":"t","kind":"agent","subject":"s","scopes":["read"],"ttl_secs":600}),
    )
}

#[test]
fn a_token_that_cannot_be_stored_is_not_issued_and_a_revocation_that_cannot_be_stored_says_so() {
    let d = dir("rt-tokens");
    let rt = rt_in(&d);
    let first = issue(&rt).unwrap();
    let ext = d.join("ext");
    assert!(ext.is_dir());
    let id = first["token_id"].as_str().unwrap().to_string();
    {
        let _ro = ReadOnly::new(&ext);
        let e = issue(&rt).unwrap_err();
        eprintln!(
            "F11 | token store not writable | expected typed refusal, nothing issued | observed code={}",
            e.code
        );
        assert_eq!(e.code, "persist_failed");
        assert_eq!(
            rt.call("token.list", json!({}))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        // A revocation holds in memory and the reply says the disk was not updated.
        let r = rt.call("token.revoke", json!({"token_id": id})).unwrap();
        assert_eq!(r["persisted"], false);
        let list = rt.call("token.list", json!({})).unwrap();
        assert_eq!(
            list[0]["active"], false,
            "revoked now, whatever the disk says"
        );
        let h = health(&rt);
        assert_eq!(h["status"], "degraded");
        assert_eq!(
            h["write_failures"],
            json!([{"store": "tokens", "error": "PermissionDenied"}])
        );
    }
    // The disk works again: the next change saves, the failure clears, nothing else was lost.
    let second = issue(&rt).unwrap();
    assert!(second["token_id"].as_str().unwrap() != id);
    assert_eq!(health(&rt)["write_failures"], json!([]));
    let rt2 = rt_in(&d);
    let list = rt2.call("token.list", json!({})).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(
        list[0]["revoked"], true,
        "the revocation reached the disk with the next save"
    );
}

#[test]
fn a_newer_token_file_is_never_overwritten_and_issue_is_refused_with_a_typed_error() {
    let d = dir("rt-newer");
    fs::create_dir_all(d.join("ext")).unwrap();
    let f = d.join("ext").join("tokens.json");
    let body = serde_json::to_vec(&json!({"store_schema": 99, "data": []})).unwrap();
    fs::write(&f, &body).unwrap();
    let rt = rt_in(&d);
    let e = issue(&rt).unwrap_err();
    assert_eq!(e.code, "store_frozen");
    assert_eq!(fs::read(&f).unwrap(), body);
    let h = health(&rt);
    assert_eq!(
        h["frozen_stores"],
        json!([{"store": "tokens", "reason": "newer_format"}])
    );
}

#[test]
fn a_token_file_of_the_wrong_shape_is_set_aside_and_no_grant_is_served() {
    let d = dir("rt-shape");
    fs::create_dir_all(d.join("ext")).unwrap();
    let f = d.join("ext").join("tokens.json");
    let body = serde_json::to_vec(&json!({"store_schema": 1, "data": {"x": 1}})).unwrap();
    fs::write(&f, &body).unwrap();
    let rt = rt_in(&d);
    assert_eq!(rt.call("token.list", json!({})).unwrap(), json!([]));
    issue(&rt).unwrap();
    let aside: Vec<_> = names(&d.join("ext"))
        .into_iter()
        .filter(|n| n.contains(".corrupt-"))
        .collect();
    assert_eq!(aside.len(), 1);
    assert_eq!(
        fs::read(d.join("ext").join(&aside[0])).unwrap(),
        body,
        "the original is kept"
    );
}

#[test]
fn a_layout_that_cannot_be_saved_is_reported_and_the_change_stays_in_memory() {
    let d = dir("rt-layout");
    let rt = rt_in(&d);
    rt.call("workspace.create", json!({"name": "one"})).unwrap();
    let before = fs::read(d.join("layout.json")).unwrap();
    {
        let _ro = ReadOnly::new(&d);
        rt.call("workspace.create", json!({"name": "two"})).unwrap();
        let h = health(&rt);
        assert_eq!(
            h["write_failures"],
            json!([{"store": "layout", "error": "PermissionDenied"}])
        );
        assert_eq!(h["status"], "degraded");
        assert_eq!(
            rt.call("layout.get", json!({})).unwrap()["model"]["workspaces"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
    assert_eq!(
        fs::read(d.join("layout.json")).unwrap(),
        before,
        "the file is the last whole save"
    );
    rt.call("workspace.create", json!({"name": "three"}))
        .unwrap();
    assert_eq!(health(&rt)["write_failures"], json!([]));
    let rt2 = rt_in(&d);
    assert_eq!(
        rt2.call("layout.get", json!({})).unwrap()["model"]["workspaces"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

fn max_id(rt: &Arc<Runtime>) -> u64 {
    let l = rt.call("layout.get", json!({})).unwrap();
    let mut max = 0;
    let mut walk = |v: &Value| {
        if let Some(s) = v.as_str()
            && let Some(n) = s.get(1..).and_then(|n| n.parse::<u64>().ok())
            && s.starts_with(['w', 't', 'p'])
        {
            max = max.max(n);
        }
    };
    for w in l["model"]["workspaces"].as_array().unwrap() {
        walk(&w["id"]);
        for t in w["tabs"].as_array().unwrap() {
            walk(&t["id"]);
        }
    }
    for p in l["model"]["panes"].as_array().unwrap() {
        walk(&p["id"]);
    }
    max
}

#[test]
fn pane_tab_and_workspace_ids_are_not_reissued_after_the_layout_file_is_lost_or_damaged() {
    for how in ["deleted", "corrupt", "newer"] {
        let d = dir("rt-ids");
        let used = {
            let rt = rt_in(&d);
            let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
                .as_str()
                .unwrap()
                .to_string();
            rt.call("tab.create", json!({"workspace": ws, "argv": ["/bin/sh"]}))
                .unwrap();
            let used = max_id(&rt);
            assert!(used >= 3);
            rt.shutdown(std::time::Duration::from_secs(5));
            used
        };
        let f = d.join("layout.json");
        match how {
            "deleted" => fs::remove_file(&f).unwrap(),
            "corrupt" => {
                fs::write(&f, b"{ torn").unwrap();
                let _ = fs::remove_file(persist::prev_path(&f));
            }
            _ => fs::write(&f, br#"{"schema": 99, "model": {}}"#).unwrap(),
        }
        let rt = rt_in(&d);
        let ws = rt
            .call("workspace.create", json!({"name": "again"}))
            .unwrap()["workspace"]
            .as_str()
            .unwrap()
            .to_string();
        let n: u64 = ws[1..].parse().unwrap();
        eprintln!("F11 | layout file {how} | expected new id > {used} | observed {ws}");
        assert!(n > used, "{how}: {ws} reuses an id up to {used}");
        rt.shutdown(std::time::Duration::from_secs(5));
    }
}

#[test]
fn an_unreadable_id_mark_stops_new_sessions_instead_of_guessing() {
    let d = dir("rt-mark");
    fs::write(d.join("layout-id-hwm"), "not a number").unwrap();
    let rt = rt_in(&d);
    let e = rt
        .call("session.create", json!({"argv": ["/bin/sh"]}))
        .unwrap_err();
    assert_eq!(e.code, "unavailable");
    assert!(e.message.contains("layout-id-hwm"), "{}", e.message);
    assert_eq!(fs::read(d.join("layout-id-hwm")).unwrap(), b"not a number");
}

#[test]
fn a_restart_restores_panes_whose_sessions_and_directories_no_longer_exist() {
    let d = dir("rt-restore");
    {
        let rt = rt_in(&d);
        let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
            .as_str()
            .unwrap()
            .to_string();
        rt.call("tab.create", json!({"workspace": ws, "argv": ["/bin/sh"]}))
            .unwrap();
        rt.shutdown(std::time::Duration::from_secs(5));
    }
    // The saved shell's directory is gone by the next start.
    let f = d.join("layout.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&f).unwrap()).unwrap();
    v["model"]["panes"][0]["cwd"] = json!("/nonexistent/seyal-f11");
    fs::write(&f, serde_json::to_vec(&v).unwrap()).unwrap();
    let rt = rt_in(&d);
    let out = rt.cold_restore();
    assert_eq!(out["restored"].as_array().unwrap().len(), 1, "{out}");
    assert_eq!(out["failed"], json!([]));
    let panes = rt.call("layout.get", json!({})).unwrap()["model"]["panes"].clone();
    assert_eq!(panes.as_array().unwrap().len(), 1);
    assert!(panes[0]["note"].as_str().unwrap().contains("restored"));
    rt.shutdown(std::time::Duration::from_secs(5));
}

#[test]
fn a_flow_repeats_only_the_steps_declared_idempotent() {
    let rt = Runtime::new();
    let run = |idempotent: bool| {
        rt.call(
            "flow.run",
            json!({"steps": [{"id": "a", "action": "work.get", "params": {"id": "nope"},
                "idempotent": idempotent, "retries": 2}]}),
        )
        .unwrap()["steps"][0]["attempts"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(run(false), 1, "a step not declared idempotent runs once");
    assert_eq!(
        run(true),
        3,
        "an idempotent one may retry, within its bound"
    );
}

// ---------------------------------------------------------------- sockets, locks, crashes

fn sock_in(d: &Path) -> PathBuf {
    d.join("core.sock")
}

fn serve_bg(rt: Arc<Runtime>, sock: &Path) {
    let s = sock.to_path_buf();
    std::thread::spawn(move || {
        let _ = seyal_core::server::serve_with(rt, &s, &[]);
    });
    common::wait_ready(sock);
}

#[test]
fn a_stale_socket_and_a_stale_lock_do_not_block_a_start_but_a_live_daemon_does() {
    let d = dir("stale");
    let sock = sock_in(&d);
    // A crashed daemon leaves its socket file and lock file behind.
    drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
    fs::write(seyal_core::server::lock_path(&sock), "").unwrap();
    assert!(sock.exists());
    serve_bg(Runtime::new(), &sock);
    // Now a daemon really lives there: a second start refuses and leaves it serving.
    let e = seyal_core::server::serve_with(Runtime::new(), &sock, &[]).unwrap_err();
    assert!(e.to_string().contains("already listening"), "{e}");
    assert!(std::os::unix::net::UnixStream::connect(&sock).is_ok());
}

fn pid_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only tests for existence.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[test]
fn killing_the_daemon_leaves_no_orphan_shell_and_a_restart_recovers_the_layout() {
    use std::process::{Command, Stdio};
    let d = dir("crash");
    let sock = sock_in(&d);
    let exe = env!("CARGO_BIN_EXE_seyald");
    let start = || {
        Command::new(exe)
            .arg(&sock)
            .env("SEYAL_STATE_DIR", &d)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut daemon = start();
    common::wait_ready(&sock);
    let mut c = seyal_core::client::Client::connect(&sock).unwrap();
    let pidfile = d.join("shell.pid");
    let ws = c.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    c.call(
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh", "-c", format!("echo $$ > {}; exec sleep 600", pidfile.display())]}),
    )
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let pid: i32 = loop {
        if let Some(p) = fs::read_to_string(&pidfile)
            .ok()
            .and_then(|t| t.trim().parse().ok())
        {
            break p;
        }
        assert!(std::time::Instant::now() < deadline, "shell never started");
        std::thread::yield_now();
    };
    assert!(pid_alive(pid));
    drop(c);
    daemon.kill().unwrap(); // SIGKILL: no shutdown path runs
    daemon.wait().unwrap();
    // The terminal's master side closed with the daemon: the kernel hangs the shell up.
    while pid_alive(pid) {
        assert!(
            std::time::Instant::now() < deadline,
            "the shell outlived its daemon"
        );
        std::thread::yield_now();
    }
    // Stale socket and lock remain; a new daemon starts, finds the layout, and restores it.
    assert!(sock.exists());
    let mut daemon = start();
    common::wait_ready(&sock);
    let mut c = seyal_core::client::Client::connect(&sock).unwrap();
    let l = c.call("layout.get", json!({})).unwrap();
    assert_eq!(l["model"]["panes"].as_array().unwrap().len(), 1, "{l}");
    c.call("core.stop", json!({})).ok();
    let _ = daemon.wait();
}

#[test]
fn ids_issued_while_the_layout_is_frozen_are_not_reissued_after_a_restart() {
    let d = dir("rt-ids-frozen");
    let f = d.join("layout.json");
    let newer = br#"{"schema": 99, "model": {}}"#.to_vec();
    fs::write(&f, &newer).unwrap();
    let mut last = 0;
    for run in 0..3 {
        let rt = rt_in(&d);
        let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
            .as_str()
            .unwrap()
            .to_string();
        let n: u64 = ws[1..].parse().unwrap();
        eprintln!("F11 | frozen layout, run {run} | expected id > {last} | observed {ws}");
        assert!(n > last, "run {run}: {ws} reuses an id up to {last}");
        last = n;
        rt.shutdown(std::time::Duration::from_secs(5));
    }
    assert_eq!(
        fs::read(&f).unwrap(),
        newer,
        "the newer file was never touched"
    );
}

#[test]
fn an_unreadable_hosts_file_is_never_replaced_by_an_empty_one() {
    let d = dir("rt-hosts");
    fs::create_dir_all(d.join("ext")).unwrap();
    let f = d.join("ext").join("hosts.json");
    let body = serde_json::to_vec(&json!([{"id": "h1"}])).unwrap();
    fs::write(&f, &body).unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o000)).unwrap();
    let rt = rt_in(&d);
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
    let h = health(&rt);
    assert_eq!(
        h["frozen_stores"],
        json!([{"store": "hosts", "reason": "unreadable"}])
    );
    rt.call(
        "host.add",
        json!({"label": "far", "host": "ok.example", "user": "me"}),
    )
    .unwrap();
    assert_eq!(
        fs::read(&f).unwrap(),
        body,
        "the unreadable file was not overwritten"
    );
    // A file that is not valid profiles is set aside whole instead.
    let d2 = dir("rt-hosts2");
    fs::create_dir_all(d2.join("ext")).unwrap();
    fs::write(d2.join("ext").join("hosts.json"), b"{ torn").unwrap();
    let rt2 = rt_in(&d2);
    assert_eq!(health(&rt2)["quarantined"].as_array().unwrap().len(), 1);
    rt2.call(
        "host.add",
        json!({"label": "far", "host": "ok.example", "user": "me"}),
    )
    .unwrap();
    let aside: Vec<_> = names(&d2.join("ext"))
        .into_iter()
        .filter(|n| n.contains(".corrupt-"))
        .collect();
    assert_eq!(fs::read(d2.join("ext").join(&aside[0])).unwrap(), b"{ torn");
}

#[test]
fn a_schema_number_beyond_u32_is_newer_not_truncated() {
    let d = dir("schema-wrap");
    let f = d.join("settings.json");
    // 2^32 + 1 would be schema 1 if cast.
    let body = format!(
        r#"{{"store_schema": {}, "data": {{"x": 1}}}}"#,
        (1u64 << 32) + 1
    );
    fs::write(&f, &body).unwrap();
    let (v, st) = store_schema::open(&f, 1, &|_, p| Some(p));
    assert!(
        v.is_none() && st.frozen.as_deref().unwrap().contains("newer"),
        "{st:?}"
    );
    assert_eq!(fs::read(&f).unwrap(), body.as_bytes());
}

#[test]
fn quarantined_files_degrade_health_and_are_listed_by_name() {
    let d = dir("rt-quar");
    fs::create_dir_all(d.join("ext")).unwrap();
    fs::write(d.join("ext").join("tokens.json"), b"{ torn").unwrap();
    let rt = rt_in(&d);
    let h = health(&rt);
    assert_eq!(h["status"], "degraded");
    assert_eq!(h["quarantined_total"], 1);
    let name = h["quarantined"][0].as_str().unwrap();
    assert!(
        name.starts_with("tokens.json.corrupt-") && !name.contains('/'),
        "{name}"
    );
}

#[test]
fn a_revocation_the_disk_refused_is_saved_by_the_retry_once_the_disk_works() {
    let d = dir("rt-retry");
    let rt = rt_in(&d);
    let id = issue(&rt).unwrap()["token_id"]
        .as_str()
        .unwrap()
        .to_string();
    let ext = d.join("ext");
    {
        let _ro = ReadOnly::new(&ext);
        let r = rt.call("token.revoke", json!({"token_id": id})).unwrap();
        assert_eq!(r["persisted"], false);
        assert!(r["warning"].as_str().unwrap().contains("retried"));
    }
    // Shutdown flushes: the retry writes the revocation.
    rt.shutdown(std::time::Duration::from_secs(5));
    let rt2 = rt_in(&d);
    assert_eq!(
        rt2.call("token.list", json!({})).unwrap()[0]["revoked"],
        true
    );
}

/// A token table in `d/ext/tokens.json` with one issued grant and the fault plan armed.
fn armed_tokens(d: &Path, plan: Plan) -> (seyal_core::security::token::Tokens, String, String) {
    use seyal_core::security::token::Tokens;
    let ext = d.join("ext");
    fs::create_dir_all(&ext).unwrap();
    let mut t = Tokens::load(Some(ext.join("tokens.json")));
    let (id, secret) = t
        .issue("t", "agent", "s", vec!["read".into()], None, 600)
        .unwrap();
    t.inject = Some(Arc::new(plan));
    (t, id, secret)
}

#[test]
fn a_revocation_whose_save_fails_never_comes_back_after_a_crash() {
    use Fault::Fail;
    use seyal_core::security::token::Tokens;
    for step in [
        Step::Create,
        Step::Write,
        Step::Sync,
        Step::Rename,
        Step::DirSync,
    ] {
        let d = dir(&format!("tok-crash-{step:?}"));
        let (mut t, id, secret) = armed_tokens(&d, Plan::at(step, Fail(ErrorKind::StorageFull)));
        assert!(t.revoke(&id));
        assert!(!t.durable(), "{step:?}: the failed save is reported");
        assert!(t.verify(&secret).is_err(), "{step:?}: revoked in memory");
        drop(t); // crash: no shutdown, no retry
        let t2 = Tokens::load(Some(d.join("ext").join("tokens.json")));
        let back = t2.verify(&secret).is_ok();
        eprintln!(
            "F11 | revoke save fails at {step:?}, then crash | revoked grant stays unusable | observed usable_after_restart={back}"
        );
        assert!(!back, "{step:?}: the revoked grant authenticates again");
    }
}

#[test]
fn a_failed_revocation_save_sets_the_stale_file_aside_and_the_retry_rewrites_it_whole() {
    use Fault::Fail;
    use seyal_core::security::token::Tokens;
    let d = dir("tok-retry");
    let (mut t, id, secret) =
        armed_tokens(&d, Plan::at(Step::Create, Fail(ErrorKind::StorageFull)));
    let file = d.join("ext").join("tokens.json");
    assert!(t.revoke(&id));
    let aside: Vec<_> = names(&d.join("ext"))
        .into_iter()
        .filter(|n| n.starts_with("tokens.json.revoke-pending-"))
        .collect();
    assert_eq!(aside.len(), 1, "{:?}", names(&d.join("ext")));
    assert!(!file.exists(), "the stale table is not left live");
    assert!(!t.durable());
    assert!(
        t.store.quarantined.is_some(),
        "health lists the set-aside file"
    );
    // The disk works again: the retry writes the in-memory table whole.
    t.inject = None;
    t.retry_save();
    assert!(t.durable());
    drop(t);
    let t2 = Tokens::load(Some(file));
    assert!(t2.verify(&secret).is_err());
    assert_eq!(t2.items.len(), 1);
    assert!(t2.items[0].revoked);
    eprintln!(
        "F11 | revoke save fails, disk recovers, retry | normal file rewritten, grant revoked | observed ok"
    );
}

#[test]
fn a_save_that_only_failed_at_the_directory_sync_is_not_set_aside() {
    use Fault::Fail;
    let d = dir("tok-dirsync");
    let (mut t, id, _secret) = armed_tokens(&d, Plan::at(Step::DirSync, Fail(ErrorKind::Other)));
    assert!(t.revoke(&id));
    assert!(!t.durable(), "the outcome is reported as not durable");
    // The new whole file is in place already; nothing to set aside.
    assert!(d.join("ext").join("tokens.json").exists());
    assert!(
        !names(&d.join("ext"))
            .iter()
            .any(|n| n.contains("revoke-pending"))
    );
}

#[test]
fn revoking_by_subject_under_a_failed_save_stays_revoked_after_a_crash() {
    use Fault::Fail;
    use seyal_core::security::token::Tokens;
    let d = dir("tok-subject");
    let (mut t, _id, secret) =
        armed_tokens(&d, Plan::at(Step::Write, Fail(ErrorKind::StorageFull)));
    assert_eq!(t.revoke_subject("s"), 1);
    assert!(!t.durable());
    drop(t);
    let t2 = Tokens::load(Some(d.join("ext").join("tokens.json")));
    assert!(t2.verify(&secret).is_err());
}

#[test]
fn the_subject_revoke_action_reports_a_refused_save_and_a_retry_saves_it() {
    let d = dir("rt-subject");
    let rt = rt_in(&d);
    let id = issue(&rt).unwrap()["token_id"]
        .as_str()
        .unwrap()
        .to_string();
    {
        let _ro = ReadOnly::new(&d.join("ext"));
        let r = rt
            .call("token.revoke_subject", json!({"subject": "s"}))
            .unwrap();
        assert_eq!(r["revoked"], 1);
        assert_eq!(r["persisted"], false);
    }
    rt.shutdown(std::time::Duration::from_secs(5));
    let rt2 = rt_in(&d);
    let list = rt2.call("token.list", json!({})).unwrap();
    assert_eq!(
        list[0]["token_id"].as_str().or(list[0]["id"].as_str()),
        Some(id.as_str())
    );
    assert_eq!(list[0]["revoked"], true);
}

#[test]
fn when_the_set_aside_rename_fails_too_the_token_returns_after_a_restart_and_the_reply_says_so() {
    use seyal_core::security::token::Tokens;
    // Table level: a read-only directory refuses the write and the set-aside rename alike.
    let d = dir("tok-rename-fails");
    let (mut t, id, secret) = armed_tokens(&d, Plan::default());
    let ext = d.join("ext");
    {
        let _ro = ReadOnly::new(&ext);
        assert!(t.revoke(&id), "no panic");
        assert!(!t.durable(), "the reply path reports persisted:false");
        assert!(t.verify(&secret).is_err(), "still revoked in memory");
        assert!(t.store.quarantined.is_none(), "nothing was set aside");
        assert!(ext.join("tokens.json").exists());
        drop(t); // crash before any retry
    }
    let back = Tokens::load(Some(ext.join("tokens.json")))
        .verify(&secret)
        .is_ok();
    eprintln!(
        "F11 | revoke save and set-aside rename both fail, then crash | documented residual: token returns | observed usable_after_restart={back}"
    );
    assert!(
        back,
        "the documented residual no longer holds: update the docs"
    );
    // Runtime level: the action replies persisted:false and health is degraded.
    let d = dir("rt-rename-fails");
    let rt = rt_in(&d);
    let id = issue(&rt).unwrap()["token_id"]
        .as_str()
        .unwrap()
        .to_string();
    let _ro = ReadOnly::new(&d.join("ext"));
    let r = rt.call("token.revoke", json!({"token_id": id})).unwrap();
    assert_eq!(r["persisted"], false);
    assert_eq!(health(&rt)["status"], "degraded");
}

#[test]
fn a_corrupt_job_log_is_set_aside_and_listed_in_health() {
    let d = dir("rt-jobs");
    fs::create_dir_all(d.join("jobs")).unwrap();
    fs::write(d.join("jobs").join("j1.jsonl"), b"garbage, not a job log\n").unwrap();
    let rt = rt_in(&d);
    let h = health(&rt);
    assert_eq!(h["quarantined_total"], 1, "{h}");
    assert!(
        h["quarantined"][0]
            .as_str()
            .unwrap()
            .starts_with("j1.corrupt")
    );
    assert!(!d.join("jobs").join("j1.jsonl").exists());
}

// ---- persistence uncertainty (#16): a save whose rename landed but whose directory sync failed

/// The grant ids stored in a token file (empty when it is missing or unreadable).
fn stored_token_ids(f: &Path) -> Vec<String> {
    let Ok(bytes) = fs::read(f) else {
        return vec![];
    };
    let doc: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let data = doc.get("data").unwrap_or(&doc);
    data.get("items")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_token_issue_that_fails_only_at_the_directory_sync_does_not_come_back_or_reuse_its_id() {
    use seyal_core::security::token::Tokens;
    let d = dir("tok-issue-dirsync");
    let ext = d.join("ext");
    fs::create_dir_all(&ext).unwrap();
    let f = ext.join("tokens.json");
    let mut t = Tokens::load(Some(f.clone()));
    t.inject = Some(Arc::new(Plan::at(
        Step::DirSync,
        Fault::Fail(ErrorKind::Other),
    )));
    let (code, msg) = t
        .issue("refused", "agent", "s", vec!["read".into()], None, 600)
        .expect_err("an issue whose save failed is refused");
    assert_eq!(code, "persist_failed");
    let refused_ids = stored_token_ids(&f);
    t.inject = None;
    let (id2, secret2) = t
        .issue("second", "agent", "s", vec!["read".into()], None, 600)
        .unwrap();
    let reused = refused_ids.contains(&id2);
    drop(t); // crash: no shutdown
    let back = Tokens::load(Some(f.clone()));
    let live: Vec<String> = back.items.iter().map(|g| g.id.clone()).collect();
    eprintln!(
        "F11 | issue save fails at DirSync, restart | refused grant absent, id not reused | observed on_disk_after_failure={refused_ids:?} second={id2} reused={reused} live_after_restart={live:?}"
    );
    assert!(!reused, "id {id2} was reused for a different grant");
    // The store started empty, so the refused grant was t1, whatever the disk shows now.
    assert_ne!(id2, "t1", "the refused grant's id was reused");
    assert_eq!(
        live,
        vec![id2.clone()],
        "only the second grant may be live after restart"
    );
    assert!(back.verify(&secret2).is_ok());
    assert!(
        back.next >= 2,
        "the refused id stays used: next={}",
        back.next
    );
    assert!(
        !msg.contains("nothing was changed"),
        "the reply claims the disk is unchanged although the rename landed: {msg}"
    );
    // Every directory sync fails here, so the write-back landed but is not confirmed either.
    assert!(msg.contains("not confirmed"), "{msg}");
}

#[test]
fn a_single_use_presentation_whose_save_fails_at_the_directory_sync_stays_used_after_restart() {
    use seyal_core::security::token::{Extras, Tokens};
    let d = dir("tok-present-dirsync");
    let ext = d.join("ext");
    fs::create_dir_all(&ext).unwrap();
    let f = ext.join("tokens.json");
    let mut t = Tokens::load(Some(f.clone()));
    let (_, secret) = t
        .issue_with(
            "once",
            "agent",
            "s",
            vec!["read".into()],
            (None, None, None),
            600,
            Extras {
                single_use: true,
                ..Default::default()
            },
        )
        .unwrap();
    t.inject = Some(Arc::new(Plan::at(
        Step::DirSync,
        Fault::Fail(ErrorKind::Other),
    )));
    assert!(
        t.present(&secret, None).is_err(),
        "an unrecorded use is refused"
    );
    assert!(
        t.present(&secret, None).is_err(),
        "and stays burnt in memory"
    );
    drop(t);
    let mut back = Tokens::load(Some(f));
    let replay = back.present(&secret, None).is_ok();
    eprintln!(
        "F11 | single-use present save fails at DirSync, restart | grant stays used | observed replay_after_restart={replay}"
    );
    assert!(!replay, "a refused single-use presentation can be replayed");
}

#[test]
fn only_a_directory_sync_fault_is_reported_as_written_but_not_durable() {
    for step in [
        Step::Create,
        Step::Write,
        Step::Sync,
        Step::Rename,
        Step::DirSync,
    ] {
        for fault in [Fault::Fail(ErrorKind::StorageFull), Fault::Crash] {
            let d = dir(&format!("wnd-{step:?}-{fault:?}"));
            let f = d.join("state.json");
            private::write_durable(&f, b"old").unwrap();
            let e = private::write_injected(&f, b"new", true, &Plan::at(step, fault))
                .expect_err("the injected fault fails the write");
            let marked = private::written_not_durable(&e);
            let on_disk = fs::read(&f).unwrap();
            eprintln!(
                "F11 | {fault:?} at {step:?} | marked only at DirSync, file new only then | observed marked={marked} file={}",
                String::from_utf8_lossy(&on_disk)
            );
            assert_eq!(marked, step == Step::DirSync, "{step:?} {fault:?}");
            assert_eq!(on_disk, if marked { b"new" } else { b"old" });
            if let Fault::Fail(kind) = fault {
                assert_eq!(e.kind(), kind, "the error keeps its kind");
            }
        }
    }
}

/// Faults by write: `(n, step, fault)` applies to the `n`th write (counted from 1 at `Create`).
#[derive(Default)]
struct ByWrite {
    faults: Vec<(u32, Step, Fault)>,
    writes: Mutex<u32>,
}

impl Inject for ByWrite {
    fn at(&self, step: Step, _target: &Path) -> Option<Fault> {
        let mut n = self.writes.lock().unwrap();
        if step == Step::Create {
            *n += 1;
        }
        self.faults
            .iter()
            .find(|(w, s, _)| *w == *n && *s == step)
            .map(|(_, _, f)| *f)
    }
}

#[test]
fn a_token_issue_whose_write_back_works_or_fails_says_which_and_never_revives_the_grant() {
    use seyal_core::security::token::Tokens;
    let dirsync = (1, Step::DirSync, Fault::Fail(ErrorKind::Other));
    let write_back_fails = (2, Step::Write, Fault::Fail(ErrorKind::StorageFull));
    for (name, faults) in [
        ("restored", vec![dirsync]),
        ("set-aside", vec![dirsync, write_back_fails]),
    ] {
        let d = dir(&format!("tok-issue-stages-{name}"));
        let ext = d.join("ext");
        fs::create_dir_all(&ext).unwrap();
        let f = ext.join("tokens.json");
        let mut t = Tokens::load(Some(f.clone()));
        t.inject = Some(Arc::new(ByWrite {
            faults,
            ..Default::default()
        }));
        let (code, msg) = t
            .issue("refused", "agent", "s", vec!["read".into()], None, 600)
            .expect_err("refused");
        assert_eq!(code, "persist_failed");
        let aside: Vec<String> = names(&ext)
            .into_iter()
            .filter(|n| n.starts_with("tokens.json.revoke-pending"))
            .collect();
        let on_disk = stored_token_ids(&f);
        // A crash now: a restart sees what the disk holds (loading only reads it).
        let back = Tokens::load(Some(f.clone()));
        t.inject = None;
        let in_process = t
            .issue("next", "agent", "s", vec!["read".into()], None, 600)
            .map(|(id, _)| id);
        let live: Vec<String> = back.items.iter().map(|g| g.id.clone()).collect();
        eprintln!(
            "F11 | issue {name}: DirSync, then write-back | reply says what happened, refused grant never live | observed msg={msg:?} aside={aside:?} on_disk={on_disk:?} in_process={in_process:?} live_after_restart={live:?} next_after_restart={}",
            back.next
        );
        assert_eq!(
            in_process.as_deref(),
            Ok("t2"),
            "{name}: id not reused in process"
        );
        assert!(
            !live.contains(&"t1".to_string()),
            "{name}: refused grant revived"
        );
        if name == "restored" {
            assert!(msg.contains("previous table was restored"), "{msg}");
            assert!(aside.is_empty());
            assert!(on_disk.is_empty(), "the refused grant was written over");
            assert_eq!(back.next, 1, "the refused id stays used after restart");
        } else {
            assert!(msg.contains("set aside"), "{msg}");
            assert_eq!(aside.len(), 1, "the broader file is set aside");
            assert!(on_disk.is_empty(), "no tokens.json until the next save");
            // Documented limit: with the file set aside, a restart knows no ids and starts again
            // at t1 (no grant survives, and the refused grant's secret was never issued).
            assert!(live.is_empty());
            assert_eq!(back.next, 0);
        }
    }
}
