mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    runtime::Runtime,
};

const ARGV: [&str; 3] = ["/bin/sh", "-c", "stty size; exec sleep 60"];

fn ok(rt: &Arc<Runtime>, action: &str, params: Value) -> Value {
    rt.call(action, params)
        .unwrap_or_else(|e| panic!("{action}: {e}"))
}

fn tool(rt: &Arc<Runtime>) -> Caller {
    let grant = ok(
        rt,
        "token.issue",
        json!({"label":"placement","kind":"agent","subject":"placement",
        "scopes":["read","control","input","task"],"ttl_secs":300}),
    );
    Caller {
        token: Some(grant["token_id"].as_str().unwrap().to_owned()),
        scopes: ["read", "control", "input", "task"]
            .map(str::to_owned)
            .into(),
        ..Caller::full()
    }
}

fn initial(rt: &Arc<Runtime>, cols: u16, rows: u16) -> Value {
    let ws = ok(rt, "workspace.create", json!({"name":"placement"}));
    let first = ok(
        rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":ARGV,"cols":cols,"rows":rows}),
    );
    report_grid(rt, &first, cols, rows);
    first
}

fn report_grid(rt: &Arc<Runtime>, pane: &Value, cols: u16, rows: u16) {
    ok(
        rt,
        "session.resize",
        json!({"session":pane["session"],"cols":cols,"rows":rows}),
    );
    wait_for_grid(rt, &pane["session"], cols, rows);
}

fn start(
    rt: &Arc<Runtime>,
    caller: &Caller,
    name: &str,
    anchor: &Value,
    mode: &str,
    dir: &str,
) -> Value {
    access::with_caller(Some(caller.clone()), || {
        ok(
            rt,
            "agent.start",
            json!({
                "name":name,"kind":"fixture","argv":ARGV,"anchor":anchor,"placement":mode,"dir":dir,"focus":false
            }),
        )
    })
}

#[test]
fn auto_start_uses_the_split_auto_grant_with_or_without_a_client_grid() {
    for reported in [false, true] {
        let rt = Runtime::new();
        let ws = ok(&rt, "workspace.create", json!({"name":"auto-grant"}));
        let first = ok(
            &rt,
            "tab.create",
            json!({"workspace":ws["workspace"],"argv":ARGV}),
        );
        if reported {
            // The preferred side-by-side split is too narrow. Stacking still fits.
            report_grid(&rt, &first, 80, 40);
        }
        let mut caller = tool(&rt);
        caller.actions = Some(vec![
            "agent.start".into(),
            "pane.new".into(),
            "pane.split_auto".into(),
        ]);
        let result = start(&rt, &caller, "granted", &first["pane"], "auto", "right");
        assert!(result["pane"].is_string(), "{result}");
        if reported {
            assert_eq!(
                result["placement"]["available"],
                json!({"columns":80,"lines":20})
            );
        } else {
            assert_eq!(result["placement"]["reason"], "size_unknown");
        }
    }
}

#[test]
fn a_refused_split_inherits_the_explicit_anchor_directory() {
    let rt = Runtime::new();
    ok(
        &rt,
        "settings.set",
        json!({"key":"mux.cwd_inherit","value":"source"}),
    );
    let ws = ok(&rt, "workspace.create", json!({"name":"cwd"}));
    let cwd = common::unique_dir("placement-project")
        .canonicalize()
        .unwrap();
    let anchor = ok(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":ARGV,"cwd":cwd}),
    );
    assert_grid(&rt, &anchor["session"], 80, 24);
    ok(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":ARGV}),
    );
    let caller = tool(&rt);
    for (name, cols, kind) in [("headless", 80, "headless"), ("attached", 120, "pane")] {
        report_grid(&rt, &anchor, cols, 24);
        let result = access::with_caller(Some(caller.clone()), || {
            ok(
                &rt,
                "agent.start",
                json!({"name":name,"kind":"fixture","argv":["/bin/pwd"],
                "placement":"split","anchor":anchor["pane"],"focus":false}),
            )
        });
        assert_eq!(result["placement"]["placed"]["kind"], kind, "{result}");
        ok(
            &rt,
            "session.wait",
            json!({"session":result["session"],"until_exit":true,"timeout_ms":5000}),
        );
        let screen = ok(&rt, "session.read", json!({"session":result["session"]}));
        // The PTY wraps long absolute paths at the starting grid width.
        let output: String = screen["text"]
            .as_str()
            .unwrap()
            .lines()
            .map(str::trim)
            .collect();
        assert_eq!(output, cwd.to_str().unwrap());
    }
}

