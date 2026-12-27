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

/// As `host.edit` does: a name holding a character that cannot be seen is not taken.
#[test]
fn a_group_name_holds_nothing_that_cannot_be_seen() {
    let (r, d) = rt_in("group-hidden");
    let a = add(&r, "a", "a.example", json!({"group": "Web"}));
    for to in ["W\u{200b}eb", "Web\u{202e}", "\u{feff}Ops"] {
        assert_eq!(
            code(&r, "host.rename_group", json!({"from": "Web", "to": to})),
            "invalid_params",
            "{to:?}"
        );
        let config = d.join("config");
        std::fs::write(&config, "Host x\n  HostName x.example\n").unwrap();
        let p = json!({"path": config, "confirm": true, "select": ["x"], "group": to});
        assert_eq!(
            code(&r, "host.import_ssh_config", p),
            "invalid_params",
            "{to:?}"
        );
    }
    assert_eq!(group_of(&r, &a), "Web");
    // The joiners are part of words and emoji.
    let to = "\u{1f469}\u{200d}\u{1f4bb}";
    ok(&r, "host.rename_group", json!({"from": "Web", "to": to}));
    assert_eq!(group_of(&r, &a), to);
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
    let a = add(&r, "a", "a.example", json!({"group": "Web"}));
    let p = json!({"view": "manage", "host_id": a, "page": "hosts", "tab": "forwards",
        "group": "Web", "new_host": false, "text": "db"});
    assert_eq!(
        ok(&r, "connections.show", p.clone()),
        json!({"shown": true})
    );
    assert_eq!(shown(&r), [p]);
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
    assert_eq!(shown(&r).len(), 1, "a refusal emits nothing");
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

#[test]
fn connections_show_passes_clean_text_unchanged() {
    let (r, _d) = rt_in("show-clean");
    let lines = [
        "db",
        "web prod-2 team/eu",
        "web:2222",
        "fe80::1",
        "écurie",
        "ops@10.0.4.21",
        "10.0.4.21:2222",
        "ops@[fe80::1]:2222",
        "ssh ops@web.example",
        "ssh -p 2222 -l ops -J jump@b.example,c.example -i ~/.ssh/id -F /etc/x web.example",
        "ssh -o Port=2222 -oUser=ops -o HostName=10.0.0.9 web",
        "ssh://web.example:2222/",
    ];
    for line in lines {
        ok(
            &r,
            "connections.show",
            json!({"view": "quick", "text": line}),
        );
        assert_eq!(shown(&r).last().unwrap()["text"], line, "{line}");
    }
}

#[test]
fn connections_show_refuses_anything_that_could_carry_a_secret() {
    let (r, _d) = rt_in("show-refused");
    let long = format!("ssh {}", "a".repeat(300));
    let lines = [
        "me:hunter2",
        "web me:hunter2",
        "me:hunter2/x",
        "team/eu:hunter2",
        "web:2222 hunter2",
        "me:hunter2@web.example",
        "ssh me:hunter2@web.example",
        "ssh -J me:hunter2@jump.example web.example",
        "ssh -J a.example -J me:hunter2@jump.example web.example",
        "ssh -oProxyJump=me:hunter2@jump.example web.example",
        "ssh://me:hunter2@web.example",
        // No password, but every event masks a URL's user: refused rather than sent broken.
        "ssh://hunter2@web.example",
        "https://me:hunter2@web.example/x",
        "https://web.example/?token=hunter2",
        "ssh -o SetEnv=TOKEN=hunter2 me@web.example",
        "ssh -oSetEnv=X=hunter2 web.example",
        "ssh -o 'SetEnv X=hunter2' web.example",
        "ssh -o \"SetEnv X hunter2\" web.example",
        "ssh 'me:hunter2'@web.example",
        "ssh -o ProxyCommand=hunter2 web.example",
        "sshpass -p hunter2 ssh me@web.example",
        "x sshpass -phunter2 ssh me@web.example",
        "SSHPASS=hunter2 sshpass -e ssh web.example",
        "ssh web.example echo hunter2",
        "me@web.example hunter2",
        "web ssh hunter2",
        "-p hunter2",
        "ssh -l me:hunter2 web.example",
        "ssh -o User=me:hunter2 web.example",
        "ssh -o HostName=me:hunter2@x web.example",
        "ssh -i me:hunter2@x web.example",
        "ssh TOKEN=hunter2@web.example",
        "ssh -p 22 web.example\necho hunter2",
        "web\nhunter2",
        "web\thunter2",
        "web\0hunter2",
        "web\u{a0}hunter2",
        "web\u{2003}hunter2",
        "me\u{ff1a}hunter2\u{ff20}web",
        "web\u{202e}hunter2",
        "password=hunter2",
        long.as_str(),
    ];
    for line in lines {
        let e = r
            .call("connections.show", json!({"view": "quick", "text": line}))
            .unwrap_err();
        crate::common::not_locked(&format!("{}: {}", e.code, e.message));
        assert_eq!(e.code, "invalid_params", "{line:?}");
        assert!(!e.message.contains("hunter2"), "{line:?}: {}", e.message);
    }
    for (p, code_wanted) in [
        (json!({"view": "manage", "group": "hunter2"}), "not_found"),
        (json!({"view": "manage", "host_id": "hunter2"}), "not_found"),
        (json!({"view": "hunter2"}), "invalid_params"),
        (
            json!({"view": "quick", "page": "hunter2"}),
            "invalid_params",
        ),
        (
            json!({"view": "quick", "host_id": "h1", "tab": "hunter2"}),
            "invalid_params",
        ),
        (json!({"view": "quick", "text": 12345}), "invalid_params"),
    ] {
        let e = r.call("connections.show", p.clone()).unwrap_err();
        assert_eq!(e.code, code_wanted, "{p}");
        for secret in ["hunter2", "12345"] {
            assert!(!e.message.contains(secret), "{p}: {}", e.message);
        }
    }
    assert!(shown(&r).is_empty());
}

#[test]
fn a_group_label_is_not_dodged_by_spelling() {
    let (r, d) = rt_in("group-unicode");
    labels(
        &r,
        &d,
        "[environments.prod]\ngroups = [\"Écurie\", \"Kiosk\"]\n",
    );
    let a = add(&r, "a", "a.example", json!({"group": "écurie"}));
    // U+212A is the Kelvin sign: its lower case is an ordinary `k`.
    let b = add(&r, "b", "b.example", json!({"group": "\u{212a}iosk"}));
    for id in [&a, &b] {
        let h = ok(&r, "host.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["host_id"] == id.as_str())
            .unwrap()
            .clone();
        assert_eq!(h["environment_label"]["name"], "prod", "{h}");
    }
    for (from, to) in [
        ("écurie", "stable"),
        ("ÉCURIE", "stable"),
        ("kiosk", "stable"),
        ("KIOSK", "K\u{130}osk"),
    ] {
        let e = r
            .call("host.rename_group", json!({"from": from, "to": to}))
            .unwrap_err();
        assert_eq!(e.code, "protected_target", "{from} {to}");
    }
    assert_eq!(group_of(&r, &a), "écurie");
    // Another spelling of the same name keeps the label and is allowed.
    ok(
        &r,
        "host.rename_group",
        json!({"from": "écurie", "to": "ÉCURIE"}),
    );
}
