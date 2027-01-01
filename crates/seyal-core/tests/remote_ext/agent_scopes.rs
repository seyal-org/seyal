//! CONN-012 (#457): grants scoped to saved hosts and Kubernetes contexts, by action family.

use super::*;
use seyal_core::access::Caller;

fn grant(hosts: &[&str], kube: &[&str], families: &[&str]) -> Caller {
    let list = |v: &[&str]| (!v.is_empty()).then(|| v.iter().map(|s| s.to_string()).collect());
    let mut c = Caller::full();
    c.token = Some("t1".into());
    c.hosts = list(hosts);
    c.panes = Some(vec!["p1".into()]);
    c.kube_contexts = list(kube);
    c.families = list(families);
    c
}

fn params(method: &str, host: &str) -> Value {
    match method {
        "remote.exec" | "remote.read_file" | "remote.write_file" | "remote.session" => {
            json!({"host": host})
        }
        "remote.open_session" => json!({"host_id": host, "pane": "p1"}),
        "kube.open_pane" | "kube.pods" | "kube.exec_pane" | "kube.logs_pane"
        | "kube.port_forward" => json!({"context": host}),
        _ => json!({"host_id": host}),
    }
}

fn verdict(c: &Caller, method: &str, target: &str) -> String {
    let scope = seyal_core::runtime::spec_of(method).map_or("control", |s| s.scope);
    match c.authorize(method, scope, &params(method, target)) {
        Ok(()) => "allowed".into(),
        Err(e) => e.code,
    }
}

/// Every family against its own actions, other families' actions, a host not named, and a context.
#[test]
fn every_family_is_allowed_only_its_own_actions_on_named_targets() {
    let table: &[(&str, &[&str])] = &[
        (
            "exec",
            &[
                "host.exec",
                "remote.exec",
                "remote.read_file",
                "remote.write_file",
            ],
        ),
        ("open_pane", &["remote.open_session", "remote.session"]),
        ("forward", &["forward.open", "forward.socket", "host.ports"]),
        (
            "copy",
            &["host.copy_to", "host.copy_from", "remote.fetch_open"],
        ),
    ];
    for (family, own) in table {
        let c = grant(&["h1"], &[], &[family]);
        for (other, actions) in table {
            for m in *actions {
                let want = if other == family {
                    "allowed"
                } else {
                    "missing_scope"
                };
                assert_eq!(verdict(&c, m, "h1"), want, "{family} grant, {m}");
            }
        }
        for m in *own {
            assert_eq!(
                verdict(&c, m, "h2"),
                "missing_scope",
                "{family} grant, {m}, unnamed host"
            );
        }
        // Looking at the host is allowed to any family; changing saved data is not.
        assert_eq!(verdict(&c, "host.status", "h1"), "allowed");
        assert_eq!(verdict(&c, "host.edit", "h1"), "missing_scope");
        assert_eq!(verdict(&c, "host.remove", "h1"), "missing_scope");
    }
}

#[test]
fn a_kubernetes_context_needs_a_named_context_and_the_open_pane_family() {
    let c = grant(&[], &["dev"], &["open_pane"]);
    assert_eq!(verdict(&c, "kube.open_pane", "dev"), "allowed");
    assert_eq!(verdict(&c, "kube.open_pane", "prod"), "missing_scope");
    // A host grant never reaches a context, and a context grant never reaches a host.
    assert_eq!(
        verdict(&grant(&["h1"], &[], &[]), "kube.open_pane", "dev"),
        "missing_scope"
    );
    assert_eq!(verdict(&c, "remote.open_session", "h1"), "missing_scope");
    let wrong_family = grant(&[], &["dev"], &["exec"]);
    assert_eq!(
        verdict(&wrong_family, "kube.open_pane", "dev"),
        "missing_scope"
    );
    let e = c
        .authorize("kube.open_pane", "control", &json!({"context": "prod"}))
        .unwrap_err();
    assert!(e.message.contains("kube context prod"), "{}", e.message);
}