#[test]
fn closing_an_agent_ends_its_session_after_detach_or_reattach() {
    for (from_parent, reattach) in [(false, false), (false, true), (true, false), (true, true)] {
        let rt = Runtime::new();
        let first = initial(&rt, 120, 40);
        let caller = if from_parent {
            pane_caller(&first)
        } else {
            Caller::embedded()
        };
        let agent = start(&rt, &caller, "closing", &first["pane"], "split", "right");
        let sid = agent["session"].as_str().unwrap();
        ok(&rt, "pane.detach", json!({"pane":agent["pane"]}));
        let pane = reattach.then(|| {
            let current = ok(
                &rt,
                "pane.attach",
                json!({"pane":first["pane"],"session":sid,"dir":"right"}),
            );
            assert_ne!(current["pane"], agent["pane"]);
            current["pane"].clone()
        });
        access::with_caller(Some(caller), || {
            ok(
                &rt,
                "agent.close",
                json!({"agent":"closing","confirm":true}),
            );
        });
        assert!(
            rt.session(sid).is_none(),
            "agent session still running (reattach={reattach})"
        );
        assert!(rt.session(first["session"].as_str().unwrap()).is_some());
        if let Some(pane) = pane {
            let layout = ok(&rt, "layout.get", json!({}));
            assert!(
                layout["model"]["panes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|p| p["id"] != pane)
            );
        }
    }
}

fn pane_caller(first: &Value) -> Caller {
    Caller {
        panes: Some(vec![first["pane"].as_str().unwrap().into()]),
        sessions: Some(vec![first["session"].as_str().unwrap().into()]),
        scopes: vec!["read".into(), "input".into(), "spawn".into()],
        ..Caller::full()
    }
}

#[test]
fn a_pane_token_can_use_auto_for_its_admitted_agent_start() {
    let rt = Runtime::new();
    let first = initial(&rt, 80, 40);
    let caller = pane_caller(&first);
    let direct = access::with_caller(Some(caller.clone()), || {
        rt.call("pane.split_auto", json!({"pane":first["pane"],"argv":ARGV}))
    });
    assert_eq!(direct.unwrap_err().code, "denied");
    let result = start(&rt, &caller, "child", &first["pane"], "auto", "right");
    assert!(result["pane"].is_string(), "{result}");
    assert_eq!(
        result["placement"]["available"],
        json!({"columns":80,"lines":20})
    );
}

#[test]
fn a_size_refusal_preserves_a_pane_spawn_retry_approval() {
    let rt = Runtime::new();
    let first = initial(&rt, 80, 24);
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    let caller = pane_caller(&first);
    let call = |method, args| access::with_caller(Some(caller.clone()), || rt.call(method, args));
    call("session.create", json!({"argv":ARGV})).unwrap();
    let args = json!({"pane":first["pane"],"dir":"right","argv":ARGV});
    let split = || call("pane.split", args.clone());
    let pending = split().unwrap_err();
    assert_eq!(pending.code, "approval_required");
    let id = pending
        .message
        .split_once("(request ")
        .unwrap()
        .1
        .split_once(')')
        .unwrap()
        .0;
    ok(&rt, "request.answer", json!({"id":id,"approve":true}));
    let refused = split().unwrap();
    assert_eq!(refused["placement"]["reason"], "minimum_size");
    assert_eq!(refused["placement"]["placed"]["kind"], "unplaced");
    report_grid(&rt, &first, 120, 40);
    assert!(split().unwrap()["pane"].is_string());
    assert_eq!(split().unwrap_err().code, "approval_required");
}

fn assert_grid(rt: &Arc<Runtime>, session: &Value, cols: u64, rows: u64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let got = ok(rt, "session.read", json!({"session":session}));
        if got["cols"] == cols
            && got["rows"] == rows
            && got["text"].as_str().is_some_and(|text| {
                text.lines()
                    .any(|line| line.trim() == format!("{rows} {cols}"))
            })
        {
            break;
        }
        assert!(Instant::now() < deadline, "expected {cols}x{rows}: {got}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn live_grids_keep_auto_right_and_right_then_down_readable() {
    let rt = Runtime::new();
    let caller = tool(&rt);
    let first = initial(&rt, 240, 40);
    ok(
        &rt,
        "tab.autobalance",
        json!({"tab":first["tab"],"on":false}),
    );
    let auto = start(&rt, &caller, "auto", &first["pane"], "auto", "right");
    assert_eq!(
        auto["placement"]["available"],
        json!({"columns":120,"lines":40})
    );
    assert_grid(&rt, &auto["session"], 120, 40);
    let right = start(&rt, &caller, "right", &auto["pane"], "split", "right");
    assert_eq!(
        right["placement"]["available"],
        json!({"columns":60,"lines":40})
    );
    assert_grid(&rt, &right["session"], 60, 40);
    let down = start(&rt, &caller, "down", &right["pane"], "split", "down");
    assert_eq!(
        down["placement"]["available"],
        json!({"columns":60,"lines":20})
    );
    assert_grid(&rt, &down["session"], 60, 20);
}

#[test]
fn changed_minimum_starts_headless_and_keeps_the_agent_visible() {
    let rt = Runtime::new();
    let first = initial(&rt, 100, 20);
    let caller = tool(&rt);
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.min_pane_columns","value":55}),
    );
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.min_pane_lines","value":11}),
    );
    let started = start(&rt, &caller, "headless", &first["pane"], "auto", "right");
    assert_eq!(
        started["placement"],
        json!({
            "reason":"minimum_size","needed":{"columns":55,"lines":11},"available":{"columns":50,"lines":20},
            "placed":{"kind":"headless"}
        })
    );
    assert!(started["pane"].is_null());
    assert!(
        rt.session(started["session"].as_str().unwrap())
            .unwrap()
            .pids()
            .0
            .is_some()
    );
    let list = ok(&rt, "agent.list", json!({}));
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .any(|a| a["agent"] == "headless" && a["pane"].is_null()),
        "{list}"
    );
    let sidebar = ok(&rt, "sidebar.rows", json!({}));
    assert!(
        sidebar["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["kind"] == "agent" && a["id"] == "headless"),
        "{sidebar}"
    );
}

