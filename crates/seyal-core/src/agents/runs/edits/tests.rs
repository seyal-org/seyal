use super::*;

#[test]
fn an_open_pty_does_not_keep_an_old_discovered_run_live() {
    let rt = Runtime::new();
    let opened = rt
        .call(
            "agent.start",
            json!({"name":"observed","kind":"worker",
        "placement":"tab","argv":["/bin/sh","-c","exec cat"]}),
        )
        .unwrap();
    let run = opened["run_id"].as_str().unwrap();
    let session = opened["session"].as_str().unwrap();
    assert!(rt.edit_run_is_live(run, session, None));
    // The PTY stays open, while the process group recorded by discovery is gone.
    assert!(!rt.edit_run_is_live(run, session, Some(i32::MAX)));
    rt.shutdown(std::time::Duration::from_secs(5));
}

#[test]
fn automatic_send_uses_checkout_membership_and_requires_live_run_records() {
    let root = crate::test_support::unique_dir("review-live-runs");
    let checkout = root.join("checkout");
    let away = root.join("away");
    for dir in [&checkout, &away] {
        std::fs::create_dir_all(dir).unwrap();
        for args in [
            vec!["init", "-q"],
            vec!["commit", "-qm", "start", "--allow-empty"],
        ] {
            assert!(
                std::process::Command::new("git")
                    .current_dir(dir)
                    .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        }
    }
    let checkout = checkout.canonicalize().unwrap();
    let rt = Runtime::new();
    let start = |name, cwd: &Path| {
        rt.call(
            "agent.start",
            json!({"name":name,"kind":"worker","placement":"tab",
            "cwd":cwd,"argv":["/bin/sh","-c","exec cat"]}),
        )
        .unwrap()["run_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let historical = start("historical", &checkout);
    rt.call("agent.close", json!({"agent":"historical"}))
        .unwrap();
    let mut book = rt.runs.locked();
    let history = book.rows.get_mut(&historical).unwrap();
    let mut legacy = history.clone();
    legacy
        .events
        .retain(|event| event.kind != "checkout_verified");
    assert!(!super::super::edit_store::expected(&root, &legacy));
    assert!(super::super::edit_store::expected(&root, history));
    history.evidence.incomplete = true;
    drop(book);

    let first = start("first", &checkout);
    let elsewhere = start("elsewhere", &away);
    let auto = |context| {
        rt.prepare_review_recipient(
            &checkout,
            context,
            &first,
            std::iter::once("file.txt".to_owned()),
        )
    };
    assert!(auto("").is_some(), "one live agent in this checkout");
    let elsewhere_session = rt.runs.locked().rows[&elsewhere].session.clone();
    rt.x_per("elsewhere", &elsewhere_session, |p| p.places.more = 1);
    assert!(
        auto("").is_none(),
        "another run's repository list is incomplete"
    );
    rt.x_per("elsewhere", &elsewhere_session, |p| p.places.more = 0);

    let second = start("second", &checkout);
    let change = ReviewChange::read(&checkout).unwrap();
    let context = change.context().unwrap();
    std::fs::write(checkout.join("file.txt"), "reported\n").unwrap();
    let mut remaining = MAX_BYTES;
    let recorded = fingerprint(&rt, &checkout, "file.txt", &mut remaining).unwrap();
    let mut book = rt.runs.locked();
    book.rows
        .get_mut(&first)
        .unwrap()
        .evidence
        .edits
        .push_back(Edit {
            repo: 0,
            path: "file.txt".into(),
            at_ms: 0,
            fingerprint: recorded,
            change: change.clone(),
        });
    drop(book);
    let recipient = auto(&context).expect("one of two complete runs reported the file");
    let listing = || rt.call("changes.get", json!({"path":checkout})).unwrap();
    assert_eq!(listing()["attribution"]["file.txt"]["recipient_run"], first);
    let grant = access::Caller {
        scopes: vec!["read".into()],
        actions: Some(vec!["agent.get".into()]),
        ..access::Caller::full()
    };
    let grant_sees_edit = || {
        access::with_caller(Some(grant.clone()), || {
            rt.file_claims(&checkout, &change, &BTreeSet::from(["file.txt".into()]))
                .0
                .contains_key("file.txt")
        })
    };
    assert!(grant_sees_edit());
    rt.agents.locked().get_mut("first").unwrap().discovered_pgid = Some(i32::MAX);
    assert!(!grant_sees_edit());
    rt.agents.locked().get_mut("first").unwrap().discovered_pgid = None;
    let second_row = rt.runs.locked().rows.remove(&second).unwrap();
    assert!(auto(&context).is_none(), "the other live run has no record");
    assert!(listing()["attribution"]["file.txt"]["recipient_run"].is_null());
    assert!(recipient.check_evidence(&rt.runs.locked()).is_err());
    let mut book = rt.runs.locked();
    book.rows.insert(second, second_row);
    book.capacity_reached = true;
    drop(book);
    assert!(auto(&context).is_none(), "the history has reached capacity");
    assert!(recipient.check_evidence(&rt.runs.locked()).is_err());
    rt.shutdown(std::time::Duration::from_secs(5));
}
