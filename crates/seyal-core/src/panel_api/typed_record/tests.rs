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
    // Says so when the pack that keeps the list is locked off.
    r.call("host.typed_list", json!({})).unwrap();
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
    for gone in ["ProxyCommand", "proxy.secret", "1:h:2", "uptime", "rm x"] {
        assert!(!text.contains(gone), "{gone}: {text}");
    }
    let list = hosts(&r);
    assert_eq!(list[0]["other_options"], true, "{list:?}");
    // ssh takes the first user it is given: the option stands before `me@`.
    assert_eq!(list[0]["user"], "fromoption");
    assert_eq!(list[0]["port"], 2222);
    assert_eq!(list[0]["jump"], "jump.example");
    assert_eq!(list[0]["replay"], false);

    // `-o HostName=` is kept beside the name that was typed.
    r.remember_typed(&front(
        "s2",
        900,
        &["ssh", "-o", "HostName=10.9.9.9", "alias.example"],
    ));
    let list = hosts(&r);
    assert_eq!(list[0]["host"], "alias.example");
    assert_eq!(list[0]["hostname"], "10.9.9.9");
    assert_eq!(list[0]["other_options"], false);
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
    r.remember_typed(&front("s1", 31, &["ssh", "db.example"]));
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
    // Says so when the pack that keeps the list is locked off.
    r.call("host.typed_list", json!({})).unwrap();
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

/// The one entry remembered for `argv`.
fn remembered(name: &str, argv: &[&str]) -> Value {
    let (r, _) = runtime(name);
    r.remember_typed(&front("s1", 31, argv));
    let mut list = hosts(&r);
    assert_eq!(list.len(), 1, "{argv:?}");
    list.remove(0)
}

#[test]
fn user_port_and_hostname_options_are_kept_first_value_first() {
    for (n, argv, user, port, hostname) in [
        (
            1,
            &["ssh", "-oUser=x", "h.example"][..],
            Some("x"),
            None,
            None,
        ),
        (
            2,
            &["ssh", "-o", "User x", "h.example"],
            Some("x"),
            None,
            None,
        ),
        (
            3,
            &["ssh", "-o", "uSeR = x", "-l", "y", "h.example"],
            Some("x"),
            None,
            None,
        ),
        (
            4,
            &["ssh", "-l", "y", "-o", "User=x", "h.example"],
            Some("y"),
            None,
            None,
        ),
        (
            5,
            &["ssh", "-o", "User=x", "me@h.example"],
            Some("x"),
            None,
            None,
        ),
        (
            6,
            &["ssh", "me@h.example", "-o", "User=x"],
            Some("me"),
            None,
            None,
        ),
        (
            7,
            &["ssh", "-oPORT=2200", "-p", "22", "h.example"],
            None,
            Some(2200),
            None,
        ),
        (
            8,
            &["ssh", "-p", "22", "-o", "Port 2200", "h.example"],
            None,
            Some(22),
            None,
        ),
        (
            9,
            &[
                "ssh",
                "-oHostName=10.9.9.9",
                "-o",
                "hostname=10.8.8.8",
                "h.example",
            ],
            None,
            None,
            Some("10.9.9.9"),
        ),
    ] {
        let e = remembered(&format!("kept{n}"), argv);
        assert_eq!(
            (&e["user"], &e["port"], &e["hostname"]),
            (&json!(user), &json!(port), &json!(hostname)),
            "{argv:?}"
        );
        assert_eq!(e["replay"], true, "{argv:?}");
        assert_eq!(e["host"], "h.example");
    }
    let jump = remembered(
        "kept-jump",
        &["ssh", "-o", "ProxyJump=j.example", "h.example"],
    );
    assert_eq!(
        (&jump["jump"], &jump["replay"]),
        (&json!("j.example"), &json!(true))
    );
    let key = remembered(
        "kept-key",
        &["ssh", "-o", "IdentityFile=/k/id", "h.example"],
    );
    assert_eq!(
        (&key["identity_file"], &key["replay"]),
        (&json!("/k/id"), &json!(true))
    );
}

