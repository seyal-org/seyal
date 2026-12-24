use super::*;

fn store() -> Store {
    Store::default()
}
fn task(s: &mut Store) -> String {
    s.task_create("t", "p", None, None, Some("/x".into()), None, "me", 0)
        .unwrap()
        .id
}

#[test]
fn redacts_secret_keys_and_flags() {
    let v = redact(&json!({"Token":"a","nested":{"password":"b","ok":"fine"},
        "argv":["cmd","--api-key","k1","--secret=zzz","plain"],"Authorization":"Bearer x"}));
    assert_eq!(v["Token"], "[redacted]");
    assert_eq!(v["nested"]["password"], "[redacted]");
    assert_eq!(v["nested"]["ok"], "fine");
    assert_eq!(v["Authorization"], "[redacted]");
    assert_eq!(
        v["argv"],
        json!([
            "cmd",
            "--api-key",
            "[redacted]",
            "--secret=[redacted]",
            "plain"
        ])
    );
    assert!(!v.to_string().contains("zzz"));
}

#[test]
fn base64_roundtrip() {
    for n in 0..20 {
        let d: Vec<u8> = (0..n as u8).map(|x| x.wrapping_mul(37)).collect();
        assert_eq!(b64_decode(&b64_encode(&d)).unwrap(), d);
    }
    assert!(b64_decode("a").is_none());
    assert!(b64_decode("a!b=").is_none());
}

#[test]
fn work_record_lifecycle() {
    let mut s = store();
    let r = s.work_create("ship it", "alice", 1).unwrap();
    s.work_link(&r.id, "session", "s1", 2).unwrap();
    let (r2, new) = s.work_link(&r.id, "session", "s1", 3).unwrap();
    assert!(!new);
    assert_eq!(r2.links.sessions, vec!["s1"]);
    assert!(s.work_link(&r.id, "bogus", "x", 3).is_err());
    assert!(s.work_archive(&r.id, 4).is_err(), "archive needs closed");
    s.work_close(&r.id, Some("done".into()), 5).unwrap();
    assert!(s.work_close(&r.id, None, 6).is_err());
    assert_eq!(s.work_archive(&r.id, 7).unwrap().status, "archived");
    assert!(s.work_link(&r.id, "agent", "a", 8).is_err());
}

#[test]
fn uncertain_outcomes_never_become_known_by_finish() {
    let mut s = store();
    let r = s
        .receipt_start("a", "x", &json!({"token":"t"}), None, false, 1)
        .unwrap();
    assert_eq!(r.inputs["token"], "[redacted]");
    let r = s
        .receipt_finish(&r.id, Outcome::TransportError, None, None, None, 2)
        .unwrap();
    assert!(r.outcome.uncertain());
    assert!(
        s.receipt_finish(&r.id, Outcome::Succeeded, None, None, None, 3)
            .is_err()
    );
    assert!(
        s.receipt_finish(&r.id, Outcome::Verified, None, None, None, 3)
            .is_err()
    );
    let r = s
        .receipt_resolve(&r.id, Outcome::Verified, Some("job j1".into()), None, 4)
        .unwrap();
    assert_eq!(r.outcome, Outcome::Verified);
    assert!(
        s.receipt_resolve(&r.id, Outcome::Failed, None, None, 5)
            .is_err()
    );
}

#[test]
fn restart_turns_open_receipts_unknown() {
    let dir = crate::test_support::root().join(format!("sywork-{}-a", std::process::id()));
    let mut s = Store::load(Some(dir.clone()));
    let r = s
        .receipt_start("a", "x", &json!({}), None, false, 1)
        .unwrap();
    s.write_now();
    let s2 = Store::load(Some(dir.clone()));
    assert_eq!(s2.receipt_get(&r.id).unwrap().outcome, Outcome::Unknown);
    let _ = crate::test_support::remove_own(dir);
}

