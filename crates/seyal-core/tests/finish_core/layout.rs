use super::*;

// ---- owner requirements: equal rows and columns by default, exact zoom -----------------------------

fn tree_ratios(n: &Value, out: &mut Vec<f64>) {
    if n["type"] == "split" {
        out.push(n["ratio"].as_f64().unwrap());
        tree_ratios(&n["a"], out);
        tree_ratios(&n["b"], out);
    }
}
fn widths(r: &Arc<Runtime>, t: &str, panes: &[&str]) -> Vec<(f64, f64)> {
    panes
        .iter()
        .map(|p| {
            let v = rect_of(r, t, p);
            (v[2], v[3])
        })
        .collect()
}
fn close_to(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-5
}

#[test]
fn topology_changes_share_rows_and_columns_equally_unless_autobalance_is_off() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    // 1 -> 2 -> 3 in a row: thirds, not 1/2, 1/4, 1/4.
    let b = split(&r, &a, "right");
    let c = split(&r, &b, "right");
    let w = widths(&r, &t, &[&a, &b, &c]);
    assert!(
        w.iter()
            .all(|x| close_to(x.0, 1.0 / 3.0) && close_to(x.1, 1.0)),
        "{w:?}"
    );
    // 4: a 2x2 stays equal when the third column pane splits downward.
    let d = split(&r, &c, "down");
    let sizes = widths(&r, &t, &[&a, &b, &c, &d]);
    assert!(
        close_to(sizes[0].0, 1.0 / 3.0) && close_to(sizes[2].1, 0.5) && close_to(sizes[3].1, 0.5),
        "{sizes:?}"
    );
    // A drag-resize holds until the next change of topology.
    ok(&r, "pane.resize", json!({"pane": a, "ratio": 0.2}));
    assert!(close_to(rect_of(&r, &t, &a)[2], 0.2));
    // Close one of four: the rest are equal again.
    ok(&r, "pane.close", json!({"pane": d, "confirm": true}));
    assert!(
        widths(&r, &t, &[&a, &b, &c])
            .iter()
            .all(|x| close_to(x.0, 1.0 / 3.0))
    );
    // A grid built by splitting both ways: 2x2 equal.
    let (t2, p, _) = tab(&r, &ws, "grid");
    let q = split(&r, &p, "right");
    let p2 = split(&r, &p, "down");
    let q2 = split(&r, &q, "down");
    let g = widths(&r, &t2, &[&p, &q, &p2, &q2]);
    assert!(
        g.iter().all(|x| close_to(x.0, 0.5) && close_to(x.1, 0.5)),
        "{g:?}"
    );
    // Moving a pane to another edge equalizes the new arrangement.
    ok(
        &r,
        "pane.retile",
        json!({"pane": q2, "target": p, "edge": "left"}),
    );
    let m = widths(&r, &t2, &[&p, &q, &p2, &q2]);
    assert!(m.iter().all(|x| x.0 > 0.0 && x.1 > 0.0));
    let mut ratios = Vec::new();
    tree_ratios(&tab_json(&r, &t2)["root"], &mut ratios);
    assert!(
        ratios
            .iter()
            .all(|x| close_to(*x, 0.5) || close_to(*x, 1.0 / 3.0) || close_to(*x, 2.0 / 3.0)),
        "{ratios:?}"
    );
    // Moving a pane into another tab equalizes both tabs.
    ok(&r, "pane.move", json!({"pane": c, "tab": t2}));
    assert!(close_to(rect_of(&r, &t, &a)[2], 0.5) && close_to(rect_of(&r, &t, &b)[2], 0.5));
    // Rotate after a manual resize.
    assert!(close_to(rect_of(&r, &t, &a)[2], 0.5));
    ok(&r, "pane.resize", json!({"pane": a, "ratio": 0.25}));
    ok(&r, "pane.rotate_split", json!({"pane": a}));
    assert!(
        close_to(rect_of(&r, &t, &a)[3], 0.5),
        "rotated and equalized"
    );
    // A template load equalizes too.
    ok(&r, "layout.template.save", json!({"name": "two", "tab": t}));
    ok(&r, "pane.resize", json!({"pane": a, "ratio": 0.7}));
    ok(&r, "layout.template.load", json!({"name": "two", "tab": t}));
    assert!(close_to(rect_of(&r, &t, &a)[3], 0.5) || close_to(rect_of(&r, &t, &a)[2], 0.5));
    // Off: ratios stay as the person left them, balance still works on demand.
    ok(
        &r,
        "settings.set",
        json!({"key": "layout.autobalance", "value": false}),
    );
    ok(&r, "pane.resize", json!({"pane": a, "ratio": 0.3}));
    let e = split(&r, &a, "right");
    let mut kept = Vec::new();
    tree_ratios(&tab_json(&r, &t)["root"], &mut kept);
    assert!(
        kept.iter().any(|x| close_to(*x, 0.3)),
        "the dragged ratio is kept: {kept:?}"
    );
    let before = tab_json(&r, &t)["root"].clone();
    ok(&r, "pane.balance", json!({"tab": t}));
    assert_ne!(tab_json(&r, &t)["root"], before);
    // A tab can override the setting either way.
    ok(&r, "tab.autobalance", json!({"tab": t, "on": true}));
    let f = split(&r, &e, "right");
    let all: Vec<String> = vec![a.clone(), e.clone(), f.clone()];
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    let w = widths(&r, &t, &refs);
    assert!(close_to(w[1].0, w[2].0), "{w:?}");
}

