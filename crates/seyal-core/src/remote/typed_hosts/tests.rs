use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;

fn dir(name: &str) -> PathBuf {
    let d = crate::test_support::unique_dir(&format!("typed-hosts-{name}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn route(host: &str) -> Route {
    Route {
        host: host.into(),
        ..Default::default()
    }
}

fn names(t: &TypedHosts) -> Vec<&str> {
    t.entries.iter().map(|e| e.route.host.as_str()).collect()
}

#[test]
fn fifty_entries_at_most_newest_first_and_a_repeat_only_moves_up() {
    let d = dir("fifty");
    let mut t = TypedHosts::load(Some(&d), None);
    for n in 0..51 {
        t.note(route(&format!("h{n}")), false, true, 1000 + n);
    }
    assert_eq!(t.entries.len(), 50);
    assert_eq!(names(&t)[0], "h50");
    assert!(!names(&t).contains(&"h0"), "the oldest is dropped");
    let (id, first) = (t.entries[49].id.clone(), t.entries[49].first_ms);
    assert!(valid_id(&id), "{id}");
    // The same name moves up; in another case it is another ssh alias.
    t.note(route("h1"), true, true, 5000);
    assert_eq!(t.entries.len(), 50);
    assert_eq!(t.entries[0].id, id);
    assert_eq!((t.entries[0].first_ms, t.entries[0].last_ms), (first, 5000));
    assert!(t.entries[0].other_options);
    t.note(route("h1"), false, true, 6000);
    assert!(
        t.entries[0].other_options,
        "what was once dropped stays said"
    );
    // Another user is another entry.
    let mut other = route("h1");
    other.user = Some("me".into());
    t.note(other, false, true, 7000);
    assert_ne!(t.entries[0].id, id);
    let again = TypedHosts::load(Some(&d), None);
    assert_eq!(names(&again), names(&t));
}

#[test]
fn a_later_command_with_more_options_leaves_one_step_open_in_place() {
    let d = dir("keeps-replay");
    let mut t = TypedHosts::load(Some(&d), None);
    t.note(route("h"), false, true, 1);
    t.note(route("h"), true, false, 2);
    assert!(t.entries[0].replayable());
    assert!(t.entries[0].other_options);
    // Never replayable stays so until a command that is.
    t.note(route("g"), true, false, 3);
    t.note(route("g"), true, false, 4);
    assert!(!t.entries[0].replayable());
    t.note(route("g"), false, true, 5);
    assert!(t.entries[0].replayable());
}

#[test]
fn a_kept_path_holds_nothing_that_cannot_be_seen() {
    assert!(super::valid_path("/home/me/.ssh/id"));
    for path in [
        "/k/a\u{200b}b",
        "/k/\u{202e}id",
        "/k/\u{2028}",
        "/k/\u{feff}",
    ] {
        assert!(!super::valid_path(path), "{path:?}");
    }
}

#[test]
fn the_file_is_private() {
    let d = dir("mode");
    TypedHosts::load(Some(&d), None).note(route("h"), false, true, 1);
    let mode = std::fs::metadata(d.join(FILE))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_corrupt_file_is_set_aside_and_a_newer_version_is_left_byte_for_byte() {
    let d = dir("corrupt");
    let path = d.join(FILE);
    std::fs::write(&path, b"{not json").unwrap();
    let t = TypedHosts::load(Some(&d), None);
    assert!(t.entries.is_empty() && t.file.frozen().is_none() && !path.exists());
    let aside: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("typed-hosts.json.corrupt-"))
        .collect();
    assert_eq!(aside.len(), 1);

    let newer = br#"{"version":2,"hosts":{"new":"shape"}}"#;
    std::fs::write(&path, newer).unwrap();
    let mut t = TypedHosts::load(Some(&d), None);
    assert!(t.file.frozen().unwrap().contains("newer version"));
    t.note(route("h"), false, true, 1);
    assert!(t.commit(Vec::new()).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), newer);
}

#[test]
fn a_handed_off_store_is_not_written_until_it_is_thawed() {
    let d = dir("handoff");
    let mut t = TypedHosts::load(Some(&d), Some(crate::runtime::HANDED_OFF));
    t.note(route("h"), false, true, 1);
    assert_eq!(t.commit(Vec::new()).unwrap_err().code, "unavailable");
    assert!(!d.join(FILE).exists());
    t.thaw(crate::runtime::HANDED_OFF);
    t.note(route("h"), false, true, 2);
    assert_eq!(names(&t), ["h"]);
}

#[test]
fn a_hand_edited_entry_that_fails_validation_is_dropped_on_load() {
    let d = dir("edited");
    let entry = |id: &str, extra: Value| {
        let mut e = json!({"id": id, "host": "ok.example", "last_ms": 1});
        for (k, v) in extra.as_object().unwrap() {
            e[k] = v.clone();
        }
        e
    };
    let bad = [
        entry("t_000000000001", json!({"host": "-oProxyCommand=x"})),
        entry("t_000000000002", json!({"host": "-x"})),
        entry("t_000000000003", json!({"identity_file": "keys/rel"})),
        entry("t_000000000004", json!({"jump": "a b"})),
        entry("t_000000000005", json!({"user": "-oX"})),
        entry("t_000000000006", json!({"port": 0})),
        entry("t_000000000007", json!({"config_file": "/a\u{202e}b"})),
        entry("nope", json!({})),
        entry("t_00000000000G", json!({})),
        json!("text"),
    ];
    let mut all = bad.to_vec();
    all.push(entry("t_0000000000aa", json!({"unknown": true})));
    std::fs::write(
        d.join(FILE),
        serde_json::to_vec(&json!({"version": 1, "hosts": all})).unwrap(),
    )
    .unwrap();
    let t = TypedHosts::load(Some(&d), None);
    let ids: Vec<&str> = t.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["t_0000000000aa"]);
}

