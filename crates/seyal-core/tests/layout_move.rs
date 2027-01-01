mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

const ARGV: [&str; 3] = ["/bin/sh", "-c", "exec sleep 60"];

fn ok(rt: &Arc<Runtime>, method: &str, p: Value) -> Value {
    rt.call(method, p)
        .unwrap_or_else(|e| panic!("{method}: {e}"))
}

#[test]
fn move_undo_restores_broadcast_selection_and_tab_history() {
    let rt = Runtime::new();
    let target = ok(&rt, "workspace.create", json!({"name":"destination"}));
    let destination = ok(
        &rt,
        "tab.create",
        json!({"workspace":target["workspace"],"argv":ARGV}),
    );
    let ws = ok(&rt, "workspace.create", json!({"name":"before"}));
    let tab = |name| {
        let created = ok(
            &rt,
            "tab.create",
            json!({"workspace":ws["workspace"],"name":name,"argv":ARGV}),
        );
        ok(&rt, "tab.activate", json!({"tab":created["tab"]}));
        created
    };
    let previous = tab("previous");
    let current = tab("current");
    let split = ok(
        &rt,
        "pane.split",
        json!({"pane":current["pane"],"dir":"right","argv":ARGV}),
    );
    let next = tab("next");
    let step = |direction| ok(&rt, "tab.history", json!({"direction":direction}))["tab"].clone();
    assert_eq!(step("back"), current["tab"]);
    for pane in [&current["pane"], &split["pane"]] {
        ok(&rt, "pane.multifocus", json!({"pane":pane,"selected":true}));
    }
    let moved = ok(
        &rt,
        "layout.move",
        json!({"source":{"kind":"pane","pane":split["pane"]},
        "destination":{"kind":"tab","tab":destination["tab"]},"focus":true}),
    );
    ok(&rt, "layout.move", json!({"restore":moved["undo"]}));
    let layout = ok(&rt, "layout.get", json!({}));
    let panes = layout["model"]["panes"].as_array().unwrap();
    for pane in [&current["pane"], &split["pane"]] {
        assert_eq!(
            panes.iter().find(|p| &p["id"] == pane).unwrap()["selected"],
            true
        );
    }
    assert_eq!(step("back"), previous["tab"]);
    assert_eq!(step("forward"), current["tab"]);
    assert_eq!(step("forward"), next["tab"]);
}

