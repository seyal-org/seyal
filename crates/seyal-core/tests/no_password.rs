//! A password written into a destination is refused by every action, before anything starts, and
//! nothing of it is in a reply, an event, a record, a file or an `ssh` argument list.
mod common;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use seyal_core::{
    api_schema,
    runtime::{ACTIONS, Runtime},
};

const SECRET: &str = "hunter2";

const STUB: &str = r#"#!/bin/sh
D="$(dirname "$0")"
printf '%s\n' "$*" >> "$D/log"
case "$*" in
 *deny.example*) echo 'me:hunter2@j.example: Permission denied (publickey).' >&2; exit 255;;
 *-G*) printf 'hostname me:hunter2@g.example\nuser me:hunter2\nport 22\nproxyjump me:hunter2@j.example\n'; exit 0;;
 *BatchMode*) echo ran; exit 0;;
esac
exec sleep 60
"#;

fn stub() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = common::root().join("no-password-ssh");
        std::fs::create_dir_all(&d).unwrap();
        let ssh = d.join("ssh");
        common::write_program(&ssh, STUB);
        common::use_ssh(&ssh);
        d
    })
}

fn runtime(name: &str) -> (Arc<Runtime>, PathBuf) {
    stub();
    let d = common::root().join(name);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn files_below(dir: &Path) -> String {
    let mut out = String::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.push_str(&files_below(&path));
        } else {
            out.push_str(&std::fs::read_to_string(&path).unwrap_or_default());
        }
    }
    out
}