#[test]
fn whichever_user_stands_first_wins() {
    for (n, argv, user) in [
        (1, &["ssh", "-o", "User=x", "me@h.example"][..], "x"),
        (2, &["ssh", "me@h.example", "-o", "User=x"], "me"),
        (3, &["ssh", "-l", "y", "me@h.example"], "y"),
        (4, &["ssh", "me@h.example", "-l", "y"], "me"),
        (5, &["ssh", "-o", "User=x", "-l", "y", "h.example"], "x"),
        (6, &["ssh", "-l", "y", "-o", "User=x", "h.example"], "y"),
    ] {
        assert_eq!(
            remembered(&format!("first{n}"), argv)["user"],
            user,
            "{argv:?}"
        );
    }
}

#[test]
fn only_options_that_change_nothing_leave_an_entry_replayable() {
    for (n, argv) in [
        &["ssh", "-vqtTCaxAXY", "-fgn", "h.example"][..],
        &["ssh", "-L", "1:h:2", "-R", "3:h:4", "-D", "5", "h.example"],
        &["ssh", "h.example", "uptime"],
    ]
    .into_iter()
    .enumerate()
    {
        let e = remembered(&format!("harmless{n}"), argv);
        assert_eq!(
            (&e["replay"], &e["other_options"]),
            (&json!(true), &json!(true)),
            "{argv:?}"
        );
    }
    for (n, argv) in [
        &["ssh", "-o", "ProxyCommand=nc x 22", "h.example"][..],
        &["ssh", "-o", "HostKeyAlias=x", "h.example"],
        &["ssh", "-o", "ServerAliveInterval=30", "h.example"],
        &["ssh", "-o", "bare", "h.example"],
        &["ssh", "-S", "/tmp/s", "h.example"],
        &["ssh", "-b", "10.0.0.1", "h.example"],
        &["ssh", "-B", "en0", "h.example"],
        &["ssh", "-4", "h.example"],
        &["ssh", "-6", "h.example"],
        &["ssh", "-i", "rel", "h.example"],
        &["ssh", "-i", "/a", "-i", "/b", "h.example"],
        &["ssh", "-o", "IdentityFile=/b", "-i", "/a", "h.example"],
        &["ssh", "-F", "rel", "h.example"],
        &["ssh", "-M", "h.example"],
    ]
    .into_iter()
    .enumerate()
    {
        let e = remembered(&format!("harmful{n}"), argv);
        assert_eq!(
            (&e["replay"], &e["other_options"]),
            (&json!(false), &json!(true)),
            "{argv:?}"
        );
    }
}

#[test]
fn an_entry_stored_without_the_detail_is_replayable_only_without_other_options() {
    let (r, d) = runtime("old");
    std::fs::create_dir_all(d.join("ext")).unwrap();
    std::fs::write(
        d.join("ext/typed-hosts.json"),
        json!({"version": 1, "hosts": [
            {"id": "t_0000000000b1", "host": "old.example", "other_options": true, "last_ms": 2},
            {"id": "t_0000000000b2", "host": "plain.example", "last_ms": 1},
        ]})
        .to_string(),
    )
    .unwrap();
    let list = hosts(&r);
    assert_eq!(
        (&list[0]["replay"], &list[1]["replay"]),
        (&json!(false), &json!(true))
    );
}

#[test]
fn a_typed_pane_is_named_an_entry_only_for_its_own_whole_route() {
    let (r, _) = runtime("bind");
    r.remember_typed(&front(
        "s1",
        31,
        &["ssh", "-J", "a.example", "ops@h.example"],
    ));
    let id = hosts(&r)[0]["id"].clone();
    let of = |argv: &[&str]| {
        let v = r.typed_route_fields(&words(argv));
        (v.0, v.1)
    };
    assert_eq!(
        of(&["ssh", "-J", "a.example", "ops@h.example"]),
        (Some(id.as_str().unwrap().to_owned()), true)
    );
    for other in [
        &["ssh", "ops@h.example"][..],
        &["ssh", "-J", "b.example", "ops@h.example"],
        &["ssh", "-J", "a.example", "-i", "/k", "ops@h.example"],
        &["ssh", "-J", "a.example", "-F", "/c", "ops@h.example"],
        &[
            "ssh",
            "-J",
            "a.example",
            "-oHostName=z.example",
            "ops@h.example",
        ],
    ] {
        assert_eq!(of(other), (None, true), "{other:?}");
    }
    assert_eq!(
        of(&[
            "ssh",
            "-J",
            "a.example",
            "-oProxyCommand=x",
            "ops@h.example"
        ]),
        (None, false)
    );
}

