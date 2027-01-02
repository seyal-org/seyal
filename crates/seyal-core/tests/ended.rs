//! Why a saved-host pane's ssh ended (`last_end`, the row's `ended`, `host.ended`), Reconnect
//! (`remote.reopen_session`), the steps of `host.check`, the public key text and the known_hosts
//! path. `ssh` is a stand-in (`SEYAL_SSH`) that does what the test wrote for each destination;
//! no machine is contacted.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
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

/// Writes its arguments down, then runs the script named after its destination.
const STUB: &str = r#"#!/bin/sh
D="$(dirname "$0")"
dest=
for a in "$@"; do case "$a" in *.example) dest="${a##*@}" ;; esac; done
f=$(mktemp "$D/run.XXXXXX")
printf '%s\n' "$@" > "$f"
env | sed -n 's/^\([A-Za-z_][A-Za-z0-9_]*\)=.*/\1/p' | sort > "$f.env"
mv "$f" "$f.args"
if [ "$1" = -G ]; then
  echo "user me"
  if [ -f "$D/known-$dest" ]; then
    printf 'userknownhostsfile %s\n' "$(cat "$D/known-$dest")"
  else
    echo "userknownhostsfile ~/.ssh/kh_$dest ~/.ssh/known_hosts2"
  fi
  echo "stricthostkeychecking $(cat "$D/strict-$dest" 2>/dev/null || echo ask)"
  if [ -f "$D/more-$dest" ]; then cat "$D/more-$dest" || exit 1; echo; fi
  exit 0
fi
case " $* " in *" -O check "*) [ -f "$D/master-$dest" ] && exit 0; exit 255 ;; esac
[ -f "$D/$dest" ] && . "$D/$dest"
exec sleep 120
"#;

fn stub_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = common::root().join("ended-ssh");
        std::fs::create_dir_all(&d).unwrap();
        let ssh = d.join("ssh");
        crate::common::write_program(&ssh, STUB);
        common::use_ssh(&ssh);
        d
    })
}

/// What the stand-in does for `dest` from its next run on.
fn script(dest: &str, text: &str) {
    std::fs::write(stub_dir().join(dest), text).unwrap();
}

