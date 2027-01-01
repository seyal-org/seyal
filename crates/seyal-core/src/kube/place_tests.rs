//! A pane's place under the review's cases (P15): who may move a protected pane, a change made
//! while the user's kubectl was listing, panes of pod actions, and YAML names as kubectl writes
//! them. A stand-in kubectl and throwaway files only: no cluster, and never the user's files.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::place::{between, selected, shell_idle};
use crate::{
    access::{Caller, with_caller},
    remote::environments::Spec,
    runtime::Runtime,
    sync::LockExt,
    test_support::{unique_dir, write_program},
};

/// Prints the `.view` file beside the first KUBECONFIG entry, as `kubectl config view` would.
/// A pod action (exec, logs, port-forward) stays up like the real one.
const FAKE_KUBECTL: &str = "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in exec|logs|port-forward) exec sleep 60;; esac; done\nfirst=\"${KUBECONFIG%%:*}\"\ncat \"$first.view\"\n";

const VIEW: &str = r#"{"kind":"Config","clusters":[{"name":"c","cluster":{}}],"users":[{"name":"u","user":{}}],
    "contexts":[{"name":"dev","context":{"cluster":"c","user":"u","namespace":"team-a"}},
                {"name":"staging","context":{"cluster":"c","user":"u"}},
                {"name":"live","context":{"cluster":"c","user":"u","namespace":"payments"}}],
    "current-context":"dev"}"#;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// A runtime with the stand-in kubectl, and `live` labelled prod (protected) in memory.
