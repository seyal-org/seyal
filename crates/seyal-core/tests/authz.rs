//! F08: one typed authorization model for every action. Registry completeness, fail-closed
//! defaults, caller preservation across entry paths, approval binding, and compatibility.
mod common;

use std::{path::PathBuf, sync::Arc, thread, time::Duration};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller, Trust},
    client::Client,
    policy::{self, Compat, Effect},
    runtime::{ACTIONS, ActionSpec, Runtime},
    server,
};

fn serve(rt: Arc<Runtime>) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "az{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = d.join("core.sock");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

fn spec(name: &'static str, scope: &'static str, params: &'static str) -> ActionSpec {
    ActionSpec {
        name,
        description: "test action",
        scope,
        params,
    }
}

fn reader(sessions: &[&str]) -> Caller {
    Caller {
        trust: Trust::Managed,
        scopes: vec!["read".into()],
        sessions: Some(sessions.iter().map(|s| s.to_string()).collect()),
        panes: Some(vec![]),
        hosts: Some(vec![]),
        kube_contexts: None,
        families: None,
        actions: None,
        token: None,
        approved_for: None,
        remote_grant: None,
    }
}

fn sleeper(rt: &Arc<Runtime>) -> String {
    rt.call(
        "session.create",
        json!({"argv":["/bin/sh","-c","sleep 30"]}),
    )
    .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string()
}

fn seq(rt: &Arc<Runtime>) -> u64 {
    rt.events_after(0, Duration::ZERO)
        .last()
        .map_or(0, |e| e.seq)
}

// ---- registry: every action has one complete policy ----

#[test]
fn every_registered_action_has_a_complete_consistent_policy() {
    let problems = policy::problems(&ACTIONS);
    assert!(problems.is_empty(), "{problems:#?}");
    assert!(ACTIONS.len() > 400);
    for a in ACTIONS.iter() {
        let p = policy::of(a).unwrap_or_else(|| panic!("{} has no policy", a.name));
        assert_eq!(p.scope, a.scope, "{}", a.name);
        assert_eq!(p.target_class, access::target_class(a.name), "{}", a.name);
    }
}

#[test]
fn a_newly_registered_action_without_classification_fails_validation() {
    // Exactly what a developer adding an action and forgetting the policy table would produce.
    let mut specs: Vec<ActionSpec> = ACTIONS.to_vec();
    specs.push(spec("brand.new_action", "read", "{}"));
    let p = policy::problems(&specs);
    assert!(
        p.iter()
            .any(|m| m.starts_with("brand.new_action: no effect declared")),
        "{p:?}"
    );
    assert!(
        p.iter()
            .any(|m| m.starts_with("brand.new_action: must be exactly one of")),
        "{p:?}"
    );
    // Each missing piece of metadata is its own failure.
    for (bad, why) in [
        (spec("x.dup", "read", "{}"), "registered 2 times"),
        (spec("x.scope", "root", "{}"), "unknown scope"),
        (spec("x.params", "read", ""), "no parameter schema"),
    ] {
        let mut s = vec![bad, bad];
        s.truncate(if why.contains("2 times") { 2 } else { 1 });
        assert!(
            policy::problems(&s).iter().any(|m| m.contains(why)),
            "{why}"
        );
    }
}

#[test]
fn a_target_parameter_missing_from_the_declared_target_schema_fails_validation() {
    // session.close declares `session`; a `pane` parameter that names a target is undeclared.
    let mut specs: Vec<ActionSpec> = ACTIONS.to_vec();
    specs.retain(|s| s.name != "session.close");
    specs.push(spec("session.close", "control", "{session, pane}"));
    let p = policy::problems(&specs);
    assert!(
        p.iter()
            .any(|m| m.contains("session.close: parameter pane names a target")),
        "{p:?}"
    );
}

#[test]
fn effects_cannot_contradict_scopes() {
    for a in ACTIONS.iter() {
        let p = policy::of(a).unwrap();
        if a.scope == "read" && !access::OPEN.contains(&a.name) {
            assert_eq!(p.effect, Effect::Observe, "{}", a.name);
        }
        // An observation is safe to repeat, or one of the two that ask for or leave more each time.
        let once = matches!(a.name, "browser.pick" | "browser.screenshot");
        assert_eq!(
            p.effect == Effect::Observe && !once,
            p.idempotency == policy::Idempotency::Safe,
            "{}",
            a.name
        );
        // Delegation: what an approval or a schedule may carry never includes privilege.
        if matches!(a.scope, "admin" | "approve") {
            assert!(!p.approvable && !p.schedulable, "{}", a.name);
        }
    }
}

#[test]
fn authority_actions_are_never_delegable_to_an_approval_or_a_schedule() {
    for a in ACTIONS.iter() {
        let p = policy::of(a).unwrap();
        if p.effect == Effect::Authority {
            assert!(!p.approvable, "{}", a.name);
            // The one reviewed exception: secret.job (stored secrets by name, per-schedule approval).
            assert!(!p.schedulable || a.name == "secret.job", "{}", a.name);
        }
    }
    for n in [
        "plugin.install",
        "plugin.activate",
        "plugin.stage",
        "market.install",
        "agent.mail_grant",
        "agent.mail_policy",
        "core.auth",
        "core.restrict",
    ] {
        let p = policy::of_name(n).unwrap();
        assert_eq!(p.effect, Effect::Authority, "{n}");
        assert!(!p.approvable && !p.schedulable, "{n}");
    }
    let sj = policy::of_name("secret.job").unwrap();
    assert!(!sj.approvable && sj.schedulable, "reviewed exception");
    let rt = Runtime::new();
    let e = rt
        .call("approval.request", json!({"action": "plugin.install"}))
        .unwrap_err();
    assert_eq!(e.code, "denied");
}

// ---- fail closed ----