/// A script that prints `lines` and exits with `status`.
fn ends(lines: &[&str], status: u32) -> String {
    let mut s = String::new();
    for l in lines {
        s.push_str(&format!("printf '%s\\n' '{l}'\n"));
    }
    s + &format!("exit {status}\n")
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

fn runtime(name: &str) -> (Arc<Runtime>, PathBuf) {
    stub_dir();
    let d = common::root().join(name);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn anchor(r: &Arc<Runtime>) -> String {
    let v = ok(
        r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
    );
    v["pane"].as_str().unwrap().into()
}

fn add(r: &Arc<Runtime>, dest: &str) -> String {
    let v = ok(
        r,
        "host.add",
        json!({"label": dest, "host": dest, "user": "ops"}),
    );
    v["host_id"].as_str().unwrap().into()
}

/// A pane opened on the saved host; `(pane, session)`.
fn open(r: &Arc<Runtime>, host: &str) -> (String, String) {
    let at = anchor(r);
    let v = ok(
        r,
        "remote.open_session",
        json!({"host_id": host, "pane": at, "placement": "split"}),
    );
    (
        v["pane"].as_str().unwrap().into(),
        v["session"].as_str().unwrap().into(),
    )
}

fn listed(r: &Arc<Runtime>, host: &str) -> Value {
    ok(r, "host.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["host_id"] == host)
        .cloned()
        .unwrap()
}

fn row(r: &Arc<Runtime>, pane: &str) -> Value {
    ok(r, "panel.state", json!({}))["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == pane)
        .cloned()
        .unwrap()
}

fn events(r: &Arc<Runtime>, kind: &str) -> Vec<Value> {
    ok(r, "events.poll", json!({"after": 0}))
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == kind)
        .cloned()
        .collect()
}

fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < end, "never: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// The pane's program has exited and the watcher has had passes to look.
fn settled(r: &Arc<Runtime>, session: &str) {
    let v = ok(
        r,
        "session.wait",
        json!({"session": session, "until_exit": true, "timeout_ms": 20000}),
    );
    assert_eq!(v["exited"], true, "{v}");
    thread::sleep(Duration::from_millis(600));
}

fn read(r: &Arc<Runtime>, session: &str) -> String {
    ok(r, "session.read", json!({"session": session}))["text"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn a_remote_exit_status_is_not_a_failure() {
    let (r, _d) = runtime("status");
    for status in [0, 1, 127, 130] {
        let dest = format!("s{status}.example");
        script(
            &dest,
            &ends(&["ops@h: Permission denied (publickey)."], status),
        );
        let host = add(&r, &dest);
        let (pane, session) = open(&r, &host);
        settled(&r, &session);
        assert!(listed(&r, &host)["last_end"].is_null(), "{status}");
        assert!(row(&r, &pane)["ended"].is_null(), "{status}");
    }
    assert!(events(&r, "host.ended").is_empty());

    script(
        "s255.example",
        &ends(&["ops@h: Permission denied (publickey)."], 255),
    );
    let host = add(&r, "s255.example");
    let (pane, session) = open(&r, &host);
    until("last_end", || !listed(&r, &host)["last_end"].is_null());
    let end = listed(&r, &host)["last_end"].clone();
    assert_eq!(end["reason"], "sign_in_refused");
    assert_eq!(end["pane"], pane);
    assert_eq!(end["session"], session);
    assert!(end["at_ms"].as_u64().unwrap() > 0);
    let ended = row(&r, &pane)["ended"].clone();
    assert_eq!(ended["reason"], "sign_in_refused");
    assert_eq!(ended["host_id"], host);
    assert_eq!(ended["at_ms"], end["at_ms"]);
    thread::sleep(Duration::from_millis(500));
    let said = events(&r, "host.ended");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0]["data"]["host_id"], host);
    assert_eq!(said[0]["data"]["pane"], pane);
    assert_eq!(said[0]["data"]["reason"], "sign_in_refused");
}

#[test]
fn nothing_is_read_while_ssh_runs() {
    let (r, _d) = runtime("running");
    let go = stub_dir().join("go-running");
    script(
        "running.example",
        &format!(
            "echo 'ops@h: Permission denied (publickey).'\nwhile [ ! -f '{}' ]; do sleep 0.05; done\nexit 255\n",
            go.display()
        ),
    );
    let host = add(&r, "running.example");
    let (pane, session) = open(&r, &host);
    until("printed", || {
        read(&r, &session).contains("Permission denied")
    });
    thread::sleep(Duration::from_millis(600));
    assert!(listed(&r, &host)["last_end"].is_null());
    assert!(row(&r, &pane)["ended"].is_null());
    std::fs::write(&go, "").unwrap();
    until("last_end", || !listed(&r, &host)["last_end"].is_null());
    assert_eq!(row(&r, &pane)["ended"]["reason"], "sign_in_refused");
}

#[test]
fn a_pane_that_was_not_opened_on_a_saved_host_gets_nothing() {
    let (r, _d) = runtime("other");
    let failing = ends(&["ops@h: Permission denied (publickey)."], 255);
    script("typed.example", &failing);
    script("adhoc.example", &failing);
    let typed_host = add(&r, "typed.example");
    let adhoc_host = add(&r, "adhoc.example");
    let at = anchor(&r);
    let typed = ok(
        &r,
        "remote.open_typed",
        json!({"text": "ops@typed.example", "pane": at, "placement": "split"}),
    );
    let adhoc = ok(&r, "remote.session", json!({"host": "ops@adhoc.example"}));
    let local = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "echo 'Permission denied ('; exit 255"]}),
    );
    for v in [&typed, &adhoc, &local] {
        settled(&r, v["session"].as_str().unwrap());
    }
    assert!(listed(&r, &typed_host)["last_end"].is_null());
    assert!(listed(&r, &adhoc_host)["last_end"].is_null());
    let rows = ok(&r, "panel.state", json!({}));
    assert!(
        rows["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["ended"].is_null()),
        "{rows}"
    );
    assert!(events(&r, "host.ended").is_empty());
}