#[test]
fn zoom_never_touches_the_tree_and_restores_the_exact_layout_for_every_pane() {
    let r = rt();
    let ws = workspace(&r, "w");
    let (t, a, _) = tab(&r, &ws, "t");
    ok(
        &r,
        "settings.set",
        json!({"key": "layout.autobalance", "value": false}),
    );
    let b = split(&r, &a, "right");
    let c = split(&r, &a, "down");
    let d = split(&r, &b, "down");
    for (p, ratio) in [(&a, 0.37), (&b, 0.61), (&c, 0.42)] {
        ok(&r, "pane.resize", json!({"pane": p, "ratio": ratio}));
    }
    let tree = tab_json(&r, &t)["root"].to_string();
    let rects = ok(&r, "layout.get", json!({}))["rects"][t.as_str()].to_string();
    for p in [&a, &b, &c, &d, &a] {
        ok(&r, "pane.focus", json!({"pane": p}));
        let z = ok(&r, "pane.zoom_toggle", json!({}));
        assert_eq!(
            (z["pane"].as_str(), z["zoomed"].as_bool()),
            (Some(p.as_str()), Some(true)),
            "defaults to the focused pane"
        );
        // The layout exposes the zoom so a client can show an indicator, and the tree is untouched.
        assert_eq!(tab_json(&r, &t)["zoomed"], p.as_str());
        assert_eq!(tab_json(&r, &t)["root"].to_string(), tree);
        let zoomed_rect = rect_of(&r, &t, p);
        assert_eq!(zoomed_rect, vec![0.0, 0.0, 1.0, 1.0]);
        assert_eq!(
            ok(&r, "pane.zoom_toggle", json!({"pane": p}))["zoomed"],
            false
        );
        assert_eq!(tab_json(&r, &t)["zoomed"], Value::Null);
        assert_eq!(
            tab_json(&r, &t)["root"].to_string(),
            tree,
            "byte-identical tree after zoom {p}"
        );
        assert_eq!(
            ok(&r, "layout.get", json!({}))["rects"][t.as_str()].to_string(),
            rects
        );
    }
    // An explicitly targeted pane gets focus even when another pane was focused.
    ok(&r, "pane.focus", json!({"pane": a}));
    ok(&r, "pane.zoom_toggle", json!({"pane": d}));
    assert_eq!(tab_json(&r, &t)["focus"], d);
    ok(&r, "pane.zoom_toggle", json!({"pane": d}));
    // Adding or closing a pane while zoomed ends the zoom (documented), whichever pane it is.
    ok(&r, "pane.zoom_toggle", json!({"pane": a}));
    let e = split(&r, &c, "right");
    assert_eq!(
        tab_json(&r, &t)["zoomed"],
        Value::Null,
        "a new pane unzooms"
    );
    ok(&r, "pane.zoom_toggle", json!({"pane": a}));
    ok(&r, "pane.close", json!({"pane": e, "confirm": true}));
    assert_eq!(
        tab_json(&r, &t)["zoomed"],
        Value::Null,
        "closing another pane unzooms"
    );
    ok(&r, "pane.zoom_toggle", json!({"pane": a}));
    ok(&r, "pane.close", json!({"pane": a, "confirm": true}));
    assert_eq!(
        tab_json(&r, &t)["zoomed"],
        Value::Null,
        "closing the zoomed pane unzooms"
    );
    assert_eq!(
        code(&r, "pane.zoom_toggle", json!({"pane": "p404"})),
        "not_found"
    );
}

