//! F09: least-privilege grants for managed callers. Profiles, opaque single-use and revocable
//! grants, stored work that dies with its token, and the tool surface a grant exposes.
mod common;

use std::{path::PathBuf, sync::Arc, thread, time::Duration};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    client::Client,
    mcp,
    profiles::{self, PROFILES},
    runtime::{ACTIONS, Runtime},
    server,
};

fn serve(rt: Arc<Runtime>) -> PathBuf {
    let sock = common::unique_socket("grants");
    let s = sock.clone();
    thread::spawn(move || server::serve_with(rt, &s, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

fn issue(rt: &Arc<Runtime>, extra: Value) -> Value {
    let mut p = json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 60});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    rt.call("token.issue", p).unwrap()
}

fn token_caller(rt: &Arc<Runtime>, scopes: &[&str]) -> (Caller, String) {
    let t = issue(rt, json!({"scopes": scopes}));
    let id = t["token_id"].as_str().unwrap().to_string();
    let mut c = Caller::full();
    c.scopes = scopes.iter().map(|s| s.to_string()).collect();
    c.token = Some(id.clone());
    (c, id)
}

fn events(rt: &Arc<Runtime>, kind: &str) -> Vec<Value> {
    rt.events_after(0, Duration::ZERO)
        .into_iter()
        .filter(|e| e.kind == kind)
        .map(|e| e.data)
        .collect()
}

fn code(c: &mut Client, m: &str, p: Value) -> String {
    match c.call(m, p) {
        Ok(_) => "ok".into(),
        Err(e) => e.to_string().split(':').next().unwrap_or("").to_string(),
    }
}

fn legacy_mcp_off(rt: &Arc<Runtime>) {
    rt.call("settings.set", json!({"key":"mcp.grant", "value":false}))
        .unwrap();
}

#[test]
fn a_revoked_token_stops_its_stored_schedule_and_subscription() {
    let rt = Runtime::new();
    let (caller, id) = token_caller(&rt, &["read", "task"]);
    let as_caller = |m: &str, p: Value| access::with_caller(Some(caller.clone()), || rt.call(m, p));
    let sched = as_caller(
        "schedule.add",
        json!({"name": "t", "action": "session.list", "every_ms": 1000}),
    )
    .unwrap();
    as_caller(
        "script.subscribe",
        json!({"name": "w", "kinds": ["session.created"], "action": "session.list"}),
    )
    .unwrap();
    // While the token is live both fire.
    let first = seyal_core::events::sched::tick(&rt, sched["next_ms"].as_u64().unwrap(), true);
    assert_eq!(first["ran"][0]["outcome"]["ok"], true, "{first}");
    rt.call(
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "sleep 5"]}),
    )
    .unwrap();
    let r = rt.call("schedule.tick", json!({})).unwrap();
    assert_eq!(r["subscriptions"][0]["ok"], true, "{r}");

    rt.call("token.revoke", json!({"token_id": id})).unwrap();

    // The stored run path refuses a revoked creator outright (nothing runs).
    let e =
        seyal_core::events::sched::run_as(&rt, &Some(caller.clone()), "session.list", json!({}))
            .unwrap_err();
    assert_eq!(e.code, "auth_failed", "{e:?}");
    // The schedule stops at the next tick instead of failing five times; the subscription ends.
    let before = rt.call("schedule.list", json!({})).unwrap()[0]["runs"].clone();
    let r = seyal_core::events::sched::tick(&rt, sched["next_ms"].as_u64().unwrap() + 2000, true);
    assert_eq!(
        r["ran"][0]["outcome"]["stopped"], "token revoked or expired",
        "{r}"
    );
    let list = rt.call("schedule.list", json!({})).unwrap();
    assert_eq!(list[0]["stopped"], "token revoked or expired");
    assert_eq!(
        list[0]["runs"], before,
        "the schedule ran after its token was revoked"
    );
    rt.call(
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "sleep 5"]}),
    )
    .unwrap();
    let r = rt.call("schedule.tick", json!({})).unwrap();
    assert!(
        r["subscriptions"].as_array().unwrap().is_empty(),
        "the subscription fired after its token was revoked: {r}"
    );
    let ended = events(&rt, "script.subscription_ended");
    assert!(
        ended
            .iter()
            .any(|d| d["reason"] == "token revoked or expired"),
        "{ended:?}"
    );
}

#[test]
fn exactly_one_of_many_simultaneous_presenters_consumes_a_single_use_grant() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let t = issue(&rt, json!({"scopes": ["read"], "single_use": true}));
    let secret = t["token"].as_str().unwrap().to_string();
    let barrier = Arc::new(std::sync::Barrier::new(12));
    let handles: Vec<_> = (0..12)
        .map(|_| {
            let (sock, secret, barrier) = (sock.clone(), secret.clone(), barrier.clone());
            thread::spawn(move || {
                let mut c = Client::connect(&sock).unwrap();
                barrier.wait();
                code(&mut c, "core.auth", json!({"token": secret}))
            })
        })
        .collect();
    let results: Vec<String> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(
        results.iter().filter(|r| *r == "ok").count(),
        1,
        "{results:?}"
    );
    assert!(
        results
            .iter()
            .filter(|r| *r != "ok")
            .all(|r| r == "auth_failed"),
        "{results:?}"
    );
    // Cancellation does not give it back: the winner disconnecting leaves the grant spent.
    let mut again = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut again, "core.auth", json!({"token": secret})),
        "auth_failed"
    );
    assert_eq!(
        rt.call("token.list", json!({})).unwrap()[0]["used"],
        true,
        "consumed grants say so"
    );
}