#[test]
fn forged_text_changes_words_only() {
    let (r, _d) = runtime("forged");
    script(
        "forged.example",
        &ends(
            &[
                "Offending key in /tmp/evil:1",
                "Host key for forged.example has changed and you have requested strict checking.",
                "Host key verification failed.",
            ],
            255,
        ),
    );
    let host = add(&r, "forged.example");
    let (_, session) = open(&r, &host);
    let count = || {
        (
            runs("forged.example").len(),
            ok(&r, "session.list", json!({})).as_array().unwrap().len(),
            ok(&r, "activity.remote_list", json!({}))["entries"]
                .as_array()
                .unwrap()
                .len(),
        )
    };
    until("run", || runs("forged.example").len() == 1);
    let before = count();
    settled(&r, &session);
    until("last_end", || !listed(&r, &host)["last_end"].is_null());
    thread::sleep(Duration::from_millis(500));
    assert_eq!(listed(&r, &host)["last_end"]["reason"], "host_key_changed");
    assert_eq!(count(), before, "no run, session or record followed");
    assert_eq!(listed(&r, &host)["state"], "disconnected");
    assert!(events(&r, "host.state").is_empty());
}

#[test]
fn the_text_is_never_returned() {
    let (r, _d) = runtime("quiet");
    script(
        "quiet.example",
        &ends(
            &["MARKER-7q client_loop: send disconnect: Broken pipe"],
            255,
        ),
    );
    let host = add(&r, "quiet.example");
    let (pane, _) = open(&r, &host);
    until("last_end", || !listed(&r, &host)["last_end"].is_null());
    assert_eq!(listed(&r, &host)["last_end"]["reason"], "dropped");
    for said in [
        ok(&r, "host.list", json!({})),
        row(&r, &pane),
        json!(events(&r, "host.ended")),
    ] {
        assert!(!said.to_string().contains("MARKER-7q"), "{said}");
    }
    ok(&r, "host.remove", json!({"host_id": host}));
    assert!(row(&r, &pane)["ended"].is_null());
}

#[test]
fn reopen_keeps_the_old_output_above_a_line_and_runs_nothing_again() {
    let (r, _d) = runtime("reopen");
    script(
        "again.example",
        &ends(
            &[
                "old-marker-line",
                "client_loop: send disconnect: Broken pipe",
            ],
            255,
        ),
    );
    let host = add(&r, "again.example");
    let (pane, old) = open(&r, &host);
    until("last_end", || !listed(&r, &host)["last_end"].is_null());
    let input = stub_dir().join("again-input");
    script(
        "again.example",
        &format!(
            "sleep 0.5; echo new-shell-line; exec cat > '{}'\n",
            input.display()
        ),
    );
    let out = ok(&r, "remote.reopen_session", json!({"pane": pane}));
    assert_eq!(out["pane"], pane);
    assert_eq!(out["host_id"], host);
    assert_eq!(out["label"], "again.example");
    assert!(out["restored_lines"].as_u64().unwrap() >= 2, "{out}");
    let new = out["session"].as_str().unwrap().to_string();
    assert_ne!(new, old);
    until("new shell", || read(&r, &new).contains("new-shell-line"));
    let text = read(&r, &new);
    let at = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {text}"))
    };
    assert!(at("old-marker-line") < at("— reconnected "), "{text}");
    assert!(at("— reconnected ") < at("new-shell-line"), "{text}");
    let ran = runs("again.example");
    assert_eq!(ran.len(), 2);
    assert_eq!(ran[0], ran[1], "the same ssh as the first time");
    assert_eq!(ran[0].last().unwrap(), "ops@again.example");
    assert_eq!(ran[0][0], "-tt");
    thread::sleep(Duration::from_millis(300));
    assert_eq!(std::fs::read(&input).unwrap(), b"", "nothing was typed");
    let now = row(&r, &pane);
    assert_eq!(now["session"], new);
    assert_eq!(now["saved_host"]["id"], host, "{now}");
    assert!(now["ended"].is_null(), "{now}");
    let sessions = ok(&r, "session.list", json!({}));
    assert!(
        sessions
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["session"] != old),
        "{sessions}"
    );
    assert_eq!(events(&r, "remote.session_opened").len(), 2);
    let record = ok(&r, "activity.remote_list", json!({}));
    let entry = record["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["action"] == "remote.reopen_session")
        .unwrap()
        .clone();
    assert_eq!(entry["host_id"], host);
    assert!(
        entry["command"].as_str().unwrap().contains("again.example"),
        "{entry}"
    );
}

