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
    ok(
        rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":ARGV,"cols":cols,"rows":rows}),
    )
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

#[test]
fn socket_grant_uses_the_same_tool_placement_policy() {
    use seyal_core::{client::Client, server};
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
    struct Once(UnixListener, std::sync::atomic::AtomicBool);
    impl server::Accept for Once {
        fn accept(&self) -> std::io::Result<Option<std::os::unix::net::UnixStream>> {
            if self.1.swap(true, std::sync::atomic::Ordering::Relaxed) {
                return Ok(None);
            }
            self.0.accept().map(|(stream, _)| Some(stream))
        }
    }
    let serving = thread::spawn(move || {
        server::serve_accepting(
            rt,
            &Once(listener, false.into()),
            seyal_core::limits::global(),
        )
        .unwrap();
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
        (
            "tab.create",
            json!({"workspace":ws,"cols":49,"rows":24,"argv":command}),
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