#[test]
fn the_row_and_the_remembered_route_read_the_same_account() {
    for line in [
        &["ssh", "-o", "User=x", "me@h.example"][..],
        &["ssh", "me@h.example", "-o", "User=x"],
        &["ssh", "-l", "y", "me@h.example"],
        &["ssh", "-oPort=2200", "-p", "22", "h.example"],
        &["ssh", "-p", "22", "ssh://u@h.example:9", "-l", "z"],
    ] {
        let argv = words(line);
        let row = super::super::typed_ssh::parse(&argv).unwrap();
        let kept = fields(&argv, None).unwrap().route;
        assert_eq!((row.user, row.port), (kept.user, kept.port), "{line:?}");
    }
}

#[test]
fn a_jump_written_as_a_uri_is_kept_like_the_plain_form() {
    for line in [
        &["ssh", "-J", "ssh://ops@b.example:2222", "h.example"][..],
        &["ssh", "-oProxyJump=ssh://ops@b.example:2222", "h.example"],
        &["ssh", "-J", "ops@b.example:2222", "h.example"],
    ] {
        let kept = fields(&words(line), None).unwrap_or_else(|| panic!("{line:?}"));
        assert_eq!(
            kept.route.jump.as_deref(),
            Some("ops@b.example:2222"),
            "{line:?}"
        );
    }
    let secret = ["ssh", "-J", "ssh://ops:pw@b.example", "h.example"];
    assert!(fields(&words(&secret), None).is_none());
}

/// `plain`: the line said nothing but user, host and port, so a client may write it again from
/// those three and reach the same place the same way.
#[test]
fn a_typed_line_is_plain_only_with_nothing_beyond_user_host_and_port() {
    let (r, _) = runtime("plain");
    let plain = |argv: &[&str]| r.typed_route_fields(&words(argv)).2;
    for argv in [
        &["ssh", "h.example"][..],
        &["ssh", "ops@h.example"],
        &["ssh", "-p", "2222", "ops@h.example"],
        &["ssh", "-l", "ops", "h.example"],
        &["ssh", "-oUser=ops", "-oPort=2200", "h.example"],
        &["ssh", "ssh://ops@h.example:2222"],
    ] {
        assert!(plain(argv), "{argv:?}");
    }
    for argv in [
        &["ssh", "-J", "a.example", "h.example"][..],
        &["ssh", "-i", "/k", "h.example"],
        &["ssh", "-F", "/c", "h.example"],
        &["ssh", "-oHostName=z.example", "h.example"],
        &["ssh", "-v", "h.example"],
        &["ssh", "-4", "h.example"],
        &["ssh", "-L", "1:h:2", "h.example"],
        &["ssh", "h.example", "uptime"],
        &["ssh", "-N", "h.example"],
    ] {
        assert!(!plain(argv), "{argv:?}");
    }
}