#[test]
fn reopen_is_refused_while_running_and_for_a_plain_pane() {
    let (r, _d) = runtime("refused");
    let host = add(&r, "busy.example");
    let (pane, _) = open(&r, &host);
    let refused = |pane: &str| {
        let e = r
            .call("remote.reopen_session", json!({"pane": pane}))
            .unwrap_err();
        (e.code, e.message)
    };
    assert_eq!(
        refused(&pane),
        (
            "invalid_params".into(),
            "its program is still running".into()
        )
    );
    let plain = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "exit 255"]}),
    );
    settled(&r, plain["session"].as_str().unwrap());
    assert_eq!(
        refused(plain["pane"].as_str().unwrap()),
        (
            "invalid_params".into(),
            "this pane was not opened on a saved host".into()
        )
    );
    assert_eq!(refused("p999").0, "not_found");

    script("gone.example", &ends(&[], 255));
    let gone = add(&r, "gone.example");
    let (pane, session) = open(&r, &gone);
    settled(&r, &session);
    ok(&r, "host.remove", json!({"host_id": gone}));
    assert_eq!(refused(&pane).0, "not_found");
}

/// A token made from `p`; a custom or profile grant is previewed first.
fn issue(r: &Arc<Runtime>, mut p: Value) -> String {
    p["kind"] = json!("agent");
    p["ttl_secs"] = json!(600);
    if p.get("profile").is_some() || p.get("actions").is_some() {
        let preview = ok(r, "token.issue", p.clone());
        p["confirm"] = json!(true);
        p["digest"] = preview["digest"].clone();
    }
    ok(r, "token.issue", p)["token"].as_str().unwrap().into()
}

#[test]
fn reopen_is_denied_to_every_token() {
    let (r, d) = runtime("tokens");
    let sock = d.join("s.sock");
    let (r2, s2) = (r.clone(), sock.clone());
    thread::spawn(move || server::serve(r2, &s2).unwrap());
    common::wait_ready(&sock);
    script("tok.example", &ends(&[], 255));
    let host = add(&r, "tok.example");
    let (pane, session) = open(&r, &host);
    settled(&r, &session);
    let all = json!(["read", "input", "task", "control", "spawn"]);
    let tokens = [
        issue(&r, json!({"label": "f", "subject": "f", "scopes": all})),
        issue(
            &r,
            json!({"label": "o", "subject": "o", "scopes": ["read", "control"],
                "actions": ["remote.open_session"], "hosts": [host], "panes": [pane]}),
        ),
        issue(
            &r,
            json!({"label": "m", "subject": "m", "profile": "mcp", "panes": [pane], "hosts": [host]}),
        ),
    ];
    for token in &tokens {
        let mut c = Client::connect(&sock).unwrap();
        c.call("core.auth", json!({"token": token})).unwrap();
        let e = c
            .call("remote.reopen_session", json!({"pane": pane}))
            .unwrap_err()
            .to_string();
        assert!(e.contains("denied") || e.contains("missing_scope"), "{e}");
    }
    let limits: [fn(&mut Caller); 3] = [
        |c| c.token = Some("t9".into()),
        |c| c.remote_grant = Some("t9".into()),
        |c| c.approved_for = Some("t9".into()),
    ];
    for limit in limits {
        let mut caller = Caller::full();
        limit(&mut caller);
        let e = access::with_caller(Some(caller), || {
            r.call("remote.reopen_session", json!({"pane": pane}))
        })
        .unwrap_err();
        assert_eq!(e.code, "denied", "{}", e.message);
    }
    assert_eq!(runs("tok.example").len(), 1, "nothing was started");
}

#[test]
fn reopen_is_not_approvable_or_schedulable() {
    let spec = ACTIONS
        .iter()
        .find(|a| a.name == "remote.reopen_session")
        .unwrap();
    let p = policy::of(spec).unwrap();
    assert!(!p.approvable && !p.schedulable);
}

#[test]
fn a_host_limited_caller_cannot_reopen_another_host() {
    let (r, _d) = runtime("limited");
    script("mine.example", &ends(&[], 255));
    let host = add(&r, "mine.example");
    let other = add(&r, "theirs.example");
    let (pane, session) = open(&r, &host);
    settled(&r, &session);
    let mut caller = Caller::full();
    caller.hosts = Some(vec![other]);
    // The pane is this caller's; only the host behind it is not.
    caller.panes = Some(vec![pane.clone()]);
    let e = access::with_caller(Some(caller), || {
        r.call("remote.reopen_session", json!({"pane": pane}))
    })
    .unwrap_err();
    assert_eq!(e.code, "missing_scope", "{}", e.message);
    assert_eq!(runs("mine.example").len(), 1);
}

