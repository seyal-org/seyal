//! Evidence for SCRIPT-008..029 (plugins, hooks, tape, capture, shims). Each test names its rows.
mod common;

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn rt() -> (Arc<Runtime>, PathBuf) {
    let d = std::env::temp_dir().join(format!(
        "sfrb{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    let d = d.canonicalize().unwrap();
    let r = Runtime::with_state(Some(d.join("state.json")));
    r.call("files.roots", json!({"set": [d.to_str().unwrap()]}))
        .unwrap();
    (r, d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    r.call(m, p).expect_err(m).code
}

fn wait_until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

fn sh(r: &Arc<Runtime>, script: &str) -> String {
    ok(
        r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", script]}),
    )["session"]
        .as_str()
        .unwrap()
        .to_string()
}

fn screen(r: &Arc<Runtime>, s: &str) -> String {
    ok(r, "session.read", json!({"session": s}))["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn lines(p: &Path) -> usize {
    std::fs::read_to_string(p).map_or(0, |t| t.lines().count())
}

/// Stage, approve and activate a manifest; returns the activation result.
fn activate(r: &Arc<Runtime>, manifest: Value) -> Value {
    let name = manifest["name"].as_str().unwrap().to_string();
    let st = ok(r, "plugin.stage", json!({"manifest": manifest}));
    ok(
        r,
        "request.answer",
        json!({"id": st["request"], "approve": true}),
    );
    ok(r, "plugin.activate", json!({"name": name}))
}

fn script(d: &Path, name: &str, body: &str) -> String {
    let p = d.join(name);
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_str().unwrap().to_string()
}

fn plugin_dir(d: &Path, name: &str, manifest: Value) -> PathBuf {
    let p = d.join(format!("src-{name}"));
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join("plugin.json"), manifest.to_string()).unwrap();
    p
}

// ---- SCRIPT-008 / 009 / 010 / 011 ----------------------------------------------------------

// SCRIPT-008
#[test]
fn custom_actions_have_schema_context_timeout_and_no_recursion() {
    let (r, d) = rt();
    let echo = script(&d, "echo.sh", "#!/bin/sh\ncat\n");
    let sleepy = script(&d, "sleepy.sh", "#!/bin/sh\nsleep 60\n");
    activate(
        &r,
        json!({"name": "ca", "version": "1", "actions": [
            {"name": "echo", "description": "echo params", "argv": [echo], "scope": "read", "timeout_ms": 2000},
            {"name": "sleepy", "description": "slow", "argv": [sleepy], "scope": "read", "timeout_ms": 10000}]}),
    );
    // Schema: description, scope and params are listed with the registry.
    let l = ok(&r, "actions.list", json!({}));
    let a = l
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "plugin.ca.echo")
        .unwrap();
    assert_eq!(
        (a["scope"].as_str(), a["description"].as_str()),
        // UIX-05: a plugin action is listed with at least the task scope, whatever its manifest says.
        (Some("task"), Some("echo params"))
    );
    assert!(a["params"].as_str().unwrap().contains("JSON"));
    // Invocation context: reached from a script with an explicit origin, typed result.
    let v = ok(
        &r,
        "script.invoke",
        json!({"origin": "script:t", "action": "plugin.ca.echo", "params": {"k": 1}}),
    );
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["value"]["result"], json!({"k": 1}));
    // Timeout of the invocation: abandoned with a typed error, not a hang.
    let t0 = Instant::now();
    let v = ok(
        &r,
        "script.invoke",
        json!({"origin": "script:t", "action": "plugin.ca.sleepy", "timeout_ms": 300}),
    );
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"]["code"], "timeout");
    // Abandoned at its 300 ms deadline, not after the tool's own 10 s timeout or 60 s sleep.
    assert!(t0.elapsed() < Duration::from_secs(8));
    // Bounded recursion: scripts cannot call the script or flow helpers at all.
    for a in ["script.invoke", "script.every", "flow.run"] {
        assert_eq!(
            code(&r, "script.invoke", json!({"origin": "x", "action": a})),
            "denied"
        );
    }
}

// SCRIPT-009 / SCRIPT-011
#[test]
fn helpers_and_inputs_have_typed_results_and_hard_limits() {
    let (r, d) = rt();
    let x = ok(
        &r,
        "script.exec",
        json!({"argv": ["/bin/sleep", "5"], "host": "local", "timeout_ms": 300}),
    );
    assert_eq!(x["timed_out"], true, "{x}");
    let x = ok(
        &r,
        "script.exec",
        json!({"argv": ["/bin/sh", "-c", "exit 3"], "host": "local"}),
    );
    assert_eq!(x["typed"], true);
    assert_ne!(x["exit"], json!(0), "{x}");
    // stdin source, typed values, duplicates across sources are errors
    let a = ok(
        &r,
        "script.args",
        json!({"origin": "cli", "stdin": "{\"a\": 1}", "kv": ["n:=5", "s=text"]}),
    );
    assert_eq!(a["args"], json!({"a": 1, "n": 5, "s": "text"}));
    assert_eq!(
        code(
            &r,
            "script.args",
            json!({"origin": "cli", "stdin": "{\"a\": 1}", "kv": ["a=2"]})
        ),
        "conflict"
    );
    for bad in [
        json!({"origin": "cli", "stdin": "not json"}),
        json!({"origin": "cli", "stdin": "[1]"}),
        json!({"origin": "cli", "stdin": "x".repeat(70_000)}),
        json!({"origin": "cli", "kv": ["novalue"]}),
        json!({"origin": "cli", "kv": [format!("{}=1", "k".repeat(65))]}),
        json!({"origin": "cli", "kv": ["a:=notjson"]}),
    ] {
        assert_eq!(
            code(&r, "script.args", bad.clone()),
            "invalid_params",
            "{bad}"
        );
    }
    // Files outside the authorized roots are refused; a no-interpolation value stays literal.
    let outside = std::env::temp_dir().join(format!("sfrb-out-{}.json", std::process::id()));
    std::fs::write(&outside, "{}").unwrap();
    assert_eq!(
        code(
            &r,
            "script.args",
            json!({"origin": "cli", "file": outside.to_str().unwrap()})
        ),
        "denied"
    );
    let f = d.join("in.json");
    std::fs::write(&f, r#"{"v": "${HOME} $(id)"}"#).unwrap();
    let a = ok(
        &r,
        "script.args",
        json!({"origin": "cli", "file": f.to_str().unwrap()}),
    );
    assert_eq!(a["args"]["v"], "${HOME} $(id)");
}

// SCRIPT-010
#[test]
fn timers_stop_on_ttl_and_on_repeated_handler_errors() {
    let (r, _d) = rt();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    ok(
        &r,
        "script.every",
        json!({"name": "bad", "ms": 1000, "action": "session.read", "params": {"session": "nope"}}),
    );
    ok(
        &r,
        "script.every",
        json!({"name": "short", "ms": 1000, "action": "session.list", "ttl_ms": 1500}),
    );
    let after = ok(
        &r,
        "script.after",
        json!({"name": "once", "ms": 1000, "action": "session.list"}),
    );
    for i in 1..=4u64 {
        ok(&r, "schedule.tick", json!({"now_ms": now + i * 1100}));
    }
    ok(&r, "schedule.tick", json!({"now_ms": now + 10_000}));
    let l = ok(&r, "script.list", json!({}));
    let timers = l["timers"].as_array().unwrap();
    let stopped = |n: &str| {
        timers
            .iter()
            .find(|t| t["owner"] == format!("script:{n}").as_str())
            .map(|t| t["stopped"].clone())
            .unwrap_or_else(|| panic!("no timer {n}: {l}"))
    };
    assert!(!stopped("bad").is_null(), "handler errors stop it: {l}");
    assert!(!stopped("short").is_null(), "ttl stops it: {l}");
    assert!(!stopped("once").is_null(), "one-shot ends: {l}");
    let _ = after;
}

// ---- SCRIPT-013 manifest ---------------------------------------------------------------------

#[test]
fn manifest_declares_platforms_permissions_and_rejects_incompatible() {
    let (r, d) = rt();
    let t = script(&d, "t.sh", "#!/bin/sh\ntrue\n");
    let os = std::env::consts::OS;
    let other = if os == "macos" { "linux" } else { "macos" };
    let base = |extra: Value| {
        let mut m = json!({"name": "mf", "version": "1", "actions": [{"name": "a", "description": "d", "argv": [t.clone()], "scope": "read"}]});
        for (k, v) in extra.as_object().unwrap() {
            m[k] = v.clone();
        }
        m
    };
    // supported platform, permissions declared, `events` and `entrypoints` aliases
    let m = json!({"name": "mf", "version": "1", "platforms": [os], "min_core": "0.1.0",
        "permissions": ["read", "events", "panes"],
        "actions": [{"name": "a", "description": "d", "argv": [t.clone()], "scope": "read"}],
        "events": [{"event": "x.*", "argv": [t.clone()]}],
        "entrypoints": [{"name": "ui", "description": "d", "argv": [t.clone()]}]});
    ok(&r, "plugin.stage", json!({"manifest": m}));
    let l = ok(&r, "plugin.list", json!({}));
    assert_eq!(l[0]["permissions"], json!(["events", "panes", "read"]));
    assert_eq!(l[0]["platforms"], json!([os]));
    // incompatible: other platform, newer core
    assert_eq!(
        code(
            &r,
            "plugin.stage",
            json!({"manifest": base(json!({"platforms": [other]}))})
        ),
        "incompatible"
    );
    assert_eq!(
        code(
            &r,
            "plugin.stage",
            json!({"manifest": base(json!({"min_core": "99.0.0"}))})
        ),
        "incompatible"
    );
    ok(
        &r,
        "plugin.stage",
        json!({"manifest": base(json!({"platforms": [other, "any"]}))}),
    );
    // invalid: unknown platform/permission, bad version, undeclared permission use, bad state
    for bad in [
        json!({"platforms": ["plan9"]}),
        json!({"permissions": ["root"]}),
        json!({"min_core": "one"}),
        json!({"permissions": ["input"]}),
        json!({"state_version": 0}),
        json!({"migrate": ["relative"]}),
    ] {
        assert_eq!(
            code(&r, "plugin.stage", json!({"manifest": base(bad.clone())})),
            "invalid_params",
            "{bad}"
        );
    }
    // the review shown at approval names permissions and platforms
    let st = ok(
        &r,
        "plugin.stage",
        json!({"manifest": base(json!({"permissions": ["read"]}))}),
    );
    let req = ok(&r, "request.list", json!({}));
    assert!(req.to_string().contains("permissions: read"), "{req} {st}");
}

// ---- SCRIPT-014 ---------------------------------------------------------------------------------

#[test]
fn link_returns_a_capability_review_and_runs_nothing() {
    let (r, d) = rt();
    let marker = d.join("ran");
    let t = script(
        &d,
        "t.sh",
        &format!("#!/bin/sh\ntouch {}\n", marker.display()),
    );
    let dir = plugin_dir(
        &d,
        "rv",
        json!({"name": "rv", "version": "3", "actions": [{"name": "a", "description": "d", "argv": [t.clone()], "scope": "control"}],
            "hooks": [{"event": "session.*", "argv": [t]}]}),
    );
    let l = ok(&r, "plugin.link", json!({"dir": dir}));
    let rv = &l["review"];
    assert_eq!(rv["runs_on_install"], false);
    assert_eq!(rv["permissions"], json!(["control", "events"]));
    assert_eq!(rv["revision"].as_str().unwrap().len(), 64);
    assert_eq!(rv["hooks"][0]["event"], "session.*");
    assert_eq!(rv["actions"][0]["scope"], "control");
    ok(
        &r,
        "session.create",
        json!({"argv": ["/bin/sh", "-c", "true"]}),
    );
    thread::sleep(Duration::from_millis(300));
    assert!(!marker.exists(), "nothing ran before approval");
}

// ---- SCRIPT-015 MCP ----------------------------------------------------------------------------

#[test]
fn active_plugin_actions_are_in_the_mcp_tool_list_and_callable() {
    let (r, d) = rt();
    ok(
        &r,
        "settings.set",
        json!({"key":"mcp.profile","value":"full"}),
    );
    let echo = script(&d, "echo.sh", "#!/bin/sh\ncat\n");
    let man = json!({"name": "mc-p", "version": "1", "actions": [{"name": "say_it", "description": "echoes", "argv": [echo], "scope": "read"}]});
    let st = ok(&r, "plugin.stage", json!({"manifest": man}));
    let mut call = |a: &str, p: Value| -> Result<Value, String> {
        r.call(a, p)
            .map_err(|e| format!("{}: {}", e.code, e.message))
    };
    let list = |call: &mut dyn FnMut(&str, Value) -> Result<Value, String>| {
        seyal_core::mcp::handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}), call)
            .unwrap()["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert!(
        !list(&mut call).contains(&"seyal_plugin_mc-p_say_it".to_string()),
        "staged only"
    );
    call(
        "request.answer",
        json!({"id": st["request"], "approve": true}),
    )
    .unwrap();
    call("plugin.activate", json!({"name": "mc-p"})).unwrap();
    assert!(list(&mut call).contains(&"seyal_plugin_mc-p_say_it".to_string()));
    let rep = seyal_core::mcp::handle(
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"seyal_plugin_mc-p_say_it","arguments":{"q": 7}}}),
        &mut call,
    )
    .unwrap();
    assert_eq!(rep["result"]["isError"], false, "{rep}");
    assert!(
        rep["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"q\": 7"),
        "{rep}"
    );
    call("plugin.disable", json!({"name": "mc-p"})).unwrap();
    assert!(!list(&mut call).contains(&"seyal_plugin_mc-p_say_it".to_string()));
    let rep = seyal_core::mcp::handle(
        &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"seyal_plugin_mc-p_say_it"}}),
        &mut call,
    )
    .unwrap();
    assert!(
        rep["error"].is_object(),
        "disabled plugin tool is gone: {rep}"
    );
}