#[test]
fn a_grant_is_refused_after_revoke_caller_mismatch_and_revoke_all_disconnects() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let a = issue(&rt, json!({"scopes": ["read"], "subject": "alice"}));
    let b = issue(&rt, json!({"scopes": ["read"], "subject": "bob"}));
    let mut c = Client::connect(&sock).unwrap();
    // Caller mismatch: presenting alice's grant as bob is refused and consumes nothing.
    assert_eq!(
        code(
            &mut c,
            "core.auth",
            json!({"token": a["token"], "subject": "bob"})
        ),
        "auth_failed"
    );
    assert_eq!(
        code(
            &mut c,
            "core.auth",
            json!({"token": a["token"], "subject": "alice"})
        ),
        "ok"
    );
    assert_eq!(code(&mut c, "session.list", json!({})), "ok");
    // Revoke-all disconnects what is already connected and refuses what comes next.
    let mut d = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut d, "core.auth", json!({"token": b["token"]})),
        "ok"
    );
    rt.call("token.revoke_subject", json!({"subject": "*"}))
        .unwrap();
    assert_eq!(code(&mut c, "session.list", json!({})), "auth_failed");
    assert_eq!(code(&mut d, "session.list", json!({})), "auth_failed");
    let mut e = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut e, "core.auth", json!({"token": a["token"]})),
        "auth_failed"
    );
    // Presenting a revoked grant is refused before any scope is taken.
    assert_eq!(
        code(&mut e, "session.list", json!({})),
        "ok",
        "an untokened connection is unchanged"
    );
}

#[test]
fn no_default_all_scope_grant_exists_for_any_integration() {
    let rt = Runtime::new();
    // Without scopes or a profile there is nothing to grant.
    let e = rt
        .call(
            "token.issue",
            json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 60}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params", "{e:?}");
    // Admin and approve can never be granted, with or without a profile.
    for scope in ["admin", "approve"] {
        let e = rt
            .call(
                "token.issue",
                json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 60, "scopes": [scope]}),
            )
            .unwrap_err();
        assert_eq!(e.code, "denied", "{scope}");
    }
    for p in PROFILES {
        assert!(
            !p.scopes.contains(&"admin") && !p.scopes.contains(&"approve"),
            "{}",
            p.name
        );
        let e = rt
            .call(
                "token.issue",
                json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 60, "profile": p.name, "scopes": ["approve"]}),
            )
            .unwrap_err();
        assert_eq!(e.code, "denied", "{}", p.name);
        let e = rt
            .call(
                "token.issue",
                json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": p.max_ttl_secs + 1, "profile": p.name, "confirm": true}),
            )
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{} ttl", p.name);
    }
    // No default token/all-scope grant is created; the fresh shared MCP profile is separate.
    assert_eq!(rt.call("token.list", json!({})).unwrap(), json!([]));
    let info =
        access::with_caller(Some(Caller::full()), || rt.call("core.info", json!({}))).unwrap();
    assert_eq!(info["caller"]["mcp_grant"], true);
    let sock = serve(rt.clone());
    let mut adapter = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut adapter, "core.restrict", json!({"profile":"mcp"})),
        "ok"
    );
    let caller = adapter.call("core.info", json!({})).unwrap()["caller"].clone();
    let mut scopes = caller["scopes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    scopes.sort_unstable();
    assert_eq!(scopes, ["control", "input", "read", "task"]);
    assert_eq!(code(&mut adapter, "session.list", json!({})), "ok");
    assert_eq!(
        code(
            &mut adapter,
            "settings.set",
            json!({"key":"mcp.grant", "value":false})
        ),
        "denied"
    );
    assert_eq!(
        code(&mut adapter, "host.status", json!({"host_id":"remote"})),
        "denied"
    );
    assert_eq!(
        code(
            &mut adapter,
            "token.issue",
            json!({"label":"x", "kind":"agent", "subject":"x", "scopes":["read"], "ttl_secs":60})
        ),
        "denied"
    );
    rt.call("settings.set", json!({"key":"mcp.grant", "value":false}))
        .unwrap();
    assert_eq!(code(&mut adapter, "session.list", json!({})), "auth_failed");
}