/// The refusal names the way to ask (`approval.request`) only to a caller that may use it.
#[test]
fn the_refusal_names_approval_only_to_a_caller_that_can_ask() {
    let (r, _d) = runtime("hint");
    script("mine.example", &ends(&[], 255));
    let host = add(&r, "mine.example");
    let other = add(&r, "theirs.example");
    let (pane, session) = open(&r, &host);
    settled(&r, &session);
    let refused = |actions: Option<Vec<String>>| {
        let mut caller = Caller::full();
        caller.hosts = Some(vec![other.clone()]);
        caller.panes = Some(vec![pane.clone()]);
        caller.actions = actions;
        access::with_caller(Some(caller), || {
            r.call("host.connect", json!({"host_id": host}))
        })
        .unwrap_err()
        .message
    };
    assert!(refused(None).contains("approval.request"));
    let limited = refused(Some(vec!["host.connect".into()]));
    assert!(!limited.contains("approval.request"), "{limited}");
    assert!(limited.contains("issue a grant"), "{limited}");
}

fn states(v: &Value) -> Vec<(String, String, Value)> {
    v["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["check"].as_str().unwrap().into(),
                c["state"].as_str().unwrap().into(),
                c["code"].clone(),
            )
        })
        .collect()
}

#[test]
fn host_check_names_the_failed_step_and_marks_the_rest_not_run() {
    let (r, _d) = runtime("check");
    let steps = ["link", "host_trust", "authentication", "platform"];
    for (dest, line, at, code) in [
        (
            "auth.example",
            "ops@h: Permission denied (publickey).",
            2,
            "auth_failed",
        ),
        (
            "key.example",
            "Host key verification failed.",
            1,
            "host_key",
        ),
        (
            "net.example",
            "ssh: connect to host net.example port 22: Connection refused",
            0,
            "network",
        ),
    ] {
        script(dest, &format!("echo '{line}' >&2\nexit 255\n"));
        let host = add(&r, dest);
        let v = ok(&r, "host.check", json!({"host_id": host}));
        assert_eq!(v["ok"], false);
        let want: Vec<(String, String, Value)> = steps
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let state = if i < at {
                    "ok"
                } else if i == at {
                    "failed"
                } else {
                    "not_run"
                };
                let code = if i == at { json!(code) } else { Value::Null };
                ((*name).to_string(), state.to_string(), code)
            })
            .collect();
        assert_eq!(states(&v), want, "{v}");
        assert_eq!(v["reached"], json!({"host": dest, "via": null}));
        assert_eq!(v["user"], "ops");
    }
}

#[test]
fn host_check_success_reports_reached_and_user() {
    let (r, _d) = runtime("checked");
    script(
        "fine.example",
        "printf 'Linux x86_64\\n@\\n\\n@\\n'\nexit 0\n",
    );
    let host = ok(
        &r,
        "host.add",
        json!({"label": "f", "host": "fine.example", "proxy_jump": "bastion.example",
            "identity_file": "/k/id"}),
    )["host_id"]
        .clone();
    let v = ok(&r, "host.check", json!({"host_id": host}));
    assert_eq!(
        v["reached"],
        json!({"host": "fine.example", "via": "bastion.example"})
    );
    assert_eq!(v["user"], Value::Null);
    assert_eq!(v["identity_file"], "/k/id");
    for (name, state, code) in states(&v) {
        assert_eq!(code, Value::Null, "{name}");
        let want = if name == "seyald_installed" {
            "failed"
        } else {
            "ok"
        };
        assert_eq!(state, want, "{name}");
    }
}

#[test]
fn known_hosts_path_comes_from_ssh_g_and_contacts_nothing() {
    let (r, _d) = runtime("known");
    script(
        "kh.example",
        &ends(
            &[
                "Offending key in /tmp/evil:1",
                "Host key verification failed.",
            ],
            255,
        ),
    );
    let host = add(&r, "kh.example");
    let (_, session) = open(&r, &host);
    settled(&r, &session);
    let before = runs("kh.example").len();
    let v = ok(&r, "host.known_hosts_path", json!({"host_id": host}));
    let home = std::env::var("HOME").unwrap();
    assert_eq!(v, json!({"path": format!("{home}/.ssh/kh_kh.example")}));
    let ran = runs("kh.example");
    assert_eq!(ran.len(), before + 1);
    assert_eq!(ran.iter().filter(|a| a[0] == "-G").count(), 1);
    assert_eq!(
        r.call("host.known_hosts_path", json!({"host_id": "h999"}))
            .unwrap_err()
            .code,
        "not_found"
    );
}