// ---- SCRIPT-016 placement ------------------------------------------------------------------------

#[test]
fn pane_entrypoints_open_split_or_tab_and_reject_bad_placement() {
    let (r, d) = rt();
    let tui = script(&d, "tui.sh", "#!/bin/sh\necho tui-up\nsleep 20\n");
    activate(
        &r,
        json!({"name": "pp", "version": "1", "panes": [{"name": "main", "description": "d", "argv": [tui]}]}),
    );
    let ws = ok(&r, "workspace.create", json!({"name": "w"}))["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let base = ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
    )["pane"]
        .as_str()
        .unwrap()
        .to_string();
    let panes = |r: &Arc<Runtime>| {
        ok(r, "layout.get", json!({}))["model"]["panes"]
            .as_array()
            .unwrap()
            .len()
    };
    let n0 = panes(&r);
    assert_eq!(
        code(
            &r,
            "plugin.pane",
            json!({"plugin": "pp", "entry": "main", "pane": base, "placement": "diagonal"})
        ),
        "invalid_params"
    );
    assert_eq!(panes(&r), n0, "a refused placement starts nothing");
    let open = |placement: &str| {
        ok(
            &r,
            "plugin.pane",
            json!({"plugin": "pp", "entry": "main", "pane": base, "placement": placement}),
        )
    };
    let down = open("down");
    assert_eq!(down["placement"], "down");
    let right = open("right");
    assert_eq!(right["placement"], "right");
    let model = ok(&r, "layout.get", json!({}))["model"].clone();
    let tabs_before = model["workspaces"][0]["tabs"].as_array().unwrap().len();
    let tab = open("tab");
    assert!(tab["opened"]["tab"].is_string(), "{tab}");
    let tabs_after = ok(&r, "layout.get", json!({}))["model"]["workspaces"][0]["tabs"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(tabs_after, tabs_before + 1);
    let sid = tab["opened"]["session"].as_str().unwrap().to_string();
    wait_until("tui output", 5, || screen(&r, &sid).contains("tui-up"));
    // process cleanup: terminating the pane ends the TUI's session (pane.close keeps it for undo)
    ok(
        &r,
        "pane.terminate",
        json!({"pane": tab["opened"]["pane"], "confirm": true}),
    );
    wait_until("session ended", 5, || {
        r.call("session.read", json!({"session": sid}))
            .map_or(true, |v| {
                v["exited"] == true || v["exit_code"].is_number() || v["state"] == "exited"
            })
    });
}

// ---- SCRIPT-017 hooks ------------------------------------------------------------------------------

fn hook_plugin(name: &str, event: &str, d: &Path, cmd: &str) -> Value {
    let s = script(
        d,
        &format!("{name}.sh"),
        &format!("#!/bin/sh\ncat >/dev/null\n{cmd}\n"),
    );
    json!({"name": name, "version": "1", "hooks": [{"event": event, "argv": [s]}]})
}

#[test]
fn hooks_filter_names_ignore_self_events_and_bound_concurrency_and_rate() {
    let (r, d) = rt();
    // name filter
    let f = d.join("filter.log");
    activate(
        &r,
        hook_plugin(
            "flt",
            "frb.a.*",
            &d,
            &format!("echo run >> {}", f.display()),
        ),
    );
    r.emit("frb.b.x", json!({}));
    r.emit("frb.a.y", json!({}));
    wait_until("filtered hook", 10, || lines(&f) == 1);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(lines(&f), 1, "only the matching event ran the hook");
    // a plugin's hook never fires on events about itself (no feedback loop), only on others
    let s = d.join("self.log");
    activate(
        &r,
        hook_plugin("slf", "plugin.*", &d, &format!("echo e >> {}", s.display())),
    );
    r.emit("plugin.action", json!({"plugin": "slf", "action": "x"}));
    r.emit("plugin.action", json!({"plugin": "someone-else"}));
    wait_until("other-plugin event", 10, || lines(&s) >= 1);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(lines(&s), 1, "own events skipped, foreign event delivered");
    // concurrency: at most 2 in flight per plugin, excess dropped (not queued) and logged
    let c = d.join("conc.log");
    activate(
        &r,
        hook_plugin(
            "cnc",
            "frb.c",
            &d,
            &format!("echo s >> {}; sleep 2", c.display()),
        ),
    );
    for _ in 0..8 {
        r.emit("frb.c", json!({}));
    }
    wait_until("two started", 10, || lines(&c) >= 2);
    thread::sleep(Duration::from_millis(500));
    assert_eq!(lines(&c), 2, "bounded concurrency");
    let logs = ok(&r, "plugin.logs", json!({"name": "cnc"}));
    assert!(
        logs.to_string().contains("hook_dropped")
            && logs.to_string().contains("too many hooks running"),
        "{logs}"
    );
    // rate: a burst of quick events cannot start more than the window allows
    let rt_log = d.join("rate.log");
    activate(
        &r,
        hook_plugin(
            "rte",
            "frb.d",
            &d,
            &format!("echo s >> {}", rt_log.display()),
        ),
    );
    let t0 = Instant::now();
    for _ in 0..70 {
        r.emit("frb.d", json!({}));
        thread::sleep(Duration::from_millis(30));
    }
    let windows = t0.elapsed().as_secs() / 10 + 1;
    thread::sleep(Duration::from_millis(800));
    assert!(
        lines(&rt_log) as u64 <= 30 * windows,
        "{} runs",
        lines(&rt_log)
    );
    assert!(
        ok(&r, "plugin.logs", json!({"name": "rte", "limit": 100}))
            .to_string()
            .contains("hook_dropped")
    );
}

#[test]
fn a_failing_hook_is_isolated_logged_and_paused_without_affecting_others() {
    let (r, d) = rt();
    let g = d.join("good.log");
    activate(&r, hook_plugin("bad", "frb.e", &d, "echo oops >&2; exit 1"));
    activate(
        &r,
        hook_plugin("good", "frb.e", &d, &format!("echo ok >> {}", g.display())),
    );
    let count = |name: &str, kind: &str| {
        ok(&r, "plugin.logs", json!({"name": name, "limit": 100}))["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == kind)
            .count()
    };
    for i in 1..=8usize {
        r.emit("frb.e", json!({}));
        wait_until("good ran", 10, || lines(&g) == i);
        wait_until("bad finished or dropped", 10, || {
            count("bad", "hook") + count("bad", "hook_dropped") >= i.min(6)
        });
    }
    assert_eq!(lines(&g), 8, "the healthy plugin was never affected");
    assert_eq!(
        count("bad", "hook"),
        5,
        "paused after five consecutive failures"
    );
    let logs = ok(&r, "plugin.logs", json!({"name": "bad"}));
    assert!(
        logs.to_string().contains("paused after repeated failures"),
        "{logs}"
    );
    assert!(logs.to_string().contains("oops"));
    // the daemon is fine
    ok(&r, "session.list", json!({}));
}

// ---- SCRIPT-018 state ----------------------------------------------------------------------------------

#[test]
fn plugin_state_migrates_refuses_downgrade_and_is_cleaned_explicitly() {
    let (r, d) = rt();
    let mig = script(
        &d,
        "mig.sh",
        "#!/bin/sh\necho \"$SEYAL_STATE_FROM-$SEYAL_STATE_TO\" > migrated.txt\nmv data.v1 data.v2\n",
    );
    let fail = script(&d, "fail.sh", "#!/bin/sh\nexit 1\n");
    let hook = script(&d, "h.sh", "#!/bin/sh\ntrue\n");
    let manifest = |v: u32, migrate: Option<&str>| {
        let mut m = json!({"name": "stp", "version": v.to_string(), "state_version": v, "hooks": [{"event": "x", "argv": [hook.clone()]}]});
        if let Some(mg) = migrate {
            m["migrate"] = json!([mg]);
        }
        m
    };
    let link = |m: Value| {
        let dir = plugin_dir(&d, "stp", m);
        let l = ok(&r, "plugin.link", json!({"dir": dir}));
        ok(
            &r,
            "request.answer",
            json!({"id": l["request"], "approve": true}),
        );
        l
    };
    // v1: fresh state is stamped, nothing to migrate
    let l = link(manifest(1, None));
    let state = PathBuf::from(l["state_dir"].as_str().unwrap());
    let a = ok(&r, "plugin.activate", json!({"name": "stp"}));
    assert!(a["migrated"].is_null());
    assert_eq!(
        std::fs::read_to_string(state.join(".seyal-state-version")).unwrap(),
        "1"
    );
    std::fs::write(state.join("data.v1"), "payload").unwrap();
    // cleanup refuses while the plugin is linked
    assert_eq!(
        code(
            &r,
            "plugin.cleanup",
            json!({"name": "stp", "confirm": true})
        ),
        "conflict"
    );
    // v2 with a migration: runs once, in the state dir, with from/to
    link(manifest(2, Some(&mig)));
    let a = ok(&r, "plugin.activate", json!({"name": "stp"}));
    assert_eq!(a["migrated"], json!({"from": 1, "to": 2}));
    assert_eq!(
        std::fs::read_to_string(state.join("migrated.txt"))
            .unwrap()
            .trim(),
        "1-2"
    );
    assert_eq!(
        std::fs::read_to_string(state.join("data.v2")).unwrap(),
        "payload"
    );
    assert!(!state.join("data.v1").exists());
    // v3 whose migration fails: not activated, version stays 2
    link(manifest(3, Some(&fail)));
    assert_eq!(
        code(&r, "plugin.activate", json!({"name": "stp"})),
        "migration_failed"
    );
    assert_eq!(ok(&r, "plugin.list", json!({}))[0]["active"], false);
    assert_eq!(
        std::fs::read_to_string(state.join(".seyal-state-version")).unwrap(),
        "2"
    );
    // v1 again: downgrade refused
    link(manifest(1, None));
    let e = r
        .call("plugin.activate", json!({"name": "stp"}))
        .unwrap_err();
    assert_eq!(e.code, "migration_failed");
    assert!(e.message.contains("downgrade"), "{}", e.message);
    // unlink keeps state; cleanup needs confirm, then removes it
    ok(&r, "plugin.unlink", json!({"name": "stp"}));
    assert!(state.exists());
    assert_eq!(
        code(&r, "plugin.cleanup", json!({"name": "stp"})),
        "confirmation_required"
    );
    assert!(state.exists());
    assert_eq!(
        ok(
            &r,
            "plugin.cleanup",
            json!({"name": "stp", "confirm": true})
        )["removed"],
        true
    );
    assert!(!state.exists());
    assert_eq!(
        code(
            &r,
            "plugin.cleanup",
            json!({"name": "../x", "confirm": true})
        ),
        "invalid_params"
    );
}

// ---- SCRIPT-019 logs ---------------------------------------------------------------------------------------

#[test]
fn plugin_logs_are_bounded_newest_first_truncated_and_redacted() {
    let (r, d) = rt();
    let act = script(
        &d,
        "act.sh",
        "#!/bin/sh\ncat >/dev/null\necho 'api_key=SECRETVALUE'\nhead -c 9000 /dev/zero | tr '\\0' 'x'\necho 'password: hunter2' >&2\n",
    );
    activate(
        &r,
        json!({"name": "lg", "version": "1", "actions": [{"name": "go", "description": "d", "argv": [act], "scope": "read"}]}),
    );
    for i in 0..105 {
        ok(&r, "plugin.lg.go", json!({"i": i}));
    }
    let l = ok(&r, "plugin.logs", json!({"name": "lg", "limit": 1000}));
    let e = l["entries"].as_array().unwrap();
    assert_eq!(e.len(), 100, "bounded");
    assert!(
        e[0]["at_ms"].as_u64() >= e[99]["at_ms"].as_u64(),
        "newest first"
    );
    let s = l.to_string();
    assert!(
        !s.contains("SECRETVALUE") && !s.contains("hunter2"),
        "redacted"
    );
    assert!(s.contains("truncated"), "long output is cut");
    assert!(e[0]["stdout"].as_str().unwrap().len() < 5000);
    assert_eq!(
        ok(&r, "plugin.logs", json!({"name": "lg", "limit": 3}))["entries"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

// ---- SCRIPT-022 tape includes and variables ------------------------------------------------------------------

#[test]
fn tapes_have_variables_and_supplied_includes_without_injection() {
    let (r, _d) = rt();
    let parse = |text: &str, extra: Value| {
        let mut p = json!({"text": text});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        ok(&r, "tape.parse", p)
    };
    let err_of = |v: &Value| {
        v["errors"][0]["message"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let p = parse(
        "tape 1\nset MSG \"hi there\"\ntype \"echo ${MSG}\"\nenter\n",
        json!({}),
    );
    assert_eq!(p["ok"], true, "{p}");
    assert_eq!(p["steps"][0]["arg"], "echo hi there");
    // caller values win over `set`
    let p = parse(
        "tape 1\nset MSG \"default\"\ntype \"${MSG}\"\n",
        json!({"vars": {"MSG": "given"}}),
    );
    assert_eq!(p["steps"][0]["arg"], "given");
    // values are literal text: quotes/newlines in a value cannot add statements or controls
    let p = parse(
        "tape 1\ntype \"echo ${V}\"\n",
        json!({"vars": {"V": "\"; send \"x"}}),
    );
    assert_eq!(p["steps"].as_array().unwrap().len(), 1);
    assert_eq!(p["steps"][0]["arg"], "echo \"; send \"x");
    let p = parse("tape 1\ntype \"${V}\"\n", json!({"vars": {"V": "a\nb"}}));
    assert!(err_of(&p).contains("control"), "{p}");
    // undefined variable and the escape
    let p = parse("tape 1\n\ntype \"${NOPE}\"\n", json!({}));
    assert_eq!(
        (
            p["errors"][0]["line"].as_u64(),
            err_of(&p).contains("undefined variable NOPE")
        ),
        (Some(3), true)
    );
    let p = parse("tape 1\ntype \"cost \\$5\"\n", json!({}));
    assert_eq!(p["steps"][0]["arg"], "cost $5");
    // includes come only from the call
    let inc = json!({"setup": "set GREETING hello\ntype \"echo ${GREETING}\"\nenter\n"});
    let p = parse(
        "tape 1\ninclude \"setup\"\nassert \"x\"\n",
        json!({"includes": inc}),
    );
    assert_eq!(p["ok"], true, "{p}");
    assert_eq!(p["steps"][0]["include"], "setup");
    assert_eq!(p["steps"][0]["arg"], "echo hello");
    assert_eq!(p["steps"].as_array().unwrap().len(), 3);
    let p = parse("tape 1\ninclude \"/etc/passwd\"\n", json!({}));
    assert!(err_of(&p).contains("no include named"), "{p}");
    let p = parse(
        "tape 1\ninclude \"a\"\n",
        json!({"includes": {"a": "include \"b\"", "b": "include \"a\""}}),
    );
    assert!(err_of(&p).contains("cycle"), "{p}");
    let p = parse(
        "tape 1\ninclude \"a\"\n",
        json!({"includes": {"a": "frob\n"}}),
    );
    assert!(
        err_of(&p).contains("in include") && err_of(&p).contains("line 1"),
        "{p}"
    );
    let deep =
        json!({"a": "include \"b\"", "b": "include \"c\"", "c": "include \"d\"", "d": "sleep 1"});
    let p = parse("tape 1\ninclude \"a\"\n", json!({"includes": deep}));
    assert!(err_of(&p).contains("nest"), "{p}");
    assert_eq!(
        code(
            &r,
            "tape.parse",
            json!({"text": "tape 1\n", "vars": {"a": [1]}})
        ),
        "invalid_params"
    );
    let p = parse("tape 1\n", json!({"vars": {"bad name": "x"}}));
    assert!(err_of(&p).contains("out of bounds"), "{p}");
}

#[test]
fn tape_variables_run_on_a_real_session_and_recording_keeps_timing() {
    let (r, _d) = rt();
    let s = sh(&r, "while read l; do eval \"$l\"; done");
    let text = "tape 1\ninclude \"say\"\nwait \"hello-${WHO}\" 5000\nassert \"hello-${WHO}\"\n";
    let inc = json!({"say": "type \"echo hello-${WHO}\"\nenter\n"});
    let ask = ok(
        &r,
        "tape.run",
        json!({"session": s, "text": text, "vars": {"WHO": "tape"}, "includes": inc}),
    );
    assert_eq!(
        ask["needs_confirm"], true,
        "untrusted tapes do not auto-run"
    );
    let run = ok(
        &r,
        "tape.run",
        json!({"session": s, "text": text, "vars": {"WHO": "tape"}, "includes": inc, "confirm": true}),
    );
    assert_eq!(run["ok"], true, "{run}");
    assert!(screen(&r, &s).contains("hello-tape"));
    // recording keeps timing as editable sleeps
    let c = sh(&r, "cat");
    ok(&r, "tape.record_start", json!({"session": c}));
    ok(
        &r,
        "session.type_text",
        json!({"session": c, "text": "one"}),
    );
    thread::sleep(Duration::from_millis(900));
    ok(
        &r,
        "session.type_text",
        json!({"session": c, "text": "two"}),
    );
    let t = ok(&r, "tape.record_stop", json!({"session": c}));
    let tape = t["tape"].as_str().unwrap();
    assert!(tape.contains("sleep "), "{tape}");
    assert_eq!(ok(&r, "tape.parse", json!({"text": tape}))["ok"], true);
}

// ---- SCRIPT-024 image export ------------------------------------------------------------------------------------

#[test]
fn viewport_exports_as_svg_and_png_with_caps() {
    let (r, _d) = rt();
    let s = sh(
        &r,
        "printf '\\033[31mred <script>x</script>\\033[0m ok\\n'; sleep 30",
    );
    wait_until("text", 5, || screen(&r, &s).contains("ok"));
    let svg = ok(&r, "pane.capture", json!({"session": s, "format": "svg"}));
    let t = svg["text"].as_str().unwrap();
    assert!(
        t.starts_with("<svg ") && t.contains("&lt;script&gt;") && !t.contains("<script"),
        "{t}"
    );
    assert!(t.contains("fill=\"#"), "colours are carried");
    let png = ok(&r, "pane.capture", json!({"session": s, "format": "png"}));
    assert_eq!(
        (png["mime"].as_str(), png["encoding"].as_str()),
        (Some("image/png"), Some("base64"))
    );
    let bytes = seyal_core::work::b64_decode(png["data"].as_str().unwrap()).unwrap();
    assert_eq!(&bytes[1..4], b"PNG");
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buf = vec![0; dec.output_buffer_size().unwrap()];
    let info = dec.next_frame(&mut buf).unwrap();
    let (cols, rows) = (png["cols"].as_u64().unwrap(), png["rows"].as_u64().unwrap());
    assert_eq!(
        (info.width as u64, info.height as u64),
        (cols * 12, rows * 16)
    );
    // some pixels differ from the first (background) pixel: glyphs were drawn
    assert!(buf.chunks(3).any(|p| p != &buf[0..3]));
    assert_eq!(
        code(
            &r,
            "pane.capture",
            json!({"session": s, "format": "png", "max_bytes": 100})
        ),
        "too_large"
    );
    assert_eq!(
        code(&r, "pane.capture", json!({"session": s, "format": "bmp"})),
        "invalid_params"
    );
    let tiny = ok(
        &r,
        "pane.capture",
        json!({"session": s, "format": "svg", "max_bytes": 20}),
    );
    assert_eq!(
        (
            tiny["truncated"].clone(),
            tiny["text"].as_str().unwrap().len()
        ),
        (json!(true), 20)
    );
}

// ---- SCRIPT-025 capture logs --------------------------------------------------------------------------------------

#[test]
fn capture_logs_can_redact_and_are_pruned_by_retention() {
    let (r, d) = rt();
    let cap = |name: &str, extra: Value| {
        let s = sh(
            &r,
            "read x; printf 'user=amy\\npassword=hunter2\\nAuthorization: Bearer abc\\nplain\\nsecret=tail'; sleep 30",
        );
        let mut p = json!({"session": s, "path": d.join(name)});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        let st = ok(&r, "capture.start", p);
        ok(
            &r,
            "session.send_text",
            json!({"session": s, "text": "go\n"}),
        );
        wait_until("output", 5, || screen(&r, &s).contains("secret=tail"));
        thread::sleep(Duration::from_millis(100));
        ok(&r, "capture.stop", json!({"session": s}));
        ok(&r, "session.close", json!({"session": s}));
        st
    };
    let st = cap("red.log", json!({"redact": true}));
    assert_eq!(st["redact"], true);
    let body = std::fs::read_to_string(d.join("red.log")).unwrap();
    assert!(
        body.contains("user=amy") && body.contains("plain"),
        "{body}"
    );
    assert!(
        !body.contains("hunter2") && !body.contains("abc\n") && !body.contains("=tail"),
        "{body}"
    );
    assert!(
        body.contains("secret= ***"),
        "partial last line is redacted at stop: {body}"
    );
    let raw = cap("raw.log", json!({}));
    assert_eq!(raw["redact"], false);
    assert!(
        std::fs::read_to_string(d.join("raw.log"))
            .unwrap()
            .contains("hunter2"),
        "raw stays raw unless asked"
    );

    // retention: keep the newest N of the files capture created; never touch other files
    let other = d.join("notes.txt");
    std::fs::write(&other, "mine").unwrap();
    thread::sleep(Duration::from_millis(5));
    cap("c3.log", json!({}));
    let preview = ok(
        &r,
        "capture.prune",
        json!({"dir": d.to_str().unwrap(), "keep": 2}),
    );
    assert_eq!(preview["deleted"], json!([]));
    assert_eq!(preview["would_delete"], json!(["red.log"]));
    assert!(d.join("red.log").exists(), "preview deletes nothing");
    let done = ok(
        &r,
        "capture.prune",
        json!({"dir": d.to_str().unwrap(), "keep": 2, "confirm": true}),
    );
    assert_eq!(done["deleted"], json!(["red.log"]));
    assert!(!d.join("red.log").exists() && d.join("raw.log").exists() && other.exists());
    assert_eq!(
        code(&r, "capture.prune", json!({"dir": d.to_str().unwrap()})),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "capture.prune",
            json!({"dir": "/etc", "keep": 1, "confirm": true})
        ),
        "denied"
    );
    // retention on start prunes before creating the new log
    let st = cap("c4.log", json!({"retention": {"keep": 2}}));
    assert_eq!(st["pruned"], json!(["raw.log"]));
    assert!(d.join("c3.log").exists() && d.join("c4.log").exists() && !d.join("raw.log").exists());
    // age-based
    thread::sleep(Duration::from_millis(50));
    let done = ok(
        &r,
        "capture.prune",
        json!({"dir": d.to_str().unwrap(), "max_age_ms": 1, "confirm": true}),
    );
    assert_eq!(done["deleted"].as_array().unwrap().len(), 2);
    assert!(other.exists());
}

// ---- SCRIPT-026 guide ----------------------------------------------------------------------------------------------

#[test]
fn guide_is_version_matched_and_lists_error_codes() {
    let (r, _d) = rt();
    let topics = ok(&r, "skill.topics", json!({}));
    assert!(
        topics["topics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["topic"] == "errors")
    );
    let e = ok(&r, "skill.get", json!({"topic": "errors"}));
    let text = e["text"].as_str().unwrap();
    assert!(
        text.contains(env!("CARGO_PKG_VERSION"))
            && text.contains("`migration_failed`")
            && text.contains("`incompatible`")
    );
    assert_eq!(e["external_instructions"], false);
    // new actions of this build are in the generated topics, so examples cannot be stale
    let p = ok(&r, "skill.get", json!({"topic": "plugin"}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(p.contains("`plugin.cleanup`") && p.contains("placement"));
    let c = ok(&r, "skill.get", json!({"topic": "capture"}))["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(c.contains("`capture.prune`"));
}