fn rt(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = unique_dir(&format!("kube-place-unit-{name}"));
    std::fs::create_dir_all(d.join("state")).unwrap();
    write_program(&d.join("kubectl"), FAKE_KUBECTL);
    std::fs::write(d.join("merged.yaml"), "not read by the stand-in").unwrap();
    std::fs::write(d.join("merged.yaml.view"), VIEW).unwrap();
    let r = Runtime::with_state(Some(d.join("state").join("layout.json")));
    for (key, value) in [
        ("kube.kubectl_path", d.join("kubectl")),
        ("kube.kubeconfig", d.join("merged.yaml")),
    ] {
        ok(
            &r,
            "settings.set",
            json!({"key": key, "value": value.to_str().unwrap()}),
        );
    }
    *r.sx.environments.locked() = BTreeMap::from([(
        "prod".to_owned(),
        Spec {
            contexts: Some(vec!["live".into()]),
            ..Spec::default()
        },
    )]);
    (r, d)
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn run(r: &Arc<Runtime>, session: &str, cmd: &str, tag: &str) {
    ok(
        r,
        "session.type_text",
        json!({"session": session, "text": format!("{cmd}; echo {tag}''-DONE\n")}),
    );
    wait_for(tag, || {
        ok(r, "session.read", json!({"session": session}))["text"]
            .as_str()
            .is_some_and(|t| t.contains(&format!("{tag}-DONE")))
    });
}

/// A pane opened on `context`, at its prompt.
fn open(r: &Arc<Runtime>, context: &str) -> Value {
    ok(r, "pane.new", json!({"argv": []}));
    let pane = ok(
        r,
        "kube.open_pane",
        json!({"context": context, "tab": true}),
    );
    run(
        r,
        pane["session"].as_str().unwrap(),
        "true",
        &format!("UP{}", context.to_uppercase()),
    );
    // The last line is printed a moment before the prompt is back; until then the place is not
    // known, by design.
    wait_for("the prompt", || place(r, &pane) == json!(context));
    pane
}

fn front_text(pane: &Value) -> String {
    std::fs::read_to_string(pane["kubeconfig_front"].as_str().unwrap()).unwrap()
}

fn place(r: &Arc<Runtime>, pane: &Value) -> Value {
    ok(r, "kube.pane_context", json!({"pane": pane["pane"]}))["context"].clone()
}

fn grant(scopes: &[&str], token: String) -> Caller {
    let mut c = Caller::full();
    c.scopes = scopes.iter().map(|s| (*s).to_owned()).collect();
    c.token = Some(token);
    c
}

fn issue(r: &Arc<Runtime>, protected: bool) -> String {
    ok(
        r,
        "token.issue",
        json!({"label": "a", "kind": "agent", "subject": "place-test",
            "scopes": ["read", "input", "control"], "ttl_secs": 600, "protected": protected}),
    )["token_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_grant_without_protected_targets_cannot_move_a_protected_pane_away() {
    let (r, _d) = rt("leave");
    let live = open(&r, "live");
    let session = live["session"].as_str().unwrap().to_owned();
    let set = |caller: Caller, context: &str| {
        with_caller(Some(caller), || {
            r.call(
                "kube.pane_set",
                json!({"pane": live["pane"], "context": context}),
            )
        })
    };
    // A CLI grant (token), an MCP grant (an allowlist of actions) and the pane's own credential.
    let cli = grant(&["read", "input", "control"], issue(&r, false));
    let mut mcp = grant(&["read", "input", "control"], issue(&r, false));
    mcp.actions = Some(vec!["kube.pane_set".into(), "session.send_text".into()]);
    let (own, _) = r
        .tokens()
        .issue_pane(
            "pane",
            "pane-session:t",
            vec!["read".into(), "input".into(), "control".into()],
            (None, None, None),
            600,
            &session,
        )
        .unwrap();
    let mut own = grant(&["read", "input", "control"], own);
    own.panes = Some(vec![live["pane"].as_str().unwrap().to_owned()]);
    own.sessions = Some(vec![session.clone()]);
    let before = front_text(&live);
    for (who, caller) in [("cli", cli), ("mcp", mcp), ("its own token", own)] {
        let e = set(caller, "dev").unwrap_err();
        // A pane's own credential reaches no context at all, so it is refused even earlier.
        let code = if who == "its own token" {
            "missing_scope"
        } else {
            "protected_target"
        };
        assert_eq!(e.code, code, "{who}: {}", e.message);
        assert_eq!(front_text(&live), before, "{who}: nothing was written");
        assert_eq!(place(&r, &live), json!("live"), "{who}");
    }
    // Reaching the handler, the pane's own credential is still refused: an agent never takes
    // its own pane off a protected place.
    let mut own = grant(&["read", "input", "control"], "own".into());
    own.panes = Some(vec![live["pane"].as_str().unwrap().to_owned()]);
    let refused = r.refuse_leaving_protected(&own, "kube.pane_set", &session);
    assert_eq!(refused.unwrap_err().code, "protected_target");
    // The same grant cannot type into that pane either, so moving it would have opened it.
    let cli = grant(&["read", "input", "control"], issue(&r, false));
    let e = with_caller(Some(cli), || {
        r.call(
            "session.send_text",
            json!({"session": session, "text": "x"}),
        )
    })
    .unwrap_err();
    assert_eq!(e.code, "protected_target");
    // A grant that includes protected targets may, and a person always may.
    let allowed = grant(&["read", "input", "control"], issue(&r, true));
    set(allowed, "dev").unwrap();
    assert_eq!(place(&r, &live), json!("dev"));
    ok(
        &r,
        "kube.pane_set",
        json!({"pane": live["pane"], "context": "live"}),
    );
    ok(
        &r,
        "kube.pane_set",
        json!({"pane": live["pane"], "context": "staging"}),
    );
    assert_eq!(place(&r, &live), json!("staging"));
    // An unprotected pane is not moved onto a protected place by a plain grant (the destination).
    let plain = grant(&["read", "input", "control"], issue(&r, false));
    let e = set(plain, "live").unwrap_err();
    assert_eq!(e.code, "protected_target");
}

#[test]
fn a_program_started_while_kubectl_listed_stops_the_write() {
    let (r, _d) = rt("between-program");
    let pane = open(&r, "dev");
    let session = pane["session"].as_str().unwrap().to_owned();
    let before = front_text(&pane);
    between::set({
        let session = session.clone();
        move |rt| {
            ok(
                rt,
                "session.type_text",
                json!({"session": session, "text": "sleep 30\n"}),
            );
            let running = rt.session(&session).unwrap();
            wait_for("the program in front", || !shell_idle(&running));
        }
    });
    let e = r
        .call(
            "kube.pane_set",
            json!({"pane": pane["pane"], "context": "staging"}),
        )
        .unwrap_err();
    assert!(
        e.message.contains("started in this pane meanwhile"),
        "{}",
        e.message
    );
    assert_eq!(front_text(&pane), before, "nothing was written");
}

#[test]
fn a_switch_made_in_the_shell_while_kubectl_listed_stops_the_write() {
    let (r, _d) = rt("between-file");
    let pane = open(&r, "dev");
    let file = PathBuf::from(pane["kubeconfig_front"].as_str().unwrap());
    let switched = "apiVersion: v1\ncontexts:\n- context:\n    cluster: c\n    namespace: team-a\n    user: u\n  name: dev\ncurrent-context: live\nkind: Config\n";
    between::set({
        let file = file.clone();
        move |_| std::fs::write(&file, switched).unwrap()
    });
    let e = r
        .call(
            "kube.pane_set",
            json!({"pane": pane["pane"], "context": "staging"}),
        )
        .unwrap_err();
    assert!(e.message.contains("changed meanwhile"), "{}", e.message);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), switched);
    assert_eq!(
        r.kube_live_context(pane["session"].as_str().unwrap()),
        Some(Some("live".to_owned())),
        "where the shell put it"
    );
}