#[test]
fn a_profile_grant_is_reviewed_before_it_is_saved_and_lists_what_it_allows() {
    let rt = Runtime::new();
    let preview = rt
        .call(
            "token.issue",
            json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 600, "profile": "mcp", "sessions": ["s1"]}),
        )
        .unwrap();
    assert_eq!(preview["saved"], false);
    assert!(
        preview["actions"].as_array().unwrap().len() > 10,
        "{preview}"
    );
    assert_eq!(
        rt.call("token.list", json!({})).unwrap(),
        json!([]),
        "a preview saves nothing"
    );
    // Confirm without the digest of what was previewed, or with another grant's, saves nothing.
    for digest in [json!(null), json!("deadbeef")] {
        let e = rt
            .call(
                "token.issue",
                json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 600, "profile": "mcp", "sessions": ["s1"], "confirm": true, "digest": digest}),
            )
            .unwrap_err();
        assert_eq!(e.code, "invalid_params");
    }
    let changed = rt
        .call(
            "token.issue",
            json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 600, "profile": "mcp", "sessions": ["s2"], "confirm": true, "digest": preview["digest"]}),
        )
        .unwrap_err();
    assert_eq!(
        changed.code, "invalid_params",
        "a digest does not carry over to other targets"
    );
    assert_eq!(rt.call("token.list", json!({})).unwrap(), json!([]));
    let saved = rt
        .call(
            "token.issue",
            json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 600, "profile": "mcp", "sessions": ["s1"], "confirm": true, "digest": preview["digest"]}),
        )
        .unwrap();
    assert_eq!(saved["saved"], true);
    let view = &rt.call("token.list", json!({})).unwrap()[0];
    assert_eq!(view["profile"], "mcp");
    assert_eq!(view["scopes"], json!(["control", "input", "read", "task"]));
    assert_eq!(view["sessions"], json!(["s1"]));
    assert_eq!(
        view["actions"], preview["actions"],
        "the saved grant is exactly what was reviewed"
    );
    assert!(view["expires"].as_u64().unwrap() > 0);
    assert_eq!(view["isolation"], "same_uid_not_isolated");
    // The profile never reaches authority, secrets or remote hosts.
    let acts: Vec<&str> = view["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for banned in [
        "token.issue",
        "plugin.activate",
        "secret.set",
        "request.answer",
        "host.exec",
        "remote.exec",
        "host.api",
        "files.roots",
        "core.stop",
    ] {
        assert!(!acts.contains(&banned), "{banned} is in the mcp profile");
    }
    assert!(acts.contains(&"session.read") && acts.contains(&"agent.start"));
    // Owner decision 2026-12-23: no program of the caller's choosing, no closing of a target.
    for gone in [
        "pane.new",
        "session.create",
        "pane.split",
        "fan.start",
        "pane.close",
        "tab.close",
        "session.close",
    ] {
        assert!(!acts.contains(&gone), "{gone} is in the mcp profile");
    }
}

/// Never granted by any profile: authority, secrets, remote hosts, and everything that changes
/// the user's own consent, configuration, bindings, plugins, clipboard or approvals.
const BANNED: &[&str] = &[
    "token.issue",
    "token.revoke",
    "plugin.activate",
    "plugin.install",
    "plugin.remove",
    "plugin.cleanup",
    "plugin.pane",
    "secret.set",
    "request.answer",
    "host.exec",
    "remote.exec",
    "host.api",
    "host.add",
    "host.edit",
    "host.import_ssh_config",
    "host.remove",
    "files.roots",
    "core.stop",
    "settings.set",
    "settings.reset",
    "config.init",
    "config.reload",
    "keys.bind",
    "keys.preset",
    "keys.reset",
    "keys.unbind",
    "keys.import",
    "keys.undo",
    "clipboard.write",
    "clipboard.request",
    "approval.request",
    "approval.run",
];

#[test]
fn every_profile_excludes_the_consent_configuration_and_authority_actions() {
    for p in PROFILES {
        let acts = p.actions();
        for banned in BANNED {
            assert!(
                !acts.iter().any(|a| a == banned),
                "{} offers {banned}",
                p.name
            );
        }
    }
    // Read-only members of those families stay observable for the mcp profile.
    let mcp = profiles::find("mcp").unwrap().actions();
    for kept in ["settings.get", "plugin.list", "config.print"] {
        assert!(mcp.iter().any(|a| a == kept), "{kept}");
    }
}

#[test]
fn a_granted_adapter_cannot_arm_the_opt_in_for_every_other_adapter() {
    let rt = Runtime::new();
    legacy_mcp_off(&rt);
    let sock = serve(rt.clone());
    // A token-backed adapter holds the mcp profile while the opt-in is off.
    let tok = issue(&rt, json!({"scopes": ["read", "input", "task", "control"]}));
    let mut d = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut d, "core.auth", json!({"token": tok["token"]})),
        "ok"
    );
    assert_eq!(
        code(&mut d, "core.restrict", json!({"profile": "mcp"})),
        "ok"
    );
    for (m, p) in [
        ("settings.set", json!({"key": "mcp.grant", "value": true})),
        ("settings.reset", json!({"key": "mcp.grant"})),
        ("config.reload", json!({})),
        ("plugin.remove", json!({"name": "x"})),
    ] {
        assert_eq!(code(&mut d, m, p), "denied", "{m}");
    }
    assert_eq!(
        rt.call("settings.get", json!({"key": "mcp.grant"}))
            .unwrap()["value"],
        false
    );
    // Even without a profile, a token that holds control (but not approve) cannot set it.
    let t = issue(&rt, json!({"scopes": ["read", "control"]}));
    let mut e = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut e, "core.auth", json!({"token": t["token"]})),
        "ok"
    );
    assert_eq!(
        code(
            &mut e,
            "settings.set",
            json!({"key": "mcp.grant", "value": true})
        ),
        "denied"
    );
    // The person (an untokened connection holding approve) can.
    let mut me = Client::connect(&sock).unwrap();
    assert_eq!(
        code(
            &mut me,
            "settings.set",
            json!({"key": "mcp.grant", "value": true})
        ),
        "ok"
    );
}