#[test]
fn people_can_split_smaller_and_keep_the_resize_minimum() {
    let rt = Runtime::new();
    let first = initial(&rt, 80, 24);
    let caller = tool(&rt);
    let p = json!({"pane":first["pane"],"dir":"right","argv":ARGV});
    let refusal = access::with_caller(Some(caller), || ok(&rt, "pane.split", p.clone()));
    assert_eq!(refusal["placement"]["reason"], "minimum_size");
    assert_eq!(refusal["placement"]["placed"]["kind"], "unplaced");
    let made = ok(&rt, "pane.split", p);
    assert!(made["pane"].is_string());
    assert!(made["placement"].is_null());
    let resize = ok(
        &rt,
        "pane.resize_cells",
        json!({"pane":first["pane"],"cells":8,"available_cells":80}),
    );
    assert!((resize["ratio"].as_f64().unwrap() - 0.1).abs() < 1e-6);
    let below_min = rt
        .call(
            "pane.resize_cells",
            json!({"pane":first["pane"],"cells":7,"available_cells":80}),
        )
        .unwrap_err();
    assert_eq!(below_min.code, "invalid_params");
}

fn serve_once(rt: Arc<Runtime>, listener: std::os::unix::net::UnixListener) {
    use seyal_core::server;
    use std::os::unix::net::UnixListener;
    struct Once(UnixListener, std::sync::atomic::AtomicBool);
    impl server::Accept for Once {
        fn accept(&self) -> std::io::Result<Option<std::os::unix::net::UnixStream>> {
            if self.1.swap(true, std::sync::atomic::Ordering::Relaxed) {
                return Ok(None);
            }
            self.0.accept().map(|(stream, _)| Some(stream))
        }
    }
    server::serve_accepting(
        rt,
        &Once(listener, false.into()),
        seyal_core::limits::global(),
    )
    .unwrap();
}