#[test]
fn the_words_are_the_kept_fields_and_nothing_else() {
    let full = Route {
        user: Some("deploy".into()),
        host: "h".into(),
        port: Some(2200),
        jump: Some("j".into()),
        identity_file: Some("/k".into()),
        config_file: Some("/c".into()),
        hostname: None,
    };
    assert_eq!(
        full.words().join(" "),
        "-p 2200 -l deploy -i /k -F /c -J j -- h"
    );
    assert_eq!(route("h").words(), ["--", "h"]);
}

#[test]
fn remove_one_and_remove_all() {
    let d = dir("remove");
    let r = Runtime::with_state(Some(d.join("layout.json")));
    for host in ["a", "b", "c"] {
        r.rx().typed.locked().note(route(host), false, true, 1);
    }
    let id = r.call("host.typed_list", json!({})).unwrap()["hosts"][0]["id"].clone();
    for params in [
        json!({}),
        json!({"id": id, "all": true}),
        json!({"all": false}),
    ] {
        let e = r.call("host.typed_remove", params.clone()).unwrap_err();
        assert_eq!(e.code, "invalid_params", "{params}");
    }
    assert_eq!(
        r.call("host.typed_remove", json!({"id": id})).unwrap(),
        json!({"removed": 1})
    );
    let e = r.call("host.typed_remove", json!({"id": id})).unwrap_err();
    assert_eq!(e.code, "not_found");
    assert_eq!(
        r.call("host.typed_remove", json!({"all": true})).unwrap(),
        json!({"removed": 2})
    );
    let list = r.call("host.typed_list", json!({})).unwrap();
    assert_eq!(list, json!({"enabled": true, "hosts": []}));
    let kept = TypedHosts::load(Some(&d.join("ext")), None);
    assert!(kept.entries.is_empty());
}