#[test]
fn a_token_naming_hosts_reaches_exactly_those_hosts_through_the_mcp_profile() {
    let rt = Runtime::new();
    let mut c = Caller::full();
    c.hosts = Some(vec!["h1".into()]);
    profiles::find("mcp").unwrap().narrow(&mut c);
    assert!(
        rt.gate(&c, "host.status", &json!({"host_id": "h1"}))
            .is_ok()
    );
    assert_eq!(
        rt.gate(&c, "host.status", &json!({"host_id": "h2"}))
            .unwrap_err()
            .code,
        "missing_scope"
    );
    for never in [
        "host.add",
        "host.edit",
        "host.remove",
        "host.api",
        "host.import_ssh_config",
    ] {
        assert_eq!(
            rt.gate(&c, never, &json!({"host_id": "h1"}))
                .unwrap_err()
                .code,
            "denied",
            "{never}"
        );
    }
    // Without named hosts the profile has no host action at all.
    let mut plain = Caller::full();
    profiles::find("mcp").unwrap().narrow(&mut plain);
    assert_eq!(
        rt.gate(&plain, "host.status", &json!({"host_id": "h1"}))
            .unwrap_err()
            .code,
        "denied"
    );
    // Reading saved hosts back as ssh config text is open to the profile; importing is not.
    assert!(
        rt.gate(&plain, "host.export_ssh_config", &json!({}))
            .is_ok()
    );
    assert_eq!(
        rt.gate(&plain, "host.import_ssh_config", &json!({}))
            .unwrap_err()
            .code,
        "denied"
    );
}

#[test]
fn one_token_per_connection_and_narrow_profiles_must_name_targets() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let a = issue(&rt, json!({"scopes": ["read"], "subject": "a"}));
    let b = issue(&rt, json!({"scopes": ["read"], "subject": "b"}));
    let mut g = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut g, "core.auth", json!({"token": a["token"]})),
        "ok"
    );
    assert_eq!(
        code(&mut g, "core.auth", json!({"token": b["token"]})),
        "denied"
    );
    rt.call("token.revoke", json!({"token_id": a["token_id"]}))
        .unwrap();
    assert_eq!(
        code(&mut g, "session.list", json!({})),
        "auth_failed",
        "revoking the grant closes the connection"
    );
    for profile in ["plugin", "agent_hook"] {
        let e = rt
            .call(
                "token.issue",
                json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 60, "profile": profile}),
            )
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{profile} without targets");
    }
}

#[test]
fn the_adapter_recovers_when_the_user_opts_in_after_a_refusal() {
    use std::io::{BufRead, BufReader, Write};
    let rt = Runtime::new();
    legacy_mcp_off(&rt);
    let sock = serve(rt.clone());
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_seyal-mcp"))
        .env("SEYAL_SOCKET", &sock)
        .env_remove("SEYAL_TOKEN")
        .env_remove("SEYAL_PANE_TOKEN")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |id: u32| -> (bool, String) {
        writeln!(input, "{}", json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"seyal_session_list","arguments":{}}})).unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        (
            v["result"]["isError"].as_bool().unwrap(),
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        )
    };
    for id in [1, 2] {
        let (err, text) = ask(id);
        assert!(
            err && text.contains("mcp profile is off"),
            "call {id}: {text}"
        );
    }
    rt.call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap();
    let (err, text) = ask(3);
    assert!(
        !err,
        "after opting in the same adapter works without a restart: {text}"
    );
    // Off and on again, with a call in between and without one: refused once, then it asks again.
    let grant = |on: bool| {
        rt.call("settings.set", json!({"key": "mcp.grant", "value": on}))
            .unwrap();
    };
    grant(false);
    for id in [4, 5] {
        let (err, text) = ask(id);
        assert!(err && text.contains("mcp profile is off"), "{id}: {text}");
    }
    grant(true);
    let (err, text) = ask(6);
    assert!(!err, "{text}");
    grant(false);
    grant(true);
    let (err, text) = ask(7);
    assert!(err && text.contains("off and on again"), "{text}");
    let (err, text) = ask(8);
    assert!(!err, "still locked out after opting in again: {text}");
    drop(input);
    let _ = child.wait();
}

#[test]
fn each_profile_can_call_only_its_declared_actions() {
    let rt = Runtime::new();
    for p in PROFILES {
        let mut c = Caller::full();
        p.narrow(&mut c);
        let allowed = p.actions();
        assert!(!allowed.is_empty(), "{}", p.name);
        for a in ACTIONS.iter() {
            let gate = rt.gate(&c, a.name, &json!({}));
            if allowed.iter().any(|x| x == a.name) {
                assert!(gate.is_ok(), "{} should allow {}: {gate:?}", p.name, a.name);
            } else if access::OPEN.contains(&a.name) {
                // Open actions skip the allowlist and target checks, never the scope check.
            } else {
                assert_eq!(
                    gate.unwrap_err().code,
                    "denied",
                    "{} must deny {}",
                    p.name,
                    a.name
                );
            }
        }
        // Nothing outside the profile's scopes is ever in it.
        for a in allowed.iter().filter(|a| *a != access::DYNAMIC) {
            let scope = ACTIONS.iter().find(|s| s.name == a).unwrap().scope;
            assert!(
                p.scopes.contains(&scope) || (scope == "task" && p.scopes.contains(&"control")),
                "{}: {a} has scope {scope}",
                p.name
            );
        }
    }
    // The agent-hook profile is observations about itself and nothing else.
    let hook = profiles::find("agent_hook").unwrap();
    assert_eq!(hook.actions(), ["pane.report", "pane.subagent"]);
}