/// The pod actions of #454 are context targets in the families `kube.read` and `kube.exec`.
#[test]
fn pod_actions_need_their_context_and_their_kube_family() {
    let read = grant(&[], &["dev"], &["kube.read"]);
    for m in ["kube.pods", "kube.logs_pane"] {
        assert_eq!(verdict(&read, m, "dev"), "allowed", "{m}");
        assert_eq!(
            verdict(&read, m, "prod"),
            "missing_scope",
            "{m} on another context"
        );
    }
    for m in ["kube.exec_pane", "kube.port_forward"] {
        assert_eq!(
            verdict(&read, m, "dev"),
            "missing_scope",
            "{m} needs kube.exec"
        );
    }
    let exec = grant(&[], &["dev"], &["kube.exec"]);
    for m in ["kube.exec_pane", "kube.port_forward"] {
        assert_eq!(verdict(&exec, m, "dev"), "allowed", "{m}");
    }
    assert_eq!(verdict(&exec, "kube.pods", "dev"), "missing_scope");
    // A grant that names only hosts never reaches a context, and no list keeps every family.
    for m in [
        "kube.pods",
        "kube.exec_pane",
        "kube.logs_pane",
        "kube.port_forward",
    ] {
        assert_eq!(
            verdict(&grant(&["h1"], &[], &[]), m, "dev"),
            "missing_scope",
            "{m}"
        );
        assert_eq!(
            verdict(&grant(&[], &["dev"], &[]), m, "dev"),
            "allowed",
            "{m}"
        );
    }
}

#[test]
fn a_grant_without_families_keeps_every_family_on_its_hosts() {
    let c = grant(&["h1"], &[], &[]);
    for m in [
        "host.exec",
        "remote.open_session",
        "forward.open",
        "host.copy_to",
        "host.edit",
    ] {
        assert_eq!(verdict(&c, m, "h1"), "allowed", "{m}");
    }
}

fn issue(r: &Arc<Runtime>, extra: Value) -> Result<Value, String> {
    let mut p = json!({"label": "agent", "kind": "agent", "subject": "bot",
        "scopes": ["read", "control"], "ttl_secs": 600});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    r.call("token.issue", p).map_err(|e| e.code)
}

#[test]
fn issuing_names_contexts_and_families_and_protected_is_a_family() {
    let (r, _d) = rt_in("scope-issue");
    assert_eq!(
        issue(&r, json!({"families": ["exec", "nonsense"]})).unwrap_err(),
        "invalid_params"
    );
    let t = issue(
        &r,
        json!({"hosts": ["h1"], "kube_contexts": ["dev"], "families": ["exec", "protected"]}),
    )
    .unwrap();
    let listed = ok(&r, "token.list", json!({}));
    let g = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["token_id"] == t["token_id"])
        .unwrap();
    assert_eq!(g["kube_contexts"], json!(["dev"]));
    assert_eq!(g["families"], json!(["exec", "protected"]));
    assert_eq!(
        g["protected"], true,
        "the protected family is the CONN-004 permission"
    );
    let plain = issue(&r, json!({"hosts": ["h1"], "families": ["copy"]})).unwrap();
    let g = ok(&r, "token.list", json!({}));
    let g = g
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["token_id"] == plain["token_id"])
        .unwrap()
        .clone();
    assert_eq!(g["protected"], false);
}