/// A key folder with a stand-in `ssh-keygen`, set as the runtime's.
fn key_folder(r: &Arc<Runtime>, d: &Path) -> PathBuf {
    let keys = d.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    let keygen = d.join("keygen");
    crate::common::write_program(
        &keygen,
        "#!/bin/sh\necho '256 SHA256:abcdef me@laptop (ED25519)'\n",
    );
    for (key, value) in [
        ("remote.ssh_key_dir", keys.to_str().unwrap()),
        ("remote.ssh_keygen_path", keygen.to_str().unwrap()),
    ] {
        ok(r, "settings.set", json!({"key": key, "value": value}));
    }
    keys
}

#[test]
fn public_key_returns_one_line_and_never_opens_the_private_key() {
    let (r, d) = runtime("public");
    let keys = key_folder(&r, &d);
    let private = keys.join("id_test");
    std::fs::write(&private, "PRIVATE-MARKER").unwrap();
    // Nobody may read it (a run as root could all the same; the reply is checked too).
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o000)).unwrap();
    std::fs::write(
        keys.join("id_test.pub"),
        "ssh-ed25519 AAAAC3Nza me@laptop\n",
    )
    .unwrap();
    let v = ok(&r, "sshkey.public_key", json!({"file": private}));
    assert_eq!(
        v,
        json!({"public_key": "ssh-ed25519 AAAAC3Nza me@laptop", "fingerprint": "SHA256:abcdef",
            "public_file": keys.join("id_test.pub")})
    );
}

#[test]
fn public_key_refuses_a_path_outside_the_key_folder_and_a_multi_line_file() {
    let (r, d) = runtime("outside");
    let keys = key_folder(&r, &d);
    let refused = |file: &Path| {
        let e = r
            .call("sshkey.public_key", json!({"file": file}))
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{}", e.message);
    };
    let line = "ssh-ed25519 AAAAC3Nza me@laptop\n";
    std::fs::write(d.join("out"), "x").unwrap();
    std::fs::write(d.join("out.pub"), line).unwrap();
    refused(&d.join("out"));
    refused(&keys.join("../out"));
    std::fs::write(keys.join("two"), "x").unwrap();
    std::fs::write(keys.join("two.pub"), line.repeat(2)).unwrap();
    refused(&keys.join("two"));
    std::fs::write(keys.join("text"), "x").unwrap();
    std::fs::write(keys.join("text.pub"), "-----BEGIN KEY-----\n").unwrap();
    refused(&keys.join("text"));
    std::fs::write(keys.join("big"), "x").unwrap();
    std::fs::write(keys.join("big.pub"), "a".repeat(20_000)).unwrap();
    refused(&keys.join("big"));
    // The public file itself is not a key that is listed.
    refused(&keys.join("two.pub"));
}

/// The environment names of every stub run that mentions `needle`.
fn environments_of(needle: &str) -> Vec<Vec<String>> {
    std::fs::read_dir(stub_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "args"))
        .filter(|p| std::fs::read_to_string(p).unwrap().contains(needle))
        .map(|p| {
            let names = std::fs::read_to_string(p.with_extension("env")).unwrap();
            names.lines().map(String::from).collect()
        })
        .collect()
}

#[test]
fn reopen_gets_the_same_environment_as_the_open_and_no_credential() {
    let (r, _d) = runtime("env");
    script("env.example", &ends(&[], 255));
    let host = add(&r, "env.example");
    let (pane, old) = open(&r, &host);
    until("last_end", || !listed(&r, &host)["last_end"].is_null());
    let first = environments_of("env.example");
    assert_eq!(first.len(), 1, "{old}");
    ok(&r, "remote.reopen_session", json!({"pane": pane}));
    until("second run", || environments_of("env.example").len() == 2);
    let at = anchor(&r);
    ok(
        &r,
        "remote.open_typed",
        json!({"text": "ops@typedenv.example", "pane": at, "placement": "split"}),
    );
    until("typed run", || {
        !environments_of("typedenv.example").is_empty()
    });
    let all: Vec<Vec<String>> = environments_of("env.example")
        .into_iter()
        .chain(environments_of("typedenv.example"))
        .collect();
    for names in &all {
        for bad in [
            "SEYAL_TOKEN",
            "SEYAL_PANE_TOKEN",
            "SEYAL_PANE",
            "SEYAL_SESSION",
            "SEYAL_CLI",
            "SEYAL_PANE_CHANNEL",
        ] {
            assert!(!names.iter().any(|n| n == bad), "{bad}: {names:?}");
        }
        assert_eq!(names, &first[0]);
    }
}