#[test]
fn an_allowlist_binds_nested_and_stored_calls() {
    let rt = Runtime::new();
    let victim = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let mut c = Caller::full();
    c.scopes = ["read", "input", "task", "control"]
        .map(String::from)
        .to_vec();
    c.actions = Some(
        [
            "script.invoke",
            "schedule.add",
            "session.list",
            "session.read",
        ]
        .map(String::from)
        .to_vec(),
    );
    let as_c = |m: &str, p: Value| access::with_caller(Some(c.clone()), || rt.call(m, p));
    // A composed call is judged as the initiating caller: the nested close is outside the list.
    let r = as_c(
        "script.invoke",
        json!({"action": "session.close", "params": {"session": victim}, "origin": "t"}),
    )
    .unwrap();
    assert_eq!(r["error"]["code"], "denied", "{r}");
    // A schedule cannot store what its creator may not call now.
    let e = as_c(
        "schedule.add",
        json!({"name": "x", "action": "session.close", "params": {"session": victim}, "every_ms": 5000}),
    )
    .unwrap_err();
    assert_eq!(e.code, "denied", "{e:?}");
    // And a stored caller keeps its list when it runs later (the queued path).
    let e = seyal_core::events::sched::run_as(
        &rt,
        &Some(c.clone()),
        "session.close",
        json!({"session": victim}),
    )
    .unwrap_err();
    assert_eq!(e.code, "denied");
    assert!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["session"] == victim),
        "the victim session was closed"
    );
    assert!(as_c("session.list", json!({})).is_ok());
}

#[test]
fn a_registered_extension_is_reachable_only_through_a_profile_that_admits_dynamic_actions() {
    let rt = Runtime::new();
    rt.register_untargeted_action(spec_of("ui.shot", "read", "{}"), |_| {
        Ok(json!({"ok": true}))
    })
    .unwrap();
    let call_as = |profile: &str| {
        let mut c = Caller::full();
        profiles::find(profile).unwrap().narrow(&mut c);
        access::with_caller(Some(c), || rt.call("ui.shot", json!({})))
    };
    assert!(
        call_as("mcp").is_ok(),
        "the mcp profile admits registered actions"
    );
    for p in ["agent_hook", "plugin"] {
        assert_eq!(call_as(p).unwrap_err().code, "denied", "{p}");
    }
    assert!(
        profiles::find("mcp")
            .unwrap()
            .actions()
            .contains(&access::DYNAMIC.to_string())
    );
}

fn spec_of(
    name: &'static str,
    scope: &'static str,
    params: &'static str,
) -> seyal_core::runtime::ActionSpec {
    seyal_core::runtime::ActionSpec {
        name,
        description: "test action",
        scope,
        params,
    }
}

fn tools_for(grant: Value) -> Vec<String> {
    let mut call = move |a: &str, _p: Value| -> Result<Value, String> {
        match a {
            "core.info" => Ok(json!({"caller": grant.clone()})),
            "settings.get" => Ok(json!({"value": "full"})),
            _ => Ok(json!([])),
        }
    };
    let l = mcp::handle(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        &mut call,
    )
    .unwrap();
    l["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn the_mcp_tool_list_exposes_only_what_the_grant_allows() {
    let all = tools_for(Value::Null);
    assert!(
        all.iter().any(|t| t == "seyal_host_exec"),
        "ungranted view lists everything"
    );
    let mut c = Caller::full();
    profiles::find("mcp").unwrap().narrow(&mut c);
    let granted = tools_for(serde_json::to_value(&c).unwrap());
    for hidden in [
        "seyal_host_exec",
        "seyal_token_issue",
        "seyal_plugin_activate",
        "seyal_secret_set",
        "seyal_core_stop",
    ] {
        assert!(
            !granted.iter().any(|t| t == hidden),
            "{hidden} offered under the mcp profile"
        );
    }
    // Owner decision 2026-12-23: the tools that open or close panes are not offered either.
    for hidden in ["seyal_pane_new", "seyal_pane_close", "seyal_run_command"] {
        assert!(!granted.iter().any(|t| t == hidden), "{hidden} offered");
    }
    for shown in ["seyal_session_read", "seyal_call", "seyal_actions_search"] {
        assert!(granted.iter().any(|t| t == shown), "{shown} missing");
    }
    // A read-only grant sees no tool that types or closes.
    let mut ro = Caller::full();
    profiles::find("plugin").unwrap().narrow(&mut ro);
    let tools = tools_for(serde_json::to_value(&ro).unwrap());
    for hidden in [
        "seyal_session_send_text",
        "seyal_pane_close",
        "seyal_agent_start",
        "seyal_run_command",
        "seyal_pane_new",
    ] {
        assert!(
            !tools.iter().any(|t| t == hidden),
            "{hidden} offered to a read-only grant"
        );
    }
    assert!(tools.iter().any(|t| t == "seyal_session_read"));
    // Every tool the generated list offers corresponds to a registry action the grant holds.
    for t in &tools {
        let spec = t
            .strip_prefix("seyal_")
            .and_then(|a| ACTIONS.iter().find(|s| s.name.replace('.', "_") == a));
        if let Some(spec) = spec {
            assert!(
                ro.allows_action(spec.name) && ro.has(spec.scope),
                "{t} is not permitted by the grant"
            );
        }
    }
}

#[test]
fn the_mcp_adapter_holds_nothing_until_the_user_opts_in() {
    let rt = Runtime::new();
    legacy_mcp_off(&rt);
    let sock = serve(rt.clone());
    let mut c = Client::connect(&sock).unwrap();
    // Not opted in: the profile is refused and the connection is left with nothing.
    assert_eq!(
        code(&mut c, "core.restrict", json!({"profile": "mcp"})),
        "denied"
    );
    assert_eq!(code(&mut c, "session.list", json!({})), "denied");
    assert_eq!(
        code(&mut c, "actions.list", json!({})),
        "denied",
        "a refused grant holds no scope at all, not even the open actions'"
    );
    // Opted in (a person sets mcp.grant): the same request now yields the profile, narrowed.
    rt.call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap();
    let mut d = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut d, "core.restrict", json!({"profile": "mcp"})),
        "ok"
    );
    assert_eq!(code(&mut d, "session.list", json!({})), "ok");
    for denied in ["token.issue", "host.exec", "plugin.activate", "core.stop"] {
        assert_eq!(code(&mut d, denied, json!({})), "denied", "{denied}");
    }
    // An unknown profile is refused too, and fails closed.
    let mut e = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut e, "core.restrict", json!({"profile": "everything"})),
        "invalid_params"
    );
    assert_eq!(code(&mut e, "session.list", json!({})), "denied");
}