#[test]
fn every_move_destination_round_trips_order_ratios_and_processes() {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"start"}))["workspace"].clone();
    let first = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    let other = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    ok(
        &rt,
        "tab.autobalance",
        json!({"tab":first["tab"],"on":false}),
    );
    let split = ok(
        &rt,
        "pane.split",
        json!({"pane":first["pane"],"dir":"down","ratio":0.37,"argv":ARGV}),
    );
    let live = [&first, &other, &split].map(|p| {
        let id = p["session"].as_str().unwrap();
        (id, rt.session(id).unwrap().pids().0.unwrap())
    });
    let before = ok(&rt, "layout.get", json!({}));
    for source in [
        json!({"kind":"pane","pane":split["pane"]}),
        json!({"kind":"tab","tab":first["tab"]}),
    ] {
        for destination in [
            json!({"kind":"new_tab","workspace":ws,"index":1}),
            json!({"kind":"beside","pane":other["pane"],"edge":"left"}),
            json!({"kind":"beside","pane":other["pane"],"edge":"right"}),
            json!({"kind":"beside","pane":other["pane"],"edge":"top"}),
            json!({"kind":"beside","pane":other["pane"],"edge":"bottom"}),
            json!({"kind":"tab","tab":other["tab"]}),
            json!({"kind":"new_workspace","name":"moved"}),
        ] {
            let moved = ok(
                &rt,
                "layout.move",
                json!({"source":source,"destination":destination}),
            );
            assert_eq!(moved["previous"]["tab"], first["tab"], "{moved}");
            assert_eq!(moved["previous"]["tab_index"], 0);
            assert!(moved["previous"]["rects"].is_array(), "{moved}");
            let placed = ok(&rt, "layout.get", json!({}));
            assert_ne!(placed["model"]["workspaces"], before["model"]["workspaces"]);
            let workspaces = placed["model"]["workspaces"].as_array().unwrap();
            let workspace = workspaces
                .iter()
                .find(|w| w["id"] == moved["workspace"])
                .unwrap();
            match destination["kind"].as_str().unwrap() {
                "new_tab" => {
                    assert_eq!(workspace["id"], ws);
                    assert_eq!(workspace["tabs"][1]["id"], moved["tab"]);
                }
                "new_workspace" => {
                    assert_ne!(workspace["id"], ws);
                    assert_eq!(workspace["name"], "moved");
                    assert_eq!(workspace["tabs"][0]["id"], moved["tab"]);
                }
                "tab" => assert_eq!(moved["tab"], other["tab"]),
                "beside" => {
                    assert_eq!(moved["tab"], other["tab"]);
                    let rects = placed["rects"][moved["tab"].as_str().unwrap()]
                        .as_array()
                        .unwrap();
                    let center = |pane: &Value, axis: usize| {
                        let rect = &rects.iter().find(|r| &r["pane"] == pane).unwrap()["rect"];
                        rect[axis].as_f64().unwrap() + rect[axis + 2].as_f64().unwrap() / 2.
                    };
                    let edge = destination["edge"].as_str().unwrap();
                    let axis = usize::from(matches!(edge, "top" | "bottom"));
                    let moved_center = center(&split["pane"], axis);
                    let anchor_center = center(&other["pane"], axis);
                    assert_eq!(moved_center < anchor_center, matches!(edge, "left" | "top"));
                }
                kind => panic!("missing assertions for {kind}"),
            }
            ok(&rt, "layout.move", json!({"restore":moved["undo"]}));
            let after = ok(&rt, "layout.get", json!({}));
            assert_eq!(
                after["model"]["workspaces"], before["model"]["workspaces"],
                "{source} -> {destination}"
            );
            assert_eq!(after["rects"], before["rects"]);
            for (id, pid) in live {
                assert_eq!(rt.session(id).unwrap().pids().0, Some(pid));
            }
        }
    }
}

#[test]
fn moving_the_only_pane_closes_its_tab_and_undo_restores_it() {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"start"}))["workspace"].clone();
    let first = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    let target = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    let before = ok(&rt, "layout.get", json!({}));
    let moved = ok(
        &rt,
        "layout.move",
        json!({
            "source":{"kind":"pane","pane":first["pane"]},
            "destination":{"kind":"tab","tab":target["tab"]}
        }),
    );
    assert!(rt.call("tab.get", json!({"tab":first["tab"]})).is_err());
    ok(&rt, "layout.move", json!({"restore":moved["undo"]}));
    assert_eq!(
        ok(&rt, "layout.get", json!({}))["model"]["workspaces"],
        before["model"]["workspaces"]
    );
}

#[test]
fn an_intervening_layout_edit_invalidates_the_receipt() {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"start"}))["workspace"].clone();
    let first = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    let moved = ok(
        &rt,
        "layout.move",
        json!({
            "source":{"kind":"tab","tab":first["tab"]},
            "destination":{"kind":"new_workspace","name":"moved"}
        }),
    );
    ok(
        &rt,
        "tab.rename",
        json!({"tab":first["tab"],"name":"edited after move"}),
    );
    let failed = rt
        .call("layout.move", json!({"restore":moved["undo"]}))
        .unwrap_err();
    assert_eq!(failed.code, "conflict");
}