#[test]
fn a_newer_file_is_reported_and_removal_refused() {
    let d = dir("newer-actions");
    std::fs::create_dir_all(d.join("ext")).unwrap();
    let path = d.join("ext").join(FILE);
    let newer = br#"{"version":9,"hosts":[]}"#;
    std::fs::write(&path, newer).unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let list = r.call("host.typed_list", json!({})).unwrap();
    assert!(list["frozen"].as_str().unwrap().contains("newer"), "{list}");
    let e = r
        .call("host.typed_remove", json!({"all": true}))
        .unwrap_err();
    assert_eq!(e.code, "io", "{}", e.message);
    assert_eq!(std::fs::read(&path).unwrap(), newer);
}

#[test]
fn a_file_handed_to_a_successor_is_never_set_aside_or_written() {
    let d = dir("handed");
    let file = d.join(FILE);
    for content in ["{not json", r#"{"version":1,"hosts":7}"#] {
        std::fs::write(&file, content).unwrap();
        let mut t = TypedHosts::load(Some(&d), Some("handed off"));
        t.note(route("h"), false, true, 1);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), content);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "{content}");
    }
    // The pack's other lists: the saved hosts and the recent contexts.
    std::fs::remove_file(&file).unwrap();
    for name in ["hosts.json", "kube-recent.json"] {
        std::fs::write(d.join(name), "{not json").unwrap();
    }
    let _state = crate::remote::hosts::State::new(Some(d.clone()), Some("handed off"));
    for name in ["hosts.json", "kube-recent.json"] {
        assert_eq!(std::fs::read_to_string(d.join(name)).unwrap(), "{not json");
    }
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
}

#[test]
fn a_thaw_reads_again_what_was_read_while_handed_off() {
    let why = "handed off";
    let names = |d: &std::path::Path| {
        let mut names: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let kept_aside = |d: &std::path::Path, name: &str| {
        names(d)
            .iter()
            .any(|n| n.starts_with(name) && n.contains(".corrupt-"))
    };
    // Corrupt files, first read while handed off: set aside at the thaw, never written over.
    let d = dir("thaw-corrupt");
    for name in ["hosts.json", FILE, "kube-recent.json"] {
        std::fs::write(d.join(name), "{not json").unwrap();
    }
    let state = crate::remote::hosts::State::new(Some(d.clone()), Some(why));
    state.thaw(why);
    for name in ["hosts.json", FILE, "kube-recent.json"] {
        assert!(kept_aside(&d, name), "{name}: {:?}", names(&d));
    }
    state.typed.locked().note(route("h"), false, true, 1);
    assert_eq!(TypedHosts::load(Some(&d), None).entries.len(), 1);
    // Good files the successor wrote after they were read: loaded at the thaw.
    let d = dir("thaw-good");
    let state = crate::remote::hosts::State::new(Some(d.clone()), Some(why));
    TypedHosts::load(Some(&d), None).note(route("later"), false, true, 1);
    let profile = serde_json::json!([{"id": "h7", "label": "l", "host": "later.example",
        "user": null, "port": null, "identity_file": null, "proxy_jump": null,
        "forward_agent": false, "keepalive_secs": 15, "managed_control": true, "uid": "u"}]);
    std::fs::write(d.join("hosts.json"), profile.to_string()).unwrap();
    std::fs::write(
        d.join("kube-recent.json"),
        r#"{"version":1,"items":[{"context":"later"}]}"#,
    )
    .unwrap();
    state.thaw("another reason");
    assert!(state.hosts.locked().profiles.is_empty());
    state.thaw(why);
    let hosts = state.hosts.locked();
    assert_eq!(hosts.profiles[0].host, "later.example");
    assert_eq!(hosts.next, 7, "no id is given twice");
    drop(hosts);
    assert_eq!(state.typed.locked().entries[0].route.host, "later");
    assert_eq!(state.kube_recent.locked().1.len(), 1);
    state.edit_hosts().map(drop).unwrap();
}
