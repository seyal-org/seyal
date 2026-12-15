//! F17 fuzz: every persistence loader against corrupt, truncated, hostile and newer files: the
//! layout/state file, the versioned JSON envelope (`store_schema`, used by settings, grants, work
//! and the resume store) and the job spool. A bad file is quarantined or freezes its store; the
//! loader never panics and never loses the bytes: they stay where they were, or a byte-identical
//! copy exists next to them.
//!
//! Replay and long runs: `docs/fuzzing.md`.
mod common;
mod fuzz_support;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use fuzz_support::{Rng, corpus, mutate, mutate_value, run};
use serde_json::{Value, json};
use seyal_core::{
    job_spool,
    layout::Model,
    persistence::persist,
    runtime::Runtime,
    store_schema::{self, KEY},
};

/// A fresh private directory for one case.
fn case_dir(tag: &str) -> PathBuf {
    common::unique_dir(tag)
}

/// Every file in `dir` whose content equals `bytes`.
fn copies_of(dir: &Path, bytes: &[u8]) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && fs::read(p).is_ok_and(|b| b == bytes))
        .collect()
}

fn remove_dir(dir: &Path) {
    // Only this case's own unique directory (made by `common::unique_dir`).
    let _ = common::remove_own(dir);
}

/// The invariant of a loader that was given `bytes` as its file: the bytes survive.
fn assert_preserved(dir: &Path, file: &Path, bytes: &[u8], what: &str) {
    let here = fs::read(file).is_ok_and(|b| b == bytes);
    assert!(
        here || !copies_of(dir, bytes).is_empty(),
        "{what}: the file's bytes are gone (no original, no byte-identical copy)"
    );
}

/// A real saved layout with two panes in a split, taken from a runtime that made it.
fn rich_layout() -> &'static Vec<u8> {
    static BYTES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BYTES.get_or_init(|| {
        let dir = case_dir("fuzz-rich-layout");
        let file = dir.join("layout.json");
        let rt = Runtime::with_state(Some(file.clone()));
        let argv = json!(["/bin/sh", "-c", "sleep 600"]);
        let p = rt.call("pane.new", json!({"argv": argv})).unwrap();
        rt.call(
            "pane.split",
            json!({"pane": p["pane"], "dir": "right", "argv": argv}),
        )
        .unwrap();
        rt.call("workspace.create", json!({"name": "second"}))
            .unwrap();
        let bytes = fs::read(&file).expect("the runtime saved its layout");
        assert!(bytes.len() > 300, "a rich layout, not an empty one");
        bytes
    })
}

/// Loads of generated files that were accepted, and all of them (printed at the end of a run).
static ACCEPTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LOADED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn rand_json(rng: &mut Rng, depth: usize) -> Value {
    match rng.below(if depth == 0 { 5 } else { 8 }) {
        0 => Value::Null,
        1 => json!(rng.chance(1, 2)),
        2 => json!(*rng.pick(&[
            0u64,
            1,
            2,
            3,
            4,
            u32::MAX as u64,
            u32::MAX as u64 + 1,
            u64::MAX
        ])),
        3 => json!(rng.next() as i64),
        4 => Value::String(rng.string_upto(&['a', 'b', '"', '\u{e9}', '\u{0}'], 8)),
        5 | 6 => Value::Array(
            (0..rng.below(4))
                .map(|_| rand_json(rng, depth - 1))
                .collect(),
        ),
        _ => Value::Object(
            (0..rng.below(5))
                .map(|_| {
                    (
                        rng.pick(&[
                            "schema",
                            "model",
                            "revision",
                            "workspaces",
                            "data",
                            KEY,
                            "tabs",
                            "k",
                        ])
                        .to_string(),
                        rand_json(rng, depth - 1),
                    )
                })
                .collect(),
        ),
    }
}