#[test]
fn names_that_differ_only_in_case_are_two_entries_and_bind_their_own_pane() {
    let (r, _) = runtime("case");
    r.remember_typed(&front("s1", 31, &["ssh", "Web"]));
    let mut second = front("s2", 40, &["ssh", "web"]);
    second.row.pid = SSH + 1;
    second.group = SSH + 1;
    r.remember_typed(&second);
    let list = hosts(&r);
    let mut names: Vec<&str> = list.iter().map(|e| e["host"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Web", "web"], "{list:?}");
    for name in ["Web", "web"] {
        let (id, ..) = r.typed_route_fields(&words(&["ssh", name]));
        let entry = list.iter().find(|e| e["host"] == name).unwrap();
        assert_eq!(id.as_deref(), entry["id"].as_str(), "{name}");
    }
    assert_eq!(r.typed_route_fields(&words(&["ssh", "WEB"])).0, None);
}

#[test]
fn a_saved_alias_in_another_case_does_not_stop_a_name_being_remembered() {
    let (r, _) = runtime("case-saved");
    r.call("host.add", json!({"label": "w", "host": "web"}))
        .unwrap();
    r.remember_typed(&front("s1", 31, &["ssh", "Web"]));
    assert_eq!(hosts(&r)[0]["host"], "Web");
}

#[test]
fn long_names_are_kept_whole() {
    let long = format!("{}.example", "a".repeat(247));
    let e = remembered("long", &["ssh", &long]);
    assert_eq!(e["host"], long.as_str());
}

/// A port typed as 22 is kept and replayed as typed, and the rest of a route is what a client
/// saves it from.
#[test]
fn a_typed_port_of_22_and_the_kept_route_stay_as_typed() {
    let (r, _) = runtime("kept");
    let argv = words(&["ssh", "-p", "22", "web"]);
    let route = fields(&argv, None).expect("a route").route;
    assert_eq!(
        (route.port, route.words()),
        (Some(22), words(&["-p", "22", "--", "web"]))
    );
    assert_eq!(
        fields(&words(&["ssh", "web"]), None).unwrap().route.port,
        None
    );
    let mut to = serde_json::json!({});
    r.typed_route_kept(
        &words(&[
            "ssh", "-J", "bastion", "-i", "/k/id", "-F", "/c/conf", "web",
        ]),
        &mut to,
    );
    assert_eq!(
        to,
        serde_json::json!({"jump": "bastion", "identity_file": "/k/id", "config_file": "/c/conf"})
    );
}

/// A forward, agent forwarding or a remote command is said to be there, and nothing of it.
#[test]
fn what_the_route_does_not_keep_is_said_on_the_row() {
    let (r, _) = runtime("lost");
    for argv in [
        &["ssh", "-L", "1:localhost:2", "web"][..],
        &["ssh", "-A", "web"],
        &["ssh", "web", "uptime"],
    ] {
        let mut to = serde_json::json!({});
        r.typed_route_kept(&words(argv), &mut to);
        assert_eq!(to, serde_json::json!({"other_options": true}), "{argv:?}");
    }
}

#[test]
fn a_root_dot_is_part_of_the_destination_as_written() {
    let (r, d) = runtime("root-dot");
    r.remember_typed(&front(
        "s1",
        31,
        &["ssh", "-o", "HostName=db.example.", "Gate.example."],
    ));
    let list = hosts(&r);
    assert_eq!(
        (&list[0]["host"], &list[0]["hostname"], &list[0]["display"]),
        (
            &json!("Gate.example."),
            &json!("db.example."),
            &json!("Gate.example.")
        ),
        "{list:?}"
    );
    assert_eq!(list[0]["replay"], true);
    assert!(file(&d).unwrap().contains("Gate.example."));
    let of = |line: &[&str]| r.typed_route_fields(&words(line)).0;
    assert_eq!(
        of(&["ssh", "-oHostName=db.example.", "Gate.example."]).as_deref(),
        list[0]["id"].as_str()
    );
    for other in [
        &["ssh", "-oHostName=db.example.", "Gate.example"][..],
        &["ssh", "-oHostName=db.example", "Gate.example."],
    ] {
        assert_eq!(of(other), None, "{other:?}");
    }
    // Reading it again from the file keeps it.
    let again = Runtime::with_state(Some(d.join("layout.json")));
    assert_eq!(hosts(&again)[0]["host"], "Gate.example.");
}

#[test]
fn a_saved_host_hides_only_a_command_that_goes_the_very_same_way() {
    let (r, _) = runtime("same-way");
    r.call(
        "host.add",
        json!({"label": "db", "host": "db.example", "user": "ops", "port": 2200,
            "proxy_jump": "j.example", "identity_file": "/k/id"}),
    )
    .unwrap();
    r.call("host.add", json!({"label": "w", "host": "10.0.0.1"}))
        .unwrap();
    r.rx().hosts.locked().profiles[1].ssh_alias = Some("web".into());
    let same: &[&[&str]] = &[
        &[
            "ssh",
            "-p",
            "2200",
            "-J",
            "j.example",
            "-i",
            "/k/id",
            "ops@db.example",
        ],
        &["ssh", "web"],
    ];
    let mut secs = 31;
    for argv in same {
        secs += 8;
        r.remember_typed(&front("s1", secs, argv));
        assert!(hosts(&r).is_empty(), "{argv:?}");
    }
    let other: &[&[&str]] = &[
        &["ssh", "ops@db.example"],
        &[
            "ssh",
            "-p",
            "2200",
            "-J",
            "k.example",
            "-i",
            "/k/id",
            "ops@db.example",
        ],
        &[
            "ssh",
            "-p",
            "2200",
            "-J",
            "j.example",
            "-i",
            "/k/other",
            "ops@db.example",
        ],
        &[
            "ssh",
            "-p",
            "2200",
            "-J",
            "j.example",
            "-i",
            "/k/id",
            "db.example",
        ],
        &[
            "ssh",
            "-p",
            "2200",
            "-J",
            "j.example",
            "-i",
            "/k/id",
            "-F",
            "/c",
            "ops@db.example",
        ],
        &[
            "ssh",
            "-p",
            "2200",
            "-J",
            "j.example",
            "-i",
            "/k/id",
            "-oProxyCommand=x",
            "ops@db.example",
        ],
        &["ssh", "-p", "22", "web"],
        &["ssh", "-v", "web"],
        &["ssh", "10.0.0.1x"],
    ];
    for (n, argv) in other.iter().enumerate() {
        secs += 8;
        r.remember_typed(&front(&format!("t{n}"), secs, argv));
        assert_eq!(hosts(&r).len(), n + 1, "{argv:?}: {:?}", hosts(&r).len());
    }
}

#[test]
fn a_plain_alias_is_hidden_only_by_an_imported_host_that_adds_nothing_of_its_own() {
    for (n, field) in ["user", "port", "proxy_jump", "identity_file"]
        .iter()
        .enumerate()
    {
        let (r, _) = runtime(&format!("alias-own{n}"));
        let value = match *field {
            "port" => json!(2200),
            "identity_file" => json!("/k/id"),
            _ => json!("j.example"),
        };
        let mut p = json!({"label": "w", "host": "10.0.0.1"});
        p[*field] = value;
        r.call("host.add", p).unwrap();
        r.rx().hosts.locked().profiles[0].ssh_alias = Some("web".into());
        r.remember_typed(&front("s1", 31, &["ssh", "web"]));
        assert_eq!(hosts(&r).len(), 1, "{field}");
    }
}

#[test]
fn uri_user_information_is_read_as_ssh_reads_it() {
    for line in [
        &["ssh", "ssh://me%3Ahunter2@h.example"][..],
        &["ssh", "-J", "ssh://me%3Ahunter2@j.example", "h.example"],
        &[
            "ssh",
            "-oProxyJump=ssh://me%3Ahunter2@j.example",
            "h.example",
        ],
    ] {
        assert!(fields(&words(line), None).is_none(), "{line:?}");
    }
    let line = words(&["ssh", "ssh://o%70s@h.example"]);
    assert_eq!(
        fields(&line, None).unwrap().route.user.as_deref(),
        Some("ops")
    );
    let parse = super::super::typed_ssh::parse;
    assert_eq!(parse(&line).unwrap().user.as_deref(), Some("ops"));
    for user in ["me%3Ahunter2", "%2Dl", "a%E2%80%8Bb", "a%zz", "a%2Fb"] {
        let line = words(&["ssh", &format!("ssh://{user}@h.example")]);
        assert!(parse(&line).is_none(), "{user}");
    }
}
