use super::*;
use crate::sync::LockExt as _;

#[test]
fn issue_verify_revoke_and_no_escalation() {
    let mut t = Tokens::default();
    let (id, secret) = t
        .issue("phone", "device", "pixel", vec!["read".into()], None, 60)
        .unwrap();
    assert!(secret.starts_with("syt_") && secret.len() > 40);
    assert!(
        !serde_json::to_string(&t.items).unwrap().contains(&secret),
        "stored hashed"
    );
    assert_eq!(t.verify(&secret).unwrap().scopes, ["read"]);
    assert_eq!(t.verify("syt_nope").unwrap_err().0, "auth_failed");
    assert_eq!(
        t.issue("x", "agent", "a", vec!["approve".into()], None, 60)
            .unwrap_err()
            .0,
        "denied"
    );
    assert!(
        t.issue("x", "agent", "a", vec!["read".into()], None, 0)
            .is_err()
    );
    assert!(t.revoke(&id));
    assert_eq!(t.verify(&secret).unwrap_err().1, "token revoked");
    let (_, s2) = t
        .issue("e", "agent", "a", vec!["read".into()], None, 60)
        .unwrap();
    t.items.last_mut().unwrap().expires = now();
    assert_eq!(t.verify(&s2).unwrap_err().1, "token expired");
}

#[test]
fn handoff_receipts_bind_pane_grants_to_their_durable_session_and_pane() {
    let file = tmp_state().with_file_name("tokens.json");
    let mut incumbent = Tokens::load(Some(file.clone()));
    let (pane_id, pane_secret) = incumbent
        .issue_pane_with_placement(
            "pane p7",
            "pane-session:s7",
            vec!["read".into(), "input".into(), "spawn".into()],
            (Some(vec!["s7".into()]), Some(vec!["p7".into()]), None),
            600,
            "s7",
            true,
        )
        .unwrap();
    let (_, detached_secret) = incumbent
        .issue_pane(
            "session s8",
            "pane-session:s8",
            vec!["read".into(), "input".into()],
            (Some(vec!["s8".into()]), None, None),
            600,
            "s8",
        )
        .unwrap();
    let (user_id, _) = incumbent
        .issue(
            "Other",
            "agent",
            "pane-session:s7",
            vec!["read".into()],
            Some(vec!["s7".into()]),
            600,
        )
        .unwrap();
    let bindings = [("s7".into(), Some("p7".into())), ("s8".into(), None)];
    let manifest = incumbent.snapshot_pane_handoff(&bindings).unwrap();
    let json = serde_json::to_string(&manifest).unwrap();
    assert_eq!(manifest.0.len(), 2);
    assert!(json.contains(&pane_id));
    assert!(!json.contains(&pane_secret) && !json.contains(&detached_secret));
    assert!(!json.contains(&incumbent.verify(&pane_secret).unwrap().hash));
    assert!(!manifest.0.iter().any(|receipt| receipt.id == user_id));

    let successor = Tokens::load_tentative(Some(file.clone())).unwrap();
    successor
        .validate_pane_handoff(&manifest, &bindings)
        .unwrap();
    for (session, pane, secret) in [
        ("s7", Some("p7"), &pane_secret),
        ("s8", None, &detached_secret),
    ] {
        let grant = successor.verify(secret).unwrap();
        assert_eq!(grant.person_opened_pane, pane.is_some());
        assert_eq!(
            grant.sessions.as_deref(),
            Some([session.to_string()].as_slice())
        );
        assert_eq!(
            grant
                .panes
                .as_ref()
                .and_then(|ids| ids.first())
                .map(String::as_str),
            pane
        );
        assert_eq!(grant.scopes.contains(&"spawn".into()), pane.is_some());
    }
    let wrong_bindings = [("s7".into(), Some("p9".into())), ("s8".into(), None)];
    assert!(
        successor
            .validate_pane_handoff(&manifest, &wrong_bindings)
            .is_err()
    );
    let duplicate = [bindings[0].clone(), bindings[0].clone()];
    assert!(
        successor
            .validate_pane_handoff(&manifest, &duplicate)
            .is_err()
    );

    assert!(incumbent.revoke(&pane_id));
    assert!(
        successor
            .validate_pane_handoff(&manifest, &bindings)
            .is_err(),
        "an already loaded table cannot preserve a newer revoked credential"
    );
    let revoked = Tokens::load_tentative(Some(file)).unwrap();
    assert!(revoked.validate_pane_handoff(&manifest, &bindings).is_err());
    assert!(revoked.verify(&pane_secret).is_err());
    assert!(revoked.verify(&detached_secret).is_ok());
}