#[test]
fn unknown_actions_are_denied_by_default_to_every_managed_caller() {
    let rt = Runtime::new();
    for caller in [Caller::full(), reader(&[])] {
        let e = rt.gate(&caller, "nope.nothing", &json!({})).unwrap_err();
        assert_eq!(e.code, "unknown_method");
        let before = seq(&rt);
        let r = access::with_caller(Some(caller), || rt.call("nope.nothing", json!({})));
        assert_eq!(r.unwrap_err().code, "unknown_method");
        assert_eq!(seq(&rt), before);
    }
    // The embedding application reaches no more than a registered action either.
    assert_eq!(
        rt.call("nope.nothing", json!({})).unwrap_err().code,
        "unknown_method"
    );
}

#[test]
fn a_built_in_without_a_policy_has_none_and_dynamic_actions_get_a_conservative_one() {
    assert!(policy::of(&spec("brand.new_action", "read", "{}")).is_none());
    let d = policy::Policy::dynamic("control");
    assert!(d.dynamic && !d.approvable && !d.schedulable && d.effect == Effect::Execute);
    // A plugin action runs the plugin's program whatever scope it declares: never an observation.
    for scope in ["read", "input", "control"] {
        let d = policy::Policy::dynamic(scope);
        assert_eq!(d.effect, Effect::Execute);
        assert_eq!(d.idempotency, policy::Idempotency::Once);
        assert!(!d.schedulable && !d.approvable);
    }
}

// ---- trust classes ----

#[test]
fn trust_classes_are_labels_nobody_can_forge_from_the_wire_or_disk() {
    assert_eq!(access::current().trust, Trust::Embedded);
    assert_eq!(Caller::full().trust, Trust::Managed);
    for claim in ["embedded", "os_isolated", "managed", "bogus"] {
        let raw = json!({"trust": claim, "scopes": ["read"], "sessions": null, "panes": null, "hosts": null});
        // An unknown class is refused; a known one is read as managed, never as more.
        match serde_json::from_value::<Caller>(raw) {
            Ok(c) => assert_eq!(c.trust, Trust::Managed, "{claim}"),
            Err(_) => assert_eq!(claim, "bogus"),
        }
    }
    // Absent from old stored records: managed.
    let old: Caller = serde_json::from_value(
        json!({"scopes": ["read"], "sessions": null, "panes": null, "hosts": null}),
    )
    .unwrap();
    assert_eq!(old.trust, Trust::Managed);
}

#[test]
fn same_uid_is_reported_as_not_isolated_and_an_untokened_connection_holds_every_scope() {
    let rt = Runtime::new();
    let sock = serve(rt);
    let mut c = Client::connect(&sock).unwrap();
    let info = c.call("core.info", json!({})).unwrap();
    assert_eq!(info["isolation"]["same_uid"]["status"], "not_isolated");
    assert_eq!(info["isolation"]["cross_uid"]["status"], "enforced");
    assert_eq!(info["isolation"]["os_isolated_callers"], "unsupported");
    assert_eq!(
        info["isolation"]["managed_callers"],
        "same_uid_not_isolated"
    );
    // The documented limit, shown: an owner-only socket does not make this peer isolated or limited.
    assert!(c.call("token.list", json!({})).is_ok());
}

// ---- caller preserved across every entry path; denial before effects ----

fn privileged_attempts(victim: &str) -> Vec<(&'static str, Value)> {
    vec![
        ("session.close", json!({"session": victim})),
        ("session.send_text", json!({"session": victim, "text": "x"})),
        ("work.create", json!({"objective": "o", "owner": "x"})),
        ("token.issue", json!({"scopes": ["read"]})),
        ("job.start", json!({"argv": ["/bin/true"]})),
        (
            "approval.request",
            json!({"action": "session.close", "params": {"session": victim}}),
        ),
    ]
}

fn assert_no_effect(rt: &Arc<Runtime>, victim: &str, work_before: &Value, seq_before: u64) {
    let sessions = rt.call("session.list", json!({})).unwrap();
    assert!(
        sessions
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["session"] == victim)
    );
    assert_eq!(&rt.call("work.list", json!({})).unwrap(), work_before);
    assert_eq!(seq(rt), seq_before, "a denied call emitted an event");
}

#[test]
fn a_restricted_caller_stays_restricted_on_direct_queued_scheduled_and_nested_paths() {
    let rt = Runtime::new();
    let (mine, victim) = (sleeper(&rt), sleeper(&rt));
    let work = rt.call("work.list", json!({})).unwrap();
    let before = seq(&rt);
    let caller = reader(&[&mine]);

    // direct
    for (m, p) in privileged_attempts(&victim) {
        let r = access::with_caller(Some(caller.clone()), || rt.call(m, p));
        assert_eq!(r.unwrap_err().code, "denied", "direct {m}");
    }
    // queued: a pool task runs under its submitter
    let (tx, rx) = std::sync::mpsc::channel();
    let (rt2, v2) = (rt.clone(), victim.clone());
    access::with_caller(Some(caller.clone()), || {
        seyal_core::pool::submit(move || {
            let codes: Vec<String> = privileged_attempts(&v2)
                .into_iter()
                .map(|(m, p)| rt2.call(m, p).unwrap_err().code)
                .collect();
            tx.send(codes).unwrap();
        })
        .unwrap();
    });
    let codes = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(codes.iter().all(|c| c == "denied"), "queued {codes:?}");
    // scheduled: a stored creator is the caller it runs as
    for (m, p) in privileged_attempts(&victim) {
        let r = seyal_core::events::sched::run_as(&rt, &Some(caller.clone()), m, p);
        assert_eq!(r.unwrap_err().code, "denied", "scheduled {m}");
    }
    // a legacy record with no creator runs read-only
    let r =
        seyal_core::events::sched::run_as(&rt, &None, "session.close", json!({"session": victim}));
    assert_eq!(r.unwrap_err().code, "denied");
    // nested: the same caller inside another admitted call, and a thread that forgot the caller
    // becomes the embedder only by saying so (`as_embedding`), which is reviewed below.
    let r = access::with_caller(Some(caller.clone()), || {
        access::with_caller(Some(caller.clone()), || {
            rt.call("session.close", json!({"session": victim}))
        })
    });
    assert_eq!(r.unwrap_err().code, "denied");
    assert_no_effect(&rt, &victim, &work, before);
}

