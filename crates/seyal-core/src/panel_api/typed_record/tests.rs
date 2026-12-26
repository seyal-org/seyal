use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use super::*;
use crate::access::{Caller, with_caller};
use crate::runtime::Runtime;

/// The session's own child, and the group in front of it.
const SHELL: i32 = 100;
const SSH: i32 = 200;

fn runtime(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = crate::test_support::unique_dir(&format!("typed-record-{name}"));
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|w| (*w).to_owned()).collect()
}

/// `ssh` typed at the shell of `session`, in front for `secs`.
fn front(session: &str, secs: u64, argv: &[&str]) -> Front {
    Front {
        session: session.into(),
        row: Row {
            pid: SSH,
            ppid: SHELL,
            pgid: SSH,
            stat: "S+".into(),
            args: argv.join(" "),
            secs,
        },
        child: Some(SHELL as u32),
        group: SSH,
        argv: words(argv),
    }
}

fn file(d: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(d.join("ext/typed-hosts.json")).ok()
}

fn hosts(r: &Arc<Runtime>) -> Vec<Value> {
    let v = r.call("host.typed_list", json!({})).unwrap();
    v["hosts"].as_array().unwrap().clone()
}

#[test]
fn a_typed_ssh_is_remembered_after_thirty_seconds_and_not_before() {
    let (r, d) = runtime("thirty");
    r.remember_typed(&front("s1", 29, &["ssh", "deploy@10.0.4.40"]));
    assert_eq!(file(&d), None);
    r.remember_typed(&front("s1", 30, &["ssh", "deploy@10.0.4.40"]));
    let list = hosts(&r);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["display"], "deploy@10.0.4.40");
    assert_eq!(list[0]["user"], "deploy");
    assert_eq!(list[0]["host"], "10.0.4.40");
    assert_eq!(list[0]["port"], Value::Null);
    assert_eq!(list[0]["other_options"], false);
    let first = list[0]["last_ms"].clone();
    // The same process seen again, its start read a second off, is not a new visit.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    r.remember_typed(&front("s1", 32, &["ssh", "deploy@10.0.4.40"]));
    assert_eq!(hosts(&r)[0]["last_ms"], first);
}

#[test]
fn only_fields_are_kept_never_options_or_the_command() {
    let (r, d) = runtime("fields");
    r.remember_typed(&front(
        "s1",
        31,
        &[
            "ssh",
            "-o",
            "ProxyCommand=nc proxy.secret 22",
            "-o",
            "User=fromoption",
            "-L",
            "1:h:2",
            "-p",
            "2222",
            "-J",
            "jump.example",
            "me@kept.example",
            "uptime; rm x",
        ],
    ));
    let text = file(&d).unwrap();
    for gone in [
        "ProxyCommand",
        "proxy.secret",
        "fromoption",
        "1:h:2",
        "uptime",
        "rm x",
    ] {
        assert!(!text.contains(gone), "{gone}: {text}");
    }
    let list = hosts(&r);
    assert_eq!(list[0]["other_options"], true, "{list:?}");
    assert_eq!(list[0]["user"], "me");
    assert_eq!(list[0]["port"], 2222);
    assert_eq!(list[0]["jump"], "jump.example");

    // `-o HostName=` counts as another option too: opened again, the entry reaches the name.
    r.remember_typed(&front(
        "s2",
        900,
        &["ssh", "-o", "HostName=10.9.9.9", "alias.example"],
    ));
    let list = hosts(&r);
    assert_eq!(list[0]["host"], "alias.example");
    assert_eq!(list[0]["other_options"], true);
    assert!(!file(&d).unwrap().contains("10.9.9.9"));
}

#[test]
fn a_relative_key_or_config_path_is_not_kept() {
    let (r, d) = runtime("relative");
    r.remember_typed(&front(
        "s1",
        31,
        &["ssh", "-i", "keys/id_rel", "-F", "~/conf_rel", "h.example"],
    ));
    let list = hosts(&r);
    assert_eq!(list[0]["identity_file"], Value::Null);
    assert_eq!(list[0]["config_file"], Value::Null);
    assert_eq!(list[0]["other_options"], true);
    let text = file(&d).unwrap();
    assert!(
        !text.contains("id_rel") && !text.contains("conf_rel"),
        "{text}"
    );
}

#[test]
fn an_absolute_one_is() {
    let (r, _) = runtime("absolute");
    r.remember_typed(&front(
        "s1",
        31,
        &["ssh", "-i/keys/deploy_ed25519", "-F", "/etc/x", "h.example"],
    ));
    let list = hosts(&r);
    assert_eq!(list[0]["identity_file"], "/keys/deploy_ed25519");
    assert_eq!(list[0]["key_name"], "deploy_ed25519");
    assert_eq!(list[0]["config_file"], "/etc/x");
    assert_eq!(list[0]["other_options"], false);
}

#[test]
fn a_token_reading_panel_state_records_nothing() {
    let (r, d) = runtime("token");
    let mut token = Caller::full();
    token.scopes = vec!["read".into()];
    token.token = Some("t1".into());
    with_caller(Some(token), || {
        r.remember_typed(&front("s1", 31, &["ssh", "h.example"]));
    });
    assert_eq!(file(&d), None);
}