#[test]
fn reopen_works_at_the_session_limit_and_nothing_else_passes_it() {
    let (r, _d) = runtime("limit");
    script("limit.example", &ends(&["bye"], 255));
    let host = add(&r, "limit.example");
    let (pane, old) = open(&r, &host);
    settled(&r, &old);
    let live = ok(&r, "session.list", json!({})).as_array().unwrap().len();
    ok(
        &r,
        "settings.set",
        json!({"key": "core.max_sessions", "value": live}),
    );
    script("limit.example", "exec sleep 120\n");
    let full = |r: &Arc<Runtime>| {
        r.call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 60"]}))
            .unwrap_err()
            .code
    };
    assert_eq!(full(&r), "busy");
    let out = ok(&r, "remote.reopen_session", json!({"pane": pane}));
    assert_ne!(out["session"], old);
    assert_eq!(
        ok(&r, "session.list", json!({})).as_array().unwrap().len(),
        live
    );
    assert_eq!(full(&r), "busy");
}

#[test]
fn known_hosts_path_is_never_cut_at_a_space() {
    let (r, d) = runtime("known-spaces");
    let spaced = d.join("my keys");
    std::fs::create_dir_all(&spaced).unwrap();
    let file = spaced.join("known hosts");
    std::fs::write(&file, "").unwrap();
    let ask = |dest: &str, value: &str| {
        std::fs::write(stub_dir().join(format!("known-{dest}")), value).unwrap();
        let host = add(&r, dest);
        r.call("host.known_hosts_path", json!({"host_id": host}))
    };
    let shown = ask("whole.example", file.to_str().unwrap()).unwrap();
    assert_eq!(shown["path"], file.to_str().unwrap());
    let two = ask("two.example", "/nowhere/one /nowhere/two").unwrap();
    assert_eq!(two["path"], "/nowhere/one");
    let e = ask("cut.example", "/nowhere/my keys/kh").unwrap_err();
    assert_eq!(e.code, "unavailable", "{}", e.message);
    assert!(!e.message.contains("/nowhere"), "{}", e.message);
    assert_eq!(ask("none.example", "none").unwrap_err().code, "not_found");
}

#[test]
fn a_row_says_its_ssh_has_exited_whatever_the_status() {
    let (r, _d) = runtime("row-exited");
    for (dest, status) in [("gone0.example", 0), ("gone130.example", 130)] {
        script(dest, &format!("sleep 0.3; exit {status}\n"));
        let host = add(&r, dest);
        let (pane, session) = open(&r, &host);
        assert_eq!(row(&r, &pane)["exited"], false, "{dest}");
        settled(&r, &session);
        assert_eq!(row(&r, &pane)["exited"], true, "{dest}");
    }
    script("typedgone.example", "exit 0\n");
    let at = anchor(&r);
    let v = ok(
        &r,
        "remote.open_typed",
        json!({"text": "ops@typedgone.example", "pane": at, "placement": "split"}),
    );
    settled(&r, v["session"].as_str().unwrap());
    assert_eq!(row(&r, v["pane"].as_str().unwrap())["exited"], true);
    assert!(row(&r, &at).get("exited").is_none(), "a local shell pane");
}

#[test]
fn host_check_says_what_was_reused_and_what_ssh_verified() {
    let (r, _d) = runtime("check-verified");
    let probe = "printf 'Linux x86_64\\n@\\n\\n@\\n'\nexit 0\n";
    let check = |dest: &str| {
        script(dest, probe);
        let host = add(&r, dest);
        ok(&r, "host.check", json!({"host_id": host, "force": true}))
    };
    let fresh = check("fresh.example");
    assert_eq!(fresh["reused"], false, "{fresh}");
    assert_eq!(
        fresh["verified"],
        json!({"host_key": true, "authentication": true})
    );
    assert_eq!(fresh["host_key_policy"], "ask");
    std::fs::write(stub_dir().join("strict-lax.example"), "false").unwrap();
    let lax = check("lax.example");
    assert_eq!(
        lax["verified"],
        json!({"host_key": false, "authentication": true}),
        "{lax}"
    );
    std::fs::write(stub_dir().join("master-shared.example"), "").unwrap();
    let shared = check("shared.example");
    assert_eq!(shared["reused"], true, "{shared}");
    assert_eq!(
        shared["verified"],
        json!({"host_key": false, "authentication": false})
    );
    for c in shared["checks"].as_array().unwrap().iter().take(3) {
        assert!(
            c["detail"].as_str().unwrap().contains("already open"),
            "{c}"
        );
    }
}