#[test]
fn socket_grant_uses_the_same_tool_placement_policy() {
    use seyal_core::client::Client;
    use std::os::unix::net::UnixListener;
    let rt = Runtime::new();
    let first = initial(&rt, 80, 24);
    let grant = ok(
        &rt,
        "token.issue",
        json!({"label":"socket-placement","kind":"agent","subject":"socket-placement",
        "scopes":["read","control"],"ttl_secs":300}),
    );
    let sock = common::unique_dir("placement-socket").join("core.sock");
    let listener = UnixListener::bind(&sock).expect("bind real Core test socket");
    let serving = thread::spawn(move || {
        serve_once(rt, listener);
    });
    let mut c = Client::connect(&sock).unwrap();
    c.call("core.auth", json!({"token":grant["token"]}))
        .unwrap();
    let outcome = c
        .call(
            "pane.split",
            json!({"pane":first["pane"],"dir":"right","argv":ARGV}),
        )
        .unwrap();
    assert_eq!(outcome["placement"]["reason"], "minimum_size");
    drop(c);
    serving.join().unwrap();
}

#[test]
fn every_explicit_layout_entry_leaves_a_refused_tool_proposal_unpublished() {
    let rt = Runtime::new();
    let caller = tool(&rt);
    let first = initial(&rt, 80, 24);
    let ws = ok(&rt, "layout.get", json!({}))["model"]["workspaces"][0]["id"].clone();
    let second = ok(
        &rt,
        "pane.split",
        json!({"pane":first["pane"],"dir":"down","argv":ARGV}),
    );
    let other = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    report_grid(&rt, &other, 80, 24);
    let to_merge = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    let side_by_side = ok(
        &rt,
        "pane.split",
        json!({"pane":to_merge["pane"],"dir":"right","argv":ARGV}),
    );
    ok(
        &rt,
        "layout.template.save",
        json!({"name":"narrow","tab":to_merge["tab"]}),
    );
    ok(&rt, "tab.activate", json!({"tab":other["tab"]}));
    let start = ok(&rt, "layout.get", json!({}));
    let sessions = ok(&rt, "session.list", json!({})).as_array().unwrap().len();
    let marker = common::unique_dir("placement-refused").join("unexpected-launch");
    let command = json!(["/usr/bin/touch", marker]);
    let cases = [
        (
            "pane.split",
            json!({"pane":other["pane"],"dir":"right","argv":command}),
        ),
        (
            "pane.split_auto",
            json!({"pane":other["pane"],"scheme":"longest_side","cols":80,"rows":24,"argv":command}),
        ),
        ("pane.new", json!({"dir":"right","argv":command})),
        (
            "layout.template.load",
            json!({"name":"narrow","tab":first["tab"]}),
        ),
        (
            "layout.template.cycle",
            json!({"tab":first["tab"],"direction":"next"}),
        ),
        (
            "pane.retile",
            json!({"pane":second["pane"],"target":first["pane"],"edge":"right"}),
        ),
        (
            "pane.move",
            json!({"pane":second["pane"],"tab":other["tab"]}),
        ),
        (
            "layout.move",
            json!({"source":{"kind":"tab","tab":to_merge["tab"]},
            "destination":{"kind":"beside","pane":other["pane"],"edge":"right"}}),
        ),
    ];
    for (action, params) in cases {
        let result = access::with_caller(Some(caller.clone()), || ok(&rt, action, params));
        assert_eq!(
            result["placement"]["reason"], "minimum_size",
            "{action}: {result}"
        );
        assert_eq!(
            result["placement"]["placed"]["kind"], "unplaced",
            "{action}: {result}"
        );
        assert_eq!(ok(&rt, "layout.get", json!({})), start, "{action}");
        assert!(!marker.exists(), "{action} ran a refused command");
        assert_eq!(
            ok(&rt, "session.list", json!({})).as_array().unwrap().len(),
            sessions
        );
    }
    assert!(
        rt.session(side_by_side["session"].as_str().unwrap())
            .is_some()
    );
}

#[test]
fn auto_tries_down_when_right_would_be_too_narrow() {
    let rt = Runtime::new();
    let first = initial(&rt, 84, 24);
    let caller = tool(&rt);
    let auto = start(&rt, &caller, "fits-down", &first["pane"], "auto", "right");
    assert_eq!(auto["placement"]["placed"]["kind"], "pane");
    assert_eq!(
        auto["placement"]["available"],
        json!({"columns":84,"lines":12})
    );
    assert_grid(&rt, &auto["session"], 84, 12);
}