/// File contents: a real saved state or envelope, mutated, truncated, or arbitrary.
fn file_bytes(rng: &mut Rng, dir: &Path) -> Vec<u8> {
    let probe = dir.join("seed.json");
    let mut b = match rng.below(9) {
        0 => {
            persist::write(&probe, &Model::default(), rng.below(1000) as u64).unwrap();
            fs::read(&probe).unwrap()
        }
        // A real layout changed structurally: mostly still valid, one thing wrong or different.
        6..=8 => {
            let mut v: Value = serde_json::from_slice(rich_layout()).unwrap();
            // Usually one change (or none), so most of these are still real layouts.
            for _ in 0..rng.range(0, 1) + usize::from(rng.chance(1, 5)) {
                mutate_value(rng, &mut v);
            }
            v.to_string().into_bytes()
        }
        1 => {
            let payload = rand_json(rng, 3);
            store_schema::write(&probe, rng.below(5) as u32, &payload).unwrap();
            fs::read(&probe).unwrap()
        }
        2 => {
            let v = json!({KEY: rand_json(rng, 1), "data": rand_json(rng, 3), "saved_by": rand_json(rng, 1)});
            v.to_string().into_bytes()
        }
        3 => rand_json(rng, 4).to_string().into_bytes(),
        4 => rng.bytes_upto(300),
        5 => b"{\"schema\":".iter().copied().chain(rng.bytes_upto(30)).collect(),
        _ => json!({"schema": rng.below(6), "revision": rand_json(rng, 1), "model": rand_json(rng, 4)}).to_string().into_bytes(),
    };
    let _ = common::remove_own(&probe);
    if rng.chance(1, 2) {
        mutate(rng, &mut b);
    }
    b
}

fn migrate_any(from: u32, v: Value) -> Option<Value> {
    // A migration that refuses some payloads and passes others on.
    (from.is_multiple_of(2) || v.is_object()).then_some(v)
}