#[test]
fn frozen_fileless_token_store_refuses_writes() {
    let mut tokens = Tokens::default();
    tokens.commit().unwrap(); // A healthy in-memory store remains writable.

    tokens.freeze("poisoned lock: test invariant");
    let error = tokens.write_current().unwrap_err();
    assert_eq!(error.0.0, "store_frozen");
    assert!(!error.1, "a fileless store cannot have landed a write");

    assert_eq!(
        tokens
            .issue("phone", "device", "pixel", vec!["read".into()], None, 60)
            .unwrap_err()
            .0,
        "store_frozen"
    );
    assert!(tokens.items.is_empty(), "the refused grant is rolled back");
}

#[test]
fn tentative_token_loading_leaves_damaged_and_older_stores_in_place() {
    let dir = tmp_state().parent().unwrap().to_path_buf();
    let file = dir.join("tokens.json");
    for original in [
        b"not json".as_slice(),
        br#"{"store_schema":2,"data":{"items":[],"next":0}}"#,
    ] {
        std::fs::write(&file, original).unwrap();
        assert!(Tokens::load_tentative(Some(file.clone())).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), original);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }
}

#[test]
fn pane_retirement_preserves_user_grants_with_the_same_subject() {
    let file = tmp_state();
    let rt = crate::runtime::Runtime::with_state(Some(file.clone()));
    let subject = "pane-session:s7";
    let user = rt
        .call(
            "token.issue",
            json!({"label": "User grant", "kind": "agent", "subject": subject,
                "scopes": ["read"], "sessions": ["s7"], "ttl_secs": 600}),
        )
        .unwrap();
    let mut tokens = rt.tokens();
    let pane = tokens
        .issue_pane(
            "pane p7",
            subject,
            vec!["read".into(), "input".into(), "spawn".into()],
            (Some(vec!["s7".into()]), Some(vec!["p7".into()]), None),
            600,
            "s7",
        )
        .unwrap();

    assert_eq!(tokens.remove_pane_session("s7"), 1);
    assert!(tokens.verify(user["token"].as_str().unwrap()).is_ok());
    assert_eq!(tokens.verify(&pane.1).unwrap_err().0, "auth_failed");
    drop(tokens);

    let pane = rt
        .tokens()
        .issue_pane(
            "pane p7",
            subject,
            vec!["read".into(), "input".into(), "spawn".into()],
            (Some(vec!["s7".into()]), Some(vec!["p7".into()]), None),
            600,
            "s7",
        )
        .unwrap();
    rt.end_session("s7");
    assert!(rt.tokens().verify(user["token"].as_str().unwrap()).is_ok());
    assert!(rt.tokens().verify(&pane.1).is_err());
    let _ = rt.shutdown(std::time::Duration::from_secs(1));

    let restarted = crate::runtime::Runtime::with_state(Some(file));
    assert!(
        restarted
            .tokens()
            .verify(user["token"].as_str().unwrap())
            .is_ok()
    );
    let _ = restarted.shutdown(std::time::Duration::from_secs(1));
}

#[test]
fn failed_replacement_removes_only_its_new_pane_credential() {
    let mut tokens = Tokens::default();
    let targets = (Some(vec!["s10".into()]), Some(vec!["p10".into()]), None);
    let old = tokens
        .issue_pane(
            "pane p10",
            "pane-session:s10",
            vec!["read".into(), "input".into(), "spawn".into()],
            targets.clone(),
            600,
            "s10",
        )
        .unwrap();
    let failed = tokens
        .issue_pane(
            "pane p10",
            "pane-session:s10",
            vec!["read".into(), "input".into(), "spawn".into()],
            targets.clone(),
            600,
            "s10",
        )
        .unwrap();
    assert_eq!(tokens.remove_pane_credential("s10", &failed.1), 1);
    assert!(tokens.verify(&old.1).is_ok());
    assert!(tokens.verify(&failed.1).is_err());

    let published = tokens
        .issue_pane(
            "pane p10",
            "pane-session:s10",
            vec!["read".into(), "input".into(), "spawn".into()],
            targets,
            600,
            "s10",
        )
        .unwrap();
    assert_eq!(
        tokens.replace_pane_credentials("s10", Some(&published.1)),
        1
    );
    assert!(tokens.verify(&old.1).is_err());
    assert!(tokens.verify(&published.1).is_ok());
}