#[test]
fn existing_layout_with_smaller_panes_loads_with_its_original_order_and_ratios() {
    let path = common::unique_dir("old-layout").join("layout.json");
    std::fs::write(&path, serde_json::to_vec(&json!({
        "schema":3,"saved_by":"0.1.0","revision":7,
        "model":{
            "workspaces":[{"id":"w1","name":"original","active_tab":0,"tabs":[{
                "id":"t2","name":"older layout","root":{"type":"split","dir":"right","ratio":0.2,
                    "a":{"type":"pane","pane":"p3"},"b":{"type":"pane","pane":"p4"}},
                "focus":"p3","zoomed":null
            }]}],
            "panes":[{"id":"p3","session":"s1","title":"first"},{"id":"p4","session":"s2","title":"second"}],
            "active_workspace":0,"next":4
        }
    })).unwrap()).unwrap();
    let rt = Runtime::with_state(Some(path));
    let loaded = ok(&rt, "layout.get", json!({}));
    let root = &loaded["model"]["workspaces"][0]["tabs"][0]["root"];
    assert_eq!(root["a"]["pane"], "p3", "{loaded}");
    assert_eq!(root["b"]["pane"], "p4");
    assert!((root["ratio"].as_f64().unwrap() - 0.2).abs() < 1e-6);
}

#[test]
fn unchanged_pty_sizes_after_a_manual_split_cannot_inflate_the_tab_grid() {
    let rt = Runtime::new();
    let first = initial(&rt, 80, 24);
    let second = ok(
        &rt,
        "pane.split",
        json!({"pane":first["pane"],"dir":"right","argv":ARGV}),
    );
    // The renderer can deliver a resize from its old full-width frame after the split.
    ok(
        &rt,
        "session.resize",
        json!({"session":first["session"],"cols":80,"rows":24}),
    );
    let caller = tool(&rt);
    let result = access::with_caller(Some(caller), || {
        ok(
            &rt,
            "pane.split",
            json!({"pane":second["pane"],"dir":"down","argv":ARGV}),
        )
    });
    assert_eq!(result["placement"]["reason"], "minimum_size");
    assert_eq!(
        result["placement"]["available"],
        json!({"columns":40,"lines":12})
    );
}

#[test]
fn a_split_tab_can_shrink_then_grow_again() {
    let rt = Runtime::new();
    let first = initial(&rt, 240, 40);
    let second = ok(
        &rt,
        "pane.split",
        json!({"pane":first["pane"],"dir":"right","argv":ARGV}),
    );
    let caller = tool(&rt);
    let resize = |cols| {
        for pane in [&first, &second] {
            ok(
                &rt,
                "session.resize",
                json!({"session":pane["session"],"cols":cols,"rows":40}),
            );
            wait_for_grid(&rt, &pane["session"], cols, 40);
        }
    };
    resize(40);
    let narrow = start(&rt, &caller, "too-narrow", &first["pane"], "split", "down");
    assert_eq!(
        narrow["placement"]["available"],
        json!({"columns":40,"lines":20})
    );
    assert!(narrow["pane"].is_null());
    resize(120);
    let wide = start(&rt, &caller, "wide-again", &first["pane"], "split", "down");
    assert_eq!(wide["placement"]["placed"]["kind"], "pane", "{wide}");
    assert_grid(&rt, &wide["session"], 120, 20);
}

#[test]
fn a_restarted_split_tab_is_unknown_until_a_client_reports_again() {
    let path = common::unique_dir("placement-restart").join("layout.json");
    let first = {
        let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
        let first = initial(&rt, 240, 40);
        ok(
            &rt,
            "pane.split",
            json!({"pane":first["pane"],"dir":"right","argv":ARGV}),
        );
        rt.shutdown(Duration::from_secs(5));
        first
    };
    let rt = Runtime::try_with_state(Some(path)).unwrap();
    let restored = rt.cold_restore();
    assert_eq!(
        restored["restored"].as_array().unwrap().len(),
        2,
        "{restored}"
    );
    let started = start(
        &rt,
        &tool(&rt),
        "after-restart",
        &first["pane"],
        "split",
        "down",
    );
    assert_eq!(started["placement"]["reason"], "size_unknown", "{started}");
    assert_grid(&rt, &started["session"], 80, 24);
    report_grid(&rt, &first, 40, 12);
    let checked = start(
        &rt,
        &tool(&rt),
        "after-report",
        &first["pane"],
        "split",
        "down",
    );
    assert_eq!(checked["placement"]["reason"], "minimum_size");
}