fn check_store(bytes: &[u8]) {
    let dir = case_dir("fuzz-store");
    // The layout/state file.
    let file = dir.join("layout.json");
    fs::write(&file, bytes).unwrap();
    let a = persist::load(Some(&file));
    assert_preserved(&dir, &file, bytes, "layout load");
    LOADED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if a.status.quarantined.is_none() && a.status.frozen.is_none() {
        ACCEPTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    if a.status.quarantined.is_none()
        && a.status.frozen.is_none()
        && a.status.recovered_from.is_none()
    {
        // Accepted: the same file loads the same way again.
        let b = persist::load(Some(&file));
        assert_eq!(a.revision, b.revision);
    }
    if let Some(q) = &a.status.quarantined {
        assert!(
            !file.exists() && fs::read(q).is_ok_and(|b| b == bytes),
            "quarantine must be an exact move"
        );
    }
    // The versioned envelope, raw and typed.
    let f2 = dir.join("store.json");
    fs::write(&f2, bytes).unwrap();
    let (payload, st) = store_schema::open(&f2, 2, &migrate_any);
    assert_preserved(&dir, &f2, bytes, "store open");
    if payload.is_some() {
        assert!(st.frozen.is_none() && st.quarantined.is_none());
    }
    if let Some(q) = &st.quarantined {
        assert!(!f2.exists() && fs::read(q).unwrap() == bytes);
    }
    let f3 = dir.join("typed.json");
    fs::write(&f3, bytes).unwrap();
    let (typed, st3) = store_schema::open_as::<BTreeMap<String, Value>>(&f3, 1, &|_, p| Some(p));
    assert_preserved(&dir, &f3, bytes, "store open_as");
    assert!(typed.is_none() || (st3.frozen.is_none() && st3.quarantined.is_none()));
    // A frozen store is never overwritten by what the loader returned: the file is still there.
    if st3.frozen.is_some() {
        assert_eq!(
            fs::read(&f3).unwrap(),
            bytes,
            "a frozen store's file changed"
        );
    }
    // Opening again, whatever happened, is still safe.
    let _ = store_schema::open(&f2, 2, &migrate_any);
    remove_dir(&dir);
}

#[test]
fn corrupt_state_files_are_quarantined_or_frozen_never_lost_or_panicking() {
    for (name, bytes) in corpus("store_file") {
        check_store(&bytes);
        eprintln!("corpus {name}: ok");
    }
    run("store_file", 400, |c| {
        let dir = case_dir("fuzz-store-gen");
        let bytes = file_bytes(&mut c.rng, &dir);
        remove_dir(&dir);
        c.record(&bytes);
        check_store(&bytes);
    });
    use std::sync::atomic::Ordering::Relaxed;
    println!(
        "fuzz store_file: {} of {} layout loads were accepted",
        ACCEPTED.load(Relaxed),
        LOADED.load(Relaxed)
    );
}

#[test]
fn every_truncation_of_a_real_state_file_is_handled() {
    let dir = case_dir("fuzz-trunc");
    let probe = dir.join("real.json");
    persist::write(&probe, &Model::default(), 7).unwrap();
    let real = fs::read(&probe).unwrap();
    for at in 0..real.len() {
        check_store(&real[..at]);
    }
    check_store(&real);
    remove_dir(&dir);
}

#[test]
fn a_state_file_over_the_size_ceiling_freezes_untouched() {
    let dir = case_dir("fuzz-big");
    let file = dir.join("layout.json");
    let big = vec![b' '; store_schema::MAX_STATE_BYTES as usize + 1];
    fs::write(&file, &big).unwrap();
    let l = persist::load(Some(&file));
    assert!(
        l.status.frozen.is_some(),
        "an oversized file must freeze the store"
    );
    assert_eq!(fs::metadata(&file).unwrap().len(), big.len() as u64);
    let (p, st) = store_schema::open(&file, 1, &|_, p| Some(p));
    assert!(p.is_none() && st.frozen.is_some());
    assert_eq!(fs::metadata(&file).unwrap().len(), big.len() as u64);
    remove_dir(&dir);
}

// ---- job spool --------------------------------------------------------------------------------

fn big(rng: &mut Rng) -> u64 {
    *rng.pick(&[
        0u64,
        1,
        1_700_000_000_000,
        u64::MAX,
        u64::MAX - 1,
        i64::MAX as u64,
    ])
}

fn spool_file(rng: &mut Rng) -> (String, Vec<u8>) {
    let id: String = match rng.below(6) {
        0 => "x".repeat(33),
        1 => "bad id!".into(),
        2 => String::new(),
        _ => rng.string_upto(&['a', 'b', '7', 'Z'], 8) + "j",
    };
    let mut text = String::new();
    let v = if rng.chance(9, 10) {
        json!(1)
    } else {
        rand_json(rng, 1)
    };
    let (started, retain, pid) = (big(rng), big(rng), rng.next() as i64);
    let header = json!({"v": v, "job": id, "argv": ["a", "b"], "started_ms": started, "retain_secs": retain, "pid": pid});
    text.push_str(&header.to_string());
    text.push('\n');
    for i in 0..rng.below(8) {
        let l = match rng.below(8) {
            0 => {
                let (exit, fin, dropped) = (rng.next() as i64, big(rng), big(rng));
                json!({"end": true, "exit": exit, "finished_ms": fin, "dropped": dropped})
            }
            1 => rand_json(rng, 2),
            _ => {
                let seq = if rng.chance(1, 6) { big(rng) } else { i as u64 };
                let (ts, text) = (big(rng), rng.string_upto(&['a', ' ', '\u{e9}', 'k'], 40));
                json!({"seq": seq, "ts_ms": ts, "stream": "stdout", "text": text})
            }
        };
        text.push_str(&l.to_string());
        text.push('\n');
    }
    let mut b = text.into_bytes();
    if rng.chance(1, 3) {
        mutate(rng, &mut b);
    }
    (id, b)
}

fn check_spool(files: &[(String, Vec<u8>)], now_ms: u64) {
    let dir = case_dir("fuzz-spool");
    for (i, (id, b)) in files.iter().enumerate() {
        let name = if id.is_empty() || id.contains('/') {
            format!("f{i}")
        } else {
            id.clone()
        };
        fs::write(job_spool::file(&dir, &name), b).unwrap();
    }
    // A job that finished at the end of time never expires, whatever else is in the spool.
    let late = format!(
        "{}\n{}\n",
        json!({"v": 1, "job": "latejob", "argv": ["a"], "started_ms": 1, "retain_secs": 5, "pid": 0}),
        json!({"end": true, "exit": 0, "finished_ms": u64::MAX, "dropped": 0})
    );
    fs::write(job_spool::file(&dir, "latejob"), late).unwrap();
    let kept = job_spool::load(&dir, now_ms.min(u64::MAX - 1));
    assert!(
        kept.iter().any(|(id, _)| id == "latejob"),
        "the end-of-time job was dropped"
    );
    assert!(kept.len() <= job_spool::MAX_FILES);
    for (id, _) in &kept {
        assert!(
            !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric()),
            "id {id:?}"
        );
    }
    for e in fs::read_dir(&dir).unwrap().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        assert!(
            n.ends_with(".jsonl") || n.ends_with(".corrupt"),
            "unexpected file {n}"
        );
    }
    let again = job_spool::load(&dir, now_ms.min(u64::MAX - 1));
    assert_eq!(kept.len(), again.len(), "loading is idempotent");
    remove_dir(&dir);
}

