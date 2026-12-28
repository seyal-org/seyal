//! `host.read_address` and `remote.open_typed`: a typed ssh line is read back without running
//! anything, and a person alone opens a pane running exactly those words. Against a stand-in
//! `ssh` (`SEYAL_SSH`) that writes its arguments down; no machine is contacted.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Barrier, OnceLock},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    client::Client,
    policy,
    runtime::{ACTIONS, Runtime},
    server,
};

/// Each run writes its arguments, one per line, to its own file.
const STUB: &str = r#"#!/bin/sh
D="$(dirname "$0")"
f=$(mktemp "$D/run.XXXXXX")
printf '%s\n' "$@" > "$f"
mv "$f" "$f.args"
exec sleep 120
"#;

fn stub_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = common::root().join("open-typed-ssh");
        std::fs::create_dir_all(&d).unwrap();
        let ssh = d.join("ssh");
        crate::common::write_program(&ssh, STUB);
        // Every test calls `runtime`, which comes here, before it starts anything.
        common::use_ssh(&ssh);
        d
    })
}

/// The argument lists of the stub runs that mention `needle`.
fn runs(needle: &str) -> Vec<Vec<String>> {
    std::fs::read_dir(stub_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "args"))
        .map(|p| std::fs::read_to_string(p).unwrap())
        .filter(|text| text.contains(needle))
        .map(|text| text.lines().map(String::from).collect())
        .collect()
}