#[test]
fn tool_auto_uses_the_tab_scheme_when_configured() {
    let rt = Runtime::new();
    let first = initial(&rt, 240, 40);
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.auto_scheme","value":"tab"}),
    );
    ok(
        &rt,
        "layout.scheme.set",
        json!({"tab":first["tab"],"scheme":"alternating"}),
    );
    ok(
        &rt,
        "tab.autobalance",
        json!({"tab":first["tab"],"on":false}),
    );
    let second = ok(
        &rt,
        "pane.split",
        json!({"pane":first["pane"],"dir":"right","argv":ARGV}),
    );
    for pane in [&first, &second] {
        ok(
            &rt,
            "session.resize",
            json!({"session":pane["session"],"cols":120,"rows":40}),
        );
        wait_for_grid(&rt, &pane["session"], 120, 40);
    }
    let started = start(
        &rt,
        &tool(&rt),
        "tab-scheme",
        &second["pane"],
        "auto",
        "right",
    );
    assert_eq!(
        started["placement"]["available"],
        json!({"columns":120,"lines":20}),
        "{started}"
    );
    assert_grid(&rt, &started["session"], 120, 20);
}

#[test]
fn closing_an_agent_ends_its_session_even_when_rebalancing_shrinks_a_pane() {
    let rt = Runtime::new();
    let first = initial(&rt, 80, 24);
    ok(
        &rt,
        "settings.set",
        json!({"key":"layout.autobalance","value":false}),
    );
    let agent = start(
        &rt,
        &Caller::full(),
        "closing",
        &first["pane"],
        "split",
        "down",
    );
    ok(
        &rt,
        "pane.split",
        json!({"pane":first["pane"],"dir":"right","ratio":0.9,"argv":ARGV}),
    );
    ok(
        &rt,
        "settings.set",
        json!({"key":"layout.autobalance","value":true}),
    );
    access::with_caller(Some(tool(&rt)), || {
        ok(
            &rt,
            "agent.close",
            json!({"agent":"closing","confirm":true}),
        );
    });
    assert!(rt.session(agent["session"].as_str().unwrap()).is_none());
    assert!(rt.call("agent.get", json!({"agent":"closing"})).is_err());
}

#[test]
fn agents_cannot_change_or_reset_the_placement_limits() {
    let rt = Runtime::new();
    let caller = tool(&rt);
    for (key, value) in [
        ("agents.min_pane_columns", 55),
        ("agents.min_pane_lines", 11),
    ] {
        ok(&rt, "settings.set", json!({"key":key,"value":value}));
        access::with_caller(Some(caller.clone()), || {
            for (action, params) in [
                ("settings.set", json!({"key":key,"value":value + 1})),
                ("settings.reset", json!({"key":key})),
                ("settings.reset", json!({"section":"agents"})),
            ] {
                assert_eq!(rt.call(action, params).unwrap_err().code, "denied");
            }
        });
        assert_eq!(ok(&rt, "settings.get", json!({"key":key}))["value"], value);
    }
}

