//! The `more/` files, the saved hosts and the grants across a state-directory handoff (ADR-0004):
//! once the directory is released this runtime never writes them again, a change is refused
//! instead of acknowledged, and a handoff that does not happen gives everything back.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    runtime::{HANDED_OFF, Runtime},
    sync::LockExt,
};

const DEADLINE: Duration = Duration::from_secs(60);
const FILES: [&str; 7] = [
    "more/core.json",
    "more/review.json",
    "more/remote.json",
    "more/plugins.json",
    "more/teamwork.json",
    "more/automation.json",
    "ext/hosts.json",
];

fn dir(name: &str) -> std::path::PathBuf {
    crate::test_support::unique_dir(name)
}

/// A state directory that is also a repository with one commit (`gate.require` wants one).
fn repo_dir(name: &str) -> std::path::PathBuf {
    let d = dir(name);
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&d)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "one"]);
    d
}

fn open(d: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(d.join("layout.json")))
}

/// The bytes of every file this test is about (`None`: no file).
fn bytes(d: &Path) -> Vec<Option<Vec<u8>>> {
    FILES
        .iter()
        .map(|f| std::fs::read(d.join(f)).ok())
        .collect()
}

/// One change per file, with a value that depends on `n`.
fn changes(d: &Path, n: u64) -> Vec<(&'static str, Value)> {
    let dir = d.display().to_string();
    vec![
        (
            "secret.set",
            json!({"name": format!("K{n}"), "source": {"kind": "env", "var": "HOME"}, "allow": ["/bin/sh"]}),
        ),
        (
            "gate.require",
            json!({"dir": dir, "checks": ["c"], "commands": {"c": ["/bin/echo", format!("{n}")]}}),
        ),
        (
            "compose.attach",
            json!({"host": "h", "kind": "session", "target": format!("s{n}")}),
        ),
        ("market.unpin", json!({})),
        ("dispatch.pause", json!({"reason": format!("p{n}")})),
        (
            "schedule.add",
            json!({"name": format!("n{n}"), "action": "session.list", "every_ms": 3_600_000}),
        ),
        (
            "host.add",
            json!({"label": format!("l{n}"), "host": format!("h{n}.invalid")}),
        ),
    ]
}

fn set_host(rt: &Arc<Runtime>, n: u64) -> crate::runtime::CallResult {
    rt.call(
        "clipboard.policy",
        json!({"set": {"hosts": {format!("w{n}"): {"read": "deny", "write": "ask"}}}}),
    )
}

fn hosts_on_disk(d: &Path) -> serde_json::Map<String, Value> {
    let v: Value =
        serde_json::from_slice(&std::fs::read(d.join("more/core.json")).unwrap()).unwrap();
    let data = &v["data"];
    ["shared", "local"]
        .iter()
        .find_map(|p| data[p]["clipboard"]["hosts"].as_object().cloned())
        .unwrap_or_default()
}

/// Every file has its own change refused in the window, nothing reaches the disk (not from a
/// change, the retry timer or a shutdown save), and the health report says why.
#[test]
fn every_file_is_refused_and_left_alone_while_handed_off() {
    let d = repo_dir("more-handoff-all");
    let rt = open(&d);
    for (m, p) in changes(&d, 1) {
        rt.call(m, p).unwrap_or_else(|e| panic!("{m}: {e:?}"));
    }
    let before = bytes(&d);
    assert!(before.iter().all(Option::is_some), "a file was not written");
    rt.release_state_lock();
    assert_eq!(bytes(&d), before);
    for (m, p) in changes(&d, 2) {
        let e = rt.call(m, p).expect_err(m);
        assert_eq!(e.code, "unavailable", "{m}: {e:?}");
    }
    // A background record is not refused, only not written.
    rt.automation_file().d.locked().sched.next += 7;
    rt.more.save();
    rt.rx().save_hosts(&rt.rx().hosts.locked());
    rt.retry_failed_saves();
    assert_eq!(bytes(&d), before, "a handed-off runtime wrote a file");
    let h = rt.call("core.health", json!({})).unwrap();
    for file in ["core", "automation"] {
        assert!(
            h["frozen_stores"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["store"] == "more" && f["file"] == file && f["reason"] == "handed_off"),
            "{file}: {h}"
        );
    }
    let e = rt
        .call("state.rollback", json!({"store": "more"}))
        .unwrap_err();
    assert_eq!(e.code, "unavailable", "{e:?}");
    // The handoff did not happen: the background record is written and changes work again.
    rt.retake_state_lock();
    assert_ne!(
        bytes(&d)[5],
        before[5],
        "the dropped record was not written"
    );
    for (m, p) in changes(&d, 3) {
        rt.call(m, p).unwrap_or_else(|e| panic!("{m}: {e:?}"));
    }
}