#[test]
fn only_the_current_attempts_output_says_why_it_ended() {
    let (r, _d) = runtime("current-attempt");
    let refused = "ops@h: Permission denied (publickey).";
    let gone = "ssh: Could not resolve hostname: Name or service not known";
    for (dest, cols) in [("wide-attempt.example", 80), ("narrow-attempt.example", 12)] {
        script(dest, &format!("sleep 1; {}", ends(&[refused], 255)));
        let host = add(&r, dest);
        let (pane, session) = open(&r, &host);
        ok(
            &r,
            "session.resize",
            json!({"session": session, "cols": cols, "rows": 20}),
        );
        let why = |pane: &str| row(&r, pane)["ended"]["reason"].clone();
        until("first end", || why(&pane) == "sign_in_refused");
        // A failure nothing is known about says nothing, not what the last one said.
        for (lines, want) in [
            ("something odd happened", "unknown"),
            (gone, "name_not_found"),
            ("something else again", "unknown"),
        ] {
            script(dest, &ends(&[lines], 255));
            let out = ok(&r, "remote.reopen_session", json!({"pane": pane}));
            let session = out["session"].as_str().unwrap().to_string();
            settled(&r, &session);
            until("ended again", || !why(&pane).is_null());
            assert_eq!(why(&pane), want, "{dest} {lines}");
        }
    }
}

/// Runs again as a child with its own zone and a `date` that must not be asked: the time on a
/// card is that of the person's zone, read in this process.
#[test]
fn the_time_on_a_card_is_the_persons_zone_without_running_a_program() {
    const NAME: &str = "the_time_on_a_card_is_the_persons_zone_without_running_a_program";
    if std::env::var_os("SEYAL_ZONE_CHILD").is_none() {
        let bin = common::root().join("zone-bin");
        std::fs::create_dir_all(&bin).unwrap();
        let date = bin.join("date");
        crate::common::write_program(&date, "#!/bin/sh\necho 99:99\n");
        let path = std::env::var("PATH").unwrap_or_default();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([NAME, "--exact", "--nocapture"])
            .env("SEYAL_ZONE_CHILD", "1")
            // POSIX writes the offset west of Greenwich: this is UTC+05:45.
            .env("TZ", "XYZ-05:45")
            .env("PATH", format!("{}:{path}", bin.display()))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && said.contains("1 passed"),
            "{said}{why}"
        );
        return;
    }
    let minute = || {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let m = secs / 60 + 5 * 60 + 45;
        format!("{:02}:{:02}", m / 60 % 24, m % 60)
    };
    let (r, _d) = runtime("zone");
    script("zone.example", &ends(&[], 255));
    let host = add(&r, "zone.example");
    let before = minute();
    let (pane, session) = open(&r, &host);
    settled(&r, &session);
    let at = row(&r, &pane)["ended"]["at"].as_str().unwrap().to_owned();
    assert!(at == before || at == minute(), "{at} is not {before}");
}

#[test]
fn host_check_claims_no_host_key_for_a_sign_in_failure_behind_a_jump_host() {
    let (r, _d) = runtime("check-jump");
    let denied = "echo 'ops@h: Permission denied (publickey).' >&2\nexit 255\n";
    let check = |dest: &str, jump: Option<&str>| {
        script(dest, denied);
        let mut p = json!({"label": dest, "host": dest});
        if let Some(jump) = jump {
            p["proxy_jump"] = json!(jump);
        }
        let host = ok(&r, "host.add", p)["host_id"].clone();
        ok(&r, "host.check", json!({"host_id": host}))["verified"]["host_key"].clone()
    };
    assert_eq!(check("direct.example", None), true);
    assert_eq!(check("hop.example", Some("bastion.example")), false);
    // A jump host that only the ssh config names.
    for (dest, line) in [
        ("conf.example", "proxyjump bastion.example"),
        ("cmd.example", "proxycommand nc %h %p"),
    ] {
        std::fs::write(stub_dir().join(format!("more-{dest}")), line).unwrap();
        assert_eq!(check(dest, None), false, "{line}");
    }
}