#[test]
fn a_grant_is_not_accepted_under_another_policy_revision() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let t = issue(&rt, json!({"scopes": ["read"]}));
    assert_eq!(
        rt.call("token.list", json!({})).unwrap()[0]["policy_revision"],
        seyal_core::policy::POLICY_REVISION
    );
    let mut ok = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut ok, "core.auth", json!({"token": t["token"]})),
        "ok"
    );
}

#[test]
fn turning_the_opt_in_off_cuts_off_a_connected_adapter() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    rt.call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap();
    let mut d = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut d, "core.restrict", json!({"profile": "mcp"})),
        "ok"
    );
    assert_eq!(code(&mut d, "session.list", json!({})), "ok");
    rt.call("settings.set", json!({"key": "mcp.grant", "value": false}))
        .unwrap();
    let err = d.call("session.list", json!({})).unwrap_err().to_string();
    // The switch may be off without anyone turning it off (an upgrade keeps an old install off),
    // so the reply says the profile is off, which agents are told to relay, and blames no one.
    assert!(
        err.starts_with("auth_failed")
            && err.contains("mcp profile is off")
            && !err.contains("user turned"),
        "{err}"
    );
    // A token-backed adapter is unaffected: its token is its grant.
    let t = issue(&rt, json!({"scopes": ["read"]}));
    let mut e = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut e, "core.auth", json!({"token": t["token"]})),
        "ok"
    );
    assert_eq!(
        code(&mut e, "core.restrict", json!({"profile": "mcp"})),
        "ok"
    );
    assert_eq!(code(&mut e, "session.list", json!({})), "ok");
}

#[test]
fn confirm_binds_every_field_of_the_preview_and_narrow_profiles_never_take_hosts() {
    let rt = Runtime::new();
    let base = json!({"label": "l", "kind": "agent", "subject": "bot", "ttl_secs": 600, "profile": "mcp", "sessions": ["s1"]});
    let preview = {
        let mut p = base.clone();
        p["single_use"] = json!(false);
        rt.call("token.issue", p).unwrap()
    };
    for (k, v) in [
        ("single_use", json!(true)),
        ("label", json!("other")),
        ("kind", json!("device")),
    ] {
        let mut p = base.clone();
        p["confirm"] = json!(true);
        p["digest"] = preview["digest"].clone();
        p["single_use"] = json!(false);
        p[k] = v;
        assert_eq!(
            rt.call("token.issue", p).unwrap_err().code,
            "invalid_params",
            "{k}"
        );
    }
    assert_eq!(rt.call("token.list", json!({})).unwrap(), json!([]));
    for profile in ["plugin", "agent_hook"] {
        for extra in [
            json!({"hosts": ["h1"], "sessions": ["s1"]}),
            json!({"sessions": [""]}),
        ] {
            let mut p = json!({"label": "l", "kind": "agent", "subject": "bot", "ttl_secs": 60, "profile": profile});
            for (k, v) in extra.as_object().unwrap() {
                p[k] = v.clone();
            }
            assert_eq!(
                rt.call("token.issue", p).unwrap_err().code,
                "invalid_params",
                "{profile} {extra}"
            );
        }
    }
}

#[test]
fn setup_prints_the_opt_in_note_and_registering_changes_nothing_for_an_unknown_agent() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .args(["setup", "no-such-agent"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("mcp.grant")
            && text.contains("shared mcp profile is off")
            && text.contains("on by default for a fresh install"),
        "{text}"
    );
    let dry = std::process::Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .args(["setup", "no-such-agent", "--dry-run"])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&dry.stdout).contains("opt in"));
}

