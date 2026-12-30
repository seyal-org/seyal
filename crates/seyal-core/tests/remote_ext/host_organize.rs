//! CONN-003: groups, tags, favorites and recents on saved hosts. Organising a host is local
//! data only: nothing here starts ssh or touches the network.
use super::*;

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|h| h["host_id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn group_tags_and_favorite_are_validated_filtered_and_never_drop_a_connection() {
    let (r, _d) = rt_in("organize");
    let web = add(
        &r,
        "web 1",
        "web1.example",
        json!({"group": "Production", "tags": ["web", "eu-west"], "favorite": true}),
    );
    let db = add(
        &r,
        "db",
        "db.example",
        json!({"group": "Staging", "tags": ["DB"]}),
    );
    let lab = add(&r, "lab", "lab.example", json!({}));
    let listed = ok(&r, "host.list", json!({}));
    assert_eq!(listed[0]["group"], "Production");
    assert_eq!(listed[0]["tags"], json!(["web", "eu-west"]));
    assert_eq!(listed[0]["favorite"], true);
    assert_eq!(listed[2]["group"], Value::Null);
    assert_eq!(listed[2]["tags"], json!([]));
    assert_eq!(listed[2]["favorite"], false);
    assert_eq!(listed[2]["last_opened_ms"], Value::Null);

    // Filters: every one given must match; group and tag ignore case.
    let f = |p: Value| ids(&ok(&r, "host.list", p));
    assert_eq!(f(json!({"group": "production"})), [web.as_str()]);
    assert_eq!(f(json!({"tag": "db"})), [db.as_str()]);
    assert_eq!(f(json!({"favorite": true})), [web.as_str()]);
    assert_eq!(f(json!({"favorite": false})), [db.as_str(), lab.as_str()]);
    assert_eq!(f(json!({"text": "EU-"})), [web.as_str()]);
    assert_eq!(f(json!({"text": "stag"})), [db.as_str()]);
    assert_eq!(f(json!({"text": "example"})).len(), 3);
    assert!(f(json!({"group": "Staging", "favorite": true})).is_empty());
    assert_eq!(code(&r, "host.list", json!({"grp": "x"})), "invalid_params");
    assert_eq!(
        code(&r, "host.list", json!({"favorite": "yes"})),
        "invalid_params"
    );

    // Bounds and shapes.
    for bad in [
        json!({"host_id": lab, "tags": ["a b"]}),
        json!({"host_id": lab, "tags": [""]}),
        json!({"host_id": lab, "tags": ["x".repeat(25)]}),
        json!({"host_id": lab, "tags": ["1","2","3","4","5","6","7","8","9"]}),
        json!({"host_id": lab, "tags": "web"}),
        json!({"host_id": lab, "group": "x".repeat(49)}),
        json!({"host_id": lab, "group": "a\u{7}b"}),
        json!({"host_id": lab, "favorite": "yes"}),
        json!({"host_id": lab, "last_opened_ms": 5}),
    ] {
        assert_eq!(
            code(&r, "host.edit", bad.clone()),
            "invalid_params",
            "{bad}"
        );
    }
    // Duplicates (any case) collapse, surrounding space goes, and an empty group clears it.
    let edited = ok(
        &r,
        "host.edit",
        json!({"host_id": lab, "tags": ["Lab", "lab", " x "], "group": "  Home  "}),
    );
    assert_eq!(edited["tags"], json!(["Lab", "x"]));
    assert_eq!(edited["group"], "Home");
    assert_eq!(
        ok(&r, "host.edit", json!({"host_id": lab, "group": ""}))["group"],
        Value::Null
    );
    assert_eq!(
        ok(&r, "host.edit", json!({"host_id": web, "group": null}))["group"],
        Value::Null
    );

    // Organising a connected host leaves its connection alone and runs no ssh.
    ok(&r, "host.connect", json!({"host_id": db}));
    let before = log_lines("db.example").len();
    let edited = ok(
        &r,
        "host.edit",
        json!({"host_id": db, "favorite": true, "group": "Other", "tags": []}),
    );
    assert_eq!(edited["disconnected_for_edit"], false);
    assert_eq!(edited["state"], "connected");
    assert_eq!(
        log_lines("db.example").len(),
        before,
        "no ssh for an organising edit"
    );
}