#[test]
fn corrupt_spool_files_are_set_aside_and_never_panic() {
    for (name, bytes) in corpus("store_spool") {
        check_spool(&[("corpus".into(), bytes)], 1_700_000_000_000);
        eprintln!("corpus {name}: ok");
    }
    run("store_spool", 300, |c| {
        let n = c.rng.range(1, 6);
        let files: Vec<_> = (0..n).map(|_| spool_file(&mut c.rng)).collect();
        c.record(&files[0].1);
        let now = *c.rng.pick(&[0u64, 1_700_000_000_000, u64::MAX]);
        check_spool(&files, now);
    });
}

/// Found by the fuzzer: `finished_ms + retain_secs * 1000` wrapped (a panic with overflow checks)
/// for a spool header at the end of time, so a job that never expires was deleted as expired.
#[test]
fn a_job_finished_at_the_end_of_time_is_kept_not_expired_by_overflow() {
    let dir = case_dir("fuzz-spool-overflow");
    let log = format!(
        "{}\n{}\n",
        json!({"v": 1, "job": "late", "argv": ["a"], "started_ms": 1, "retain_secs": 5, "pid": 0}),
        json!({"end": true, "exit": 0, "finished_ms": u64::MAX, "dropped": 0})
    );
    fs::write(job_spool::file(&dir, "late"), &log).unwrap();
    let kept = job_spool::load(&dir, 1_700_000_000_000);
    assert_eq!(kept.len(), 1, "the job was dropped as expired");
    assert_eq!(
        fs::read_to_string(job_spool::file(&dir, "late")).unwrap(),
        log
    );
    remove_dir(&dir);
}

/// Same class as the expiry bug: numbers read from a spool file are not trusted. A huge restored
/// job id, `dropped` count and `seq` must not overflow (a panic with overflow checks, a wrap onto
/// another job's id without them).
#[test]
fn huge_numbers_in_a_spool_file_do_not_overflow_the_job_counters() {
    let dir = case_dir("fuzz-spool-numbers");
    let max = u64::MAX;
    let log = format!(
        "{}\n{}\n{}\n",
        json!({"v": 1, "job": "j18446744073709551615", "argv": ["a"], "started_ms": 1, "retain_secs": 4_000_000_000u64, "pid": 0}),
        json!({"seq": max, "ts_ms": 1, "stream": "stdout", "text": "x".repeat(10)}),
        json!({"end": true, "exit": 0, "finished_ms": 1, "dropped": max})
    );
    fs::create_dir_all(dir.join("jobs")).unwrap();
    fs::write(
        job_spool::file(&dir.join("jobs"), "j18446744073709551615"),
        &log,
    )
    .unwrap();
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    // New jobs get fresh ids and the restored one is still there, not replaced.
    let a = rt
        .call("job.start", json!({"argv": ["/bin/sh", "-c", "true"]}))
        .unwrap();
    let b = rt
        .call("job.start", json!({"argv": ["/bin/sh", "-c", "true"]}))
        .unwrap();
    assert_ne!(a["job"], b["job"]);
    assert!(
        rt.call("job.get", json!({"job": "j18446744073709551615"}))
            .is_ok()
    );
    remove_dir(&dir);
}

#[test]
fn the_rich_sample_layout_itself_loads() {
    let dir = case_dir("fuzz-rich-load");
    let file = dir.join("layout.json");
    fs::write(&file, rich_layout()).unwrap();
    let l = persist::load(Some(&file));
    assert!(
        l.status.quarantined.is_none() && l.status.frozen.is_none(),
        "{:?}",
        l.status
    );
    assert!(l.model.panes.len() >= 2, "{} panes", l.model.panes.len());
    remove_dir(&dir);
}
