mod common;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn two_panes(rt: &std::sync::Arc<Runtime>) -> (String, String, String) {
    let ws = rt
        .call("workspace.create", json!({"name":"float-test"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let first = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let tab = first["tab"].as_str().unwrap().to_owned();
    let a = first["pane"].as_str().unwrap().to_owned();
    (tab, a, String::new())
}

fn split(rt: &std::sync::Arc<Runtime>, pane: &str) -> String {
    rt.call(
        "pane.split",
        json!({"pane":pane,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
    )
    .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn session_of(layout: &Value, pane: &str) -> Value {
    layout["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == pane)
        .unwrap()["session"]
        .clone()
}

#[test]
fn float_dock_and_rect_actions_keep_the_session_and_clamp() {
    let rt = Runtime::new();
    let (tab, a, _) = two_panes(&rt);
    // One pane: nothing to pop out of.
    let e = rt.call("pane.float", json!({"pane":a})).unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert!(e.message.contains("one pane"), "{}", e.message);
    let b = split(&rt, &a);
    let before = rt.call("layout.get", json!({})).unwrap();

    let f = rt.call("pane.float", json!({"pane":b})).unwrap();
    assert_eq!(f["floating"], true);
    let up = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(
        up["model"]["workspaces"][0]["tabs"][0]["floating"]["pane"],
        b
    );
    assert_eq!(
        up["rects"][tab.as_str()][0]["rect"],
        json!([0.0, 0.0, 1.0, 1.0])
    );
    assert_eq!(up["rects"][tab.as_str()][1]["pane"], b);
    assert_eq!(session_of(&up, &b), session_of(&before, &b));

    let r = rt
        .call(
            "pane.float_rect",
            json!({"pane":b,"rect":[0.9,0.9,0.5,0.5]}),
        )
        .unwrap();
    assert_eq!(r["rect"], json!([0.5, 0.5, 0.5, 0.5]));
    assert!(
        rt.call(
            "pane.float_rect",
            json!({"pane":a,"rect":[0.1,0.1,0.5,0.5]})
        )
        .is_err()
    );

    rt.call("pane.dock", json!({"pane":b})).unwrap();
    let down = rt.call("layout.get", json!({})).unwrap();
    assert!(
        down["model"]["workspaces"][0]["tabs"][0]
            .get("floating")
            .is_none()
    );
    assert_eq!(down["rects"], before["rects"]);
    assert_eq!(session_of(&down, &b), session_of(&before, &b));
    assert!(rt.call("pane.dock", json!({"pane":b})).is_err());

    // The toggle pops out the focused pane and docks it again.
    assert_eq!(
        rt.call("pane.float_toggle", json!({"pane":b})).unwrap()["floating"],
        true
    );
    assert_eq!(
        rt.call("pane.float_toggle", json!({"pane":b})).unwrap()["floating"],
        false
    );
}

#[test]
fn a_floating_pane_survives_a_restart_and_an_old_layout_loads() {
    let dir = std::env::temp_dir().join(format!("seyal-float-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("layout.json");
    let (tab, b) = {
        let rt = Runtime::with_state(Some(state.clone()));
        let (tab, a, _) = two_panes(&rt);
        let b = split(&rt, &a);
        rt.call("pane.float", json!({"pane":b,"rect":[0.1,0.2,0.4,0.5]}))
            .unwrap();
        (tab, b)
    };
    let saved: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    let f = &saved["model"]["workspaces"][0]["tabs"][0]["floating"];
    assert_eq!(f["pane"], b);
    let again = Runtime::with_state(Some(state.clone()));
    let l = again.call("layout.get", json!({})).unwrap();
    let rects = l["rects"][tab.as_str()].as_array().unwrap();
    assert_eq!(rects[1]["pane"], b);
    let r: Vec<f64> = rects[1]["rect"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    for (got, want) in r.iter().zip([0.1, 0.2, 0.4, 0.5]) {
        assert!((got - want).abs() < 1e-6, "{r:?}");
    }
    drop(again);

    // A snapshot written before floating panes existed has no field and loads tiled.
    let mut old = saved.clone();
    old["model"]["workspaces"][0]["tabs"][0]
        .as_object_mut()
        .unwrap()
        .remove("floating");
    std::fs::write(&state, serde_json::to_vec(&old).unwrap()).unwrap();
    let rt = Runtime::with_state(Some(state));
    let l = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(l["rects"][tab.as_str()].as_array().unwrap().len(), 2);
    assert_eq!(
        l["rects"][tab.as_str()][1]["rect"],
        json!([0.5, 0.0, 0.5, 1.0])
    );
}