#[test]
fn favorites_and_recents_persist_across_restart() {
    let (r, d) = rt_in("organize-restart");
    let a = add(
        &r,
        "alpha",
        "alpha.example",
        json!({"favorite": true, "group": "G"}),
    );
    let b = add(&r, "beta", "beta.example", json!({"tags": ["t1"]}));
    let anchor = ok(
        &r,
        "pane.new",
        json!({"argv":["/bin/sh", "-c", "sleep 60"]}),
    )["pane"]
        .as_str()
        .unwrap()
        .to_string();
    let before = ok(&r, "host.list", json!({}));
    assert_eq!(before[1]["last_opened_ms"], Value::Null);
    ok(
        &r,
        "remote.open_session",
        json!({"host_id": b, "pane": anchor, "placement": "split"}),
    );
    let opened = ok(&r, "host.list", json!({}))[1]["last_opened_ms"]
        .as_u64()
        .expect("opening a pane stamps the profile");
    assert!(opened > 1_700_000_000_000);
    // A refused open stamps nothing.
    assert_eq!(
        code(
            &r,
            "remote.open_session",
            json!({"host_id": a, "pane": "missing", "placement": "split"})
        ),
        "not_found"
    );
    assert_eq!(
        ok(&r, "host.list", json!({}))[0]["last_opened_ms"],
        Value::Null
    );
    drop(r);
    let r2 = Runtime::with_state(Some(d.join("layout.json")));
    let l = ok(&r2, "host.list", json!({}));
    assert_eq!(ids(&l), [a, b]);
    assert_eq!(l[0]["favorite"], true);
    assert_eq!(l[0]["group"], "G");
    assert_eq!(l[1]["tags"], json!(["t1"]));
    assert_eq!(l[1]["last_opened_ms"], opened);
}

/// A `hosts.json` written by the build before CONN-003 (saved-host panes, #461) loads whole, and
/// a profile with no organisation saves in the same shape, so that build can still read it.
#[test]
fn hosts_saved_before_organisation_migrate_without_loss() {
    let (_, d) = rt_in("organize-migrate");
    let old = r#"[
  {"id":"h1","label":"build box","host":"build.example","user":"me","port":2222,
   "identity_file":"/tmp/test-key","proxy_jump":"j@jump.example","forward_agent":true,
   "keepalive_secs":15,"managed_control":false},
  {"id":"h4","label":"plain","host":"plain.example","user":null,"port":null,
   "identity_file":null,"proxy_jump":null,"keepalive_secs":null}
]"#;
    let hosts = d.join("ext").join("hosts.json");
    std::fs::create_dir_all(hosts.parent().unwrap()).unwrap();
    std::fs::write(&hosts, old).unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let l = ok(&r, "host.list", json!({}));
    assert_eq!(ids(&l), ["h1", "h4"]);
    assert_eq!(l[0]["port"], 2222);
    assert_eq!(l[0]["proxy_jump"], "j@jump.example");
    assert_eq!(l[0]["forward_agent"], true);
    assert_eq!(l[0]["managed_control"], false);
    assert_eq!(
        l[1]["managed_control"], true,
        "the old default still applies"
    );
    assert_eq!(l[1]["favorite"], false);
    assert_eq!(l[1]["tags"], json!([]));
    // New ids continue after the old ones.
    assert_eq!(add(&r, "next", "next.example", json!({})), "h5");
    // A save of profiles with no organisation writes no new keys...
    ok(
        &r,
        "host.edit",
        json!({"host_id": "h1", "label": "build box 2"}),
    );
    let saved: Value = serde_json::from_slice(&std::fs::read(&hosts).unwrap()).unwrap();
    for key in ["group", "tags", "favorite", "last_opened_ms"] {
        assert!(
            saved[0].get(key).is_none(),
            "{key} written for an unorganised host"
        );
    }
    // ...and organisation is written as plain additive keys an older build ignores.
    ok(
        &r,
        "host.edit",
        json!({"host_id": "h1", "favorite": true, "tags": ["ci"]}),
    );
    let saved: Value = serde_json::from_slice(&std::fs::read(&hosts).unwrap()).unwrap();
    assert_eq!(saved[0]["favorite"], true);
    assert_eq!(saved[0]["tags"], json!(["ci"]));
    assert_eq!(saved[0]["label"], "build box 2");
}

#[test]
fn tag_duplicates_collapse_without_case_beyond_ascii() {
    let (r, _d) = rt_in("organize-unicode");
    let h = add(&r, "u", "u.example", json!({"tags": ["Été", "été", "x"]}));
    assert_eq!(
        ok(&r, "host.list", json!({}))[0]["tags"],
        json!(["Été", "x"])
    );
    assert_eq!(ok(&r, "host.list", json!({"tag": "ÉTÉ"}))[0]["host_id"], h);
}

/// Ssh runs for `host` that would reach it (control requests to the local master do not).
fn contacts(host: &str) -> usize {
    log_lines(host)
        .iter()
        .filter(|l| !l.contains("-O "))
        .count()
}