#[test]
fn an_agents_ssh_and_an_ssh_inside_a_script_are_not_recorded() {
    let (r, d) = runtime("agent");
    let started = r
        .call(
            "agent.start",
            json!({"name": "ops", "kind": "generic", "argv": ["/bin/sh", "-c", "sleep 60"]}),
        )
        .unwrap();
    let session = started["session"].as_str().unwrap().to_owned();
    r.remember_typed(&front(&session, 31, &["ssh", "agent.example"]));
    // A script's ssh: its parent is the script, not the pane's shell.
    let mut script = front("s9", 31, &["ssh", "script.example"]);
    script.row.ppid = 150;
    r.remember_typed(&script);
    // Not the leader of the foreground group.
    let mut piped = front("s9", 31, &["ssh", "piped.example"]);
    piped.group = 199;
    r.remember_typed(&piped);
    assert_eq!(file(&d), None);
}

#[test]
fn a_saved_host_pane_and_a_matching_saved_host_are_not_recorded() {
    let (r, d) = runtime("saved");
    r.call("host.add", json!({"label": "db", "host": "db.example"}))
        .unwrap();
    r.remember_typed(&front("s1", 31, &["ssh", "ops@db.example"]));
    r.st.meta.locked().insert(
        "s2".into(),
        crate::runtime::state::SessMeta {
            host: Some("ops@other.example".into()),
            ..Default::default()
        },
    );
    r.remember_typed(&front("s2", 31, &["ssh", "other.example"]));
    assert_eq!(file(&d), None);
}

#[test]
fn the_setting_off_records_nothing_and_hides_the_list() {
    let (r, d) = runtime("off");
    let set = |on: bool| {
        r.call(
            "settings.set",
            json!({"key": "connections.remember_typed", "value": on}),
        )
        .unwrap();
    };
    r.remember_typed(&front("s1", 31, &["ssh", "old.example"]));
    let before = file(&d).unwrap();
    set(false);
    r.remember_typed(&front("s2", 40, &["ssh", "new.example"]));
    assert_eq!(file(&d).unwrap(), before);
    assert_eq!(
        r.call("host.typed_list", json!({})).unwrap(),
        json!({"enabled": false, "hosts": []})
    );
    set(true);
    let list = hosts(&r);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["host"], "old.example");
}

#[test]
fn a_host_opened_by_address_is_remembered_after_30_seconds() {
    let (r, _) = runtime("asked");
    r.st.meta.locked().insert(
        "s1".into(),
        crate::runtime::state::SessMeta {
            host: Some("ops@asked.example".into()),
            typed_open: true,
            ..Default::default()
        },
    );
    // ssh is the pane's own program here, and `-i ~/…` reached it as written.
    let own = |secs| {
        let mut f = front("s1", secs, &["ssh", "-i", "~/k/id", "ops@asked.example"]);
        f.child = Some(SSH as u32);
        f.row.ppid = 1;
        f
    };
    r.remember_typed(&own(29));
    assert!(hosts(&r).is_empty());
    r.remember_typed(&own(30));
    let list = hosts(&r);
    assert_eq!(list[0]["display"], "ops@asked.example");
    let home = std::env::var("HOME").unwrap();
    assert_eq!(list[0]["identity_file"], format!("{home}/k/id"));
}

#[test]
fn a_pane_started_on_ssh_by_anything_else_is_not() {
    let (r, d) = runtime("argv");
    let mut own = front("s1", 31, &["ssh", "argv.example"]);
    own.child = Some(SSH as u32);
    own.row.ppid = 1;
    r.remember_typed(&own);
    assert_eq!(file(&d), None);
}

#[test]
fn hostile_argv_is_bounded() {
    let (r, d) = runtime("hostile");
    let long = "a".repeat(2048);
    let long_key = format!("/{long}");
    for (n, argv) in [
        &["ssh", long.as_str()][..],
        &["ssh", "-l", long.as_str(), "h.example"],
        &["ssh", "evil\u{1b}[2J.example"],
        &["ssh", "\u{202e}evil@h.example"],
        &["ssh", "-l", "a\u{202e}b", "h.example"],
        &["ssh", "me:secret@h.example"],
        &["ssh", "ssh://me:secret@h.example"],
        &["ssh", "-J", "me:secret@j.example", "h.example"],
        &["ssh", "-p", "0", "h.example"],
        &["ssh", "-p", "99999", "h.example"],
        &["ssh", "-N", "h.example"],
        &["ssh", "--", "-oProxyCommand"],
    ]
    .into_iter()
    .enumerate()
    {
        r.remember_typed(&front(&format!("s{n}"), 31 + 8 * n as u64, argv));
        assert_eq!(file(&d), None, "{argv:?}");
    }
    r.remember_typed(&front("k", 900, &["ssh", "-i", &long_key, "h.example"]));
    let list = hosts(&r);
    assert_eq!(list[0]["identity_file"], Value::Null);
    assert_eq!(list[0]["other_options"], true);
}
