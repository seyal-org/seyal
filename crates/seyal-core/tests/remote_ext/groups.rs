//! `host.rename_group` and `connections.show`: saved hosts only, no ssh run and nothing contacted.
use super::*;

fn group_of(r: &Arc<Runtime>, id: &str) -> Value {
    ok(r, "host.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["host_id"] == id)
        .unwrap()["group"]
        .clone()
}

fn labels(r: &Arc<Runtime>, d: &std::path::Path, tables: &str) {
    let f = d.join("config.toml");
    std::fs::write(&f, format!("version = 1\n{tables}")).unwrap();
    ok(r, "config.reload", json!({"path": f}));
}

#[test]
fn rename_moves_every_host_of_the_group() {
    let (r, d) = rt_in("group-rename");
    let a = add(&r, "a", "a.example", json!({"group": "Web"}));
    let b = add(&r, "b", "b.example", json!({"group": "web"}));
    let c = add(&r, "c", "c.example", json!({"group": "Data"}));
    let out = ok(
        &r,
        "host.rename_group",
        json!({"from": "web", "to": " Front "}),
    );
    assert_eq!(out, json!({"renamed": 2}));
    assert_eq!(group_of(&r, &a), "Front");
    assert_eq!(group_of(&r, &b), "Front");
    assert_eq!(group_of(&r, &c), "Data");
    let again = Runtime::with_state(Some(d.join("layout.json")));
    assert_eq!(group_of(&again, &a), "Front", "saved");
    assert_eq!(
        code(&r, "host.rename_group", json!({"from": "Web", "to": "x"})),
        "not_found"
    );
    assert_eq!(
        ok(
            &r,
            "host.rename_group",
            json!({"from": "Data", "to": "Data"})
        ),
        json!({"renamed": 0})
    );
}

#[test]
fn renaming_a_labelled_group_is_refused() {
    let (r, d) = rt_in("group-labelled");
    labels(&r, &d, "[environments.prod]\ngroups = [\"Live\"]\n");
    let a = add(&r, "a", "a.example", json!({"group": "live"}));
    let e = r
        .call("host.rename_group", json!({"from": "live", "to": "Front"}))
        .unwrap_err();
    assert_eq!(e.code, "protected_target");
    assert_eq!(
        e.message,
        "The prod label covers the group \"live\" in your config file ([environments.prod] groups). Add \"Front\" there first, so the rename does not drop the label"
    );
    assert_eq!(group_of(&r, &a), "live");
    // Another label listing the new name does not keep this one.
    labels(
        &r,
        &d,
        "[environments.dev]\ngroups = [\"Front\"]\n[environments.prod]\ngroups = [\"Live\", \"Front\"]\n",
    );
    assert_eq!(
        code(
            &r,
            "host.rename_group",
            json!({"from": "live", "to": "Front"})
        ),
        "protected_target",
        "the first label that lists the new name would apply"
    );
    assert_eq!(group_of(&r, &a), "live");
}

#[test]
fn renaming_to_a_group_the_same_label_lists_is_allowed() {
    let (r, d) = rt_in("group-same-label");
    labels(
        &r,
        &d,
        "[environments.prod]\ngroups = [\"Live\", \"Front\"]\n",
    );
    let a = add(&r, "a", "a.example", json!({"group": "Live"}));
    let out = ok(
        &r,
        "host.rename_group",
        json!({"from": "Live", "to": "front"}),
    );
    assert_eq!(out, json!({"renamed": 1}));
    assert_eq!(group_of(&r, &a), "front");
}

#[test]
fn rename_validates_the_new_name() {
    let (r, _d) = rt_in("group-names");
    let a = add(&r, "a", "a.example", json!({"group": "Web"}));
    for to in ["", "   ", "a\nb", &"g".repeat(49)] {
        assert_eq!(
            code(&r, "host.rename_group", json!({"from": "Web", "to": to})),
            "invalid_params",
            "{to:?}"
        );
    }
    for bad in [
        json!({"from": "Web"}),
        json!({"from": "Web", "to": "x", "extra": 1}),
    ] {
        assert_eq!(code(&r, "host.rename_group", bad), "invalid_params");
    }
    assert_eq!(group_of(&r, &a), "Web");
    // A host-limited grant cannot rename: the action names no target.
    let mut caller = Caller::full();
    caller.hosts = Some(vec![a.clone()]);
    let p = json!({"from": "Web", "to": "x"});
    assert!(r.gate(&caller, "host.rename_group", &p).is_err());
    assert_eq!(group_of(&r, &a), "Web");
}

#[test]
fn rename_is_refused_while_the_store_is_frozen() {
    let (r, d) = rt_in("group-frozen");
    let a = add(&r, "a", "a.example", json!({"group": "Web"}));
    drop(r);
    // Hosts marked as written by a newer build are left as they are.
    let meta = all_files(&d)
        .into_iter()
        .find(|p| p.ends_with("hosts.meta.json"))
        .expect("the store version marker");
    std::fs::write(&meta, r#"{"version": 9999}"#).unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let e = r
        .call("host.rename_group", json!({"from": "Web", "to": "Front"}))
        .unwrap_err();
    assert_eq!(e.code, "io", "{}", e.message);
    assert!(e.message.contains("newer version"), "{}", e.message);
    assert_eq!(group_of(&r, &a), "Web");
}

fn all_files(dir: &std::path::Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .flat_map(|p| if p.is_dir() { all_files(&p) } else { vec![p] })
        .collect()
}

fn shown(r: &Arc<Runtime>) -> Vec<Value> {
    ok(r, "events.poll", json!({"after": 0}))
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "connections.show")
        .map(|e| e["data"].clone())
        .collect()
}

#[test]
fn connections_show_validates_and_emits_once() {
    let (r, _d) = rt_in("show-emit");
    let a = add(&r, "a", "a.example", json!({}));
    let p = json!({"view": "manage", "host_id": a, "page": "hosts", "tab": "forwards",
        "group": "Web", "new_host": false, "text": "db"});
    assert_eq!(
        ok(&r, "connections.show", p.clone()),
        json!({"shown": true})
    );
    assert_eq!(shown(&r), [p]);
    ok(
        &r,
        "connections.show",
        json!({"view": "quick", "text": "a\u{202e}b\n"}),
    );
    assert_eq!(shown(&r)[1], json!({"view": "quick", "text": "a b"}));
    ok(
        &r,
        "connections.show",
        json!({"view": "manage", "new_host": true, "text": "ssh -o SetEnv=TOKEN=hunter2 me@h"}),
    );
    let text = shown(&r)[2]["text"].to_string();
    assert!(
        !text.contains("hunter2") && text.contains("me@h"),
        "masked: {text}"
    );
    for bad in [
        json!({}),
        json!({"view": "other"}),
        json!({"view": "quick", "tab": "forwards"}),
        json!({"view": "quick", "page": "nope"}),
        json!({"view": "quick", "text": "x".repeat(257)}),
        json!({"view": "quick", "extra": 1}),
    ] {
        assert_eq!(
            code(&r, "connections.show", bad.clone()),
            "invalid_params",
            "{bad}"
        );
    }
    assert_eq!(shown(&r).len(), 3, "a refusal emits nothing");
}

#[test]
fn connections_show_is_denied_to_a_token_and_an_approved_call() {
    let (r, _d) = rt_in("show-denied");
    let limits: [fn(&mut Caller); 5] = [
        |c| c.token = Some("t9".into()),
        |c| c.approved_for = Some("t9".into()),
        |c| c.remote_grant = Some("t9".into()),
        |c| c.actions = Some(vec!["connections.show".into()]),
        |c| c.scopes = vec!["read".into(), "control".into()],
    ];
    for limit in limits {
        let mut caller = Caller::full();
        limit(&mut caller);
        let e = access::with_caller(Some(caller), || {
            r.call("connections.show", json!({"view": "nonsense"}))
        })
        .unwrap_err();
        assert_eq!(e.code, "denied", "{}", e.message);
        assert_eq!(e.message, "only you can open Connections on your screen");
    }
    assert!(shown(&r).is_empty());
}

#[test]
fn connections_show_with_an_unknown_host_is_not_found() {
    let (r, _d) = rt_in("show-unknown");
    assert_eq!(
        code(
            &r,
            "connections.show",
            json!({"view": "manage", "host_id": "h99"})
        ),
        "not_found"
    );
    assert!(shown(&r).is_empty());
}