/// A writer keeps changing a `more` file while the directory is released. Returns what was
/// acknowledged; checks that something was refused and that no other error was given.
fn race(rt: &Arc<Runtime>, during: impl FnOnce()) -> Vec<u64> {
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let (rt, stop) = (rt.clone(), stop.clone());
        std::thread::spawn(move || {
            let (mut acked, mut refused, mut n) = (vec![], 0, 0);
            while !stop.load(SeqCst) {
                n += 1;
                match set_host(&rt, n) {
                    Ok(_) => acked.push(n),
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
    let t = Instant::now();
    while rt.more.core.d.locked().clipboard.hosts.len() < 20 {
        assert!(
            !writer.is_finished(),
            "the writer gave up (its panic says why)"
        );
        assert!(t.elapsed() < DEADLINE, "the writer never started");
        std::thread::yield_now();
    }
    during();
    stop.store(true, SeqCst);
    let (acked, refused) = writer.join().unwrap();
    assert!(refused > 0, "nothing was refused");
    acked
}

/// Lets a racing writer run on (a lower bound, nothing is concluded from it being enough).
fn run_on() {
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(100) {
        std::thread::yield_now();
    }
}

/// The handoff succeeds: the successor's own changes survive everything the old runtime still
/// does, and every change the old one acknowledged was there for the successor to read.
#[test]
fn a_racing_writer_never_overwrites_the_successor() {
    let d = repo_dir("more-handoff-success");
    let rt = open(&d);
    let mut after = vec![];
    let acked = race(&rt, || {
        rt.release_state_lock();
        let successor = open(&d);
        for (m, p) in changes(&d, 9) {
            successor
                .call(m, p)
                .unwrap_or_else(|e| panic!("{m}: {e:?}"));
        }
        after = bytes(&d);
        run_on();
    });
    rt.more.save();
    rt.retry_failed_saves();
    rt.shutdown(Duration::from_secs(5));
    assert_eq!(bytes(&d), after, "the old runtime wrote over its successor");
    let on_disk = hosts_on_disk(&d);
    for n in &acked {
        assert!(
            on_disk.contains_key(&format!("w{n}")),
            "w{n} was acknowledged but the successor never saw it"
        );
    }
    let again = open(&d);
    let list = again.call("schedule.list", json!({})).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list[0]["name"], "n9");
    let secrets = again.call("secret.list", json!({})).unwrap();
    assert_eq!(secrets[0]["name"], "K9");
}

/// The handoff is aborted: nothing is written in the window, every acknowledged change is on disk
/// afterwards, and the runtime that could not get the directory back stays frozen.
#[test]
fn a_racing_writer_loses_nothing_when_the_handoff_is_aborted() {
    let d = dir("more-handoff-abort");
    let rt = open(&d);
    let mut acked = race(&rt, || {
        rt.release_state_lock();
        let frozen = bytes(&d);
        run_on();
        assert_eq!(bytes(&d), frozen, "a write landed after the release");
        // Another process still holds the directory: the freeze stays.
        let claim = crate::statelock::acquire(&d).unwrap();
        rt.retake_state_lock();
        run_on();
        assert_eq!(bytes(&d), frozen, "a write landed without the directory");
        assert_eq!(set_host(&rt, 1).unwrap_err().code, "unavailable");
        drop(claim);
        rt.retake_state_lock();
        run_on();
    });
    set_host(&rt, 1_000_000).unwrap();
    acked.push(1_000_000);
    let on_disk = hosts_on_disk(&d);
    for n in &acked {
        assert!(
            on_disk.contains_key(&format!("w{n}")),
            "w{n} was acknowledged but is not on disk"
        );
    }
    let kept = rt.more.core.d.locked().clipboard.hosts.len();
    assert_eq!(on_disk.len(), kept, "memory and disk differ after an abort");
}

/// A release that lands while a change waits for the write lock: not on disk, so never
/// acknowledged.
#[test]
fn a_release_landing_while_a_change_waits_is_never_acknowledged() {
    let d = dir("more-handoff-wait");
    let rt = open(&d);
    set_host(&rt, 1).unwrap();
    let writes = rt.more.save_written_for_test();
    let change = {
        let rt = rt.clone();
        std::thread::spawn(move || set_host(&rt, 2))
    };
    let t = Instant::now();
    while rt.more.core.d.locked().clipboard.hosts.len() < 2 {
        assert!(
            !change.is_finished(),
            "the change was answered before its write"
        );
        assert!(t.elapsed() < DEADLINE, "the change never arrived");
        std::thread::yield_now();
    }
    rt.more.core.store.locked().frozen = Some(HANDED_OFF.into());
    drop(writes);
    let e = change.join().unwrap().unwrap_err();
    assert_eq!(e.code, "outcome_uncertain", "{e:?}");
    assert_eq!(hosts_on_disk(&d).len(), 1);
    rt.more.thaw(HANDED_OFF);
    assert_eq!(hosts_on_disk(&d).len(), 2);
}

/// A freeze for another reason is neither replaced by a handoff nor lifted with it.
#[test]
fn an_older_freeze_outlives_a_handoff() {
    let d = dir("more-handoff-other");
    let rt = open(&d);
    rt.more.core.store.locked().frozen = Some("rolled back".into());
    rt.tokens().store.frozen = Some("rolled back".into());
    rt.release_state_lock();
    rt.retake_state_lock();
    let core = rt.more.core.store.locked().frozen.clone();
    assert_eq!(core.as_deref(), Some("rolled back"));
    let tokens = rt.tokens().store.frozen.clone();
    assert_eq!(tokens.as_deref(), Some("rolled back"));
    assert_eq!(rt.review_file().store.locked().frozen, None);
}

/// Hosts first loaded while the directory is handed off are read and never written, and come back
/// with it.
#[test]
fn hosts_first_loaded_in_the_window_are_not_written() {
    let d = dir("hosts-handoff-late");
    std::fs::create_dir_all(d.join("ext")).unwrap();
    // A profile from before unique ids: loading it writes the file with the id it was given.
    let file = d.join("ext/hosts.json");
    std::fs::write(&file, br#"[{"id":"h1","label":"a","host":"a.invalid"}]"#).unwrap();
    let before = std::fs::read(&file).unwrap();
    let rt = open(&d);
    assert!(rt.rx_if_started().is_none());
    rt.release_state_lock();
    let list = rt.call("host.list", json!({})).unwrap();
    assert_eq!(list[0]["label"], "a", "{list}");
    let e = rt
        .call("host.remove", json!({"host_id": "h1"}))
        .unwrap_err();
    assert_eq!(e.code, "unavailable", "{e:?}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    rt.retake_state_lock();
    assert_ne!(std::fs::read(&file).unwrap(), before, "the id was not kept");
    rt.call("host.remove", json!({"host_id": "h1"})).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"[]");
}

/// Nothing due is started in the window: it could not be recorded, and the successor runs it.
#[test]
fn what_is_due_stays_due_while_handed_off() {
    let d = dir("more-handoff-due");
    let rt = open(&d);
    // Only the two explicit ticks below should see this schedule as due. The
    // background driver can otherwise win the race during a slow disk flush.
    let schedule = rt
        .call(
            "schedule.add",
            json!({"name": "s", "action": "session.list", "every_ms": 60_000}),
        )
        .unwrap();
    let later = schedule["next_ms"].as_u64().unwrap();
    rt.release_state_lock();
    let out = crate::events::sched::tick(&rt, later, true);
    assert_eq!(out["ran"], json!([]), "{out}");
    let e = rt.call("schedule.tick", json!({})).unwrap_err();
    assert_eq!(e.code, "unavailable");
    rt.retake_state_lock();
    let out = crate::events::sched::tick(&rt, later, true);
    assert_eq!(out["ran"][0]["outcome"]["ok"], true, "{out}");
}

const TOKENS: &str = "ext/tokens.json";

/// A grant a person issued; its id and secret.
fn grant(rt: &Runtime, n: usize, single_use: bool) -> (String, String) {
    rt.tokens()
        .issue_with(
            &format!("g{n}"),
            "device",
            &format!("who{n}"),
            vec!["read".into()],
            (None, None, None),
            600,
            crate::security::token::Extras {
                single_use,
                ..Default::default()
            },
        )
        .unwrap()
}

fn stored_grants(d: &Path) -> crate::security::token::Tokens {
    crate::security::token::Tokens::load(Some(d.join(TOKENS)))
}

/// The grants are the successor's too: a revocation it would never learn of is refused instead of
/// acknowledged, a single-use grant is not burnt here and accepted there, nothing is written, and a
/// handoff that does not happen gives the table back with what was retired meanwhile.
#[test]
fn grants_are_refused_and_left_alone_while_handed_off() {
    let d = dir("tokens-handoff");
    let rt = open(&d);
    let (id, _) = grant(&rt, 1, false);
    let (_, once) = grant(&rt, 2, true);
    let pane = rt
        .tokens()
        .issue_pane(
            "session s9",
            "pane-session:s9",
            vec!["read".into()],
            (Some(vec!["s9".into()]), None, None),
            600,
            "s9",
        )
        .unwrap()
        .0;
    let before = std::fs::read(d.join(TOKENS)).unwrap();
    rt.release_state_lock();
    for (m, p) in [
        ("token.revoke", json!({"token_id": id})),
        ("token.revoke_subject", json!({"subject": "*"})),
        (
            "privacy.delete",
            json!({"what": ["tokens"], "confirm": "delete"}),
        ),
        ("core.auth", json!({"token": once})),
    ] {
        let e = rt.call(m, p).expect_err(m);
        assert_eq!(e.code, "unavailable", "{m}: {e:?}");
    }
    let refused = rt
        .tokens()
        .issue("late", "device", "x", vec!["read".into()], None, 600)
        .unwrap_err();
    assert_eq!(refused.0, "unavailable");
    assert!(!rt.tokens().is_revoked(&id), "refused, yet it took effect");
    // An ended pane's credential is retired in memory whatever happens to the file.
    assert_eq!(rt.tokens().remove_pane_session("s9"), 1);
    rt.retry_failed_saves();
    assert_eq!(
        std::fs::read(d.join(TOKENS)).unwrap(),
        before,
        "a handed-off runtime wrote the grants"
    );
    let h = rt.call("core.health", json!({})).unwrap();
    assert!(
        h["frozen_stores"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["store"] == "tokens" && f["reason"] == "handed_off"),
        "{h}"
    );
    // The handoff did not happen.
    rt.retake_state_lock();
    let kept = stored_grants(&d);
    assert!(kept.items.iter().any(|g| g.id == id && !g.revoked));
    assert!(
        kept.items.iter().all(|g| g.id != pane),
        "the retired credential came back"
    );
    rt.call("core.auth", json!({"token": once})).unwrap();
    rt.call("core.auth", json!({"token": once})).unwrap_err();
    let r = rt.call("token.revoke", json!({"token_id": id})).unwrap();
    assert_eq!(r["persisted"], true, "{r}");
    assert!(stored_grants(&d).is_revoked(&id));
}

/// Revocations race the release: each one acknowledged is on disk for the successor to read, and
/// the old runtime writes nothing over the file afterwards.
#[test]
fn a_revocation_racing_the_handoff_is_kept_or_refused() {
    let d = dir("tokens-handoff-race");
    let rt = open(&d);
    let ids: Vec<String> = (0..60).map(|n| grant(&rt, n, false).0).collect();
    let started = Arc::new(AtomicBool::new(false));
    let revoker = {
        let (rt, ids, started) = (rt.clone(), ids.clone(), started.clone());
        std::thread::spawn(move || {
            let mut acked = vec![];
            for (n, id) in ids.into_iter().enumerate() {
                match rt.call("token.revoke", json!({"token_id": id})) {
                    Ok(r) => {
                        assert_eq!(r["persisted"], true, "{r}");
                        acked.push(id);
                    }
                    Err(e) => assert_eq!(e.code, "unavailable", "{e:?}"),
                }
                started.store(n >= 3, SeqCst);
            }
            acked
        })
    };
    let t = Instant::now();
    while !started.load(SeqCst) {
        assert!(t.elapsed() < DEADLINE, "the revocations never started");
        std::thread::yield_now();
    }
    rt.release_state_lock();
    let successor = std::fs::read(d.join(TOKENS)).unwrap();
    let acked = revoker.join().unwrap();
    rt.retry_failed_saves();
    assert_eq!(std::fs::read(d.join(TOKENS)).unwrap(), successor);
    let on_disk = stored_grants(&d);
    for id in &ids {
        assert_eq!(on_disk.is_revoked(id), acked.contains(id), "{id}");
    }
}

#[test]
fn review_comments_are_refused_and_left_alone_while_handed_off() {
    let d = repo_dir("more-review-handoff");
    std::fs::write(d.join("f.txt"), "one\n").unwrap();
    let rt = open(&d);
    let tree = rt.call("changes.get", json!({"path": d})).unwrap()["tree"].clone();
    let comment = json!({"path": d, "tree": tree, "file": "f.txt", "line": 1, "text": "note"});
    let id = rt.call("review.comment", comment.clone()).unwrap()["id"].clone();
    let file = d.join("more/review.json");
    let before = std::fs::read(&file).unwrap();
    rt.release_state_lock();
    for (action, params) in [
        ("review.comment", comment),
        ("review.edit", json!({"path": d, "id": id, "text": "other"})),
        ("review.resolve", json!({"path": d, "id": id})),
        ("review.delete", json!({"path": d, "id": id})),
    ] {
        let e = rt.call(action, params).expect_err(action);
        assert_eq!(e.code, "unavailable", "{action}: {e:?}");
    }
    assert_eq!(std::fs::read(&file).unwrap(), before);
}