#[test]
fn an_undeclared_target_parameter_never_satisfies_a_target_restriction() {
    let rt = Runtime::new();
    let (mine, victim) = (sleeper(&rt), sleeper(&rt));
    let caller = Caller {
        scopes: access::ALL_SCOPES.iter().map(|s| s.to_string()).collect(),
        ..reader(&[&mine])
    };
    let before = seq(&rt);
    for p in [
        json!({"session": victim, "target": mine}),
        json!({"session": victim, "pane": mine, "sessions": [mine]}),
        json!({"session": [mine, victim]}),
        json!({"session": victim, "extra": {"session": mine}}),
    ] {
        let e = access::with_caller(Some(caller.clone()), || rt.call("session.close", p.clone()))
            .unwrap_err();
        assert!(
            e.code == "denied" || e.code == "invalid_params",
            "{p}: {}",
            e.code
        );
    }
    assert_eq!(seq(&rt), before);
    assert!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["session"] == victim)
    );
}

#[test]
fn a_helper_cannot_call_a_privileged_child_with_the_embedders_authority() {
    let rt = Runtime::new();
    let victim = sleeper(&rt);
    // Inside a restricted request, plain `call` stays restricted ...
    let caller = reader(&[]);
    let r = access::with_caller(Some(caller.clone()), || {
        let first = rt.call("session.list", json!({}));
        let child = rt.call("session.close", json!({"session": victim}));
        (first, child)
    });
    assert_eq!(r.1.unwrap_err().code, "denied");
    // ... and `as_embedding` is the single, named way out; it and the embedder identity are limited
    // to reviewed files.
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut stack = vec![src.clone()];
    let (mut widen, mut ident) = (vec![], vec![]);
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let t = std::fs::read_to_string(&p).unwrap();
                let rel = p.strip_prefix(&src).unwrap().to_string_lossy().into_owned();
                if t.contains("as_embedding(")
                    || t.contains("as_embedding_keeping_grant(")
                    || t.contains("with_caller(None")
                {
                    widen.push(rel.clone());
                }
                if t.contains("Trust::Embedded") || t.contains("Caller::embedded") {
                    ident.push(rel);
                }
            }
        }
    }
    widen.sort();
    ident.sort();
    assert_eq!(
        widen,
        [
            "access.rs",
            "agents/lifecycle.rs",
            "agents/ops.rs",
            // AGT-060: a task's own verify, close and cancel steps run as the runtime.
            "agents/task.rs",
            // F09: cancelling the work of a revoked grant is the runtime acting for itself.
            "events/sched.rs",
            "grant_work.rs",
            // CONN-012: the pane/tab/workspace creation and focus of a kube pane action are the
            // action's own steps, run after the caller was authorized for the context.
            "kube/mod.rs",
            "pane_new.rs"
        ],
        "new ambient widening needs review"
    );
    assert_eq!(
        ident,
        [
            "access.rs",
            // Only skips a refusal for the embedding application, which already holds every scope.
            "agents_api/blocked_input.rs",
            "agents_api/blocked_input_faults_tests.rs",
            "agents_api/blocked_input_tests.rs",
            "runtime/call.rs"
        ],
        "new embedder identity needs review"
    );
}

// ---- approvals ----

#[test]
fn an_approval_belongs_to_its_caller_its_exact_targets_and_one_redeemer() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let (a, b) = (sleeper(&rt), sleeper(&rt));
    let narrow = |scopes: &[&str]| {
        let mut c = Client::connect(&sock).unwrap();
        c.call("core.restrict", json!({"scopes": scopes})).unwrap();
        c
    };
    let mut agent = narrow(&["read", "task", "control"]);
    let mut human = narrow(&["read", "approve"]);
    let args = json!({"session": a});
    let r = agent
        .call(
            "approval.request",
            json!({"action": "session.close", "params": args}),
        )
        .unwrap();
    human
        .call(
            "request.answer",
            json!({"id": r["request"], "approve": true}),
        )
        .unwrap();
    let run = |c: &mut Client, params: Value| {
        c.call("approval.run", json!({"approval": r["approval"], "nonce": r["nonce"], "action": "session.close", "params": params}))
    };
    let alive = || {
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len()
    };
    // A different caller holding the nonce cannot redeem it.
    let mut other = narrow(&["read", "task"]);
    assert!(
        run(&mut other, args.clone())
            .unwrap_err()
            .to_string()
            .starts_with("denied")
    );
    // Other targets are a different operation.
    assert!(
        run(&mut agent, json!({"session": b}))
            .unwrap_err()
            .to_string()
            .starts_with("mutated")
    );
    assert_eq!(alive(), 2, "nothing changed yet");
    // Another connection with identical scopes is still another connection.
    let mut twin = narrow(&["read", "task", "control"]);
    assert!(
        run(&mut twin, args.clone())
            .unwrap_err()
            .to_string()
            .starts_with("denied")
    );
    // The right connection, the right params: once, from many threads at once.
    let agent = Arc::new(std::sync::Mutex::new(agent));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (agent, id, nonce, a) = (agent.clone(), r["approval"].clone(), r["nonce"].clone(), a.clone());
            thread::spawn(move || {
                agent
                    .lock()
                    .unwrap()
                    .call("approval.run", json!({"approval": id, "nonce": nonce, "action": "session.close", "params": {"session": a}}))
                    .map_err(|e| e.to_string())
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        1,
        "{results:?}"
    );
    assert!(
        results
            .iter()
            .filter_map(|r| r.as_ref().err())
            .all(|e| e.starts_with("replay")),
        "{results:?}"
    );
    assert_eq!(alive(), 1);
}