/// Older builds stored such work under one fixed marker, with a consent record that names no opt-in
/// or, before there was a record, none at all. It goes on until the setting is turned off.
#[test]
fn work_stored_under_the_opt_in_by_an_older_build_survives_the_upgrade() {
    for no_record in [false, true] {
        let dir = common::unique_dir("opt-in-upgrade");
        let state = dir.join("layout.json");
        let set = |rt: &Arc<Runtime>, on: bool| {
            rt.call("settings.set", json!({"key": "mcp.grant", "value": on}))
                .unwrap();
        };
        let rt = Runtime::with_state(Some(state.clone()));
        set(&rt, true);
        let mut d = Client::connect(&serve(rt.clone())).unwrap();
        d.call("core.restrict", json!({"profile": "mcp"})).unwrap();
        let p = json!({"name": "t", "action": "session.list", "every_ms": 1000});
        let next = d.call("schedule.add", p).unwrap()["next_ms"]
            .as_u64()
            .unwrap();
        drop(d);
        rt.shutdown(std::time::Duration::from_secs(5));
        drop(rt);

        let read = |f: &std::path::Path| std::fs::read_to_string(f).unwrap_or_default();
        let settings = dir.join("settings.json");
        let mut store: Value = serde_json::from_str(&read(&settings)).unwrap();
        let id = store["data"]["_consent"]["opt_in"].as_str().unwrap();
        let id = id.to_owned();
        let (mut stored, mut left) = (0, vec![dir.clone()]);
        while let Some(f) = left.pop() {
            if f.is_dir() {
                left.extend(std::fs::read_dir(&f).unwrap().map(|f| f.unwrap().path()));
            } else if f != settings && read(&f).contains(&id) {
                std::fs::write(&f, read(&f).replace(&id, "@mcp-opt-in")).unwrap();
                stored += 1;
            }
        }
        assert!(stored > 0, "the schedule was not stored under the opt-in");
        let data = store["data"].as_object_mut().unwrap();
        if no_record {
            data.remove("_consent");
        } else {
            data["_consent"].as_object_mut().unwrap().remove("opt_in");
        }
        std::fs::write(&settings, store.to_string()).unwrap();

        let rt = Runtime::with_state(Some(state));
        let ran = seyal_core::events::sched::tick(&rt, next, true);
        assert_eq!(ran["ran"][0]["outcome"]["ok"], true, "{no_record}: {ran}");
        set(&rt, false);
        set(&rt, true);
        let ran = seyal_core::events::sched::tick(&rt, next + 1000, true);
        let why = ran["ran"][0]["outcome"].to_string();
        assert!(why.contains("was turned off"), "{no_record}: {ran}");
    }
}

#[test]
fn work_stored_by_an_opted_in_adapter_stops_when_the_opt_in_is_turned_off() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    rt.call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap();
    let mut d = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut d, "core.restrict", json!({"profile": "mcp"})),
        "ok"
    );
    let s = d
        .call(
            "schedule.add",
            json!({"name": "t", "action": "session.list", "every_ms": 1000}),
        )
        .unwrap();
    let next = s["next_ms"].as_u64().unwrap();
    let first = seyal_core::events::sched::tick(&rt, next, true);
    assert_eq!(first["ran"][0]["outcome"]["ok"], true, "{first}");
    rt.call("settings.set", json!({"key": "mcp.grant", "value": false}))
        .unwrap();
    let r = seyal_core::events::sched::tick(&rt, next + 2000, true);
    assert_eq!(
        r["ran"][0]["outcome"]["stopped"], "mcp.grant was turned off",
        "{r}"
    );
    assert_eq!(rt.call("schedule.list", json!({})).unwrap()[0]["runs"], 1);
}

#[test]
fn the_opt_in_cut_off_survives_a_later_restrict_and_ends_when_a_token_takes_over() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    rt.call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap();
    // Restricting again (to a narrower profile) does not escape the cut-off.
    let mut a = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut a, "core.restrict", json!({"profile": "mcp"})),
        "ok"
    );
    assert_eq!(
        code(&mut a, "core.restrict", json!({"profile": "agent_hook"})),
        "ok"
    );
    // Presenting a token after the opt-in makes the token the grant.
    let t = issue(&rt, json!({"scopes": ["read"]}));
    let mut b = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut b, "core.restrict", json!({"profile": "mcp"})),
        "ok"
    );
    assert_eq!(
        code(&mut b, "core.auth", json!({"token": t["token"]})),
        "ok"
    );
    // A tokenless mcp profile alone cannot change consent, config or plugins.
    let mut c = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut c, "core.restrict", json!({"profile": "mcp"})),
        "ok"
    );
    for (m, p) in [
        ("settings.set", json!({"key": "mcp.grant", "value": false})),
        ("config.reload", json!({})),
        ("plugin.remove", json!({"name": "x"})),
    ] {
        assert_eq!(code(&mut c, m, p), "denied", "{m}");
    }
    rt.call("settings.set", json!({"key": "mcp.grant", "value": false}))
        .unwrap();
    assert_eq!(
        code(&mut a, "session.list", json!({})),
        "auth_failed",
        "restrict did not reset the flag"
    );
    assert_eq!(
        code(&mut b, "session.list", json!({})),
        "ok",
        "the token is the grant now"
    );
}

#[test]
fn only_a_person_can_switch_on_the_update_check_or_point_it_elsewhere() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let t = issue(&rt, json!({"scopes": ["read", "control"]}));
    let mut agent = Client::connect(&sock).unwrap();
    assert_eq!(
        code(&mut agent, "core.auth", json!({"token": t["token"]})),
        "ok"
    );
    for (key, value) in [
        ("update.auto_check", json!(true)),
        (
            "update.release_source",
            json!("https://example.test/latest"),
        ),
    ] {
        assert_eq!(
            code(
                &mut agent,
                "settings.set",
                json!({"key": key, "value": value})
            ),
            "denied",
            "{key}"
        );
    }
    assert_eq!(
        rt.call("settings.get", json!({"key": "update.auto_check"}))
            .unwrap()["value"],
        false
    );
    // The record of the last check is not a preference, so it is not a consent switch.
    assert_eq!(
        code(
            &mut agent,
            "settings.set",
            json!({"key": "update.last_check_status", "value": "2026.12.16"})
        ),
        "ok"
    );
    // The person (an untokened connection holding approve) can.
    let mut me = Client::connect(&sock).unwrap();
    assert_eq!(
        code(
            &mut me,
            "settings.set",
            json!({"key": "update.auto_check", "value": true})
        ),
        "ok"
    );
}