#[test]
fn vertical_edge_moves_use_tiled_geometry_and_restore_a_zoomed_columns_tab() {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"start"}))["workspace"].clone();
    let first = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    let target = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    ok(
        &rt,
        "layout.columns",
        json!({"tab":target["tab"],"width":0.5}),
    );
    ok(&rt, "pane.zoom", json!({"pane":target["pane"],"on":true}));
    let before = ok(&rt, "layout.get", json!({}));
    let joined = ok(
        &rt,
        "layout.move",
        json!({
            "source":{"kind":"pane","pane":first["pane"]},
            "destination":{"kind":"tab","tab":target["tab"]}
        }),
    );
    let joined_layout = ok(&rt, "layout.get", json!({}));
    let rects = joined_layout["rects"][target["tab"].as_str().unwrap()]
        .as_array()
        .unwrap();
    assert_eq!(rects.len(), 2, "{joined_layout}");
    ok(&rt, "layout.move", json!({"restore":joined["undo"]}));

    let moved = ok(
        &rt,
        "layout.move",
        json!({
            "source":{"kind":"pane","pane":first["pane"]},
            "destination":{"kind":"beside","pane":target["pane"],"edge":"bottom"}
        }),
    );
    let after = ok(&rt, "layout.get", json!({}));
    let rects = &after["rects"][target["tab"].as_str().unwrap()];
    assert_eq!(
        rects[0],
        json!({"pane":target["pane"],"rect":[0.,0.,1.,0.5]})
    );
    assert_eq!(
        rects[1],
        json!({"pane":first["pane"],"rect":[0.,0.5,1.,0.5]})
    );
    ok(&rt, "layout.move", json!({"restore":moved["undo"]}));
    assert_eq!(
        ok(&rt, "layout.get", json!({}))["model"]["workspaces"],
        before["model"]["workspaces"]
    );
}

fn tool_move(rt: &Arc<Runtime>, p: Value) -> Value {
    use seyal_core::access::{self, Caller};
    let caller = Caller {
        scopes: ["control".into()].into(),
        ..Caller::full()
    };
    access::with_caller(Some(caller), || ok(rt, "layout.move", p))
}

#[test]
fn a_tool_move_keeps_the_active_workspace_tab_and_pane_until_focus_is_requested() {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"start"}))["workspace"].clone();
    let first = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    let other = ok(&rt, "workspace.create", json!({"name":"other"}))["workspace"].clone();
    let moved = ok(&rt, "tab.create", json!({"workspace":other,"argv":ARGV}));
    ok(&rt, "tab.activate", json!({"tab":first["tab"]}));
    let request = json!({"source":{"kind":"pane","pane":moved["pane"]},
        "destination":{"kind":"beside","pane":first["pane"],"edge":"bottom"}});
    let result = tool_move(&rt, request.clone());
    let layout = ok(&rt, "layout.get", json!({}));
    let model = &layout["model"];
    let workspace = &model["workspaces"][model["active_workspace"].as_u64().unwrap() as usize];
    let tab = &workspace["tabs"][workspace["active_tab"].as_u64().unwrap() as usize];
    assert_eq!(workspace["id"], ws);
    assert_eq!(tab["id"], first["tab"]);
    assert_eq!(tab["focus"], first["pane"]);
    tool_move(&rt, json!({"restore":result["undo"]}));

    tool_move(&rt, request);
    ok(&rt, "pane.focus", json!({"pane":first["pane"]}));
    tool_move(
        &rt,
        json!({
            "source":{"kind":"pane","pane":moved["pane"]},
            "destination":{"kind":"beside","pane":first["pane"],"edge":"top"},
            "focus":true
        }),
    );
    let layout = ok(&rt, "layout.get", json!({}));
    assert_eq!(
        layout["model"]["workspaces"][0]["tabs"][0]["focus"],
        moved["pane"]
    );
}

#[test]
fn a_tools_bound_receipt_restores_its_previous_small_pane() {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"start"}))["workspace"].clone();
    let first = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    let small = ok(
        &rt,
        "pane.split",
        json!({"pane":first["pane"],"dir":"right","argv":ARGV}),
    );
    let before = ok(&rt, "layout.get", json!({}));
    let moved = tool_move(
        &rt,
        json!({"source":{"kind":"pane","pane":small["pane"]},
        "destination":{"kind":"new_tab","workspace":ws,"index":1}}),
    );
    let restored = tool_move(&rt, json!({"restore":moved["undo"]}));
    assert_eq!(restored["restored"], true, "{restored}");
    assert_eq!(ok(&rt, "layout.get", json!({}))["rects"], before["rects"]);
}