#[test]
fn an_expired_or_replayed_approval_runs_nothing() {
    let rt = Runtime::new();
    let victim = sleeper(&rt);
    let r = rt
        .call(
            "approval.request",
            json!({"action": "session.close", "params": {"session": victim}, "ttl_ms": 200}),
        )
        .unwrap();
    // Answered before it expires: 200 ms is far longer than the call takes.
    rt.call(
        "request.answer",
        json!({"id": r["request"], "approve": true}),
    )
    .unwrap();
    assert_eq!(
        rt.call("approval.status", json!({"approval": r["approval"]}))
            .unwrap()["state"],
        "approved"
    );
    let run = || {
        rt.call("approval.run", json!({"approval": r["approval"], "nonce": r["nonce"], "action": "session.close", "params": {"session": victim}}))
    };
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while rt
        .call("approval.status", json!({"approval": r["approval"]}))
        .unwrap()["state"]
        != "expired"
    {
        assert!(std::time::Instant::now() < end, "never expired");
    }
    let e = run().unwrap_err();
    assert_eq!(e.code, "expired");
    assert!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["session"] == victim)
    );
}

// ---- registry compatibility ----

fn fixture() -> (u32, std::collections::BTreeMap<String, String>) {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/policy-snapshot.json");
    if std::env::var_os("SEYAL_UPDATE_POLICY_SNAPSHOT").is_some() {
        let v = json!({"policy_revision": policy::POLICY_REVISION, "actions": policy::snapshot()});
        std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
    }
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    (
        v["policy_revision"].as_u64().unwrap() as u32,
        serde_json::from_value(v["actions"].clone()).unwrap(),
    )
}

#[test]
fn security_relevant_registry_changes_must_bump_the_policy_revision() {
    let (rev, old) = fixture();
    let now = policy::snapshot();
    let changes = policy::diff(&old, &now);
    if changes.is_empty() {
        assert_eq!(
            rev,
            policy::POLICY_REVISION,
            "revision bumped without a registry change: update the snapshot"
        );
    } else {
        assert!(
            policy::POLICY_REVISION > rev,
            "security-relevant registry change without bumping POLICY_REVISION: {changes:?}"
        );
        panic!(
            "bump done: regenerate tests/fixtures/policy-snapshot.json with SEYAL_UPDATE_POLICY_SNAPSHOT=1 ({changes:?})"
        );
    }
}

#[test]
fn compatibility_rules_classify_added_removed_and_changed_actions() {
    let old = std::collections::BTreeMap::from([
        ("a.keep".to_string(), "scope=read".to_string()),
        ("a.scope".to_string(), "scope=read".to_string()),
        ("a.gone".to_string(), "scope=read".to_string()),
    ]);
    let new = std::collections::BTreeMap::from([
        ("a.keep".to_string(), "scope=read".to_string()),
        ("a.scope".to_string(), "scope=control".to_string()),
        ("a.new".to_string(), "scope=read".to_string()),
    ]);
    let mut d = policy::diff(&old, &new);
    d.sort();
    assert_eq!(
        d.iter().map(|(n, c)| (n.as_str(), *c)).collect::<Vec<_>>(),
        [
            ("a.gone", Compat::Removed),
            ("a.new", Compat::Added),
            ("a.scope", Compat::Changed)
        ]
    );
    // Any change to what a client may rely on changes the schema revision it can compare.
    let mut specs = ACTIONS.to_vec();
    let a = seyal_core::api_schema::build(&specs)["revision"].clone();
    specs.retain(|s| s.name != "session.close");
    assert_ne!(seyal_core::api_schema::build(&specs)["revision"], a);
}

#[test]
fn the_api_schema_publishes_every_actions_policy_and_the_policy_revision() {
    let s = seyal_core::api_schema::build(&ACTIONS);
    assert_eq!(s["policy_revision"], policy::POLICY_REVISION);
    for m in s["methods"].as_array().unwrap() {
        assert!(m["policy"]["effect"].is_string(), "{}", m["name"]);
        assert!(m["policy"]["idempotency"].is_string());
        assert!(m["policy"]["targets"].is_array());
    }
}

/// Decision on #27 (docs/security.md): a result is plain JSON for every action. `revision` does not
/// cover results, so a typed one must not appear without changing that decision, this test and the
/// hash together.
#[test]
fn every_result_is_declared_as_plain_json_and_nothing_more() {
    let rt = Runtime::new();
    rt.register_untargeted_action(
        ActionSpec {
            name: "app.echo",
            description: "an application action",
            scope: "read",
            params: "{}",
        },
        Ok,
    )
    .unwrap();
    let s = rt.call("api.schema", json!({})).unwrap();
    let methods = s["methods"].as_array().unwrap();
    assert_eq!(methods.len(), ACTIONS.len() + 1);
    assert!(methods.iter().any(|m| m["name"] == "app.echo"));
    for m in methods {
        assert_eq!(m["result"], json!({"type": "json"}), "{}", m["name"]);
    }
    assert_eq!(s["envelope"]["response"]["result"], "json");
}

// ---- embedded and daemon boundaries apply the same classification ----