/// A sign-in or host-key failure stays in force across an edit that cannot fix it, by a person or
/// a grant, so nothing contacts the host again until `force` or a change of how it is reached.
#[test]
fn an_edit_that_cannot_fix_a_sign_in_failure_keeps_it() {
    for (name, host, code_wanted, state) in [
        ("kept-auth", "denied.example", "auth_failed", "auth_failed"),
        ("kept-key", "hostkey.example", "host_key", "failed"),
    ] {
        let (r, _d) = rt_in(name);
        let h = add(&r, name, host, json!({"user": name}));
        let at = format!("{name}@{host}");
        assert_eq!(code(&r, "host.connect", json!({"host_id": h})), code_wanted);
        let mut grant = access::Caller::full();
        grant.scopes = vec!["read".into(), "control".into()];
        grant.token = Some("tok-kept".into());
        let before = contacts(&at);
        for (i, edit) in [
            json!({"keepalive_secs": 16}),
            json!({"forward_agent": true}),
            json!({"managed_control": false}),
            json!({"managed_control": true}),
            json!({"favorite": true}),
            json!({"label": format!("{name}-2")}),
        ]
        .into_iter()
        .enumerate()
        {
            let mut p = edit.clone();
            p["host_id"] = json!(h);
            let v = if i == 0 {
                access::with_caller(Some(grant.clone()), || ok(&r, "host.edit", p.clone()))
            } else {
                ok(&r, "host.edit", p)
            };
            assert_eq!(v["state"], state, "{edit}: {v}");
            assert_eq!(v["disconnected_for_edit"], false, "{edit}: {v}");
            assert_eq!(
                code(&r, "host.exec", json!({"host_id": h, "command": "true"})),
                code_wanted,
                "{edit}"
            );
        }
        assert_eq!(contacts(&at), before, "{name}");
        // A change of how the host is signed in to or reached lifts the block.
        let v = ok(&r, "host.edit", json!({"host_id": h, "user": "other"}));
        assert_eq!(v["state"], "disconnected", "{v}");
    }
}

/// A failed host's lingering control connection is still closed when a connection setting that
/// cannot fix the failure changes, so a later connect does not reuse the old settings.
#[test]
fn a_setting_change_on_a_failed_host_closes_its_control_connection_and_keeps_the_state() {
    let (r, _d) = rt_in("keptmaster");
    let h = add(&r, "km", "dropkm.example", json!({}));
    ok(&r, "host.connect", json!({"host_id": h}));
    let ctl = ctl_path_of("dropkm.example");
    let _ = r.call("host.exec", json!({"host_id": h, "command": "true"}));
    assert_eq!(
        ok(&r, "host.status", json!({"host_id": h}))["state"],
        "failed"
    );
    assert!(ctl.exists());
    let v = ok(
        &r,
        "host.edit",
        json!({"host_id": h, "forward_agent": true}),
    );
    assert_eq!(v["state"], "failed", "{v}");
    assert!(!ctl.exists(), "the old control connection is closed");
}

/// An id mark far out of range in the meta file neither stops hosts being added nor lets the id
/// count start again.
#[test]
fn an_out_of_range_id_mark_still_gives_new_ids() {
    for (name, mark) in [("mark-max", u64::MAX), ("mark-high", u64::MAX - 1)] {
        let (r, d) = rt_in(name);
        let first = add(&r, "a", "a.example", json!({}));
        drop(r);
        assert!(
            d.join("ext").join("hosts.meta.json").exists(),
            "the store's mark"
        );
        std::fs::write(
            d.join("ext").join("hosts.meta.json"),
            format!("{{\"version\":2,\"next_id\":{mark}}}"),
        )
        .unwrap();
        let r = Runtime::with_state(Some(d.join("layout.json")));
        let second = add(&r, "b", "b.example", json!({}));
        let third = add(&r, "c", "c.example", json!({}));
        assert!(first != second && second != third, "{second} {third}");
    }
}

/// An edit reads, checks and writes a saved host in one step, so a grant's edit of an ordinary
/// field never puts back what a person changed at the same time.
#[test]
fn a_grants_edit_does_not_undo_a_persons_concurrent_change() {
    let (r, _d) = rt_in("editrace");
    let h = add(&r, "a", "editrace.example", json!({}));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let grants: Vec<_> = (0..6)
        .map(|_| {
            let (r, h, stop) = (r.clone(), h.clone(), stop.clone());
            thread::spawn(move || {
                let mut grant = access::Caller::full();
                grant.scopes = vec!["read".into(), "control".into()];
                grant.token = Some("tok-race".into());
                let mut favorite = false;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    favorite = !favorite;
                    let p = json!({"host_id": h, "favorite": favorite});
                    access::with_caller(Some(grant.clone()), || ok(&r, "host.edit", p));
                }
            })
        })
        .collect();
    let mut lost = 0;
    for _ in 0..40 {
        for label in [json!("prod"), Value::Null] {
            ok(&r, "host.edit", json!({"host_id": h, "environment": label}));
            thread::sleep(Duration::from_millis(20));
            lost += usize::from(ok(&r, "host.list", json!({}))[0]["environment"] != label);
        }
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    for t in grants {
        t.join().unwrap();
    }
    assert_eq!(lost, 0);
}