#[test]
fn ambiguous_legacy_pane_shape_requires_reissue_and_is_preserved() {
    let mut tokens = Tokens::default();
    let (_, secret) = tokens
        .issue_targets(
            "session s8",
            "agent",
            "pane-session:s8",
            vec!["read".into(), "input".into()],
            (Some(vec!["s8".into()]), None, None),
            600,
        )
        .unwrap();
    tokens.items[0].origin = None;
    let (_, ordinary) = tokens
        .issue(
            "ordinary",
            "agent",
            "pane-session:ordinary",
            vec!["read".into()],
            None,
            600,
        )
        .unwrap();
    tokens.items[1].origin = None;
    let (_, attached_with_session_label) = tokens
        .issue_targets(
            "session s8",
            "agent",
            "pane-session:s8",
            vec!["read".into(), "input".into(), "spawn".into()],
            (Some(vec!["s8".into()]), Some(vec!["p8".into()]), None),
            600,
        )
        .unwrap();
    tokens.items[2].origin = None;

    assert_eq!(tokens.verify(&secret).unwrap_err().0, "auth_failed");
    assert_eq!(tokens.remove_pane_session("s8"), 0);
    assert_eq!(tokens.remove_stale_pane_sessions(&Default::default()), 0);
    assert!(tokens.verify(&ordinary).is_ok());
    assert!(tokens.verify(&attached_with_session_label).is_ok());
    assert_eq!(tokens.items.len(), 3);

    let arbitrary_session = Grant {
        id: "t900".into(),
        label: "session unusual".into(),
        kind: "agent".into(),
        subject: "pane-session:ordinary".into(),
        scopes: vec!["input".into(), "read".into()],
        sessions: Some(vec!["ordinary".into()]),
        panes: None,
        hosts: None,
        expires: now() + 600,
        revoked: false,
        hash: hash("arbitrary"),
        profile: None,
        actions: None,
        single_use: false,
        used: false,
        policy_revision: Some(crate::policy::POLICY_REVISION),
        origin: None,
        person_opened_pane: false,
        protected: false,
        kube_contexts: None,
        families: None,
    };
    assert!(!legacy_pane_shape(&arbitrary_session));

    let rt = crate::runtime::Runtime::new();
    let old_shape = rt
        .call(
            "token.issue",
            json!({"label": "session s9", "kind": "agent", "subject": "pane-session:s9",
                "scopes": ["read", "input"], "sessions": ["s9"], "ttl_secs": 600}),
        )
        .unwrap();
    let old_id = old_shape["token_id"].as_str().unwrap().to_string();
    rt.tokens().items[0].origin = None;
    assert!(!rt.token_active(&old_id));
    let _ = rt.shutdown(std::time::Duration::from_secs(1));
}

#[test]
fn legacy_and_policy_mismatched_rows_are_visible_but_do_not_consume_issuance_slots() {
    let mut tokens = Tokens::default();
    let at = now();
    let mut legacy = Grant {
        id: "t1".into(),
        label: "session s1".into(),
        kind: "agent".into(),
        subject: "pane-session:s1".into(),
        scopes: vec!["input".into(), "read".into()],
        sessions: Some(vec!["s1".into()]),
        panes: None,
        hosts: None,
        expires: at + 10_000,
        revoked: false,
        hash: hash("legacy"),
        profile: None,
        actions: None,
        single_use: false,
        used: false,
        policy_revision: Some(crate::policy::POLICY_REVISION),
        origin: None,
        person_opened_pane: false,
        protected: false,
        kube_contexts: None,
        families: None,
    };
    tokens.items.push(legacy.clone());
    for i in 2..=MAX_TOKENS {
        legacy.id = format!("t{i}");
        legacy.subject = format!("user-{i}");
        legacy.label = format!("user grant {i}");
        legacy.hash = hash(&format!("user-{i}"));
        legacy.policy_revision = Some(crate::policy::POLICY_REVISION + 1);
        legacy.origin = Some(Origin::User);
        tokens.items.push(legacy.clone());
    }
    tokens.next = MAX_TOKENS as u64;
    let before = tokens.items.clone();
    let (issued, _) = tokens
        .issue("fresh", "device", "fresh", vec!["read".into()], None, 600)
        .unwrap();
    assert_eq!(tokens.items.len(), MAX_TOKENS + 1);
    assert!(
        tokens
            .items
            .iter()
            .take(MAX_TOKENS)
            .zip(before)
            .all(|(a, b)| a.id == b.id && a.hash == b.hash)
    );
    assert!(
        tokens
            .items
            .iter()
            .find(|g| g.id == issued)
            .unwrap()
            .authenticatable(at)
    );
    assert_eq!(
        tokens.items[0].unusable_reason(at),
        Some("ambiguous_legacy_pane")
    );
    assert_eq!(tokens.items[1].unusable_reason(at), Some("policy_revision"));
}