#[test]
fn the_embedded_and_daemon_boundaries_deny_the_same_cases_with_the_same_codes() {
    use seyal_client::{Calls, ClientError};
    use seyal_core::embedded::Embedded;
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let (mine, victim) = (sleeper(&rt), sleeper(&rt));
    let mut daemon = seyal_client::Client::connect(&sock).unwrap();
    daemon
        .call(
            "core.restrict",
            json!({"scopes": ["read", "input"], "target": {"sessions": [mine.clone()]}}),
        )
        .unwrap();
    let mut embedded = Embedded(rt.clone());
    let caller = Caller {
        scopes: vec!["read".into(), "input".into()],
        sessions: Some(vec![mine.clone()]),
        panes: None,
        hosts: None,
        kube_contexts: None,
        families: None,
        actions: None,
        token: None,
        approved_for: None,
        remote_grant: None,
        trust: Trust::Managed,
    };
    let outcome = |r: Result<Value, ClientError>| match r {
        Ok(_) => "ok".to_string(),
        Err(ClientError::Service(e)) => e.code,
        Err(e) => format!("link: {e}"),
    };
    let cases = [
        ("nope.nothing", json!({})),
        ("session.close", json!({"session": mine})),
        ("session.send_text", json!({"session": victim, "text": "x"})),
        ("session.read", json!({"session": victim})),
        ("session.list", json!({})),
        ("work.create", json!({"objective": "o", "owner": "x"})),
        ("token.issue", json!({"scopes": ["read"]})),
        ("session.send_text", json!({"session": mine, "text": ""})),
        (
            "session.send_text",
            json!({"session": mine, "text": "x", "pane": victim}),
        ),
        ("files.list", json!({"host_id": "h1"})),
    ];
    for (m, p) in cases {
        let d = outcome(daemon.call(m, p.clone()));
        let e = outcome(access::with_caller(Some(caller.clone()), || {
            embedded.call(m, p.clone())
        }));
        assert_eq!(d, e, "{m} {p}");
    }
}

// ---- a step cannot upgrade its caller; composed paths keep the initiating caller ----

#[test]
fn keep_mac_awake_needs_control_or_a_person_approval_but_its_status_is_readable() {
    let rt = Runtime::new();
    let p = policy::of_name("power.keep_awake").unwrap();
    assert_eq!(
        (p.scope, p.effect, p.approvable),
        ("control", Effect::Execute, true)
    );
    let q = policy::of_name("power.status").unwrap();
    assert_eq!((q.scope, q.effect), ("read", Effect::Observe));
    // An agent or MCP grant without `control` is refused: it must ask through `approval.request`.
    let agent = scoped(&["read", "input", "task"]);
    let on = json!({"on": true});
    let e = rt.gate(&agent, "power.keep_awake", &on).unwrap_err();
    assert_eq!(e.code, "denied");
    assert!(rt.gate(&agent, "power.status", &json!({})).is_ok());
    // A person (every scope) acts directly, and the approval flow can carry it.
    assert!(rt.gate(&Caller::full(), "power.keep_awake", &on).is_ok());
    assert!(
        rt.gate(&scoped(&["read", "control"]), "power.keep_awake", &on)
            .is_ok()
    );
}

#[test]
fn the_real_mcp_profile_cannot_keep_the_mac_awake_and_can_read_the_status() {
    let rt = Runtime::new();
    let profile = seyal_core::profiles::find("mcp").expect("the mcp profile exists");
    let listed = profile.actions();
    assert!(
        !listed.iter().any(|a| a == "power.keep_awake"),
        "{listed:?}"
    );
    assert!(listed.iter().any(|a| a == "power.status"));
    // A caller holding every scope, narrowed by the real profile as an MCP adapter is.
    let mut mcp = Caller::full();
    profile.narrow(&mut mcp);
    let on = json!({"on": true});
    let e = rt.gate(&mcp, "power.keep_awake", &on).unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    assert!(rt.gate(&mcp, "power.status", &json!({})).is_ok());
    // Nothing was turned on, and the profile has no way to turn it on later by itself: it cannot
    // reach `approval.request` either (approvals are authority a person holds).
    assert!(
        rt.gate(
            &mcp,
            "approval.request",
            &json!({"action": "power.keep_awake", "params": on})
        )
        .is_err()
    );
    assert_eq!(rt.call("power.status", json!({})).unwrap()["on"], false);
    // The approval flow itself works for a caller that holds it: a request is made, nothing runs.
    let made = rt
        .call(
            "approval.request",
            json!({"action": "power.keep_awake", "params": {"on": true}}),
        )
        .unwrap();
    assert!(made["request"].is_string(), "{made}");
    assert_eq!(rt.call("power.status", json!({})).unwrap()["on"], false);
    // A person's direct call still works.
    assert!(rt.gate(&Caller::full(), "power.keep_awake", &on).is_ok());
}

fn scoped(scopes: &[&str]) -> Caller {
    Caller {
        trust: Trust::Managed,
        scopes: scopes.iter().map(|s| s.to_string()).collect(),
        sessions: None,
        panes: None,
        hosts: None,
        kube_contexts: None,
        families: None,
        actions: None,
        token: None,
        approved_for: None,
        remote_grant: None,
    }
}

fn add_host(rt: &Arc<Runtime>, label: &str) -> String {
    let h = rt
        .call(
            "host.add",
            json!({"label": label, "host": "example.invalid"}),
        )
        .unwrap();
    h["id"]
        .as_str()
        .or(h["host_id"].as_str())
        .unwrap()
        .to_string()
}

