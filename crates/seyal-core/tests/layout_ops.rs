mod common;

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn pane_retile_action_preserves_sessions_and_places_edge_target() {
    let rt = Runtime::new();
    let ws = rt
        .call("workspace.create", json!({"name":"drop-test"}))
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
    let b = rt
        .call(
            "pane.split",
            json!({"pane":a,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = rt.call("layout.get", json!({})).unwrap();
    let sessions = [a.as_str(), b.as_str()].map(|id| {
        before["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()["session"]
            .clone()
    });
    rt.call("pane.retile", json!({"pane":a,"target":b,"edge":"left"}))
        .unwrap();
    let after = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(after["rects"][tab.as_str()][0]["pane"], a);
    assert_eq!(after["rects"][tab.as_str()][0]["rect"][0], 0.0);
    for (id, expected) in [(a, sessions[0].clone()), (b, sessions[1].clone())] {
        assert_eq!(
            after["model"]["panes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == id)
                .unwrap()["session"],
            expected
        );
    }
}

#[test]
fn navigation_resize_swap_titles_and_templates_use_runtime_actions() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"work"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let tid = tab["tab"].as_str().unwrap();
    let p1 = tab["pane"].as_str().unwrap().to_owned();
    let p2 = rt
        .call(
            "pane.split",
            json!({"pane":p1,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        rt.call("pane.cycle", json!({"pane":p1,"direction":"next"}))
            .unwrap()["pane"],
        p2
    );
    rt.call("pane.resize", json!({"pane":p1,"ratio":0.6}))
        .unwrap();
    rt.call("pane.balance", json!({"tab":tid})).unwrap();
    let before = rt.call("layout.get", json!({})).unwrap();
    let session1 = before["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == p1)
        .unwrap()["session"]
        .clone();
    rt.call("pane.swap", json!({"a":p1,"b":p2})).unwrap();
    let after = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(
        after["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == p1)
            .unwrap()["session"],
        session1
    );
    assert_eq!(
        after["rects"][tid]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pane"] == p2)
            .unwrap()["rect"][0],
        0.0
    );
    assert_eq!(
        rt.call(
            "pane.focus_directional",
            json!({"pane":p1,"direction":"left"})
        )
        .unwrap()["pane"],
        p2
    );
    assert_eq!(
        rt.call(
            "pane.focus_directional",
            json!({"pane":p1,"direction":"right","wrap":true})
        )
        .unwrap()["pane"],
        p2
    );
    assert!(
        rt.call(
            "pane.cycle",
            json!({"pane":p1,"direction":"next","wrap":false})
        )
        .is_err()
    );
    rt.call("pane.title", json!({"pane":p1,"title":"manual"}))
        .unwrap();
    rt.call("pane.title", json!({"pane":p1})).unwrap();
    rt.call("pane.multifocus", json!({"pane":p1,"selected":true}))
        .unwrap();
    rt.call("layout.template.save", json!({"name":"two-pane","tab":tid}))
        .unwrap();
    let other = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let other_id = other["tab"].as_str().unwrap();
    let op1 = other["pane"].as_str().unwrap();
    let op2 = rt
        .call(
            "pane.split",
            json!({"pane":op1,"dir":"down","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "layout.template.load",
        json!({"name":"two-pane","tab":other_id}),
    )
    .unwrap();
    let other_rects = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(other_rects["rects"][other_id].as_array().unwrap().len(), 2);
    assert_ne!(op1, op2);
    assert_eq!(
        rt.call("tab.navigate", json!({"direction":"next"}))
            .unwrap()["tab"],
        tid
    );
    assert_eq!(
        rt.call("tab.navigate", json!({"direction":"previous"}))
            .unwrap()["tab"],
        other_id
    );
    rt.call("tab.rename", json!({"tab":tid,"name":"renamed"}))
        .unwrap();
    rt.call("tab.reorder", json!({"tab":tid,"index":1}))
        .unwrap();
    assert!(
        rt.call("layout.template.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n == "two-pane")
    );
    rt.call("layout.template.load", json!({"name":"two-pane","tab":tid}))
        .unwrap();
    rt.call("layout.template.delete", json!({"name":"two-pane"}))
        .unwrap();
    rt.call("session.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .for_each(|s| {
            let _ = rt.call("session.close", json!({"session":s["session"]}));
        });
}

#[test]
fn tab_workspace_and_multifocus_operations_are_registered() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"work"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "workspace.collapse",
        json!({"workspace":ws,"collapsed":true}),
    )
    .unwrap();
    rt.call("workspace.slot", json!({"workspace":ws,"slot":3}))
        .unwrap();
    assert_eq!(
        rt.call("workspace.activate_slot", json!({"slot":3}))
            .unwrap()["workspace"],
        ws
    );
    rt.call("workspace.activate", json!({"workspace":ws}))
        .unwrap();
    assert!(
        rt.call("workspace.slot", json!({"workspace":ws,"slot":10}))
            .unwrap_err()
            .message
            .contains("1..=9")
    );
    let close_err = rt
        .call("workspace.close", json!({"workspace":ws}))
        .unwrap_err();
    assert_eq!(close_err.code, "confirmation_required");
    rt.call("workspace.close", json!({"workspace":ws,"confirm":true}))
        .unwrap();
}

#[test]
fn transfer_layout_modes_templates_and_session_names_preserve_ids() {
    let rt = Runtime::new();
    let w1 = rt.call("workspace.create", json!({"name":"one"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let w2 = rt.call("workspace.create", json!({"name":"two"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let t1 = rt
        .call(
            "tab.create",
            json!({"workspace":w1,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let t2 = rt
        .call(
            "tab.create",
            json!({"workspace":w1,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let tab1 = t1["tab"].as_str().unwrap().to_owned();
    let tab2 = t2["tab"].as_str().unwrap().to_owned();
    let p1 = t1["pane"].as_str().unwrap().to_owned();
    let p2 = rt
        .call(
            "pane.split",
            json!({"pane":p1,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    let sid = rt.call("layout.get", json!({})).unwrap()["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == p2)
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call("session.rename", json!({"session":sid,"name":"named"}))
        .unwrap();
    assert_eq!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["session"] == sid)
            .unwrap()["name"],
        "named"
    );
    rt.call("pane.move", json!({"pane":p2,"tab":tab2})).unwrap();
    let moved = rt.call("layout.get", json!({})).unwrap();
    assert_eq!(
        moved["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == p2)
            .unwrap()["session"],
        sid
    );
    rt.call(
        "layout.scheme.set",
        json!({"tab":tab2,"scheme":"longest_side"}),
    )
    .unwrap();
    let p3 = rt
        .call(
            "pane.split_auto",
            json!({"pane":p2,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    let first_rects = rt.call("layout.get", json!({})).unwrap()["rects"][tab2.as_str()].clone();
    let p2_rect = &first_rects
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == p2)
        .unwrap()["rect"];
    let p3_rect = &first_rects
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == p3)
        .unwrap()["rect"];
    assert!(p3_rect[1].as_f64().unwrap() > p2_rect[1].as_f64().unwrap());
    rt.call("pane.split_preselect", json!({"tab":tab2,"dir":"right"}))
        .unwrap();
    let p4 = rt
        .call(
            "pane.split_auto",
            json!({"pane":p3,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call("pane.rotate_split", json!({"pane":p4})).unwrap();
    let rotated = rt.call("layout.get", json!({})).unwrap()["rects"][tab2.as_str()].clone();
    let p3_after = &rotated
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == p3)
        .unwrap()["rect"];
    let p4_after = &rotated
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == p4)
        .unwrap()["rect"];
    assert!((p4_after[0].as_f64().unwrap() - p3_after[0].as_f64().unwrap()).abs() < 0.001);
    assert!(p4_after[1].as_f64().unwrap() > p3_after[1].as_f64().unwrap());
    let constrained = rt
        .call(
            "pane.resize_percent",
            json!({"pane":p4,"percent":95,"available_cells":80,"min_cells":8}),
        )
        .unwrap();
    assert!((constrained["ratio"].as_f64().unwrap() - 0.9).abs() < 0.001);
    rt.call("layout.master_stack", json!({"tab":tab2,"ratio":0.6}))
        .unwrap();
    rt.call("layout.master_stack", json!({"tab":tab2,"ratio":0.7}))
        .unwrap();
    let adjusted = rt.call("layout.get", json!({})).unwrap()["rects"][tab2.as_str()].clone();
    let master = &adjusted.as_array().unwrap()[0];
    assert!((master["rect"][2].as_f64().unwrap() - 0.7).abs() < 0.001);
    rt.call("pane.rotate_split", json!({"pane":master["pane"]}))
        .unwrap();
    let rotated = rt.call("layout.get", json!({})).unwrap();
    let rotated_master = &rotated["rects"][tab2.as_str()][0];
    assert_eq!(rotated_master["pane"], master["pane"]);
    assert_eq!(rotated_master["rect"][2], 1.0);
    assert!((rotated_master["rect"][3].as_f64().unwrap() - 0.7).abs() < 0.001);
    rt.call("layout.master_stack", json!({"tab":tab2,"ratio":0.7}))
        .unwrap();
    assert_eq!(
        rt.call("layout.get", json!({})).unwrap()["rects"][tab2.as_str()]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    rt.call("layout.master_stack", json!({"tab":tab2,"ratio":0.6}))
        .unwrap();
    rt.call("tab.set_gap", json!({"tab":tab2,"gap_cells":0}))
        .unwrap();
    rt.call("layout.columns", json!({"tab":tab2,"width":0.2}))
        .unwrap();
    assert_eq!(
        rt.call("layout.rects", json!({"tab":tab2,"cols":4,"rows":40}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    rt.call("layout.columns", json!({"tab":tab2,"width":0.5}))
        .unwrap();
    rt.call("tab.set_gap", json!({"tab":tab2,"gap_cells":2}))
        .unwrap();
    let cell_rects = rt
        .call("layout.rects", json!({"tab":tab2,"cols":100,"rows":40}))
        .unwrap();
    assert_eq!(cell_rects.as_array().unwrap().len(), 4);
    let column_cells = rt
        .call("layout.rects", json!({"tab":tab2,"cols":4,"rows":40}))
        .unwrap();
    assert!(
        column_cells
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["rect"][2].as_f64().unwrap() >= 0.25)
    );
    let a = &cell_rects[0]["rect"];
    let b = &cell_rects[1]["rect"];
    assert!(
        (b[0].as_f64().unwrap() - (a[0].as_f64().unwrap() + a[2].as_f64().unwrap() + 0.02)).abs()
            < 0.001
    );
    rt.call("layout.columns.scroll", json!({"tab":tab2,"offset":1}))
        .unwrap();
    let rects = rt.call("layout.get", json!({})).unwrap()["rects"][tab2.as_str()].clone();
    assert!(
        rects
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["rect"][0].as_f64().unwrap() < 0.0)
    );
    rt.call(
        "layout.template.save",
        json!({"name":"export-me","tab":tab2}),
    )
    .unwrap();
    assert_eq!(
        rt.call("layout.template.export", json!({"name":"export-me"}))
            .unwrap()["name"],
        "export-me"
    );
    rt.call("tab.move", json!({"tab":tab1,"workspace":w2}))
        .unwrap();
    assert!(
        rt.call("layout.get", json!({})).unwrap()["model"]["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["id"] == w2)
            .unwrap()["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == tab1)
    );
    for s in rt
        .call("session.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
    {
        let _ = rt.call("session.close", json!({"session":s["session"]}));
    }
}

#[test]
fn pane_close_retains_for_reopen_then_expires() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"undo"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let pane = tab["pane"].as_str().unwrap().to_owned();
    let session = tab["session"].as_str().unwrap().to_owned();
    rt.call("pane.close", json!({"pane":pane,"confirm":true}))
        .unwrap();
    assert_eq!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(rt.call("pane.reopen", json!({})).unwrap()["pane"], pane);
    rt.call(
        "settings.set",
        json!({"key":"mux.undo_close_secs","value":1}),
    )
    .unwrap();
    rt.call("pane.close", json!({"pane":pane,"confirm":true}))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1_200));
    assert!(rt.call("session.read", json!({"session":session})).is_err());
}

#[test]
fn broadcast_and_close_others_only_use_visible_membership() {
    let rt = Runtime::new();
    let ws = rt
        .call("workspace.create", json!({"name":"broadcast"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let p1 = tab["pane"].as_str().unwrap().to_owned();
    let p2 = rt
        .call(
            "pane.split",
            json!({"pane":p1,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call("pane.multifocus", json!({"pane":p1,"selected":true}))
        .unwrap();
    rt.call("pane.multifocus", json!({"pane":p2,"selected":true}))
        .unwrap();
    rt.call("pane.zoom_toggle", json!({"pane":p1})).unwrap();
    let sent = rt
        .call(
            "pane.broadcast_text",
            json!({"text":"echo mux-broadcast\n","confirm":true}),
        )
        .unwrap();
    assert_eq!(sent["sent"], json!([p1]));
    rt.call("pane.zoom_toggle", json!({"pane":p1})).unwrap();
    let sent = rt
        .call(
            "pane.broadcast_text",
            json!({"text":"echo mux-visible\n","confirm":true}),
        )
        .unwrap();
    assert_eq!(sent["sent"].as_array().unwrap().len(), 2);
    assert_eq!(
        rt.call("pane.close_others", json!({"pane":p1}))
            .unwrap_err()
            .code,
        "confirmation_required"
    );
    rt.call("pane.close_others", json!({"pane":p1,"confirm":true}))
        .unwrap();
    assert_eq!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn hidden_zoom_target_is_neither_broadcast_nor_auto_split() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"zoom"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let p1 = tab["pane"].as_str().unwrap().to_owned();
    let p2 = rt
        .call(
            "pane.split",
            json!({"pane":p1,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call("pane.multifocus", json!({"pane":p1,"selected":true}))
        .unwrap();
    rt.call("pane.multifocus", json!({"pane":p2,"selected":true}))
        .unwrap();
    rt.call("pane.zoom", json!({"pane":p1,"on":true})).unwrap();
    assert_eq!(
        rt.call(
            "pane.split_auto",
            json!({"pane":p2,"argv":["/bin/sh","-c","sleep 30"]})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    assert_eq!(
        rt.call(
            "pane.broadcast_text",
            json!({"text":"echo visible\n","confirm":true})
        )
        .unwrap()["sent"],
        json!([p1])
    );
    rt.call("pane.zoom", json!({"pane":p1,"on":false})).unwrap();
    rt.call("pane.terminate", json!({"pane":p2,"confirm":true}))
        .unwrap();
    let ids =
        rt.call("layout.get", json!({})).unwrap()["rects"][tab["tab"].as_str().unwrap()].clone();
    assert_eq!(
        ids.as_array()
            .unwrap()
            .iter()
            .map(|x| x["pane"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec![p1.as_str()]
    );
}

#[test]
fn last_tab_setting_controls_empty_tab_retention() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"tabs"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let id = tab["tab"].as_str().unwrap().to_owned();
    let pane = tab["pane"].as_str().unwrap().to_owned();
    rt.call(
        "pane.split",
        json!({"pane":pane,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
    )
    .unwrap();
    rt.call(
        "settings.set",
        json!({"key":"mux.last_tab_behavior","value":"keep_empty"}),
    )
    .unwrap();
    assert_eq!(
        rt.call("tab.close", json!({"tab":id,"confirm":true}))
            .unwrap()["kept_empty_tab"],
        true
    );
    assert!(
        rt.call("layout.get", json!({})).unwrap()["model"]["workspaces"][0]["tabs"][0]["root"]
            .is_null()
    );
    assert_eq!(
        rt.call("layout.get", json!({})).unwrap()["model"]["workspaces"][0]["tabs"][0]["layout_mode"],
        "bsp"
    );
    assert_eq!(
        rt.call("pane.title", json!({"pane":pane,"title":"stale"}))
            .unwrap_err()
            .code,
        "not_found"
    );
    rt.call(
        "settings.set",
        json!({"key":"mux.last_tab_behavior","value":"close_session"}),
    )
    .unwrap();
    rt.call("tab.close", json!({"tab":id,"confirm":true}))
        .unwrap();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let id = tab["tab"].as_str().unwrap().to_owned();
    rt.call(
        "settings.set",
        json!({"key":"mux.last_tab_behavior","value":"close_session"}),
    )
    .unwrap();
    rt.call("tab.close", json!({"tab":id,"confirm":true}))
        .unwrap();
    assert!(
        rt.call("layout.get", json!({})).unwrap()["model"]["workspaces"][0]["tabs"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn close_others_reorder_cell_resize_and_extreme_layout_inputs_are_safe() {
    let rt = Runtime::new();
    let ws = rt.call("workspace.create", json!({"name":"ops"})).unwrap()["workspace"]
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
    let p1 = first["pane"].as_str().unwrap().to_owned();
    let p2 = rt
        .call(
            "pane.split",
            json!({"pane":p1,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call("pane.focus", json!({"pane":p1})).unwrap();
    rt.call("pane.reorder", json!({"pane":p2,"index":0}))
        .unwrap();
    assert_eq!(
        rt.call("layout.get", json!({})).unwrap()["rects"][tab.as_str()][0]["pane"],
        p2
    );
    let layout = rt.call("layout.get", json!({})).unwrap();
    let tab_model = layout["model"]["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|w| w["tabs"].as_array().unwrap())
        .find(|t| t["id"] == tab)
        .unwrap();
    assert_eq!(tab_model["focus"], p1);
    let resized = rt
        .call(
            "pane.resize_cells",
            json!({"pane":p2,"cells":70,"available_cells":80,"min_cells":8}),
        )
        .unwrap();
    assert!((resized["ratio"].as_f64().unwrap() - 0.875).abs() < 0.001);
    let second = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    assert_eq!(
        rt.call("tab.close_others", json!({"tab":tab,"confirm":true}))
            .unwrap()["closed_panes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        rt.call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    rt.call("tab.set_gap", json!({"tab":tab,"gap_cells":64}))
        .unwrap();
    let rects = rt
        .call("layout.rects", json!({"tab":tab,"cols":128,"rows":64}))
        .unwrap();
    for item in rects.as_array().unwrap() {
        let r = item["rect"].as_array().unwrap();
        assert!(r[2].as_f64().unwrap() > 0.0);
        assert!(r[0].as_f64().unwrap() + r[2].as_f64().unwrap() <= 1.00001);
    }
    rt.call(
        "layout.columns.scroll",
        json!({"tab":tab,"offset":isize::MAX}),
    )
    .unwrap();
    assert!(!second["tab"].as_str().unwrap().is_empty());
}

#[test]
fn pane_transfers_and_mode_restores_keep_each_live_pane_once() {
    let rt = Runtime::new();
    let ws = rt
        .call("workspace.create", json!({"name":"transfers"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let a = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let p1 = a["pane"].as_str().unwrap().to_owned();
    let p2 = rt
        .call(
            "pane.split",
            json!({"pane":p1,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    let b = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    let tab_b = b["tab"].as_str().unwrap().to_owned();
    let p3 = b["pane"].as_str().unwrap().to_owned();
    rt.call("pane.move", json!({"pane":p1,"tab":tab_b}))
        .unwrap();
    let layout = rt.call("layout.get", json!({})).unwrap();
    assert!(
        layout["rects"][a["tab"].as_str().unwrap()]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["pane"] == p2)
    );
    let rects = layout["rects"][tab_b.as_str()].as_array().unwrap();
    assert!(rects.iter().any(|x| x["pane"] == p1));
    assert!(rects.iter().any(|x| x["pane"] == p3));
    let p4 = rt
        .call(
            "pane.split",
            json!({"pane":p1,"dir":"down","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    let restored = rt.call("layout.get", json!({})).unwrap()["rects"][tab_b.as_str()].clone();
    assert!(restored.as_array().unwrap().iter().any(|x| x["pane"] == p4));
    rt.call("layout.master_stack", json!({"tab":tab_b,"ratio":0.6}))
        .unwrap();
    rt.call("layout.master_stack", json!({"tab":tab_b,"ratio":0.6}))
        .unwrap();
    let layout = rt.call("layout.get", json!({})).unwrap();
    let mut ids: Vec<_> = layout["rects"][tab_b.as_str()]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["pane"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    let mut expected = [p1.as_str(), p3.as_str(), p4.as_str()];
    expected.sort_unstable();
    assert_eq!(ids, expected);
}

#[test]
fn explicit_tab_names_remain_custom_even_when_they_look_automatic() {
    let rt = Runtime::new();
    let workspace = rt
        .call("workspace.create", json!({"name": "Tabs"}))
        .unwrap()["workspace"]
        .clone();
    for name in ["Terminal", "Shell", "~"] {
        rt.call(
            "tab.create",
            json!({"workspace": workspace, "name": name, "argv": ["/bin/cat"]}),
        )
        .unwrap();
    }
    rt.call(
        "tab.create",
        json!({"workspace": workspace, "argv": ["/bin/cat"]}),
    )
    .unwrap();

    let layout = rt.call("layout.get", json!({})).unwrap();
    let tabs = layout["model"]["workspaces"][0]["tabs"].as_array().unwrap();
    for (tab, name) in tabs.iter().zip(["Terminal", "Shell", "~"]) {
        assert_eq!(tab["name"], name);
        assert_eq!(tab["name_is_custom"], true);
    }
    assert_eq!(tabs.len(), 4);
    assert_eq!(tabs[3]["name"], "tab");
    assert!(tabs[3].get("name_is_custom").is_none());
}

fn workspace_names(rt: &std::sync::Arc<Runtime>) -> Vec<String> {
    rt.call("layout.get", json!({})).unwrap()["model"]["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["name"].as_str().unwrap().to_owned())
        .collect()
}

/// A workspace with one tab holding one pane: (workspace id, pane id).
fn workspace_with_pane(rt: &std::sync::Arc<Runtime>, name: &str) -> (String, String) {
    let ws = rt.call("workspace.create", json!({"name":name})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    (ws, tab["pane"].as_str().unwrap().to_owned())
}

#[test]
fn closing_a_last_pane_can_close_only_its_own_empty_workspace() {
    let rt = Runtime::new();
    // An empty workspace made on purpose, and one that keeps a pane.
    rt.call("workspace.create", json!({"name":"deliberately-empty"}))
        .unwrap();
    workspace_with_pane(&rt, "keep");
    // Without the flag the workspace keeps its empty tab, as before.
    let (_, lone) = workspace_with_pane(&rt, "lone");
    let plain = rt
        .call("pane.close", json!({"pane":lone,"confirm":true}))
        .unwrap();
    assert!(plain["closed_workspace"].is_null());
    assert!(workspace_names(&rt).contains(&"lone".to_owned()));
    // With it, only the pane's own workspace goes; the unrelated empty one stays.
    let (_, lone) = workspace_with_pane(&rt, "lone2");
    let reply = rt
        .call(
            "pane.close",
            json!({"pane":lone,"confirm":true,"close_empty_workspace":true}),
        )
        .unwrap();
    assert!(reply["closed_workspace"].is_string());
    let names = workspace_names(&rt);
    assert!(!names.contains(&"lone2".to_owned()));
    assert!(names.contains(&"deliberately-empty".to_owned()));
    assert!(names.contains(&"keep".to_owned()));
    // Nothing is retained to reopen once the workspace is gone.
    assert_eq!(reply["retained_secs"], 0);
    // (The earlier plain close is still undoable; this pane is not.)
    let reopened = rt.call("pane.reopen", json!({}));
    assert!(reopened.is_ok_and(|r| r["pane"] != lone));
}

#[test]
fn a_workspace_that_keeps_another_pane_is_not_closed_by_a_pane_close() {
    let rt = Runtime::new();
    let (ws, first) = workspace_with_pane(&rt, "two-tabs");
    rt.call(
        "tab.create",
        json!({"workspace":ws,"argv":["/bin/sh","-c","sleep 30"]}),
    )
    .unwrap();
    let reply = rt
        .call(
            "pane.close",
            json!({"pane":first,"confirm":true,"close_empty_workspace":true}),
        )
        .unwrap();
    assert!(reply["closed_workspace"].is_null());
    assert!(workspace_names(&rt).contains(&"two-tabs".to_owned()));
}

#[test]
fn the_only_workspace_is_never_closed_by_a_pane_close() {
    let rt = Runtime::new();
    let (_, pane) = workspace_with_pane(&rt, "solo");
    // Drop every other workspace so this one is the last.
    let layout = rt.call("layout.get", json!({})).unwrap();
    for w in layout["model"]["workspaces"].as_array().unwrap() {
        if w["name"] != "solo" {
            rt.call(
                "workspace.close",
                json!({"workspace":w["id"],"confirm":true}),
            )
            .unwrap();
        }
    }
    let reply = rt
        .call(
            "pane.terminate",
            json!({"pane":pane,"confirm":true,"close_empty_workspace":true}),
        )
        .unwrap();
    assert!(reply["closed_workspace"].is_null());
    assert_eq!(workspace_names(&rt), ["solo"]);
}

/// Closes a split pane of `ws`'s first tab (so it can be undone) and returns the kept pane.
fn close_a_split_of(rt: &std::sync::Arc<Runtime>, kept: &str) {
    let split = rt
        .call(
            "pane.split",
            json!({"pane":kept,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    rt.call("pane.close", json!({"pane":split["pane"],"confirm":true}))
        .unwrap();
}

#[test]
fn closing_a_workspace_forgets_the_undo_entries_of_its_vanished_tabs() {
    for via_workspace_close in [false, true] {
        let rt = Runtime::new();
        let (_, older_kept) = workspace_with_pane(&rt, "older");
        let older_split = rt
            .call(
                "pane.split",
                json!({"pane":older_kept,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
            )
            .unwrap()["pane"]
            .clone();
        rt.call("pane.close", json!({"pane":older_split,"confirm":true}))
            .unwrap();
        let (doomed, only) = workspace_with_pane(&rt, "doomed");
        close_a_split_of(&rt, &only);
        if via_workspace_close {
            rt.call(
                "workspace.close",
                json!({"workspace":doomed,"confirm":true}),
            )
            .unwrap();
        } else {
            rt.call(
                "pane.close",
                json!({"pane":only,"confirm":true,"close_empty_workspace":true}),
            )
            .unwrap();
        }
        // The newest undo entry belonged to the vanished tab: reopening restores the older one
        // instead of failing on the missing tab and blocking it.
        let reopened = rt
            .call("pane.reopen", json!({}))
            .unwrap_or_else(|e| panic!("reopen failed ({via_workspace_close}): {}", e.message));
        assert_eq!(reopened["pane"], older_split, "{reopened}");
    }
}

#[test]
fn reopening_a_tab_preserves_older_undo_entries_and_discards_stale_splits() {
    let rt = Runtime::new();
    let (older, older_kept) = workspace_with_pane(&rt, "older");
    let split = rt
        .call(
            "pane.split",
            json!({"pane":older_kept,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap()["pane"]
        .clone();
    rt.call("pane.close", json!({"pane":split,"confirm":true}))
        .unwrap();
    // A second tab whose split pane is closed (undoable), then the whole tab is closed.
    let tab = rt
        .call(
            "tab.create",
            json!({"workspace":older,"argv":["/bin/sh","-c","sleep 30"]}),
        )
        .unwrap();
    close_a_split_of(&rt, tab["pane"].as_str().unwrap());
    rt.call("tab.close", json!({"tab":tab["tab"],"confirm":true}))
        .unwrap();
    let reopened = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(reopened["pane"], tab["pane"], "{reopened}");
    assert_eq!(reopened["panes"], json!([tab["pane"]]), "{reopened}");
    let older_reopened = rt.call("pane.reopen", json!({})).unwrap();
    assert_eq!(older_reopened["pane"], split, "{older_reopened}");
}

#[test]
fn a_new_workspace_takes_the_next_free_quick_slot_and_explicit_slots_win() {
    let rt = Runtime::new();
    let make = |name: &str| {
        rt.call("workspace.create", json!({"name": name})).unwrap()["workspace"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let slot_of = |id: &str| {
        let layout = rt.call("layout.get", json!({})).unwrap();
        layout["model"]["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["id"] == id)
            .unwrap()["quick_slot"]
            .clone()
    };
    let (a, b) = (make("a"), make("b"));
    assert_eq!((slot_of(&a), slot_of(&b)), (json!(1), json!(2)));
    // The person moves `a` to slot 4: it keeps it, and slot 1 is free for the next one.
    rt.call("workspace.slot", json!({"workspace": a, "slot": 4}))
        .unwrap();
    let c = make("c");
    assert_eq!((slot_of(&a), slot_of(&c)), (json!(4), json!(1)));
    // With all nine taken a new workspace has none.
    let ids: Vec<String> = (0..6).map(|n| make(&format!("w{n}"))).collect();
    assert_eq!(slot_of(&ids[5]), json!(9));
    assert_eq!(slot_of(&make("extra")), json!(null));
}

fn pane_ids(rt: &std::sync::Arc<Runtime>) -> Vec<String> {
    rt.call("layout.get", json!({})).unwrap()["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect()
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !done() {
        assert!(std::time::Instant::now() < end, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// A tab with a default shell that stays, a split beside it, and the split's session id. The
/// shell is `/bin/sh` so the test needs no user rc files.
fn shell_fixture(rt: &std::sync::Arc<Runtime>) -> (String, String, String) {
    rt.call(
        "settings.set",
        json!({"key":"shell.program","value":"/bin/sh"}),
    )
    .unwrap();
    let ws = rt.call("workspace.create", json!({"name":"exit"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let keep = rt.call("tab.create", json!({"workspace":ws})).unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_owned();
    let split = rt
        .call("pane.split", json!({"pane":keep,"dir":"right"}))
        .unwrap();
    (
        keep,
        split["pane"].as_str().unwrap().to_owned(),
        split["session"].as_str().unwrap().to_owned(),
    )
}

fn type_exit(rt: &std::sync::Arc<Runtime>, session: &str, code: u32) {
    // Let the shell reach its prompt first, so the line is read as input.
    std::thread::sleep(std::time::Duration::from_millis(500));
    rt.call(
        "session.send_text",
        json!({"session":session,"text":format!("exit {code}\n")}),
    )
    .unwrap();
}

#[test]
fn typing_exit_closes_the_pane_whatever_the_exit_code_when_set_to_always() {
    let rt = Runtime::new();
    rt.call(
        "settings.set",
        json!({"key":"mux.close_on_exit","value":"always"}),
    )
    .unwrap();
    let (keep, gone, session) = shell_fixture(&rt);
    type_exit(&rt, &session, 0);
    wait_until("the exited pane closes", || !pane_ids(&rt).contains(&gone));
    assert!(pane_ids(&rt).contains(&keep), "the other pane stays");
    let failed = rt
        .call("pane.split", json!({"pane":keep,"dir":"right"}))
        .unwrap();
    type_exit(&rt, failed["session"].as_str().unwrap(), 3);
    let failed = failed["pane"].as_str().unwrap().to_owned();
    wait_until("a failed exit closes too", || {
        !pane_ids(&rt).contains(&failed)
    });
}

#[test]
fn the_default_closes_on_a_clean_exit_and_keeps_a_failed_pane_until_always() {
    let rt = Runtime::new();
    let (keep, gone, clean_session) = shell_fixture(&rt);
    type_exit(&rt, &clean_session, 0);
    wait_until("a clean exit closes", || !pane_ids(&rt).contains(&gone));
    let split = rt
        .call("pane.split", json!({"pane":keep,"dir":"right"}))
        .unwrap();
    let (failed, session) = (
        split["pane"].as_str().unwrap().to_owned(),
        split["session"].as_str().unwrap().to_owned(),
    );
    type_exit(&rt, &session, 3);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(
        pane_ids(&rt).contains(&failed),
        "the default keeps a failure"
    );
    rt.call(
        "settings.set",
        json!({"key":"mux.close_on_exit","value":"always"}),
    )
    .unwrap();
    wait_until("the failed pane closes", || {
        !pane_ids(&rt).contains(&failed)
    });
}

#[test]
fn close_on_exit_never_keeps_the_pane() {
    let rt = Runtime::new();
    let (_keep, done, session) = shell_fixture(&rt);
    rt.call(
        "settings.set",
        json!({"key":"mux.close_on_exit","value":"never"}),
    )
    .unwrap();
    type_exit(&rt, &session, 0);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(pane_ids(&rt).contains(&done));
}

#[test]
fn a_command_started_with_its_own_program_stays_readable_after_it_exits() {
    let rt = Runtime::new();
    let (keep, _gone, _session) = shell_fixture(&rt);
    let cmd = rt
        .call(
            "pane.split",
            json!({"pane":keep,"dir":"down","argv":["/bin/sh","-c","echo marker-356; exit 0"]}),
        )
        .unwrap();
    let (pane, session) = (
        cmd["pane"].as_str().unwrap().to_owned(),
        cmd["session"].as_str().unwrap().to_owned(),
    );
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(
        pane_ids(&rt).contains(&pane),
        "an explicit command is not closed"
    );
    let read = rt.call("session.read", json!({"session":session})).unwrap();
    assert!(read["text"].as_str().unwrap().contains("marker-356"));
}