#[test]
fn seyalctl_run_checks_refusals_in_text_json_and_wait_modes() {
    use seyal_core::server;
    use std::{
        cell::Cell,
        os::unix::net::{UnixListener, UnixStream},
        process::Command,
    };

    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"person"}));
    let pane = ok(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"cols":80,"rows":24,
        "argv":["/bin/sh","-c",r#"printf 'TOK=%s\n' "$SEYAL_PANE_TOKEN"; exec sleep 60"#]}),
    );
    report_grid(&rt, &pane, 80, 24);
    let deadline = Instant::now() + Duration::from_secs(5);
    let token = loop {
        let result = ok(&rt, "session.read", json!({"session":pane["session"]}));
        if let Some(token) = result["text"]
            .as_str()
            .and_then(|s| s.split_once("TOK="))
            .and_then(|(_, tail)| tail.split_whitespace().next())
            .filter(|s| s.starts_with("syt_"))
        {
            break token.to_owned();
        }
        assert!(Instant::now() < deadline, "pane token did not arrive");
        thread::sleep(Duration::from_millis(10));
    };
    let socket = common::unique_socket("placement-cli");
    let listener = UnixListener::bind(&socket).expect("bind real Core test socket");
    struct Limited(UnixListener, Cell<usize>);
    impl server::Accept for Limited {
        fn accept(&self) -> std::io::Result<Option<UnixStream>> {
            let remaining = self.1.get();
            if remaining == 0 {
                return Ok(None);
            }
            let (stream, _) = self.0.accept()?;
            self.1.set(remaining - 1);
            Ok(Some(stream))
        }
    }
    let serving = thread::spawn({
        let rt = rt.clone();
        move || {
            server::serve_accepting(
                rt,
                &Limited(listener, Cell::new(4)),
                seyal_core::limits::global(),
            )
            .unwrap()
        }
    });
    let run = |json, wait| {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_seyalctl"));
        cli.env("SEYAL_SOCKET", &socket)
            .env("SEYAL_PANE", pane["pane"].as_str().unwrap())
            .env("SEYAL_PANE_TOKEN", &token);
        if json {
            cli.arg("--json");
        }
        cli.arg("run");
        if wait {
            cli.args(["--wait", "--timeout", "500"]);
        }
        cli.args(["--", "/usr/bin/true"]).output().unwrap()
    };
    let person = run(false, false);
    assert!(
        person.status.success(),
        "{}",
        String::from_utf8_lossy(&person.stderr)
    );
    ok(
        &rt,
        "pane.report",
        json!({"pane":pane["pane"],"state":"idle","seq":1}),
    );
    for (json, wait) in [(false, false), (true, false), (true, true)] {
        let output = run(json, wait);
        assert!(!output.status.success(), "{output:?}");
        if json {
            let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(reply["placement"]["reason"], "minimum_size");
        }
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(
            message.contains("50 columns")
                && message.contains("10 lines")
                && message.contains("available"),
            "{message}"
        );
    }
    serving.join().unwrap();
}

#[test]
fn a_startup_grid_without_a_client_report_keeps_normal_placement() {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"headless"}));
    let reported = ok(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":ARGV}),
    );
    report_grid(&rt, &reported, 40, 24);

    let caller = tool(&rt);
    let requested = access::with_caller(Some(caller.clone()), || {
        ok(
            &rt,
            "tab.create",
            json!({"workspace":ws["workspace"],"argv":ARGV,"cols":40,"rows":24}),
        )
    });
    assert_eq!(
        requested["placement"]["reason"], "size_unknown",
        "{requested}"
    );
    assert_grid(&rt, &requested["session"], 40, 24);

    let default = ok(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":ARGV}),
    );
    for (name, first) in [("requested", requested), ("default", default)] {
        let result = start(&rt, &caller, name, &first["pane"], "split", "right");
        assert!(result["pane"].is_string(), "{result}");
        assert_eq!(
            result["placement"],
            json!({"reason":"size_unknown","needed":{"columns":50,"lines":10},
                "available":null,"placed":{"kind":"pane","pane":result["pane"]}})
        );
        assert_grid(&rt, &result["session"], 80, 24);
    }
}

#[test]
fn a_client_report_still_applies_after_the_client_disconnects() {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"client"}));
    let first = ok(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":ARGV}),
    );
    let sock = common::unique_socket("placement-last-client");
    let listener = std::os::unix::net::UnixListener::bind(&sock).expect("bind Core test socket");
    let serving = thread::spawn({
        let rt = rt.clone();
        move || serve_once(rt, listener)
    });
    let mut client = seyal_core::client::Client::connect(&sock).unwrap();
    client
        .call(
            "session.resize",
            json!({"session":first["session"],"cols":80,"rows":24}),
        )
        .unwrap();
    drop(client);
    serving.join().unwrap();

    let result = start(
        &rt,
        &tool(&rt),
        "after-disconnect",
        &first["pane"],
        "split",
        "right",
    );
    assert_eq!(result["placement"]["reason"], "minimum_size", "{result}");
}

#[test]
fn an_eighty_column_tab_cannot_give_a_tool_two_readable_side_by_side_panes() {
    let rt = Runtime::new();
    let first = initial(&rt, 80, 24);
    let result = start(
        &rt,
        &tool(&rt),
        "side-by-side",
        &first["pane"],
        "split",
        "right",
    );
    assert!(result["pane"].is_null());
    assert_eq!(
        result["placement"],
        json!({
            "reason":"minimum_size",
            "needed":{"columns":50,"lines":10},
            "available":{"columns":40,"lines":24},
            "placed":{"kind":"headless"}
        })
    );
}

