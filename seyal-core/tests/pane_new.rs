mod common;

use std::time::Duration;

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn an_agent_can_open_a_pane_say_hi_and_the_layout_shows_it() {
    let rt = Runtime::new();
    // No workspace yet: the call creates one, like a fresh app.
    let a = rt
        .call("pane.new", json!({"argv":["/bin/sh"],"title":"hello"}))
        .unwrap();
    let b = rt
        .call(
            "pane.new",
            json!({"argv":["/bin/sh"],"text":"echo hi from seyal\n","dir":"down"}),
        )
        .unwrap();
    assert_ne!(a["pane"], b["pane"]);
    let w = rt
        .call(
            "session.wait",
            json!({"session": b["session"], "contains": "hi from seyal", "timeout_ms": 10000}),
        )
        .unwrap();
    assert_eq!(w["matched"], true, "{w}");
    let layout = rt.call("layout.get", json!({})).unwrap();
    let tab = &layout["model"]["workspaces"][0]["tabs"][0];
    assert_eq!(
        tab["root"]["type"], "split",
        "the second pane split the first: {tab}"
    );
    assert_eq!(tab["focus"], b["pane"], "the new pane takes focus");
    assert_eq!(
        layout["rects"][tab["id"].as_str().unwrap()],
        json!([
            {"pane": a["pane"], "rect": [0.0, 0.0, 1.0, 0.5]},
            {"pane": b["pane"], "rect": [0.0, 0.5, 1.0, 0.5]}
        ])
    );
    // A new tab is one call too.
    let t = rt
        .call("pane.new", json!({"argv":["/bin/sh"],"tab":true}))
        .unwrap();
    assert!(t["pane"].is_string());
    let bad = rt.call("pane.new", json!({"float":true})).unwrap_err();
    assert_eq!(bad.code, "invalid_params");
    let layout = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(
        layout["model"]["workspaces"][0]["tabs"][1]["root"]["pane"],
        t["pane"]
    );
    let bad = rt.call("pane.new", json!({"dir":"diagonal"})).unwrap_err();
    assert_eq!(bad.code, "invalid_params");
    std::thread::sleep(Duration::from_millis(50));
}

#[test]
fn waiting_for_a_pane_command_returns_its_exit_code() {
    let rt = Runtime::new();
    let a = rt
        .call(
            "pane.new",
            json!({"argv":["/bin/sh","-c","echo done; sleep 0.2; exit 7"]}),
        )
        .unwrap();
    let w = rt
        .call(
            "session.wait",
            json!({"session": a["session"], "until_exit": true, "timeout_ms": 10000}),
        )
        .unwrap();
    assert_eq!(w["exited"], true, "{w}");
    assert_eq!(w["exit_code"], 7, "{w}");
    assert_eq!(w["timed_out"], false);
}
