//! `actions.search` answers `available` for the caller that asks: an action its grant refuses is
//! not offered as one it can run (#378).
mod common;

use std::{sync::Arc, thread};

use serde_json::{Map, Value, json};
use seyal_core::{
    access::{self, Caller},
    client::Client,
    profiles,
    runtime::{ACTIONS, Runtime},
    server,
};

fn ok(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    rt.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn ids(v: &str) -> Option<Vec<String>> {
    Some(vec![v.to_string()])
}

fn scoped(scopes: &[&str]) -> Caller {
    let mut c = Caller::full();
    c.scopes = scopes.iter().map(|s| s.to_string()).collect();
    c
}

fn mcp() -> Caller {
    let mut c = Caller::full();
    profiles::find("mcp").unwrap().narrow(&mut c);
    c
}

/// Every row of the search as `caller`, a page at a time.
fn rows(rt: &Arc<Runtime>, caller: &Caller, context: &Value) -> Vec<Value> {
    let mut all = vec![];
    loop {
        let p = json!({"query": "", "limit": 100, "offset": all.len(), "brief": true, "context": context});
        let page = access::with_caller(Some(caller.clone()), || ok(rt, "actions.search", p));
        let page = page["results"].as_array().unwrap().clone();
        if page.is_empty() {
            return all;
        }
        all.extend(page);
    }
}

fn row(rt: &Arc<Runtime>, caller: &Caller, name: &str) -> Value {
    rows(rt, caller, &json!({}))
        .into_iter()
        .find(|r| r["name"] == name)
        .unwrap_or_else(|| panic!("no row for {name}"))
}

/// Codes that say the grant, not the state of things, is why.
const GRANT: &[&str] = &["not_granted", "needs_scope", "outside_targets"];

fn refused_by_grant(r: &Value) -> bool {
    r["unavailable_code"]
        .as_str()
        .is_some_and(|c| GRANT.contains(&c))
}

#[test]
fn an_mcp_caller_is_not_told_it_can_run_what_its_grant_refuses() {
    let rt = Runtime::new();
    let mcp = mcp();
    for (name, p) in [
        ("power.keep_awake", json!({"on": true})),
        (
            "settings.set",
            json!({"key": "term.theme", "value": "auto"}),
        ),
    ] {
        let r = row(&rt, &mcp, name);
        assert_eq!(r["available"], false, "{r}");
        assert_eq!(r["unavailable_code"], "not_granted", "{r}");
        assert!(
            r["unavailable_reason"].as_str().unwrap().contains(name),
            "{r}"
        );
        let e = access::with_caller(Some(mcp.clone()), || rt.call(name, p)).unwrap_err();
        assert_eq!(e.code, "denied", "{name}");
        // The person at the window is offered both.
        assert_eq!(row(&rt, &Caller::full(), name)["available"], true, "{name}");
    }
    assert_eq!(row(&rt, &mcp, "power.status")["available"], true);
    // Asking only for what can run leaves them out.
    let p = json!({"query": "keep awake", "available": true});
    let found = access::with_caller(Some(mcp), || ok(&rt, "actions.search", p));
    assert!(!found.to_string().contains("power.keep_awake"), "{found}");
}

#[test]
fn the_reason_names_the_missing_scope_or_the_target_limit() {
    let rt = Runtime::new();
    let reader = scoped(&["read"]);
    let r = row(&rt, &reader, "power.keep_awake");
    assert_eq!(r["unavailable_code"], "needs_scope", "{r}");
    assert_eq!(r["unavailable_detail"], "control", "{r}");
    let mut one = scoped(&["read", "input", "task", "control"]);
    one.sessions = ids("s1");
    // Nothing in its parameters says which session it would reach, so it is denied outright.
    let r = row(&rt, &one, "power.keep_awake");
    assert_eq!(r["unavailable_code"], "outside_targets", "{r}");
    let read = |context: Value| {
        rows(&rt, &one, &context)
            .into_iter()
            .find(|r| r["name"] == "session.read")
            .unwrap()
    };
    assert_eq!(read(json!({"session": "s1"}))["available"], true);
    let other = read(json!({"session": "s2"}));
    assert_eq!(other["unavailable_code"], "outside_targets", "{other}");
}

/// The answer and the gate are separate code (the gate needs real parameters), so they are held
/// together here: for every action and several kinds of grant, `available` is what the gate says
/// when the call names targets the caller has.
#[test]
fn availability_agrees_with_the_gate_for_every_action() {
    let rt = Runtime::new();
    let tab = ok(
        &rt,
        "tab.create",
        json!({"workspace": ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"],
            "argv": ["/bin/sleep", "60"]}),
    );
    let (pane, session) = (
        tab["pane"].as_str().unwrap(),
        tab["session"].as_str().unwrap(),
    );
    let workspace = ok(&rt, "layout.get", json!({}))["model"]["workspaces"][0]["id"].clone();
    let mut pane_token = scoped(&["read", "input", "spawn"]);
    pane_token.sessions = ids(session);
    pane_token.panes = ids(pane);
    let mut pane_reader = pane_token.clone();
    pane_reader.scopes = vec!["read".into()];
    let mut one_session = scoped(&["read", "input", "task", "control"]);
    one_session.sessions = ids(session);
    let mut one_host = scoped(&["read", "input", "task", "control"]);
    one_host.hosts = ids("h1");
    let mut nowhere = scoped(&["read", "input"]);
    nowhere.sessions = Some(vec![]);
    let mut listed = scoped(access::ALL_SCOPES);
    listed.actions = Some(vec!["pane.split".into(), "session.read".into()]);
    let mut empty = scoped(&[]);
    empty.actions = Some(vec![]);
    let callers = [
        ("a person", Caller::full()),
        ("read only", scoped(&["read"])),
        ("read and task", scoped(&["read", "task"])),
        ("the mcp profile", mcp()),
        ("a pane token", pane_token),
        ("a pane token without spawn", pane_reader),
        ("one session", one_session),
        ("one host", one_host),
        ("no session", nowhere),
        ("an allowlist", listed),
        ("nothing", empty),
    ];
    // For a pane's own agent these depend on which child or task it names, so the search offers
    // them although a call that names nothing of its own is refused.
    let depends = |who: &str, name: &str| {
        who == "a pane token"
            && (name.starts_with("agent.")
                || [
                    "approval.request",
                    "approval.run",
                    "pane.close",
                    "pane.new",
                    "session.close",
                    "session.create",
                    "thread.get",
                    "thread.transcript",
                ]
                .contains(&name))
    };
    let mut wrong = vec![];
    for (who, caller) in &callers {
        if caller.scopes.is_empty() {
            continue; // Cannot call the search at all.
        }
        let seen = rows(&rt, caller, &json!({}));
        for spec in ACTIONS.iter() {
            let mut p = Map::new();
            for (param, kind) in access::target_params(spec.name) {
                let list = match kind {
                    "session" => &caller.sessions,
                    "pane" => &caller.panes,
                    _ => &caller.hosts,
                };
                let id = list.as_ref().and_then(|l| l.first().cloned());
                p.insert(param.into(), json!(id.unwrap_or_else(|| "x".into())));
            }
            if spec.name == "tab.create" {
                p.insert("workspace".into(), workspace.clone());
            }
            let gate = rt.gate(caller, spec.name, &Value::Object(p));
            let r = seen.iter().find(|r| r["name"] == spec.name).unwrap();
            let offered = !refused_by_grant(r);
            if offered != gate.is_ok() && !(offered && depends(who, spec.name)) {
                wrong.push(format!(
                    "{who}: {} offered={offered} gate={gate:?}",
                    spec.name
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_connection_narrowed_to_the_mcp_profile_gets_its_own_answer() {
    let rt = Runtime::new();
    ok(
        &rt,
        "settings.set",
        json!({"key": "mcp.grant", "value": true}),
    );
    let sock = common::unique_socket("avail");
    let (s, served) = (sock.clone(), rt.clone());
    thread::spawn(move || server::serve_with(served, &s, &[]).unwrap());
    common::wait_ready(&sock);
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.restrict", json!({"profile": "mcp"})).unwrap();
    let found = c
        .call("actions.search", json!({"query": "power.keep_awake"}))
        .unwrap();
    let r = &found["results"][0];
    assert_eq!(r["name"], "power.keep_awake");
    assert_eq!(r["available"], false, "{r}");
    assert_eq!(r["unavailable_code"], "not_granted", "{r}");
}

#[test]
fn a_pane_token_may_close_its_children_but_not_a_named_stranger() {
    let rt = Runtime::new();
    let mut c = scoped(&["read", "input", "spawn"]);
    c.sessions = ids("s1");
    c.panes = ids("p1");
    let close = |context: Value| {
        rows(&rt, &c, &context)
            .into_iter()
            .find(|r| r["name"] == "session.close")
            .unwrap()
    };
    // Which session is the open question, not the grant.
    assert_eq!(close(json!({}))["unavailable_code"], "needs_context");
    assert!(refused_by_grant(&close(json!({"session": "s2"}))));
    // A pane token must say what to run: an empty pane.new is refused, one with a program is not.
    let named = |context: Value, name: &str| {
        rows(&rt, &c, &context)
            .into_iter()
            .find(|r| r["name"] == name)
            .unwrap()
    };
    assert_eq!(
        row(&rt, &c, "pane.new")["unavailable_code"],
        "needs_context"
    );
    assert_eq!(
        named(json!({"argv": ["/bin/sh"]}), "pane.new")["available"],
        true
    );
    assert_eq!(row(&rt, &c, "agent.start")["available"], true);
}

/// What a search says about a named target is what the gate says about a call that names it.
#[test]
fn a_pane_token_is_not_offered_a_target_the_search_names_outside_its_reach() {
    let rt = Runtime::new();
    let tab = |name: &str| {
        let w = ok(&rt, "workspace.create", json!({"name": name}))["workspace"].clone();
        let t = ok(
            &rt,
            "tab.create",
            json!({"workspace": w, "argv": ["/bin/sleep", "60"]}),
        );
        (w, t["pane"].clone(), t["session"].clone())
    };
    let ((w, pane, session), (w2, pane2, _)) = (tab("mine"), tab("other"));
    let mut c = scoped(&["read", "input", "spawn"]);
    c.sessions = ids(session.as_str().unwrap());
    c.panes = ids(pane.as_str().unwrap());
    let cases = [
        ("pane.split", "pane", &pane, true),
        ("pane.split", "pane", &pane2, false),
        ("tab.create", "workspace", &w, true),
        ("tab.create", "workspace", &w2, false),
        ("pane.close", "pane", &pane2, false),
        ("agent.close", "agent", &json!("stranger"), false),
    ];
    for (action, key, target, offered) in cases {
        let context = json!({key: target});
        let gate = rt.gate(&c, action, &context);
        assert_eq!(gate.is_ok(), offered, "{action} {context}: {gate:?}");
        let r = rows(&rt, &c, &context)
            .into_iter()
            .find(|r| r["name"] == action)
            .unwrap();
        assert_eq!(!refused_by_grant(&r), offered, "{r}");
        if !offered {
            assert_eq!(r["unavailable_code"], "outside_targets", "{r}");
        }
    }
    // With nothing named, splitting is its own pane and which child to close is the call's choice.
    assert_eq!(row(&rt, &c, "pane.split")["available"], json!(false));
    assert_eq!(
        row(&rt, &c, "pane.split")["unavailable_code"],
        "needs_context"
    );
}

/// Looking up what may run, reading, waiting and a call that is refused leave no agent behind: only
/// a start or a handover that goes ahead needs the pane's own record, as the parent.
#[test]
fn only_a_start_or_handover_that_goes_ahead_registers_the_panes_agent() {
    let rt = Runtime::new();
    let w = ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"].clone();
    let t = ok(
        &rt,
        "tab.create",
        json!({"workspace": w, "argv": ["/bin/sleep", "60"]}),
    );
    let mut c = scoped(&["read", "input", "spawn"]);
    c.sessions = ids(t["session"].as_str().unwrap());
    c.panes = ids(t["pane"].as_str().unwrap());
    let agents = || ok(&rt, "agent.list", json!({})).as_array().unwrap().len();
    assert_eq!(agents(), 0);
    let me = json!(format!("pane-{}", t["pane"].as_str().unwrap()));
    for name in [&json!("stranger"), &me] {
        rows(&rt, &c, &json!({"agent": name}));
        let _ = rt.gate(&c, "agent.close", &json!({"agent": name}));
        assert_eq!(agents(), 0, "{name}");
    }
    // The name the record will get is already its own.
    rt.gate(&c, "agent.get", &json!({"agent": me})).unwrap();
    let run = |m: &str, p: Value| access::with_caller(Some(c.clone()), || rt.call(m, p));
    let start = |extra: Value| {
        let mut p = json!({"name": "kid", "kind": "fake", "argv": ["sleep", "60"]});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    for (m, p, want) in [
        ("agent.get", json!({"agent": me}), "not_found"),
        ("agent.read", json!({"agent": me}), "not_found"),
        (
            "agent.wait",
            json!({"agents": [me], "timeout_ms": 1}),
            "not_found",
        ),
        ("approval.status", json!({"approval": "none"}), ""),
        ("agent.start", json!({"no_such": 1}), "invalid_params"),
        (
            "agent.start",
            start(json!({"name": "Bad Name"})),
            "invalid_params",
        ),
        (
            "agent.start",
            start(json!({"argv": ["/no/such/program"]})),
            "not_installed",
        ),
        (
            "agent.start",
            start(json!({"placement": "sideways"})),
            "invalid_params",
        ),
        (
            "agent.handover",
            json!({"to": me, "task": "x"}),
            "invalid_params",
        ),
        (
            "agent.handover",
            json!({"task": " ", "new": start(json!({}))}),
            "invalid_params",
        ),
        (
            "agent.handover",
            json!({"task": "x", "new": start(json!({"argv": ["/no/such/program"]}))}),
            "not_installed",
        ),
    ] {
        let e = run(m, p).unwrap_err();
        assert!(want.is_empty() || e.code == want, "{m}: {e:?}");
        assert_eq!(agents(), 0, "{m} ({want}) left an agent");
    }
    let kid = run("agent.start", start(json!({}))).unwrap();
    assert_eq!(kid["parent"], me, "{kid}");
    assert_eq!(agents(), 2);
    assert_eq!(run("agent.get", json!({"agent": me})).unwrap()["agent"], me);
}

/// The same for a handover, whose sender may have no record yet.
#[test]
fn a_handover_from_an_unregistered_pane_records_its_sender() {
    for existing in [false, true] {
        let rt = Runtime::new();
        let w = ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"].clone();
        let argv = json!(["/bin/sleep", "60"]);
        let t = ok(&rt, "tab.create", json!({"workspace": w, "argv": argv}));
        let mut c = scoped(&["read", "input", "task", "spawn"]);
        c.sessions = ids(t["session"].as_str().unwrap());
        c.panes = ids(t["pane"].as_str().unwrap());
        let me = format!("pane-{}", t["pane"].as_str().unwrap());
        let p = if existing {
            // A pane it opened, where an agent then made itself known.
            let kid = access::with_caller(Some(c.clone()), || {
                ok(&rt, "pane.new", json!({"argv": argv}))
            });
            let report = json!({"pane": kid["pane"], "state": "working"});
            ok(&rt, "pane.report", report);
            let list = ok(&rt, "agent.list", json!({}));
            json!({"task": "x", "access": "read", "to": list[0]["agent"], "context": {"recap": true}})
        } else {
            json!({"task": "x", "access": "read", "new": {"name": "kid", "kind": "fake", "argv": argv}})
        };
        let h = access::with_caller(Some(c.clone()), || ok(&rt, "agent.handover", p));
        assert_eq!(h["from"], me, "{h}");
        assert_eq!(h["depth"], 1, "{h}");
        assert!(ok(&rt, "agent.get", json!({"agent": me}))["agent"] == me);
        assert_eq!(
            ok(&rt, "agent.list", json!({})).as_array().unwrap().len(),
            2
        );
    }
}

/// `seyal_actions_search` is how an MCP client asks, so what it advertises must carry the question.
#[test]
fn the_advertised_search_tool_answers_for_the_targets_it_is_given() {
    let rt = Runtime::new();
    let mut c = mcp();
    c.sessions = ids("s1");
    let ask = |msg: Value| {
        access::with_caller(Some(c.clone()), || {
            seyal_core::mcp::handle(&msg, &mut |a, p| {
                rt.call(a, p)
                    .map_err(|e| format!("{}: {}", e.code, e.message))
            })
        })
        .unwrap()
    };
    let list = ask(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    let tool = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "seyal_actions_search")
        .unwrap();
    let takes = |path: &str| tool.pointer(&format!("/inputSchema{path}")).is_some();
    assert!(takes("/properties/context/properties/session"), "{tool}");
    assert!(takes("/properties/available"), "{tool}");
    let search = |args: Value| {
        let r = ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "seyal_actions_search", "arguments": args}}));
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        let found: Value = serde_json::from_str(text).unwrap();
        found["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == "session.read")
            .cloned()
    };
    let one = |s: &str, only: bool| json!({"query": "session.read", "available": only, "context": {"session": s}});
    assert_eq!(search(one("s1", false)).unwrap()["available"], true);
    let other = search(one("s2", false)).unwrap();
    assert_eq!(other["available"], false, "{other}");
    assert_eq!(other["unavailable_code"], "outside_targets", "{other}");
    assert!(search(one("s1", true)).is_some());
    assert!(search(one("s2", true)).is_none());
}

/// No target makes a key binding a token's to change, so the search does not suggest one would.
#[test]
fn a_key_binding_is_refused_to_a_token_as_not_granted() {
    let rt = Runtime::new();
    let mut c = Caller::full();
    c.token = Some("t1".into());
    for name in ["keys.bind", "keys.unbind", "keys.reset", "keys.preset"] {
        let r = row(&rt, &c, name);
        assert_eq!(r["unavailable_code"], "not_granted", "{r}");
        assert!(refused_by_grant(&r));
    }
    let r = row(&rt, &scoped(&["read"]), "keys.bind");
    assert_eq!(r["unavailable_code"], "needs_scope", "{r}");
}

/// `scopes` narrows the question for every row, a plugin's included.
#[test]
fn the_scopes_filter_applies_to_plugin_actions_like_built_in_ones() {
    let rt = Runtime::with_state(Some(
        common::unique_dir("plugin-scopes").join("layout.json"),
    ));
    let dir = common::unique_dir("plugin-scopes-src");
    let act = |name: &str, scope: &str| json!({"name": name, "description": "d", "argv": ["/bin/cat"], "scope": scope});
    let manifest = json!({"name": "sc", "version": "1",
        "actions": [act("look", "read"), act("type", "input"), act("change", "control")]});
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    let linked = ok(&rt, "plugin.link", json!({"dir": dir}));
    let yes = json!({"id": linked["request"], "approve": true});
    ok(&rt, "request.answer", yes);
    ok(&rt, "plugin.activate", json!({"name": "sc"}));
    let codes = |scopes: Value| {
        ["look", "type", "change"].map(|a| {
            let name = format!("plugin.sc.{a}");
            let found = ok(
                &rt,
                "actions.search",
                json!({"query": name, "scopes": scopes, "limit": 100}),
            );
            let row = found["results"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == name.as_str())
                .unwrap()
                .clone();
            assert_eq!(row["available"], row["unavailable_code"].is_null(), "{row}");
            row["unavailable_code"].as_str().unwrap_or("").to_owned()
        })
    };
    assert_eq!(codes(Value::Null), ["", "", ""]);
    // UIX-05: a plugin action needs at least `task`, so a read or input manifest scope is judged as task.
    assert_eq!(codes(json!(["read"])), ["needs_scope"; 3]);
    assert_eq!(codes(json!(["task"])), ["", "", "needs_scope"]);
    let some = codes(json!(["read", "control"]));
    assert_eq!(some, ["", "", ""]); // control covers task
}

/// A task, a list of agents or a receiver the search names is judged like the call would be.
#[test]
fn a_pane_token_is_not_offered_a_task_or_agent_that_is_not_its_own() {
    let rt = Runtime::new();
    let w = ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"].clone();
    let t = ok(
        &rt,
        "tab.create",
        json!({"workspace": w, "argv": ["/bin/sleep", "60"]}),
    );
    let mut c = scoped(&["read", "input", "task", "spawn"]);
    c.sessions = ids(t["session"].as_str().unwrap());
    c.panes = ids(t["pane"].as_str().unwrap());
    // The report registers the pane's own agent; a person then hands it a task, and gives another
    // agent one.
    let me = json!(format!("pane-{}", t["pane"].as_str().unwrap()));
    ok(
        &rt,
        "pane.report",
        json!({"pane": t["pane"], "state": "working"}),
    );
    for name in ["boss", "stranger"] {
        ok(
            &rt,
            "agent.start",
            json!({"name": name, "kind": "fake", "argv": ["sleep", "60"]}),
        );
    }
    let hand = |to: &Value| {
        ok(
            &rt,
            "agent.handover",
            json!({"from": "boss", "to": to, "task": "x", "access": "read"}),
        )["task"]
            .clone()
    };
    let (mine, other) = (hand(&me), hand(&json!("stranger")));
    for (action, key, target, offered) in [
        ("agent.result", "task", &mine, true),
        ("agent.result", "task", &other, false),
        ("agent.result", "task", &json!("no-such-task"), false),
        ("agent.delegation", "task", &mine, true),
        ("agent.delegation", "task", &other, false),
        ("agent.handovers", "task", &mine, true),
        ("agent.handovers", "task", &other, false),
        ("agent.wait", "agents", &json!([me]), true),
        ("agent.wait", "agents", &json!([me, "stranger"]), false),
        ("agent.handover", "to", &json!("stranger"), false),
    ] {
        let context = json!({key: target});
        let gate = rt.gate(&c, action, &context);
        assert_eq!(gate.is_ok(), offered, "{action} {context}: {gate:?}");
        let r = rows(&rt, &c, &context)
            .into_iter()
            .find(|r| r["name"] == action)
            .unwrap();
        assert_eq!(!refused_by_grant(&r), offered, "{r}");
        if !offered {
            assert_eq!(r["available"], false, "{r}");
            assert_eq!(r["unavailable_code"], "outside_targets", "{r}");
        }
    }
}