#[test]
fn pane_token_sizing_follows_the_person_or_agent_who_opened_the_pane() {
    let rt = Runtime::new();
    let first = initial(&rt, 80, 24);
    let call_in = |pane: &Value, dir| {
        let grants = ok(&rt, "token.list", json!({}));
        let label = format!("pane {}", pane["pane"].as_str().unwrap());
        let grant = grants
            .as_array()
            .unwrap()
            .iter()
            .find(|grant| grant["label"] == label)
            .unwrap();
        let caller = Caller {
            token: Some(grant["token_id"].as_str().unwrap().into()),
            scopes: vec!["read".into(), "input".into(), "spawn".into()],
            panes: Some(vec![pane["pane"].as_str().unwrap().into()]),
            sessions: Some(vec![pane["session"].as_str().unwrap().into()]),
            ..Caller::full()
        };
        access::with_caller(Some(caller), || {
            let denied = rt.call(
                "settings.set",
                json!({"key":"agents.min_pane_columns","value":1}),
            );
            assert!(denied.is_err());
            ok(&rt, "pane.new", json!({"dir":dir,"argv":ARGV}))
        })
    };
    let child = call_in(&first, "right");
    assert!(child["pane"].is_string(), "{child}");
    assert!(child["placement"].is_null());
    let grandchild = call_in(&child, "right");
    assert!(grandchild["pane"].is_string(), "{grandchild}");
    ok(
        &rt,
        "pane.report",
        json!({"pane":first["pane"],"state":"idle","seq":1}),
    );
    let result = call_in(&first, "right");
    assert_eq!(result["placement"]["reason"], "minimum_size");

    let wide = initial(&rt, 240, 40);
    ok(
        &rt,
        "pane.report",
        json!({"pane":wide["pane"],"state":"idle","seq":1}),
    );
    let tool_child = call_in(&wide, "right");
    assert_eq!(tool_child["placement"]["reason"], "placed");
    ok(
        &rt,
        "session.resize",
        json!({"session":wide["session"],"cols":60,"rows":40}),
    );
    ok(
        &rt,
        "session.resize",
        json!({"session":tool_child["session"],"cols":60,"rows":40}),
    );
    wait_for_grid(&rt, &wide["session"], 60, 40);
    wait_for_grid(&rt, &tool_child["session"], 60, 40);
    let result = call_in(&tool_child, "right");
    assert_eq!(result["placement"]["reason"], "minimum_size");
}

#[test]
fn stale_resizes_for_both_panes_cannot_inflate_a_rotated_tab() {
    let rt = Runtime::new();
    let first = initial(&rt, 80, 24);
    let second = ok(
        &rt,
        "pane.split",
        json!({"pane":first["pane"],"dir":"down","argv":ARGV}),
    );
    let send_stacked_sizes = || {
        for pane in [&first, &second] {
            ok(
                &rt,
                "session.resize",
                json!({"session":pane["session"],"cols":80,"rows":12}),
            );
        }
    };
    send_stacked_sizes();
    ok(&rt, "pane.rotate_split", json!({"pane":first["pane"]}));
    send_stacked_sizes();

    let result = start(
        &rt,
        &tool(&rt),
        "after-rotate",
        &first["pane"],
        "split",
        "right",
    );
    assert_eq!(
        result["placement"]["placed"]["kind"], "headless",
        "{result}"
    );
    assert_eq!(result["placement"]["available"]["columns"], 26);
}

#[test]
fn a_managed_resize_cannot_leave_the_guard_using_an_older_wider_grid() {
    let rt = Runtime::new();
    let first = initial(&rt, 240, 40);
    let caller = tool(&rt);
    access::with_caller(Some(caller.clone()), || {
        ok(
            &rt,
            "session.resize",
            json!({"session":first["session"],"cols":80,"rows":24}),
        );
    });
    wait_for_grid(&rt, &first["session"], 80, 24);
    let started = start(
        &rt,
        &caller,
        "after-managed-resize",
        &first["pane"],
        "split",
        "right",
    );
    assert!(started["pane"].is_null(), "{started}");
    assert_eq!(
        started["placement"]["available"],
        json!({"columns":40,"lines":24})
    );
}

fn wait_for_grid(rt: &Arc<Runtime>, session: &Value, cols: u16, rows: u16) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let got = ok(rt, "session.read", json!({"session":session}));
        if got["cols"] == cols && got["rows"] == rows {
            return;
        }
        assert!(Instant::now() < deadline, "expected {cols}x{rows}: {got}");
        thread::sleep(Duration::from_millis(10));
    }
}