#[test]
fn revoke_frees_a_usable_slot_and_failed_issue_restores_the_original_table() {
    let mut tokens = Tokens::default();
    let mut first = String::new();
    for i in 0..MAX_TOKENS {
        let (id, _) = tokens
            .issue(
                &format!("grant {i}"),
                "device",
                &format!("user-{i}"),
                vec!["read".into()],
                None,
                600,
            )
            .unwrap();
        if i == 0 {
            first = id;
        }
    }
    let dir = crate::test_support::unique_dir("token-revoked-history");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tokens.json");
    tokens.file = Some(file.clone());
    tokens.commit().unwrap();
    assert!(tokens.revoke(&first));
    let (replacement, _) = tokens
        .issue(
            "replacement",
            "device",
            "replacement",
            vec!["read".into()],
            None,
            600,
        )
        .unwrap();
    assert_eq!(tokens.items.len(), MAX_TOKENS + 1);
    assert!(tokens.items.iter().any(|g| g.id == first && g.revoked));
    assert!(
        tokens
            .items
            .iter()
            .any(|g| g.id == replacement && g.authenticatable(now()))
    );
    let reloaded = Tokens::load(Some(file.clone()));
    assert!(reloaded.items.iter().any(|g| g.id == first && g.revoked));
    assert!(
        reloaded
            .items
            .iter()
            .any(|g| g.id == replacement && g.authenticatable(now()))
    );
    let _ = crate::test_support::remove_own(&dir);

    let mut failed = Tokens::default();
    let (id, _) = failed
        .issue(
            "existing",
            "device",
            "existing",
            vec!["read".into()],
            None,
            600,
        )
        .unwrap();
    let old_next = failed.next;
    failed.items[0].revoked = true;
    let old_table = serde_json::to_value(&failed.items).unwrap();
    let dir = crate::test_support::unique_dir("token-issue-failure");
    std::fs::create_dir_all(&dir).unwrap();
    failed.file = Some(dir.clone()); // writing over a directory fails atomically
    assert!(
        failed
            .issue("new", "device", "new", vec!["read".into()], None, 600)
            .is_err()
    );
    assert_eq!(failed.next, old_next);
    assert_eq!(failed.items[0].id, id);
    assert_eq!(serde_json::to_value(&failed.items).unwrap(), old_table);
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn inactive_history_is_capped_by_evicting_the_oldest_token_id() {
    let mut tokens = Tokens::default();
    let (_, _) = tokens
        .issue("seed", "device", "seed", vec!["read".into()], None, 600)
        .unwrap();
    let seed = tokens.items[0].clone();
    tokens.items.clear();
    for i in 1..=MAX_INACTIVE_HISTORY + 1 {
        let mut inactive = seed.clone();
        inactive.id = format!("t{i}");
        inactive.subject = format!("inactive-{i}");
        inactive.revoked = true;
        tokens.items.push(inactive);
    }
    let mut ambiguous = seed;
    ambiguous.id = "legacy-pane".into();
    ambiguous.label = "session s1".into();
    ambiguous.kind = "agent".into();
    ambiguous.subject = "pane-session:s1".into();
    ambiguous.scopes = vec!["input".into(), "read".into()];
    ambiguous.sessions = Some(vec!["s1".into()]);
    ambiguous.origin = None;
    tokens.items.push(ambiguous);
    tokens.next = (MAX_INACTIVE_HISTORY + 1) as u64;

    tokens
        .issue("fresh", "device", "fresh", vec!["read".into()], None, 600)
        .unwrap();

    assert_eq!(
        tokens
            .items
            .iter()
            .filter(|g| !g.authenticatable(now())
                && g.unusable_reason(now()) != Some("ambiguous_legacy_pane"))
            .count(),
        MAX_INACTIVE_HISTORY
    );
    assert!(!tokens.items.iter().any(|g| g.id == "t1"));
    assert!(tokens.items.iter().any(|g| g.id == "t2" && g.revoked));
    assert!(tokens.items.iter().any(
        |g| g.id == "legacy-pane" && g.unusable_reason(now()) == Some("ambiguous_legacy_pane")
    ));
}

#[test]
fn schema_two_migrates_full_legacy_rows_and_old_reader_freezes_without_rewriting() {
    let dir = crate::test_support::unique_dir("token-schema-two");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tokens.json");
    let mut rows = Vec::new();
    for i in 1..=MAX_TOKENS {
        rows.push(Grant {
            id: format!("t{i}"),
            label: format!("session s{i}"),
            kind: "agent".into(),
            subject: format!("pane-session:s{i}"),
            scopes: vec!["input".into(), "read".into()],
            sessions: Some(vec![format!("s{i}")]),
            panes: None,
            hosts: None,
            expires: now() + 600,
            revoked: false,
            hash: hash(&format!("legacy-{i}")),
            profile: None,
            actions: None,
            single_use: false,
            used: false,
            policy_revision: Some(crate::policy::POLICY_REVISION),
            origin: None,
            person_opened_pane: false,
            protected: false,
            kube_contexts: None,
            families: None,
        });
    }
    std::fs::write(
        &file,
        serde_json::to_vec(&json!({"store_schema": 1, "data": rows})).unwrap(),
    )
    .unwrap();
    let mut loaded = Tokens::load(Some(file.clone()));
    assert_eq!(loaded.store.migrated_from, Some(1));
    let (id, _) = loaded
        .issue(
            "replacement",
            "device",
            "replacement",
            vec!["read".into()],
            None,
            600,
        )
        .unwrap();
    assert_eq!(loaded.items.len(), MAX_TOKENS + 1);
    assert_eq!(
        loaded
            .items
            .iter()
            .filter(|g| g.unusable_reason(now()) == Some("ambiguous_legacy_pane"))
            .count(),
        MAX_TOKENS
    );
    assert_eq!(loaded.items.last().unwrap().id, id);
    let bytes = std::fs::read(&file).unwrap();
    let (_, old_status) = crate::store_schema::open_as::<Vec<Grant>>(&file, 1, &|_, p| Some(p));
    assert_eq!(old_status.found, Some(STORE_SCHEMA));
    assert!(old_status.frozen.is_some());
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    drop(loaded);
    let restarted = Tokens::load(Some(file.clone()));
    assert_eq!(restarted.items.len(), MAX_TOKENS + 1);
    assert_eq!(
        restarted.items[0].view()["unusable_reason"],
        "ambiguous_legacy_pane"
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn pruned_highest_token_id_survives_reload_and_is_never_reissued() {
    let dir = crate::test_support::unique_dir("token-high-water");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tokens.json");
    let mut tokens = Tokens::load(Some(file.clone()));
    let (first, _) = tokens
        .issue("first", "device", "first", vec!["read".into()], None, 600)
        .unwrap();
    assert_eq!(first, "t1");
    let (second, _) = tokens
        .issue("second", "device", "second", vec!["read".into()], None, 600)
        .unwrap();
    assert_eq!(second, "t2");
    tokens.items[1].expires = 0;
    tokens.items[1].revoked = true;
    tokens.retain_history(now());
    tokens.commit().unwrap();
    let stored: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(stored["data"]["next"], 2);
    assert_eq!(stored["data"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(stored["data"]["items"][0]["id"], first);

    let mut reloaded = Tokens::load(Some(file.clone()));
    assert_eq!(reloaded.next, 2);
    let (third, _) = reloaded
        .issue("third", "device", "third", vec!["read".into()], None, 600)
        .unwrap();
    assert_eq!(third, "t3");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_grant_from_another_policy_revision_or_caller_is_refused() {
    let mut t = Tokens::default();
    let (_, secret) = t
        .issue("p", "agent", "alice", vec!["read".into()], None, 60)
        .unwrap();
    assert_eq!(
        t.items[0].policy_revision,
        Some(crate::policy::POLICY_REVISION)
    );
    assert!(t.verify(&secret).is_ok());
    // A grant that predates the field is accepted; one from another revision is not.
    t.items[0].policy_revision = None;
    assert!(t.verify(&secret).is_ok());
    t.items[0].policy_revision = Some(crate::policy::POLICY_REVISION + 1);
    assert_eq!(t.present(&secret, None).unwrap_err().0, "auth_failed");
    t.items[0].policy_revision = Some(crate::policy::POLICY_REVISION);
    assert_eq!(
        t.present(&secret, Some("mallory")).unwrap_err().0,
        "auth_failed"
    );
    assert!(t.present(&secret, Some("alice")).is_ok());
}

#[test]
fn a_presented_single_use_grant_remains_valid_for_its_bound_connection() {
    let mut tokens = Tokens::default();
    let (id, secret) = tokens
        .issue_with(
            "once",
            "agent",
            "caller",
            vec!["read".into()],
            (None, None, None),
            600,
            Extras {
                single_use: true,
                ..Default::default()
            },
        )
        .unwrap();
    tokens.present(&secret, None).unwrap();
    assert!(tokens.items[0].used);
    assert_eq!(tokens.items[0].id, id);
    assert!(tokens.items[0].authenticatable(now()));
    assert_eq!(tokens.verify(&secret).unwrap_err().0, "auth_failed");
}

/// Secret-in-diagnostics check (docs/rust-standards.md): the secret must not appear in the
/// Debug output of a grant, in any verify error, or in the wire view of a grant.
#[test]
fn secret_never_reaches_debug_or_errors() {
    let mut t = Tokens::default();
    let (id, secret) = t
        .issue("phone", "device", "pixel", vec!["read".into()], None, 60)
        .unwrap();
    let grant = t.verify(&secret).unwrap();
    assert!(!format!("{grant:?}").contains(&secret), "Debug of a grant");
    assert!(
        !grant.view().to_string().contains(&secret),
        "view of a grant"
    );
    let wrong = "syt_not-a-real-secret";
    let (_, message) = t.verify(wrong).unwrap_err();
    assert!(
        !message.contains(wrong),
        "error echoes the presented secret"
    );
    assert!(t.revoke(&id));
    let (code, message) = t.verify(&secret).unwrap_err();
    assert!(
        !format!("{code} {message}").contains(&secret),
        "revoked error"
    );
}

fn poison<T: Send>(m: &std::sync::Mutex<T>) {
    std::thread::scope(|sc| {
        let _ = sc
            .spawn(|| {
                let _g = m.lock().unwrap();
                panic!("interrupted mutation");
            })
            .join();
    });
    assert!(m.is_poisoned());
}

fn poison_ranked<T: Send>(m: &crate::lockrank::Ranked<T>) {
    std::thread::scope(|sc| {
        let _ = sc
            .spawn(|| {
                let _g = m.lock().unwrap();
                panic!("interrupted mutation");
            })
            .join();
    });
    assert!(m.is_poisoned());
}

fn tmp_state() -> std::path::PathBuf {
    let d = crate::test_support::root().join(format!(
        "tokp{}-{}",
        std::process::id(),
        random_hex(4).unwrap()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d.join("layout.json")
}

#[test]
fn a_poisoned_token_table_is_validated_against_its_file() {
    let f = tmp_state();
    let rt = crate::runtime::Runtime::with_state(Some(f.clone()));
    let kept = rt
        .tokens()
        .issue("a", "device", "x", vec!["read".into()], None, 600)
        .unwrap();
    let revoked = rt
        .tokens()
        .issue("b", "device", "x", vec!["read".into()], None, 600)
        .unwrap();
    // A grant that exists only in memory (never stored) and a revocation memory knows about.
    rt.tokens().revoke(&revoked.0);
    let file = rt.st.tokens.locked().file.clone().unwrap();
    let disk_before = std::fs::read(&file).unwrap();
    {
        let mut g = rt.st.tokens.locked();
        let extra = Grant {
            id: "t999".into(),
            hash: hash("memory-only"),
            ..g.items[0].clone()
        };
        g.items.push(extra);
    }
    poison_ranked(&rt.st.tokens);
    let t = rt.tokens();
    eprintln!(
        "F11 | poisoned token lock | expected only disk-confirmed grants, revocation kept | observed ids={:?}",
        t.items
            .iter()
            .map(|g| (&g.id, g.revoked))
            .collect::<Vec<_>>()
    );
    assert!(
        t.items.iter().all(|g| g.id != "t999"),
        "an unconfirmed grant is dropped"
    );
    assert!(
        t.items
            .iter()
            .find(|g| g.id == kept.0)
            .unwrap()
            .active(now())
    );
    assert!(t.items.iter().find(|g| g.id == revoked.0).unwrap().revoked);
    assert!(t.verify(&kept.1).is_ok());
    drop(t);
    assert!(!rt.st.tokens.is_poisoned());
    assert_eq!(
        std::fs::read(&file).unwrap(),
        disk_before,
        "validation does not write"
    );
}

#[test]
fn a_poisoned_token_table_with_unreadable_storage_fails_closed() {
    let f = tmp_state();
    let rt = crate::runtime::Runtime::with_state(Some(f));
    let (_, secret) = rt
        .tokens()
        .issue("a", "device", "x", vec!["read".into()], None, 600)
        .unwrap();
    let file = rt.st.tokens.locked().file.clone().unwrap();
    std::fs::write(&file, b"{ torn").unwrap();
    poison_ranked(&rt.st.tokens);
    let t = rt.tokens();
    assert!(
        t.items.is_empty() && t.verify(&secret).is_err(),
        "nothing authenticates"
    );
    assert!(t.store.frozen.is_some());
    drop(t);
    // The damaged file was set aside whole (not deleted, not overwritten).
    let aside: Vec<_> = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
        .collect();
    assert_eq!(aside.len(), 1);
    assert_eq!(std::fs::read(aside[0].path()).unwrap(), b"{ torn");
    let mut t = rt.tokens();
    assert_eq!(
        t.issue("c", "device", "x", vec!["read".into()], None, 60)
            .unwrap_err()
            .0,
        "store_frozen"
    );
}

#[test]
fn a_runtime_with_no_file_empties_a_poisoned_table_and_poisoned_approvals_are_dropped() {
    let rt = crate::runtime::Runtime::new();
    let (_, secret) = rt
        .tokens()
        .issue("a", "device", "x", vec!["read".into()], None, 600)
        .unwrap();
    poison_ranked(&rt.st.tokens);
    poison(&rt.approvals);
    let repaired = rt.repair_poisoned_locks();
    assert!(
        repaired.contains(&"tokens") && repaired.contains(&"approvals"),
        "{repaired:?}"
    );
    assert!(rt.tokens().verify(&secret).is_err());
}

#[test]
fn real_session_start_revalidates_a_poisoned_token_against_disk() {
    let rt = crate::runtime::Runtime::with_state(Some(tmp_state()));
    let issued = rt
        .call(
            "token.issue",
            json!({"label": "grant", "kind": "agent", "subject": "owner",
                "scopes": ["read", "task", "control"], "ttl_secs": 600}),
        )
        .unwrap();
    let id = issued["token_id"].as_str().unwrap().to_string();
    let pid = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut caller = crate::access::Caller::full();
    caller.scopes = vec!["read".into(), "task".into(), "control".into()];
    caller.token = Some(id);
    *rt.session_start_checkpoint.lock().unwrap() = Some(std::sync::Arc::new({
        let pid = std::sync::Arc::clone(&pid);
        move |rt, point, child_pid| {
            if point != crate::runtime::SessionStartCheckpoint::ProcessStarted {
                return;
            }
            *pid.lock().unwrap() = child_pid;
            let file = rt.st.tokens.locked().file.clone().unwrap();
            let mut disk = Tokens::load(Some(file));
            assert_eq!(disk.remove_subject("owner"), 1);
            poison_ranked(&rt.st.tokens);
        }
    }));
    let cursor = rt.last_seq();
    let error = crate::access::with_caller(Some(caller), || {
        rt.call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "exec sleep 30"]}),
        )
        .unwrap_err()
    });
    assert_eq!(error.code, "denied");
    assert!(rt.tokens().items.is_empty());
    assert!(rt.sessions.locked().is_empty());
    assert!(rt.st.meta.locked().is_empty());
    assert!(
        rt.events_after(cursor, std::time::Duration::ZERO)
            .is_empty()
    );
    let pid = pid.lock().unwrap().expect("session child pid");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while crate::platform::sys::exists(pid) {
        assert!(std::time::Instant::now() < until, "child was not reaped");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let _ = rt.shutdown(std::time::Duration::from_secs(1));
}
