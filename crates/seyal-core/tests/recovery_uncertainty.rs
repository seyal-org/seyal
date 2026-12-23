//! #16 (F11, invariant 3): a durable write whose rename landed but whose directory sync failed.
//! The writer marks the error (`private::written_not_durable`); callers that act on it must not
//! report a change as not made while the file holds it, nor replay one unsafely. Faults are
//! injected through `private::Inject`; each case prints `F11 | fault | expected | observed`.
mod common;

use std::{fs, io::ErrorKind, path::Path, sync::Arc, sync::Mutex};

use serde_json::Value;
use seyal_core::private::{self, Fault, Inject, Step};

/// One fault at one step of every write.
struct Plan(Step, Fault);

impl Plan {
    fn at(step: Step, fault: Fault) -> Plan {
        Plan(step, fault)
    }
}

impl Inject for Plan {
    fn at(&self, step: Step, _target: &Path) -> Option<Fault> {
        (step == self.0).then_some(self.1)
    }
}

fn dir(name: &str) -> std::path::PathBuf {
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