#[test]
fn a_grant_opens_saved_host_panes_that_survive_revoke_unless_the_setting_is_on() {
    for close in [false, true] {
        let (r, _d) = rt_in(&format!("scope-revoke-{close}"));
        ok(
            &r,
            "settings.set",
            json!({"key": "connections.revoke_close_panes", "value": close}),
        );
        let host = add(&r, "web", "web.example", json!({}));
        let workspace = ok(&r, "workspace.create", json!({"name":"host grant"}));
        let anchor = ok(
            &r,
            "tab.create",
            json!({"workspace":workspace["workspace"],"cols":160,"rows":40,"argv": ["/bin/sh", "-c", "sleep 60"]}),
        )["pane"]
            .as_str()
            .unwrap()
            .to_owned();
        let req = json!({"scopes": ["read", "control"], "hosts": [host], "panes": [anchor],
            "actions": ["remote.open_session"], "families": ["open_pane"]});
        let preview = issue(&r, req.clone()).unwrap();
        assert_eq!(preview["saved"], false);
        let mut confirmed = req;
        confirmed["confirm"] = json!(true);
        confirmed["digest"] = preview["digest"].clone();
        let t = issue(&r, confirmed).unwrap();
        let id = t["token_id"].as_str().unwrap().to_owned();
        let mut c = Caller::full();
        c.token = Some(id.clone());
        c.hosts = Some(vec![host.clone()]);
        c.panes = Some(vec![anchor.clone()]);
        c.families = Some(vec!["open_pane".into()]);
        let opened = seyal_core::access::with_caller(Some(c.clone()), || {
            r.call(
                "remote.open_session",
                json!({"host_id": host, "pane": anchor, "placement": "split"}),
            )
        })
        .expect("open_pane family opens a pane");
        let session = opened["session"].as_str().unwrap().to_owned();
        let started = std::time::Instant::now();
        let out = ok(&r, "token.revoke", json!({"token_id": id}));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        let alive = r.call("session.read", json!({"session": session})).is_ok();
        assert_eq!(alive, !close, "{out}");
        assert_eq!(
            out["stopped"]["panes_kept"].as_array().unwrap().len(),
            usize::from(!close),
            "{out}"
        );
    }
}

#[test]
fn a_store_from_before_families_loads_with_every_family_and_a_newer_one_is_left_alone() {
    let d = std::env::temp_dir().join(format!("syrx-{}-scope-store", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("tokens.json");
    let row = |extra: Value| {
        let mut g = json!({"id": "t1", "label": "old", "kind": "agent", "subject": "bot",
            "scopes": ["read"], "sessions": null, "expires": 9_999_999_999u64, "revoked": false,
            "hash": "00", "policy_revision": null});
        for (k, v) in extra.as_object().into_iter().flatten() {
            g[k] = v.clone();
        }
        g
    };
    // Schema 2, as the build before this one wrote it.
    std::fs::write(
        &f,
        json!({"store_schema": 2, "data": {"next": 1, "items": [row(json!({"hosts": ["h1"]}))]}})
            .to_string(),
    )
    .unwrap();
    let t = seyal_core::security::token::Tokens::load(Some(f.clone()));
    assert!(t.store.frozen.is_none());
    assert_eq!(t.items.len(), 1);
    assert_eq!(t.items[0].families, None);
    assert_eq!(t.items[0].kube_contexts, None);
    // A file from a newer build is never read or overwritten.
    let newer = json!({"store_schema": seyal_core::security::token::STORE_SCHEMA + 1,
        "data": {"next": 1, "items": [row(json!({"families": ["exec"]}))]}})
    .to_string();
    std::fs::write(&f, &newer).unwrap();
    let mut t = seyal_core::security::token::Tokens::load(Some(f.clone()));
    assert!(t.store.frozen.is_some() && t.items.is_empty());
    let _ = t.issue("x", "agent", "bot", vec!["read".into()], None, 60);
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        newer,
        "the newer file was overwritten"
    );
}

/// The protected leg of the matrix: a family grant reaches a protected host only with `protected`
/// among its families, and `protected` alone allows no action.
#[test]
fn families_and_protected_targets_together() {
    let (r, _d) = rt_in("scope-protected");
    let host = add(
        &r,
        "prod db",
        "prod-db.example",
        json!({"environment": "prod"}),
    );
    let caller = |families: &[&str]| {
        let t = issue(&r, json!({"hosts": [host], "families": families})).unwrap();
        let mut c = Caller::full();
        c.token = t["token_id"].as_str().map(String::from);
        c.hosts = Some(vec![host.clone()]);
        c.families = Some(families.iter().map(|s| s.to_string()).collect());
        c
    };
    let run = |c: &Caller| {
        seyal_core::access::with_caller(Some(c.clone()), || {
            r.call("host.exec", json!({"host_id": host, "command": "true"}))
        })
        .err()
        .map(|e| e.code)
    };
    assert_eq!(run(&caller(&["exec"])).as_deref(), Some("protected_target"));
    assert_eq!(
        run(&caller(&["protected"])).as_deref(),
        Some("missing_scope")
    );
    let both = run(&caller(&["exec", "protected"]));
    assert!(
        !matches!(both.as_deref(), Some("protected_target" | "missing_scope")),
        "{both:?}"
    );
}