/// What `ssh` was started with, but for the lines of the option values a person's own command
/// runs as written (`an_options_value_is_never_repeated`, in this same binary).
fn argv() -> String {
    let run_as_written = [
        "ProxyCommand",
        "RemoteCommand",
        "SetEnv",
        "HostKeyAlias",
        "LocalCommand",
        "Match user",
        "hunter2.log",
    ];
    std::fs::read_to_string(stub().join("log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| !run_as_written.iter().any(|value| line.contains(value)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Nothing anywhere holds the password.
fn holds_nothing(r: &Arc<Runtime>, d: &Path, what: &str) {
    thread::sleep(Duration::from_millis(200));
    for (place, got) in [
        (
            "events",
            ok(r, "events.poll", json!({"after": 0})).to_string(),
        ),
        (
            "activity",
            ok(r, "activity.remote_list", json!({})).to_string(),
        ),
        (
            "export",
            ok(r, "activity.remote_export", json!({})).to_string(),
        ),
        (
            "panel",
            ok(r, "panel.state", json!({"processes": false})).to_string(),
        ),
        ("hosts", ok(r, "host.list", json!({})).to_string()),
        ("tokens", ok(r, "token.list", json!({})).to_string()),
        ("typed", ok(r, "host.typed_list", json!({})).to_string()),
        ("schedules", ok(r, "schedule.list", json!({})).to_string()),
        ("files", files_below(d)),
        ("argv", argv()),
    ] {
        assert!(!got.contains(SECRET), "{what}: {place}: {got}");
    }
}

const FORMS: &[&str] = &[
    "me:hunter2@h.example",
    "me%3Ahunter2@h.example",
    "me%3ahunter2@h.example",
    "ssh://me:hunter2@h.example",
    "ssh://me%3Ahunter2@h.example:22",
    "u;x=1:hunter2@h.example",
];

/// Parameters that name a machine.
const NAMES: &[&str] = &[
    "host",
    "host_id",
    "host_ids",
    "hosts",
    "hostname",
    "remote_host",
    "owner_host",
    "target_host",
    "proxy_jump",
    "jump",
    "destination",
    "endpoint",
];

/// Every action whose schema takes such a parameter, with every form, alone and inside another
/// call's parameters.
#[test]
fn every_action_that_names_a_machine_refuses_a_password() {
    let (r, d) = runtime("sweep");
    let mut actions = 0;
    let mut wrong = Vec::new();
    for spec in ACTIONS.iter() {
        let inputs = api_schema::parse_inputs(spec.params);
        for input in &inputs {
            let name = input["name"].as_str().unwrap_or_default();
            if !NAMES.contains(&name) {
                continue;
            }
            actions += 1;
            for form in FORMS {
                let value = match name {
                    "hosts" | "host_ids" => json!(["ok.example", form]),
                    _ => json!(form),
                };
                let mut p = json!({});
                p[name] = value;
                let nested = json!({"action": spec.name, "params": p.clone()});
                for (method, p) in [
                    (spec.name, p.clone()),
                    ("approval.request", nested.clone()),
                    ("schedule.add", nested),
                ] {
                    match r.call(method, p) {
                        Err(e) if !e.message.contains(SECRET) => {
                            if e.code != "invalid_params" || !e.message.contains("password") {
                                wrong.push(format!("{method} {name} {}: {}", e.code, e.message));
                            }
                        }
                        got => wrong.push(format!("{method} {name} {form}: {got:?}")),
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(actions > 20, "{actions}");
    // Lists of jump hosts, and a forward rule's target.
    for p in [
        json!({"label": "a", "host": "a.example", "proxy_jump": "b.example,me:hunter2@c.example"}),
        json!({"label": "a", "host": "a.example", "forward_rules": [{"target_host": FORMS[0]}]}),
    ] {
        let e = r.call("host.add", p).unwrap_err();
        assert_eq!(e.code, "invalid_params", "{}", e.message);
    }
    holds_nothing(&r, &d, "sweep");
}

fn refuses_machine_name(r: &Arc<Runtime>, action: &str, params: Value) {
    for (method, p) in [
        (action, params.clone()),
        (
            "approval.request",
            json!({"action": action, "params": params}),
        ),
        ("schedule.add", json!({"action": action, "params": params})),
    ] {
        let Err(err) = r.call(method, p) else {
            panic!("{method} accepted a machine name that held a password");
        };
        assert_eq!(err.code, "invalid_params", "{method}");
        assert!(err.message.contains("password"), "{method}");
        assert!(!err.message.contains(SECRET), "{method}");
    }
}

#[test]
fn selecting_config_aliases_checks_them_as_machine_names() {
    let (r, d) = runtime("config-choice");
    let config = d.join("config");
    std::fs::write(&config, "Host ordinary\n").unwrap();
    refuses_machine_name(
        &r,
        "host.import_ssh_config",
        json!({"path": config, "confirm": true, "select": [FORMS[0]]}),
    );
    holds_nothing(&r, &d, "config choice");
}

#[test]
fn config_reads_list_only_aliases_without_address_passwords() {
    let (r, d) = runtime("config-read");
    let config = common::root().join("config-read-source");
    std::fs::write(&config, format!("Host ordinary\nHost {}\n", FORMS[0])).unwrap();
    for mode in [
        json!({"path": config, "names_only": true}),
        json!({"path": config, "compact": true}),
        json!({"path": config}),
    ] {
        let reply = ok(&r, "host.import_ssh_config", mode);
        assert_eq!(reply["candidates"][0]["alias"], "ordinary");
        assert_eq!(reply["candidates"].as_array().unwrap().len(), 1);
        assert!(!reply.to_string().contains(SECRET));
    }
    holds_nothing(&r, &d, "config read");
}

#[test]
fn clipboard_policy_keys_are_checked_as_machine_names() {
    let (r, d) = runtime("clipboard-policy");
    refuses_machine_name(
        &r,
        "clipboard.policy",
        json!({"set": {"hosts": { (FORMS[0]): {"read": "deny", "write": "deny"} }}}),
    );
    let policy = ok(
        &r,
        "clipboard.policy",
        json!({"set": {
            "hosts": {"ordinary.example": {"read": "deny", "write": "ask"}}
        }}),
    );
    assert_eq!(policy["hosts"]["ordinary.example"]["write"], "ask");
    holds_nothing(&r, &d, "clipboard policy");
}

/// The lines a person types or pastes.
#[test]
fn a_typed_line_with_a_password_anywhere_is_refused() {
    let (r, d) = runtime("lines");
    let pane = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 60"]}),
    )["pane"]
        .clone();
    for line in [
        "ssh me%3Ahunter2@h.example",
        "ssh -l me%3Ahunter2 h.example",
        "ssh -l me:hunter2 h.example",
        "ssh h.example -l me:hunter2",
        "ssh 'me:hunter2'@h.example",
        "ssh 'SSH://me:hunter2@h.example'",
        "ssh -i me:hunter2@x h.example",
        "ssh -F me:hunter2@x h.example",
        "ssh -E me:hunter2@x h.example",
        "ssh -S me:hunter2@x h.example",
        "ssh -b me:hunter2@x h.example",
        "ssh -L me:hunter2@x:1:h:2 h.example",
        "ssh -R me:hunter2@x:1:h:2 h.example",
        "ssh -D me:hunter2@x h.example",
        "ssh -w me:hunter2@x h.example",
        "ssh -W me:hunter2@x:22 h.example",
        "ssh -J me%3Ahunter2@x h.example",
        "ssh -J a.example -J me%3Ahunter2@x h.example",
        "ssh -o 'ProxyJump me:hunter2@x' h.example",
        "ssh -o '=ProxyJump=me:hunter2@x' h.example",
        "ssh -o 'ProxyJump\"me:hunter2@x\"' h.example",
        "ssh -o '\"ProxyJump\" me:hunter2@x' h.example",
        "ssh -o '  ProxyJump = me:hunter2@x' h.example",
        "ssh -o 'HostName=me%3Ahunter2@x' h.example",
        "ssh -o '\"User\" me:hunter2' h.example",
        "ssh -o 'User\"me:hunter2\"' h.example",
        "ssh -o '\"ProxyJump me:hunter2@x' h.example",
        "ssh -o '-ProxyJump=me:hunter2@x' h.example",
    ] {
        for (action, p) in [
            ("host.read_address", json!({"text": line})),
            (
                "remote.open_typed",
                json!({"text": line, "pane": pane, "placement": "split"}),
            ),
            ("connections.show", json!({"view": "quick", "text": line})),
        ] {
            let e = r.call(action, p).expect_err(line);
            common::not_locked(&format!("{}: {}", e.code, e.message));
            assert_eq!(e.code, "invalid_params", "{action} {line}");
            assert!(
                !e.message.contains(SECRET),
                "{action} {line}: {}",
                e.message
            );
        }
    }
    holds_nothing(&r, &d, "lines");
}

/// An option's value is run as written and never repeated: letters and keywords only.
#[test]
fn an_options_value_is_never_repeated() {
    let (r, d) = runtime("values");
    let pane = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 60"]}),
    )["pane"]
        .clone();
    for (line, shown) in [
        (
            "ssh -o 'ProxyCommand=sshpass -p hunter2 nc %h %p' h.example",
            "-o ProxyCommand",
        ),
        (
            "ssh -o 'ProxyCommand=fetch -u me:hunter2 x' h.example",
            "-o ProxyCommand",
        ),
        (
            "ssh -o 'RemoteCommand=mysql -phunter2' h.example",
            "-o RemoteCommand",
        ),
        ("ssh -o 'SetEnv=PW=hunter2' h.example", "-o SetEnv"),
        (
            "ssh -o 'HostKeyAlias=me:hunter2@h' h.example",
            "-o HostKeyAlias",
        ),
        (
            "ssh -o 'LocalCommand=echo hunter2' h.example",
            "-o LocalCommand",
        ),
        ("ssh -o 'Match user me:hunter2@x' h.example", "-o Match"),
        ("ssh -E /tmp/hunter2.log h.example", "-E"),
    ] {
        let read = ok(&r, "host.read_address", json!({"text": line}));
        assert!(!read.to_string().contains(SECRET), "{line}: {read}");
        assert_eq!(read["other"], json!([shown]), "{line}");
        let p = json!({"text": line, "pane": pane, "placement": "split"});
        let opened = ok(&r, "remote.open_typed", p);
        assert!(!opened.to_string().contains(SECRET), "{opened}");
    }
    // What runs is the text as written; nothing else holds it.
    holds_nothing(&r, &d, "values");
}

/// What `ssh` says is masked before it is kept or answered.
#[test]
fn what_ssh_says_is_masked() {
    let (r, d) = runtime("says");
    let host = ok(
        &r,
        "host.add",
        json!({"label": "x", "host": "deny.example"}),
    )["host_id"]
        .clone();
    let e = r
        .call("host.connect", json!({"host_id": host, "force": true}))
        .unwrap_err();
    assert!(!e.message.contains(SECRET), "{}", e.message);
    for (action, p) in [
        ("host.check", json!({"host_id": host, "force": true})),
        ("host.exec", json!({"host_id": host, "command": "true"})),
        (
            "remote.exec",
            json!({"host": "deny.example", "command": "true"}),
        ),
    ] {
        let got = match r.call(action, p) {
            Ok(v) => v.to_string(),
            Err(e) => e.message,
        };
        assert!(!got.contains(SECRET), "{action}: {got}");
    }
    let config = d.join("config");
    std::fs::write(&config, "Host one\n").unwrap();
    for p in [
        json!({"path": config}),
        json!({"path": config, "compact": true}),
    ] {
        let got = ok(&r, "host.import_ssh_config", p);
        assert!(!got.to_string().contains(SECRET), "{got}");
    }
    holds_nothing(&r, &d, "says");
}

/// A grant and a record made before this are masked when listed.
#[test]
fn what_was_stored_before_is_masked_when_listed() {
    let (r, d) = runtime("old");
    let p = json!({"label": "l", "subject": "s", "kind": "agent", "ttl_secs": 600,
        "scopes": ["read", "control"], "hosts": ["keep.example"]});
    ok(&r, "token.issue", p);
    drop(r);
    let stored = find(&d, "tokens.json").expect("the grants' file");
    let text = std::fs::read_to_string(&stored).unwrap();
    std::fs::write(
        &stored,
        text.replace("keep.example", "me:hunter2@keep.example"),
    )
    .unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let listed = ok(&r, "token.list", json!({})).to_string();
    assert!(listed.contains("keep.example"), "{listed}");
    assert!(!listed.contains(SECRET), "{listed}");
}

fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let path = e.path();
        match path.is_dir() {
            true => find(&path, name),
            false => (e.file_name() == name).then_some(path),
        }
    })
}