// ---- CORE-031: multifocus search and copy ----------------------------------------------------------

#[test]
fn multifocus_search_counts_per_pane_and_copies_matches_in_layout_order_in_three_formats() {
    let r = rt();
    let ws = workspace(&r, "w");
    let mk = |argv: &str| json!(["/bin/sh", "-c", argv]);
    let t = ok(
        &r,
        "tab.create",
        json!({"workspace": ws, "argv": mk("echo alpha one; echo beta; echo Alpha two; sleep 60")}),
    );
    let a = s(&t["pane"]);
    let b = s(&ok(
        &r,
        "pane.split",
        json!({"pane": a, "dir": "right", "argv": mk("echo gamma; echo alpha three; sleep 60")}),
    )["pane"]);
    let c = s(&ok(
        &r,
        "pane.split",
        json!({"pane": b, "dir": "down", "argv": mk("echo nothing here; sleep 60")}),
    )["pane"]);
    let d = s(&ok(
        &r,
        "pane.split",
        json!({"pane": c, "dir": "down", "argv": mk("echo alpha unselected; sleep 60")}),
    )["pane"]);
    for p in [&b, &a, &c] {
        ok(&r, "pane.multifocus", json!({"pane": p, "selected": true}));
    }
    for sid in ok(&r, "session.list", json!({})).as_array().unwrap() {
        wait_text(&r, &s(&sid["session"]), "e");
    }
    until("all drawn", || {
        ok(&r, "pane.multi_search", json!({"query": "alpha"}))["total"] == 3
    });
    let found = ok(&r, "pane.multi_search", json!({"query": "alpha"}));
    let order: Vec<String> = found["panes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| s(&p["pane"]))
        .collect();
    assert_eq!(
        order,
        [a.clone(), b.clone(), c.clone()],
        "layout order, not selection order; d is not selected"
    );
    let counts: Vec<u64> = found["panes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["matches"].as_u64().unwrap())
        .collect();
    assert_eq!(counts, [2, 1, 0]);
    assert_eq!(
        ok(
            &r,
            "pane.multi_search",
            json!({"query": "alpha", "case_sensitive": true})
        )["total"],
        2
    );
    let text = ok(&r, "pane.multi_copy", json!({"query": "alpha"}));
    assert_eq!(text["text"], "alpha one\nAlpha two\nalpha three");
    assert_eq!(text["panes"], 2, "only panes with matches");
    let md = ok(
        &r,
        "pane.multi_copy",
        json!({"query": "alpha", "format": "markdown"}),
    );
    assert!(
        md["text"]
            .as_str()
            .unwrap()
            .starts_with(&format!("### {a}\n```\nalpha one\nAlpha two\n```"))
    );
    let js = ok(
        &r,
        "pane.multi_copy",
        json!({"query": "alpha", "format": "json"}),
    );
    let v: Value = serde_json::from_str(js["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        (v[0]["pane"].as_str(), v[1]["matches"][0]["text"].as_str()),
        (Some(a.as_str()), Some("alpha three"))
    );
    assert!(events(&r, "clipboard.written").is_empty());
    assert_eq!(
        ok(
            &r,
            "pane.multi_copy",
            json!({"query": "alpha", "copy": true})
        )["copied"],
        true
    );
    assert_eq!(events(&r, "clipboard.written").len(), 1);
    assert_eq!(
        code(
            &r,
            "pane.multi_copy",
            json!({"query": "alpha", "format": "xml"})
        ),
        "invalid_params"
    );
    assert_eq!(
        code(&r, "pane.multi_search", json!({"query": ""})),
        "invalid_params"
    );
    // Zoom hides the other selected panes from the search.
    ok(&r, "pane.zoom_toggle", json!({"pane": a}));
    assert_eq!(
        ok(&r, "pane.multi_search", json!({"query": "alpha"}))["panes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let _ = d;
}