#[test]
fn a_tool_move_reports_the_destination_tabs_size() {
    for report_destination in [true, false] {
        let rt = Runtime::new();
        let ws = ok(&rt, "workspace.create", json!({"name":"mixed"}))["workspace"].clone();
        let source = ok(
            &rt,
            "tab.create",
            json!({"workspace":ws,"argv":ARGV,"cols":100,"rows":40}),
        );
        let moved = ok(
            &rt,
            "pane.split",
            json!({"pane":source["pane"],"dir":"right","argv":ARGV}),
        );
        let destination = ok(
            &rt,
            "tab.create",
            json!({"workspace":ws,"argv":ARGV,"cols":200,"rows":40}),
        );
        let (sized, cols) = if report_destination {
            (&destination, 200)
        } else {
            (&source, 100)
        };
        ok(
            &rt,
            "session.resize",
            json!({"session":sized["session"],"cols":cols,"rows":40}),
        );
        let result = tool_move(
            &rt,
            json!({"source":{"kind":"pane","pane":moved["pane"]},
                "destination":{"kind":"beside","pane":destination["pane"],"edge":"right"}}),
        );
        let placement = &result["placement"];
        let reason = if report_destination {
            "placed"
        } else {
            "size_unknown"
        };
        assert_eq!(placement["reason"], reason, "{result}");
        assert_eq!(
            placement["placed"],
            json!({"kind":"layout","tab":destination["tab"]})
        );
    }
}

#[test]
fn a_tool_break_out_reports_the_new_tabs_unknown_size() {
    use seyal_core::access::{self, Caller};

    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"breakout"}))["workspace"].clone();
    let source = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    let child = ok(
        &rt,
        "pane.split",
        json!({"pane":source["pane"],"dir":"right","argv":ARGV}),
    );
    let caller = Caller {
        scopes: vec!["control".into()],
        ..Caller::full()
    };
    let result = access::with_caller(Some(caller), || {
        ok(&rt, "pane.break_out", json!({"pane":child["pane"]}))
    });
    assert_ne!(result["tab"], source["tab"]);
    assert_eq!(result["placement"]["reason"], "size_unknown");
    assert_eq!(
        result["placement"]["placed"],
        json!({"kind":"layout","tab":result["tab"]})
    );
}

#[test]
fn a_move_reports_the_edit_it_recorded_and_a_move_that_changes_nothing_reports_none() {
    seyal_core::access::with_caller(Some(seyal_core::access::Caller::full()), run_edit_revision);
}

fn run_edit_revision() {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"start"}))["workspace"].clone();
    let first = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    let second = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    ok(
        &rt,
        "workspace.rename",
        json!({"workspace":ws,"name":"earlier"}),
    );
    let earlier = ok(&rt, "edit.history", json!({}))["revision"].clone();
    // The second tab sits at index 1; moving it there again changes nothing.
    let same = ok(
        &rt,
        "layout.move",
        json!({"source":{"kind":"tab","tab":second["tab"]},
               "destination":{"kind":"new_tab","workspace":ws,"index":1}}),
    );
    assert!(same.get("edit_revision").is_none(), "{same}");
    assert_eq!(ok(&rt, "edit.history", json!({}))["revision"], earlier);
    let moved = ok(
        &rt,
        "layout.move",
        json!({"source":{"kind":"tab","tab":first["tab"]},
               "destination":{"kind":"new_tab","workspace":ws,"index":1}}),
    );
    assert_eq!(
        moved["edit_revision"],
        ok(&rt, "edit.history", json!({}))["revision"]
    );
    assert_ne!(moved["edit_revision"], earlier);
}