#[test]
fn a_background_or_stopped_job_keeps_its_cluster_so_the_pane_is_not_moved() {
    let (r, _d) = rt("jobs");
    let pane = open(&r, "dev");
    let session = pane["session"].as_str().unwrap();
    if crate::activity::process_rows().is_none() {
        crate::test_support::skipped("no process table (ps) in this sandbox");
        return;
    }
    // `run` adds `; echo ...`: bash refuses `&;`, so the job ends with a command of its own.
    run(&r, session, "sleep 40 & true", "BG");
    let before = front_text(&pane);
    let e = r
        .call(
            "kube.pane_set",
            json!({"pane": pane["pane"], "context": "staging"}),
        )
        .unwrap_err();
    assert!(e.message.contains("background job"), "{}", e.message);
    assert_eq!(front_text(&pane), before);
    // Once it is gone the pane moves again.
    run(&r, session, "kill %1; wait", "GONE");
    wait_for("the job to leave the table", || {
        r.call(
            "kube.pane_set",
            json!({"pane": pane["pane"], "context": "staging"}),
        )
        .is_ok()
    });
    assert_eq!(place(&r, &pane), json!("staging"));
}

#[test]
fn a_label_given_later_protects_running_pod_panes_of_every_kind() {
    let (r, _d) = rt("jobs-label");
    *r.sx.environments.locked() = BTreeMap::new();
    ok(&r, "pane.new", json!({"argv": []}));
    let mut sessions = Vec::new();
    for (method, params) in [
        (
            "kube.exec_pane",
            json!({"context": "live", "pod": "web-1", "tab": true}),
        ),
        (
            "kube.logs_pane",
            json!({"context": "live", "pod": "web-1", "tab": true}),
        ),
        (
            "kube.port_forward",
            json!({"context": "live", "target": "pod/web-1", "ports": ["8080:80"], "tab": true}),
        ),
    ] {
        let made = ok(&r, method, params);
        sessions.push((method, made["session"].as_str().unwrap().to_owned()));
    }
    for (kind, session) in &sessions {
        assert!(r.session_protection(session).is_none(), "{kind}: not yet");
    }
    // The label is given afterwards: it reaches the panes already running.
    *r.sx.environments.locked() = BTreeMap::from([(
        "prod".to_owned(),
        Spec {
            contexts: Some(vec!["live".into()]),
            ..Spec::default()
        },
    )]);
    let plain = grant(&["read", "input", "control"], issue(&r, false));
    for (kind, session) in &sessions {
        assert_eq!(
            r.session_protection(session).map(|v| v["name"].clone()),
            Some(json!("prod")),
            "{kind}"
        );
        assert_eq!(
            r.session_environment(session).as_deref(),
            Some("prod"),
            "{kind}"
        );
        let e = with_caller(Some(plain.clone()), || {
            r.call(
                "session.send_text",
                json!({"session": session, "text": "x"}),
            )
        })
        .unwrap_err();
        assert_eq!(e.code, "protected_target", "{kind}");
    }
    // And it goes again when the label goes.
    *r.sx.environments.locked() = BTreeMap::new();
    for (kind, session) in &sessions {
        assert!(
            r.session_protection(session).is_none(),
            "{kind}: label gone"
        );
    }
}

#[test]
fn a_quoted_context_name_is_decoded_as_yaml_does_or_not_known() {
    let with = |current: &str| {
        selected(&format!(
            "apiVersion: v1\ncontexts:\n- context:\n    cluster: c\n    namespace: 'it''s'\n    user: u\n  name: {current}\ncurrent-context: {current}\nkind: Config\n"
        ))
    };
    let name = |c: &str| with(c).map(|(c, _)| c);
    assert_eq!(name("plain"), Some("plain".into()));
    assert_eq!(name("\"prod\""), Some("prod".into()));
    assert_eq!(name("'prod'"), Some("prod".into()));
    assert_eq!(name("'team''s prod'"), Some("team's prod".into()));
    assert_eq!(name(r#""a \"b\" c""#), Some("a \"b\" c".into()));
    assert_eq!(name(r#""a\\b""#), Some("a\\b".into()));
    assert_eq!(name(r#""tab\there""#), Some("tab\there".into()));
    assert_eq!(name(r#""\u00e9t\xe9""#), Some("été".into()));
    assert_eq!(name("prod # the live one"), Some("prod".into()));
    // The namespace of the entry is decoded the same way.
    assert_eq!(with("dev").unwrap().1.as_deref(), Some("it's"));
    // What cannot be decoded exactly is not guessed: the place is not known.
    for bad in [
        r#""unterminated"#,
        r#""bad \q escape""#,
        "'open",
        "*anchor",
        "|",
        r#""x" junk"#,
    ] {
        assert_eq!(name(bad), None, "{bad}");
    }
}