fn run_of(needle: &str) -> Vec<String> {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(run) = runs(needle).pop() {
            return run;
        }
        assert!(Instant::now() < end, "ssh never ran for {needle}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn runtime(name: &str) -> (Arc<Runtime>, PathBuf) {
    stub_dir();
    let d = common::root().join(name);
    std::fs::create_dir_all(&d).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn anchor(r: &Arc<Runtime>) -> (String, String) {
    let v = ok(
        r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
    );
    (
        v["pane"].as_str().unwrap().into(),
        v["session"].as_str().unwrap().into(),
    )
}

fn open(r: &Arc<Runtime>, text: &str, pane: &str) -> Value {
    ok(
        r,
        "remote.open_typed",
        json!({"text": text, "pane": pane, "placement": "split"}),
    )
}

fn row(r: &Arc<Runtime>, pane: &str) -> Value {
    ok(r, "panel.state", json!({"processes": false}))["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == pane)
        .cloned()
        .unwrap()
}

#[test]
fn the_pane_runs_exactly_the_words_typed() {
    let (r, _d) = runtime("exact");
    let (pane, _) = anchor(&r);
    open(
        &r,
        "ssh -p 2222 -o 'ProxyCommand=nc %h %p' -i ~/.ssh/k ops@exact.example uptime -l",
        &pane,
    );
    assert_eq!(
        run_of("exact.example"),
        [
            "-p",
            "2222",
            "-o",
            "ProxyCommand=nc %h %p",
            "-i",
            "~/.ssh/k",
            "ops@exact.example",
            "uptime",
            "-l"
        ]
    );
}

#[test]
fn a_user_on_ipv6_and_a_control_path_with_tokens_run_as_written() {
    let (r, _d) = runtime("ipv6-control-path");
    let (pane, _) = anchor(&r);
    for (host, path) in [
        ("2001:db8::f1", "~/.ssh/cm-%r@%h:%p"),
        ("2001:db8::f3", "~/.ssh/region:lab/cm-%r@%h:%p"),
    ] {
        let target = format!("ops@{host}");
        let line = format!("ssh -S {path} -o 'ProxyCommand=nc %h %p' {target}");
        let read = ok(&r, "host.read_address", json!({"text": line}));
        assert_eq!(read["host"], host);
        assert_eq!(read["user"], "ops");
        open(&r, &line, &pane);
        assert_eq!(
            run_of(&target),
            ["-S", path, "-o", "ProxyCommand=nc %h %p", &target]
        );
    }

    open(&r, "ops@[2001:db8::f2]:2222", &pane);
    assert_eq!(run_of("2001:db8::f2"), ["-p", "2222", "ops@2001:db8::f2"]);
}

#[test]
fn an_address_opens_a_new_tab_and_a_split() {
    let (r, _d) = runtime("placed");
    let (pane, _) = anchor(&r);
    let tab = row(&r, &pane)["tab"].clone();
    let new_tab = ok(
        &r,
        "remote.open_typed",
        json!({"text": "deploy@tab.example", "pane": pane, "placement": "new_tab"}),
    );
    let split = ok(
        &r,
        "remote.open_typed",
        json!({"text": "split.example", "pane": pane, "placement": "split", "dir": "right"}),
    );
    for (reply, display, placement) in [
        (&new_tab, "deploy@tab.example", "new_tab"),
        (&split, "split.example", "split"),
    ] {
        let mut keys: Vec<&str> = reply
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["display", "pane", "placement", "session", "tab"]);
        assert_eq!(reply["display"], display);
        assert_eq!(reply["placement"], placement);
        assert_eq!(row(&r, reply["pane"].as_str().unwrap())["host"], display);
    }
    assert_ne!(new_tab["tab"], tab);
    assert_eq!(split["tab"], tab);
    assert_eq!(run_of("deploy@tab.example"), ["deploy@tab.example"]);
    assert_eq!(run_of("split.example"), ["split.example"]);
    assert_eq!(ok(&r, "host.list", json!({})), json!([]), "nothing saved");
    let events = ok(&r, "events.poll", json!({"after": 0}));
    let opened: Vec<&Value> = events
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "remote.session_opened")
        .collect();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[0]["data"]["host_id"], Value::Null);
    assert_eq!(opened[0]["data"]["display"], "deploy@tab.example");

    // Exactly one of `text` and `typed_id`.
    let e = r
        .call(
            "remote.open_typed",
            json!({"text": "a.example", "pane": pane, "placement": "split", "typed_id": "t_1"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    let e = r
        .call(
            "remote.open_typed",
            json!({"text": "a.example", "pane": "p999", "placement": "split"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "not_found");
}

fn connect(sock: &Path, token: &str) -> Client {
    let mut c = Client::connect(sock).unwrap();
    c.call("core.auth", json!({"token": token})).unwrap();
    c
}

fn issue(r: &Arc<Runtime>, mut p: Value) -> String {
    p["kind"] = json!("agent");
    p["ttl_secs"] = json!(600);
    if p.get("profile").is_some() {
        let preview = ok(r, "token.issue", p.clone());
        p["confirm"] = json!(true);
        p["digest"] = preview["digest"].clone();
    }
    ok(r, "token.issue", p)["token"].as_str().unwrap().into()
}

#[test]
fn a_token_is_denied_before_parsing() {
    let (r, d) = runtime("denied");
    let sock = d.join("s.sock");
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (r2, s2) = (r.clone(), sock.clone());
    thread::spawn(move || server::serve(r2, &s2).unwrap());
    common::wait_ready(&sock);
    let (pane, _) = anchor(&r);
    let host = ok(
        &r,
        "host.add",
        json!({"label": "h", "host": "denied.example"}),
    )["host_id"]
        .clone();
    // A pane's own token, as the program in it sees it.
    let printer = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 120"]}),
    );
    let end = Instant::now() + Duration::from_secs(20);
    let pane_token = loop {
        let read = ok(&r, "session.read", json!({"session": printer["session"]}));
        let token = read["text"]
            .as_str()
            .unwrap()
            .split("TOK=")
            .nth(1)
            .and_then(|x| x.split_whitespace().next())
            .filter(|x| x.starts_with("syt_"))
            .map(String::from);
        if let Some(t) = token {
            break t;
        }
        assert!(Instant::now() < end, "no pane token printed");
        thread::sleep(Duration::from_millis(20));
    };
    let all = json!(["read", "input", "task", "control", "spawn"]);
    let tokens = [
        (
            "full",
            issue(&r, json!({"label": "f", "subject": "f", "scopes": all})),
        ),
        (
            "mcp",
            issue(&r, json!({"label": "m", "subject": "m", "profile": "mcp"})),
        ),
        ("pane", pane_token),
        (
            "hosts",
            issue(
                &r,
                json!({"label": "h", "subject": "h", "scopes": all, "hosts": [host], "panes": [pane]}),
            ),
        ),
    ];
    for (who, token) in &tokens {
        let mut c = connect(&sock, token);
        for text in ["denied.example", "ssh a; b", "me:hunter2@h"] {
            let e = c
                .call(
                    "remote.open_typed",
                    json!({"text": text, "pane": pane, "placement": "split"}),
                )
                .unwrap_err()
                .to_string();
            assert!(e.contains("denied"), "{who} {text}: {e}");
            assert!(!e.contains("hunter2"), "{e}");
        }
    }
    // Every limited caller, and a person's approval or another machine's grant.
    let limits: [fn(&mut Caller); 6] = [
        |c| c.token = Some("t9".into()),
        |c| c.approved_for = Some("t9".into()),
        |c| c.remote_grant = Some("t9".into()),
        |c| c.panes = Some(vec!["p1".into()]),
        |c| c.actions = Some(vec!["remote.open_typed".into()]),
        |c| c.scopes = vec!["read".into(), "control".into()],
    ];
    for limit in limits {
        let mut caller = Caller::full();
        limit(&mut caller);
        let e = access::with_caller(Some(caller), || {
            r.call(
                "remote.open_typed",
                json!({"text": "ssh $(", "pane": pane, "placement": "nowhere"}),
            )
        })
        .unwrap_err();
        assert!(
            matches!(e.code.as_str(), "denied"),
            "{} {}",
            e.code,
            e.message
        );
    }
    assert!(runs("denied.example").is_empty(), "nothing started");
}

#[test]
fn an_approved_call_is_denied() {
    let (r, _d) = runtime("approval");
    let (pane, _) = anchor(&r);
    let spec = ACTIONS
        .iter()
        .find(|a| a.name == "remote.open_typed")
        .unwrap();
    let p = policy::of(spec).unwrap();
    assert!(!p.approvable && !p.schedulable);
    let e = r
        .call(
            "approval.request",
            json!({"action": "remote.open_typed",
                "params": {"text": "approved.example", "pane": pane, "placement": "split"}}),
        )
        .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    assert!(runs("approved.example").is_empty());
}

#[test]
fn no_profile_lists_it() {
    let (r, _d) = runtime("profiles");
    let (pane, _) = anchor(&r);
    for profile in ["mcp", "agent_hook", "plugin"] {
        // Targets are named so that every profile resolves to its widest set.
        let preview = ok(
            &r,
            "token.issue",
            json!({"label": profile, "subject": profile, "kind": "agent", "ttl_secs": 60,
                "profile": profile, "panes": [pane]}),
        );
        let actions = preview["actions"].as_array().unwrap();
        assert!(!actions.is_empty(), "{profile}");
        assert!(
            !actions.iter().any(|a| a == "remote.open_typed"),
            "{profile}"
        );
    }
}

#[test]
fn it_is_recorded_redacted() {
    let (r, _d) = runtime("record");
    let (pane, _) = anchor(&r);
    for line in [
        "ssh -o SetEnv=X=hunter2 h-env.example",
        "ssh h-cmd.example mysql -phunter2",
        "ssh -p 2222 -J j.example -i /keys/hunter2-dir/ci -F /tmp/hunter2-dir/work.conf -v me@h-all.example mysql -phunter2",
    ] {
        open(&r, line, &pane);
    }
    for (text, limited) in [
        ("me:hunter2@record.example", false),
        ("ssh -W h:22 hunter2.example", false),
        // A line that reads well, from a caller who may not run it.
        ("ssh hunter2.example mysql -phunter2", true),
    ] {
        let mut caller = Caller::full();
        if limited {
            caller.approved_for = Some("t9".into());
        }
        access::with_caller(Some(caller), || {
            r.call(
                "remote.open_typed",
                json!({"text": text, "pane": pane, "placement": "split"}),
            )
        })
        .unwrap_err();
    }
    let list = ok(&r, "activity.remote_list", json!({}));
    let all = list.to_string();
    for gone in ["hunter2", "SetEnv", "mysql"] {
        assert!(!all.contains(gone), "{gone}: {all}");
    }
    let entries = list["entries"].as_array().unwrap();
    let commands: Vec<&str> = entries
        .iter()
        .filter(|x| x["outcome"]["ok"] == true)
        .map(|x| x["command"].as_str().unwrap())
        .collect();
    assert_eq!(
        commands,
        [
            "ssh -p 2222 -J j.example -i ci -F work.conf me@h-all.example (other options, a remote command)",
            "ssh h-cmd.example (a remote command)",
            "ssh h-env.example (other options)",
        ]
    );
    let first = entries
        .iter()
        .find(|x| x["host"] == "h-env.example")
        .unwrap();
    assert_eq!(first["action"], "remote.open_typed");
    assert_eq!(first["caller"]["kind"], "person");
    for refused in entries.iter().filter(|x| x["outcome"]["ok"] != true) {
        assert_eq!(refused["command"], "interactive ssh session", "{refused}");
    }
}

#[test]
fn a_protected_saved_host_marks_the_pane_and_no_origin_is_set() {
    let (r, _d) = runtime("protected");
    let (pane, _) = anchor(&r);
    ok(
        &r,
        "host.add",
        json!({"label": "db", "host": "db.example", "user": "ops", "environment": "prod"}),
    );
    // Another user and port are still that machine.
    let opened = open(&r, "ssh -p 2200 other@db.example", &pane);
    let row = row(&r, opened["pane"].as_str().unwrap());
    assert_eq!(row["environment"]["name"], "prod", "{row}");
    assert!(row["saved_host"].is_null(), "{row}");
}

#[test]
fn read_address_starts_no_process() {
    let (r, _d) = runtime("read");
    let id = ok(
        &r,
        "host.add",
        json!({"label": "web", "host": "noproc.example", "user": "ops"}),
    )["host_id"]
        .clone();
    let mut last = Value::Null;
    for _ in 0..50 {
        last = ok(
            &r,
            "host.read_address",
            json!({"text": "ssh -i ~/.ssh/ci -p 22 ops@noproc.example"}),
        );
    }
    assert_eq!(last["kind"], "command");
    assert_eq!(last["display"], "ops@noproc.example");
    assert_eq!(last["port"], 22);
    assert_eq!(last["key_name"], "ci");
    assert_eq!(last["identity_file"], "~/.ssh/ci");
    let home = std::env::var("HOME").unwrap();
    assert_eq!(last["identity_path"], format!("{home}/.ssh/ci"));
    assert_eq!(last["saved_host_id"], id);
    assert_eq!(last["suggested_name"], "noproc");
    assert_eq!(last["other_count"], 0);
    assert_eq!(last["remote_command"], false);
    let other = ok(&r, "host.read_address", json!({"text": "web.example.com"}));
    assert_eq!(other["kind"], "address");
    assert_eq!(other["suggested_name"], "web-2");
    assert_eq!(other["saved_host_id"], Value::Null);
    thread::sleep(Duration::from_millis(200));
    assert!(runs("noproc.example").is_empty(), "ssh ran");
}

#[test]
fn text_with_characters_that_cannot_be_seen_is_refused() {
    let (r, _d) = runtime("hidden");
    let (pane, _) = anchor(&r);
    let host = ok(
        &r,
        "host.add",
        json!({"label": "h", "host": "hidden.example"}),
    )["host_id"]
        .clone();
    for c in [
        '\u{7}', '\t', '\u{85}', '\u{ad}', '\u{61c}', '\u{180e}', '\u{200b}', '\u{202e}',
        '\u{2028}', '\u{2029}', '\u{2060}', '\u{2066}', '\u{feff}',
    ] {
        let inside = format!("secretword{c}.example");
        let at_end = format!("secretword.example{c}");
        for text in [&inside, &at_end] {
            // A tab at either end is only space around the text.
            if c == '\t' && text == &at_end {
                continue;
            }
            for (action, params) in [
                ("host.read_address", json!({"text": text})),
                (
                    "remote.open_typed",
                    json!({"text": text, "pane": pane, "placement": "split"}),
                ),
                ("host.add", json!({"label": "x", "host": text})),
                ("host.add", json!({"label": text, "host": "x.example"})),
                (
                    "host.add",
                    json!({"label": "x", "host": "x.example", "group": text}),
                ),
                (
                    "host.add",
                    json!({"label": "x", "host": "x.example", "tags": [text]}),
                ),
                ("host.edit", json!({"host_id": host, "label": text})),
                ("host.edit", json!({"host_id": host, "user": text})),
            ] {
                let e = r.call(action, params).unwrap_err();
                assert_eq!(e.code, "invalid_params", "{action} {c:?}: {}", e.message);
                assert!(!e.message.contains("secretword"), "{}", e.message);
            }
        }
    }
    let hosts = ok(&r, "host.list", json!({}));
    assert_eq!(hosts.as_array().unwrap().len(), 1, "{hosts}");
    assert!(runs("secretword").is_empty());
    // Space and line ends around a pasted address are only space.
    ok(
        &r,
        "host.read_address",
        json!({"text": " web.example \r\n"}),
    );
}

#[test]
fn joiners_inside_a_name_are_kept_and_nowhere_else() {
    let (r, _d) = runtime("joiners");
    let names = [
        "\u{1f469}\u{200d}\u{1f4bb} dev",
        "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}",
        "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}",
        "\u{dc1}\u{dca}\u{200d}\u{dbb}\u{dd3}",
    ];
    for (n, name) in names.iter().enumerate() {
        let v = ok(
            &r,
            "host.add",
            json!({"label": name, "host": format!("j{n}.example"), "group": name}),
        );
        assert_eq!(v["label"], *name);
        assert_eq!(v["group"], *name);
        ok(
            &r,
            "host.edit",
            json!({"host_id": v["host_id"], "label": format!("{name} 2")}),
        );
    }
    for bad in [
        "a\u{200d}",
        "\u{200c}a",
        "a \u{200d}b",
        "a\u{200d} b",
        "a\u{200d}\u{200d}b",
        "a\u{200b}b",
        "a\u{202e}b",
    ] {
        for field in ["label", "group"] {
            let mut p = json!({"label": "x", "host": "x.example"});
            p[field] = json!(bad);
            let e = r.call("host.add", p).unwrap_err();
            assert_eq!(e.code, "invalid_params", "{field} {bad:?}");
        }
    }
    for field in ["host", "user"] {
        let mut p = json!({"label": "x", "host": "x.example"});
        p[field] = json!("a\u{200d}b");
        assert!(r.call("host.add", p).is_err(), "{field}");
    }
}

/// Every file below `dir`, joined.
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

/// `ssh://` user information is read as ssh reads it, so a password written encoded is a
/// password: refused, and kept nowhere.
#[test]
fn an_encoded_password_is_refused_and_kept_nowhere() {
    let (r, d) = runtime("encoded");
    let (pane, _) = anchor(&r);
    let secret = "hunter2";
    for line in [
        "ssh ssh://me%3Ahunter2@h.example",
        "ssh ssh://me%3ahunter2@h.example:22",
        "ssh://me%3Ahunter2@h.example",
        "ssh -J ssh://me%3Ahunter2@j.example h.example",
        "ssh -J a.example,ssh://me%3Ahunter2@j.example h.example",
        "ssh -o ProxyJump=ssh://me%3Ahunter2@j.example h.example",
        "ssh -o HostName=ssh://me%3Ahunter2@j.example h.example",
    ] {
        for (action, p) in [
            ("host.read_address", json!({"text": line})),
            (
                "remote.open_typed",
                json!({"text": line, "pane": pane, "placement": "split"}),
            ),
        ] {
            let e = r.call(action, p).expect_err(line);
            common::not_locked(&format!("{}: {}", e.code, e.message));
            assert_eq!(e.code, "invalid_params", "{action} {line}");
            assert!(
                e.message.contains("password"),
                "{action} {line}: {}",
                e.message
            );
            assert!(
                !e.message.contains(secret),
                "{action} {line}: {}",
                e.message
            );
        }
        let shown = r.call("connections.show", json!({"view": "quick", "text": line}));
        assert!(shown.is_err(), "{line}");
    }
    // What a failed call of another action was given is recorded masked.
    for p in [
        json!({"host": "ssh://me%3Ahunter2@h.example", "command": "id"}),
        json!({"host": "me%3Ahunter2@h.example", "command": "id"}),
    ] {
        assert!(r.call("remote.exec", p).is_err());
    }
    let listed = ok(&r, "activity.remote_list", json!({})).to_string();
    let exported = ok(&r, "activity.remote_export", json!({})).to_string();
    let events = ok(&r, "events.poll", json!({"after": 0})).to_string();
    for (what, text) in [
        ("list", listed),
        ("export", exported),
        ("events", events),
        ("files", files_below(&d)),
    ] {
        assert!(!text.contains(secret), "{what}: {text}");
    }
    // A record written before this is masked when it is read.
    let old = r#"{"seq":9000,"time_ms":99999999999999,"action":"remote.exec","caller":{"kind":"person"},"host":"me%3Ahunter2@old.example","command":"ssh ssh://me%3Ahunter2@old.example","outcome":"ok"}"#;
    let file = d.join("more").join("remote-activity.jsonl");
    let file = if file.exists() {
        file
    } else {
        d.join("ext/remote-activity.jsonl")
    };
    let mut text = std::fs::read_to_string(&file).expect("a record file");
    text.push_str(old);
    text.push('\n');
    std::fs::write(&file, text).unwrap();
    for action in ["activity.remote_list", "activity.remote_export"] {
        let got = ok(&r, action, json!({})).to_string();
        assert!(got.contains("old.example"), "{action}: {got}");
        assert!(!got.contains(secret), "{action}: {got}");
    }
}

/// An encoded name that is no password is read as the name ssh would use, and runs as written.
#[test]
fn an_encoded_user_name_is_read_and_runs_as_written() {
    let (r, _d) = runtime("encoded-name");
    let read = ok(
        &r,
        "host.read_address",
        json!({"text": "ssh://o%70s@named.example"}),
    );
    assert_eq!(read["user"], "ops", "{read}");
    let (pane, _) = anchor(&r);
    open(&r, "ssh ssh://o%70s@named.example", &pane);
    assert_eq!(run_of("named.example"), ["ssh://o%70s@named.example"]);
    for line in [
        "ssh ssh://%2Dl@h.example",
        "ssh ssh://a%20b@h.example",
        "ssh ssh://a%2Fb@h.example",
        "ssh ssh://a%00b@h.example",
        "ssh ssh://a%zz@h.example",
        "ssh ssh://a%E2%80%8Bb@h.example",
    ] {
        let e = r
            .call("host.read_address", json!({"text": line}))
            .expect_err(line);
        assert_eq!(e.code, "invalid_params", "{line}");
    }
}

fn open_reusing(r: &Arc<Runtime>, p: Value, pane: &str) -> Value {
    let mut p = p;
    for (key, value) in [("pane", json!(pane)), ("placement", json!("split"))] {
        p[key] = value;
    }
    p["reuse"] = json!(true);
    ok(r, "remote.open_typed", p)
}

#[test]
fn reuse_finds_the_pane_that_runs_ssh_exactly_this_way() {
    let (r, _d) = runtime("reuse");
    let (pane, _) = anchor(&r);
    let line = "ssh -p 2222 -J me@j.example -i ~/.ssh/k ops@reuse.example";
    let first = open_reusing(&r, json!({"text": line}), &pane);
    let there = first["pane"].clone();
    assert!(there.is_string(), "{first}");
    // Written another way, the same run.
    for same in [
        line,
        "ssh ops@reuse.example -p 2222 -J me@j.example -i ~/.ssh/k",
        "ssh -l ops -oPort=2222 -oProxyJump=me@j.example -i ~/.ssh/k reuse.example",
    ] {
        let got = open_reusing(&r, json!({"text": same}), &pane);
        assert_eq!(got, json!({"existing": [there]}), "{same}");
    }
    // Anything else opens a pane of its own, the same line run again included once it differs.
    for other in [
        "ssh -p 2222 -J me@j.example -i ~/.ssh/k reuse.example",
        "ssh -p 2222 -J me@j.example -i ~/.ssh/k admin@reuse.example",
        "ssh -J me@j.example -i ~/.ssh/k ops@reuse.example",
        "ssh -p 2222 -i ~/.ssh/k ops@reuse.example",
        "ssh -p 2222 -J me@j.example ops@reuse.example",
        "ssh -p 2222 -J me@j.example -i ~/.ssh/k -F /etc/x ops@reuse.example",
        "ssh -p 2222 -J me@j.example -i ~/.ssh/k -oHostName=b ops@reuse.example",
        "ssh -p 2222 -J me@j.example -i ~/.ssh/k ops@REUSE.example",
        "ssh -v -p 2222 -J me@j.example -i ~/.ssh/k ops@reuse.example",
        "ssh -p 2222 -J me@j.example -i ~/.ssh/k ops@reuse.example uptime",
    ] {
        let got = open_reusing(&r, json!({"text": other}), &pane);
        assert!(
            got["pane"].is_string() && got["existing"].is_null(),
            "{other}: {got}"
        );
    }
    // A pane whose line had another option is not one to go to.
    let got = open_reusing(&r, json!({"text": "ssh -v only.example"}), &pane);
    assert!(got["pane"].is_string(), "{got}");
    let got = open_reusing(&r, json!({"text": "ssh only.example"}), &pane);
    assert!(got["pane"].is_string(), "{got}");
    // Without `reuse`, as before.
    assert!(open(&r, line, &pane)["pane"].is_string());
    let got = open_reusing(&r, json!({"text": line}), &pane);
    assert_eq!(got["existing"].as_array().map(Vec::len), Some(2), "{got}");
}

#[test]
fn reuse_does_not_go_to_an_ssh_that_has_ended() {
    let (r, _d) = runtime("reuse-ended");
    let (pane, _) = anchor(&r);
    let first = open_reusing(&r, json!({"text": "ssh ops@ended.example"}), &pane);
    let session = first["session"].as_str().unwrap().to_owned();
    run_of("ended.example");
    let p = json!({"session": session, "key": "c", "ctrl": true});
    ok(&r, "session.send_key", p);
    let p = json!({"session": session, "until_exit": true, "timeout_ms": 20000});
    ok(&r, "session.wait", p);
    let got = open_reusing(&r, json!({"text": "ssh ops@ended.example"}), &pane);
    assert!(got["pane"].is_string(), "{got}");
}

/// An `ssh` the person typed themselves, here a program of that name that waits.
#[test]
fn reuse_finds_an_ssh_in_front_of_a_local_pane() {
    let (r, d) = runtime("reuse-local");
    let program = d.join("ssh");
    std::fs::copy("/bin/cat", &program).unwrap();
    // macOS won't run a copy of a system binary until that copy is signed.
    #[cfg(target_os = "macos")]
    assert!(
        std::process::Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&program)
            .status()
            .unwrap()
            .success()
    );
    let made = std::process::Command::new("mkfifo")
        .arg(d.join("local.example"))
        .status()
        .unwrap();
    assert!(made.success());
    let script = format!(
        "cd '{}' || exit; (echo fixture-ready; exec sleep 60) > local.example & exec ./ssh local.example",
        d.display()
    );
    let v = ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-c", script]}));
    let there = v["pane"].clone();
    let session = v["session"].as_str().unwrap();
    ok(
        &r,
        "session.wait",
        json!({"session": session, "contains": "fixture-ready", "timeout_ms": 20000}),
    );
    let (pane, _) = anchor(&r);
    let got = open_reusing(&r, json!({"text": "local.example"}), &pane);
    assert_eq!(got, json!({"existing": [there]}));
}

#[test]
fn going_to_an_open_pane_is_no_opened_ssh_and_callers_wait_for_each_other() {
    let (r, _d) = runtime("reuse-record");
    let (pane, _) = anchor(&r);
    let line = json!({"text": "ops@record.example"});
    let open_in = |r: &Arc<Runtime>, pane: &str| {
        let p = json!({"text": "ops@record.example", "pane": pane, "placement": "split",
            "reuse": true});
        r.call("remote.open_typed", p)
    };
    let ready = Arc::new(Barrier::new(4));
    let racing: Vec<_> = (0..4)
        .map(|_| {
            let (r, pane, ready) = (r.clone(), pane.clone(), ready.clone());
            thread::spawn(move || {
                ready.wait();
                open_in(&r, &pane).map_err(|e| e.message)
            })
        })
        .collect();
    let replies: Vec<Value> = racing
        .into_iter()
        .map(|t| t.join().unwrap().expect("no caller is turned away"))
        .collect();
    let panes: Vec<_> = replies.iter().filter_map(|v| v["pane"].as_str()).collect();
    assert_eq!(panes.len(), 1, "{replies:?}");
    for reply in replies.iter().filter(|v| !v["pane"].is_string()) {
        assert_eq!(*reply, json!({"existing": [panes[0]]}));
    }
    open_reusing(&r, line, &pane);
    let records = ok(&r, "activity.remote_list", json!({}))["entries"].clone();
    assert_eq!(records.as_array().unwrap().len(), 1, "{records}");
    let gone = open_in(&r, "p999").unwrap_err();
    assert_eq!(gone.code, "not_found", "{}", gone.message);
}