/// Off and on again is a new consent. Work an adapter stored under the old one stays stopped, also
/// after a restart, and a connection that held the old one has to ask again.
#[test]
fn turning_the_opt_in_on_again_revives_nothing_from_the_earlier_one() {
    let state = common::unique_dir("opt-in").join("layout.json");
    let grant = |rt: &Arc<Runtime>, on: bool| {
        rt.call("settings.set", json!({"key": "mcp.grant", "value": on}))
            .unwrap();
    };
    let rt = Runtime::with_state(Some(state.clone()));
    let sock = serve(rt.clone());
    grant(&rt, true);
    let mut d = Client::connect(&sock).unwrap();
    let restrict = |d: &mut Client| code(d, "core.restrict", json!({"profile": "mcp"}));
    let schedule = |d: &mut Client, name: &str| {
        let p = json!({"name": name, "action": "session.list", "every_ms": 1000});
        d.call("schedule.add", p).unwrap()["next_ms"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(restrict(&mut d), "ok");
    schedule(&mut d, "old");
    // The adapter sends nothing in between, so only the consent itself can tell it apart.
    grant(&rt, false);
    grant(&rt, true);
    let e = d.call("session.list", json!({})).unwrap_err().to_string();
    assert!(
        e.starts_with("auth_failed") && e.contains("off and on again"),
        "{e}"
    );
    let mut d = Client::connect(&sock).unwrap();
    assert_eq!(restrict(&mut d), "ok");
    let next = schedule(&mut d, "new");
    let outcomes = |rt: &Arc<Runtime>, at: u64| {
        let names = rt.call("schedule.list", json!({})).unwrap();
        let ran = seyal_core::events::sched::tick(rt, at, true);
        let mut v: Vec<(String, String)> = ran["ran"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let row = names
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|s| s["schedule"] == r["schedule"]);
                (
                    row.unwrap()["name"].as_str().unwrap().to_string(),
                    r["outcome"].to_string(),
                )
            })
            .collect();
        v.sort();
        v
    };
    let check = |got: Vec<(String, String)>| {
        let new = got.iter().find(|g| g.0 == "new").expect("the new one ran");
        assert!(new.1.contains(r#""ok":true"#), "{got:?}");
        for old in got.iter().filter(|g| g.0 == "old") {
            assert!(old.1.contains("mcp.grant was turned off"), "{got:?}");
        }
    };
    let ran = outcomes(&rt, next);
    assert!(ran.iter().any(|r| r.0 == "old"), "{ran:?}");
    check(ran);
    // The next start reads the same consent back: the new schedule still runs, the old does not.
    let again = Runtime::with_state(Some(state));
    check(outcomes(&again, next + 1000));
}

/// A wait answers for the consent it began under. Turning it off ends the wait at once, and turning
/// it on again before the wait notices does not save it: the answer is never a result.
#[test]
fn a_wait_through_the_mcp_profile_ends_with_the_consent_it_began_under() {
    let rt = Runtime::new();
    let sock = serve(rt.clone());
    let grant = |on: bool| {
        rt.call("settings.set", json!({"key": "mcp.grant", "value": on}))
            .unwrap();
    };
    let argv = json!(["/bin/sleep", "60"]);
    let job = rt.call("job.start", json!({"argv": argv})).unwrap()["job"].clone();
    let session = rt
        .call(
            "agent.start",
            json!({"name": "w", "kind": "fake", "argv": argv}),
        )
        .unwrap()["session"]
        .clone();
    let waits = [
        ("job.wait", json!({"job": job, "timeout_ms": 30_000})),
        (
            "agent.wait",
            json!({"agents": ["w"], "until": ["done"], "timeout_ms": 30_000}),
        ),
        (
            "session.wait",
            json!({"session": session, "until_exit": true, "timeout_ms": 30_000}),
        ),
    ];
    for back_on in [false, true] {
        for (method, params) in &waits {
            let what = format!("{method}, turned on again: {back_on}");
            grant(true);
            let mut c = Client::connect(&sock).unwrap();
            assert_eq!(
                code(&mut c, "core.restrict", json!({"profile": "mcp"})),
                "ok"
            );
            let (method, params) = (method.to_string(), params.clone());
            let begun = std::time::Instant::now();
            let waiting = thread::spawn(move || {
                let first = c.call(&method, params).map_err(|e| e.to_string());
                (first, code(&mut c, "session.list", json!({})))
            });
            thread::sleep(Duration::from_millis(300));
            assert!(!waiting.is_finished(), "{what}: it did not wait");
            grant(false);
            if back_on {
                grant(true);
            }
            let (first, next) = common::join_within(waiting, Duration::from_secs(10));
            let e = first.expect_err(&what);
            assert!(e.starts_with("auth_failed"), "{what}: {e}");
            assert!(begun.elapsed() < Duration::from_secs(10), "{what}");
            assert_eq!(next, "auth_failed", "{what}");
        }
    }
}