#[test]
fn claim_is_exclusive_idempotent_and_expires() {
    let mut s = store();
    let id = task(&mut s);
    let a = s.task_claim(&id, "a", Some(1000), 10).unwrap();
    assert!(!a.repeated);
    assert!(s.task_claim(&id, "a", Some(1000), 20).unwrap().repeated);
    assert_eq!(
        s.task_claim(&id, "b", None, 30).unwrap_err().code,
        "conflict"
    );
    assert_eq!(s.task_release(&id, "b", 30).unwrap_err().code, "denied");
    // After expiry b takes over and the stale holder is reported.
    let b = s.task_claim(&id, "b", None, 5000).unwrap();
    assert_eq!(b.released_stale.unwrap().holder, "a");
    assert!(
        s.task(&id)
            .unwrap()
            .journal
            .iter()
            .any(|j| j.event.contains("stale claim of a"))
    );
    assert!(s.task_release(&id, "b", 5001).unwrap());
    assert!(
        !s.task_release(&id, "b", 5002).unwrap(),
        "repeat release is a no-op"
    );
}

#[test]
fn concurrent_claims_have_one_winner() {
    use std::sync::{Arc, Mutex};
    let s = Arc::new(Mutex::new(store()));
    let id = task(&mut s.lock().unwrap());
    let wins: usize = (0..16)
        .map(|i| {
            let (s, id) = (s.clone(), id.clone());
            std::thread::spawn(move || {
                s.lock()
                    .unwrap()
                    .task_claim(&id, &format!("h{i}"), None, 10)
                    .is_ok()
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap() as usize)
        .sum();
    assert_eq!(wins, 1);
}

#[test]
fn stages_and_finish_rules() {
    let mut s = store();
    let id = task(&mut s);
    assert_eq!(
        s.task_stage(&id, Stage::Doing, "a", true, 1)
            .unwrap_err()
            .code,
        "denied",
        "needs claim"
    );
    s.task_claim(&id, "a", None, 1).unwrap();
    assert_eq!(
        s.task_stage(&id, Stage::Doing, "b", true, 2)
            .unwrap_err()
            .code,
        "denied"
    );
    s.task_stage(&id, Stage::Doing, "a", true, 2).unwrap();
    assert_eq!(
        s.task_stage(&id, Stage::Review, "a", true, 3)
            .unwrap_err()
            .code,
        "conflict",
        "no skipping verify"
    );
    s.task_stage(&id, Stage::Verify, "a", true, 3).unwrap();
    assert_eq!(
        s.task_stage(&id, Stage::Review, "a", false, 4)
            .unwrap_err()
            .code,
        "verification"
    );
    s.task_stage(&id, Stage::Review, "a", true, 4).unwrap();
    assert_eq!(
        s.task_stage(&id, Stage::Done, "a", true, 5)
            .unwrap_err()
            .code,
        "invalid_params"
    );
    assert_eq!(s.task_finish(&id, "b", true, 5).unwrap_err().code, "denied");
    assert_eq!(
        s.task_finish(&id, "a", false, 5).unwrap_err().code,
        "verification"
    );
    let t = s.task_finish(&id, "a", true, 5).unwrap();
    assert_eq!(t.stage, Stage::Done);
    assert!(t.claim.is_none());
    assert!(s.task_stage(&id, Stage::Doing, "a", true, 6).is_err());
}

#[test]
fn blocking_stops_claims_stage_changes_and_next() {
    let mut s = store();
    let id = task(&mut s);
    assert_eq!(s.task_next(0).unwrap().id, id);
    s.task_block(&id, "waiting on api", "a", 1).unwrap();
    assert!(s.task_next(1).is_none());
    assert_eq!(s.task_claim(&id, "a", None, 1).unwrap_err().code, "blocked");
    assert_eq!(
        s.task_stage(&id, Stage::Plan, "a", true, 1)
            .unwrap_err()
            .code,
        "blocked"
    );
    s.task_unblock(&id, "a", 2).unwrap();
    assert!(s.task_unblock(&id, "a", 2).is_err());
    s.task_claim(&id, "a", None, 3).unwrap();
    assert!(s.task_next(3).is_none(), "claimed tasks are not offered");
    assert_eq!(
        s.task(&id).unwrap().stage,
        Stage::Todo,
        "next never moves a task"
    );
}

#[test]
fn failed_verification_returns_task_to_doing() {
    let mut s = store();
    let id = task(&mut s);
    s.task_claim(&id, "a", None, 1).unwrap();
    s.task_stage(&id, Stage::Doing, "a", true, 1).unwrap();
    assert!(s.verify_begin(&id).is_err(), "not in verify yet");
    s.task_stage(&id, Stage::Verify, "a", true, 2).unwrap();
    assert_eq!(s.verify_begin(&id).unwrap(), "/x");
    assert!(s.verify_begin(&id).is_err(), "one at a time");
    let v = Verification {
        passed: false,
        exit: Some(1),
        timed_out: false,
        revision: "abc".into(),
        fingerprint: "f".into(),
        job: None,
        output_tail: "boom".into(),
        at_ms: 3,
    };
    let t = s.verify_finish(&id, v, 3).unwrap();
    assert_eq!(t.stage, Stage::Doing);
    assert!(!t.verifying);
}

#[test]
fn attachments_are_content_addressed_and_bounded() {
    let mut s = store();
    let (a, new) = s
        .attachment_put("n.txt", "text/plain", b"hello", 1)
        .unwrap();
    assert!(new);
    let (b, new2) = s
        .attachment_put("other.txt", "text/plain", b"hello", 2)
        .unwrap();
    assert!(!new2);
    assert_eq!(a.sha256, b.sha256);
    assert_eq!(s.attachments.len(), 1);
    assert_eq!(s.attachment_bytes(&a.sha256).unwrap(), b"hello");
    assert!(s.attachment_bytes("../../etc/passwd").is_err());
    let big = vec![0u8; MAX_ATTACHMENT_BYTES + 1];
    assert_eq!(
        s.attachment_put("b", "x/y", &big, 3).unwrap_err().code,
        "quota"
    );
    // Total quota.
    let mut s2 = store();
    let chunk = vec![1u8; MAX_ATTACHMENT_BYTES];
    let mut hit = false;
    for i in 0..(MAX_ATTACHMENT_TOTAL / MAX_ATTACHMENT_BYTES as u64 + 2) {
        let mut c = chunk.clone();
        c[0] = i as u8;
        if s2.attachment_put("c", "x/y", &c, 1).is_err() {
            hit = true;
            break;
        }
    }
    assert!(hit);
    // GC keeps referenced blobs only.
    let id = task(&mut s);
    s.task_attach(&id, &a.sha256, "me", 4).unwrap();
    s.attachment_put("junk", "x/y", b"junk", 5).unwrap();
    assert_eq!(s.attachment_gc().0, 1);
    assert_eq!(s.attachments.len(), 1);
}

#[test]
fn inbox_never_hides_blocked_and_unhides_on_state_change() {
    let mut s = store();
    let id = task(&mut s);
    s.task_block(&id, "why", "a", 1).unwrap();
    let items: Vec<Item> = s
        .inbox(vec![], 2, None, false)
        .into_iter()
        .map(|x| x.0)
        .collect();
    assert_eq!(items[0].group, "blocked");
    assert_eq!(
        s.inbox_hide(&items, &items[0].key, None, 2)
            .unwrap_err()
            .code,
        "denied"
    );
    assert_eq!(
        s.inbox_hide(&items, &items[0].key, Some(99), 2)
            .unwrap_err()
            .code,
        "denied"
    );
    let r = s
        .receipt_start("a", "x", &json!({}), None, false, 3)
        .unwrap();
    s.receipt_finish(&r.id, Outcome::Unknown, None, None, None, 4)
        .unwrap();
    let items: Vec<Item> = s
        .inbox(vec![], 5, None, false)
        .into_iter()
        .map(|x| x.0)
        .collect();
    let rk = items
        .iter()
        .find(|i| i.kind == "receipt")
        .unwrap()
        .key
        .clone();
    s.inbox_hide(&items, &rk, Some(100), 5).unwrap();
    assert!(s.inbox(vec![], 6, Some("unknown"), false).is_empty());
    assert_eq!(s.inbox(vec![], 6, Some("unknown"), true).len(), 1);
    assert_eq!(
        s.inbox(vec![], 101, Some("unknown"), false).len(),
        1,
        "snooze expired"
    );
    // Expiry is quiet: reading past it records nothing (no restore entry to announce).
    assert_eq!(
        s.audit.iter().filter(|a| a.key == rk).count(),
        1,
        "only the snooze itself"
    );
    s.inbox_hide(&items, &rk, None, 101).unwrap();
    assert!(
        s.inbox(vec![], 102, None, false)
            .iter()
            .all(|i| i.0.kind != "receipt")
    );
    // A new state is a new key, so it is unread again.
    s.receipt_resolve(&r.id, Outcome::Failed, None, None, 103)
        .unwrap();
    assert!(
        s.inbox(vec![], 104, None, false)
            .iter()
            .any(|i| i.0.kind == "receipt" && i.0.group == "failed")
    );
    assert_eq!(s.audit.len(), 2);
    s.inbox_restore(&rk, 105).unwrap();
    assert_eq!(s.audit.len(), 3);
}

/// A resent dismissal (its reply was lost) must not make room for itself by unhiding another item.
#[test]
fn dismissing_again_changes_nothing_even_when_the_table_is_full() {
    let mut s = store();
    let r = s
        .receipt_start("a", "x", &json!({}), None, false, 3)
        .unwrap();
    s.receipt_finish(&r.id, Outcome::Unknown, None, None, None, 4)
        .unwrap();
    let items: Vec<Item> = s
        .inbox(vec![], 5, None, false)
        .into_iter()
        .map(|x| x.0)
        .collect();
    let key = items[0].key.clone();
    for i in 0..MAX_DISMISSALS - 1 {
        s.hidden.insert(
            format!("other:{i}"),
            Hidden {
                at_ms: i as u64,
                until_ms: None,
            },
        );
    }
    let state = |s: &Store| {
        let mut keys: Vec<_> = s.hidden.iter().map(|(k, h)| (k.clone(), h.at_ms)).collect();
        keys.sort();
        (keys, s.audit.len())
    };
    s.inbox_hide(&items, &key, None, 9000).unwrap();
    let once = state(&s);
    assert_eq!(once.0.len(), MAX_DISMISSALS);
    s.inbox_hide(&items, &key, None, 9001).unwrap();
    assert_eq!(state(&s), once);
    // Snoozing an item already in the table needs no room either.
    s.inbox_hide(&items, &key, Some(9900), 9002).unwrap();
    assert_eq!(s.hidden.len(), MAX_DISMISSALS);
    // Dismissing a snoozed item is a change: it no longer comes back.
    s.inbox_hide(&items, &key, None, 9003).unwrap();
    assert_eq!(s.hidden[&key].until_ms, None);
}

#[test]
fn search_finds_across_kinds() {
    let mut s = store();
    s.work_create("Migrate the Database", "alice", 1).unwrap();
    s.task_create("fix database lock", "", None, None, None, None, "a", 1)
        .unwrap();
    s.receipt_start(
        "bot",
        "db-migrate",
        &json!({"x": "database"}),
        None,
        false,
        1,
    )
    .unwrap();
    assert_eq!(s.search("DATABASE", 50).len(), 3);
    assert_eq!(s.search("database", 1).len(), 1);
    assert!(s.search("zzz", 50).is_empty());
}

/// HNB-08: a full receipt table never drops a mutation that took effect; it says busy.
#[test]
fn a_full_receipt_table_keeps_succeeded_mutations_and_reports_busy() {
    let mut s = store();
    for i in 0..MAX_RECEIPTS {
        let r = s
            .receipt_open(
                ROpen {
                    actor: "a",
                    target: &format!("t{i}"),
                    inputs: &serde_json::json!({}),
                    work: None,
                    queued: false,
                    host: None,
                    mutation: true,
                    retry_of: None,
                },
                1,
            )
            .unwrap();
        s.receipt_finish(&r.id, Outcome::Succeeded, Some(0), None, None, 2)
            .unwrap();
    }
    let first = s.receipts[0].id.clone();
    let e = s
        .receipt_open(
            ROpen {
                actor: "a",
                target: "one more",
                inputs: &serde_json::json!({}),
                work: None,
                queued: false,
                host: None,
                mutation: true,
                retry_of: None,
            },
            3,
        )
        .unwrap_err();
    assert_eq!(e.code, "busy");
    assert_eq!(s.receipts[0].id, first, "nothing was evicted");
}