#[test]
fn a_nested_step_cannot_upgrade_scope_files_list_with_a_host_never_reaches_host_api() {
    let rt = Runtime::new();
    let id = add_host(&rt, "t");
    let before = seq(&rt);
    for m in ["files.list", "files.preview", "files.select", "inbox.list"] {
        let r = access::with_caller(Some(scoped(&["read"])), || {
            rt.call(
                m,
                if m == "inbox.list" {
                    json!({"hosts": [{"host_id": id.clone()}]})
                } else {
                    json!({"host_id": id, "path": "/"})
                },
            )
        });
        if m == "inbox.list" {
            // The inbox reports a host it could not read instead of failing: here, denied.
            let v = r.unwrap();
            let h = v["hosts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|h| h["host"] == id)
                .unwrap();
            assert_eq!(h["code"], "denied", "{v}");
            assert_eq!(
                v["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|i| i["kind"] != "host")
                    .count(),
                0
            );
            continue;
        }
        let e = r.unwrap_err();
        assert_eq!(e.code, "denied", "{m}: {e:?}");
        assert!(
            e.message.contains("host.api needs scope control"),
            "{m}: {}",
            e.message
        );
    }
    assert_eq!(seq(&rt), before);
}

#[test]
fn composed_paths_run_as_the_initiating_caller_flow_script_subscription_bridge_and_timer() {
    let rt = Runtime::new();
    let (mine, victim) = (sleeper(&rt), sleeper(&rt));
    let hid = add_host(&rt, "b");
    let caller = Caller {
        trust: Trust::Managed,
        scopes: ["read", "input", "task", "control"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        sessions: Some(vec![mine.clone()]),
        panes: Some(vec![]),
        hosts: Some(vec![hid.clone()]),
        kube_contexts: None,
        families: None,
        actions: None,
        token: None,
        approved_for: None,
        remote_grant: None,
    };
    let work = rt.call("work.list", json!({})).unwrap();
    let before = seq(&rt);
    let as_caller = |m: &str, p: Value| access::with_caller(Some(caller.clone()), || rt.call(m, p));
    // flow.run is untargeted: a target-restricted caller never starts one
    let step =
        json!({"steps": [{"id": "a", "action": "session.close", "params": {"session": victim}}]});
    assert_eq!(
        as_caller("flow.run", step.clone()).unwrap_err().code,
        "denied"
    );
    // the same flow for a caller with scopes only is refused before any step runs
    let e = access::with_caller(Some(scoped(&["read", "task"])), || {
        rt.call("flow.run", step)
    })
    .unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
    // script.invoke: untargeted too; and for a scope-only caller the composed call is denied
    assert_eq!(
        as_caller(
            "script.invoke",
            json!({"action": "session.read", "params": {"session": victim}, "origin": "t"})
        )
        .unwrap_err()
        .code,
        "denied"
    );
    let r = access::with_caller(Some(scoped(&["task"])), || {
        rt.call(
            "script.invoke",
            json!({"action": "session.read", "params": {"session": victim}, "origin": "t"}),
        )
    })
    .unwrap();
    assert_eq!(r["error"]["code"], "denied", "{r}");
    // remote bridge: an allowed host, but the bridged action is another caller's session; the
    // inner gate (not the bridgeable check) is what denies it
    let e = as_caller(
        "host.api",
        json!({"host_id": hid, "method": "session.close", "params": {"session": victim}}),
    )
    .unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
    assert!(e.message.contains("limited to sessions"), "{}", e.message);
    // a privileged action cannot be bridged at all: the bridgeable check refuses it first
    let e = as_caller(
        "host.api",
        json!({"host_id": hid, "method": "token.issue", "params": {}}),
    )
    .unwrap_err();
    assert_eq!(
        (
            e.code.as_str(),
            e.message.contains("cannot be sent to a remote host")
        ),
        ("unsupported", true),
        "{e:?}"
    );
    // a creator can store only what it could run now: check_action's gate is what denies (a caller
    // without a target limit reaches it; a restricted one is stopped earlier by the untargeted gate)
    let creator = scoped(&["read", "task"]);
    for (m, p) in [
        (
            "script.subscribe",
            json!({"name": "x", "kinds": ["layout.changed"], "action": "session.close", "params": {"session": victim}}),
        ),
        (
            "schedule.add",
            json!({"name": "x", "action": "session.close", "params": {"session": victim}, "every_ms": 5000}),
        ),
    ] {
        let e = access::with_caller(Some(creator.clone()), || rt.call(m, p)).unwrap_err();
        assert_eq!(e.code, "denied", "{m}");
        assert!(
            e.message.contains("session.close needs scope control"),
            "{m}: {}",
            e.message
        );
    }
    assert_eq!(seq(&rt), before, "a denial emitted an event");
    // what it may store fires: a subscription on an event and a timer both run (as their creator)
    let sub = access::with_caller(Some(creator.clone()), || {
        rt.call("script.subscribe", json!({"name": "w", "kinds": ["session.created"], "action": "session.read", "params": {"session": mine}}))
    })
    .unwrap();
    assert_ne!(sub["needs_approval"], true, "{sub}");
    let timer = access::with_caller(Some(creator), || {
        rt.call("schedule.add", json!({"name": "t", "action": "session.read", "params": {"session": mine}, "every_ms": 1000}))
    })
    .unwrap();
    let _fresh = sleeper(&rt); // the event the subscription listens for
    let r = rt.call("schedule.tick", json!({})).unwrap();
    assert_eq!(r["subscriptions"][0]["ok"], true, "{r}");
    let r = seyal_core::events::sched::tick(&rt, timer["next_ms"].as_u64().unwrap(), true);
    assert_eq!(r["ran"][0]["outcome"]["ok"], true, "{r}");
    // a stored creator runs a stored action as itself, within its reach only
    let ok = seyal_core::events::sched::run_as(
        &rt,
        &Some(caller.clone()),
        "session.read",
        json!({"session": mine}),
    );
    assert!(ok.is_ok());
    for (a, p) in [
        ("session.close", json!({"session": victim})),
        ("session.read", json!({"session": victim})),
    ] {
        let r = seyal_core::events::sched::run_as(&rt, &Some(caller.clone()), a, p);
        assert_eq!(r.unwrap_err().code, "denied", "{a}");
    }
    assert!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["session"] == victim)
    );
    assert_eq!(&rt.call("work.list", json!({})).unwrap(), &work);
}

#[test]
fn a_session_id_is_never_issued_twice_even_across_a_restart() {
    let state = common::unique_dir("hwm").join("layout.json");
    let first = Runtime::with_state(Some(state.clone()));
    let ids: Vec<String> = (0..3).map(|_| sleeper(&first)).collect();
    for id in &ids {
        first.call("session.close", json!({"session": id})).unwrap();
    }
    drop(first);
    let second = Runtime::with_state(Some(state));
    let next = sleeper(&second);
    assert!(!ids.contains(&next), "{next} was issued before ({ids:?})");
    let n = |s: &str| s[1..].parse::<u64>().unwrap();
    assert!(n(&next) > ids.iter().map(|i| n(i)).max().unwrap());
}

#[test]
fn a_session_id_mark_that_cannot_be_trusted_or_written_issues_no_ids() {
    use std::os::unix::fs::PermissionsExt;
    // corrupt: the runtime starts but creates no session until the mark is repaired
    let dir = common::unique_dir("hwm-bad");
    std::fs::write(dir.join("session-hwm"), "not a number").unwrap();
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    let e = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, "unavailable");
    assert!(e.message.contains("corrupt"), "{}", e.message);
    assert!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    // unwritable: no id is issued and no session started
    let dir = common::unique_dir("hwm-ro");
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let r = rt.call(
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(r.unwrap_err().code, "unavailable");
    assert!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    // and once writable again the next id is still fresh
    assert_eq!(sleeper(&rt), "s1");
}

#[test]
fn the_session_id_mark_is_private_like_the_rest_of_the_state() {
    use std::os::unix::fs::PermissionsExt;
    let dir = common::unique_dir("hwm-mode");
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    sleeper(&rt);
    let mark = dir.join("session-hwm");
    // Ids are reserved in blocks: the mark is the end of the block that holds s1.
    let reserved: u64 = std::fs::read_to_string(&mark)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(reserved, 16);
    assert_eq!(
        std::fs::metadata(&mark).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // no temp file is left behind
    let stray: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
        .collect();
    assert!(stray.is_empty(), "{stray:?}");
}

fn control_on(sessions: &[&str], panes: &[&str]) -> Caller {
    Caller {
        scopes: access::ALL_SCOPES.iter().map(|s| s.to_string()).collect(),
        panes: Some(panes.iter().map(|s| s.to_string()).collect()),
        ..reader(sessions)
    }
}

#[test]
fn history_restore_from_needs_the_second_session_too() {
    // AUZ-02: the second id was never checked, so one session could read another's saved history.
    let rt = Runtime::new();
    let (mine, victim) = (sleeper(&rt), sleeper(&rt));
    let c = control_on(&[&mine], &[]);
    let e = access::with_caller(Some(c.clone()), || {
        rt.call("history.restore", json!({"session": mine, "from": victim}))
    })
    .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    // Its own session, named twice or not at all, is not denied by the gate (history is simply off).
    let e = access::with_caller(Some(c), || {
        rt.call("history.restore", json!({"session": mine, "from": mine}))
    })
    .unwrap_err();
    assert_eq!(e.code, "disabled");
}

#[test]
fn a_restricted_caller_cannot_act_beyond_its_declared_panes() {
    // HNA-01, HND-04: these reach other panes, focus or tabs, so a pane-limited caller is refused
    // even when it names its own pane.
    let rt = Runtime::new();
    let c = control_on(&[], &["p1"]);
    for (m, p) in [
        ("pane.close_others", json!({"pane": "p1", "confirm": true})),
        ("pane.cycle", json!({"pane": "p1", "direction": "next"})),
        (
            "pane.focus_directional",
            json!({"pane": "p1", "direction": "left"}),
        ),
        ("pane.move", json!({"pane": "p1", "tab": "t2"})),
        ("pane.reveal", json!({"pane": "p1"})),
        ("pane.break_out", json!({"pane": "p1"})),
    ] {
        let e = rt.gate(&c, m, &p).unwrap_err();
        assert_eq!(e.code, "denied", "{m}");
    }
    // A plain pane-targeted action on its own pane is still allowed by the gate.
    rt.gate(&c, "pane.focus", &json!({"pane": "p1"})).unwrap();
}

#[test]
fn an_action_with_an_effect_beyond_its_target_is_flagged() {
    let mut specs: Vec<ActionSpec> = ACTIONS.to_vec();
    specs.retain(|s| s.name != "pane.zoom");
    specs.push(spec("pane.zoom", "control", "{pane, tab}"));
    let p = policy::problems(&specs);
    assert!(
        p.iter().any(|m| m.contains("pane.zoom: takes a tab")),
        "{p:?}"
    );
}

#[test]
fn a_restricted_caller_pastes_only_its_own_buffers_and_yank_force_needs_admin() {
    // AUZ-06
    let rt = Runtime::new();
    let mine = sleeper(&rt);
    rt.call(
        "buffer.set",
        json!({"name": "theirs", "text": "text", "owner": "alice"}),
    )
    .unwrap();
    let c = control_on(&[&mine], &[]);
    let e = access::with_caller(Some(c.clone()), || {
        rt.call("buffer.paste", json!({"name": "theirs", "session": mine}))
    })
    .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    // The unrestricted embedder still pastes it.
    rt.call("buffer.paste", json!({"name": "theirs", "session": mine}))
        .map(|_| ())
        .or_else(|e| if e.code == "denied" { Err(e) } else { Ok(()) })
        .unwrap();
    // force on a yank is admin only.
    let mut no_admin = c;
    no_admin.scopes.retain(|s| s != "admin");
    thread::sleep(Duration::from_millis(800));
    access::with_caller(Some(no_admin.clone()), || {
        rt.call("copymode.enter", json!({"session": mine}))
    })
    .unwrap();
    let e = access::with_caller(Some(no_admin), || {
        rt.call(
            "copymode.yank",
            json!({"session": mine, "name": "theirs", "force": true}),
        )
    })
    .unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    assert!(e.message.contains("admin"), "{}", e.message);
}

#[test]
fn a_request_cancel_needs_the_requester_or_approve_and_text_is_one_plain_line() {
    // HNB-07, AGT-06
    let rt = Runtime::new();
    let made = rt
        .call(
            "request.create",
            json!({"kind": "approve", "title": "pay\nnow\u{202E}x\u{200B}y", "detail": "a\u{202E}b\nc"}),
        )
        .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    let list = rt.call("request.list", json!({})).unwrap();
    let seen = list
        .as_array()
        .or_else(|| list["requests"].as_array())
        .and_then(|a| a.iter().find(|r| r["id"] == id))
        .unwrap()
        .clone();
    assert_eq!(seen["title"], "paynowxy");
    assert_eq!(seen["detail"], "ab\nc");
    let mut c = control_on(&[], &[]);
    c.scopes.retain(|s| s != "approve");
    let e =
        access::with_caller(Some(c), || rt.call("request.cancel", json!({"id": id}))).unwrap_err();
    assert_eq!(e.code, "denied", "{}", e.message);
    rt.call("request.cancel", json!({"id": id})).unwrap();
}

#[test]
fn a_secret_looking_setting_value_is_masked_when_read_back() {
    // HNC-09: settings.get and config.print are readable by every profile.
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key": "mcp.tools_allow", "value": "ghp_abcdefghijklmnopqrstuvwxyz0123"}),
    )
    .unwrap();
    let got = rt
        .call("settings.get", json!({"key": "mcp.tools_allow"}))
        .unwrap();
    assert!(!got.to_string().contains("ghp_abcdef"), "{got}");
    let printed = rt.call("config.print", json!({})).unwrap().to_string();
    assert!(!printed.contains("ghp_abcdef"), "{printed}");
}

#[test]
fn the_profile_preview_names_the_programs_it_can_run_and_the_dynamic_actions() {
    // EXT-01, ARC-04, UIX-04: the preview says what the default mcp profile really grants.
    let v = seyal_core::profiles::find("mcp").unwrap().view(false);
    let runs = v["runs_programs"].to_string();
    // EXT-01: job.start and script.exec run any argv, so the profile no longer resolves to them.
    assert!(
        !runs.contains("job.start") && !runs.contains("script.exec"),
        "{runs}"
    );
    // isolation.run runs the caller's own argv (inside a sandbox), so the profile excludes it too.
    assert!(!runs.contains("isolation.run"), "{runs}");
    let excluded = v["excluded_programs"].to_string();
    assert!(excluded.contains("job.start") && excluded.contains("isolation.run"));
    assert!(v["dynamic_actions"].as_str().unwrap().contains("@dynamic"));
    assert!(v["opt_in"].as_str().unwrap().contains("mcp.grant"));
    assert!(v["tool_list"].as_str().unwrap().contains("not what"));
}

#[test]
fn authority_actions_need_admin_or_approve_and_no_listed_action_is_unknown() {
    // AUZ-03, ARC-09: an Authority effect below admin/approve is a registry problem, and every
    // registered action is dispatched (none answers unknown_method for empty params).
    let rt = Runtime::new();
    let mut specs: Vec<ActionSpec> = ACTIONS.to_vec();
    specs.retain(|s| s.name != "token.revoke");
    specs.push(spec("token.revoke", "read", "{token_id}"));
    let p = policy::problems(&specs);
    assert!(
        p.iter()
            .any(|m| m.contains("token.revoke: changes who may do what")),
        "{p:?}"
    );
    let mut unserved = vec![];
    for a in ACTIONS.iter() {
        if matches!(a.name, "core.stop" | "session.close") {
            continue; // do not stop the runtime or depend on a session
        }
        if let Err(e) = rt.call(a.name, json!({}))
            && e.code == "unknown_method"
        {
            unserved.push(a.name);
        }
    }
    // These are answered by the connection itself (server.rs), not by `Runtime::call`.
    unserved.retain(|n| !matches!(*n, "core.restrict" | "core.auth"));
    assert!(unserved.is_empty(), "listed but not served: {unserved:?}");
}

#[test]
fn arbitrary_program_actions_need_control_and_no_profile_reaches_them() {
    // EXT-01: a caller-supplied argv is control authority, not task authority.
    for n in seyal_core::profiles::ARBITRARY_PROGRAM {
        let a = ACTIONS.iter().find(|a| a.name == *n).unwrap();
        assert_eq!(a.scope, "control", "{n}");
        for p in seyal_core::profiles::PROFILES {
            assert!(
                !p.actions_for(true).iter().any(|x| x == n),
                "{} reaches {n}",
                p.name
            );
        }
    }
    let rt = Runtime::new();
    let mut task = reader(&[]);
    task.scopes = vec!["read".into(), "input".into(), "task".into()];
    task.sessions = None;
    task.panes = None;
    task.hosts = None;
    for (n, p) in [
        ("job.start", json!({"argv": ["/bin/true"]})),
        (
            "script.exec",
            json!({"argv": ["/bin/true"], "host": "local"}),
        ),
    ] {
        let e = access::with_caller(Some(task.clone()), || rt.call(n, p.clone())).unwrap_err();
        assert_eq!(e.code, "denied", "{n}: {e:?}");
    }
}

#[test]
fn host_probes_that_log_in_with_the_users_keys_need_control() {
    // EXT-06: host.check and host.ports open an ssh login; host.status (a local probe) stays read.
    let scope = |n: &str| ACTIONS.iter().find(|a| a.name == n).unwrap().scope;
    assert_eq!(scope("host.check"), "control");
    assert_eq!(scope("host.ports"), "control");
    assert_eq!(scope("host.status"), "read");
    let rt = Runtime::new();
    let mut c = reader(&[]);
    c.sessions = None;
    c.hosts = None;
    for n in ["host.check", "host.ports"] {
        let e = access::with_caller(Some(c.clone()), || rt.call(n, json!({"host_id": "h"})))
            .unwrap_err();
        assert_eq!(e.code, "denied", "{n}: {e:?}");
    }
}
